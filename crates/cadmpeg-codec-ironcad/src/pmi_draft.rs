// SPDX-License-Identifier: Apache-2.0
//! The `PMIDraftDb` stream (`ironcad.md` §1.5).

use cadmpeg_container::compound::CompoundSnapshot;
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;

use crate::container;

pub(crate) const PMI_DRAFT_DB: &str = "PMIDraftDb";

const HEADER_VERSION: u32 = 1;

/// Checks an optional `PMIDraftDb` stream. An 8-byte header with version `1`
/// and record count `0` holds no PMI records and is admitted without loss; any
/// other content stays undecoded with `ironcad/scene.decode-pending`.
pub(crate) fn project(
    ctx: &DecodeContext<'_>,
    snapshot: &CompoundSnapshot<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    container::spare_stream(ctx, snapshot, PMI_DRAFT_DB, losses, |stream| {
        Ok(check(stream))
    })?;
    Ok(())
}

pub(crate) fn check(stream: View<'_>) -> Result<(), String> {
    let mut cursor = stream;
    let Ok(version) = cursor.req_u32_le() else {
        return Err("the stream is shorter than the 8-byte header".to_owned());
    };
    let Ok(count) = cursor.req_u32_le() else {
        return Err("the stream is shorter than the 8-byte header".to_owned());
    };
    if version != HEADER_VERSION {
        return Err(format!("header version {version} is not recognized"));
    }
    if count != 0 {
        return Err(format!("{count} PMI record(s) are not decoded"));
    }
    if !cursor.unread().is_empty() {
        return Err("the stream holds trailing bytes after an empty header".to_owned());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::decode::View;

    use super::check;

    #[test]
    fn empty_v1_header_is_admitted() {
        let bytes = [1_u32.to_le_bytes(), 0_u32.to_le_bytes()].concat();
        assert_eq!(check(View::over_retained(&bytes)), Ok(()));
    }

    #[test]
    fn nonzero_count_unknown_version_short_or_trailing_is_refused() {
        let nonzero = [1_u32.to_le_bytes(), 2_u32.to_le_bytes()].concat();
        assert!(check(View::over_retained(&nonzero)).is_err());

        let other_ver = [2_u32.to_le_bytes(), 0_u32.to_le_bytes()].concat();
        assert!(check(View::over_retained(&other_ver)).is_err());

        assert!(check(View::over_retained(&[1, 0, 0, 0])).is_err());

        let trailing = [
            1_u32.to_le_bytes(),
            0_u32.to_le_bytes(),
            0_u32.to_le_bytes(),
        ]
        .concat();
        assert!(check(View::over_retained(&trailing)).is_err());
    }
}
