// SPDX-License-Identifier: Apache-2.0
//! The files beside a decoded input that it names by path.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::text::percent_decoded;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use cadmpeg_core::decode::{Companion, CompanionError, Companions};

#[derive(Debug)]
pub(crate) struct Directory {
    input: PathBuf,
}

impl Directory {
    pub(crate) fn beside(input: &Path) -> Self {
        Self {
            input: input.canonicalize().unwrap_or_else(|_| input.to_owned()),
        }
    }
}

impl Directory {
    fn resolve(&self, anchor: Option<&str>, path: &str) -> Result<PathBuf, CompanionError> {
        let anchor = anchor.map_or(self.input.as_path(), Path::new);
        let named = Path::new(path);
        let joined = if named.is_absolute() {
            named.to_owned()
        } else {
            anchor.parent().unwrap_or(Path::new("")).join(named)
        };
        let resolved = joined.canonicalize().or_else(|error| {
            percent_decoded(path)
                .filter(|decoded| decoded != path)
                .ok_or(error)
                .and_then(|decoded| {
                    let named = Path::new(&decoded);
                    if named.is_absolute() {
                        named.canonicalize()
                    } else {
                        anchor
                            .parent()
                            .unwrap_or(Path::new(""))
                            .join(named)
                            .canonicalize()
                    }
                })
        })?;
        Ok(resolved)
    }
}

impl Companions for Directory {
    fn root_id(&self) -> Option<String> {
        Some(self.input.to_string_lossy().into_owned())
    }

    fn locate(&self, anchor: Option<&str>, path: &str) -> Result<String, CompanionError> {
        Ok(self.resolve(anchor, path)?.to_string_lossy().into_owned())
    }

    fn open(
        &self,
        anchor: Option<&str>,
        path: &str,
        max_bytes: u64,
    ) -> Result<Companion, CompanionError> {
        let resolved = self.resolve(anchor, path)?;
        let file = File::open(&resolved)?;
        let mut bytes = Vec::new();
        let take_limit = max_bytes.checked_add(1_u64).ok_or_else(|| {
            CompanionError::Unread(format!(
                "exceeds the remaining input budget of {max_bytes} bytes"
            ))
        })?;
        file.take(take_limit).read_to_end(&mut bytes)?;
        if cadmpeg_core::decode::u64_from_index(bytes.len()) > max_bytes {
            return Err(CompanionError::Unread(format!(
                "exceeds the remaining input budget of {max_bytes} bytes"
            )));
        }
        Ok(Companion {
            id: resolved.to_string_lossy().into_owned(),
            bytes,
        })
    }
}

#[cfg(test)]
mod tests;
