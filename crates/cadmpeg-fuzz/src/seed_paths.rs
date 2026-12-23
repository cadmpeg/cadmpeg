// SPDX-License-Identifier: Apache-2.0
//! Resolves the fuzz seed tree from `CARGO_MANIFEST_DIR`, so the current
//! working directory does not change where a generator writes.
//!
//! `CADMPEG_FUZZ_SEED_ROOT` redirects the seed tree to another directory.
//! `scripts/check-fuzz-seeds.py` sets it to compare a full generator run with
//! the checked-in tree. The donated fixture `crate_root` resolves is not
//! redirected: it is an input, not generator output.

use std::path::PathBuf;

/// The environment variable that redirects the seed tree.
const SEED_ROOT_ENV: &str = "CADMPEG_FUZZ_SEED_ROOT";

pub fn crate_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

pub fn seed_dir(target_or_relative: &str) -> PathBuf {
    let root = match std::env::var_os(SEED_ROOT_ENV) {
        Some(value) => PathBuf::from(value),
        None => crate_root().join("seeds"),
    };
    if target_or_relative == "seeds" {
        root
    } else if let Some(target) = target_or_relative.strip_prefix("seeds/") {
        root.join(target)
    } else {
        root.join(target_or_relative)
    }
}

/// Writes the named seeds of `format` into its container target and reports
/// each size. The directory exists before `seeds` runs.
pub fn write_container_seeds<E: From<std::io::Error>>(
    format: &str,
    seeds: impl FnOnce() -> Result<Vec<(&'static str, Vec<u8>)>, E>,
) -> Result<(), E> {
    let dir = seed_dir(&format!("seeds/{format}_container"));
    std::fs::create_dir_all(&dir)?;
    for (name, data) in seeds()? {
        std::fs::write(dir.join(name), &data)?;
        println!("  {format}/{} ({} bytes)", name, data.len());
    }
    Ok(())
}
