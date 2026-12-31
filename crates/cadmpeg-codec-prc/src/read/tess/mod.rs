// SPDX-License-Identifier: Apache-2.0
//! Readers for ISO 14739-1 `FileStructureTessellation` (`305`) sections and
//! all tessellation entity subtypes (`172`, `173`, `174`, `175`, `176`).
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

pub(crate) mod arrays;
pub(crate) mod compressed;
pub(crate) mod markup;
pub(crate) mod plain;
#[cfg(test)]
mod tests;
pub(crate) mod wire;

use crate::bits::{BitError, BitReader};
use crate::model::common::prc_type;
use crate::model::tess::{FileStructureTessellation, TessItem, UnreadEntries};
use crate::read::common::expect_tag;
use crate::read::common::{read_content_prc_base, ReadCtx};

pub(crate) use compressed::{decode_compressed_tess, filled_vec, MISSING_UV_INDEX};
pub(crate) use plain::{
    compute_face_starts, parse_face_primitives, FacePrimitiveShape, FACE_WIRE_IS_CLOSING,
    FACE_WIRE_IS_NOT_DRAWN,
};
pub(crate) use wire::decode_wire_polylines;

/// Reads one `PRC_TYPE_ASM_FileStructureTessellation` (`305`) section.
///
/// An entry that fails stops the section: entries carry no length, so the next
/// one cannot be located. The entries before it are kept and the rest are
/// counted in [`FileStructureTessellation::unread`].
pub(crate) fn read_file_structure_tessellation(
    reader: &mut BitReader<'_>,
    ctx: &mut ReadCtx<'_, '_>,
) -> Result<FileStructureTessellation, BitError> {
    expect_tag(reader, prc_type::ASM_FILE_STRUCTURE_TESSELLATION)?;
    let base = read_content_prc_base(reader, ctx)?;
    let count = reader.read_length(1)?;
    let mut items = ctx.alloc_vec(count, "PRC tessellation items")?;

    for idx in 0..count {
        match read_tess_item(reader, ctx) {
            Ok(item) => items.push(item),
            Err(err @ BitError::Limit(_)) => return Err(err),
            Err(err) => {
                return Ok(FileStructureTessellation {
                    base,
                    items,
                    user_data_bits: 0,
                    unread: Some(UnreadEntries {
                        count: count.checked_sub(idx).map_or(0, |v| v),
                        error: err.to_string(),
                    }),
                });
            }
        }
    }

    let user_data_bits = reader.read_u32()?;
    if user_data_bits > 0 {
        let count_usize = usize::try_from(user_data_bits)
            .map_err(|_| BitError::invalid(reader.bit_pos(), "user_data_bits overflows usize"))?;
        reader.skip(count_usize)?;
    }
    ctx.eval_schema(reader, prc_type::ASM_FILE_STRUCTURE_TESSELLATION)?;

    Ok(FileStructureTessellation {
        base,
        items,
        user_data_bits,
        unread: None,
    })
}

/// Peeks the next entity type tag and dispatches to the matching tessellation reader.
pub(crate) fn read_tess_item(
    reader: &mut BitReader<'_>,
    ctx: &mut ReadCtx<'_, '_>,
) -> Result<TessItem, BitError> {
    let saved = reader.bit_pos();
    let tag = reader.read_u32()?;
    reader.seek(saved)?;
    match tag {
        prc_type::TESS_3D => Ok(TessItem::Solid(plain::read_tess_3d(reader, ctx)?)),
        prc_type::TESS_3D_COMPRESSED => Ok(TessItem::SolidCompressed(Box::new(
            compressed::read_tess_3d_compressed(reader, ctx)?,
        ))),
        prc_type::TESS_3D_WIRE => Ok(TessItem::Wire(wire::read_tess_3d_wire(reader, ctx)?)),
        prc_type::TESS_MARKUP => Ok(TessItem::Markup(markup::read_tess_markup(reader, ctx)?)),
        other => Err(BitError::invalid(
            saved,
            format!("unexpected tessellation entity type {other}"),
        )),
    }
}
