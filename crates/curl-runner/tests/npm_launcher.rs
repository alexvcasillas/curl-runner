//! The npm launcher (`packages/cli/bin/curl-runner`) finds the platform
//! package through the install layouts of npm, pnpm, yarn and bun.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const LAUNCHER: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../packages/cli/bin/curl-runner"
);

/// The platform package the launcher looks for first on this machine.
fn platform() -> String {
    let out = Command::new("uname").arg("-sm").output().unwrap();
    let s = String::from_utf8(out.stdout).unwrap();
    let (sys, machine) = s.trim().rsplit_once(' ').unwrap();
    let os = match sys {
        "Darwin" => "darwin",
        _ => "linux",
    };
    let cpu = match machine {
        "arm64" | "aarch64" => "arm64",
        _ => "x64",
    };
    format!("{os}-{cpu}")
}

fn exe(path: &Path, body: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, body).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

/// `<dir>/node_modules/@curl-runner/cli/bin/curl-runner`, the real launcher.
fn launcher_in(dir: &Path) -> PathBuf {
    let p = dir.join("node_modules/@curl-runner/cli/bin/curl-runner");
    exe(&p, &fs::read_to_string(LAUNCHER).unwrap());
    p
}

/// A fake binary for `platform` under `dir` that prints its tag, cwd and
/// arguments.
fn binary_in(dir: &Path, platform: &str) {
    let p = dir.join(format!(
        "node_modules/@curl-runner/cli-{platform}/bin/curl-runner"
    ));
    exe(
        &p,
        &format!("#!/bin/sh\nprintf '%s\\n' '{platform}' \"$PWD\" \"$@\"\n"),
    );
}

fn link(target: &str, at: &Path) {
    fs::create_dir_all(at.parent().unwrap()).unwrap();
    symlink(target, at).unwrap();
}

fn run(cmd: &Path, cwd: &Path) -> Output {
    Command::new(cmd)
        .args(["a b", "", "--version"])
        .current_dir(cwd)
        .output()
        .unwrap()
}

fn assert_ran(out: &Output, platform: &str, cwd: &Path) {
    let stdout = String::from_utf8_lossy(&out.stdout);
    let lines: Vec<&str> = stdout.lines().collect();
    assert!(
        out.status.success(),
        "{stdout}{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let cwd = cwd.canonicalize().unwrap();
    let pwd = Path::new(lines[1]).canonicalize().unwrap();
    assert_eq!(lines[0], platform);
    assert_eq!(pwd, cwd, "cwd kept");
    assert_eq!(&lines[2..], ["a b", "", "--version"], "arguments kept");
}

fn tmp() -> tempfile::TempDir {
    tempfile::tempdir().unwrap()
}

#[test]
fn runs_directly() {
    let d = tmp();
    let l = launcher_in(d.path());
    binary_in(d.path(), &platform());
    assert_ran(&run(&l, d.path()), &platform(), d.path());
}

#[test]
fn npm_local_bin_symlink() {
    let d = tmp();
    launcher_in(d.path());
    binary_in(d.path(), &platform());
    let bin = d.path().join("node_modules/.bin/curl-runner");
    link("../@curl-runner/cli/bin/curl-runner", &bin);
    assert_ran(&run(&bin, d.path()), &platform(), d.path());
    // Invoked by a relative path, as `npx` and scripts may do.
    let out = Command::new("sh")
        .args(["-c", "node_modules/.bin/curl-runner 'a b' '' --version"])
        .current_dir(d.path())
        .output()
        .unwrap();
    assert_ran(&out, &platform(), d.path());
}

#[test]
fn npm_global_nested_platform_package() {
    let d = tmp();
    let pkg = d.path().join("lib/node_modules/@curl-runner/cli");
    exe(
        &pkg.join("bin/curl-runner"),
        &fs::read_to_string(LAUNCHER).unwrap(),
    );
    binary_in(&pkg, &platform());
    let bin = d.path().join("bin/curl-runner");
    link("../lib/node_modules/@curl-runner/cli/bin/curl-runner", &bin);
    let cwd = tmp();
    assert_ran(&run(&bin, cwd.path()), &platform(), cwd.path());
    // Found on PATH by bare name.
    let out = Command::new("sh")
        .args(["-c", "curl-runner 'a b' '' --version"])
        .env(
            "PATH",
            format!("{}:/usr/bin:/bin", d.path().join("bin").display()),
        )
        .current_dir(cwd.path())
        .output()
        .unwrap();
    assert_ran(&out, &platform(), cwd.path());
}

#[test]
fn pnpm_store_through_a_directory_symlink() {
    let d = tmp();
    let p = platform();
    let store = d.path().join("node_modules/.pnpm");
    let cli = store.join("@curl-runner+cli@1.0.0");
    let plat = store.join(format!("@curl-runner+cli-{p}@1.0.0"));
    launcher_in(&cli);
    binary_in(&plat, &p);
    // Siblings: the platform package next to the launcher's package.
    link(
        &format!("../../../@curl-runner+cli-{p}@1.0.0/node_modules/@curl-runner/cli-{p}"),
        &cli.join(format!("node_modules/@curl-runner/cli-{p}")),
    );
    // The project sees only the main package, through a directory link.
    link(
        "../.pnpm/@curl-runner+cli@1.0.0/node_modules/@curl-runner/cli",
        &d.path().join("node_modules/@curl-runner/cli"),
    );
    let bin = d.path().join("node_modules/.bin/curl-runner");
    link("../@curl-runner/cli/bin/curl-runner", &bin);
    assert_ran(&run(&bin, d.path()), &p, d.path());
}

#[test]
fn platform_package_hoisted_further_up() {
    // A workspace: the CLI under packages/app, its platform package at the
    // root (found by walking ancestors, past the fast path's two lookups).
    let d = tmp();
    let app = d.path().join("packages/app");
    launcher_in(&app);
    binary_in(d.path(), &platform());
    let bin = app.join("node_modules/.bin/curl-runner");
    link("../@curl-runner/cli/bin/curl-runner", &bin);
    assert_ran(&run(&bin, &app), &platform(), &app);
}

#[test]
fn nested_platform_package_wins_over_a_hoisted_one() {
    let d = tmp();
    let p = platform();
    let cli = d.path().join("node_modules/@curl-runner/cli");
    launcher_in(d.path());
    exe(
        &cli.join(format!("node_modules/@curl-runner/cli-{p}/bin/curl-runner")),
        "#!/bin/sh\nprintf '%s\\n' nested \"$PWD\" \"$@\"\n",
    );
    binary_in(d.path(), &p);
    let bin = d.path().join("node_modules/.bin/curl-runner");
    link("../@curl-runner/cli/bin/curl-runner", &bin);
    assert_ran(&run(&bin, d.path()), "nested", d.path());
}

#[test]
fn chained_and_absolute_symlinks() {
    let d = tmp();
    let l = launcher_in(&d.path().join("pkg"));
    binary_in(&d.path().join("pkg"), &platform());
    let first = d.path().join("links/one");
    link(l.to_str().unwrap(), &first);
    let second = d.path().join("other/two");
    link("../links/one", &second);
    assert_ran(&run(&second, d.path()), &platform(), d.path());
}

#[test]
fn darwin_accepts_the_other_architecture() {
    let p = platform();
    if !p.starts_with("darwin") {
        return;
    }
    let other = if p == "darwin-arm64" {
        "darwin-x64"
    } else {
        "darwin-arm64"
    };
    let d = tmp();
    let l = launcher_in(d.path());
    binary_in(d.path(), other);
    assert_ran(&run(&l, d.path()), other, d.path());
}

#[test]
fn missing_platform_package_fails_clearly() {
    let d = tmp();
    let l = launcher_in(d.path());
    let out = run(&l, d.path());
    assert_eq!(out.status.code(), Some(1));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains(&format!(
            "platform package @curl-runner/cli-{} is missing",
            platform()
        )),
        "{err}"
    );
}

#[test]
fn inherited_shell_platform_variables_do_not_mislead() {
    // tcsh exports OSTYPE/HOSTTYPE with its own values; bash keeps them.
    let d = tmp();
    let l = launcher_in(d.path());
    binary_in(d.path(), &platform());
    for host in ["unknown", "intel-mac", "powerpc"] {
        let out = Command::new(&l)
            .args(["a b", "", "--version"])
            .env("OSTYPE", "darwin")
            .env("HOSTTYPE", host)
            .current_dir(d.path())
            .output()
            .unwrap();
        assert_ran(&out, &platform(), d.path());
    }
}

#[test]
fn windows_shim_backslash_path() {
    // npm's .cmd shim runs `sh "%dp0%\..\@curl-runner\cli\bin\curl-runner"`;
    // sourcing keeps that $0 while reading the real file.
    let d = tmp();
    let l = launcher_in(d.path());
    binary_in(d.path(), &platform());
    fs::create_dir_all(d.path().join("node_modules/.bin")).unwrap();
    let out = Command::new("sh")
        .args([
            "-c",
            ". \"$L\"",
            r"node_modules\.bin\..\@curl-runner\cli\bin\curl-runner",
            "a b",
            "",
            "--version",
        ])
        .env("L", &l)
        .current_dir(d.path())
        .output()
        .unwrap();
    assert_ran(&out, &platform(), d.path());
}
