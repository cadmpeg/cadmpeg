// SPDX-License-Identifier: Apache-2.0

use crate::design::test_support::with_test_decode_context;
use cadmpeg_f3d_native::records::decal::DesignRecordHeader;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::recipes::ConstructionRecipe;

fn parse_edge_operand(
    bytes: &[u8],
    records: &crate::metastream::IndexedRecordOffsets,
    scope: &DesignParameterScope,
    ordinal: u32,
    header: &DesignRecordHeader,
    recipes: &[ConstructionRecipe],
    terminal_group_limit: Option<u64>,
) -> Option<cadmpeg_f3d_native::records::topology::edge_identity::DesignEdgeOperand> {
    with_test_decode_context(|ctx| {
        crate::design::decode::operands::recipe_operands::parse_edge_operand(
            ctx,
            bytes,
            records,
            scope,
            (ordinal, header),
            recipes,
            (terminal_group_limit, terminal_group_limit.is_some()),
        )
        .map(|result| result.expect("recipe allocation admitted"))
    })
}

fn parse_face_operand(
    bytes: &[u8],
    records: &crate::metastream::IndexedRecordOffsets,
    scope: &DesignParameterScope,
    (ordinal, group_ownership): (u32, Option<(u32, u32)>),
    next_byte_offset: Option<u64>,
    header: &DesignRecordHeader,
    recipes: &[ConstructionRecipe],
) -> Option<cadmpeg_f3d_native::records::topology::face::DesignFaceOperand> {
    with_test_decode_context(|ctx| {
        crate::design::decode::operands::face_operand_frames::parse_face_operand(
            ctx,
            bytes,
            records,
            crate::design::decode::operands::face_operand_frames::FaceOperandFrame {
                registered_frame: None,
                scope,
                scope_reference_ordinal: ordinal,
                group_ownership,
                next_byte_offset,
                header,
            },
            recipes,
        )
        .map(|result| result.expect("recipe allocation admitted"))
    })
}

fn parse_vertex_recipe(
    bytes: &[u8],
    records: &crate::metastream::IndexedRecordOffsets,
    stream: &str,
    header: &DesignRecordHeader,
    recipes: &[ConstructionRecipe],
) -> Option<cadmpeg_f3d_native::records::feature::work_geometry::DesignVertexRecipe> {
    crate::design::decode::operands::recipe_operands::parse_vertex_recipe(
        bytes, records, stream, header, recipes,
    )
    .map(Result::unwrap)
}

#[test]
fn surface_patch_long_field_rejected_before_copy() {
    let mut program = vec![0; 7];
    program.extend_from_slice(&[2, 1, 2, 3, -1]);
    assert!(
        crate::design::decode::operands::recipe_structure::surface_patch_recipe_structure(
            &program, 4
        )
        .is_none()
    );
}

mod group_records;
mod nested_records;

mod face_prefix;
