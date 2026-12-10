//! Owner-only Unix socket that moves JSON-RPC lines between MCP bridge
//! clients and the app. Std threads only: one accept loop, one reader per
//! connection. Events go out over an `mpsc` channel for the app to drain.

use std::collections::HashMap;
use std::ffi::c_void;
use std::fs;
use std::io::{self, BufRead, BufReader, Write};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::os::unix::io::AsRawFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::Duration;

/// `getsockopt` level for Unix-domain sockets on macOS (`SOL_LOCAL`).
const SOL_LOCAL: libc::c_int = 0;
/// macOS option returning the peer's pid (`LOCAL_PEERPID`).
const LOCAL_PEERPID: libc::c_int = 0x002;

const ACCEPT_POLL: Duration = Duration::from_millis(100);

/// `<home>/Library/Application Support/curl-runner-studio`: where the studio
/// keeps its state and the MCP socket.
pub fn app_support_dir(home: impl Into<PathBuf>) -> PathBuf {
    home.into()
        .join("Library/Application Support/curl-runner-studio")
}

/// The socket file inside the studio's state directory.
pub fn socket_path(base: &Path) -> PathBuf {
    base.join("mcp.sock")
}

/// Who is on the other end of a connection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Peer {
    pub pid: Option<i32>,
    pub exe: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    Connected { conn: u64, peer: Peer },
    Line { conn: u64, line: String },
    Closed { conn: u64 },
}

struct Conn {
    /// Feeds the connection's writer thread, so `send` never blocks.
    out: Sender<Vec<u8>>,
    /// Separate handle so `close` never waits on a blocked write.
    ctl: UnixStream,
}

#[derive(Default)]
struct Shared {
    stop: AtomicBool,
    next_id: AtomicU64,
    conns: Mutex<HashMap<u64, Arc<Conn>>>,
    readers: Mutex<Vec<JoinHandle<()>>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub struct Server {
    path: PathBuf,
    shared: Arc<Shared>,
    accept: Option<JoinHandle<()>>,
}

impl Server {
    pub fn start(path: &Path, events: Sender<Event>) -> io::Result<Server> {
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty())
            && !parent.exists()
        {
            fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(parent)?;
        }
        if path.exists() {
            if UnixStream::connect(path).is_ok() {
                return Err(io::Error::new(
                    io::ErrorKind::AddrInUse,
                    "MCP socket is already served",
                ));
            }
            fs::remove_file(path)?;
        }
        let listener = UnixListener::bind(path)?;
        let setup = fs::set_permissions(path, fs::Permissions::from_mode(0o600))
            .and_then(|()| listener.set_nonblocking(true));
        if let Err(e) = setup {
            let _ = fs::remove_file(path);
            return Err(e);
        }
        let shared = Arc::new(Shared::default());
        let accept = {
            let shared = Arc::clone(&shared);
            thread::Builder::new()
                .name("mcp-accept".into())
                .spawn(move || accept_loop(listener, shared, events))?
        };
        Ok(Server {
            path: path.to_path_buf(),
            shared,
            accept: Some(accept),
        })
    }

    /// Writes `line` plus a newline to `conn`. Unknown or closed connections
    /// are ignored.
    pub fn send(&self, conn: u64, line: &str) {
        let Some(c) = lock(&self.shared.conns).get(&conn).cloned() else {
            return;
        };
        let mut buf = Vec::with_capacity(line.len() + 1);
        buf.extend_from_slice(line.as_bytes());
        buf.push(b'\n');
        let _ = c.out.send(buf);
    }

    /// Disconnects `conn`; its reader reports `Closed`.
    pub fn close(&self, conn: u64) {
        if let Some(c) = lock(&self.shared.conns).get(&conn) {
            let _ = c.ctl.shutdown(std::net::Shutdown::Both);
        }
    }

    /// Closes every connection, joins the threads and removes the socket file.
    pub fn stop(mut self) {
        self.shutdown();
    }

    fn shutdown(&mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        if let Some(h) = self.accept.take() {
            let _ = h.join();
        } else {
            return;
        }
        // Shutting down unblocks stuck writes; dropping the senders ends idle
        // writer threads.
        for (_, c) in lock(&self.shared.conns).drain() {
            let _ = c.ctl.shutdown(std::net::Shutdown::Both);
        }
        let readers = std::mem::take(&mut *lock(&self.shared.readers));
        for h in readers {
            let _ = h.join();
        }
        let _ = fs::remove_file(&self.path);
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn accept_loop(listener: UnixListener, shared: Arc<Shared>, events: Sender<Event>) {
    while !shared.stop.load(Ordering::SeqCst) {
        match listener.accept() {
            Ok((stream, _)) => admit(stream, &shared, &events),
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => thread::sleep(ACCEPT_POLL),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => thread::sleep(ACCEPT_POLL),
        }
    }
}

fn admit(stream: UnixStream, shared: &Arc<Shared>, events: &Sender<Event>) {
    if !peer_is_owner(&stream) || stream.set_nonblocking(false).is_err() {
        return;
    }
    let (Ok(reader), Ok(writer), Ok(ctl)) =
        (stream.try_clone(), stream.try_clone(), stream.try_clone())
    else {
        return;
    };
    drop(stream);
    let peer = peer_of(&ctl);
    let conn = shared.next_id.fetch_add(1, Ordering::Relaxed);
    let (out, queue) = mpsc::channel::<Vec<u8>>();
    let ctl_for_writer = match ctl.try_clone() {
        Ok(c) => c,
        Err(_) => return,
    };
    let writer_thread = thread::Builder::new()
        .name(format!("mcp-write-{conn}"))
        .spawn(move || {
            let mut writer = writer;
            while let Ok(buf) = queue.recv() {
                if writer.write_all(&buf).is_err() {
                    let _ = ctl_for_writer.shutdown(std::net::Shutdown::Both);
                    break;
                }
            }
        });
    let Ok(writer_thread) = writer_thread else {
        return;
    };
    lock(&shared.readers).push(writer_thread);
    lock(&shared.conns).insert(conn, Arc::new(Conn { out, ctl }));
    if events.send(Event::Connected { conn, peer }).is_err() {
        lock(&shared.conns).remove(&conn);
        return;
    }
    let events = events.clone();
    let owner = Arc::clone(shared);
    let spawned = thread::Builder::new()
        .name(format!("mcp-conn-{conn}"))
        .spawn(move || {
            for line in BufReader::new(reader).lines() {
                let Ok(line) = line else { break };
                if events.send(Event::Line { conn, line }).is_err() {
                    break;
                }
            }
            lock(&owner.conns).remove(&conn);
            let _ = events.send(Event::Closed { conn });
        });
    let mut readers = lock(&shared.readers);
    readers.retain(|h| !h.is_finished());
    match spawned {
        Ok(h) => readers.push(h),
        Err(_) => {
            drop(readers);
            lock(&shared.conns).remove(&conn);
        }
    }
}

fn peer_is_owner(stream: &UnixStream) -> bool {
    let (mut uid, mut gid) = (0, 0);
    // SAFETY: valid fd and out-pointers for the duration of the call.
    let rc = unsafe { libc::getpeereid(stream.as_raw_fd(), &mut uid, &mut gid) };
    // SAFETY: `geteuid` has no preconditions.
    rc == 0 && uid == unsafe { libc::geteuid() }
}

fn peer_of(stream: &UnixStream) -> Peer {
    let pid = peer_pid(stream);
    Peer {
        pid,
        exe: pid.and_then(exe_of),
    }
}

fn peer_pid(stream: &UnixStream) -> Option<i32> {
    let mut pid: libc::pid_t = 0;
    let mut len = size_of::<libc::pid_t>() as libc::socklen_t;
    // SAFETY: valid fd; `pid`/`len` describe a writable pid_t.
    let rc = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            SOL_LOCAL,
            LOCAL_PEERPID,
            (&raw mut pid).cast::<c_void>(),
            &mut len,
        )
    };
    (rc == 0 && pid > 0).then_some(pid)
}

fn exe_of(pid: i32) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    let mut buf = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    // SAFETY: `buf` is writable for the length passed.
    let n = unsafe { libc::proc_pidpath(pid, buf.as_mut_ptr().cast::<c_void>(), buf.len() as u32) };
    if n <= 0 {
        return None;
    }
    buf.truncate(n as usize);
    Some(PathBuf::from(std::ffi::OsStr::from_bytes(&buf)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;
    use std::sync::mpsc::{self, Receiver};

    const WAIT: Duration = Duration::from_secs(5);

    fn start(dir: &Path) -> (Server, Receiver<Event>, PathBuf) {
        let path = socket_path(dir);
        let (tx, rx) = mpsc::channel();
        (Server::start(&path, tx).unwrap(), rx, path)
    }

    #[test]
    fn socket_is_owner_only() {
        let dir = tempfile::tempdir().unwrap();
        let (_s, _rx, path) = start(dir.path());
        let mode = fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[test]
    fn missing_parent_is_created_private() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().join("a/b");
        let (tx, _rx) = mpsc::channel();
        let _s = Server::start(&socket_path(&base), tx).unwrap();
        let mode = fs::metadata(&base).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
    }

    #[test]
    fn lines_round_trip_and_close_is_reported() {
        let dir = tempfile::tempdir().unwrap();
        let (server, rx, path) = start(dir.path());
        let mut client = UnixStream::connect(&path).unwrap();
        let Event::Connected { conn, .. } = rx.recv_timeout(WAIT).unwrap() else {
            panic!("expected Connected");
        };
        client.write_all(b"a\nb\n").unwrap();
        assert_eq!(
            rx.recv_timeout(WAIT).unwrap(),
            Event::Line {
                conn,
                line: "a".into()
            }
        );
        assert_eq!(
            rx.recv_timeout(WAIT).unwrap(),
            Event::Line {
                conn,
                line: "b".into()
            }
        );
        server.send(conn, "pong");
        let mut buf = [0u8; 5];
        client.set_read_timeout(Some(WAIT)).unwrap();
        client.read_exact(&mut buf).unwrap();
        assert_eq!(&buf, b"pong\n");
        drop(client);
        assert_eq!(rx.recv_timeout(WAIT).unwrap(), Event::Closed { conn });
    }

    #[test]
    fn send_never_blocks_on_a_client_that_does_not_read() {
        let dir = tempfile::tempdir().unwrap();
        let (server, rx, path) = start(dir.path());
        let _client = UnixStream::connect(&path).unwrap();
        let Event::Connected { conn, .. } = rx.recv_timeout(WAIT).unwrap() else {
            panic!("expected Connected");
        };
        let big = "x".repeat(1 << 20);
        let t = std::time::Instant::now();
        for _ in 0..8 {
            server.send(conn, &big);
        }
        assert!(t.elapsed() < Duration::from_secs(1));
        // A writer stuck on the full socket must not hang `stop`.
        server.stop();
    }

    #[test]
    fn close_disconnects_the_client() {
        let dir = tempfile::tempdir().unwrap();
        let (server, rx, path) = start(dir.path());
        let mut client = UnixStream::connect(&path).unwrap();
        let Event::Connected { conn, .. } = rx.recv_timeout(WAIT).unwrap() else {
            panic!("expected Connected");
        };
        client.set_read_timeout(Some(WAIT)).unwrap();
        server.close(conn);
        assert_eq!(rx.recv_timeout(WAIT).unwrap(), Event::Closed { conn });
        let mut b = [0u8; 1];
        assert_eq!(client.read(&mut b).unwrap(), 0);
        server.send(conn, "ignored");
    }

    #[test]
    fn stale_socket_is_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let path = socket_path(dir.path());
        drop(UnixListener::bind(&path).unwrap());
        assert!(path.exists());
        let (tx, _rx) = mpsc::channel();
        assert!(Server::start(&path, tx).is_ok());
    }

    #[test]
    fn live_socket_is_not_stolen() {
        let dir = tempfile::tempdir().unwrap();
        let (_s, _rx, path) = start(dir.path());
        let (tx, _rx2) = mpsc::channel();
        let err = Server::start(&path, tx).err().unwrap();
        assert_eq!(err.kind(), io::ErrorKind::AddrInUse);
        assert!(path.exists());
    }

    #[test]
    fn stop_removes_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let (server, rx, path) = start(dir.path());
        let _client = UnixStream::connect(&path).unwrap();
        rx.recv_timeout(WAIT).unwrap();
        server.stop();
        assert!(!path.exists());
    }

    #[test]
    fn drop_removes_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let (server, _rx, path) = start(dir.path());
        drop(server);
        assert!(!path.exists());
    }

    #[test]
    fn peer_reports_this_process() {
        let dir = tempfile::tempdir().unwrap();
        let (_s, rx, path) = start(dir.path());
        let _client = UnixStream::connect(&path).unwrap();
        let Event::Connected { peer, .. } = rx.recv_timeout(WAIT).unwrap() else {
            panic!("expected Connected");
        };
        assert_eq!(peer.pid, Some(std::process::id() as i32));
        let me = std::env::current_exe().unwrap();
        let exe = peer.exe.unwrap();
        assert_eq!(exe.file_name(), me.file_name());
    }
}
