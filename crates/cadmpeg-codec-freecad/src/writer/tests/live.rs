// SPDX-License-Identifier: Apache-2.0
//! Runs `FreeCAD` where the host has it.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

pub(super) fn freecad_cli_path() -> Result<Option<PathBuf>, String> {
    if let Some(configured) = std::env::var_os("FREECAD_CLI") {
        if configured.is_empty()
            || configured.eq_ignore_ascii_case(std::ffi::OsStr::new("disabled"))
        {
            return Ok(None);
        }
        let path = PathBuf::from(configured);
        if !path.is_file() {
            return Err(format!(
                "FREECAD_CLI does not name a file: {}",
                path.display()
            ));
        }
        return Ok(Some(path));
    }

    if let Some(path) = std::env::var_os("PATH").and_then(|paths| {
        std::env::split_paths(&paths)
            .map(|directory| directory.join("freecadcmd"))
            .find(|candidate| candidate.is_file())
    }) {
        return Ok(Some(path));
    }

    Ok(std::env::var_os("HOME")
        .map(PathBuf::from)
        .map(|home| home.join(".local/bin/freecadcmd"))
        .filter(|path| path.is_file()))
}

pub(super) fn output_directory(test_name: &str) -> PathBuf {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/freecad-parametric")
        .join(format!("{}-{test_name}", std::process::id()));
    fs::create_dir_all(&path).expect("create parametric test output directory");
    path
}

/// Runs a script in `FreeCAD`, which finds `directory` in its environment, and
/// returns what it prints.
pub(super) fn run_script(cli: &Path, directory: &Path, script: &str) -> String {
    let path = directory.join("script.py");
    fs::write(&path, script).expect("write the FreeCAD script");
    let output = Command::new(cli)
        .arg(path)
        .env("QT_QPA_PLATFORM", "offscreen")
        .env("CADMPEG_FREECAD_DIRECTORY", directory)
        .output()
        .expect("run FreeCAD");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.status.success(), "{text}");
    text
}
