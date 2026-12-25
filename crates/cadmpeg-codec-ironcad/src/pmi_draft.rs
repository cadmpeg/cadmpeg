// SPDX-License-Identifier: Apache-2.0
//! The `PMIDraftDb` stream (`ironcad.md` §1.5).

use cadmpeg_container::compound::CompoundSnapshot;
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;

use crate::container;

pub(crate) const PMI_DRAFT_DB: &str = "PMIDraftDb";

const HEADER_VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PmiDraftError {
    ShortHeader,
    UnsupportedVersion(u32),
    NonEmptyRecords(u32),
    TrailingBytes,
}

impl std::fmt::Display for PmiDraftError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ShortHeader => f.write_str("the stream is shorter than the 8-byte header"),
            Self::UnsupportedVersion(version) => {
                write!(f, "header version {version} is not recognized")
            }
            Self::NonEmptyRecords(count) => write!(f, "{count} PMI record(s) are not decoded"),
            Self::TrailingBytes => {
                f.write_str("the stream holds trailing bytes after an empty header")
            }
        }
    }
}

/// Checks an optional `PMIDraftDb` stream. An 8-byte header with version `1`
/// and record count `0` holds no PMI records and is admitted without loss; any
/// other content stays undecoded with `ironcad/scene.decode-pending`.
pub(crate) fn project(
    ctx: &DecodeContext<'_>,
    snapshot: &CompoundSnapshot<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    container::spare_stream(ctx, snapshot, PMI_DRAFT_DB, losses, |stream| {
        Ok(check(stream).map_err(|error| error.to_string()))
    })?;
    Ok(())
}

pub(crate) fn check(stream: View<'_>) -> Result<(), PmiDraftError> {
    let mut cursor = stream;
    let Ok(version) = cursor.req_u32_le() else {
        return Err(PmiDraftError::ShortHeader);
    };
    let Ok(count) = cursor.req_u32_le() else {
        return Err(PmiDraftError::ShortHeader);
    };
    if version != HEADER_VERSION {
        return Err(PmiDraftError::UnsupportedVersion(version));
    }
    if count != 0 {
        return Err(PmiDraftError::NonEmptyRecords(count));
    }
    if !cursor.unread().is_empty() {
        return Err(PmiDraftError::TrailingBytes);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::decode::View;

    use super::{check, PmiDraftError};

    #[test]
    fn empty_v1_header_is_admitted() {
        let bytes = [1_u32.to_le_bytes(), 0_u32.to_le_bytes()].concat();
        assert_eq!(check(View::over_retained(&bytes)), Ok(()));
    }

    #[test]
    fn nonzero_count_unknown_version_short_or_trailing_is_refused() {
        let nonzero = [1_u32.to_le_bytes(), 2_u32.to_le_bytes()].concat();
        assert_eq!(
            check(View::over_retained(&nonzero)),
            Err(PmiDraftError::NonEmptyRecords(2))
        );

        let other_ver = [2_u32.to_le_bytes(), 0_u32.to_le_bytes()].concat();
        assert_eq!(
            check(View::over_retained(&other_ver)),
            Err(PmiDraftError::UnsupportedVersion(2))
        );

        assert_eq!(
            check(View::over_retained(&[1, 0, 0, 0])),
            Err(PmiDraftError::ShortHeader)
        );

        let trailing = [
            1_u32.to_le_bytes(),
            0_u32.to_le_bytes(),
            0_u32.to_le_bytes(),
        ]
        .concat();
        assert_eq!(
            check(View::over_retained(&trailing)),
            Err(PmiDraftError::TrailingBytes)
        );
    }
}
