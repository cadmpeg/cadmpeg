// SPDX-License-Identifier: Apache-2.0
//! `-` as a single-file input: standard input, copied to a file so that
//! detection and the codecs can seek in it.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use anyhow::{bail, Context, Result};

// resource-cap: MAX_STANDARD_INPUT_BYTES = N
const MAX_STANDARD_INPUT_BYTES: u64 = 4 * 1024 * 1024 * 1024;
const STANDARD_INPUT_TAKE_LIMIT: u64 = MAX_STANDARD_INPUT_BYTES + 1;

static SPOOLED: OnceLock<PathBuf> = OnceLock::new();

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
        &mut std::io::stdin().lock().take(STANDARD_INPUT_TAKE_LIMIT),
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

pub(crate) fn is_spooled(path: &Path) -> bool {
    SPOOLED.get().is_some_and(|spooled| spooled == path)
}
