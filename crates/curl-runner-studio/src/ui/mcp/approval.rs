//! Asking the user whether a client may control the studio. The dialog
//! arrives with Task 6; until then these are the hooks the host calls, and
//! the answer comes through [`super::McpHost::resolve_approval`].

use crate::mcp::protocol::ClientInfo;
use crate::mcp::socket::Peer;
use gpui_kit::App;

/// `conn` sent `initialize` as `client` and isn't always allowed: ask.
pub fn request(conn: u64, client: &ClientInfo, peer: &Peer, cx: &mut App) {
    let _ = (client, peer);
    #[cfg(test)]
    cx.default_global::<testing::Log>().asked.push(conn);
    #[cfg(not(test))]
    let _ = (conn, cx);
}

/// The setting went off: no question stays open.
pub fn dismiss(cx: &mut App) {
    #[cfg(test)]
    {
        cx.default_global::<testing::Log>().dismissed += 1;
    }
    #[cfg(not(test))]
    let _ = cx;
}

#[cfg(test)]
pub mod testing {
    /// What the host asked for.
    #[derive(Default)]
    pub struct Log {
        pub asked: Vec<u64>,
        pub dismissed: usize,
    }

    impl gpui_kit::Global for Log {}
}
