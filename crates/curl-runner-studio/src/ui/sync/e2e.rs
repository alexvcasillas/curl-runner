//! End-to-end sync harness: the studio's real `HttpBackend` (libcurl, the
//! real `curl-runner-cloud-client`) against a real curl-runner server, for
//! two checkout folders (members A and B) of one Cloud collection.
//!
//! Ignored by default and a no-op without `E2E_SYNC_SERVER`. Setup and run:
//! see `scripts/e2e-sync/setup.sh`.
//!
//! ```sh
//! scripts/e2e-sync/setup.sh > e2e.env   # server + two members + a team
//! scripts/e2e-sync/run.sh e2e.env       # = cargo test ... ui::sync::e2e -- --ignored
//! ```
//!
//! What is real: `HttpBackend::{create_collection, sync, publish,
//! remote_collection}`, the folder scan (`scan_sync_files`), `outgoing`,
//! `deleted_of`, `really_gone`, `apply_pulled`, `resolve_on_disk` and the
//! persisted base (`sync_base`). What is mirrored: the workspace glue that
//! sits between them (`Workspace::run_sync` / `sync_done` / `settle` in
//! `ui/sync.rs` and `ui/conflict_view.rs`), because it needs a GPUI window.
//! [`Checkout::sync`] and [`Checkout::resolve`] copy that glue line by line.

use super::{
    Applied, SyncBase, SyncReport, apply_pulled, deleted_of, outgoing, pending_of, really_gone,
    verdict,
};
use crate::model::backend::http::HttpBackend;
use crate::model::backend::{
    Backend, BackendError, CollectionKey, CollectionSource, Conflict, Server, SyncFile,
    scan_sync_files,
};
use crate::model::conflict::{Choice, resolve_on_disk};
use crate::model::publish::CloudLink;
use crate::model::secrets::MemorySecrets;
use crate::model::sessions::{MemorySessions, SessionStore};
use crate::model::sync_base;
use curl_runner_cloud_client::Client;
use futures::executor::block_on;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

struct Env {
    server: String,
    team: String,
    token_a: String,
    token_b: String,
}

fn env() -> Option<Env> {
    let get = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
    let Some(server) = get("E2E_SYNC_SERVER") else {
        eprintln!("skipped: set E2E_SYNC_SERVER (see scripts/e2e-sync/setup.sh)");
        return None;
    };
    Some(Env {
        server,
        team: get("E2E_SYNC_TEAM")?,
        token_a: get("E2E_SYNC_SESSION_A")?,
        token_b: get("E2E_SYNC_SESSION_B")?,
    })
}

/// A unique slug per scenario and run.
fn slug(name: &str) -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let t = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis()
        % 10_000_000;
    format!("{name}-{t}")
}

/// Soft assertions: every failed check is listed, then the scenario fails.
#[derive(Default)]
struct Checks(Vec<String>);

impl Checks {
    fn ok(&mut self, cond: bool, what: impl std::fmt::Display) {
        if !cond {
            eprintln!("  FAIL: {what}");
            self.0.push(what.to_string());
        }
    }
    fn eq<T: PartialEq + std::fmt::Debug>(&mut self, got: T, want: T, what: &str) {
        let same = got == want;
        self.ok(same, format!("{what}: got {got:?}, want {want:?}"));
    }
    fn finish(self, name: &str) {
        if self.0.is_empty() {
            eprintln!("PASS {name}");
        } else {
            panic!(
                "{name}: {} check(s) failed:\n- {}",
                self.0.len(),
                self.0.join("\n- ")
            );
        }
    }
}

/// One member's checkout of one collection: a folder, its sync base and its
/// own `HttpBackend` signed in with that member's session.
struct Checkout {
    who: &'static str,
    root: tempfile::TempDir,
    state: tempfile::TempDir,
    backend: HttpBackend,
    sessions: Arc<MemorySessions>,
    token: String,
    key: CollectionKey,
    base: SyncBase,
    /// Server URL the backend talks to now (a test can point it elsewhere).
    server: String,
}

impl Checkout {
    fn new(who: &'static str, env: &Env, slug: &str) -> Checkout {
        let state = tempfile::tempdir().unwrap();
        let sessions = Arc::new(MemorySessions::new(
            MemorySecrets::default(),
            Some(state.path()),
        ));
        let token = if who == "A" {
            &env.token_a
        } else {
            &env.token_b
        };
        let backend = HttpBackend::open(Some(state.path()), sessions.clone());
        let mut c = Checkout {
            who,
            root: tempfile::tempdir().unwrap(),
            state,
            backend,
            sessions,
            token: token.clone(),
            key: CollectionKey {
                id: format!("e2e-{slug}-{who}"),
                name: slug.to_string(),
                cloud: Some(CloudLink {
                    server: env.server.clone(),
                    team: env.team.clone(),
                    slug: slug.to_string(),
                }),
            },
            base: SyncBase::default(),
            server: String::new(),
        };
        c.point_at(&env.server);
        c
    }

    /// Talk to `server` from now on (same session, same folder and base).
    fn point_at(&mut self, server: &str) {
        self.sessions.set(server, &self.token).unwrap();
        block_on(self.backend.set_server(Server::SelfHosted {
            url: server.to_string(),
        }))
        .unwrap();
        self.key.cloud.as_mut().unwrap().server = server.to_string();
        self.server = server.to_string();
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.root.path().join(rel)
    }

    fn write(&self, rel: &str, text: &str) {
        let p = self.path(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    fn write_bytes(&self, rel: &str, bytes: &[u8]) {
        let p = self.path(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, bytes).unwrap();
    }

    fn remove(&self, rel: &str) {
        std::fs::remove_file(self.path(rel)).unwrap();
    }

    fn rename(&self, from: &str, to: &str) {
        let p = self.path(to);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::rename(self.path(from), p).unwrap();
    }

    fn read(&self, rel: &str) -> Option<String> {
        std::fs::read_to_string(self.path(rel)).ok()
    }

    /// Every visible YAML file on disk (what the studio would list),
    /// keyed by `/` path.
    fn disk(&self) -> BTreeMap<String, String> {
        fn walk(dir: &Path, root: &Path, out: &mut BTreeMap<String, String>) {
            let Ok(rd) = std::fs::read_dir(dir) else {
                return;
            };
            for e in rd.flatten() {
                let p = e.path();
                if e.file_name().to_string_lossy().starts_with('.') {
                    continue;
                }
                if p.is_dir() {
                    walk(&p, root, out);
                } else if let Ok(t) = std::fs::read_to_string(&p) {
                    let rel = p.strip_prefix(root).unwrap();
                    let key = rel
                        .components()
                        .map(|c| c.as_os_str().to_string_lossy().into_owned())
                        .collect::<Vec<_>>()
                        .join("/");
                    out.insert(key, t);
                }
            }
        }
        let mut out = BTreeMap::new();
        walk(self.root.path(), self.root.path(), &mut out);
        out
    }

    fn create_on_server(&self) -> Result<(), BackendError> {
        let l = self.key.cloud.as_ref().unwrap();
        block_on(self.backend.create_collection(&l.team, &l.slug, &l.slug))
    }

    /// Changes waiting (the footer's count): changed files + deletions.
    fn pending(&self) -> usize {
        let scan = scan_sync_files(self.root.path());
        let held: HashSet<PathBuf> = self.base.conflicts.iter().map(|c| c.rel.clone()).collect();
        pending_of(&scan, &self.base, &held, true)
    }

    fn conflicts(&self) -> &[Conflict] {
        &self.base.conflicts
    }

    /// One sync, as `Workspace::run_sync` then `sync_done`. `confirmed` is
    /// `Sync now` after the footer said every file was removed.
    fn sync_with(&mut self, confirmed: bool) -> Result<SyncReport, BackendError> {
        let root = self.root.path().to_path_buf();
        let scan = scan_sync_files(&root);
        match verdict(&scan, &self.base) {
            super::Verdict::Ok => {}
            super::Verdict::Emptied if confirmed => {}
            refused => {
                return Err(BackendError::Invalid(format!("refused: {refused:?}")));
            }
        }
        let deleted = really_gone(&root, deleted_of(&scan, &self.base));
        let files = outgoing(scan.files, &self.base);
        let sent: HashMap<PathBuf, String> = files
            .iter()
            .map(|f| (f.rel.clone(), f.hash.clone()))
            .collect();
        let report = block_on(self.backend.sync(&self.key, &files, &deleted))?;
        let applied = if !report.pulled.is_empty() || !report.deleted.is_empty() {
            apply_pulled(&root, &report, &sent, &self.base, self.who)
        } else {
            Applied::default()
        };
        // sync_done, Ok branch.
        let mut conflicts = report.conflicts.clone();
        let held: Vec<PathBuf> = applied.conflicts.iter().map(|c| c.rel.clone()).collect();
        for c in applied.conflicts {
            if !conflicts.iter().any(|s| s.rel == c.rel) {
                conflicts.push(c);
            }
        }
        let keep: HashSet<PathBuf> = conflicts
            .iter()
            .map(|c| c.rel.clone())
            .chain(applied.errors.iter().cloned())
            .collect();
        for (rel, hash) in sent {
            if !keep.contains(&rel) {
                self.base.files.insert(rel, hash);
            }
        }
        for d in deleted.iter().filter(|d| !keep.contains(&d.rel)) {
            self.base.files.remove(&d.rel);
        }
        for rel in applied.removed.iter().filter(|r| !keep.contains(*r)) {
            self.base.files.remove(rel);
        }
        for (rel, hash) in &applied.written {
            self.base.files.insert(rel.clone(), hash.clone());
        }
        self.base.conflicts = conflicts;
        self.base.held = held;
        self.save_base();
        Ok(report)
    }

    fn sync(&mut self) -> Result<SyncReport, BackendError> {
        self.sync_with(false)
    }

    fn save_base(&self) {
        sync_base::save(Some(self.state.path()), &self.key.id, &self.base).unwrap();
    }

    /// The conflict screen's choice, as `resolve_shown` then `settle`, then
    /// the sync the studio runs once the last conflict is settled.
    fn resolve(&mut self, rel: &str, choice: Choice) -> Result<(), String> {
        let c = self
            .base
            .conflicts
            .iter()
            .find(|c| c.rel == Path::new(rel))
            .cloned()
            .ok_or("no such conflict")?;
        let r = resolve_on_disk(self.root.path(), &c, choice).map_err(|e| e.to_string())?;
        if let Some(push) = r.push.clone() {
            use crate::model::conflict::Push;
            let (files, gone) = match push {
                Push::File(f) => (vec![f], Vec::new()),
                Push::Delete(d) => (Vec::new(), vec![d]),
            };
            let report =
                block_on(self.backend.sync(&self.key, &files, &gone)).map_err(|e| e.to_string())?;
            if report.conflicts.iter().any(|x| x.rel == c.rel) {
                return Err("changed again on the server".into());
            }
        }
        match r.base {
            Some(h) => self.base.files.insert(c.rel.clone(), h),
            None => self.base.files.remove(&c.rel),
        };
        self.base.conflicts.retain(|x| x.rel != c.rel);
        self.base.held.retain(|x| *x != c.rel);
        self.save_base();
        if self.base.conflicts.is_empty() {
            self.sync().map_err(|e| e.to_string())?;
        }
        Ok(())
    }
}

/// The server's view through the real client, as member A.
struct Server_ {
    client: Client,
    team: String,
    slug: String,
}

impl Server_ {
    fn new(env: &Env, slug: &str) -> Server_ {
        Server_ {
            client: Client::new(&env.server, Some(env.token_a.clone())),
            team: env.team.clone(),
            slug: slug.to_string(),
        }
    }
    fn row(&self) -> Option<curl_runner_cloud_client::CollectionRow> {
        self.client
            .collections(&self.team)
            .unwrap()
            .into_iter()
            .find(|r| r.slug == self.slug)
    }
    fn version(&self) -> u32 {
        self.row().and_then(|r| r.current_version).unwrap_or(0)
    }
    fn files(&self) -> BTreeMap<String, String> {
        match self.version() {
            0 => BTreeMap::new(),
            n => self
                .client
                .version_files(&self.team, &self.slug, n)
                .unwrap()
                .into_iter()
                .map(|f| (f.path, f.text))
                .collect(),
        }
    }
}

fn map(items: &[(&str, &str)]) -> BTreeMap<String, String> {
    items
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

/// Both members' folders and the server hold exactly `want`.
fn all_equal(
    c: &mut Checks,
    a: &Checkout,
    b: &Checkout,
    s: &Server_,
    want: &BTreeMap<String, String>,
) {
    c.eq(&a.disk(), want, "A's files");
    c.eq(&b.disk(), want, "B's files");
    c.eq(&s.files(), want, "server files");
}

fn rig(name: &str) -> Option<(Env, String)> {
    let env = env()?;
    let slug = slug(name);
    eprintln!("== {name} ({slug})");
    Some((env, slug))
}

/// A on a new local collection with `files`, created and synced; B opened
/// it into an empty folder and pulled.
fn two_synced(env: &Env, slug: &str, files: &[(&str, &str)]) -> (Checkout, Checkout, Server_) {
    let mut a = Checkout::new("A", env, slug);
    for (p, t) in files {
        a.write(p, t);
    }
    a.create_on_server().expect("create");
    a.sync().expect("A first sync");
    let mut b = Checkout::new("B", env, slug);
    b.sync().expect("B first sync");
    (a, b, Server_::new(env, slug))
}

const A1: &str = "request:\n  name: a\n  url: https://example.test/a\n  method: GET\n";
const B1: &str = "request:\n  name: b\n  url: https://example.test/b\n  method: GET\n";

#[test]
#[ignore = "needs a running server; see scripts/e2e-sync/setup.sh"]
fn e2e_sync_01_first_sync_creates_and_b_pulls() {
    let Some((env, slug)) = rig("s1") else { return };
    let mut c = Checks::default();
    let mut a = Checkout::new("A", &env, &slug);
    a.write("a.yaml", A1);
    a.write("rates/b.yaml", B1);
    let s = Server_::new(&env, &slug);
    c.ok(s.row().is_none(), "no collection on the server before");
    a.create_on_server().expect("create");
    let row = s.row().expect("row after create");
    c.eq(
        format!("{:?}", row.source),
        "Some(Cloud)".to_string(),
        "source after create",
    );
    let r = a.sync().expect("A sync");
    c.eq(r.pushed, 2, "A pushed");
    c.eq(s.version(), 1, "server version");
    c.eq(a.pending(), 0, "A pending after sync");
    let mut b = Checkout::new("B", &env, &slug);
    let r = b.sync().expect("B sync");
    c.eq(r.pulled.len(), 2, "B pulled");
    all_equal(
        &mut c,
        &a,
        &b,
        &s,
        &map(&[("a.yaml", A1), ("rates/b.yaml", B1)]),
    );
    c.eq(b.pending(), 0, "B pending after pull");
    let r = b.sync().unwrap();
    c.ok(
        r.pushed == 0 && r.pulled.is_empty() && r.conflicts.is_empty(),
        "B second sync is a no-op",
    );
    let r = a.sync().unwrap();
    c.ok(
        r.pushed == 0 && r.pulled.is_empty() && r.conflicts.is_empty(),
        "A second sync is a no-op",
    );
    c.eq(s.version(), 1, "no spurious versions");
    let remote = block_on(a.backend.remote_collection(&env.team, &slug)).unwrap();
    c.eq(
        remote.map(|r| r.source == CollectionSource::Cloud),
        Some(true),
        "remote_collection says Cloud",
    );
    // Creating twice is refused.
    c.ok(a.create_on_server().is_err(), "second create is refused");
    c.finish("s1");
}

#[test]
#[ignore = "needs a running server; see scripts/e2e-sync/setup.sh"]
fn e2e_sync_02_edit_one_file_propagates() {
    let Some((env, slug)) = rig("s2") else { return };
    let mut c = Checks::default();
    let (mut a, mut b, s) = two_synced(&env, &slug, &[("a.yaml", A1), ("b.yaml", B1)]);
    let a2 = "request:\n  name: a2\n  url: https://example.test/a2\n";
    a.write("a.yaml", a2);
    c.eq(a.pending(), 1, "A pending after edit");
    let r = a.sync().unwrap();
    c.eq(r.pushed, 1, "A pushed");
    c.eq(s.version(), 2, "server v2");
    c.eq(b.pending(), 0, "B pending (nothing local)");
    let r = b.sync().unwrap();
    c.eq(r.pulled.len(), 1, "B pulled one");
    all_equal(&mut c, &a, &b, &s, &map(&[("a.yaml", a2), ("b.yaml", B1)]));
    c.eq(s.version(), 2, "B's pull makes no version");
    c.finish("s2");
}

#[test]
#[ignore = "needs a running server; see scripts/e2e-sync/setup.sh"]
fn e2e_sync_03_different_files_both_edited() {
    let Some((env, slug)) = rig("s3") else { return };
    let mut c = Checks::default();
    let (mut a, mut b, s) = two_synced(&env, &slug, &[("a.yaml", A1), ("b.yaml", B1)]);
    a.write("a.yaml", "a: edited by A\n");
    b.write("b.yaml", "b: edited by B\n");
    a.sync().unwrap();
    let r = b.sync().unwrap();
    c.ok(r.conflicts.is_empty(), "no conflict");
    c.eq((r.pushed, r.pulled.len()), (1, 1), "B pushes b and pulls a");
    a.sync().unwrap();
    all_equal(
        &mut c,
        &a,
        &b,
        &s,
        &map(&[
            ("a.yaml", "a: edited by A\n"),
            ("b.yaml", "b: edited by B\n"),
        ]),
    );
    c.eq(s.version(), 3, "server version");
    c.finish("s3");
}

/// Same file edited on both sides; A syncs first, B hits the conflict and
/// resolves it with `choice`. Returns the (a, b, server) afterwards.
fn conflicted(env: &Env, slug: &str, c: &mut Checks) -> (Checkout, Checkout, Server_) {
    let (mut a, mut b, s) = two_synced(env, slug, &[("a.yaml", A1), ("b.yaml", B1)]);
    a.write("a.yaml", "a: A's edit\n");
    b.write("a.yaml", "a: B's edit\n");
    a.sync().unwrap();
    let v = s.version();
    let r = b.sync().unwrap();
    c.eq(r.conflicts.len(), 1, "B gets one conflict");
    if let Some(x) = r.conflicts.first() {
        c.eq(x.server.as_str(), "a: A's edit\n", "conflict: server text");
        c.eq(x.local.as_str(), "a: B's edit\n", "conflict: local text");
        c.eq(
            x.server_author.as_str(),
            "alice@e2e.test",
            "conflict: server author",
        );
        c.ok(
            !x.server_deleted && !x.local_deleted,
            "conflict: nobody deleted",
        );
        c.ok(
            (chrono::Utc::now() - x.server_at).num_seconds().abs() < 120,
            format!("conflict: server_at is recent ({})", x.server_at),
        );
    }
    c.eq(
        b.read("a.yaml").as_deref(),
        Some("a: B's edit\n"),
        "B's file kept on conflict",
    );
    c.eq(s.version(), v, "server unchanged by the conflicting sync");
    c.eq(
        s.files().get("a.yaml").map(String::as_str),
        Some("a: A's edit\n"),
        "server keeps A's text",
    );
    // A conflicting sync again stays a conflict and does not clobber.
    let again = b.sync().unwrap();
    c.eq(again.conflicts.len(), 1, "still one conflict next sync");
    c.eq(
        b.read("a.yaml").as_deref(),
        Some("a: B's edit\n"),
        "B's file kept after second sync",
    );
    (a, b, s)
}

#[test]
#[ignore = "needs a running server; see scripts/e2e-sync/setup.sh"]
fn e2e_sync_04a_conflict_keep_mine() {
    let Some((env, slug)) = rig("s4a") else {
        return;
    };
    let mut c = Checks::default();
    let (mut a, mut b, s) = conflicted(&env, &slug, &mut c);
    b.resolve("a.yaml", Choice::KeepMine).expect("keep mine");
    c.ok(b.conflicts().is_empty(), "no conflicts left");
    c.eq(
        s.files().get("a.yaml").map(String::as_str),
        Some("a: B's edit\n"),
        "server has B's text",
    );
    let r = b.sync().unwrap();
    c.ok(
        r.pushed == 0 && r.pulled.is_empty() && r.conflicts.is_empty(),
        "following B sync is clean",
    );
    a.sync().unwrap();
    all_equal(
        &mut c,
        &a,
        &b,
        &s,
        &map(&[("a.yaml", "a: B's edit\n"), ("b.yaml", B1)]),
    );
    c.finish("s4a");
}

#[test]
#[ignore = "needs a running server; see scripts/e2e-sync/setup.sh"]
fn e2e_sync_04b_conflict_take_theirs() {
    let Some((env, slug)) = rig("s4b") else {
        return;
    };
    let mut c = Checks::default();
    let (mut a, mut b, s) = conflicted(&env, &slug, &mut c);
    let v = s.version();
    b.resolve("a.yaml", Choice::TakeTheirs)
        .expect("take theirs");
    c.eq(
        b.read("a.yaml").as_deref(),
        Some("a: A's edit\n"),
        "B has A's text",
    );
    c.eq(s.version(), v, "nothing pushed");
    let r = b.sync().unwrap();
    c.ok(
        r.pushed == 0 && r.pulled.is_empty() && r.conflicts.is_empty(),
        "following B sync is clean",
    );
    a.sync().unwrap();
    all_equal(
        &mut c,
        &a,
        &b,
        &s,
        &map(&[("a.yaml", "a: A's edit\n"), ("b.yaml", B1)]),
    );
    c.finish("s4b");
}

#[test]
#[ignore = "needs a running server; see scripts/e2e-sync/setup.sh"]
fn e2e_sync_04c_conflict_keep_both() {
    let Some((env, slug)) = rig("s4c") else {
        return;
    };
    let mut c = Checks::default();
    let (mut a, mut b, s) = conflicted(&env, &slug, &mut c);
    b.resolve("a.yaml", Choice::KeepBoth).expect("keep both");
    c.eq(
        b.read("a.yaml").as_deref(),
        Some("a: B's edit\n"),
        "B keeps its text",
    );
    c.eq(
        b.read("a.server.yaml").as_deref(),
        Some("a: A's edit\n"),
        "A's text beside it",
    );
    let r = b.sync().unwrap();
    c.ok(r.conflicts.is_empty(), "following B sync has no conflict");
    a.sync().unwrap();
    let want = map(&[
        ("a.yaml", "a: B's edit\n"),
        ("a.server.yaml", "a: A's edit\n"),
        ("b.yaml", B1),
    ]);
    all_equal(&mut c, &a, &b, &s, &want);
    let r = b.sync().unwrap();
    c.ok(
        r.pushed == 0 && r.pulled.is_empty() && r.conflicts.is_empty(),
        "then clean",
    );
    c.finish("s4c");
}

#[test]
#[ignore = "needs a running server; see scripts/e2e-sync/setup.sh"]
fn e2e_sync_05a_delete_untouched_file() {
    let Some((env, slug)) = rig("s5a") else {
        return;
    };
    let mut c = Checks::default();
    let (mut a, mut b, s) = two_synced(&env, &slug, &[("a.yaml", A1), ("b.yaml", B1)]);
    a.remove("b.yaml");
    c.eq(a.pending(), 1, "A pending (the deletion)");
    let r = a.sync().unwrap();
    c.eq(r.pushed, 1, "deletion counted as pushed");
    let r = b.sync().unwrap();
    c.eq(r.deleted.len(), 1, "B told to delete one");
    all_equal(&mut c, &a, &b, &s, &map(&[("a.yaml", A1)]));
    let r = b.sync().unwrap();
    c.ok(
        r.pushed == 0 && r.pulled.is_empty() && r.deleted.is_empty(),
        "B next sync no-op",
    );
    c.finish("s5a");
}

#[test]
#[ignore = "needs a running server; see scripts/e2e-sync/setup.sh"]
fn e2e_sync_05b_delete_vs_edit_deleter_first() {
    let Some((env, slug)) = rig("s5b") else {
        return;
    };
    let mut c = Checks::default();
    let (mut a, mut b, s) = two_synced(&env, &slug, &[("a.yaml", A1), ("b.yaml", B1)]);
    a.remove("b.yaml");
    b.write("b.yaml", "b: B's edit\n");
    a.sync().unwrap();
    let r = b.sync().unwrap();
    c.eq(r.conflicts.len(), 1, "B gets a conflict");
    c.ok(
        r.conflicts.first().is_some_and(|x| x.server_deleted),
        "server_deleted",
    );
    c.eq(
        b.read("b.yaml").as_deref(),
        Some("b: B's edit\n"),
        "B's edit kept",
    );
    // Keep mine re-creates it on the server.
    b.resolve("b.yaml", Choice::KeepMine).expect("keep mine");
    a.sync().unwrap();
    all_equal(
        &mut c,
        &a,
        &b,
        &s,
        &map(&[("a.yaml", A1), ("b.yaml", "b: B's edit\n")]),
    );
    c.finish("s5b");
}

#[test]
#[ignore = "needs a running server; see scripts/e2e-sync/setup.sh"]
fn e2e_sync_05c_delete_vs_edit_editor_first() {
    // B's edit reaches the server first; then A syncs a deletion of the
    // file B edited. The spec (and the mock) say: a deletion of a file the
    // server changed is a conflict, never a silent loss.
    let Some((env, slug)) = rig("s5c") else {
        return;
    };
    let mut c = Checks::default();
    let (mut a, mut b, s) = two_synced(&env, &slug, &[("a.yaml", A1), ("b.yaml", B1)]);
    a.remove("b.yaml");
    b.write("b.yaml", "b: B's edit\n");
    b.sync().unwrap();
    let r = a.sync().unwrap();
    c.eq(
        r.conflicts.len(),
        1,
        "A's deletion of a server-changed file is a conflict",
    );
    c.ok(
        r.conflicts
            .first()
            .is_some_and(|x| x.local_deleted && !x.server_deleted),
        "local_deleted conflict",
    );
    c.ok(
        s.files()
            .get("b.yaml")
            .is_some_and(|t| t == "b: B's edit\n"),
        "B's edit survives on the server",
    );
    eprintln!("  A's disk after the sync: b.yaml = {:?}", a.read("b.yaml"));
    c.finish("s5c");
}

#[test]
#[ignore = "needs a running server; see scripts/e2e-sync/setup.sh"]
fn e2e_sync_06_same_new_path_different_content() {
    let Some((env, slug)) = rig("s6") else { return };
    let mut c = Checks::default();
    let (mut a, mut b, s) = two_synced(&env, &slug, &[("a.yaml", A1)]);
    a.write("new.yaml", "new: from A\n");
    b.write("new.yaml", "new: from B\n");
    a.sync().unwrap();
    let r = b.sync().unwrap();
    c.eq(r.conflicts.len(), 1, "B gets a conflict on the new path");
    c.eq(
        b.read("new.yaml").as_deref(),
        Some("new: from B\n"),
        "B's file kept",
    );
    c.eq(
        s.files().get("new.yaml").map(String::as_str),
        Some("new: from A\n"),
        "server keeps A's",
    );
    b.resolve("new.yaml", Choice::KeepBoth).expect("keep both");
    a.sync().unwrap();
    b.sync().unwrap();
    all_equal(
        &mut c,
        &a,
        &b,
        &s,
        &map(&[
            ("a.yaml", A1),
            ("new.yaml", "new: from B\n"),
            ("new.server.yaml", "new: from A\n"),
        ]),
    );
    // Identical content on both sides is not a conflict.
    a.write("same.yaml", "same: 1\n");
    b.write("same.yaml", "same: 1\n");
    a.sync().unwrap();
    let r = b.sync().unwrap();
    c.ok(r.conflicts.is_empty(), "identical new file: no conflict");
    c.finish("s6");
}

#[test]
#[ignore = "needs a running server; see scripts/e2e-sync/setup.sh"]
fn e2e_sync_07_rename() {
    let Some((env, slug)) = rig("s7") else { return };
    let mut c = Checks::default();
    let (mut a, mut b, s) = two_synced(&env, &slug, &[("a.yaml", A1), ("b.yaml", B1)]);
    a.rename("a.yaml", "sub/renamed.yaml");
    a.sync().unwrap();
    let r = b.sync().unwrap();
    c.ok(r.conflicts.is_empty(), "no conflict");
    all_equal(
        &mut c,
        &a,
        &b,
        &s,
        &map(&[("sub/renamed.yaml", A1), ("b.yaml", B1)]),
    );
    c.eq(s.version(), 2, "one version for the rename");
    // Rename on A while B edits the old name: B's edit must not be lost.
    a.rename("b.yaml", "b-new.yaml");
    b.write("b.yaml", "b: B edited the old name\n");
    a.sync().unwrap();
    let r = b.sync().unwrap();
    let kept = b.disk().values().any(|t| t == "b: B edited the old name\n");
    c.ok(kept, "B's edit is still on B's disk");
    c.ok(
        !r.conflicts.is_empty(),
        "rename vs edit is reported as a conflict",
    );
    c.finish("s7");
}

#[test]
#[ignore = "needs a running server; see scripts/e2e-sync/setup.sh"]
fn e2e_sync_08a_empty_collection() {
    let Some((env, slug)) = rig("s8a") else {
        return;
    };
    let mut c = Checks::default();
    let mut a = Checkout::new("A", &env, &slug);
    a.create_on_server().unwrap();
    let r = a.sync().expect("sync of an empty folder");
    c.ok(
        r.pushed == 0 && r.pulled.is_empty() && r.conflicts.is_empty(),
        "no-op",
    );
    let mut b = Checkout::new("B", &env, &slug);
    b.sync().expect("B sync of an empty collection");
    let s = Server_::new(&env, &slug);
    c.eq(s.version(), 0, "no version for nothing");
    a.write("a.yaml", A1);
    a.sync().unwrap();
    b.sync().unwrap();
    all_equal(&mut c, &a, &b, &s, &map(&[("a.yaml", A1)]));
    // A deletes its last file: the footer asks for confirmation first.
    a.remove("a.yaml");
    c.ok(
        a.sync().is_err(),
        "emptied folder is refused without Sync now",
    );
    a.sync_with(true).expect("confirmed");
    b.sync().unwrap();
    all_equal(&mut c, &a, &b, &s, &BTreeMap::new());
    c.finish("s8a");
}

#[test]
#[ignore = "needs a running server; see scripts/e2e-sync/setup.sh"]
fn e2e_sync_08b_nested_unicode_crlf() {
    let Some((env, slug)) = rig("s8b") else {
        return;
    };
    let mut c = Checks::default();
    let mut a = Checkout::new("A", &env, &slug);
    let crlf = "request:\r\n  name: crlf\r\n  url: https://example.test\r\n";
    let files: Vec<(String, String)> = vec![
        ("a/b/c/d/deep.yaml".into(), A1.into()),
        ("caf\u{e9}/\u{65e5}\u{672c}.yaml".into(), B1.into()),
        ("with space/my request.yml".into(), A1.into()),
        ("crlf.yaml".into(), crlf.into()),
        ("mixed.yaml".into(), "a: 1\r\nb: 2\nc: 3\r".into()),
        ("empty.yaml".into(), String::new()),
        ("no-newline.yaml".into(), "a: 1".into()),
        ("bom.yaml".into(), "\u{feff}a: 1\n".into()),
        (
            "emoji-\u{1f600}.yaml".into(),
            "x: \u{1f600} \u{0301}\n".into(),
        ),
    ];
    for (p, t) in &files {
        a.write(p, t);
    }
    a.create_on_server().unwrap();
    a.sync().unwrap();
    let mut b = Checkout::new("B", &env, &slug);
    b.sync().unwrap();
    let s = Server_::new(&env, &slug);
    let want: BTreeMap<String, String> = files.into_iter().collect();
    all_equal(&mut c, &a, &b, &s, &want);
    c.eq(b.pending(), 0, "B pending");
    c.eq(a.pending(), 0, "A pending");
    let r = b.sync().unwrap();
    c.ok(
        r.pushed == 0 && r.pulled.is_empty() && r.conflicts.is_empty(),
        "B second sync clean",
    );
    c.finish("s8b");
}

#[test]
#[ignore = "needs a running server; see scripts/e2e-sync/setup.sh"]
fn e2e_sync_08c_size_limits() {
    let Some((env, slug)) = rig("s8c") else {
        return;
    };
    let mut c = Checks::default();
    let mut a = Checkout::new("A", &env, &slug);
    let pad = |n: usize| format!("k: {}\n", "x".repeat(n - 4));
    let exact = pad(1 << 20);
    c.eq(exact.len(), 1 << 20, "fixture is exactly 1 MiB");
    a.write("exact.yaml", &exact);
    a.write("over.yaml", &pad((1 << 20) + 1));
    a.write("small.yaml", A1);
    a.create_on_server().unwrap();
    let r = a.sync().expect("sync with one file over 1 MiB");
    c.eq(
        r.pushed,
        2,
        "exact-limit and small pushed; the over-limit one stays local",
    );
    let s = Server_::new(&env, &slug);
    c.ok(
        s.files().contains_key("exact.yaml"),
        "1 MiB file is on the server",
    );
    c.ok(
        !s.files().contains_key("over.yaml"),
        "over-limit file is not on the server",
    );
    c.eq(a.pending(), 0, "over-limit file is not 'pending' forever");
    // The footer never learns that a file is not syncing: pending is 0.
    let mut b = Checkout::new("B", &env, &slug);
    b.sync().unwrap();
    c.ok(
        b.read("over.yaml").is_none(),
        "B never gets the over-limit file",
    );
    // A synced file grows past the limit: must not be silently dropped or
    // turned into a conflict that can never be resolved.
    a.write("small.yaml", &pad((1 << 20) + 10));
    let r = a.sync().expect("sync after a synced file grew past 1 MiB");
    c.ok(
        r.conflicts.is_empty(),
        format!("grown file: no conflict (got {})", r.conflicts.len()),
    );
    c.eq(
        a.read("small.yaml").map(|t| t.len()),
        Some((1 << 20) + 10),
        "grown file untouched on disk",
    );
    c.eq(a.conflicts().len(), 0, "grown file: no held conflict on A");
    c.finish("s8c");
}

#[test]
#[ignore = "needs a running server; see scripts/e2e-sync/setup.sh"]
fn e2e_sync_08d_bad_files_do_not_block_sync() {
    // Files the studio's scan includes but the server refuses must not take
    // every other file's sync down with them.
    let Some((env, slug)) = rig("s8d") else {
        return;
    };
    let mut c = Checks::default();
    let mut a = Checkout::new("A", &env, &slug);
    a.write("good.yaml", A1);
    a.create_on_server().unwrap();
    a.sync().unwrap();
    for (name, rel, text) in [
        ("colon in name", "a:b.yaml", "x: 1\n"),
        ("question mark in name", "what?.yaml", "x: 1\n"),
        ("trailing space in stem dir", "dir /x.yaml", "x: 1\n"),
        ("reserved device name", "con.yaml", "x: 1\n"),
        ("NUL in text", "has-nul.yaml", "x: 1\0y\n"),
        (
            "path over 512 bytes",
            &format!("{0}/{0}/{0}/{0}/{0}/{0}/x.yaml", "n".repeat(100)),
            "x: 1\n",
        ),
    ] {
        let rel = rel.to_string();
        a.write(&rel, text);
        a.write("another-good.yaml", &format!("g: {name}\n"));
        let r = a.sync();
        c.ok(
            r.is_ok(),
            format!(
                "{name}: sync should still succeed for the other files, got {:?}",
                r.as_ref().err()
            ),
        );
        let s = Server_::new(&env, &slug);
        c.ok(
            s.files().get("another-good.yaml").map(String::as_str) == Some(&format!("g: {name}\n")),
            format!("{name}: the good file reached the server"),
        );
        let _ = std::fs::remove_file(a.path(&rel));
    }
    c.finish("s8d");
}

#[test]
#[ignore = "needs a running server; see scripts/e2e-sync/setup.sh"]
fn e2e_sync_08e_non_utf8_file() {
    let Some((env, slug)) = rig("s8e") else {
        return;
    };
    let mut c = Checks::default();
    let (mut a, mut b, s) = two_synced(&env, &slug, &[("a.yaml", A1), ("latin.yaml", "x: ok\n")]);
    // A's latin.yaml becomes non-UTF-8: unreadable, so neither pushed nor deleted.
    a.write_bytes("latin.yaml", b"x: caf\xe9\n");
    let r = a.sync().expect("sync with an unreadable file");
    c.ok(r.conflicts.is_empty(), "no conflict");
    c.eq(a.read("latin.yaml"), None, "(read_to_string fails on it)");
    c.ok(
        std::fs::read(a.path("latin.yaml")).unwrap() == b"x: caf\xe9\n",
        "bytes untouched on A",
    );
    c.eq(
        s.files().get("latin.yaml").map(String::as_str),
        Some("x: ok\n"),
        "server copy untouched",
    );
    // B edits it and pushes; A's next sync must not overwrite A's bytes silently.
    b.write("latin.yaml", "x: B\n");
    b.sync().unwrap();
    let _ = a.sync();
    c.ok(
        std::fs::read(a.path("latin.yaml")).unwrap() == b"x: caf\xe9\n",
        "A's non-UTF-8 bytes are never overwritten",
    );
    // A brand new non-UTF-8 file never uploads and never blocks.
    a.write_bytes("new-latin.yaml", b"y: \xff\xfe\n");
    c.ok(a.sync().is_ok(), "sync with a new non-UTF-8 file");
    c.ok(!s.files().contains_key("new-latin.yaml"), "not uploaded");
    c.finish("s8e");
}

#[test]
#[ignore = "needs a running server; see scripts/e2e-sync/setup.sh"]
fn e2e_sync_08f_many_files_and_version_limits() {
    let Some((env, slug)) = rig("s8f") else {
        return;
    };
    let mut c = Checks::default();
    let mut a = Checkout::new("A", &env, &slug);
    a.create_on_server().unwrap();
    for i in 0..2000 {
        a.write(&format!("d{}/f{i}.yaml", i % 20), &format!("i: {i}\n"));
    }
    let t = std::time::Instant::now();
    let r = a.sync();
    eprintln!(
        "  2000 files first sync: {:?} in {:?}",
        r.as_ref().map(|r| r.pushed),
        t.elapsed()
    );
    c.ok(
        r.is_ok(),
        format!("2000 files (the limit) sync: {:?}", r.as_ref().err()),
    );
    let s = Server_::new(&env, &slug);
    c.eq(s.files().len(), 2000, "2000 files on the server");
    let t = std::time::Instant::now();
    let r = a.sync().unwrap();
    eprintln!("  no-op sync of 2000 files: {:?}", t.elapsed());
    c.ok(r.pushed == 0 && r.pulled.is_empty(), "no-op");
    // One more file: over the limit.
    a.write("one-too-many.yaml", "x: 1\n");
    let r = a.sync();
    eprintln!("  2001st file: {:?}", r.as_ref().err());
    c.ok(r.is_err(), "2001 files is refused");
    c.eq(a.disk().len(), 2001, "no local file lost");
    c.eq(a.pending(), 1, "still pending");
    // Over the limit forever: the user sees a toast, nothing says which file.
    // Bundle bytes: 26 x ~1 MiB files exceed 25 MiB.
    let slug2 = slug.clone() + "-big";
    let mut big = Checkout::new("A", &env, &slug2);
    big.create_on_server().unwrap();
    let body = format!("k: {}\n", "y".repeat((1 << 20) - 16));
    for i in 0..26 {
        big.write(&format!("big{i}.yaml"), &format!("{body}# {i:02}\n"));
    }
    let r = big.sync();
    eprintln!("  26 MiB bundle: {:?}", r.as_ref().err());
    c.ok(r.is_err(), "bundle over 25 MiB is refused");
    c.eq(big.disk().len(), 26, "no local file lost");
    c.finish("s8f");
}

/// A one-shot TCP proxy to `upstream`. In `drop_response` mode it forwards
/// the request, lets the server finish, and closes the client's socket
/// without answering (the server committed; the client sees an error).
fn proxy(upstream: &str, drop_response: bool) -> String {
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = format!("http://{}", l.local_addr().unwrap());
    let up = upstream.trim_start_matches("http://").to_string();
    std::thread::spawn(move || {
        for client in l.incoming().flatten() {
            let up = up.clone();
            std::thread::spawn(move || {
                let mut client = client;
                let mut server = TcpStream::connect(&up).unwrap();
                // Request: headers, then Content-Length body.
                let mut buf = Vec::new();
                let mut tmp = [0u8; 65536];
                let (head_end, len) = loop {
                    let n = client.read(&mut tmp).unwrap_or(0);
                    if n == 0 {
                        return;
                    }
                    buf.extend_from_slice(&tmp[..n]);
                    if let Some(p) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        let head = String::from_utf8_lossy(&buf[..p]).to_lowercase();
                        let len = head
                            .lines()
                            .find_map(|l| {
                                l.strip_prefix("content-length:")
                                    .map(|v| v.trim().parse::<usize>().unwrap_or(0))
                            })
                            .unwrap_or(0);
                        break (p + 4, len);
                    }
                };
                while buf.len() < head_end + len {
                    let n = client.read(&mut tmp).unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    buf.extend_from_slice(&tmp[..n]);
                }
                server.write_all(&buf).unwrap();
                let mut resp = Vec::new();
                let _ = server.read_to_end(&mut resp);
                if !drop_response {
                    let _ = client.write_all(&resp);
                }
            });
        }
    });
    addr
}

#[test]
#[ignore = "needs a running server; see scripts/e2e-sync/setup.sh"]
fn e2e_sync_09_server_down_or_response_lost() {
    let Some((env, slug)) = rig("s9") else { return };
    let mut c = Checks::default();
    let (mut a, mut b, s) = two_synced(&env, &slug, &[("a.yaml", A1), ("b.yaml", B1)]);

    // 1. Server unreachable.
    a.write("a.yaml", "a: offline edit\n");
    a.write("c.yaml", "c: offline new\n");
    a.remove("b.yaml");
    let base_before = a.base.clone();
    let disk_before = a.disk();
    let pending_before = a.pending();
    a.point_at("http://127.0.0.1:1");
    let r = a.sync();
    c.eq(
        r.as_ref().err().cloned(),
        Some(BackendError::Offline),
        "unreachable server is Offline",
    );
    c.eq(&a.base, &base_before, "base not advanced");
    c.eq(a.disk(), disk_before, "local files untouched");
    c.eq(a.pending(), pending_before, "pending count kept");
    c.eq(
        sync_base::load(Some(a.state.path()), &a.key.id).files,
        base_before.files,
        "persisted base not advanced",
    );
    a.point_at(&env.server);
    let r = a.sync().expect("back online");
    c.ok(r.conflicts.is_empty(), "back online: no conflict");
    b.sync().unwrap();
    let want = map(&[
        ("a.yaml", "a: offline edit\n"),
        ("c.yaml", "c: offline new\n"),
    ]);
    all_equal(&mut c, &a, &b, &s, &want);

    // 2. The server commits but the response is lost.
    a.write("a.yaml", "a: lost response\n");
    let real = env.server.clone();
    a.point_at(&proxy(&real, true));
    let r = a.sync();
    c.ok(
        r.is_err(),
        format!(
            "lost response is an error, got {:?}",
            r.as_ref().ok().map(|r| r.pushed)
        ),
    );
    c.eq(a.pending(), 1, "still pending after the lost response");
    c.eq(
        a.read("a.yaml").as_deref(),
        Some("a: lost response\n"),
        "file untouched",
    );
    c.eq(
        s.files().get("a.yaml").map(String::as_str),
        Some("a: lost response\n"),
        "the server did commit the push",
    );
    a.point_at(&real);
    let r = a.sync().expect("retry");
    c.ok(
        r.conflicts.is_empty(),
        format!(
            "retry after lost response: no self-conflict (got {})",
            r.conflicts.len()
        ),
    );
    c.eq(a.pending(), 0, "pending cleared after retry");
    let v = s.version();
    a.sync().unwrap();
    c.eq(s.version(), v, "no duplicate version after retry");

    // 3. Response lost on a pull: B's disk must not be half written.
    a.write("a.yaml", "a: pulled by B\n");
    a.sync().unwrap();
    b.point_at(&proxy(&real, true));
    let before = b.disk();
    let r = b.sync();
    c.ok(r.is_err(), "lost pull response is an error");
    c.eq(b.disk(), before, "B's disk untouched");
    b.point_at(&real);
    b.sync().unwrap();
    c.eq(
        b.read("a.yaml").as_deref(),
        Some("a: pulled by B\n"),
        "B catches up",
    );
    c.finish("s9");
}

#[test]
#[ignore = "needs a running server; see scripts/e2e-sync/setup.sh"]
fn e2e_sync_10_concurrent_syncs() {
    let Some((env, slug)) = rig("s10") else {
        return;
    };
    let mut c = Checks::default();
    let (mut a, mut b, s) = two_synced(&env, &slug, &[("shared.yaml", "v: 0\n")]);
    let barrier = Arc::new(std::sync::Barrier::new(2));
    let mut errors = Vec::new();
    let mut conflicts_seen = 0;
    for round in 0..6 {
        // Different files, same instant.
        a.write(&format!("a{round}.yaml"), &format!("a: {round}\n"));
        b.write(&format!("b{round}.yaml"), &format!("b: {round}\n"));
        // And the same file on odd rounds.
        if round % 2 == 1 {
            a.write("shared.yaml", &format!("v: A{round}\n"));
            b.write("shared.yaml", &format!("v: B{round}\n"));
        }
        let (ba, bb) = (barrier.clone(), barrier.clone());
        let (ra, rb) = std::thread::scope(|sc| {
            let ha = sc.spawn(|| {
                ba.wait();
                let r = a.sync();
                (a, r)
            });
            let hb = sc.spawn(|| {
                bb.wait();
                let r = b.sync();
                (b, r)
            });
            (ha.join().unwrap(), hb.join().unwrap())
        });
        (a, b) = (ra.0, rb.0);
        for (who, r) in [("A", ra.1), ("B", rb.1)] {
            match r {
                Ok(r) => conflicts_seen += r.conflicts.len(),
                Err(e) => errors.push(format!("round {round} {who}: {e}")),
            }
        }
        // Settle: resolve any shared.yaml conflict by taking theirs, then
        // sync both until quiet.
        for x in [&mut a, &mut b] {
            let held: Vec<String> = x
                .conflicts()
                .iter()
                .map(|k| k.rel.to_string_lossy().into_owned())
                .collect();
            for rel in held {
                x.resolve(&rel, Choice::TakeTheirs).unwrap();
            }
        }
        for _ in 0..2 {
            a.sync().unwrap();
            b.sync().unwrap();
        }
    }
    c.ok(
        errors.is_empty(),
        format!("no sync errors under concurrency: {errors:?}"),
    );
    eprintln!("  conflicts seen across 6 rounds: {conflicts_seen}");
    c.ok(
        conflicts_seen >= 1,
        "the same-file rounds produced a conflict",
    );
    c.eq(a.disk(), b.disk(), "A and B converge");
    c.eq(a.disk(), s.files(), "and match the server");
    for round in 0..6 {
        c.ok(
            s.files().contains_key(&format!("a{round}.yaml")),
            format!("a{round}.yaml survived"),
        );
        c.ok(
            s.files().contains_key(&format!("b{round}.yaml")),
            format!("b{round}.yaml survived"),
        );
    }
    // Two syncs of the same member at once (a double click on Sync now).
    a.write("dbl.yaml", "d: 1\n");
    let key = a.key.clone();
    let files = vec![SyncFile::new("dbl.yaml", "d: 1\n")];
    let (r1, r2) = std::thread::scope(|sc| {
        let h1 = sc.spawn(|| block_on(a.backend.sync(&key, &files, &[])));
        let h2 = sc.spawn(|| block_on(a.backend.sync(&key, &files, &[])));
        (h1.join().unwrap(), h2.join().unwrap())
    });
    c.ok(
        r1.is_ok() && r2.is_ok(),
        format!(
            "duplicate concurrent push both succeed: {:?} {:?}",
            r1.err(),
            r2.err()
        ),
    );
    c.finish("s10");
}

#[test]
#[ignore = "needs a running server; see scripts/e2e-sync/setup.sh"]
fn e2e_sync_11_git_source_refuses_sync() {
    use curl_runner_cloud_proto::{BundleFile, PublishRequest, bundle_hash};
    let Some((env, slug)) = rig("s11") else {
        return;
    };
    let mut c = Checks::default();
    let mut a = Checkout::new("A", &env, &slug);
    let files = vec![BundleFile {
        path: "a.yaml".into(),
        text: A1.into(),
    }];
    let req = PublishRequest {
        hash: bundle_hash(&files),
        files,
        inputs: vec![],
        name: None,
        description: None,
        git: None,
    };
    block_on(a.backend.publish(&env.team, &slug, req))
        .expect("publish makes a git-source collection");
    let s = Server_::new(&env, &slug);
    c.eq(
        format!("{:?}", s.row().and_then(|r| r.source)),
        "Some(Git)".to_string(),
        "source is git",
    );
    a.write("a.yaml", A1);
    a.write("b.yaml", B1);
    let r = a.sync();
    let msg = match &r {
        Err(BackendError::WrongSource(m)) => m.clone(),
        other => format!("{other:?}"),
    };
    c.ok(
        matches!(r, Err(BackendError::WrongSource(_))),
        format!("sync is refused as WrongSource, got {msg}"),
    );
    c.eq(
        msg.as_str(),
        "This collection is published from git. Commit and push your changes.",
        "the spec's sentence",
    );
    c.eq(s.version(), 1, "server unchanged");
    c.eq(a.disk().len(), 2, "local files untouched");
    c.eq(a.base.files.len(), 0, "base not advanced");
    c.finish("s11");
}

#[test]
#[ignore = "needs a running server; see scripts/e2e-sync/setup.sh"]
fn e2e_sync_12_status_before_and_after() {
    // "Check for team changes": what the studio can know before it syncs.
    let Some((env, slug)) = rig("s12") else {
        return;
    };
    let mut c = Checks::default();
    let (mut a, mut b, s) = two_synced(&env, &slug, &[("a.yaml", A1)]);
    c.eq(b.pending(), 0, "B pending: nothing");
    // The backend's own status: what the footer and Settings read.
    let st = b.backend.sync_status(&b.key);
    c.ok(
        !matches!(st, crate::model::backend::SyncStatus::Off),
        format!("HttpBackend::sync_status is {st:?} for a synced Cloud collection (the plan says it reports it)"),
    );
    c.ok(
        b.backend.team_sync(),
        "HttpBackend::team_sync() is true for Cloud (plan 4.2)",
    );
    // Teammate's change: the cheap check is the collection list's current_version.
    let before = s.version();
    a.write("a.yaml", "a: changed\n");
    a.sync().unwrap();
    let remote = block_on(b.backend.remote_collection(&env.team, &slug))
        .unwrap()
        .unwrap();
    c.eq(
        remote.current.as_ref().map(|v| v.number),
        Some(before + 1),
        "remote_collection sees the new version",
    );
    c.eq(
        remote.current.as_ref().map(|v| v.published_by_is_alice()),
        Some(true),
        "and who made it",
    );
    b.sync().unwrap();
    c.eq(
        b.read("a.yaml").as_deref(),
        Some("a: changed\n"),
        "B got it",
    );
    c.finish("s12");
}

trait ByAlice {
    fn published_by_is_alice(&self) -> bool;
}
impl ByAlice for curl_runner_cloud_proto::VersionSummary {
    fn published_by_is_alice(&self) -> bool {
        format!("{self:?}").contains("alice@e2e.test")
    }
}
