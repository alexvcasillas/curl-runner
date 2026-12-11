//! Response body that parses its JSON on first read.
//!
//! Most runs never look at a body (no `expect.body`, `store`, snapshot,
//! diff, or body output), so the text is kept as received and parsed only
//! when something derefs it. Reads see exactly what an eager parse gave:
//! TS `parseResponseBody` with JS number semantics.

use super::Json;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;
use std::ops::{Deref, DerefMut};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

/// A response body: JSON text awaiting its parse, or a settled value.
/// Derefs to the [`Json`] value, parsing on first access. Only one form is
/// held at a time: the parse moves the text out, even through `&self`.
pub struct Body {
    /// Trimmed text that looks like JSON; empty once settled (or while the
    /// first read parses it).
    text: Mutex<String>,
    value: OnceLock<Json>,
}

impl Body {
    /// Body as TS sees it: UTF-8 (lossy), JS-trimmed, then JSON when the
    /// content type says so or it looks like JSON, else a string. Only the
    /// JSON parse is deferred.
    pub fn from_bytes(bytes: Vec<u8>, content_type: Option<&str>) -> Self {
        let text = match String::from_utf8(bytes) {
            Ok(s) => s,
            Err(e) => String::from_utf8_lossy(e.as_bytes()).into_owned(),
        };
        let text = trim_owned(text);
        let json_ct = content_type.is_some_and(|ct| ct.contains("application/json"));
        if !text.is_empty() && (json_ct || text.starts_with('{') || text.starts_with('[')) {
            Body::lazy(text)
        } else {
            Body::from(Json::String(text))
        }
    }

    fn lazy(text: String) -> Self {
        Body {
            text: Mutex::new(text),
            value: OnceLock::new(),
        }
    }

    fn text(&self) -> MutexGuard<'_, String> {
        self.text.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The value, parsing the text on first call (which frees the text).
    pub fn get(&self) -> &Json {
        self.value
            .get_or_init(|| parse_owned(std::mem::take(&mut *self.text())))
    }

    /// The value for in-place edits, parsing first if needed.
    pub fn get_mut(&mut self) -> &mut Json {
        if self.value.get().is_none() {
            let text = self.text.get_mut().unwrap_or_else(PoisonError::into_inner);
            self.value = OnceLock::from(parse_owned(std::mem::take(text)));
        }
        self.value.get_mut().expect("set above")
    }

    /// Whether the JSON text has been parsed (or there was none to parse).
    pub fn is_parsed(&self) -> bool {
        self.value.get().is_some()
    }

    /// The value, by move (parses unless already parsed).
    pub fn into_json(mut self) -> Json {
        match self.value.take() {
            Some(v) => v,
            None => parse_owned(std::mem::take(
                self.text.get_mut().unwrap_or_else(PoisonError::into_inner),
            )),
        }
    }

    /// Bytes of unparsed text still held.
    #[cfg(test)]
    fn held_text_len(&self) -> usize {
        self.text().len()
    }
}

/// Trim JS whitespace in place, reusing the allocation.
fn trim_owned(mut s: String) -> String {
    use crate::jsval::is_js_space;
    let end = s.trim_end_matches(is_js_space).len();
    s.truncate(end);
    let start = s.len() - s.trim_start_matches(is_js_space).len();
    s.drain(..start);
    s
}

fn try_parse(text: &str) -> Option<Json> {
    let mut v = serde_json::from_str::<Json>(text).ok()?;
    js_numbers(&mut v);
    Some(v)
}

fn parse_owned(text: String) -> Json {
    try_parse(&text).unwrap_or(Json::String(text))
}

/// JS has one number type: whole floats become integers (`2.0` -> `2`).
/// Rewrites in place.
fn js_numbers(v: &mut Json) {
    match v {
        Json::Number(n) if n.is_f64() => {
            if let Some(f) = n.as_f64()
                && f.fract() == 0.0
                && f.abs() < 9.007_199_254_740_992e15
            {
                *v = Json::from(f as i64);
            }
        }
        Json::Array(a) => a.iter_mut().for_each(js_numbers),
        Json::Object(o) => o.values_mut().for_each(js_numbers),
        _ => {}
    }
}

impl From<Json> for Body {
    fn from(v: Json) -> Self {
        Body {
            text: Mutex::default(),
            value: OnceLock::from(v),
        }
    }
}

impl Deref for Body {
    type Target = Json;
    fn deref(&self) -> &Json {
        self.get()
    }
}

impl DerefMut for Body {
    fn deref_mut(&mut self) -> &mut Json {
        self.get_mut()
    }
}

impl Clone for Body {
    fn clone(&self) -> Self {
        if let Some(v) = self.value.get() {
            return Body::from(v.clone());
        }
        let text = self.text();
        match self.value.get() {
            Some(v) => Body::from(v.clone()),
            // Empty unparsed text only while another read parses it (lazy
            // bodies always have text): wait for that value.
            None if text.is_empty() => {
                drop(text);
                Body::from(self.get().clone())
            }
            None => Body::lazy(text.clone()),
        }
    }
}

impl PartialEq for Body {
    fn eq(&self, other: &Self) -> bool {
        self.get() == other.get()
    }
}

impl PartialEq<Json> for Body {
    fn eq(&self, other: &Json) -> bool {
        self.get() == other
    }
}

impl fmt::Debug for Body {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self.get(), f)
    }
}

impl Serialize for Body {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.get().serialize(s)
    }
}

impl<'de> Deserialize<'de> for Body {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Json::deserialize(d).map(Body::from)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn body(s: &str, ct: Option<&str>) -> Body {
        Body::from_bytes(s.as_bytes().to_vec(), ct)
    }

    #[test]
    fn json_text_waits_for_first_read() {
        let b = body("{\"x\":1}", None);
        assert!(!b.is_parsed());
        assert_eq!(*b, json!({"x": 1}));
        assert!(b.is_parsed());
    }

    #[test]
    fn plain_text_needs_no_parse() {
        let b = body("hello", Some("text/plain"));
        assert!(b.is_parsed());
        assert_eq!(*b, json!("hello"));
    }

    #[test]
    fn clone_of_unparsed_stays_unparsed() {
        let b = body("[1]", None);
        let c = b.clone();
        assert!(!b.is_parsed() && !c.is_parsed());
        assert_eq!(b, c);
    }

    #[test]
    fn whole_floats_become_integers_at_any_depth() {
        let b = body("{\"a\":[1.0,{\"b\":2.5,\"c\":3e2}],\"d\":-0.0}", None);
        assert_eq!(
            b.into_json(),
            json!({"a": [1, {"b": 2.5, "c": 300}], "d": 0})
        );
    }

    #[test]
    fn invalid_json_is_its_text() {
        assert_eq!(body("{oops", None).into_json(), json!("{oops"));
        assert_eq!(*body("{oops", None), json!("{oops"));
    }

    #[test]
    fn trims_without_losing_text() {
        assert_eq!(body("  [1]\n", None).into_json(), json!([1]));
        assert_eq!(body("\u{feff} x \u{a0}", None).into_json(), json!("x"));
    }

    #[test]
    fn body_is_send_and_sync() {
        fn check<T: Send + Sync>() {}
        check::<Body>();
    }

    #[test]
    fn a_shared_read_keeps_only_the_value() {
        let b = body("{\"k\":true}", None);
        assert!(b.held_text_len() > 0);
        assert_eq!(*b, json!({"k": true}));
        assert_eq!(b.held_text_len(), 0, "text freed once parsed");
        assert_eq!(b.clone().into_json(), json!({"k": true}));
    }

    #[test]
    fn invalid_json_read_keeps_one_copy() {
        let b = body("{oops", None);
        assert_eq!(*b, json!("{oops"));
        assert_eq!(b.held_text_len(), 0);
    }

    #[test]
    fn concurrent_reads_and_clones_agree() {
        let b = std::sync::Arc::new(body("[1,2.0,{\"a\":3}]", None));
        let want = json!([1, 2, {"a": 3}]);
        let threads: Vec<_> = (0..8)
            .map(|i| {
                let b = b.clone();
                std::thread::spawn(move || {
                    if i % 2 == 0 {
                        b.get().clone()
                    } else {
                        (*b).clone().into_json()
                    }
                })
            })
            .collect();
        for t in threads {
            assert_eq!(t.join().unwrap(), want);
        }
        assert_eq!(b.held_text_len(), 0);
    }

    #[test]
    fn trims_js_whitespace_on_both_sides() {
        assert_eq!(trim_owned("\u{feff}\u{a0} {} \n".into()), "{}");
        assert_eq!(trim_owned("x \t".into()), "x");
        assert_eq!(trim_owned("\u{2028}é".into()), "é");
        assert_eq!(trim_owned("  ".into()), "");
        assert_eq!(trim_owned("ok".into()), "ok");
    }

    #[test]
    fn edits_in_place_after_parsing() {
        let mut b = body("{\"a\":1}", None);
        b.get_mut()["a"] = json!(2);
        assert!(b.is_parsed());
        assert_eq!(*b, json!({"a": 2}));
    }

    #[test]
    fn serializes_as_the_parsed_value() {
        let b = body("{\"z\":1,\"a\":2.0}", None);
        assert_eq!(serde_json::to_string(&b).unwrap(), "{\"z\":1,\"a\":2}");
        let back: Body = serde_json::from_str("null").unwrap();
        assert_eq!(back, Json::Null);
    }
}
