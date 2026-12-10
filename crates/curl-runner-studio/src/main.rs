//! curl-runner studio: a macOS desktop app for YAML request suites.

// Off macOS nothing renders, so only the model's own tests use it.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
mod theme;

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
mod features;

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
mod model;

// Nothing consumes the MCP layer yet; Task 5 removes the blanket allow.
#[allow(dead_code)]
mod mcp;

#[cfg(target_os = "macos")]
mod ui;

#[cfg(target_os = "macos")]
fn main() {
    if std::env::args().nth(1).as_deref() == Some("mcp") {
        std::process::exit(mcp::bridge::run(&mcp::bridge::base_dir()));
    }
    ui::run();
}

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("curl-runner studio is macOS only");
    std::process::exit(1);
}
