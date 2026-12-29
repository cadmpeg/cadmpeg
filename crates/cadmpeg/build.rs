// SPDX-License-Identifier: Apache-2.0
//! Embeds the git revision so command reports can name the binary that
//! wrote them (stale-artifact detection). Falls back to "unknown" when
//! git or the repository is unavailable (for example a crates.io build).
//!
//! The rerun stamps watch two paths, resolved through `--git-path` so a
//! worktree stamps its own `HEAD`: `HEAD` itself and the checked-out ref
//! file, or `packed-refs` when that file is absent. Only paths that exist
//! are emitted, because printing a missing path is cargo's always-rerun
//! trick. A ref that is only packed still misses the first commit that
//! creates its loose file; that gap is accepted.
//!
//! Also gives the Windows binary the main-thread stack that Linux and macOS
//! give it.

fn git(args: &[&str]) -> Option<String> {
    std::process::Command::new("git")
        .args(args)
        .output()
        .ok()
        .filter(|output| output.status.success())
        .and_then(|output| String::from_utf8(output.stdout).ok())
        .map(|text| text.trim().to_owned())
        .filter(|text| !text.is_empty())
}

fn existing_git_path(relative: &str) -> Option<String> {
    let path = git(&["rev-parse", "--git-path", relative])?;
    std::path::Path::new(&path).exists().then_some(path)
}

fn stamp_inputs() -> Vec<String> {
    let head = existing_git_path("HEAD");
    let reference = match git(&["symbolic-ref", "-q", "HEAD"]) {
        Some(reference) => {
            existing_git_path(&reference).or_else(|| existing_git_path("packed-refs"))
        }
        None => None,
    };
    head.into_iter().chain(reference).collect()
}

/// The main thread of a Windows program gets 1 MiB unless the binary asks for
/// more, and the check of a large part needs more than that in a debug build.
/// The worker threads of `cadmpeg-core` and the main thread on Linux and macOS
/// have 8 MiB.
const WINDOWS_STACK_BYTES: usize = 8 << 20;

fn windows_stack_argument() -> Option<String> {
    let target = |name: &str| std::env::var(format!("CARGO_CFG_TARGET_{name}")).ok();
    if target("OS")? != "windows" {
        return None;
    }
    Some(if target("ENV")? == "msvc" {
        format!("/STACK:{WINDOWS_STACK_BYTES}")
    } else {
        format!("-Wl,--stack,{WINDOWS_STACK_BYTES}")
    })
}

fn main() {
    if let Some(argument) = windows_stack_argument() {
        println!("cargo:rustc-link-arg-bins={argument}");
    }
    let revision = git(&["rev-parse", "--short=12", "HEAD"]);
    if revision.is_some() {
        for path in stamp_inputs() {
            println!("cargo:rerun-if-changed={path}");
        }
    }
    println!(
        "cargo:rustc-env=CADMPEG_BUILD_GIT={}",
        revision.as_deref().unwrap_or("unknown")
    );
}
