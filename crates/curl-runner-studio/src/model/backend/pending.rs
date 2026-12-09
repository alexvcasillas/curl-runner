//! [`PendingSignIns`]: the sign-ins this studio started, so that only
//! their callbacks are redeemed. Every backend checks callbacks here first.
//!
//! Each sign-in carries a random `state` the dashboard echoes back in its
//! callback. A callback without the matching `state` is refused, so another
//! page can't sign the studio in to its own account (login CSRF) while a
//! sign-in is pending.

use super::{AuthCallback, BackendError, FOREIGN_CALLBACK};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How long a started sign-in waits for its callback.
pub const SIGN_IN_WINDOW: Duration = Duration::from_secs(10 * 60);

/// What "now" is (tests move it).
pub type Clock = Arc<dyn Fn() -> Instant + Send + Sync>;

pub struct PendingSignIns {
    clock: Clock,
    /// Deadline and `state` by server URL, without a trailing `/`.
    deadlines: Mutex<HashMap<String, (Instant, String)>>,
}

impl Default for PendingSignIns {
    fn default() -> Self {
        PendingSignIns::with_clock(Arc::new(Instant::now))
    }
}

impl PendingSignIns {
    pub fn with_clock(clock: Clock) -> PendingSignIns {
        PendingSignIns {
            clock,
            deadlines: Mutex::default(),
        }
    }

    /// A sign-in with `server` started now: its callback is good for
    /// [`SIGN_IN_WINDOW`] and must carry the returned `state`. Starting again
    /// restarts the window with a new `state`.
    pub fn start(&self, server: &str) -> String {
        let now = (self.clock)();
        let state = uuid::Uuid::new_v4().simple().to_string();
        let mut d = self.deadlines.lock().unwrap_or_else(|e| e.into_inner());
        d.retain(|_, (deadline, _)| *deadline >= now);
        d.insert(normalize(server), (now + SIGN_IN_WINDOW, state.clone()));
        state
    }

    /// Takes the pending sign-in `callback` answers. Refused with
    /// `Invalid(`[`FOREIGN_CALLBACK`]`)` when the callback's server is not
    /// https (plain http only on loopback), no sign-in with it started
    /// in the last [`SIGN_IN_WINDOW`], or its `state` isn't that sign-in's.
    /// A refusal leaves every sign-in pending.
    pub fn redeem(&self, callback: &AuthCallback) -> Result<(), BackendError> {
        let refused = || BackendError::Invalid(FOREIGN_CALLBACK.into());
        curl_runner_cloud_client::check_server(&callback.server).map_err(|_| refused())?;
        let now = (self.clock)();
        let mut d = self.deadlines.lock().unwrap_or_else(|e| e.into_inner());
        let server = normalize(&callback.server);
        match d.get(&server) {
            Some((deadline, state))
                if *deadline >= now && callback.state.as_deref() == Some(state.as_str()) =>
            {
                d.remove(&server);
                Ok(())
            }
            _ => Err(refused()),
        }
    }
}

fn normalize(server: &str) -> String {
    server.trim().trim_end_matches('/').to_string()
}
