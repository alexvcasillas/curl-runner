//! The root view: owns the [`AppState`], the editors and the file watcher,
//! and lays out title bar, sidebar, editor and status bar.

use super::app::{
    CloseTab, CopyAsCurl, Import, NewCollection, NewRequest, OpenEnvironments, OpenFolder,
    OpenFromCloud, OpenHistory, OpenPalette, OpenSettings, OpenSharedLink, Publish, QuickFix,
    Rerun, RunActive, RunCollection, RunRequestUnderCursor, SaveFile, ShareCollection, Stop,
    SwitchCollection, ToggleProblems, Walkthrough, ui_font,
};
use super::collection_settings::{CollectionSettings, EnvStatus, SettingsEvent};
use super::diagnostic_popover::DiagnosticHover;
use super::diagnostics_view::DiagnosticsView;
use super::first_launch::{FirstLaunchEvent, FirstLaunchView};
use super::history_view::{HistoryView, HistoryViewEvent, usage_text};
use super::inspector::{InspectorTab, env_label};
use super::problems_panel::PanelTab;
use super::result_marks::ResultMarks;
use super::run_view::{Labels, RunView, RunViewEvent};
use super::runs::Runs;
use super::settings_view::{Accounts, AppPage, AppSettingsEvent, CollectionInfo, SettingsView};
use super::sign_in::{SignInEvent, SignInView};
use super::state::{AppState, Connection, RecentEntry, StateStore};
use super::status_bar::{RunLine, StatusBar, StatusBarEvent, source_groups};
use super::watch;
use super::{color, sidebar::request_label};
use crate::model::backend::{Backend, CollectionKey, Server};
use crate::model::collection::{Collection, TreeNode, request_at_line, request_lines};
use crate::model::collection_meta::CollectionMeta;
use crate::model::document::CloseDecision;
use crate::model::environments::{
    CapturedVar, DEFAULT_ENVIRONMENT, EnvCtx, list_environments, missing_vars, referenced_vars,
    resolve_vars, store_paths,
};
use crate::model::history::{History, HistoryEntry, entry_from_outcome, target_key, target_of};
use crate::model::run::RunEvent;
use crate::model::run::{RunOutcome, RunTarget};
use crate::model::secrets::{CachedSecrets, SecretStore};
use crate::model::settings::Settings;
use futures::StreamExt as _;
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::input::{EditorState, Input, InputEvent, InputState, TabSize};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::select::{SelectEvent, SelectState};
use gpui_kit::prelude::*;
use gpui_kit::*;
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

mod routing;
mod tree_actions;

/// A tab's editor; `AppState::open[i]` is the document of `tabs[i]`.
pub(super) struct EditorTab {
    pub editor: Entity<EditorState>,
    pub diagnostics: DiagnosticsView,
    /// The pending re-diagnosis, replaced by every keystroke.
    pub diagnose: Task<()>,
    /// Each request's first line, as of the last diagnosis.
    pub request_lines: Vec<Option<u32>>,
    /// The request holding the cursor (zero-based), which the inspector shows.
    pub cursor_request: usize,
    /// The last run's failed checks, shown on their `expect` lines.
    pub results: ResultMarks,
    _changes: Subscription,
    _cursor: Subscription,
}

/// Why a save waits while a received copy's update is applied.
const SAVE_WHILE_UPDATING: &str = "Can't save while the update is applied. Save again in a moment.";

/// Quiet time after the last keystroke before the file is re-diagnosed.
const DIAGNOSE_DELAY: Duration = Duration::from_millis(150);

/// What to do once unsaved changes are settled.
pub(super) type Then = Rc<dyn Fn(&mut Workspace, &mut Window, &mut Context<Workspace>)>;

pub struct Workspace {
    pub(super) state: AppState,
    pub(super) tabs: Vec<EditorTab>,
    /// Folders the user collapsed, by path relative to the root.
    pub(super) collapsed: HashSet<PathBuf>,
    /// Multi-request files the user expanded (collapsed by default).
    pub(super) expanded: HashSet<PathBuf>,
    /// The request row last clicked inside a multi-request file.
    pub(super) selected_request: Option<(PathBuf, usize)>,
    pub(super) filter: Entity<InputState>,
    /// The Problems panel under the editor (⇧⌘M).
    pub(super) problems_open: bool,
    /// The panel's tab: Problems or Output.
    pub(super) panel_tab: PanelTab,
    /// The Problems row last clicked, by diagnostic index.
    pub(super) selected_problem: Option<usize>,
    /// The diagnostic popover's squiggle.
    pub(super) hover: Option<DiagnosticHover>,
    /// The popover's pending close, while the pointer is off its squiggle.
    pub(super) hover_close: Option<Task<()>>,
    /// The pointer is on the popover.
    pub(super) on_popover: bool,
    /// Keeps the popover open without a pointer (`CURL_RUNNER_STUDIO_SHOW=problem`).
    pub(super) hover_pinned: bool,
    /// Where the last folder is remembered.
    pub(super) store: StateStore,
    /// Each file's last run and the run in flight.
    pub(super) runs: Runs,
    /// The picked environment: `Default` or a `.env.{name}` name.
    pub(super) environment: String,
    /// `Default`, then the collection's `.env.{name}` names.
    pub(super) environments: Vec<String>,
    pub(super) env_select: Option<Entity<SelectState<Vec<SharedString>>>>,
    pub(super) inspector_tab: InspectorTab,
    /// The Checks tab's body panel shows the raw body, not the diff.
    pub(super) body_raw: bool,
    /// Set while Copy as curl reads `Copied`; clears itself.
    pub(super) copied: Option<Task<()>>,
    /// The active file's references with no value anywhere.
    pub(super) missing: Vec<String>,
    pub(super) secrets: Arc<dyn SecretStore>,
    /// `secrets` read once per item, for resolving variables while typing
    /// (and for the Environments page).
    pub(super) secret_cache: Arc<CachedSecrets>,
    /// The open collection's notes (secret names, descriptions, Share
    /// default flags): the one copy. The settings page, the drawer, the
    /// import and the share read and change it here; `_notes_saved` writes
    /// it to disk on each change.
    pub(super) notes: Entity<CollectionMeta>,
    _notes_saved: Option<Subscription>,
    /// How many times the notes were written (tests count them).
    #[cfg(test)]
    pub(super) notes_saves: usize,
    /// The collection settings page (Environments), while it is open.
    pub(super) settings_view: Option<Entity<CollectionSettings>>,
    _settings_events: Option<Subscription>,
    /// The sidebar header's collection switcher.
    pub(super) switcher: super::switcher::SwitcherState,
    /// Open from Cloud, while it is open.
    pub(super) open_cloud_view: Option<WeakEntity<super::open_cloud::OpenCloudView>>,
    pub(super) _open_cloud_events: Option<Subscription>,
    /// Where Open from Cloud makes folders instead of the home folder
    /// (tests).
    pub(super) cloud_home: Option<std::path::PathBuf>,
    /// The app's settings, as saved.
    pub(super) settings: Settings,
    /// Welcome's Recent list, each with whether its folder is still there.
    pub(super) recent: Vec<(RecentEntry, bool)>,
    /// The app's Settings screen (⌘,), while it is open.
    pub(super) app_settings: Option<Entity<SettingsView>>,
    /// The Settings page the collection settings were opened from (a
    /// Credentials Edit): their Esc and Back return to it.
    settings_origin: Option<AppPage>,
    _app_settings_events: Option<Subscription>,
    /// The collection run screen, once a collection run started.
    pub(super) run_view: Option<Entity<RunView>>,
    /// The run screen takes the editor's and the inspector's place.
    pub(super) show_run: bool,
    /// The run screen follows the active run (it is a collection run).
    run_view_live: bool,
    _run_view_events: Option<Subscription>,
    /// The History screen, once opened for this collection.
    pub(super) history_view: Option<Entity<HistoryView>>,
    /// The History screen takes the editor's and the inspector's place.
    pub(super) show_history: bool,
    _history_events: Option<Subscription>,
    /// The sync conflict screen, once opened for this collection.
    pub(super) conflict_view: Option<Entity<super::conflict_view::ConflictView>>,
    /// The conflict screen takes the editor's and the inspector's place.
    pub(super) show_conflicts: bool,
    pub(super) _conflict_events: Option<Subscription>,
    /// The server: sign-in, sync and sharing.
    pub(super) backend: Arc<dyn Backend>,
    /// The sign-in screen, while it is shown (it takes the whole window).
    pub(super) sign_in: Option<Entity<SignInView>>,
    /// The Settings page the sign-in screen was opened from: it returns
    /// there.
    sign_in_origin: Option<AppPage>,
    /// The local-first screen, first launch of a build without the server.
    pub(super) first_launch: Option<Entity<FirstLaunchView>>,
    _first_launch_events: Option<Subscription>,
    _sign_in_events: Option<Subscription>,
    /// The sign-in screen's answer this session, for a store that keeps
    /// nothing (no base): it is not asked again until the next launch.
    session_connection: Option<Connection>,
    /// The account menu (title bar avatar, status bar line) is open.
    pub(super) account_menu: bool,
    /// When a press outside last closed it (that press doesn't reopen it).
    pub(super) account_menu_closed_at: Option<std::time::Instant>,
    /// A sign-out or server switch from the account menu.
    pub(super) account_task: Option<Task<()>>,
    /// The first-run walkthrough's callout, while it is shown.
    pub(super) tour: Option<Entity<super::tour::TourView>>,
    pub(super) _tour_events: Option<Subscription>,
    /// Whether the walkthrough was finished or skipped (Welcome's card).
    pub(super) tour_status: crate::model::tour::TourStatus,
    /// The open collection's sync: pending changes, offline, conflicts.
    pub(super) sync: super::sync::SyncState,
    /// Publishing the open folder: the foot's line and the job.
    pub(super) publish: super::publish::PublishUi,
    /// The Open a shared link flow, while it is open (held by its dialog).
    pub(super) open_shared: Option<WeakEntity<super::open_shared::OpenSharedView>>,
    /// The open flow's dialog focus: holding the focus, it is the dialog on
    /// top (the one `close_dialog` closes).
    pub(super) open_shared_focus: Option<FocusHandle>,
    pub(super) _open_shared_events: Option<Subscription>,
    /// A `curl-runner://` link that came in while the sign-in screen was
    /// up, or while an Add was in flight: opened once the screen is
    /// answered or the Add finishes.
    pub(super) pending_link: Option<String>,
    /// The server a restricted link's sign-in was started with: its
    /// callback opens `pending_link`.
    pub(super) link_sign_in: Option<String>,
    /// An AI assistant's sign-in, from its start until its tool lets go.
    pub(super) assistant_sign_in: Option<super::sign_in::AssistantSignIn>,
    /// The open collection's share record joined with its copy here, when
    /// it is a received copy the server still records.
    pub(super) received: Option<crate::model::received::ReceivedCopy>,
    /// Every received copy with a server record and a folder still here
    /// (the sidebar's Shared with me), read on open rather than each frame.
    pub(super) received_all: Vec<crate::model::received::ReceivedCopy>,
    /// Update checks in flight (the latest version, then the snapshot),
    /// by share token.
    pub(super) update_checks: HashMap<String, Task<()>>,
    /// Tokens whose in-flight automatic check was asked for by hand: its
    /// answer speaks.
    pub(super) manual_checks: HashSet<String>,
    /// A newer version of a received copy, by share token: the banner.
    pub(super) update_offers: HashMap<String, super::update_banner::UpdateOffer>,
    /// The share token whose Update (or Keep my changes as a copy) runs in
    /// the background: the banner is busy, its buttons do nothing.
    pub(super) updating: Option<String>,
    /// The latest local-changes recount (see `recount_open_local_changes`):
    /// a newer one replaces (and drops) it.
    pub(super) local_recount: Option<Task<()>>,
    /// Bumped by every recount; an answer from an older one is stale.
    pub(super) local_recount_gen: u64,
    /// Checks the open received copy every `UPDATE_EVERY`.
    pub(super) _update_timer: Option<Task<()>>,
    /// Every folder a watcher was started on, in order (tests).
    #[cfg(test)]
    pub(super) watched: Vec<PathBuf>,
    /// Every refusal toast and update prompt shown (tests read them).
    #[cfg(test)]
    pub(super) toasts: Vec<String>,
    /// Tests: every save fails.
    #[cfg(test)]
    pub(super) fail_saves: bool,
    pub(super) status: Entity<StatusBar>,
    pub(super) focus: FocusHandle,
    /// Set once the user agreed to close the window with unsaved changes.
    closing: bool,
    /// Alive while the unsaved-changes dialog is open, so a repeated ⌘Q or
    /// close does not stack another one.
    asking: std::rc::Weak<()>,
    _watcher: Option<notify::RecommendedWatcher>,
    _watch_task: Option<Task<()>>,
    _filter_changes: Subscription,
    _env_changes: Option<Subscription>,
    _status_events: Subscription,
}

impl Workspace {
    pub fn new(
        folder: Option<PathBuf>,
        store: StateStore,
        secrets: Arc<dyn SecretStore>,
        backend: Arc<dyn Backend>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Filter"));
        let filter_changes = cx.subscribe(&filter, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let status = cx.new(|_| StatusBar::default());
        let status_events = cx.subscribe_in(
            &status,
            window,
            |this, _, event: &StatusBarEvent, window, cx| match event {
                StatusBarEvent::OpenRun => this.show_run_view(window, cx),
                StatusBarEvent::OpenEnvironments => this.open_settings(window, cx),
                StatusBarEvent::Sync if !this.sync.conflicts.is_empty() => {
                    this.open_conflicts(window, cx)
                }
                StatusBarEvent::Sync => this.sync_now(window, cx),
                StatusBarEvent::Server => {
                    this.open_app_settings(super::settings_view::AppPage::Accounts, window, cx)
                }
            },
        );
        let ws = cx.entity().downgrade();
        window.on_window_should_close(cx, move |window, cx| {
            ws.update(cx, |this, cx| this.should_close(window, cx))
                .unwrap_or(true)
        });
        let settings = store.base().map(Settings::load).unwrap_or_default();
        let mut this = Workspace {
            state: AppState::default(),
            tabs: Vec::new(),
            collapsed: HashSet::new(),
            expanded: HashSet::new(),
            selected_request: None,
            filter,
            problems_open: true,
            panel_tab: PanelTab::Problems,
            selected_problem: None,
            hover: None,
            hover_close: None,
            on_popover: false,
            hover_pinned: false,
            store,
            runs: Runs::default(),
            environment: DEFAULT_ENVIRONMENT.to_string(),
            environments: Vec::new(),
            env_select: None,
            inspector_tab: InspectorTab::Response,
            body_raw: false,
            copied: None,
            missing: Vec::new(),
            secret_cache: Arc::new(CachedSecrets::new(secrets.clone())),
            notes: cx.new(|_| CollectionMeta::default()),
            _notes_saved: None,
            #[cfg(test)]
            notes_saves: 0,
            settings_view: None,
            _settings_events: None,
            switcher: Default::default(),
            open_cloud_view: None,
            _open_cloud_events: None,
            cloud_home: None,
            settings,
            recent: Vec::new(),
            app_settings: None,
            settings_origin: None,
            _app_settings_events: None,
            secrets,
            run_view: None,
            show_run: false,
            run_view_live: false,
            _run_view_events: None,
            history_view: None,
            show_history: false,
            _history_events: None,
            conflict_view: None,
            show_conflicts: false,
            _conflict_events: None,
            backend,
            sign_in: None,
            sign_in_origin: None,
            first_launch: None,
            _first_launch_events: None,
            _sign_in_events: None,
            session_connection: None,
            account_menu: false,
            account_menu_closed_at: None,
            account_task: None,
            tour: None,
            _tour_events: None,
            tour_status: Default::default(),
            sync: Default::default(),
            publish: Default::default(),
            open_shared: None,
            open_shared_focus: None,
            _open_shared_events: None,
            pending_link: None,
            link_sign_in: None,
            assistant_sign_in: None,
            received: None,
            received_all: Vec::new(),
            update_checks: HashMap::new(),
            manual_checks: HashSet::new(),
            update_offers: HashMap::new(),
            updating: None,
            local_recount: None,
            local_recount_gen: 0,
            _update_timer: None,
            #[cfg(test)]
            watched: Vec::new(),
            #[cfg(test)]
            toasts: Vec::new(),
            #[cfg(test)]
            fail_saves: false,
            status,
            focus,
            closing: false,
            asking: std::rc::Weak::new(),
            _watcher: None,
            _watch_task: None,
            _filter_changes: filter_changes,
            _env_changes: None,
            _status_events: status_events,
        };
        this.refresh_recent();
        this.start_update_timer(window, cx);
        this.tour_status = this.store.tour_status();
        if let Some(folder) = folder {
            this.open_collection(&folder, window, cx);
        }
        this.sync_chrome(window, cx);
        this
    }

    /// Records `dir` as the folder to reopen and the first of Recent.
    pub(super) fn remember_folder(&mut self, dir: &Path) {
        self.store.remember_folder(dir);
        self.refresh_recent();
    }

    /// Re-reads Recent and checks which folders still exist.
    pub(super) fn refresh_recent(&mut self) {
        self.recent = self
            .store
            .recent()
            .into_iter()
            .map(|r| {
                let exists = r.path.is_dir();
                (r, exists)
            })
            .collect();
    }

    /// Opens `root` as the collection, replacing the current one and its
    /// tabs. Callers settle unsaved changes first.
    pub(super) fn open_collection(
        &mut self,
        root: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let mut collection = match Collection::open_in(root, self.store.base()) {
            Ok(c) => c,
            Err(e) => {
                notify_error(format!("Couldn't open {}: {e}", root.display()), window, cx);
                return false;
            }
        };
        let meta = CollectionMeta::load_or_init(self.store.base(), root);
        // Who shared a received copy, from its notes. Without the server
        // there are no received copies, only local folders.
        if let Some(org) = meta
            .read_only_from
            .as_ref()
            .filter(|_| crate::features::SERVER)
        {
            collection.received_from = Some(org.clone());
        }
        self.refresh_received_all();
        self.received = self
            .received_all
            .iter()
            .find(|r| r.collection_id == meta.id && r.root == root)
            .cloned();
        self.state = AppState {
            collection: Some(collection),
            ..AppState::default()
        };
        self.tabs.clear();
        self.collapsed.clear();
        self.expanded.clear();
        self.selected_request = None;
        self.runs = Runs::default();
        self.run_view = None;
        self.show_run = false;
        self.run_view_live = false;
        self._run_view_events = None;
        self.history_view = None;
        self.show_history = false;
        self._history_events = None;
        self.conflict_view = None;
        self.show_conflicts = false;
        self._conflict_events = None;
        self.settings_view = None;
        self._settings_events = None;
        // Settings would still list the previous collection's credentials.
        self.close_app_settings();
        self.settings_origin = None;
        self.notes = cx.new(|_| meta);
        self._notes_saved = Some(
            cx.observe_in(&self.notes, window, |this, notes, window, cx| {
                this.notes_changed(&notes, window, cx)
            }),
        );
        self.secret_cache.invalidate();
        self.environment = self
            .store
            .environment(root)
            .unwrap_or_else(|| DEFAULT_ENVIRONMENT.to_string());
        self.load_environments(window, cx);
        self.watch(root, window, cx);
        self.start_sync(window, cx);
        // A received copy asks for a newer version as it opens.
        self.check_open_received(window, cx);
        self.sync_chrome(window, cx);
        true
    }

    /// Window title and status bar, after the collection or tab changed.
    pub(super) fn sync_chrome(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.collection_title();
        window.set_window_title(&match &name {
            Some(name) => format!("curl-runner studio — {name}"),
            None => "curl-runner studio".to_string(),
        });
        // The run, history and settings screens have no cursor to show.
        let editor = self
            .state
            .active
            .filter(|_| {
                !self.sign_in_shown()
                    && !self.run_shown()
                    && !self.history_shown()
                    && !self.conflicts_shown()
                    && !self.settings_shown()
                    && !self.app_settings_shown()
            })
            .map(|i| self.tabs[i].editor.clone());
        let usage = self
            .history_view
            .as_ref()
            .filter(|_| self.history_shown())
            .map(|v| usage_text(v.read(cx).usage()).into());
        let settings = match &self.app_settings {
            // The SignIn board's footer: `Not signed in` and the version.
            _ if self.sign_in_shown() => Some(EnvStatus {
                environment: SharedString::default(),
                summary: match self.backend.account() {
                    _ if self.first_launch.is_some() => "Working locally".into(),
                    Some(a) => format!("Signed in as {}", a.email).into(),
                    None => "Not signed in".into(),
                },
                keychain: SharedString::default(),
            }),
            // The Settings board's footer: the environment and `Settings`.
            Some(_) => Some(EnvStatus {
                environment: name
                    .as_ref()
                    .map(|_| env_label(&self.environment))
                    .unwrap_or_default()
                    .into(),
                summary: "Settings".into(),
                keychain: SharedString::default(),
            }),
            None => self.settings_view.as_ref().map(|v| v.read(cx).status()),
        };
        let (backend, connection) = (self.backend.clone(), self.connection());
        self.status.update(cx, |s, cx| {
            s.set_account(backend, connection, cx);
            s.set(name.map(Into::into), editor, cx);
            s.set_history(usage, cx);
            s.set_environments(settings, cx);
        });
        self.refresh_vars(cx);
        self.sync_run_status(cx);
        cx.notify();
    }

    /// The status bar's run line, from the run screen.
    pub(super) fn sync_run_status(&mut self, cx: &mut Context<Self>) {
        let shown = self.run_shown();
        let line = self.run_view.as_ref().map(|v| {
            let v = v.read(cx);
            RunLine {
                label: v.status_label().into(),
                running: !v.board.is_finished(),
                config: shown.then(|| v.config_label().into()),
            }
        });
        self.status.update(cx, |s, cx| s.set_run(line, cx));
    }

    /// Hands the collection run's event to its screen; at the finish,
    /// records the run in the history (and prunes it).
    pub(super) fn forward_run_event(&mut self, event: &RunEvent, cx: &mut Context<Self>) {
        if !self.run_view_live {
            // A file or request run: no run screen, but it is history too.
            if let (RunEvent::Finished(o), Some(target)) = (event, self.runs.target()) {
                let (target, env) = (target.clone(), self.runs.env().to_string());
                self.record_history(o, &target, &env, cx);
            }
            return;
        }
        if matches!(event, RunEvent::Stored { .. }) {
            return;
        }
        let Some(view) = self.run_view.clone() else {
            return;
        };
        view.update(cx, |v, cx| v.apply(event, cx));
        if let RunEvent::Finished(o) = event {
            self.run_view_live = false;
            let (target, env) = {
                let v = view.read(cx);
                (v.target().clone(), v.environment().to_string())
            };
            self.record_history(o, &target, &env, cx);
        }
    }

    /// Writes the finished run to the history, off the main
    /// thread, redacted with the run's own redactor. `env` is the one the
    /// run used (the picker may have changed since).
    fn record_history(
        &self,
        o: &RunOutcome,
        target: &RunTarget,
        env: &str,
        cx: &mut Context<Self>,
    ) {
        let (Some(base), Some(c)) = (self.store.base(), &self.state.collection) else {
            return;
        };
        let history = History::open(base, &c.root);
        let (target, kind) = target_key(target);
        let mut entry = entry_from_outcome(o, &target, kind, env, &o.redactor.lock());
        // Display only (History's titles): a received copy's shared name.
        entry.collection = self.collection_title().unwrap_or_else(|| c.name.clone());
        let write = cx.background_spawn(async move {
            if let Err(e) = history.record(&entry) {
                log::warn!("Couldn't record the run in the history: {e}");
            }
            history.prune(chrono::Local::now());
        });
        cx.spawn(async move |this, cx| {
            write.await;
            this.update(cx, |this, cx| this.reload_history(cx)).ok();
        })
        .detach();
    }

    /// Picks `name` as the user would: the picker shows it and it is
    /// remembered.
    pub(in crate::ui) fn pick_environment(
        &mut self,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_environment(name, cx);
        let at = self.environments.iter().position(|e| e == name);
        if let (Some(select), Some(at)) = (&self.env_select, at) {
            select.update(cx, |s, cx| {
                s.set_selected_index(Some(gpui_kit::component::IndexPath::new(at)), window, cx)
            });
        }
    }

    // Environments and variables.

    /// Reads the collection's environments and rebuilds the picker; a
    /// remembered environment that is gone falls back to `Default`.
    fn load_environments(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(collection) = &self.state.collection else {
            return;
        };
        self.environments = list_environments(&collection.root);
        if !self.environments.contains(&self.environment) {
            self.environment = DEFAULT_ENVIRONMENT.to_string();
        }
        let mut labels: Vec<SharedString> = self
            .environments
            .iter()
            .map(|e| env_label(e).into())
            .collect();
        labels.push(MANAGE_ENVIRONMENTS.into());
        let selected = self
            .environments
            .iter()
            .position(|e| e == &self.environment)
            .map(gpui_kit::component::IndexPath::new);
        let select = cx.new(|cx| SelectState::new(labels, selected, window, cx));
        self._env_changes = Some(cx.subscribe_in(
            &select,
            window,
            |this, select, event: &SelectEvent<Vec<SharedString>>, window, cx| {
                let SelectEvent::Confirm(Some(label)) = event else {
                    return;
                };
                if label.as_ref() == MANAGE_ENVIRONMENTS {
                    // Not an environment: the picker keeps the current one.
                    let at = this
                        .environments
                        .iter()
                        .position(|e| e == &this.environment);
                    select.update(cx, |s, cx| {
                        s.set_selected_index(
                            at.map(gpui_kit::component::IndexPath::new),
                            window,
                            cx,
                        )
                    });
                    this.open_settings(window, cx);
                    return;
                }
                let picked = this
                    .environments
                    .iter()
                    .find(|e| env_label(e) == label.as_ref())
                    .cloned();
                if let Some(name) = picked {
                    this.set_environment(&name, cx);
                }
            },
        ));
        self.env_select = Some(select);
    }

    /// Picks `name` for the collection's runs and remembers it.
    pub(super) fn set_environment(&mut self, name: &str, cx: &mut Context<Self>) {
        if self.environment == name {
            return;
        }
        self.environment = name.to_string();
        self.invalidate_secrets();
        if let Some(c) = &self.state.collection {
            self.store.remember_environment(&c.root, name);
        }
        self.refresh_vars(cx);
        cx.notify();
    }

    /// Drops cached Keychain values, so the next lookup reads them again
    /// (after an environment switch, or once secrets are edited).
    pub(super) fn invalidate_secrets(&mut self) {
        self.secret_cache.invalidate();
    }

    /// The picked environment of `c`, with the collection's secret names
    /// as the notes have them now.
    pub(super) fn env_ctx(&self, c: &Collection, cx: &App) -> EnvCtx {
        let meta = self.notes.read(cx);
        EnvCtx {
            root: c.root.clone(),
            collection: c.name.clone(),
            collection_id: meta.id.clone(),
            environment: self.environment.clone(),
            marked_secret: meta.secret_names.clone(),
            shared: meta.shared_defaults(),
        }
    }

    /// Re-reads the received copies: the server's records joined with the
    /// copies on this Mac (the sidebar's Shared with me): on open, after an
    /// Add, after a reset. Records with no copy here are left out. Without
    /// the server there are none; `received.json` stays as it is.
    pub(super) fn refresh_received_all(&mut self) {
        if !crate::features::SERVER {
            self.received_all.clear();
            self.received = None;
            return;
        }
        let local = crate::model::received::load(self.store.base());
        self.received_all = crate::model::received::join(self.backend.received(), &local);
        // The open copy keeps its record only while the server has it.
        self.received = self.received.take().and_then(|open| {
            self.received_all
                .iter()
                .find(|r| r.share.link == open.share.link && r.root == open.root)
                .cloned()
        });
    }

    /// The open collection's notes.
    pub(super) fn meta<'a>(&self, cx: &'a App) -> &'a CollectionMeta {
        self.notes.read(cx)
    }

    /// The notes changed (the page, the drawer, an import or the share
    /// wrote them): saved whole, here only, on this thread, so writes land
    /// in order; what shows secret marks follows. Only the open
    /// collection's notes are saved, and only to its own file: a change to
    /// an entity the workspace has since replaced is dropped.
    fn notes_changed(
        &mut self,
        notes: &Entity<CollectionMeta>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if *notes != self.notes {
            return;
        }
        if let (Some(base), Some(c)) = (self.store.base(), &self.state.collection) {
            if let Err(e) = notes.read(cx).save(base, &c.root) {
                notify_error(
                    format!("Couldn't save the collection's notes: {e}"),
                    window,
                    cx,
                );
            }
            #[cfg(test)]
            {
                self.notes_saves += 1;
            }
        }
        if let Some(h) = &self.history_view {
            let meta = self.notes.read(cx);
            let (marked, shared) = (meta.secret_names.clone(), meta.shared_defaults());
            h.update(cx, |h, _| {
                h.set_marked(marked);
                h.set_shared(shared);
            });
        }
        self.refresh_vars(cx);
    }

    /// The editor settings on every open editor; the font size is read
    /// when the editor renders.
    fn apply_editor_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let e = self.settings.editor.clone();
        for tab in &self.tabs {
            tab.editor.update(cx, |state, cx| {
                state.set_tab_size(tab_size(e.tab_size), cx);
                state.set_soft_wrap(e.word_wrap, window, cx);
            });
        }
        cx.notify();
    }

    /// The values the last run of each file saved: names and origins only.
    fn captured_vars(&self) -> Vec<CapturedVar> {
        let Some(c) = &self.state.collection else {
            return Vec::new();
        };
        let mut out: Vec<CapturedVar> = Vec::new();
        for (file, run) in &self.runs.last {
            if run.store.is_empty() {
                continue;
            }
            let paths = std::fs::read_to_string(c.root.join(file))
                .map(|t| store_paths(&t))
                .unwrap_or_default();
            for name in run.store.keys() {
                let (named, path) = paths.get(name).cloned().unzip();
                out.push(CapturedVar {
                    name: name.clone(),
                    request: run.captured_by.get(name).cloned().or(named.flatten()),
                    path,
                });
            }
        }
        out.sort_by(|a, b| a.name.cmp(&b.name));
        out.dedup_by(|a, b| a.name == b.name);
        out
    }

    /// The open settings page on tab `env`, with the drawer on `var` (also
    /// the `CURL_RUNNER_STUDIO_ENV` and `_VAR` dev hooks).
    pub(super) fn settings_on(
        &mut self,
        env: Option<&str>,
        var: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(view) = self.settings_view.clone() else {
            return;
        };
        view.update(cx, |v, cx| {
            if let Some(env) = env {
                v.select_environment(env, cx);
            }
            if let Some(var) = var {
                v.open_variable(Some(var), window, cx);
            }
        });
    }

    /// The active file's variables for the picked environment, for the
    /// status bar and the inspector's missing-variable warning.
    pub(super) fn refresh_vars(&mut self, cx: &mut Context<Self>) {
        let (vars, missing) = match (&self.state.collection, self.state.active_document()) {
            (Some(c), Some(doc)) => {
                let ctx = self.env_ctx(c, cx);
                let captured = self
                    .runs
                    .last
                    .get(&doc.rel_path)
                    .map(|r| r.store.clone())
                    .unwrap_or_default();
                let names = referenced_vars(&doc.text);
                let vars = resolve_vars(
                    &names,
                    &captured,
                    &*self.secret_cache,
                    &ctx,
                    std::slice::from_ref(&doc.rel_path),
                );
                let missing = missing_vars(&doc.text, &vars);
                (vars, missing)
            }
            _ => (Vec::new(), Vec::new()),
        };
        let env = self
            .state
            .collection
            .as_ref()
            .map(|_| SharedString::from(env_label(&self.environment)));
        let captured_by = self
            .state
            .active_document()
            .and_then(|doc| self.runs.last.get(&doc.rel_path))
            .map(|r| r.captured_by.clone())
            .unwrap_or_default();
        let yours = self.shared_by().is_some();
        let groups = source_groups(&vars, &missing, &captured_by, yours);
        let missing_count = missing.len();
        self.missing = missing;
        self.status
            .update(cx, |s, cx| s.set_vars(env, groups, missing_count, cx));
    }

    /// The file's request lines changed: re-read them and follow the cursor.
    fn refresh_request_lines(&mut self, ix: usize, cx: &mut Context<Self>) {
        self.tabs[ix].request_lines = request_lines(&self.state.open[ix].text);
        self.cursor_moved(ix, cx);
    }

    /// Keeps the inspector on the request under the cursor.
    fn cursor_moved(&mut self, ix: usize, cx: &mut Context<Self>) {
        let tab = &mut self.tabs[ix];
        let line = tab.editor.read(cx).cursor_position().line;
        let request = request_at_line(&tab.request_lines, line);
        if tab.cursor_request != request {
            tab.cursor_request = request;
            cx.notify();
        }
    }

    // Tabs and editors.

    pub(super) fn open_file(&mut self, rel: &Path, window: &mut Window, cx: &mut Context<Self>) {
        self.open_file_focusing(rel, true, window, cx);
    }

    /// [`open_file`](Self::open_file) for the MCP tools: the editor takes
    /// focus only as [`tool_may_focus_editor`](Self::tool_may_focus_editor)
    /// allows, so a call never pulls it from a dialog or another field.
    pub(in crate::ui) fn open_file_from_tool(
        &mut self,
        rel: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let focus = self.tool_may_focus_editor(window, cx);
        self.open_file_focusing(rel, focus, window, cx);
    }

    /// Whether an MCP tool may move the focus to an editor: no dialog is up
    /// and the focus is on nothing (or the bare window) or in an editor.
    pub(in crate::ui) fn tool_may_focus_editor(&self, window: &mut Window, cx: &mut App) -> bool {
        if window.has_active_dialog(cx) {
            return false;
        }
        match window.focused(cx) {
            None => true,
            Some(f) if f == self.focus => true,
            Some(_) => self.tabs.iter().any(|t| {
                t.editor
                    .read(cx)
                    .focus_handle(cx)
                    .contains_focused(window, cx)
            }),
        }
    }

    fn open_file_focusing(
        &mut self,
        rel: &Path,
        focus: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.state.open_document(rel) {
            Ok((ix, true)) => {
                let text = self.state.open[ix].text.clone();
                let tab = self.new_editor(text, window, cx);
                self.tabs.push(tab);
                self.show_diagnostics(ix, cx);
                self.refresh_request_lines(ix, cx);
                self.refresh_result_marks(ix);
            }
            Ok((_, false)) => {}
            Err(e) => {
                notify_error(format!("Couldn't open {}: {e}", rel.display()), window, cx);
                return;
            }
        }
        if focus {
            self.focus_active_editor(window, cx);
        }
        self.sync_chrome(window, cx);
    }

    fn new_editor(&self, text: String, window: &mut Window, cx: &mut Context<Self>) -> EditorTab {
        let editor = cx.new(|cx| {
            EditorState::new(window, cx)
                .language("yaml")
                .line_number(true)
                .folding(true)
                .tab_size(tab_size(self.settings.editor.tab_size))
                .soft_wrap(self.settings.editor.word_wrap)
                .default_value(text.clone())
        });
        let changes = cx.subscribe_in(
            &editor,
            window,
            |this, editor, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::Change) {
                    this.editor_changed(editor, window, cx);
                }
            },
        );
        let cursor = cx.observe(&editor, |this, editor, cx| {
            if let Some(ix) = this.tab_of(&editor) {
                this.cursor_moved(ix, cx);
            }
        });
        let diagnostics = DiagnosticsView::attach(&editor, cx.entity().downgrade(), cx);
        EditorTab {
            request_lines: request_lines(&text),
            editor,
            diagnostics,
            diagnose: Task::ready(()),
            cursor_request: 0,
            results: ResultMarks::default(),
            _changes: changes,
            _cursor: cursor,
        }
    }

    /// Every edit: the document takes the buffer and is re-diagnosed once
    /// typing pauses. The editor dropped its diagnostics on the change, so
    /// an edit that leaves the document current (a quick fix) gets them back
    /// right away.
    fn editor_changed(
        &mut self,
        editor: &Entity<EditorState>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ix) = self.tab_of(editor) else {
            return;
        };
        let text = editor.read(cx).value().to_string();
        // The marks and popover point into the old text.
        self.tabs[ix].diagnostics.clear();
        self.close_hover(cx);
        self.selected_problem = None;
        let doc = &mut self.state.open[ix];
        self.tabs[ix].results.edited(&text);
        doc.set_buffer(text);
        if doc.is_stale() {
            let editor = editor.clone();
            self.tabs[ix].diagnose = cx.spawn(async move |this, cx| {
                cx.background_executor().timer(DIAGNOSE_DELAY).await;
                this.update(cx, |this, cx| {
                    if let Some(ix) = this.tab_of(&editor) {
                        this.flush_diagnostics(ix, cx);
                        this.refresh_request_lines(ix, cx);
                        this.refresh_vars(cx);
                    }
                })
                .ok();
            });
        } else {
            self.show_diagnostics(ix, cx);
            self.refresh_request_lines(ix, cx);
        }
        cx.notify();
    }

    pub(super) fn activate_tab(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if ix < self.tabs.len() {
            self.close_hover(cx);
            self.selected_problem = None;
            self.state.active = Some(ix);
            self.focus_active_editor(window, cx);
            self.sync_chrome(window, cx);
        }
    }

    pub(super) fn focus_active_editor(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(i) = self.state.active {
            self.tabs[i]
                .editor
                .read(cx)
                .focus_handle(cx)
                .focus(window, cx);
        }
    }

    /// Closes tab `ix`, asking Save / Don't save / Cancel when it is dirty.
    pub(super) fn request_close_tab(
        &mut self,
        ix: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(doc) = self.state.open.get(ix) else {
            return;
        };
        match doc.close_decision() {
            CloseDecision::Close => self.close_tab(ix, window, cx),
            CloseDecision::Ask => self.confirm_close(doc.rel_path.clone(), window, cx),
        }
    }

    fn close_tab(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if ix < self.tabs.len() {
            self.state.close(ix);
            self.tabs.remove(ix);
            self.focus_active_editor(window, cx);
            self.sync_chrome(window, cx);
        }
    }

    fn confirm_close(&mut self, rel: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let name = rel
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        let ws = cx.entity().downgrade();
        window.open_dialog(cx, move |dialog, _, _| {
            let (save_ws, discard_ws) = (ws.clone(), ws.clone());
            let (save_rel, discard_rel) = (rel.clone(), rel.clone());
            dialog
                .w(px(480.))
                .title(format!("Save changes to {name}?"))
                .child(secondary("Your changes are lost if you don't save them."))
                .footer(three_buttons(
                    "Save",
                    move |window, cx| {
                        save_ws
                            .update(cx, |this, cx| {
                                if let Some(ix) = this.state.position(&save_rel)
                                    && this.save(ix, window, cx)
                                {
                                    this.close_tab(ix, window, cx);
                                }
                            })
                            .ok();
                    },
                    move |window, cx| {
                        discard_ws
                            .update(cx, |this, cx| {
                                if let Some(ix) = this.state.position(&discard_rel) {
                                    this.close_tab(ix, window, cx);
                                }
                            })
                            .ok();
                    },
                ))
        });
    }

    /// Runs `then` once tab `ix`'s unsaved changes are saved or dropped
    /// (Save / Don't save / Cancel, as closing it asks).
    pub(super) fn settle_file(
        &mut self,
        ix: usize,
        then: Then,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(doc) = self.state.open.get(ix) else {
            return;
        };
        if !doc.is_dirty() {
            return then(self, window, cx);
        }
        if self.asking.upgrade().is_some() && window.has_active_dialog(cx) {
            return;
        }
        let token = Rc::new(());
        self.asking = Rc::downgrade(&token);
        let rel = doc.rel_path.clone();
        let name = rel
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        let ws = cx.entity().downgrade();
        window.open_dialog(cx, move |dialog, _, _| {
            let _asking = &token;
            let (save_ws, discard_ws) = (ws.clone(), ws.clone());
            let (save_rel, discard_rel) = (rel.clone(), rel.clone());
            let (save_then, discard_then) = (then.clone(), then.clone());
            dialog
                .w(px(480.))
                .title(format!("Save changes to {name}?"))
                .child(secondary("Your changes are lost if you don't save them."))
                .footer(three_buttons(
                    "Save",
                    move |window, cx| {
                        save_ws
                            .update(cx, |this, cx| {
                                if let Some(ix) = this.state.position(&save_rel)
                                    && this.save(ix, window, cx)
                                {
                                    save_then(this, window, cx);
                                }
                            })
                            .ok();
                    },
                    move |window, cx| {
                        discard_ws
                            .update(cx, |this, cx| {
                                if let Some(ix) = this.state.position(&discard_rel) {
                                    this.revert(ix, window, cx);
                                }
                                discard_then(this, window, cx);
                            })
                            .ok();
                    },
                ))
        });
    }

    /// Drops tab `ix`'s unsaved changes: back to the disk text.
    fn revert(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.state.collection.as_ref().map(|c| c.root.clone()) else {
            return;
        };
        let doc = &mut self.state.open[ix];
        doc.resolve_conflict(false);
        let text = std::fs::read_to_string(root.join(&doc.rel_path))
            .unwrap_or_else(|_| doc.saved_text.clone());
        doc.saved_text = text.clone();
        doc.set_text(text);
        set_editor_text(&self.tabs[ix].editor, &doc.text, window, cx);
        self.text_replaced(ix, cx);
        cx.notify();
    }

    /// Saves tab `ix`; reports and returns `false` on failure.
    pub(super) fn save(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.state.collection.is_none() {
            return false;
        }
        match self.save_tab(ix, window, cx) {
            Ok(()) => true,
            Err(text) if text == SAVE_WHILE_UPDATING => {
                #[cfg(test)]
                self.toasts.push(text.clone());
                crate::ui::workspace::push_toast(window, Notification::info(text), cx);
                false
            }
            Err(e) => {
                notify_error(e, window, cx);
                false
            }
        }
    }

    /// Saves tab `ix` (⌘S, and the MCP tools), or says why not.
    pub(in crate::ui) fn save_tab(
        &mut self,
        ix: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        // The open copy's folder is being swapped for a new version: a
        // write now lands in the folder moving aside and is lost. The tab
        // stays unsaved; saving again after the update keeps the edit.
        if self.updating_open_copy() {
            return Err(SAVE_WHILE_UPDATING.into());
        }
        let Some(collection) = &mut self.state.collection else {
            return Err("No collection is open.".into());
        };
        let doc = &mut self.state.open[ix];
        #[cfg(test)]
        if self.fail_saves {
            return Err(format!(
                "Couldn't save {}: test failure",
                doc.rel_path.display()
            ));
        }
        doc.save(&collection.root)
            .map_err(|e| format!("Couldn't save {}: {e}", doc.rel_path.display()))?;
        // The method badge may have changed.
        collection.refresh();
        self.mark_changed(window, cx);
        cx.notify();
        Ok(())
    }

    /// The open collection is a received copy whose update is being
    /// applied right now.
    fn updating_open_copy(&self) -> bool {
        self.updating.as_deref().is_some_and(|token| {
            self.received
                .as_ref()
                .is_some_and(|r| r.share.link.key() == token)
        })
    }

    fn dirty_count(&self) -> usize {
        self.state.open.iter().filter(|d| d.is_dirty()).count()
    }

    /// Runs `then` once unsaved changes in every tab are saved or dropped,
    /// asking first when there are any.
    pub(super) fn settle_unsaved(
        &mut self,
        then: Then,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let dirty = self.dirty_count();
        if dirty == 0 {
            return then(self, window, cx);
        }
        // The token lives in the dialog's builder, which the Kit drops when
        // the dialog goes; while one is closing it is no longer active.
        if self.asking.upgrade().is_some() && window.has_active_dialog(cx) {
            return;
        }
        let token = Rc::new(());
        self.asking = Rc::downgrade(&token);
        let ws = cx.entity().downgrade();
        let title = match dirty {
            1 => "Save changes to 1 file?".to_string(),
            n => format!("Save changes to {n} files?"),
        };
        window.open_dialog(cx, move |dialog, _, _| {
            let _asking = &token;
            let (save_ws, discard_ws) = (ws.clone(), ws.clone());
            let (save_then, discard_then) = (then.clone(), then.clone());
            dialog
                .w(px(480.))
                .title(title.clone())
                .child(secondary("Your changes are lost if you don't save them."))
                .footer(three_buttons(
                    "Save all",
                    move |window, cx| {
                        save_ws
                            .update(cx, |this, cx| {
                                let all_saved = (0..this.state.open.len())
                                    .filter(|&i| this.state.open[i].is_dirty())
                                    .collect::<Vec<_>>()
                                    .into_iter()
                                    .all(|i| this.save(i, window, cx));
                                if all_saved {
                                    save_then(this, window, cx);
                                }
                            })
                            .ok();
                    },
                    move |window, cx| {
                        discard_ws
                            .update(cx, |this, cx| discard_then(this, window, cx))
                            .ok();
                    },
                ))
        });
    }

    fn should_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.closing || self.dirty_count() == 0 {
            return true;
        }
        self.settle_unsaved(
            Rc::new(|this, window, _| {
                this.closing = true;
                window.remove_window();
            }),
            window,
            cx,
        );
        false
    }

    /// Quits once unsaved changes are saved or dropped.
    fn quit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.settle_unsaved(
            Rc::new(|this, _, cx| {
                this.closing = true;
                cx.quit();
            }),
            window,
            cx,
        );
    }

    // Disk changes.

    pub(super) fn watch(&mut self, root: &Path, window: &mut Window, cx: &mut Context<Self>) {
        #[cfg(test)]
        {
            self.watched.push(root.to_path_buf());
        }
        let (watcher, mut rx) = watch::start(root);
        self._watcher = watcher;
        self._watch_task = Some(cx.spawn_in(window, async move |this, cx| {
            while let Some(mut changed) = rx.next().await {
                // Coalesce a burst (a save, a checkout) into one refresh.
                cx.background_executor()
                    .timer(Duration::from_millis(100))
                    .await;
                while let Ok(more) = rx.try_recv() {
                    changed.extend(more);
                }
                if this
                    .update_in(cx, |this, window, cx| {
                        this.disk_changed(&changed, window, cx)
                    })
                    .is_err()
                {
                    break;
                }
            }
        }));
    }

    /// YAML files or folders under the root changed: refresh the tree,
    /// reload clean tabs whose file is in `changed`, flag dirty ones.
    pub(super) fn disk_changed(
        &mut self,
        changed: &[PathBuf],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(collection) = &mut self.state.collection else {
            return;
        };
        collection.refresh();
        let root = collection.root.clone();
        if list_environments(&root) != self.environments {
            self.load_environments(window, cx);
        }
        let reread = watch::tabs_to_reread(
            self.state.open.iter().map(|d| d.rel_path.as_path()),
            changed,
        );
        for ix in reread {
            let doc = &mut self.state.open[ix];
            let Ok(disk) = std::fs::read_to_string(root.join(&doc.rel_path)) else {
                continue;
            };
            let reload = !doc.is_dirty() && disk != doc.saved_text;
            doc.on_disk_changed(disk);
            if reload {
                set_editor_text(&self.tabs[ix].editor, &doc.text, window, cx);
                self.text_replaced(ix, cx);
            }
        }
        self.mark_changed(window, cx);
        cx.notify();
    }

    /// Tab `ix`'s editor took the document's text without a keystroke
    /// (no change event): its diagnostics and run hints follow.
    pub(super) fn text_replaced(&mut self, ix: usize, cx: &mut Context<Self>) {
        self.show_diagnostics(ix, cx);
        let text = &self.state.open[ix].text;
        self.tabs[ix].results.edited(text);
    }

    pub(super) fn resolve_conflict(
        &mut self,
        keep_mine: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ix) = self.state.active else { return };
        let doc = &mut self.state.open[ix];
        doc.resolve_conflict(keep_mine);
        if !keep_mine {
            set_editor_text(&self.tabs[ix].editor, &doc.text, window, cx);
            self.text_replaced(ix, cx);
        }
        cx.notify();
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let open = self.state.collection.is_some();
        let app_settings = self.app_settings.clone();
        let settings = self.settings_view.clone().filter(|_| open);
        let run_shown = open && self.run_shown();
        let history_shown = open && self.history_shown();
        let conflicts = self
            .conflict_view
            .clone()
            .filter(|_| open && self.conflicts_shown());
        let full = run_shown || history_shown || conflicts.is_some();
        let main = match (&self.history_view, &self.run_view) {
            _ if settings.is_some() => div().into_any_element(),
            _ if let Some(view) = &conflicts => view.clone().into_any_element(),
            (Some(view), _) if history_shown => view.clone().into_any_element(),
            (_, Some(view)) if run_shown => view.clone().into_any_element(),
            _ if open => self.render_editor_pane(cx).into_any_element(),
            _ => self.render_welcome(cx).into_any_element(),
        };
        // The sign-in screen answers first: nothing opens behind it (the
        // global Quit still works).
        let actions = !self.sign_in_shown();
        div()
            .id("workspace")
            .key_context("Workspace")
            // Esc closes the account menu before anything else hears it.
            .capture_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| {
                if this.account_menu && e.keystroke.key == "escape" {
                    this.close_account_menu(cx);
                    cx.stop_propagation();
                }
            }))
            .track_focus(&self.focus)
            .when(actions, |root| {
                root.on_action(
                    cx.listener(|this, _: &OpenFolder, window, cx| this.open_folder(window, cx)),
                )
                .on_action(cx.listener(|this, _: &SaveFile, window, cx| {
                    if let Some(ix) = this.state.active {
                        this.save(ix, window, cx);
                    }
                }))
                .on_action(cx.listener(|this, _: &CloseTab, window, cx| {
                    if let Some(ix) = this.state.active {
                        this.request_close_tab(ix, window, cx);
                    }
                }))
                .on_action(cx.listener(|this, _: &NewRequest, window, cx| {
                    // On Welcome ⌘N starts a collection, as its card says.
                    if this.state.collection.is_some() {
                        this.new_request(None, window, cx);
                    } else {
                        this.new_collection(window, cx);
                    }
                }))
                .on_action(cx.listener(|this, _: &NewCollection, window, cx| {
                    this.new_collection(window, cx);
                }))
                .on_action(cx.listener(|this, _: &Import, window, cx| {
                    this.import(window, cx);
                }))
                .on_action(cx.listener(|this, _: &OpenSharedLink, window, cx| {
                    // Shared links need the curl-runner server.
                    if crate::features::SERVER {
                        this.open_shared(None, window, cx);
                    }
                }))
                .on_action(cx.listener(|this, _: &OpenPalette, window, cx| {
                    this.open_palette(window, cx);
                }))
                .on_action(cx.listener(|this, _: &QuickFix, window, cx| this.quick_fix(window, cx)))
                .on_action(cx.listener(|this, _: &ToggleProblems, _, cx| this.toggle_problems(cx)))
                .on_action(
                    cx.listener(|this, _: &RunActive, window, cx| this.run_active(window, cx)),
                )
                .on_action(cx.listener(|this, _: &RunRequestUnderCursor, window, cx| {
                    this.run_request_under_cursor(window, cx)
                }))
                .on_action(cx.listener(|this, _: &RunCollection, window, cx| {
                    this.run(RunTarget::Collection, window, cx)
                }))
                .on_action(cx.listener(|this, _: &Stop, _, _| this.stop_run()))
                .on_action(cx.listener(|this, _: &CopyAsCurl, _, cx| this.copy_as_curl(cx)))
                .on_action(cx.listener(|this, _: &Rerun, window, cx| this.rerun(window, cx)))
                .on_action(
                    cx.listener(|this, _: &OpenHistory, window, cx| {
                        this.toggle_history(window, cx)
                    }),
                )
                .on_action(
                    cx.listener(|this, _: &Publish, window, cx| this.start_publish(window, cx)),
                )
                .on_action(cx.listener(|this, _: &ShareCollection, window, cx| {
                    this.share_from_palette(window, cx)
                }))
                .on_action(
                    cx.listener(|this, _: &SwitchCollection, _, cx| this.toggle_switcher(cx)),
                )
                .on_action(cx.listener(|this, _: &OpenFromCloud, window, cx| {
                    this.open_from_cloud(None, window, cx)
                }))
                .on_action(cx.listener(|this, _: &OpenEnvironments, window, cx| {
                    this.open_settings(window, cx)
                }))
                .on_action(cx.listener(|this, _: &OpenSettings, window, cx| {
                    this.open_app_settings(AppPage::General, window, cx)
                }))
                .on_action(cx.listener(|this, _: &Walkthrough, window, cx| {
                    this.start_walkthrough(window, cx)
                }))
            })
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .bg(color("bg-100"))
            .text_color(color("text-primary"))
            .font_family(ui_font())
            .text_size(px(13.))
            .map(
                |root| match (self.sign_in.clone(), self.first_launch.clone()) {
                    // The SignIn board: the bare title bar and the screen.
                    (Some(view), _) => root
                        .child(super::title_bar::render_bare_title_bar())
                        .child(div().flex().flex_1().min_h_0().child(view)),
                    (None, Some(view)) => root
                        .child(super::title_bar::render_bare_title_bar())
                        .child(div().flex().flex_1().min_h_0().child(view)),
                    (None, None) => root.child(self.render_title_bar(window, cx)).child(
                        match (app_settings, settings) {
                            (Some(view), _) => div().flex().flex_1().min_h_0().child(view),
                            // The page brings its own nav and drawer.
                            (None, Some(view)) => div().flex().flex_1().min_h_0().child(view),
                            (None, None) => div()
                                .flex()
                                .flex_1()
                                .min_h_0()
                                .child(self.render_sidebar(cx))
                                .child(main)
                                .when(open && !full, |row| row.child(self.render_inspector(cx))),
                        },
                    ),
                },
            )
            .child(self.status.clone())
            // Over everything, anchored to the window's top-right corner.
            .children(self.tour.clone().filter(|_| actions))
    }
}

/// `https://curl-runner.example.com/x` → `curl-runner.example.com`.
pub(super) fn host_of(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    rest.split(['/', '?', '#']).next().unwrap_or(rest)
}

/// The editor's indent: spaces, never tabs (YAML has none).
fn tab_size(n: u8) -> TabSize {
    TabSize {
        tab_size: usize::from(n),
        hard_tabs: false,
    }
}

/// The environment picker's last item: opens the Environments page.
pub(super) const MANAGE_ENVIRONMENTS: &str = "Manage environments…";

/// Quits through the window's workspace, so unsaved changes are settled
/// even when focus is in a dialog or the palette: the Kit draws those beside
/// the workspace, so the action never reaches it. With no workspace open
/// there is nothing unsaved, so it quits directly.
pub(super) fn quit_app(cx: &mut App) {
    let found = cx.windows().into_iter().find_map(|handle| {
        let root = handle.downcast::<gpui_kit::base::Root>()?;
        let view = root.read(cx).ok()?.view().clone();
        Some((handle, view.downcast::<Workspace>().ok()?))
    });
    match found {
        Some((handle, ws)) => {
            let _ = handle.update(cx, |_, window, cx| {
                ws.update(cx, |ws, cx| ws.quit(window, cx))
            });
        }
        None => cx.quit(),
    }
}

/// What re-running `e` runs now, with how many of its files are gone;
/// `None` when nothing of it is left. See [`Workspace::rerun_history`].
fn rerun_target(e: &HistoryEntry, tree: &[TreeNode]) -> Option<(RunTarget, usize)> {
    let exists = |f: &Path| find_file(tree, f).is_some();
    match target_of(e) {
        RunTarget::Collection => Some((RunTarget::Collection, 0)),
        RunTarget::Files(fs) => {
            let all = fs.len();
            let fs: Vec<PathBuf> = fs.into_iter().filter(|f| exists(f)).collect();
            let skipped = all - fs.len();
            (!fs.is_empty()).then_some((RunTarget::Files(fs), skipped))
        }
        RunTarget::File(f) => exists(&f).then_some((RunTarget::File(f), 0)),
        RunTarget::Request { file, index } => {
            let requests = find_file(tree, &file)?;
            let name = e.results.first().map_or("", |r| r.name.as_str());
            let by_name = (!name.is_empty())
                .then(|| requests.iter().position(|r| r.name == name))
                .flatten();
            let target = match by_name.or((index < requests.len()).then_some(index)) {
                // A one-request file lists no requests: it runs whole.
                Some(index) if !requests.is_empty() => RunTarget::Request { file, index },
                _ => RunTarget::File(file),
            };
            Some((target, 0))
        }
    }
}

/// The requests of the file at `rel` in `tree` (empty for a one-request
/// file), or `None` when there is no such file.
fn find_file<'a>(
    tree: &'a [TreeNode],
    rel: &Path,
) -> Option<&'a [crate::model::collection::RequestEntry]> {
    tree.iter().find_map(|n| match n {
        TreeNode::Folder { children, .. } => find_file(children, rel),
        TreeNode::File {
            rel_path, requests, ..
        } => (rel_path == rel).then_some(requests.as_slice()),
    })
}

/// Replaces an editor's text from disk, keeping the cursor where it was.
pub(super) fn set_editor_text(
    editor: &Entity<EditorState>,
    text: &str,
    window: &mut Window,
    cx: &mut App,
) {
    let text = text.to_string();
    editor.update(cx, |e, cx| {
        let cursor = e.cursor_position();
        e.set_value(text, window, cx);
        e.set_cursor_position(cursor, window, cx);
    });
}

/// Secrets for tests: in memory, never the user's Keychain.
#[cfg(test)]
pub(super) fn test_secrets() -> Arc<dyn SecretStore> {
    Arc::new(crate::model::secrets::MemorySecrets::default())
}

#[cfg(test)]
pub(super) fn test_backend() -> Arc<dyn Backend> {
    crate::model::backend::test_backend()
}

/// Lets the drain apply a run's events until it is over: the GPUI clock
/// moves the drain, the run itself talks to a real local server, so the
/// deadline only guards against a hang (the helper every run test uses).
#[cfg(test)]
pub(super) fn wait_for_run(cx: &mut gpui_kit::TestAppContext, ws: &Entity<Workspace>) {
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    loop {
        cx.executor().advance_clock(Duration::from_millis(20));
        cx.run_until_parked();
        if ws.read_with(cx, |ws, _| ws.runs.active.is_none()) {
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the run did not finish"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Changes the collection's notes in place. Their observers (the workspace
/// saves them; the page and the share redraw) hear of it only when
/// something changed. Returns whether it did.
pub(super) fn edit_notes(
    notes: &Entity<CollectionMeta>,
    cx: &mut App,
    edit: impl FnOnce(&mut CollectionMeta),
) -> bool {
    notes.update(cx, |meta, cx| {
        let before = meta.clone();
        edit(meta);
        let changed = *meta != before;
        if changed {
            cx.notify();
        }
        changed
    })
}

/// Every toast goes through here. A one-line toast's text sits 2px above
/// gpui-component's type icon (absolute at 18px against 14px of padding):
/// 16px lines the text up with it, with or without a title.
pub(in crate::ui) fn push_toast(window: &mut Window, toast: Notification, cx: &mut App) {
    window.push_notification(toast.py(px(16.)), cx);
}

pub(super) fn notify_error(message: String, window: &mut Window, cx: &mut App) {
    log::warn!("{message}");
    crate::ui::workspace::push_toast(window, Notification::error(message), cx);
}

fn secondary(text: &'static str) -> impl IntoElement {
    div().text_color(color("text-secondary")).child(text)
}

/// Cancel, Don't save and the primary `save_label` button.
fn three_buttons(
    save_label: &'static str,
    on_save: impl Fn(&mut Window, &mut App) + 'static,
    on_discard: impl Fn(&mut Window, &mut App) + 'static,
) -> DialogFooter {
    DialogFooter::new()
        .child(
            Button::new("unsaved-cancel")
                .ghost()
                .label("Cancel")
                .on_click(|_, window, cx| window.close_dialog(cx)),
        )
        .child(
            Button::new("unsaved-discard")
                .outline()
                .label("Don't save")
                .on_click(move |_, window, cx| {
                    window.close_dialog(cx);
                    on_discard(window, cx);
                }),
        )
        .child(
            Button::new("unsaved-save")
                .primary()
                .label(save_label)
                .on_click(move |_, window, cx| {
                    window.close_dialog(cx);
                    on_save(window, cx);
                }),
        )
}

#[cfg(test)]
mod tests {
    use super::super::app::{QuickFix, Quit};
    use super::super::state::StateStore;
    use super::Workspace;
    use gpui_kit::component::WindowExt as _;
    use gpui_kit::component::input::{CodeActionItem, Position};
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{
        Action as _, AnyWindowHandle, AppContext as _, Bounds, Entity, Point, Role, TestAppContext,
        WindowBounds, WindowOptions, px, size,
    };
    use std::path::Path;
    use std::time::Duration;

    /// A window on a collection of 2 folders and 3 files.
    fn open(cx: &mut TestAppContext) -> (tempfile::TempDir, AnyWindowHandle, Entity<Workspace>) {
        open_with(cx, StateStore::none())
    }

    /// [`open`] with `store`.
    fn open_with(
        cx: &mut TestAppContext,
        store: StateStore,
    ) -> (tempfile::TempDir, AnyWindowHandle, Entity<Workspace>) {
        let dir = tempfile::tempdir().unwrap();
        for rel in [
            "auth/login.yaml",
            "charges/create-charge.yaml",
            "smoke.yaml",
        ] {
            let path = dir.path().join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "request:\n  url: https://api.example.com\n").unwrap();
        }
        let root = dir.path().to_path_buf();
        let (window, ws) = cx.update(|cx| {
            gpui_kit::init(cx);
            super::super::app::init(cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds {
                    origin: Point::default(),
                    size: size(px(1440.), px(900.)),
                })),
                ..Default::default()
            };
            gpui_kit::open_window(options, cx, |window, cx| {
                cx.new(|cx| {
                    Workspace::new(
                        Some(root),
                        store,
                        super::super::workspace::test_secrets(),
                        super::super::workspace::test_backend(),
                        window,
                        cx,
                    )
                })
            })
            .unwrap()
        });
        (dir, window, ws)
    }

    #[gpui_kit::test]
    fn notes_without_a_state_folder_are_not_saved(cx: &mut TestAppContext) {
        let (_dir, _window, ws) = open(cx);
        let notes = ws.read_with(cx, |ws, _| ws.notes.clone());
        cx.update(|cx| super::edit_notes(&notes, cx, |m| m.set_secret("API_TOKEN", true)));
        cx.run_until_parked();
        ws.read_with(cx, |ws, cx| {
            assert_eq!(ws.notes_saves, 0, "nowhere to save them");
            assert_eq!(ws.meta(cx).secret_names, ["API_TOKEN"], "still taken");
        });
    }

    #[gpui_kit::test]
    fn a_replaced_notes_entity_is_never_saved(cx: &mut TestAppContext) {
        use crate::model::collection_meta::CollectionMeta;
        let state = tempfile::tempdir().unwrap();
        let (dir, window, ws) = open_with(cx, StateStore::at(state.path()));
        let notes = ws.read_with(cx, |ws, _| ws.notes.clone());
        cx.update(|cx| super::edit_notes(&notes, cx, |m| m.set_secret("API_TOKEN", true)));
        cx.run_until_parked();
        assert_eq!(ws.read_with(cx, |ws, _| ws.notes_saves), 1);
        let on_disk = || CollectionMeta::load(state.path(), dir.path());
        assert_eq!(on_disk().secret_names, ["API_TOKEN"]);
        // Reopened: a fresh entity; the old one is no longer the
        // collection's.
        cx.update_window(window, |_, window, cx| {
            ws.update(cx, |ws, cx| {
                assert!(ws.open_collection(dir.path(), window, cx))
            })
        })
        .unwrap();
        let saves = ws.read_with(cx, |ws, _| ws.notes_saves);
        cx.update(|cx| {
            notes.update(cx, |m, _| m.set_secret("OTHER", true));
        });
        // Even handed to the observer, the stale entity is dropped.
        cx.update_window(window, |_, window, cx| {
            ws.update(cx, |ws, cx| ws.notes_changed(&notes, window, cx))
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(ws.read_with(cx, |ws, _| ws.notes_saves), saves);
        assert_eq!(on_disk().secret_names, ["API_TOKEN"], "file untouched");
        ws.read_with(cx, |ws, cx| {
            assert_eq!(ws.meta(cx).secret_names, ["API_TOKEN"]);
        });
    }

    #[gpui_kit::test]
    fn workspace_renders_tree_rows(cx: &mut TestAppContext) {
        let (_dir, window, _) = open(cx);
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let rows = window
                .within("collection-tree")
                .find_all_by_role(Role::TreeItem);
            // auth/, login, charges/, create-charge, smoke
            assert_eq!(rows.len(), 5);
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn clicking_a_row_opens_a_tab_and_typing_dirties_it(cx: &mut TestAppContext) {
        let (_dir, window, ws) = open(cx);
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window
                .within("collection-tree")
                .click(("tree-row", 4usize), cx);
            window.render_frame(cx);
            window.input("# x\n", cx);
        })
        .unwrap();
        ws.read_with(cx, |ws, _| {
            assert_eq!(ws.state.open.len(), 1);
            assert_eq!(ws.state.open[0].rel_path, Path::new("smoke.yaml"));
            assert!(ws.state.open[0].text.contains("# x"));
            assert!(ws.state.open[0].is_dirty());
        });
    }

    #[gpui_kit::test]
    fn quit_and_window_close_ask_when_a_file_is_dirty(cx: &mut TestAppContext) {
        let (_dir, window, ws) = open(cx);
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window
                .within("collection-tree")
                .click(("tree-row", 4usize), cx);
            window.render_frame(cx);
            window.input("# x\n", cx);
            // Dispatch is deferred to the end of this update.
            window.dispatch_action(Quit.boxed_clone(), cx);
        })
        .unwrap();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.has_active_dialog(cx), "quit must ask first");
            window.close_dialog(cx);
            let closes = ws.update(cx, |ws, cx| ws.should_close(window, cx));
            assert!(!closes, "window close must ask first");
            assert!(window.has_active_dialog(cx));
        })
        .unwrap();
        ws.read_with(cx, |ws, _| assert!(!ws.closing));
    }

    /// Opens `smoke.yaml` and types into it, so it is dirty.
    fn dirty_smoke(window: &mut gpui_kit::Window, cx: &mut gpui_kit::App) {
        window.render_frame(cx);
        window
            .within("collection-tree")
            .click(("tree-row", 4usize), cx);
        window.render_frame(cx);
        window.input("# x\n", cx);
    }

    #[gpui_kit::test]
    fn quit_from_the_palette_asks_when_a_file_is_dirty(cx: &mut TestAppContext) {
        let (_dir, window, ws) = open(cx);
        cx.update_window(window, |_, window, cx| {
            dirty_smoke(window, cx);
            ws.update(cx, |ws, cx| drop(ws.open_palette(window, cx)));
            // The palette takes focus as it renders.
            window.render_frame(cx);
            window.dispatch_action(Quit.boxed_clone(), cx);
        })
        .unwrap();
        cx.run_until_parked();
        ws.read_with(cx, |ws, _| {
            assert!(ws.asking.upgrade().is_some(), "quit must ask first");
            assert!(!ws.closing);
        });
    }

    #[gpui_kit::test]
    fn repeated_quit_does_not_stack_dialogs(cx: &mut TestAppContext) {
        let (_dir, window, ws) = open(cx);
        cx.update_window(window, |_, window, cx| {
            dirty_smoke(window, cx);
            window.dispatch_action(Quit.boxed_clone(), cx);
        })
        .unwrap();
        cx.run_until_parked();
        let first = ws.read_with(cx, |ws, _| ws.asking.clone());
        assert!(first.upgrade().is_some(), "quit must ask first");
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            // From inside the dialog, as a second ⌘Q would come.
            window.dispatch_action(Quit.boxed_clone(), cx);
        })
        .unwrap();
        cx.run_until_parked();
        ws.read_with(cx, |ws, _| {
            assert!(ws.asking.ptr_eq(&first), "a second dialog was opened");
        });
        cx.update_window(window, |_, window, cx| {
            window.close_dialog(cx);
            window.render_frame(cx);
            assert!(!window.has_active_dialog(cx), "only one dialog was open");
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn typing_rediagnoses_after_a_pause(cx: &mut TestAppContext) {
        let (_dir, window, ws) = open(cx);
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window
                .within("collection-tree")
                .click(("tree-row", 4usize), cx);
            window.render_frame(cx);
            window.input("[", cx);
        })
        .unwrap();
        ws.read_with(cx, |ws, _| {
            let doc = &ws.state.open[0];
            assert!(doc.is_stale(), "a keystroke must not diagnose");
            assert!(doc.diagnostics.is_empty());
        });
        cx.executor().advance_clock(Duration::from_millis(200));
        cx.run_until_parked();
        ws.read_with(cx, |ws, _| {
            let doc = &ws.state.open[0];
            assert!(!doc.is_stale());
            assert_eq!(doc.diagnostics.len(), 1, "{:?}", doc.diagnostics);
            let shown = ws.tabs[0].diagnostics.marks.borrow().shown.len();
            assert_eq!(shown, 1, "the editor shows the new diagnostics");
        });
    }

    #[gpui_kit::test]
    fn quick_fix_applies_the_fix_at_the_cursor(cx: &mut TestAppContext) {
        let (dir, window, ws) = open(cx);
        std::fs::write(
            dir.path().join("typo.yaml"),
            "request:\n  url: https://api.example.com\n  timout: 5000\n",
        )
        .unwrap();
        cx.update_window(window, |_, window, cx| {
            ws.update(cx, |ws, cx| {
                ws.open_file(Path::new("typo.yaml"), window, cx);
                ws.tabs[0].editor.update(cx, |e, cx| {
                    e.set_cursor_position(Position::new(2, 4), window, cx)
                });
            });
            window.render_frame(cx);
            assert_eq!(
                ws.read(cx).tabs[0].diagnostics.marks.borrow().shown.len(),
                1
            );
            window.dispatch_action(QuickFix.boxed_clone(), cx);
        })
        .unwrap();
        ws.read_with(cx, |ws, cx| {
            let doc = &ws.state.open[0];
            assert!(doc.text.contains("  timeout: 5000"), "{}", doc.text);
            assert!(doc.diagnostics.is_empty(), "{:?}", doc.diagnostics);
            assert_eq!(ws.tabs[0].editor.read(cx).value().as_ref(), doc.text);
            assert!(doc.is_dirty());
        });
    }

    #[gpui_kit::test]
    fn code_action_lists_the_fix_and_applies_it(cx: &mut TestAppContext) {
        let (dir, window, ws) = open(cx);
        let text = "request:\n  url: https://api.example.com\n  timout: 5000\n";
        std::fs::write(dir.path().join("typo.yaml"), text).unwrap();
        cx.update_window(window, |_, window, cx| {
            ws.update(cx, |ws, cx| {
                ws.open_file(Path::new("typo.yaml"), window, cx)
            });
            let editor = ws.read(cx).tabs[0].editor.clone();
            let at = text.find("timout").unwrap() + 2;
            let actions = ws.update(cx, |ws, cx| ws.code_actions(&editor, at..at, cx));
            let fix = ws.read(cx).state.open[0].diagnostics[0].fix.clone();
            let titles: Vec<_> = actions.iter().map(|a| Some(a.title.clone())).collect();
            assert_eq!(titles, [fix]);
            let item = CodeActionItem {
                provider_id: "curl-runner".into(),
                action: actions[0].clone(),
            };
            // As the menu does: from inside the editor's update.
            editor.update(cx, |e, cx| e.perform_code_action(&item, window, cx));
        })
        .unwrap();
        ws.read_with(cx, |ws, _| {
            let doc = &ws.state.open[0];
            assert!(doc.text.contains("  timeout: 5000"), "{}", doc.text);
        });
    }

    #[test]
    fn rerun_target_skips_gone_files_and_keeps_a_gone_request_file_whole() {
        use super::{TreeNode, rerun_target};
        use crate::model::collection::RequestEntry;
        use crate::model::history::{HistoryEntry, target_key};
        use crate::model::run::RunTarget;
        let file = |p: &str, requests: Vec<RequestEntry>| TreeNode::File {
            name: p.into(),
            rel_path: p.into(),
            method: None,
            requests,
            parse_ok: true,
        };
        let req = |n: &str| RequestEntry {
            method: "GET".into(),
            name: n.into(),
            line: None,
        };
        let tree = [file("a.yaml", vec![]), file("m.yaml", vec![req("x")])];
        let entry = |t: RunTarget| {
            let (target, kind) = target_key(&t);
            HistoryEntry {
                id: "a".into(),
                at: chrono::Local::now(),
                collection: String::new(),
                target,
                kind,
                environment: "Default".into(),
                passed: 0,
                total: 0,
                duration_ms: 0.,
                retries: 0,
                results: vec![],
                version: String::new(),
                keychain_names: Vec::new(),
            }
        };
        let files = entry(RunTarget::Files(vec!["a.yaml".into(), "gone.yaml".into()]));
        assert_eq!(
            rerun_target(&files, &tree),
            Some((RunTarget::Files(vec!["a.yaml".into()]), 1))
        );
        let gone = entry(RunTarget::Files(vec!["gone.yaml".into()]));
        assert_eq!(rerun_target(&gone, &tree), None);
        // Out of range with no name: the file runs whole.
        let moved = entry(RunTarget::Request {
            file: "m.yaml".into(),
            index: 4,
        });
        assert_eq!(
            rerun_target(&moved, &tree),
            Some((RunTarget::File("m.yaml".into()), 0))
        );
        let missing = entry(RunTarget::Request {
            file: "gone.yaml".into(),
            index: 0,
        });
        assert_eq!(rerun_target(&missing, &tree), None);
    }

    #[gpui_kit::test]
    fn clean_window_closes_without_asking(cx: &mut TestAppContext) {
        let (_dir, window, ws) = open(cx);
        cx.update_window(window, |_, window, cx| {
            assert!(ws.update(cx, |ws, cx| ws.should_close(window, cx)));
            assert!(!window.has_active_dialog(cx));
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn opening_another_collection_closes_settings(cx: &mut TestAppContext) {
        let (_dir, window, ws) = open(cx);
        let other = tempfile::tempdir().unwrap();
        std::fs::write(other.path().join("x.yaml"), "request:\n  url: https://a\n").unwrap();
        cx.update_window(window, |_, window, cx| {
            ws.update(cx, |ws, cx| {
                ws.open_app_settings(super::AppPage::General, window, cx);
                // A Credentials Edit: collection settings that return to Settings.
                ws.open_settings(window, cx);
                ws.return_to(super::AppPage::General, cx);
                ws.open_app_settings(super::AppPage::General, window, cx);
                ws.settings_origin = Some(super::AppPage::General);
                assert!(ws.app_settings_shown());
                assert!(ws.open_collection(other.path(), window, cx));
                assert!(!ws.app_settings_shown());
                assert!(ws.settings_view.is_none());
                assert_eq!(ws.settings_origin, None);
            });
        })
        .unwrap();
    }
}
