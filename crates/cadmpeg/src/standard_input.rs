// SPDX-License-Identifier: Apache-2.0
//! `-` as a single-file input: standard input, copied to a file so that
//! detection and the codecs can seek in it.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use anyhow::{Context, Result};

/// The file that holds standard input, after [`spool`] copied it.
static SPOOLED: OnceLock<PathBuf> = OnceLock::new();

/// Copies standard input to a file and replaces a `path` of `-` with that
/// file. The returned directory holds the file until it is dropped.
pub(crate) fn spool(path: &mut PathBuf) -> Result<Option<tempfile::TempDir>> {
    if path.as_path() != Path::new("-") {
        return Ok(None);
    }
    let directory = tempfile::Builder::new()
        .prefix("cadmpeg-stdin-")
        .tempdir()
        .context("creating a file for standard input")?;
    let spooled = directory.path().join("stdin");
    let mut file =
        File::create(&spooled).with_context(|| format!("creating {}", spooled.display()))?;
    std::io::copy(&mut std::io::stdin().lock(), &mut file).context("reading standard input")?;
    file.sync_all()
        .with_context(|| format!("writing {}", spooled.display()))?;
    *path = SPOOLED.get_or_init(|| spooled).clone();
    Ok(Some(directory))
}

/// Whether `path` is the file that holds standard input.
pub(crate) fn is_spooled(path: &Path) -> bool {
    SPOOLED.get().is_some_and(|spooled| spooled == path)
}
