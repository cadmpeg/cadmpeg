// SPDX-License-Identifier: Apache-2.0
//! Long metadata section-7 entries.

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::native::bytes::NativeBytes;
use cadmpeg_ir::unknown::part::outcome::PartOutcome;
use serde::{Deserialize, Serialize};

use super::MetaSection;
use crate::layout::long_meta_reference_prefix as prefix;
use crate::reader;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Entry {
    pub(crate) identifiers: [NativeBytes<[u8; 16]>; 3],
    pub(crate) path: String,
    pub(crate) state: [u32; 2],
    pub(crate) name: String,
    pub(crate) values: [u32; 3],
}

pub(crate) fn admitted<'a>(
    token: Option<&str>,
    section: &MetaSection<'a>,
) -> Result<PartOutcome<'a>, CodecError> {
    Ok(PartOutcome::admitted(super::meta_section_part(
        token, section,
    )?))
}

pub(crate) fn read(
    ctx: &DecodeContext<'_>,
    section: &MetaSection<'_>,
    major: u8,
) -> Result<Vec<Entry>, CodecError> {
    if major != 10 || section.number != super::MetaSectionNumber::Seven {
        return Err(CodecError::NotImplemented(
            "long metadata references require section 7 at segment major 10".into(),
        ));
    }
    let mut view = section.payload;
    let count = view
        .counted(u64::from(section.discriminator), prefix::LEN + 28)
        .ok_or_else(|| {
            CodecError::malformed("long metadata reference count exceeds the payload")
        })?;
    if section.discriminator > super::MAX_METADATA_SECTION_ENTRIES {
        return Err(CodecError::NotImplemented(
            "long metadata reference count exceeds the metadata entry limit".into(),
        ));
    }
    let mut entries = Vec::new();
    for _ in 0..count.get() {
        let identifiers = [
            reader::array::<16>(&mut view, "reference identifier")?.into(),
            reader::array::<16>(&mut view, "reference identifier")?.into(),
            reader::array::<16>(&mut view, "reference identifier")?.into(),
        ];
        entries.push(Entry {
            identifiers,
            path: reader::counted_utf16_text(
                ctx,
                &mut view,
                "reference text",
                "retain long metadata reference text",
            )?,
            state: reader::u32_array(&mut view, "reference state")?,
            name: reader::counted_utf16_text(
                ctx,
                &mut view,
                "reference text",
                "retain long metadata reference text",
            )?,
            values: reader::u32_array(&mut view, "reference values")?,
        });
    }
    if !view.is_empty() {
        return Err(CodecError::malformed(
            "long metadata reference table has trailing bytes",
        ));
    }
    Ok(entries)
}

#[cfg(test)]
mod tests;
