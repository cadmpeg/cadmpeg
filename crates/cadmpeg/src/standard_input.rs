// SPDX-License-Identifier: Apache-2.0
//! `-` as a single-file input: standard input, copied to a file so that
//! detection and the codecs can seek in it.

use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use anyhow::{bail, Context, Result};

/// The most standard input that [`spool`] copies: the desktop input ceiling.
// resource-cap: MAX_STANDARD_INPUT_BYTES = N
const MAX_STANDARD_INPUT_BYTES: u64 = 4 * 1024 * 1024 * 1024;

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
    let copied = std::io::copy(
        &mut std::io::stdin().lock().take(MAX_STANDARD_INPUT_BYTES + 1),
        &mut file,
    )
    .context("reading standard input")?;
    if copied > MAX_STANDARD_INPUT_BYTES {
        bail!(
            "standard input exceeds {MAX_STANDARD_INPUT_BYTES} bytes; write it to a file and pass \
             the file path"
        );
    }
    file.sync_all()
        .with_context(|| format!("writing {}", spooled.display()))?;
    path.clone_from(SPOOLED.get_or_init(|| spooled));
    Ok(Some(directory))
}

/// Whether `path` is the file that holds standard input.
pub(crate) fn is_spooled(path: &Path) -> bool {
    SPOOLED.get().is_some_and(|spooled| spooled == path)
}
