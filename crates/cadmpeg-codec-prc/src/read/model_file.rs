// SPDX-License-Identifier: Apache-2.0
//! ISO 14739-1 `ModelFileData` (`301`) bitstream reader.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::common::expect_tag;
use crate::bits::schema::SchemaEntry;
use crate::bits::schema::SchemaTable;
use crate::bits::{BitError, BitReader};
use crate::model::common::prc_type;
use crate::model::tree::{ModelFileData, ProductOccurrenceRef};

use super::common::{read_content_prc_base, read_uuid, ReadCtx};

/// Reads the leading schema table and complete `PRC_TYPE_ASM_ModelFile` (`301`)
/// section, including one `file_structure_index_in_model_file` entry per file
/// structure declared in the global header.
pub(crate) fn read_model_file(
    reader: &mut BitReader<'_>,
    ctx: &mut ReadCtx<'_, '_>,
    file_structure_count: usize,
) -> Result<(Vec<SchemaEntry>, ModelFileData), BitError> {
    let (entries, table) = SchemaTable::read(reader)?;
    *ctx.schema = table;
    expect_tag(reader, prc_type::ASM_MODEL_FILE)?;
    let base = read_content_prc_base(reader, ctx)?;
    let units_from_cad_file = reader.read_bool()?;
    let units_in_mm = reader.read_double()?;

    let root_count = reader.read_length(5)?;
    let mut root_product_occurrences = ctx.alloc_vec(root_count, "PRC root occurrence ref")?;
    for _ in 0..root_count {
        let file_structure_uuid = read_uuid(reader)?;
        let root_index = reader.read_u32()?;
        let is_active = reader.read_bool()?;
        root_product_occurrences.push(ProductOccurrenceRef {
            file_structure_uuid,
            root_index,
            is_active,
        });
    }

    let mut file_structure_indices_in_model_file =
        ctx.alloc_vec(file_structure_count, "PRC file structure model index")?;
    for _ in 0..file_structure_count {
        file_structure_indices_in_model_file.push(reader.read_u32()?);
    }

    ctx.eval_schema(reader, prc_type::ASM_MODEL_FILE)?;
    let user_data_bits = reader.read_user_data()?;

    Ok((
        entries,
        ModelFileData {
            base,
            units_from_cad_file,
            units_in_mm,
            root_product_occurrences,
            file_structure_indices_in_model_file,
            user_data_bits,
        },
    ))
}
