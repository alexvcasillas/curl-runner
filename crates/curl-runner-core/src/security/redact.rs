//! Secret redaction (port of `utils/secret-redactor.ts`). No global state:
//! build a [`Redactor`] and pass it around.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashSet};
use std::sync::{Arc, LazyLock, Mutex};

use aho_corasick::AhoCorasick;
use indexmap::IndexMap;
use regex::{Captures, Regex, RegexSet};

use crate::model::RequestConfig;

pub const REDACTED: &str = "[REDACTED]";

/// Header names whose values are secrets (`SENSITIVE_HEADER_RE`).
static SENSITIVE_HEADER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)authorization|api[-_]?key|token|secret|cookie").unwrap());

/// Whether a header named `name` carries a secret value (`Authorization`,
/// API keys, tokens, secrets, cookies), as the redactor judges it.
pub fn is_sensitive_header(name: &str) -> bool {
    SENSITIVE_HEADER.is_match(name)
}

/// `^Bearer\s+(\S+)$`, case-insensitive.
static BEARER_VALUE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^Bearer\s+(\S+)$").unwrap());

/// Whole-match patterns (`SECRET_PATTERNS`, same order as TS).
const PATTERN_SRC: [&str; 20] = [
    // Stripe
    r"sk_live_[a-zA-Z0-9]{24,}",
    r"sk_test_[a-zA-Z0-9]{24,}",
    r"pk_live_[a-zA-Z0-9]{24,}",
    r"pk_test_[a-zA-Z0-9]{24,}",
    r"rk_live_[a-zA-Z0-9]{24,}",
    r"rk_test_[a-zA-Z0-9]{24,}",
    // AWS
    r"AKIA[0-9A-Z]{16}",
    // GitHub
    r"ghp_[a-zA-Z0-9]{36,}",
    r"gho_[a-zA-Z0-9]{36,}",
    r"ghu_[a-zA-Z0-9]{36,}",
    r"ghs_[a-zA-Z0-9]{36,}",
    r"ghr_[a-zA-Z0-9]{36,}",
    // NPM
    r"npm_[a-zA-Z0-9]{36,}",
    // Slack
    r"xox[baprs]-[a-zA-Z0-9-]{10,}",
    // Paddle
    r"pdl_[a-zA-Z0-9]{20,}",
    // OpenAI
    r"sk-[a-zA-Z0-9]{48,}",
    // Anthropic
    r"sk-ant-[a-zA-Z0-9-]{40,}",
    // Generic Bearer tokens
    r"Bearer [a-zA-Z0-9_-]{40,}",
    // JWT
    r"eyJ[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+",
    // Google API key
    r"AIza[0-9A-Za-z_-]{35}",
];

/// `api_key=` / `token=` / `secret=` assignment: only the value (group 1) is
/// redacted. Runs after [`PATTERN_SRC`].
const ASSIGNMENT_SRC: &str = r#"(?:api[_-]?key|token|secret)=([^&\s"']+)"#;

static PATTERNS: LazyLock<Vec<Regex>> =
    LazyLock::new(|| PATTERN_SRC.iter().map(|p| Regex::new(p).unwrap()).collect());

static ASSIGNMENT: LazyLock<Regex> = LazyLock::new(|| Regex::new(ASSIGNMENT_SRC).unwrap());

/// Every pattern above in one set (assignment last): a single scan tells
/// which passes can change the text. A replacement never creates a match
/// for a pattern that had none (`[REDACTED]` fits none of their classes).
static PATTERN_SET: LazyLock<RegexSet> =
    LazyLock::new(|| RegexSet::new(PATTERN_SRC.iter().copied().chain([ASSIGNMENT_SRC])).unwrap());

/// Masks secret values in output. Explicit secrets (longest first) are
/// replaced before the built-in token patterns run.
#[derive(Debug)]
pub struct Redactor {
    /// Distinct non-empty secrets in insertion order. Priority: longest
    /// (UTF-16 length, like JS) first, ties by insertion order.
    secrets: Vec<Secret>,
    seen: HashSet<String>,
    /// Some secret could match inside or across a `[REDACTED]` already
    /// written (it holds a bracket or is part of the placeholder): only a
    /// replace-per-secret pass reproduces that, so it is used then.
    cascades: bool,
    patterns: bool,
    /// Automata over `secrets`, synced on first use after a change.
    index: Mutex<Arc<Index>>,
}

#[derive(Debug, Clone)]
struct Secret {
    text: String,
    js_len: usize,
}

/// Secrets in log-structured tiers: each tier is one automaton over a run of
/// secret ids. Tiers merge like a binary counter, so registering secrets one
/// by one between redactions stays O(n log n) in build work, and a bulk
/// registration builds a single automaton.
#[derive(Debug, Default)]
struct Index {
    tiers: Vec<Tier>,
    /// Secrets `0..covered` are in some tier.
    covered: usize,
}

#[derive(Debug)]
struct Tier {
    ac: AhoCorasick,
    /// Pattern id -> secret id.
    ids: Vec<usize>,
}

impl Tier {
    fn build(secrets: &[Secret], ids: Vec<usize>) -> Self {
        let ac = AhoCorasick::new(ids.iter().map(|&i| secrets[i].text.as_str()))
            .expect("secret automaton fits");
        Tier { ac, ids }
    }
}

impl Index {
    fn synced(&self, secrets: &[Secret]) -> Option<Self> {
        if self.covered == secrets.len() {
            return None;
        }
        let mut tiers: Vec<Tier> = self
            .tiers
            .iter()
            .map(|t| Tier {
                ac: t.ac.clone(),
                ids: t.ids.clone(),
            })
            .collect();
        let mut ids: Vec<usize> = (self.covered..secrets.len()).collect();
        while tiers.last().is_some_and(|t| t.ids.len() <= ids.len()) {
            let mut t = tiers.pop().expect("checked").ids;
            t.extend(ids);
            ids = t;
        }
        tiers.push(Tier::build(secrets, ids));
        Some(Index {
            tiers,
            covered: secrets.len(),
        })
    }
}

impl Default for Redactor {
    fn default() -> Self {
        Self {
            secrets: Vec::new(),
            seen: HashSet::new(),
            cascades: false,
            patterns: true,
            index: Mutex::default(),
        }
    }
}

impl Clone for Redactor {
    fn clone(&self) -> Self {
        Self {
            secrets: self.secrets.clone(),
            seen: self.seen.clone(),
            cascades: self.cascades,
            patterns: self.patterns,
            index: Mutex::new(self.index()),
        }
    }
}

fn js_len(s: &str) -> usize {
    s.encode_utf16().count()
}

impl Redactor {
    pub fn new(secrets: impl IntoIterator<Item = String>) -> Self {
        let mut r = Self::default();
        r.add_secrets(secrets);
        r
    }

    /// Redactor for the `SECRET_*` variables (non-empty values) of `vars`.
    /// When `!enabled` (`--no-redact` / `env.redactSecrets: false`) no
    /// explicit secret is registered; built-in patterns stay on, as in TS.
    pub fn from_env_vars(vars: &IndexMap<String, String>, enabled: bool) -> Self {
        let mut r = Self::default();
        if enabled {
            r.add_secrets(
                vars.iter()
                    .filter(|(k, _)| k.starts_with("SECRET_"))
                    .map(|(_, v)| v.clone()),
            );
        }
        r
    }

    pub fn set_pattern_redaction(&mut self, enabled: bool) {
        self.patterns = enabled;
    }

    pub fn add_secret(&mut self, value: impl Into<String>) {
        let v = value.into();
        if v.is_empty() || self.seen.contains(&v) {
            return;
        }
        self.cascades |= v.contains(['[', ']']) || REDACTED.contains(v.as_str());
        self.seen.insert(v.clone());
        self.secrets.push(Secret {
            js_len: js_len(&v),
            text: v,
        });
    }

    pub fn add_secrets(&mut self, values: impl IntoIterator<Item = String>) {
        for v in values {
            self.add_secret(v);
        }
    }

    /// Register inline secrets of the (interpolated) requests: bearer
    /// tokens, basic passwords and `user:pass`, sensitive header values and
    /// the bare token of `Authorization: Bearer <tok>`.
    pub fn register_request_secrets(&mut self, requests: &[RequestConfig]) {
        for req in requests {
            if let Some(auth) = &req.auth {
                let nz = |o: &Option<String>| o.clone().filter(|s| !s.is_empty());
                match auth.auth_type.as_str() {
                    "bearer" => {
                        if let Some(t) = nz(&auth.token) {
                            self.add_secret(t);
                        }
                    }
                    "basic" => {
                        if let Some(p) = nz(&auth.password) {
                            self.add_secret(p.clone());
                            if let Some(u) = nz(&auth.username) {
                                self.add_secret(format!("{u}:{p}"));
                            }
                        }
                    }
                    _ => {}
                }
            }
            if let Some(headers) = &req.headers {
                for (name, value) in headers {
                    if value.is_empty() || !SENSITIVE_HEADER.is_match(name) {
                        continue;
                    }
                    self.add_secret(value.clone());
                    if let Some(c) = BEARER_VALUE.captures(value) {
                        self.add_secret(c[1].to_string());
                    }
                }
            }
        }
    }

    pub fn clear(&mut self) {
        self.secrets.clear();
        self.seen.clear();
        self.cascades = false;
        self.index = Mutex::default();
    }

    pub fn has_secrets(&self) -> bool {
        !self.secrets.is_empty()
    }

    pub fn secret_count(&self) -> usize {
        self.secrets.len()
    }

    /// The automata, built for every registered secret.
    fn index(&self) -> Arc<Index> {
        let mut slot = self.index.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(next) = slot.synced(&self.secrets) {
            *slot = Arc::new(next);
        }
        slot.clone()
    }

    /// Priority order: longer first, then earlier registered.
    fn rank(&self, id: usize) -> (std::cmp::Reverse<usize>, usize) {
        (std::cmp::Reverse(self.secrets[id].js_len), id)
    }

    /// Replace only the explicit secrets (`.env` `SECRET_*` values and
    /// registered request secrets); built-in token patterns are not applied.
    /// Same result as replacing each secret in priority order, in one scan.
    pub fn redact_secrets<'a>(&self, input: &'a str) -> Cow<'a, str> {
        if self.secrets.is_empty() || input.is_empty() {
            return Cow::Borrowed(input);
        }
        let index = self.index();
        let mut found: Vec<(usize, usize, usize)> = Vec::new();
        for tier in &index.tiers {
            found.extend(
                tier.ac
                    .find_overlapping_iter(input)
                    .map(|m| (tier.ids[m.pattern().as_usize()], m.start(), m.end())),
            );
        }
        if found.is_empty() {
            return Cow::Borrowed(input);
        }
        if self.cascades {
            return Cow::Owned(self.redact_secrets_sequential(input));
        }
        // Claim spans in priority order; within one secret, leftmost first
        // and never overlapping what is already claimed (what `replace`
        // would no longer see once earlier secrets became `[REDACTED]`).
        found.sort_unstable_by_key(|&(id, start, _)| (self.rank(id), start));
        let mut claimed: BTreeMap<usize, usize> = BTreeMap::new();
        for (_, start, end) in found {
            let overlaps = claimed
                .range(..end)
                .next_back()
                .is_some_and(|(_, &e)| e > start);
            if !overlaps {
                claimed.insert(start, end);
            }
        }
        let mut out = String::with_capacity(input.len());
        let mut at = 0;
        for (start, end) in claimed {
            out.push_str(&input[at..start]);
            out.push_str(REDACTED);
            at = end;
        }
        out.push_str(&input[at..]);
        Cow::Owned(out)
    }

    /// One `replace` per secret, in priority order (exact TS behaviour,
    /// including matches inside an earlier `[REDACTED]`).
    fn redact_secrets_sequential(&self, input: &str) -> String {
        let mut order: Vec<usize> = (0..self.secrets.len()).collect();
        order.sort_by_key(|&id| self.rank(id));
        let mut result = input.to_string();
        for id in order {
            let secret = self.secrets[id].text.as_str();
            if result.contains(secret) {
                result = result.replace(secret, REDACTED);
            }
        }
        result
    }

    /// [`Redactor::redact`] into `s`; no allocation when nothing matches.
    pub fn redact_in_place(&self, s: &mut String) {
        if let Cow::Owned(o) = self.redact(s) {
            *s = o;
        }
    }

    /// Explicit secrets, then (when enabled) the built-in token patterns.
    pub fn redact<'a>(&self, input: &'a str) -> Cow<'a, str> {
        let result = self.redact_secrets(input);
        if !self.patterns {
            return result;
        }
        let hits = PATTERN_SET.matches(&result);
        if !hits.matched_any() {
            return result;
        }
        let mut out = result.into_owned();
        for i in hits.iter() {
            let next = match PATTERNS.get(i) {
                Some(p) => p.replace_all(&out, regex::NoExpand(REDACTED)),
                None => ASSIGNMENT.replace_all(&out, |c: &Captures| {
                    let whole = c.get(0).unwrap();
                    let val = c.get(1).unwrap();
                    format!(
                        "{}{REDACTED}",
                        &whole.as_str()[..val.start() - whole.start()]
                    )
                }),
            };
            if let Cow::Owned(s) = next {
                out = s;
            }
        }
        Cow::Owned(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::AuthConfig;

    #[test]
    fn sensitive_header_names() {
        for name in [
            "Authorization",
            "X-API-Key",
            "api_key",
            "X-Auth-Token",
            "Cookie",
            "X-Client-Secret",
        ] {
            assert!(is_sensitive_header(name), "{name}");
        }
        for name in ["Content-Type", "Accept", "X-Request-Id"] {
            assert!(!is_sensitive_header(name), "{name}");
        }
    }

    #[test]
    fn redact_secrets_skips_patterns() {
        let r = Redactor::new(["s3cr3t".to_string()]);
        let input = "s3cr3t token=abcdef";
        assert_eq!(r.redact_secrets(input), format!("{REDACTED} token=abcdef"));
        assert_eq!(r.redact(input), format!("{REDACTED} token={REDACTED}"));
    }

    fn key(prefix: &str, suffix: &str) -> String {
        format!("{prefix}{suffix}")
    }
    fn r(secrets: &[&str]) -> Redactor {
        Redactor::new(secrets.iter().map(|s| s.to_string()))
    }
    fn out(s: &str) -> String {
        Redactor::default().redact(s).into_owned()
    }

    // --- explicit secrets ---
    #[test]
    fn redacts_registered_secret() {
        assert_eq!(
            r(&["supersecret123"]).redact("Authorization: Bearer supersecret123"),
            "Authorization: Bearer [REDACTED]"
        );
    }
    #[test]
    fn redacts_multiple_secrets() {
        assert_eq!(
            r(&["key123", "token456"]).redact("key: key123, token: token456"),
            "key: [REDACTED], token: [REDACTED]"
        );
    }
    #[test]
    fn longer_secrets_first() {
        assert_eq!(
            r(&["abc", "abcdef"]).redact("secret: abcdef"),
            "secret: [REDACTED]"
        );
    }
    #[test]
    fn redacts_all_occurrences() {
        assert_eq!(
            r(&["secret"]).redact("first: secret, second: secret, third: secret"),
            "first: [REDACTED], second: [REDACTED], third: [REDACTED]"
        );
    }
    #[test]
    fn ignores_empty_secrets() {
        let mut x = r(&[""]);
        x.add_secret("");
        x.add_secrets(["".to_string()]);
        assert_eq!(x.secret_count(), 0);
        assert!(!x.has_secrets());
        assert_eq!(x.redact("abc"), "abc");
    }
    #[test]
    fn unchanged_when_no_match() {
        assert_eq!(
            r(&["mysecret"]).redact("no secrets here"),
            "no secrets here"
        );
    }
    #[test]
    fn clear_removes_all() {
        let mut x = r(&["secret1", "secret2"]);
        assert!(x.has_secrets());
        x.clear();
        assert!(!x.has_secrets());
        assert_eq!(x.secret_count(), 0);
    }

    // --- one-pass matching keeps replace-per-secret semantics ---
    /// The pre-automaton algorithm: one `replace` per secret, longest
    /// first (stable by registration).
    fn reference(secrets: &[&str], input: &str) -> String {
        let mut order: Vec<&str> = Vec::new();
        for s in secrets {
            if !s.is_empty() && !order.contains(s) {
                order.push(s);
            }
        }
        order.sort_by_key(|s| std::cmp::Reverse(js_len(s)));
        order
            .iter()
            .fold(input.to_string(), |acc, s| acc.replace(s, REDACTED))
    }
    #[test]
    fn longer_secret_wins_even_when_a_shorter_one_starts_first() {
        assert_eq!(r(&["ab", "bcde"]).redact_secrets("abcde"), "a[REDACTED]");
        assert_eq!(r(&["bcde", "ab"]).redact_secrets("abcde"), "a[REDACTED]");
    }
    #[test]
    fn equal_length_overlap_goes_to_the_first_registered() {
        assert_eq!(r(&["abc", "bcd"]).redact_secrets("abcd"), "[REDACTED]d");
        assert_eq!(r(&["bcd", "abc"]).redact_secrets("abcd"), "a[REDACTED]");
    }
    #[test]
    fn self_overlapping_secret_is_replaced_leftmost_first() {
        assert_eq!(r(&["aa"]).redact_secrets("aaaaa"), "[REDACTED][REDACTED]a");
    }
    #[test]
    fn secret_inside_the_placeholder_still_cascades() {
        assert_eq!(
            r(&["xyz123", "RED"]).redact_secrets("xyz123"),
            "[[REDACTED]ACTED]"
        );
        assert_eq!(
            r(&["xyz123", "D]!"]).redact_secrets("xyz123!"),
            "[REDACTE[REDACTED]"
        );
    }
    /// Random secrets and inputs over `alphabet`, checked against
    /// [`reference`]. Returns how many rounds took the one-pass path.
    fn fuzz(alphabet: &[&str], mut seed: u64) -> usize {
        let mut next = move |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n as u64) as usize
        };
        let word = |max: usize, next: &mut dyn FnMut(usize) -> usize| {
            let len = next(max) + 1;
            (0..len)
                .map(|_| alphabet[next(alphabet.len())])
                .collect::<String>()
        };
        let mut one_pass = 0;
        for round in 0..3000 {
            let n = next(6) + 1;
            let secrets: Vec<String> = (0..n).map(|_| word(4, &mut next)).collect();
            let input = word(24, &mut next);
            let refs: Vec<&str> = secrets.iter().map(String::as_str).collect();
            let x = Redactor::new(secrets.clone());
            one_pass += usize::from(!x.cascades);
            assert_eq!(
                x.redact_secrets(&input),
                reference(&refs, &input),
                "round {round}: {secrets:?} in {input:?}"
            );
        }
        one_pass
    }
    #[test]
    fn matches_replace_per_secret_on_random_inputs() {
        assert_eq!(fuzz(&["a", "b", "c", "é"], 0x2545_f491_4f6c_dd1d), 3000);
        assert!(fuzz(&["a", "b", "[", "R", "D", "]"], 0x9e37_79b9_7f4a_7c15) < 3000);
    }
    #[test]
    fn pattern_passes_match_running_every_pattern() {
        let all = |input: &str| {
            let mut s = input.to_string();
            for p in PATTERNS.iter() {
                s = p.replace_all(&s, regex::NoExpand(REDACTED)).into_owned();
            }
            ASSIGNMENT
                .replace_all(&s, |c: &Captures| {
                    let (w, v) = (c.get(0).unwrap(), c.get(1).unwrap());
                    format!("{}{REDACTED}", &w.as_str()[..v.start() - w.start()])
                })
                .into_owned()
        };
        let stripe = key("sk_live_", "abcdefghijklmnopqrstuvwx");
        let gh = key("ghp_", "abcdefghijklmnopqrstuvwxyz0123456789");
        for input in [
            format!("token={stripe}&api_key={gh} secret=plain"),
            format!("Bearer {}{stripe}", "x".repeat(40)),
            format!("sk-ant-{}", "a".repeat(50)),
            format!("{stripe}{gh}AKIAIOSFODNN7EXAMPLE"),
            "nothing to see, token= ok".to_string(),
            "eyJa.b.c api-key=1 token=\"q\"".to_string(),
        ] {
            assert_eq!(out(&input), all(&input), "{input}");
        }
    }
    #[test]
    fn nothing_to_replace_borrows_the_input() {
        let x = r(&["needle"]);
        assert!(matches!(x.redact_secrets("hay"), Cow::Borrowed("hay")));
        assert!(matches!(x.redact("plain text"), Cow::Borrowed(_)));
        assert!(matches!(Redactor::default().redact("x"), Cow::Borrowed(_)));
        assert!(matches!(x.redact("a needle"), Cow::Owned(_)));
    }
    #[test]
    fn secrets_added_between_redactions_are_all_found() {
        let mut x = Redactor::default();
        let mut text = String::new();
        for i in 0..300 {
            let tok = format!("tok{i:04}x");
            x.add_secret(tok.clone());
            text.push_str(&tok);
            text.push(' ');
            assert_eq!(x.redact_secrets(&tok), REDACTED, "{i}");
        }
        assert!(!x.redact_secrets(&text).contains("tok"));
        let snapshot = x.clone();
        x.add_secret("later");
        assert_eq!(x.redact_secrets("later"), REDACTED);
        assert_eq!(snapshot.redact_secrets("later"), "later");
    }
    #[test]
    fn automata_stay_few_however_secrets_arrive() {
        // Bulk registration: one automaton. One secret per redaction: tiers
        // merge like a binary counter, so at most log2(n) + 1 of them.
        let bulk = Redactor::new((0..1000).map(|i| format!("bulk{i}")));
        bulk.redact_secrets("x");
        assert_eq!(bulk.index().tiers.len(), 1);
        let mut x = Redactor::default();
        for i in 0..1024 {
            x.add_secret(format!("one{i}"));
            x.redact_secrets("x");
            assert!(x.index().tiers.len() <= 11, "{i}");
        }
        assert_eq!(x.index().covered, 1024);
    }
    #[test]
    fn duplicates_register_once_and_clear_resets() {
        let mut x = r(&["dup", "dup", "other"]);
        assert_eq!(x.secret_count(), 2);
        assert_eq!(x.redact_secrets("dup other"), "[REDACTED] [REDACTED]");
        x.clear();
        assert_eq!(x.redact_secrets("dup"), "dup");
        x.add_secret("dup");
        assert_eq!(x.redact_secrets("dup"), REDACTED);
    }
    #[test]
    fn redact_in_place_rewrites_only_on_a_match() {
        let x = r(&["s3cr3t"]);
        let mut s = String::from("a s3cr3t");
        x.redact_in_place(&mut s);
        assert_eq!(s, "a [REDACTED]");
    }

    // --- patterns ---
    #[test]
    fn stripe_keys() {
        for p in [
            "sk_live_", "sk_test_", "pk_live_", "pk_test_", "rk_live_", "rk_test_",
        ] {
            assert_eq!(
                out(&format!("key: {}", key(p, "abcdefghijklmnopqrstuvwx"))),
                "key: [REDACTED]"
            );
        }
    }
    #[test]
    fn aws_key() {
        assert_eq!(out("AWS_KEY=AKIAIOSFODNN7EXAMPLE"), "AWS_KEY=[REDACTED]");
    }
    #[test]
    fn github_tokens() {
        assert_eq!(
            out("token: ghp_abcdefghijklmnopqrstuvwxyz0123456789"),
            "token: [REDACTED]"
        );
        for p in ["gho_", "ghu_", "ghs_", "ghr_", "npm_"] {
            assert_eq!(
                out(&key(p, "abcdefghijklmnopqrstuvwxyz0123456789")),
                "[REDACTED]"
            );
        }
    }
    #[test]
    fn slack_paddle_openai_anthropic() {
        assert_eq!(out("xoxb-123456789-abcdefghij"), "[REDACTED]");
        assert_eq!(out("xoxp-123456789-abcdefghij"), "[REDACTED]");
        assert_eq!(out("pdl_abcdefghijklmnopqrst"), "[REDACTED]");
        assert_eq!(
            out("sk-abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWX"),
            "[REDACTED]"
        );
        assert_eq!(
            out("sk-ant-api03-abcdefghijklmnopqrstuvwxyzABCDEFGHIJKL"),
            "[REDACTED]"
        );
    }
    #[test]
    fn bearer_token() {
        assert_eq!(
            out("Authorization: Bearer abcdefghijklmnopqrstuvwxyz0123456789ABCD"),
            "Authorization: [REDACTED]"
        );
    }
    #[test]
    fn pattern_redaction_toggle() {
        let k = key("sk_live_", "abcdefghijklmnopqrstuvwx");
        let mut x = Redactor::default();
        x.set_pattern_redaction(false);
        assert_eq!(x.redact(&k), k);
        x.set_pattern_redaction(true);
        assert_eq!(x.redact(&k), "[REDACTED]");
    }
    #[test]
    fn multiple_patterns() {
        let s = key("sk_live_", "abcdefghijklmnopqrstuvwx");
        let g = key("ghp_", "abcdefghijklmnopqrstuvwxyz0123456789");
        assert_eq!(
            out(&format!("stripe: {s}, github: {g}")),
            "stripe: [REDACTED], github: [REDACTED]"
        );
    }
    #[test]
    fn combined_explicit_and_patterns() {
        let s = key("sk_live_", "abcdefghijklmnopqrstuvwx");
        assert_eq!(
            r(&["mysuperpassword"]).redact(&format!("password: mysuperpassword, stripe: {s}")),
            "password: [REDACTED], stripe: [REDACTED]"
        );
        assert_eq!(r(&[&s]).redact(&format!("key: {s}")), "key: [REDACTED]");
    }
    #[test]
    fn has_secrets_and_count() {
        let mut x = Redactor::default();
        assert!(!x.has_secrets());
        assert_eq!(x.secret_count(), 0);
        x.add_secret("value1");
        assert_eq!(x.secret_count(), 1);
        x.add_secrets(["value2".to_string(), "value3".to_string()]);
        assert_eq!(x.secret_count(), 3);
        assert!(x.has_secrets());
    }
    #[test]
    fn jwt_and_google_key() {
        let jwt = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.SflKxwRJSMeKKF2QT4fwpMeJf36POk6yJV_adQssw5c";
        assert_eq!(out(&format!("token: {jwt}")), "token: [REDACTED]");
        assert_eq!(
            out("key=AIzaSyD-9tSrke72I6e0dvos8Fy7T5EeHzNs9MA"),
            "key=[REDACTED]"
        );
    }
    #[test]
    fn query_param_values() {
        assert_eq!(
            out("https://api.example.com?api_key=supersecret123&other=ok"),
            "https://api.example.com?api_key=[REDACTED]&other=ok"
        );
        assert_eq!(out("url?token=abc123xyz"), "url?token=[REDACTED]");
        assert_eq!(out("body: secret=mysecretvalue"), "body: secret=[REDACTED]");
    }
    #[test]
    fn query_param_value_equal_to_key_name_is_fully_redacted() {
        // TS replaces the first textual occurrence of the value inside the
        // match, which leaves `se[REDACTED]=cret` here (leak); we redact the
        // value span itself.
        assert_eq!(out("secret=cret"), "secret=[REDACTED]");
        assert_eq!(out("token=token"), "token=[REDACTED]");
    }
    #[test]
    fn no_over_redaction() {
        let b = "Hello world, the count is 42, status=ok";
        assert_eq!(out(b), b);
    }

    // --- request secrets ---
    fn rq(f: impl FnOnce(&mut RequestConfig)) -> RequestConfig {
        let mut c = RequestConfig {
            url: "https://example.com".into(),
            ..Default::default()
        };
        f(&mut c);
        c
    }
    fn reg(reqs: &[RequestConfig]) -> Redactor {
        let mut x = Redactor::default();
        x.register_request_secrets(reqs);
        x
    }
    fn hdr(k: &str, v: &str) -> Option<IndexMap<String, String>> {
        Some(IndexMap::from([(k.to_string(), v.to_string())]))
    }
    #[test]
    fn request_bearer_token() {
        let x = reg(&[rq(|c| {
            c.auth = Some(AuthConfig {
                auth_type: "bearer".into(),
                token: Some("mysupersecretbearertoken123".into()),
                ..Default::default()
            })
        })]);
        assert_eq!(
            x.redact("Authorization: Bearer mysupersecretbearertoken123"),
            "Authorization: Bearer [REDACTED]"
        );
    }
    #[test]
    fn request_basic_password_and_combined() {
        let x = reg(&[rq(|c| {
            c.auth = Some(AuthConfig {
                auth_type: "basic".into(),
                username: Some("admin".into()),
                password: Some("p@ssw0rd!".into()),
                ..Default::default()
            })
        })]);
        assert_eq!(x.redact("password is p@ssw0rd!"), "password is [REDACTED]");
        assert_eq!(x.redact("-u admin:p@ssw0rd!"), "-u [REDACTED]");
    }
    #[test]
    fn request_sensitive_header() {
        let x = reg(&[rq(|c| {
            c.headers = hdr("X-Api-Key", "header-secret-value-xyz")
        })]);
        assert_eq!(
            x.redact("x-api-key: header-secret-value-xyz"),
            "x-api-key: [REDACTED]"
        );
    }
    #[test]
    fn request_bare_token_from_authorization() {
        let x = reg(&[rq(|c| {
            c.headers = hdr("Authorization", "Bearer rawtoken987654")
        })]);
        assert_eq!(
            x.redact("token rawtoken987654 found"),
            "token [REDACTED] found"
        );
    }
    #[test]
    fn request_non_sensitive_header_untouched() {
        let x = reg(&[rq(|c| c.headers = hdr("Content-Type", "application/json"))]);
        assert_eq!(
            x.redact("Content-Type: application/json"),
            "Content-Type: application/json"
        );
    }
    #[test]
    fn request_multiple_requests() {
        let tok = |t: &str| {
            rq(|c| {
                c.auth = Some(AuthConfig {
                    auth_type: "bearer".into(),
                    token: Some(t.into()),
                    ..Default::default()
                })
            })
        };
        let x = reg(&[tok("tokenAAA"), tok("tokenBBB")]);
        assert_eq!(
            x.redact("a=tokenAAA b=tokenBBB"),
            "a=[REDACTED] b=[REDACTED]"
        );
    }
    #[test]
    fn request_tokens_sharing_a_prefix_are_both_registered() {
        // TS keys secrets by the first 8 chars, so the second overwrote the
        // first; we key by value.
        let tok = |t: &str| {
            rq(|c| {
                c.auth = Some(AuthConfig {
                    auth_type: "bearer".into(),
                    token: Some(t.into()),
                    ..Default::default()
                })
            })
        };
        let x = reg(&[tok("samepref-1"), tok("samepref-2")]);
        assert_eq!(x.redact("samepref-1 samepref-2"), "[REDACTED] [REDACTED]");
    }
    #[test]
    fn summary_json_is_redacted() {
        let x = reg(&[rq(|c| {
            c.auth = Some(AuthConfig {
                auth_type: "bearer".into(),
                token: Some("json-secret-token".into()),
                ..Default::default()
            })
        })]);
        let s = serde_json::to_string_pretty(
            &serde_json::json!({"request": {"auth": {"token": "json-secret-token"}}}),
        )
        .unwrap();
        let red = x.redact(&s);
        assert!(!red.contains("json-secret-token"));
        assert!(red.contains("[REDACTED]"));
    }

    // --- env vars ---
    fn vars(p: &[(&str, &str)]) -> IndexMap<String, String> {
        p.iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }
    #[test]
    fn from_env_vars_uses_secret_prefix_only() {
        let x = Redactor::from_env_vars(
            &vars(&[
                ("SECRET_A", "alpha-value"),
                ("PUBLIC", "pubvalue"),
                ("SECRET_EMPTY", ""),
            ]),
            true,
        );
        assert_eq!(x.secret_count(), 1);
        assert_eq!(x.redact("alpha-value pubvalue"), "[REDACTED] pubvalue");
    }
    #[test]
    fn from_env_vars_disabled_registers_nothing_but_patterns_stay_on() {
        // TS: --no-redact / env.redactSecrets=false skip explicit secrets
        // only; pattern redaction stays on.
        let x = Redactor::from_env_vars(&vars(&[("SECRET_A", "alpha-value")]), false);
        assert!(!x.has_secrets());
        assert_eq!(x.redact("alpha-value"), "alpha-value");
        assert_eq!(x.redact("AKIAIOSFODNN7EXAMPLE"), "[REDACTED]");
    }

    // --- edge cases ---
    #[test]
    fn edge_cases() {
        let x = r(&["secret"]);
        assert_eq!(x.redact(""), "");
        assert_eq!(x.redact("   \n\t  "), "   \n\t  ");
        let re = r(&["secret.*+?^${}()|[]\\"]);
        assert_eq!(
            re.redact("value: secret.*+?^${}()|[]\\"),
            "value: [REDACTED]"
        );
        assert_eq!(
            r(&["пароль123"]).redact("password: пароль123"),
            "password: [REDACTED]"
        );
        let long = format!("{}secret{}", "prefix".repeat(10000), "suffix".repeat(10000));
        let red = x.redact(&long);
        assert!(red.contains("[REDACTED]") && !red.contains("secret"));
    }
}
