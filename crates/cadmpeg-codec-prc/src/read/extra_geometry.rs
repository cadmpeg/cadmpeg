// SPDX-License-Identifier: Apache-2.0
//! ISO 14739-1 `FileStructureExtraGeometry` (`307`) bitstream reader.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::common::expect_tag;
use crate::bits::{BitError, BitReader};
use crate::model::common::prc_type;
use crate::model::geom::{
    BodyInformation, ExtraGeometryEntry, FileStructureExtraGeometry, GraphicsInformation,
};

use super::common::{read_content_prc_base, read_graphics_content, ReadCtx};

/// Reads a complete `PRC_TYPE_ASM_FileStructureExtraGeometry` (`307`) section.
pub(crate) fn read_extra_geometry(
    reader: &mut BitReader<'_>,
    ctx: &mut ReadCtx<'_, '_>,
) -> Result<FileStructureExtraGeometry, BitError> {
    expect_tag(reader, prc_type::ASM_FILE_STRUCTURE_EXTRA_GEOMETRY)?;
    let base = read_content_prc_base(reader, ctx)?;
    let entry_count = reader.read_length(1)?;
    let mut entries = ctx.alloc_vec(entry_count, "PRC extra geometry entry")?;
    for _ in 0..entry_count {
        let body_count = reader.read_length(1)?;
        let mut bodies = ctx.alloc_vec(body_count, "PRC extra geometry body")?;
        for _ in 0..body_count {
            let body_serial_type = reader.read_u32()?;
            let tolerance = if matches!(
                body_serial_type,
                prc_type::TOPO_SINGLE_WIRE_BODY_COMPRESS
                    | prc_type::TOPO_BREP_DATA_COMPRESS
                    | prc_type::TESS_3D_COMPRESSED
            ) {
                Some(reader.read_double()?)
            } else {
                None
            };
            bodies.push(BodyInformation {
                body_serial_type,
                tolerance,
            });
        }
        let treat_count = reader.read_length(1)?;
        let mut context_graphics = ctx.alloc_vec(treat_count, "PRC context graphics")?;
        for _ in 0..treat_count {
            let element_type = reader.read_u32()?;
            let elem_count = reader.read_length(1)?;
            let mut elements = ctx.alloc_vec(elem_count, "PRC element graphics")?;
            for _ in 0..elem_count {
                let g = if reader.read_bool()? {
                    Some(read_graphics_content(reader, ctx)?)
                } else {
                    None
                };
                elements.push(g);
            }
            context_graphics.push(GraphicsInformation {
                element_type,
                elements,
            });
        }
        entries.push(ExtraGeometryEntry {
            bodies,
            context_graphics,
        });
    }
    ctx.eval_schema(reader, prc_type::ASM_FILE_STRUCTURE_EXTRA_GEOMETRY)?;
    let user_data_bits = reader.read_user_data()?;
    Ok(FileStructureExtraGeometry {
        base,
        entries,
        user_data_bits,
    })
}
