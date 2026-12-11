//! Output through a pipe (CI logs, `| tee`) shows up while the run goes on,
//! and a SIGTERM keeps what was already printed.
#![cfg(unix)]

use std::io::Read;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use testkit::TestServer;

const BIN: &str = env!("CARGO_BIN_EXE_curl-runner");

struct Run {
    child: Child,
    out: Arc<Mutex<String>>,
    _dir: tempfile::TempDir,
}

fn start(yaml: &str, args: &[&str]) -> Run {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("t.yaml"), yaml).unwrap();
    let mut child = Command::new(BIN)
        .env_clear()
        .envs(testkit::system_env())
        .env("NO_COLOR", "1")
        .arg("t.yaml")
        .args(args)
        .current_dir(dir.path())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut pipe = child.stdout.take().unwrap();
    let out = Arc::new(Mutex::new(String::new()));
    let sink = out.clone();
    thread::spawn(move || {
        let mut buf = [0u8; 4096];
        while let Ok(n) = pipe.read(&mut buf) {
            if n == 0 {
                break;
            }
            sink.lock()
                .unwrap()
                .push_str(&String::from_utf8_lossy(&buf[..n]));
        }
    });
    Run {
        child,
        out,
        _dir: dir,
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Run {
    /// Wait until stdout contains `needle` (panics after 10 s).
    fn wait_for(&self, needle: &str) {
        let t = Instant::now();
        while !self.out.lock().unwrap().contains(needle) {
            assert!(
                t.elapsed() < Duration::from_secs(10),
                "no {needle:?} in {:?}",
                self.out.lock().unwrap()
            );
            thread::sleep(Duration::from_millis(20));
        }
    }

    fn terminate(&mut self) -> (ExitStatus, String) {
        Command::new("kill")
            .args(["-TERM", &self.child.id().to_string()])
            .status()
            .unwrap();
        let status = self.child.wait().unwrap();
        thread::sleep(Duration::from_millis(100));
        let out = self.out.lock().unwrap().clone();
        (status, out)
    }
}

#[test]
fn piped_output_shows_each_request_and_sigterm_keeps_it() {
    use std::os::unix::process::ExitStatusExt;
    let srv = TestServer::start();
    let yaml = format!(
        "requests:\n  - name: fast\n    url: {0}/status/200\n  - name: slow\n    url: {0}/delay/20000\n",
        srv.base_url
    );
    let mut run = start(&yaml, &[]);
    // The first result arrives while the second still runs.
    run.wait_for("✓ fast");
    let (status, out) = run.terminate();
    assert_eq!(status.signal(), Some(15), "killed by SIGTERM: {status:?}");
    assert!(out.contains("fast"), "{out}");
    assert!(!out.contains("slow"), "{out}");
}

#[test]
fn piped_header_shows_before_a_slow_first_request() {
    let srv = TestServer::start();
    let yaml = format!(
        "request:\n  name: slow\n  url: {}/delay/20000\n",
        srv.base_url
    );
    let mut run = start(&yaml, &[]);
    run.wait_for("Processing: t.yaml");
    run.terminate();
}

#[test]
fn piped_profile_start_shows_before_its_result() {
    let srv = TestServer::start();
    let yaml = format!(
        "request:\n  name: slow\n  url: {}/delay/20000\n",
        srv.base_url
    );
    let mut run = start(&yaml, &["-P", "1"]);
    run.wait_for("slow");
    run.terminate();
}
