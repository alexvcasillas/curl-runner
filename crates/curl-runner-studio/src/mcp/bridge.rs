//! `curl-runner-studio mcp`: the stdio-to-socket bridge MCP clients launch.
//! It forwards newline-delimited JSON-RPC between stdin/stdout and the
//! running studio's socket, starting the app when it isn't running.

use std::fmt;
use std::io::{self, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use super::socket::{app_support_dir, socket_path};

const BUNDLE_ID: &str = "com.curl-runner.studio";
const PROCESS_NAME: &str = "curl-runner-studio";
const RETRY_EVERY: Duration = Duration::from_millis(200);
const GIVE_UP_AFTER: Duration = Duration::from_secs(10);
/// An app that's already up has its socket by now unless the switch is off.
const RUNNING_GRACE: Duration = Duration::from_secs(1);

/// Why the bridge couldn't reach the studio.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BridgeError {
    NotInstalled,
    SettingOff,
    TimedOut,
    Closed,
}

impl fmt::Display for BridgeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            BridgeError::NotInstalled => "curl-runner studio isn't installed",
            BridgeError::SettingOff => {
                "Turn on Settings \u{203a} General \u{203a} AI assistants in curl-runner studio"
            }
            BridgeError::TimedOut => "curl-runner studio didn't start in time",
            BridgeError::Closed => "curl-runner studio closed the connection",
        })
    }
}

impl std::error::Error for BridgeError {}

/// The studio's state folder, resolved like the app does: the
/// `CURL_RUNNER_STUDIO_STATE` dev hook (debug builds only), else Application
/// Support.
pub fn base_dir() -> PathBuf {
    let dev = std::env::var_os("CURL_RUNNER_STUDIO_STATE");
    let home = std::env::var_os("HOME");
    resolve_base(dev, home, cfg!(debug_assertions))
}

fn resolve_base(
    dev: Option<std::ffi::OsString>,
    home: Option<std::ffi::OsString>,
    dev_hooks: bool,
) -> PathBuf {
    match dev.filter(|v| dev_hooks && !v.is_empty()) {
        Some(dir) => PathBuf::from(dir),
        None => app_support_dir(home.unwrap_or_default()),
    }
}

/// Runs the bridge; the process exit code.
pub fn run(base: &Path) -> i32 {
    match connect(base, &SystemApp) {
        Ok(stream) => match pipe(io::stdin(), io::stdout(), stream) {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("{e}");
                1
            }
        },
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}

/// What the bridge asks of the system, so tests launch nothing.
trait App {
    fn launch(&self) -> bool;
    fn running(&self) -> bool;
}

struct SystemApp;

impl App for SystemApp {
    fn launch(&self) -> bool {
        Command::new("open")
            .args(["-b", BUNDLE_ID])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    }

    fn running(&self) -> bool {
        // The bridge is the same binary, so pgrep always lists it too.
        Command::new("pgrep")
            .args(["-x", PROCESS_NAME])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .is_ok_and(|o| others_running(&String::from_utf8_lossy(&o.stdout), std::process::id()))
    }
}

/// Whether pgrep's pid list names a process other than `own`.
fn others_running(pgrep_stdout: &str, own: u32) -> bool {
    pgrep_stdout
        .lines()
        .filter_map(|l| l.trim().parse::<u32>().ok())
        .any(|pid| pid != own)
}

/// How long the bridge polls for the socket: after launching the app, or when
/// it was already running.
struct Waits {
    every: Duration,
    launched: Duration,
    running: Duration,
}

fn connect(base: &Path, app: &dyn App) -> Result<UnixStream, BridgeError> {
    connect_within(
        base,
        app,
        Waits {
            every: RETRY_EVERY,
            launched: GIVE_UP_AFTER,
            running: RUNNING_GRACE,
        },
    )
}

fn connect_within(base: &Path, app: &dyn App, waits: Waits) -> Result<UnixStream, BridgeError> {
    let path = socket_path(base);
    if let Ok(s) = UnixStream::connect(&path) {
        return Ok(s);
    }
    let limit = if app.running() {
        waits.running
    } else if app.launch() {
        waits.launched
    } else {
        return Err(BridgeError::NotInstalled);
    };
    let start = Instant::now();
    loop {
        if let Ok(s) = UnixStream::connect(&path) {
            return Ok(s);
        }
        if start.elapsed() >= limit {
            return Err(if app.running() {
                BridgeError::SettingOff
            } else {
                BridgeError::TimedOut
            });
        }
        thread::sleep(waits.every);
    }
}

/// Copies `input` to the socket and the socket to `output` until the socket
/// closes. End of input only half-closes, so pending replies still arrive.
/// The socket closing before the input ends is [`BridgeError::Closed`].
pub fn pipe(
    mut input: impl Read + Send + 'static,
    mut output: impl Write,
    stream: UnixStream,
) -> io::Result<()> {
    let mut tx = stream.try_clone()?;
    let input_done = Arc::new(AtomicBool::new(false));
    let done = Arc::clone(&input_done);
    thread::spawn(move || {
        let mut buf = [0u8; 8192];
        loop {
            match input.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if tx.write_all(&buf[..n]).is_err() {
                        return;
                    }
                }
            }
        }
        // Set before the half-close, so the studio's reply EOF sees it.
        done.store(true, Ordering::SeqCst);
        let _ = tx.shutdown(std::net::Shutdown::Write);
    });
    let mut rx = stream;
    let mut buf = [0u8; 8192];
    loop {
        match rx.read(&mut buf) {
            Ok(0) if input_done.load(Ordering::SeqCst) => return Ok(()),
            Ok(0) => return Err(io::Error::other(BridgeError::Closed)),
            Ok(n) => {
                output.write_all(&buf[..n])?;
                output.flush()?;
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Cursor};
    use std::sync::{Arc, Mutex};

    #[derive(Clone, Default)]
    struct Sink(Arc<Mutex<Vec<u8>>>);
    impl Write for Sink {
        fn write(&mut self, b: &[u8]) -> io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn pipe_copies_both_ways() {
        let (ours, peer) = UnixStream::pair().unwrap();
        let out = Sink::default();
        let out2 = out.clone();
        let h = thread::spawn(move || pipe(Cursor::new(b"x\n".to_vec()), out2, ours));
        let mut r = BufReader::new(peer.try_clone().unwrap());
        let mut line = String::new();
        r.read_line(&mut line).unwrap();
        assert_eq!(line, "x\n");
        // The bridge half-closes once its input ends.
        line.clear();
        assert_eq!(r.read_line(&mut line).unwrap(), 0);
        (&peer).write_all(b"y\n").unwrap();
        drop(r);
        drop(peer);
        h.join().unwrap().unwrap();
        assert_eq!(out.0.lock().unwrap().as_slice(), b"y\n");
    }

    #[test]
    fn pipe_ends_when_socket_closes() {
        let (ours, peer) = UnixStream::pair().unwrap();
        // Input that never ends: the bridge must still return.
        let (pr, _pw) = UnixStream::pair().unwrap();
        let h = thread::spawn(move || pipe(pr, Sink::default(), ours));
        drop(peer);
        let err = h.join().unwrap().unwrap_err();
        assert_eq!(err.to_string(), "curl-runner studio closed the connection");
    }

    #[test]
    fn pgrep_output_ignores_our_own_pid() {
        assert!(!others_running("", 42));
        assert!(!others_running("42\n", 42));
        assert!(others_running("42\n77\n", 42));
        assert!(others_running("77\n", 42));
        assert!(!others_running("junk\n", 42));
    }

    #[test]
    fn errors_read_as_specified() {
        assert_eq!(
            BridgeError::NotInstalled.to_string(),
            "curl-runner studio isn't installed"
        );
        assert_eq!(
            BridgeError::SettingOff.to_string(),
            "Turn on Settings › General › AI assistants in curl-runner studio"
        );
        assert_eq!(
            BridgeError::TimedOut.to_string(),
            "curl-runner studio didn't start in time"
        );
        assert_eq!(
            BridgeError::Closed.to_string(),
            "curl-runner studio closed the connection"
        );
    }

    #[derive(Default)]
    struct Fake {
        launches: bool,
        up: bool,
        launched: std::cell::Cell<u32>,
    }
    impl App for Fake {
        fn launch(&self) -> bool {
            self.launched.set(self.launched.get() + 1);
            self.launches
        }
        fn running(&self) -> bool {
            self.up
        }
    }

    fn quick(base: &Path, app: &Fake) -> Result<UnixStream, BridgeError> {
        connect_within(
            base,
            app,
            Waits {
                every: Duration::from_millis(5),
                launched: Duration::from_millis(30),
                running: Duration::from_millis(30),
            },
        )
    }

    #[test]
    fn running_app_without_socket_is_not_relaunched_and_answers_fast() {
        let dir = std::env::temp_dir().join(format!("cr-bridge-up-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let app = Fake {
            launches: true,
            up: true,
            ..Fake::default()
        };
        let start = Instant::now();
        let err = connect_within(
            &dir,
            &app,
            Waits {
                every: Duration::from_millis(5),
                launched: Duration::from_secs(5),
                running: Duration::from_millis(30),
            },
        )
        .err();
        assert_eq!(err, Some(BridgeError::SettingOff));
        assert_eq!(app.launched.get(), 0);
        assert!(start.elapsed() < Duration::from_secs(2));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn connect_reports_each_failure() {
        let dir = std::env::temp_dir().join(format!("cr-bridge-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let err = |a: Fake| quick(&dir, &a).err();
        assert_eq!(err(Fake::default()), Some(BridgeError::NotInstalled));
        assert_eq!(
            err(Fake {
                launches: true,
                up: true,
                ..Fake::default()
            }),
            Some(BridgeError::SettingOff)
        );
        assert_eq!(
            err(Fake {
                launches: true,
                ..Fake::default()
            }),
            Some(BridgeError::TimedOut)
        );
        let _l = std::os::unix::net::UnixListener::bind(socket_path(&dir)).unwrap();
        assert!(quick(&dir, &Fake::default()).is_ok());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn base_follows_the_app_rule() {
        let home = Some("/h".into());
        assert_eq!(
            resolve_base(Some("/dev".into()), home.clone(), true),
            PathBuf::from("/dev")
        );
        let default = PathBuf::from("/h/Library/Application Support/curl-runner-studio");
        assert_eq!(
            resolve_base(Some("/dev".into()), home.clone(), false),
            default
        );
        assert_eq!(resolve_base(Some("".into()), home.clone(), true), default);
        assert_eq!(resolve_base(None, home, true), default);
    }
}
