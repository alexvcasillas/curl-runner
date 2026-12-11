//! The MCP host: serves the socket while the setting is on, tracks each
//! connection's approval and runs tool calls against the workspace on the
//! main thread, one at a time, in arrival order.

mod approval;
#[cfg(any(test, feature = "mcp-controls"))]
mod controls;
pub mod tools;

pub use tools::tools;

use super::workspace::Workspace;
use crate::mcp::protocol::{self, ClientInfo, Incoming, RpcError, ToolResult, ToolSpec};
use crate::mcp::socket::{self, Event, Peer, Server};
use crate::model::settings::McpSettings;
use futures::StreamExt as _;
use futures::channel::{mpsc, oneshot};
use futures::future::{Either, select};
use gpui_kit::{AnyWindowHandle, App, Context, Global, Task, WeakEntity, Window};
use serde_json::{Value, json};
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::time::Duration;

/// A tool: reads its arguments, acts on the workspace, answers.
pub type ToolFn = fn(&Value, &mut Workspace, &mut Window, &mut Context<Workspace>) -> ToolOutcome;

pub enum ToolOutcome {
    /// Answered at once.
    Done(ToolResult),
    /// A long operation: answered when it ends, or `{"timed_out": true}`
    /// after `timeout_secs` while it keeps going.
    Wait(Task<ToolResult>),
}

/// `timeout_secs` when a call gives none.
const DEFAULT_TIMEOUT_SECS: f64 = 60.;
const MAX_TIMEOUT_SECS: f64 = 600.;
/// JSON-RPC error for the calls of a connection the user denied.
const DENIED: i64 = -32001;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnState {
    /// Connected, no `initialize` yet.
    Handshake,
    AwaitingApproval {
        client: ClientInfo,
    },
    Approved {
        client: ClientInfo,
    },
    /// Denied; closing.
    Closed,
}

struct Conn {
    peer: Peer,
    state: ConnState,
}

/// The user's answer to the approval prompt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    AllowOnce,
    AlwaysAllow,
    Deny,
}

/// The call being run.
struct Running {
    conn: u64,
    id: Value,
    seq: u64,
    /// Dropped (or sent) to stop waiting on a [`ToolOutcome::Wait`].
    stop: Option<oneshot::Sender<()>>,
}

struct Job {
    seq: u64,
    id: Value,
    client: String,
    name: String,
    args: Value,
}

/// What a message asks of the app once the host is put back.
enum After {
    Nothing,
    Pump,
    Ask(u64, ClientInfo, Peer),
    /// The connection left while its prompt was up.
    Withdraw(u64),
}

pub struct McpHost {
    server: Option<Server>,
    /// The studio's state folder, where the socket goes.
    base: Option<PathBuf>,
    settings: McpSettings,
    workspace: WeakEntity<Workspace>,
    window: AnyWindowHandle,
    connections: HashMap<u64, Conn>,
    /// `(conn, id, tool, args)`, in arrival order.
    queue: VecDeque<(u64, Value, String, Value)>,
    /// `Some` while a call runs: the queue is busy.
    running: Option<Running>,
    /// Bumped on every start and stop, so a stopped server's late events
    /// are ignored (connection ids restart with each server).
    generation: u64,
    seq: u64,
    #[cfg(test)]
    sent: Vec<(u64, String)>,
}

impl Global for McpHost {}

/// Creates the host for the workspace window and serves if `settings` say
/// so.
pub fn init(
    ws: WeakEntity<Workspace>,
    window: AnyWindowHandle,
    base: Option<PathBuf>,
    settings: &McpSettings,
    cx: &mut App,
) {
    cx.set_global(McpHost {
        server: None,
        base,
        settings: McpSettings::default(),
        workspace: ws,
        window,
        connections: HashMap::new(),
        queue: VecDeque::new(),
        running: None,
        generation: 0,
        seq: 0,
        #[cfg(test)]
        sent: Vec::new(),
    });
    apply_settings(settings, cx);
    // Nothing to control without the workspace window: stop serving and
    // close any prompt, so the app's last-window rule can quit.
    cx.on_window_closed(|cx, _| {
        let Some(window) = host(cx).map(|h| h.window) else {
            return;
        };
        if cx.windows().contains(&window) {
            return;
        }
        if let Some(h) = host(cx) {
            h.stop();
        }
        approval::dismiss(cx);
    })
    .detach();
    // Quitting removes the socket file.
    cx.on_app_quit(|cx| {
        if let Some(h) = host(cx) {
            h.stop();
        }
        async {}
    })
    .detach();
}

/// On: serves the socket (a failure is logged, the app goes on). Off: stops
/// serving, which closes every connection and drops the queue, and closes
/// the approval prompt.
pub fn apply_settings(settings: &McpSettings, cx: &mut App) {
    let before = approved_count(cx);
    let Some(h) = host(cx) else { return };
    h.settings = settings.clone();
    match (settings.enabled, h.server.is_some()) {
        (true, false) => start(cx),
        (false, true) => {
            h.stop();
            approval::dismiss(cx);
        }
        _ => {}
    }
    badge_changed(before, cx);
}

/// Connections the user approved (the title bar's badge).
pub fn approved_count(cx: &App) -> usize {
    cx.try_global::<McpHost>().map_or(0, |h| {
        h.connections
            .values()
            .filter(|c| matches!(c.state, ConnState::Approved { .. }))
            .count()
    })
}

/// Redraws the workspace (its title bar's badge) after `before` approved
/// connections became a different number.
fn badge_changed(before: usize, cx: &mut App) {
    if approved_count(cx) == before {
        return;
    }
    let Some(h) = cx.try_global::<McpHost>() else {
        return;
    };
    let (ws, window) = (h.workspace.clone(), h.window);
    // May run inside a workspace update.
    cx.defer(move |cx| {
        let _ = window.update(cx, |_, _, cx| ws.update(cx, |_, cx| cx.notify()));
    });
}

fn host(cx: &mut App) -> Option<&mut McpHost> {
    if cx.has_global::<McpHost>() {
        Some(cx.global_mut())
    } else {
        None
    }
}

fn start(cx: &mut App) {
    let h = cx.global_mut::<McpHost>();
    let Some(base) = h.base.clone() else { return };
    h.generation += 1;
    let generation = h.generation;
    let path = socket::socket_path(&base);
    let (tx, rx) = std::sync::mpsc::channel();
    let server = match Server::start(&path, tx) {
        Ok(s) => s,
        Err(e) => {
            log::warn!("couldn't serve MCP at {}: {e}", path.display());
            return;
        }
    };
    // The socket's threads block; this one hands their events to the main
    // thread. It ends when the server stops and drops its senders.
    let (forward, mut events) = mpsc::unbounded();
    let bridge = std::thread::Builder::new()
        .name("mcp-events".into())
        .spawn(move || {
            while let Ok(event) = rx.recv() {
                if forward.unbounded_send(event).is_err() {
                    break;
                }
            }
        });
    if let Err(e) = bridge {
        log::warn!("couldn't serve MCP: {e}");
        return;
    }
    cx.global_mut::<McpHost>().server = Some(server);
    cx.spawn(async move |cx| {
        while let Some(event) = events.next().await {
            cx.update(|cx| handle(generation, event, cx));
        }
    })
    .detach();
}

fn handle(generation: u64, event: Event, cx: &mut App) {
    let before = approved_count(cx);
    let Some(h) = host(cx) else { return };
    if h.generation != generation {
        return;
    }
    let after = match event {
        Event::Connected { conn, peer } => {
            let state = ConnState::Handshake;
            h.connections.insert(conn, Conn { peer, state });
            After::Nothing
        }
        Event::Line { conn, line } => h.on_line(conn, &line),
        Event::Closed { conn } => h.closed(conn),
    };
    match after {
        After::Nothing => {}
        After::Pump => schedule_pump(cx),
        After::Ask(conn, client, peer) => approval::request(generation, conn, &client, &peer, cx),
        After::Withdraw(conn) => {
            approval::settled(generation, conn, cx);
            schedule_pump(cx);
        }
    }
    badge_changed(before, cx);
}

impl McpHost {
    /// The user's answer for `conn`. "Always allow" also saves the client's
    /// name through the workspace's settings; Deny answers its queued calls
    /// with an error and closes it.
    ///
    /// `token` is the server generation the prompt was raised under: an
    /// answer from an older server (connection ids restart) is ignored.
    pub fn resolve_approval(token: u64, conn: u64, decision: Decision, cx: &mut App) {
        let before = approved_count(cx);
        let Some(h) = host(cx).filter(|h| h.generation == token) else {
            return;
        };
        let Some(c) = h.connections.get_mut(&conn) else {
            return;
        };
        let ConnState::AwaitingApproval { client } = &c.state else {
            return;
        };
        let client = client.clone();
        // A nameless client is allowed this once at most.
        let decision = match decision {
            Decision::AlwaysAllow if !approval::rememberable(&client.name) => Decision::AllowOnce,
            d => d,
        };
        match decision {
            Decision::AllowOnce | Decision::AlwaysAllow => {
                c.state = ConnState::Approved {
                    client: client.clone(),
                };
                if decision == Decision::AlwaysAllow {
                    // At once, before the workspace's round trip comes back.
                    h.settings.allow(&client.name);
                    let (ws, window) = (h.workspace.clone(), h.window);
                    cx.defer(move |cx| {
                        let _ = window.update(cx, |_, window, cx| {
                            ws.update(cx, |ws, cx| {
                                ws.update_app_settings(|s| s.mcp.allow(&client.name), window, cx)
                            })
                        });
                    });
                }
                schedule_pump(cx);
            }
            Decision::Deny => {
                c.state = ConnState::Closed;
                h.deny(conn);
            }
        }
        approval::settled(token, conn, cx);
        badge_changed(before, cx);
    }

    fn on_line(&mut self, conn: u64, line: &str) -> After {
        match self.connections.get(&conn) {
            None
            | Some(Conn {
                state: ConnState::Closed,
                ..
            }) => return After::Nothing,
            Some(_) => {}
        }
        match protocol::parse_line(line) {
            Incoming::Initialize {
                id,
                client,
                protocol,
            } => {
                self.send(conn, &protocol::initialize_result(&id, &protocol));
                self.initialize(conn, client)
            }
            Incoming::Initialized => After::Nothing,
            Incoming::ListTools { id } => {
                let specs: Vec<ToolSpec> = tools().iter().map(|(s, _)| s.clone()).collect();
                self.send(conn, &protocol::tools_list_result(&id, &specs));
                After::Nothing
            }
            Incoming::Ping { id } => {
                self.send(conn, &protocol::pong(&id));
                After::Nothing
            }
            Incoming::CallTool { id, name, args } => {
                self.queue.push_back((conn, id, name, args));
                After::Pump
            }
            Incoming::Cancelled { request_id } => {
                self.queue
                    .retain(|(c, id, ..)| !(*c == conn && *id == request_id));
                if self
                    .running
                    .as_ref()
                    .is_some_and(|r| r.conn == conn && r.id == request_id)
                {
                    self.running = None;
                }
                After::Pump
            }
            Incoming::Invalid { id, error } => {
                // A broken notification gets no answer; a line that isn't a
                // request at all gets one with a null id.
                let request = matches!(
                    error.code,
                    protocol::PARSE_ERROR | protocol::INVALID_REQUEST
                );
                if id.is_some() || request {
                    self.send(conn, &protocol::error_response(id.as_ref(), &error));
                }
                After::Nothing
            }
        }
    }

    /// Approval starts here, never at connect: a second app instance
    /// probing the socket connects and leaves without a word.
    fn initialize(&mut self, conn: u64, client: ClientInfo) -> After {
        let allowed = self.settings.allows(&client.name);
        let Some(c) = self.connections.get_mut(&conn) else {
            return After::Nothing;
        };
        if c.state != ConnState::Handshake {
            return After::Nothing;
        }
        if allowed {
            c.state = ConnState::Approved { client };
            After::Pump
        } else {
            c.state = ConnState::AwaitingApproval {
                client: client.clone(),
            };
            After::Ask(conn, client, c.peer.clone())
        }
    }

    /// Drops `conn`, its queued calls and the wait on its running one.
    fn closed(&mut self, conn: u64) -> After {
        let asking = self
            .connections
            .remove(&conn)
            .is_some_and(|c| matches!(c.state, ConnState::AwaitingApproval { .. }));
        self.queue.retain(|(c, ..)| *c != conn);
        if self.running.as_ref().is_some_and(|r| r.conn == conn) {
            self.running = None;
        }
        if asking {
            After::Withdraw(conn)
        } else {
            After::Pump
        }
    }

    fn deny(&mut self, conn: u64) {
        let error = RpcError {
            code: DENIED,
            message: "Denied in curl-runner studio".into(),
        };
        let (denied, kept) = std::mem::take(&mut self.queue)
            .into_iter()
            .partition(|(c, ..)| *c == conn);
        self.queue = kept;
        for (_, id, ..) in denied {
            self.send(conn, &protocol::error_response(Some(&id), &error));
        }
        if let Some(s) = &self.server {
            s.close(conn);
        }
    }

    /// Stops serving: every connection closes, queued calls are dropped
    /// and nobody waits on the running one.
    fn stop(&mut self) {
        self.generation += 1;
        if let Some(s) = self.server.take() {
            s.stop();
        }
        self.connections.clear();
        self.queue.clear();
        self.running = None;
    }

    /// The first queued call of an approved connection, unless one runs.
    fn next_job(&mut self) -> Option<Job> {
        if self.running.is_some() {
            return None;
        }
        let ix = self.queue.iter().position(|(conn, ..)| {
            self.connections
                .get(conn)
                .is_some_and(|c| matches!(c.state, ConnState::Approved { .. }))
        })?;
        let (conn, id, name, args) = self.queue.remove(ix)?;
        let client = match self.connections.get(&conn).map(|c| &c.state) {
            Some(ConnState::Approved { client }) => client.name.clone(),
            _ => String::new(),
        };
        self.seq += 1;
        self.running = Some(Running {
            conn,
            id: id.clone(),
            seq: self.seq,
            stop: None,
        });
        Some(Job {
            seq: self.seq,
            id,
            client,
            name,
            args,
        })
    }

    /// Answers the running call `seq` with `line` and frees the queue;
    /// `false` when it's no longer the running one.
    fn finish(&mut self, seq: u64, line: Option<String>) -> bool {
        let Some(r) = self.running.take_if(|r| r.seq == seq) else {
            return false;
        };
        if let Some(line) = line {
            self.send(r.conn, &line);
        }
        true
    }

    fn send(&mut self, conn: u64, line: &str) {
        if let Some(s) = &self.server {
            s.send(conn, line);
        }
        #[cfg(test)]
        self.sent.push((conn, line.to_owned()));
    }
}

/// Runs the queue once the current effect ends: never inside a window
/// update (an approval click), which a tool's own window update would hit.
fn schedule_pump(cx: &mut App) {
    cx.defer(pump);
}

fn pump(cx: &mut App) {
    loop {
        let Some(h) = host(cx) else { return };
        let Some(job) = h.next_job() else { return };
        let (ws, window) = (h.workspace.clone(), h.window);
        log::info!("{}", log_line(&job.client, &job.name, &job.args));
        let line = match run(&job, ws, window, cx) {
            Ok(ToolOutcome::Done(result)) => protocol::tool_call_result(&job.id, &result),
            Ok(ToolOutcome::Wait(task)) => return wait(job, task, cx),
            Err(line) => line,
        };
        cx.global_mut::<McpHost>().finish(job.seq, Some(line));
    }
}

/// `mcp: {client} {tool} {target}`: what a call touched, never what it
/// carried. `target` is the `path` argument, else `name`, else empty;
/// `text`, `value`, bodies and every other argument stay out.
fn log_line(client: &str, tool: &str, args: &Value) -> String {
    let target = ["path", "name"]
        .iter()
        .find_map(|k| args.get(*k).and_then(Value::as_str))
        .unwrap_or("");
    let mut line = format!("mcp: {} {tool} {}", one_line(client), one_line(target));
    line.truncate(line.trim_end().len());
    line
}

/// The longest client or target a log line carries.
const LOG_FIELD_MAX: usize = 200;

/// `text` as one short, honest run of characters: control characters and
/// the Unicode line breaks and direction overrides that could fake a
/// second line or reorder one are dropped; past [`LOG_FIELD_MAX`] it is
/// cut and ends in `…`.
fn one_line(text: &str) -> String {
    let mut chars = text.chars().filter(|c| {
        !c.is_control()
            && !matches!(c, '\u{2028}' | '\u{2029}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
    });
    let mut out: String = chars.by_ref().take(LOG_FIELD_MAX).collect();
    if chars.next().is_some() {
        out.push('…');
    }
    out
}

/// Runs `job`'s tool; `Err` holds the error answer.
fn run(
    job: &Job,
    ws: WeakEntity<Workspace>,
    window: AnyWindowHandle,
    cx: &mut App,
) -> Result<ToolOutcome, String> {
    let Some(tool) = tools()
        .iter()
        .find(|(spec, _)| spec.name == job.name)
        .map(|(_, f)| *f)
    else {
        let error = RpcError {
            code: protocol::INVALID_PARAMS,
            message: format!("unknown tool: {}", job.name),
        };
        return Err(protocol::error_response(Some(&job.id), &error));
    };
    window
        .update(cx, |_, window, cx| {
            ws.update(cx, |ws, cx| tool(&job.args, ws, window, cx))
        })
        .ok()
        .and_then(Result::ok)
        .ok_or_else(|| {
            let closed = ToolResult::Error("curl-runner studio's window is closed".into());
            protocol::tool_call_result(&job.id, &closed)
        })
}

/// Waits on a long operation, up to its timeout or a cancel. Either way
/// the operation itself goes on.
fn wait(job: Job, task: Task<ToolResult>, cx: &mut App) {
    let (stop, stopped) = oneshot::channel::<()>();
    let Some(running) = host(cx)
        .and_then(|h| h.running.as_mut())
        .filter(|r| r.seq == job.seq)
    else {
        task.detach();
        return;
    };
    running.stop = Some(stop);
    let timer = cx.background_executor().timer(timeout(&job.args));
    let (seq, id) = (job.seq, job.id);
    cx.spawn(async move |cx| {
        let line = match select(task, select(timer, stopped)).await {
            Either::Left((result, _)) => Some(protocol::tool_call_result(&id, &result)),
            Either::Right((Either::Left(_), task)) => {
                task.detach();
                let timed_out = ToolResult::Ok(json!({"timed_out": true}));
                Some(protocol::tool_call_result(&id, &timed_out))
            }
            // Cancelled, disconnected or turned off: no answer.
            Either::Right((Either::Right(_), task)) => {
                task.detach();
                None
            }
        };
        cx.update(|cx| {
            if host(cx).is_some_and(|h| h.finish(seq, line)) {
                schedule_pump(cx);
            }
        });
    })
    .detach();
}

/// A call's `timeout_secs`: 60 by default, at most 600.
fn timeout(args: &Value) -> Duration {
    let secs = args
        .get("timeout_secs")
        .and_then(Value::as_f64)
        .filter(|s| s.is_finite() && *s >= 0.)
        .unwrap_or(DEFAULT_TIMEOUT_SECS)
        .min(MAX_TIMEOUT_SECS);
    Duration::from_secs_f64(secs)
}

#[cfg(test)]
impl McpHost {
    /// Feeds `event` as if the socket sent it.
    pub fn inject(event: Event, cx: &mut App) {
        if let Some(generation) = host(cx).map(|h| h.generation) {
            handle(generation, event, cx);
        }
    }

    /// Every line sent since the last call.
    pub fn take_sent(cx: &mut App) -> Vec<(u64, String)> {
        host(cx)
            .map(|h| std::mem::take(&mut h.sent))
            .unwrap_or_default()
    }

    pub fn state(conn: u64, cx: &App) -> Option<ConnState> {
        let h = cx.try_global::<McpHost>()?;
        h.connections.get(&conn).map(|c| c.state.clone())
    }

    /// The token prompts raised now carry.
    pub fn token(cx: &App) -> u64 {
        cx.try_global::<McpHost>().map_or(0, |h| h.generation)
    }

    pub fn serving(cx: &App) -> bool {
        cx.try_global::<McpHost>()
            .is_some_and(|h| h.server.is_some())
    }

    pub fn queued(cx: &App) -> usize {
        cx.try_global::<McpHost>().map_or(0, |h| h.queue.len())
    }
}

#[cfg(test)]
mod tests {
    use super::approval::testing::Log;
    use super::tools::testing::Finished;
    use super::{ConnState, Decision, McpHost};
    use super::{LOG_FIELD_MAX, approval, host, log_line};
    use crate::mcp::protocol::ClientInfo;
    use crate::mcp::socket::{Event, Peer, socket_path};
    use crate::model::settings::{McpSettings, Settings};
    use crate::ui::state::StateStore;
    use crate::ui::workspace::{Workspace, test_backend, test_secrets};
    use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
    use gpui_kit::{
        AnyWindowHandle, AppContext as _, Bounds, Entity, Point, TestAppContext, WindowBounds,
        WindowOptions, px, size,
    };
    use serde_json::{Value, json};
    use std::time::Duration;
    use tempfile::TempDir;

    const CLIENT: &str = "Claude Code";

    struct Fixture {
        _dir: TempDir,
        state: TempDir,
        window: AnyWindowHandle,
        ws: Entity<Workspace>,
    }

    impl Fixture {
        fn socket_exists(&self) -> bool {
            socket_path(self.state.path()).exists()
        }
    }

    /// A workspace window whose saved settings carry `mcp`, with the host
    /// started on them.
    fn open(cx: &mut TestAppContext, mcp: McpSettings) -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("smoke.yaml"),
            "request:\n  url: https://a.test\n",
        )
        .unwrap();
        let state = tempfile::tempdir().unwrap();
        let settings = Settings {
            mcp: mcp.clone(),
            ..Settings::default()
        };
        settings.save(state.path()).unwrap();
        let (root, base) = (dir.path().to_path_buf(), state.path().to_path_buf());
        let (window, ws) = cx.update(|cx| {
            gpui_kit::init(cx);
            super::super::app::init(cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds {
                    origin: Point::default(),
                    size: size(px(1200.), px(800.)),
                })),
                ..Default::default()
            };
            let store = StateStore::at(&base);
            let (window, ws) = gpui_kit::open_window(options, cx, |window, cx| {
                cx.new(|cx| {
                    Workspace::new(
                        Some(root),
                        store,
                        test_secrets(),
                        test_backend(),
                        window,
                        cx,
                    )
                })
            })
            .unwrap();
            super::init(ws.downgrade(), window, Some(base), &mcp, cx);
            (window, ws)
        });
        Fixture {
            _dir: dir,
            state,
            window,
            ws,
        }
    }

    fn inject(cx: &mut TestAppContext, event: Event) {
        cx.update(|cx| McpHost::inject(event, cx));
        cx.run_until_parked();
    }

    fn send(cx: &mut TestAppContext, conn: u64, msg: Value) {
        inject(
            cx,
            Event::Line {
                conn,
                line: msg.to_string(),
            },
        );
    }

    fn connect(cx: &mut TestAppContext, conn: u64) {
        let peer = Peer {
            pid: None,
            exe: None,
        };
        inject(cx, Event::Connected { conn, peer });
    }

    /// Connects `conn` and sends `initialize` as `client`; drops the answer.
    fn initialize(cx: &mut TestAppContext, conn: u64, client: &str) {
        connect(cx, conn);
        send(
            cx,
            conn,
            json!({"jsonrpc": "2.0", "id": 0, "method": "initialize",
                "params": {"protocolVersion": "2025-06-18", "capabilities": {},
                    "clientInfo": {"name": client, "version": "1.0"}}}),
        );
        let sent = answers(cx);
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].1["result"]["protocolVersion"], "2025-06-18");
    }

    fn call(cx: &mut TestAppContext, conn: u64, id: u64, tool: &str, args: Value) {
        send(
            cx,
            conn,
            json!({"jsonrpc": "2.0", "id": id, "method": "tools/call",
                "params": {"name": tool, "arguments": args}}),
        );
    }

    fn answers(cx: &mut TestAppContext) -> Vec<(u64, Value)> {
        cx.update(McpHost::take_sent)
            .into_iter()
            .map(|(conn, line)| (conn, serde_json::from_str(&line).unwrap()))
            .collect()
    }

    /// `(conn, id)` of each answer.
    fn ids(sent: &[(u64, Value)]) -> Vec<(u64, Value)> {
        sent.iter().map(|(c, v)| (*c, v["id"].clone())).collect()
    }

    /// A tool result's JSON payload.
    fn payload(v: &Value) -> Value {
        serde_json::from_str(v["result"]["content"][0]["text"].as_str().unwrap()).unwrap()
    }

    fn asked(cx: &mut TestAppContext) -> Vec<u64> {
        cx.update(|cx| cx.default_global::<Log>().asked.clone())
    }

    fn finished(cx: &mut TestAppContext) -> usize {
        cx.update(|cx| cx.default_global::<Finished>().0)
    }

    fn state(cx: &mut TestAppContext, conn: u64) -> Option<ConnState> {
        cx.update(|cx| McpHost::state(conn, cx))
    }

    fn remembered() -> McpSettings {
        McpSettings {
            enabled: false,
            allowed_clients: vec![CLIENT.into()],
        }
    }

    fn set_enabled(cx: &mut TestAppContext, f: &Fixture, on: bool) {
        // A real socket: its event thread wakes the drain off the test
        // scheduler's thread.
        cx.executor().allow_parking();
        let ws = f.ws.clone();
        cx.update_window(f.window, |_, window, cx| {
            ws.update(cx, |ws, cx| {
                ws.update_app_settings(|s| s.mcp.enabled = on, window, cx)
            })
        })
        .unwrap();
        cx.run_until_parked();
    }

    fn badge(cx: &mut TestAppContext, f: &Fixture) -> bool {
        cx.update_window(f.window, |_, window, cx| {
            window.render_frame(cx);
            window.try_find("title-ai").is_some()
                && window.try_find_by_label("AI connected").is_some()
        })
        .unwrap()
    }

    #[gpui_kit::test]
    fn badge_shows_only_with_an_approved_client(cx: &mut TestAppContext) {
        let f = open(cx, remembered());
        set_enabled(cx, &f, true);
        assert!(!badge(cx, &f), "no one connected");
        initialize(cx, 1, "Someone Else");
        assert!(!badge(cx, &f), "waiting for approval");
        click(cx, &f, "mcp-allow-once");
        cx.run_until_parked();
        assert!(badge(cx, &f), "approved");
        inject(cx, Event::Closed { conn: 1 });
        assert!(!badge(cx, &f), "gone with the connection");
        initialize(cx, 2, CLIENT);
        assert!(badge(cx, &f), "remembered clients are approved at once");
        set_enabled(cx, &f, false);
        assert!(!badge(cx, &f), "turning it off closes them");
    }

    #[gpui_kit::test]
    fn off_by_default_no_socket(cx: &mut TestAppContext) {
        let f = open(cx, McpSettings::default());
        cx.run_until_parked();
        assert!(!f.socket_exists());
        assert!(!cx.read(McpHost::serving));
    }

    #[gpui_kit::test]
    fn turning_on_creates_socket_and_off_removes_it(cx: &mut TestAppContext) {
        let f = open(cx, McpSettings::default());
        set_enabled(cx, &f, true);
        assert!(f.socket_exists());
        assert!(cx.read(McpHost::serving));
        // Saved too, through the settings path.
        assert!(Settings::load(f.state.path()).mcp.enabled);
        set_enabled(cx, &f, false);
        assert!(!f.socket_exists());
        assert!(!cx.read(McpHost::serving));
    }

    #[gpui_kit::test]
    fn socket_clients_reach_the_host(cx: &mut TestAppContext) {
        use std::io::{BufRead as _, BufReader, Write as _};
        let f = open(cx, remembered());
        set_enabled(cx, &f, true);
        let mut client =
            std::os::unix::net::UnixStream::connect(socket_path(f.state.path())).unwrap();
        client
            .set_read_timeout(Some(Duration::from_millis(10)))
            .unwrap();
        let init = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": {"clientInfo": {"name": CLIENT, "version": "1"}}});
        let echo = json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call",
            "params": {"name": "__echo", "arguments": {"x": 1}}});
        writeln!(client, "{init}\n{echo}").unwrap();
        let mut reader = BufReader::new(client);
        let (mut lines, mut line) = (Vec::new(), String::new());
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while lines.len() < 2 {
            assert!(std::time::Instant::now() < deadline, "no answer");
            cx.run_until_parked();
            // A timed-out read keeps what it got in `line`.
            let _ = reader.read_line(&mut line);
            if line.ends_with('\n') {
                lines.push(serde_json::from_str::<Value>(&line).unwrap());
                line.clear();
            }
        }
        assert_eq!(lines[0]["id"], 1);
        assert_eq!(payload(&lines[1]), json!({"x": 1}));
        assert_eq!(cx.read(super::approved_count), 1);
        set_enabled(cx, &f, false);
    }

    #[gpui_kit::test]
    fn bare_probe_never_asks(cx: &mut TestAppContext) {
        let _f = open(cx, McpSettings::default());
        connect(cx, 1);
        inject(cx, Event::Closed { conn: 1 });
        assert!(asked(cx).is_empty());
        assert!(answers(cx).is_empty());
        assert_eq!(state(cx, 1), None);
    }

    #[gpui_kit::test]
    fn calls_wait_for_approval(cx: &mut TestAppContext) {
        let f = open(cx, McpSettings::default());
        connect(cx, 1);
        // Before `initialize`: nobody is asked, calls wait.
        call(cx, 1, 1, "__echo", json!({"a": 1}));
        assert!(asked(cx).is_empty());
        initialize(cx, 1, CLIENT);
        assert_eq!(asked(cx), [1]);
        let client = ClientInfo {
            name: CLIENT.into(),
            version: "1.0".into(),
        };
        assert_eq!(
            state(cx, 1),
            Some(ConnState::AwaitingApproval {
                client: client.clone()
            })
        );
        call(cx, 1, 2, "__echo", json!({"b": 2}));
        // Listing and pings answer at once.
        send(
            cx,
            1,
            json!({"jsonrpc": "2.0", "id": 3, "method": "tools/list"}),
        );
        send(cx, 1, json!({"jsonrpc": "2.0", "id": 4, "method": "ping"}));
        let sent = answers(cx);
        assert_eq!(ids(&sent), [(1, json!(3)), (1, json!(4))]);
        let names: Vec<_> = sent[0].1["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap().to_owned())
            .collect();
        assert!(names.contains(&"__echo".to_owned()));
        assert_eq!(cx.read(super::approved_count), 0);

        cx.update(|cx| McpHost::resolve_approval(McpHost::token(cx), 1, Decision::AllowOnce, cx));
        cx.run_until_parked();
        let sent = answers(cx);
        assert_eq!(ids(&sent), [(1, json!(1)), (1, json!(2))]);
        assert_eq!(payload(&sent[0].1), json!({"a": 1}));
        assert_eq!(state(cx, 1), Some(ConnState::Approved { client }));
        assert_eq!(cx.read(super::approved_count), 1);
        // Once: nothing remembered.
        assert!(!Settings::load(f.state.path()).mcp.allows(CLIENT));
    }

    #[gpui_kit::test]
    fn remembered_client_is_approved_at_initialize(cx: &mut TestAppContext) {
        let _f = open(cx, remembered());
        initialize(cx, 1, CLIENT);
        call(cx, 1, 1, "__echo", json!({}));
        assert_eq!(ids(&answers(cx)), [(1, json!(1))]);
        assert!(asked(cx).is_empty());
        // The name is matched exactly.
        initialize(cx, 2, "claude code");
        assert_eq!(asked(cx), [2]);
    }

    #[gpui_kit::test]
    fn always_allow_remembers_the_client(cx: &mut TestAppContext) {
        let f = open(cx, McpSettings::default());
        initialize(cx, 1, CLIENT);
        call(cx, 1, 1, "__echo", json!({}));
        cx.update(|cx| McpHost::resolve_approval(McpHost::token(cx), 1, Decision::AlwaysAllow, cx));
        cx.run_until_parked();
        assert_eq!(ids(&answers(cx)), [(1, json!(1))]);
        assert!(Settings::load(f.state.path()).mcp.allows(CLIENT));
        assert!(f.ws.read_with(cx, |ws, _| ws.settings.mcp.allows(CLIENT)));
        // The next connection from it isn't asked.
        initialize(cx, 2, CLIENT);
        assert_eq!(asked(cx), [1]);
        assert!(matches!(state(cx, 2), Some(ConnState::Approved { .. })));
    }

    #[gpui_kit::test]
    fn always_allow_with_settings_open_goes_through_the_page(cx: &mut TestAppContext) {
        use crate::ui::settings_view::AppPage;
        let f = open(cx, McpSettings::default());
        let ws = f.ws.clone();
        cx.update_window(f.window, |_, window, cx| {
            ws.update(cx, |ws, cx| {
                ws.open_app_settings(AppPage::General, window, cx)
            })
        })
        .unwrap();
        initialize(cx, 1, CLIENT);
        cx.update(|cx| McpHost::resolve_approval(McpHost::token(cx), 1, Decision::AlwaysAllow, cx));
        cx.run_until_parked();
        f.ws.read_with(cx, |ws, cx| {
            let page = ws.app_settings.as_ref().unwrap().read(cx);
            assert!(page.settings().mcp.allows(CLIENT), "the page shows it");
            assert!(ws.settings.mcp.allows(CLIENT));
        });
        assert!(Settings::load(f.state.path()).mcp.allows(CLIENT));
    }

    #[gpui_kit::test]
    fn deny_answers_queued_calls_and_closes(cx: &mut TestAppContext) {
        let _f = open(cx, McpSettings::default());
        initialize(cx, 1, CLIENT);
        call(cx, 1, 1, "__echo", json!({}));
        call(cx, 1, 2, "__echo", json!({}));
        cx.update(|cx| McpHost::resolve_approval(McpHost::token(cx), 1, Decision::Deny, cx));
        cx.run_until_parked();
        let sent = answers(cx);
        assert_eq!(ids(&sent), [(1, json!(1)), (1, json!(2))]);
        assert!(sent.iter().all(|(_, v)| v["error"]["code"].is_i64()));
        assert_eq!(state(cx, 1), Some(ConnState::Closed));
        // Later calls get nothing; the close removes it.
        call(cx, 1, 3, "__echo", json!({}));
        assert!(answers(cx).is_empty());
        inject(cx, Event::Closed { conn: 1 });
        assert_eq!(state(cx, 1), None);
    }

    #[gpui_kit::test]
    fn calls_run_one_at_a_time_in_order(cx: &mut TestAppContext) {
        let _f = open(cx, remembered());
        initialize(cx, 1, CLIENT);
        initialize(cx, 2, CLIENT);
        call(cx, 1, 1, "__wait", json!({"ms": 1000}));
        call(cx, 2, 1, "__echo", json!({"n": 2}));
        call(cx, 1, 2, "__echo", json!({"n": 3}));
        assert!(answers(cx).is_empty(), "the echo waits behind the wait");
        cx.executor().advance_clock(Duration::from_millis(1000));
        cx.run_until_parked();
        let sent = answers(cx);
        assert_eq!(ids(&sent), [(1, json!(1)), (2, json!(1)), (1, json!(2))]);
        assert_eq!(payload(&sent[0].1), json!({"waited": 1000}));
        assert_eq!(payload(&sent[2].1), json!({"n": 3}));
    }

    #[test]
    fn log_line_names_client_tool_and_target() {
        let line = |a| log_line("Claude Code", "write_file", &a);
        assert_eq!(
            line(json!({"path": "a/b.yaml", "name": "x"})),
            "mcp: Claude Code write_file a/b.yaml"
        );
        assert_eq!(
            line(json!({"name": "TOKEN"})),
            "mcp: Claude Code write_file TOKEN"
        );
        assert_eq!(line(json!({})), "mcp: Claude Code write_file");
        assert_eq!(line(json!({"path": 3})), "mcp: Claude Code write_file");
        assert_eq!(
            line(json!({"path": "a\nb\r.yaml"})),
            "mcp: Claude Code write_file ab.yaml"
        );
    }

    #[test]
    fn log_line_drops_spoofing_characters() {
        let line = log_line(
            "c\u{202E}x",
            "t",
            &json!({"path": "a\u{2028}b\u{2029}c\u{202A}d\u{2069}e\u{1b}[31m"}),
        );
        assert_eq!(line, "mcp: cx t abcde[31m");
    }

    #[test]
    fn log_line_caps_client_and_target() {
        let long = "x".repeat(500);
        let line = log_line(&long, "t", &json!({"path": long}));
        let field = format!("{}…", "x".repeat(200));
        assert_eq!(line, format!("mcp: {field} t {field}"));
        let exact = "y".repeat(200);
        assert_eq!(
            log_line("c", "t", &json!({"path": exact})),
            format!("mcp: c t {exact}")
        );
    }

    #[test]
    fn log_line_never_contains_values() {
        let secret = "s3cr3t-value";
        let args = json!({"path": "a.yaml", "text": secret, "name": "K", "value": secret,
            "body": secret, "url": "https://x.test/?token=s3cr3t-value"});
        let line = log_line("c", "write_file", &args);
        assert!(!line.contains(secret) && !line.contains("token"), "{line}");
        assert_eq!(line, "mcp: c write_file a.yaml");
    }

    /// Records `mcp: ` log lines, to see what the host really logs. The
    /// logger is process-wide: tests read only the lines their own marker
    /// names.
    struct Capture;
    static LINES: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
    impl log::Log for Capture {
        fn enabled(&self, _: &log::Metadata) -> bool {
            true
        }
        fn log(&self, r: &log::Record) {
            let line = r.args().to_string();
            if line.starts_with("mcp: ") {
                LINES.lock().unwrap().push(line);
            }
        }
        fn flush(&self) {}
    }

    /// Installs [`Capture`] once; false when another logger got there first.
    fn capture_installed() -> bool {
        static INSTALLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *INSTALLED.get_or_init(|| {
            let ok = log::set_logger(&Capture).is_ok();
            log::set_max_level(log::LevelFilter::Info);
            ok
        })
    }

    #[gpui_kit::test]
    fn the_host_logs_each_call_without_values(cx: &mut TestAppContext) {
        assert!(
            capture_installed(),
            "another logger is installed: the capture can't see the host's lines"
        );
        let _f = open(cx, remembered());
        initialize(cx, 1, CLIENT);
        call(
            cx,
            1,
            1,
            "__echo",
            json!({"path": "log-probe.yaml", "text": "TEXTVALUE", "value": "SETVALUE"}),
        );
        answers(cx);
        let mine: Vec<String> = LINES
            .lock()
            .unwrap()
            .iter()
            .filter(|l| l.contains("log-probe.yaml"))
            .cloned()
            .collect();
        assert_eq!(mine, [format!("mcp: {CLIENT} __echo log-probe.yaml")]);
    }

    #[gpui_kit::test]
    fn unknown_tool_is_an_error(cx: &mut TestAppContext) {
        let _f = open(cx, remembered());
        initialize(cx, 1, CLIENT);
        call(cx, 1, 1, "nope", json!({}));
        call(cx, 1, 2, "__echo", json!({}));
        let sent = answers(cx);
        assert_eq!(ids(&sent), [(1, json!(1)), (1, json!(2))]);
        assert_eq!(sent[0].1["error"]["code"], -32602);
    }

    #[gpui_kit::test]
    fn disconnect_drops_queued_calls(cx: &mut TestAppContext) {
        let _f = open(cx, remembered());
        initialize(cx, 1, CLIENT);
        initialize(cx, 2, CLIENT);
        call(cx, 1, 1, "__wait", json!({"ms": 1000}));
        call(cx, 2, 1, "__echo", json!({}));
        call(cx, 1, 2, "__echo", json!({}));
        inject(cx, Event::Closed { conn: 2 });
        cx.executor().advance_clock(Duration::from_millis(1000));
        cx.run_until_parked();
        assert_eq!(ids(&answers(cx)), [(1, json!(1)), (1, json!(2))]);
        assert_eq!(state(cx, 2), None);
    }

    #[gpui_kit::test]
    fn disconnect_stops_waiting_on_its_running_call(cx: &mut TestAppContext) {
        let _f = open(cx, remembered());
        initialize(cx, 1, CLIENT);
        initialize(cx, 2, CLIENT);
        call(cx, 1, 1, "__wait", json!({"ms": 1000}));
        call(cx, 2, 1, "__echo", json!({}));
        inject(cx, Event::Closed { conn: 1 });
        assert_eq!(ids(&answers(cx)), [(2, json!(1))]);
        cx.executor().advance_clock(Duration::from_millis(1000));
        cx.run_until_parked();
        assert!(answers(cx).is_empty());
        assert_eq!(finished(cx), 1, "the operation went on");
    }

    #[gpui_kit::test]
    fn cancel_drops_a_queued_call(cx: &mut TestAppContext) {
        let _f = open(cx, remembered());
        initialize(cx, 1, CLIENT);
        call(cx, 1, 1, "__wait", json!({"ms": 1000}));
        call(cx, 1, 2, "__echo", json!({}));
        call(cx, 1, 3, "__echo", json!({}));
        let cancel = |id| {
            json!({"jsonrpc": "2.0", "method": "notifications/cancelled",
                "params": {"requestId": id}})
        };
        send(cx, 1, cancel(2));
        cx.executor().advance_clock(Duration::from_millis(1000));
        cx.run_until_parked();
        assert_eq!(ids(&answers(cx)), [(1, json!(1)), (1, json!(3))]);
        // The running one: no answer, the operation goes on.
        call(cx, 1, 4, "__wait", json!({"ms": 1000}));
        call(cx, 1, 5, "__echo", json!({}));
        send(cx, 1, cancel(4));
        assert_eq!(ids(&answers(cx)), [(1, json!(5))]);
        cx.executor().advance_clock(Duration::from_millis(1000));
        cx.run_until_parked();
        assert!(answers(cx).is_empty());
        assert_eq!(finished(cx), 2);
    }

    #[gpui_kit::test]
    fn timeout_answers_and_operation_continues(cx: &mut TestAppContext) {
        let _f = open(cx, remembered());
        initialize(cx, 1, CLIENT);
        call(cx, 1, 1, "__wait", json!({"ms": 5000, "timeout_secs": 1}));
        call(cx, 1, 2, "__echo", json!({}));
        cx.executor().advance_clock(Duration::from_millis(999));
        cx.run_until_parked();
        assert!(answers(cx).is_empty());
        cx.executor().advance_clock(Duration::from_millis(1));
        cx.run_until_parked();
        let sent = answers(cx);
        assert_eq!(ids(&sent), [(1, json!(1)), (1, json!(2))]);
        assert_eq!(payload(&sent[0].1), json!({"timed_out": true}));
        assert_eq!(finished(cx), 0);
        cx.executor().advance_clock(Duration::from_millis(4000));
        cx.run_until_parked();
        assert_eq!(finished(cx), 1, "the operation went on");
        assert!(answers(cx).is_empty(), "answered once");
    }

    #[gpui_kit::test]
    fn timeout_defaults_to_60_and_caps_at_600(cx: &mut TestAppContext) {
        let _f = open(cx, remembered());
        initialize(cx, 1, CLIENT);
        call(cx, 1, 1, "__wait", json!({"ms": 100_000}));
        cx.executor().advance_clock(Duration::from_secs(59));
        cx.run_until_parked();
        assert!(answers(cx).is_empty());
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        assert_eq!(ids(&answers(cx)), [(1, json!(1))]);
        call(
            cx,
            1,
            2,
            "__wait",
            json!({"ms": 1_000_000, "timeout_secs": 9999}),
        );
        cx.executor().advance_clock(Duration::from_secs(599));
        cx.run_until_parked();
        assert!(answers(cx).is_empty());
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        assert_eq!(ids(&answers(cx)), [(1, json!(2))]);
    }

    #[gpui_kit::test]
    fn turning_off_closes_connections_and_queue(cx: &mut TestAppContext) {
        let f = open(cx, remembered());
        set_enabled(cx, &f, true);
        assert!(f.socket_exists());
        // One approved client mid-call, another waiting on the prompt with
        // a queued call.
        initialize(cx, 1, CLIENT);
        call(cx, 1, 1, "__wait", json!({"ms": 1000}));
        call(cx, 1, 2, "__echo", json!({}));
        initialize(cx, 2, "Other");
        call(cx, 2, 1, "__echo", json!({}));
        assert_eq!(asked(cx), [2]);
        set_enabled(cx, &f, false);
        assert!(!f.socket_exists());
        assert_eq!(cx.read(super::approved_count), 0);
        assert_eq!(state(cx, 1), None);
        assert_eq!(state(cx, 2), None);
        assert_eq!(cx.read(McpHost::queued), 0);
        assert_eq!(cx.update(|cx| cx.default_global::<Log>().dismissed), 1);
        // A late answer from the prompt changes nothing.
        cx.update(|cx| McpHost::resolve_approval(McpHost::token(cx), 2, Decision::AllowOnce, cx));
        cx.executor().advance_clock(Duration::from_millis(1000));
        cx.run_until_parked();
        assert!(answers(cx).is_empty());
        assert_eq!(finished(cx), 1, "the operation went on");
    }

    /// The prompt's window: any window but the workspace's.
    fn prompt_window(cx: &mut TestAppContext, f: &Fixture) -> Option<AnyWindowHandle> {
        cx.update(|cx| cx.windows())
            .into_iter()
            .find(|w| *w != f.window)
    }

    fn windows(cx: &mut TestAppContext) -> usize {
        cx.update(|cx| cx.windows().len())
    }

    fn click_in(cx: &mut TestAppContext, window: AnyWindowHandle, id: &'static str) {
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click(id, cx);
        })
        .unwrap();
        cx.run_until_parked();
    }

    /// Clicks once the prompt's buttons are armed.
    fn click(cx: &mut TestAppContext, f: &Fixture, id: &'static str) {
        let window = prompt_window(cx, f).expect("a prompt is open");
        cx.executor().advance_clock(approval::ARM_AFTER);
        cx.run_until_parked();
        click_in(cx, window, id);
    }

    fn has_button(cx: &mut TestAppContext, f: &Fixture, id: &'static str) -> bool {
        let window = prompt_window(cx, f).expect("a prompt is open");
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.try_find(id).is_some()
        })
        .unwrap()
    }

    /// The prompt on screen, as its accessible label.
    fn prompt(cx: &mut TestAppContext, f: &Fixture) -> Option<String> {
        cx.run_until_parked();
        let window = prompt_window(cx, f)?;
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window
                .try_find("mcp-approval")
                .map(|e| e.label().unwrap_or_default().to_owned())
        })
        .unwrap()
    }

    fn connect_from(cx: &mut TestAppContext, conn: u64, exe: &str, client: &str) {
        let peer = Peer {
            pid: None,
            exe: Some(exe.into()),
        };
        inject(cx, Event::Connected { conn, peer });
        send(
            cx,
            conn,
            json!({"jsonrpc": "2.0", "id": 0, "method": "initialize",
                "params": {"protocolVersion": "2025-06-18", "capabilities": {},
                    "clientInfo": {"name": client, "version": "1.0"}}}),
        );
        answers(cx);
    }

    #[gpui_kit::test]
    fn prompt_names_client_and_program(cx: &mut TestAppContext) {
        let f = open(cx, McpSettings::default());
        assert_eq!(prompt(cx, &f), None);
        connect_from(cx, 1, "/Applications/Claude.app/claude", CLIENT);
        assert_eq!(
            prompt(cx, &f).as_deref(),
            Some(
                "Allow Claude Code to control curl-runner studio? \
                 /Applications/Claude.app/claude wants full control: it can run requests, \
                 edit files, sync, publish and share as you."
            )
        );
        // Without a known program.
        initialize(cx, 2, "Other");
        click(cx, &f, "mcp-deny");
        assert!(prompt(cx, &f).unwrap().contains("Unknown program wants"));
    }

    #[gpui_kit::test]
    fn prompt_shows_the_client_name_on_one_short_line(cx: &mut TestAppContext) {
        let f = open(cx, McpSettings::default());
        let long = format!("Evil\nAllow\u{202E}{}", "x".repeat(300));
        connect_from(cx, 1, "/a", &long);
        let shown = prompt(cx, &f).unwrap();
        let name = format!(
            "EvilAllow{}…",
            "x".repeat(LOG_FIELD_MAX - "EvilAllow".len())
        );
        assert!(
            shown.starts_with(&format!("Allow {name} to control curl-runner studio?")),
            "{shown}"
        );
        assert!(has_button(cx, &f, "mcp-allow-always"));
    }

    #[gpui_kit::test]
    fn nameless_client_is_unknown_and_never_remembered(cx: &mut TestAppContext) {
        let f = open(cx, McpSettings::default());
        connect_from(cx, 1, "/a", "\n");
        assert!(
            prompt(cx, &f)
                .unwrap()
                .starts_with("Allow Unknown client to control curl-runner studio?")
        );
        assert!(!has_button(cx, &f, "mcp-allow-always"));
        assert!(has_button(cx, &f, "mcp-allow-once"));
        // Even asked directly, an empty name isn't remembered.
        let token = cx.update(|cx| host(cx).unwrap().generation);
        cx.update(|cx| McpHost::resolve_approval(token, 1, Decision::AlwaysAllow, cx));
        cx.run_until_parked();
        assert!(matches!(state(cx, 1), Some(ConnState::Approved { .. })));
        let saved = Settings::load(f.state.path()).mcp;
        assert!(!saved.allows("") && !saved.allows("\n"), "{saved:?}");
        assert!(cx.update(|cx| host(cx).unwrap().settings.allowed_clients.is_empty()));
    }

    #[gpui_kit::test]
    fn prompt_buttons_arm_after_a_moment(cx: &mut TestAppContext) {
        let f = open(cx, McpSettings::default());
        initialize(cx, 1, CLIENT);
        let window = prompt_window(cx, &f).unwrap();
        click_in(cx, window, "mcp-allow-once");
        assert!(matches!(
            state(cx, 1),
            Some(ConnState::AwaitingApproval { .. })
        ));
        cx.executor()
            .advance_clock(approval::ARM_AFTER - Duration::from_millis(1));
        cx.run_until_parked();
        click_in(cx, window, "mcp-allow-once");
        assert!(matches!(
            state(cx, 1),
            Some(ConnState::AwaitingApproval { .. })
        ));
        cx.executor().advance_clock(Duration::from_millis(1));
        cx.run_until_parked();
        click_in(cx, window, "mcp-allow-once");
        assert!(matches!(state(cx, 1), Some(ConnState::Approved { .. })));
    }

    #[gpui_kit::test]
    fn deny_answers_before_the_buttons_arm(cx: &mut TestAppContext) {
        let f = open(cx, McpSettings::default());
        initialize(cx, 1, CLIENT);
        let window = prompt_window(cx, &f).unwrap();
        click_in(cx, window, "mcp-deny");
        assert_eq!(state(cx, 1), Some(ConnState::Closed));
    }

    #[gpui_kit::test]
    fn prompt_shows_the_program_on_one_short_line(cx: &mut TestAppContext) {
        let f = open(cx, McpSettings::default());
        let exe = format!("/a\nb\u{202E}{}", "x".repeat(300));
        connect_from(cx, 1, &exe, CLIENT);
        let shown = prompt(cx, &f).unwrap();
        let program = format!("/ab{}…", "x".repeat(LOG_FIELD_MAX - "/ab".len()));
        assert!(
            shown.ends_with(&format!(
                "? {program} wants full control: it can run requests, edit files, sync, \
                 publish and share as you."
            )),
            "{shown}"
        );
    }

    #[gpui_kit::test]
    fn allow_once_approves_without_remembering(cx: &mut TestAppContext) {
        let f = open(cx, McpSettings::default());
        initialize(cx, 1, CLIENT);
        call(cx, 1, 1, "__echo", json!({}));
        click(cx, &f, "mcp-allow-once");
        assert_eq!(ids(&answers(cx)), [(1, json!(1))]);
        assert!(matches!(state(cx, 1), Some(ConnState::Approved { .. })));
        assert!(!Settings::load(f.state.path()).mcp.allows(CLIENT));
        assert_eq!(prompt(cx, &f), None);
    }

    #[gpui_kit::test]
    fn always_allow_remembers(cx: &mut TestAppContext) {
        let f = open(cx, McpSettings::default());
        initialize(cx, 1, CLIENT);
        click(cx, &f, "mcp-allow-always");
        assert!(matches!(state(cx, 1), Some(ConnState::Approved { .. })));
        assert!(Settings::load(f.state.path()).mcp.allows(CLIENT));
        assert_eq!(prompt(cx, &f), None);
    }

    #[gpui_kit::test]
    fn deny_closes_with_error(cx: &mut TestAppContext) {
        let f = open(cx, McpSettings::default());
        initialize(cx, 1, CLIENT);
        call(cx, 1, 1, "__echo", json!({}));
        click(cx, &f, "mcp-deny");
        let sent = answers(cx);
        assert_eq!(ids(&sent), [(1, json!(1))]);
        assert_eq!(sent[0].1["error"]["code"], -32001);
        assert_eq!(
            sent[0].1["error"]["message"],
            "Denied in curl-runner studio"
        );
        assert_eq!(state(cx, 1), Some(ConnState::Closed));
        assert_eq!(prompt(cx, &f), None);
    }

    #[gpui_kit::test]
    fn unanswered_prompt_denies_after_two_minutes(cx: &mut TestAppContext) {
        let f = open(cx, McpSettings::default());
        initialize(cx, 1, CLIENT);
        call(cx, 1, 1, "__echo", json!({}));
        cx.executor().advance_clock(Duration::from_secs(119));
        cx.run_until_parked();
        assert!(answers(cx).is_empty());
        assert!(matches!(
            state(cx, 1),
            Some(ConnState::AwaitingApproval { .. })
        ));
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        let sent = answers(cx);
        assert_eq!(sent[0].1["error"]["code"], -32001);
        assert_eq!(state(cx, 1), Some(ConnState::Closed));
        assert_eq!(prompt(cx, &f), None);
    }

    #[gpui_kit::test]
    fn waiting_connections_queue_one_prompt_at_a_time(cx: &mut TestAppContext) {
        let f = open(cx, McpSettings::default());
        connect_from(cx, 1, "/a", "First");
        connect_from(cx, 2, "/b", "Second");
        assert!(prompt(cx, &f).unwrap().starts_with("Allow First"));
        click(cx, &f, "mcp-allow-once");
        assert!(prompt(cx, &f).unwrap().starts_with("Allow Second"));
        click(cx, &f, "mcp-deny");
        assert_eq!(prompt(cx, &f), None);
        assert!(matches!(state(cx, 1), Some(ConnState::Approved { .. })));
        assert_eq!(state(cx, 2), Some(ConnState::Closed));
    }

    #[gpui_kit::test]
    fn a_queued_prompt_times_out_from_when_it_shows(cx: &mut TestAppContext) {
        let f = open(cx, McpSettings::default());
        connect_from(cx, 1, "/a", "First");
        connect_from(cx, 2, "/b", "Second");
        cx.executor().advance_clock(Duration::from_secs(100));
        click(cx, &f, "mcp-allow-once");
        cx.executor().advance_clock(Duration::from_secs(100));
        cx.run_until_parked();
        assert!(matches!(
            state(cx, 2),
            Some(ConnState::AwaitingApproval { .. })
        ));
        cx.executor().advance_clock(Duration::from_secs(20));
        cx.run_until_parked();
        assert_eq!(state(cx, 2), Some(ConnState::Closed));
    }

    #[gpui_kit::test]
    fn a_stale_token_answers_nothing(cx: &mut TestAppContext) {
        let f = open(cx, McpSettings::default());
        set_enabled(cx, &f, true);
        initialize(cx, 1, "Old");
        let old = cx.update(|cx| McpHost::token(cx));
        set_enabled(cx, &f, false);
        set_enabled(cx, &f, true);
        // Conn ids restart: another client is conn 1 now.
        initialize(cx, 1, "New");
        assert!(prompt(cx, &f).unwrap().starts_with("Allow New"));
        cx.update(|cx| McpHost::resolve_approval(old, 1, Decision::AlwaysAllow, cx));
        cx.run_until_parked();
        assert!(matches!(
            state(cx, 1),
            Some(ConnState::AwaitingApproval { .. })
        ));
        assert!(!Settings::load(f.state.path()).mcp.allows("New"));
        assert!(prompt(cx, &f).is_some(), "still asking");
    }

    #[gpui_kit::test]
    fn a_closed_connection_takes_its_prompt_away(cx: &mut TestAppContext) {
        let f = open(cx, McpSettings::default());
        connect_from(cx, 1, "/a", "First");
        connect_from(cx, 2, "/b", "Second");
        // The queued one leaves: the shown one stays, nothing follows it.
        inject(cx, Event::Closed { conn: 2 });
        assert!(prompt(cx, &f).unwrap().starts_with("Allow First"));
        // The shown one leaves: its prompt goes.
        inject(cx, Event::Closed { conn: 1 });
        assert_eq!(prompt(cx, &f), None);
        // A new one is asked as usual.
        connect_from(cx, 3, "/c", "Third");
        assert!(prompt(cx, &f).unwrap().starts_with("Allow Third"));
    }

    #[gpui_kit::test]
    fn turning_off_closes_the_prompt(cx: &mut TestAppContext) {
        let f = open(cx, McpSettings::default());
        set_enabled(cx, &f, true);
        initialize(cx, 1, CLIENT);
        initialize(cx, 2, "Other");
        assert!(prompt(cx, &f).is_some());
        set_enabled(cx, &f, false);
        assert_eq!(prompt(cx, &f), None);
        // Nothing queued comes up later.
        cx.executor().advance_clock(Duration::from_secs(300));
        cx.run_until_parked();
        assert_eq!(prompt(cx, &f), None);
    }

    /// Opens a dialog of another flow in the workspace window (a lone
    /// `other-ok` button).
    fn open_other(cx: &mut TestAppContext, f: &Fixture) {
        use gpui_kit::ParentElement as _;
        use gpui_kit::component::WindowExt as _;
        use gpui_kit::component::button::Button;
        cx.update_window(f.window, |_, window, cx| {
            window.open_dialog(cx, |d, _, _| {
                d.child(Button::new("other-ok").label("Other"))
            });
        })
        .unwrap();
        cx.run_until_parked();
    }

    /// Another flow closes its dialog: the newest one.
    fn close_newest(cx: &mut TestAppContext, f: &Fixture) {
        use gpui_kit::component::WindowExt as _;
        cx.update_window(f.window, |_, window, cx| window.close_dialog(cx))
            .unwrap();
        // Past its exit animation.
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
    }

    /// Whether the workspace window shows another flow's dialog.
    fn other_open(cx: &mut TestAppContext, f: &Fixture) -> bool {
        use gpui_kit::component::WindowExt as _;
        cx.update_window(f.window, |_, window, cx| {
            window.render_frame(cx);
            window.has_active_dialog(cx) && window.try_find("other-ok").is_some()
        })
        .unwrap()
    }

    /// Every way a prompt ends leaves one window (the workspace's), and
    /// another flow's dialog opened before or after it is untouched and
    /// still closes on its own.
    #[gpui_kit::test]
    fn prompt_window_goes_and_other_dialogs_stay(cx: &mut TestAppContext) {
        #[derive(Clone, Copy)]
        enum End {
            AllowOnce,
            AlwaysAllow,
            Deny,
            Timeout,
            ClientLeaves,
            TurnedOff,
        }
        for (i, end) in [
            End::AllowOnce,
            End::AlwaysAllow,
            End::Deny,
            End::Timeout,
            End::ClientLeaves,
            End::TurnedOff,
        ]
        .into_iter()
        .enumerate()
        {
            for dialog_first in [true, false] {
                let f = open(cx, McpSettings::default());
                set_enabled(cx, &f, true);
                assert_eq!(windows(cx), 1);
                if dialog_first {
                    open_other(cx, &f);
                }
                initialize(cx, 1, CLIENT);
                if !dialog_first {
                    open_other(cx, &f);
                }
                cx.run_until_parked();
                assert_eq!(windows(cx), 2, "case {i}: the prompt has its own window");
                match end {
                    End::AllowOnce => click(cx, &f, "mcp-allow-once"),
                    End::AlwaysAllow => click(cx, &f, "mcp-allow-always"),
                    End::Deny => click(cx, &f, "mcp-deny"),
                    End::Timeout => {
                        cx.executor().advance_clock(Duration::from_secs(120));
                        cx.run_until_parked();
                    }
                    End::ClientLeaves => inject(cx, Event::Closed { conn: 1 }),
                    End::TurnedOff => set_enabled(cx, &f, false),
                }
                assert_eq!(windows(cx), 1, "case {i}: the prompt window is gone");
                assert!(other_open(cx, &f), "case {i}: the other dialog stays");
                close_newest(cx, &f);
                assert!(!other_open(cx, &f), "case {i}: and closes by itself");
                assert!(!cx.update(|cx| cx.default_global::<Log>().asked.is_empty()));
                // Next case: a fresh app.
                cx.update(|cx| {
                    for w in cx.windows() {
                        let _ = w.update(cx, |_, window, _| window.remove_window());
                    }
                });
                cx.run_until_parked();
            }
        }
    }

    #[gpui_kit::test]
    fn waiting_prompts_share_one_window_at_a_time(cx: &mut TestAppContext) {
        let f = open(cx, McpSettings::default());
        connect_from(cx, 1, "/a", "First");
        connect_from(cx, 2, "/b", "Second");
        assert_eq!(windows(cx), 2);
        click(cx, &f, "mcp-allow-once");
        assert_eq!(windows(cx), 2, "the next one took its place");
        assert!(prompt(cx, &f).unwrap().starts_with("Allow Second"));
        click(cx, &f, "mcp-deny");
        assert_eq!(windows(cx), 1);
    }

    #[gpui_kit::test]
    fn closing_the_prompt_window_denies(cx: &mut TestAppContext) {
        let f = open(cx, McpSettings::default());
        initialize(cx, 1, CLIENT);
        call(cx, 1, 1, "__echo", json!({}));
        let window = prompt_window(cx, &f).unwrap();
        // The title bar's close button.
        let mut visual = gpui_kit::VisualTestContext::from_window(window, cx);
        assert!(visual.simulate_close());
        cx.run_until_parked();
        assert_eq!(state(cx, 1), Some(ConnState::Closed));
        assert_eq!(answers(cx)[0].1["error"]["code"], -32001);
        assert_eq!(windows(cx), 1);
    }

    #[gpui_kit::test]
    fn closing_the_workspace_closes_the_prompt(cx: &mut TestAppContext) {
        let f = open(cx, McpSettings::default());
        set_enabled(cx, &f, true);
        initialize(cx, 1, CLIENT);
        assert_eq!(windows(cx), 2);
        cx.update_window(f.window, |_, window, _| window.remove_window())
            .unwrap();
        cx.run_until_parked();
        assert_eq!(windows(cx), 0, "no window keeps the app alive");
        assert_eq!(state(cx, 1), None, "the connection is dropped");
        assert!(!cx.read(McpHost::serving));
        assert!(!f.socket_exists());
    }
}
