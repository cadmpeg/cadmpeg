// SPDX-License-Identifier: Apache-2.0
//! Source-record identities retained by a design feature.

use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};

pub(super) fn record_ids(
    records: impl IntoIterator<Item = (CodecName, String)>,
) -> Result<NativeOptions, CodecError> {
    let mut options = NativeOptions::new();
    for (key, id) in records {
        let id = NonBlankString::new(id)
            .ok_or_else(|| CodecError::malformed("Inventor source record id is blank"))?;
        options.insert(key, NativeOption::Text(Dimension::Literal(id)));
    }
    Ok(options)
}
