// SPDX-License-Identifier: Apache-2.0

use crate::test_support::{indexed_header, push_reference_u64};
use cadmpeg_f3d_native::records::feature::assembly::{
    DesignAssemblyAlignment, DesignAssemblyAlignmentForm, DesignAssemblyOperandFrame,
};
use cadmpeg_f3d_native::records::feature::assembly_features::{
    DesignComponentInsertConstruction, DesignComponentInsertMatrix,
};
use cadmpeg_f3d_native::records::feature::scope::{
    DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut,
};
use cadmpeg_f3d_native::records::identity::Located;
use cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix;

fn append_axial_test_utf16(bytes: &mut Vec<u8>, value: &str) {
    bytes.extend_from_slice(
        &(u32::try_from(value.encode_utf16().count()).expect("fixture value fits u32"))
            .to_le_bytes(),
    );
    bytes.extend(value.encode_utf16().flat_map(u16::to_le_bytes));
}

fn write_axial_test_reference(bytes: &mut [u8], at: usize, target: u64) {
    bytes[at] = 1;
    bytes[at + 1..at + 9].copy_from_slice(&target.to_le_bytes());
    bytes[at + 9..at + 11].fill(0);
}

fn append_axial_test_selector(
    bytes: &mut Vec<u8>,
    axis_record_index: u32,
    occurrence_reference: u64,
    external_object_reference: u64,
    role: &str,
    versioned: bool,
) -> u32 {
    const ASSET: &str = "11111111-1111-1111-1111-111111111111";
    const CONTEXT: &str = "22222222-2222-2222-2222-222222222222";
    const PROPERTY: &str = "33333333-3333-3333-3333-333333333333";

    indexed_header(bytes, *b"316", axis_record_index);
    indexed_header(bytes, *b"261", axis_record_index);
    let selector_record_index = axis_record_index + 3;
    indexed_header(bytes, *b"277", selector_record_index);
    bytes.extend_from_slice(&[0; 11]);
    push_reference_u64(bytes, u64::from(selector_record_index + 3));
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    append_axial_test_utf16(bytes, ASSET);
    append_axial_test_utf16(bytes, CONTEXT);
    for value in [2_u32, 0, 1] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    push_reference_u64(bytes, occurrence_reference);
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    bytes.push(1);
    bytes.extend_from_slice(&external_object_reference.to_le_bytes());
    bytes.push(1);
    bytes.extend_from_slice(&7_u32.to_le_bytes());
    append_axial_test_utf16(bytes, ASSET);
    bytes.push(0);
    append_axial_test_utf16(bytes, "component-link");
    bytes.push(u8::from(versioned));
    if versioned {
        append_axial_test_utf16(bytes, PROPERTY);
        append_axial_test_utf16(bytes, "urn:test:version:2");
    }
    indexed_header(bytes, *b"261", selector_record_index);
    indexed_header(bytes, *b"298", selector_record_index + 5);
    bytes.extend_from_slice(&[0; 10]);
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    append_axial_test_utf16(bytes, role);
    selector_record_index
}

fn append_axial_test_component_operand(
    bytes: &mut Vec<u8>,
    construction_record_index: u32,
    axis_record_indices: [u32; 2],
    transform: [[f64; 4]; 4],
    external_object_reference: u64,
    role: &str,
    versioned: bool,
) -> Vec<u32> {
    let first_selector = append_axial_test_selector(
        bytes,
        axis_record_indices[0],
        10_001,
        external_object_reference,
        role,
        versioned,
    );
    let second_selector = append_axial_test_selector(
        bytes,
        axis_record_indices[1],
        10_002,
        external_object_reference,
        role,
        versioned,
    );
    let construction_at = bytes.len();
    indexed_header(bytes, *b"305", construction_record_index);
    bytes.resize(construction_at + 380, 0);
    for (ordinal, value) in transform.into_iter().flatten().enumerate() {
        let at = construction_at + 48 + ordinal * 8;
        bytes[at..at + 8].copy_from_slice(&value.to_le_bytes());
    }
    write_axial_test_reference(
        bytes,
        construction_at + 192,
        u64::from(axis_record_indices[0]),
    );
    write_axial_test_reference(
        bytes,
        construction_at + 208,
        u64::from(axis_record_indices[1]),
    );
    indexed_header(bytes, *b"261", construction_record_index);
    vec![
        axis_record_indices[0],
        first_selector,
        axis_record_indices[1],
        second_selector,
        construction_record_index,
    ]
}

fn axial_test_alignment(transforms: [[[f64; 4]; 4]; 2]) -> DesignAssemblyAlignment {
    DesignAssemblyAlignment::try_new(
        0.0,
        [0.0; 3],
        vec![
            Located {
                value: 90,
                offset: 1,
            },
            Located {
                value: 91,
                offset: 2,
            },
        ],
        Some(DesignAssemblyAlignmentForm::Frames {
            frames: [
                DesignAssemblyOperandFrame {
                    reference_record_index: 70,
                    reference_offset: 1,
                    transform: transforms[0].try_into().unwrap(),
                    transform_offset: 2,
                },
                DesignAssemblyOperandFrame {
                    reference_record_index: 80,
                    reference_offset: 3,
                    transform: transforms[1].try_into().unwrap(),
                    transform_offset: 4,
                },
            ],
        }),
    )
    .unwrap()
}

fn axial_test_component_scope(record_index: u32, role: &str) -> DesignParameterScope {
    let mut scope = DesignParameterScope::try_empty(
        &format!("f3d:Design/BulkStream.dat:component-insert#{record_index}"),
        DesignFeatureKind::ComponentInsert,
        record_index,
    )
    .unwrap();
    if let DesignScopePayloadMut::ComponentInsert(slot) = scope.payload_mut() {
        slot.construction = Some(DesignComponentInsertConstruction {
            relation_record_index: record_index + 1,
            carrier_record_index: record_index + 2,
            occurrence_identity: None,
            neutron_role: role.into(),
            neutron_role_offset: 0,
            occurrence_key: None,
            carrier_moved: false,
            key_yields: false,
            placement: Some(DesignComponentInsertMatrix {
                scope: Located {
                    value: SketchPlacementMatrix::IDENTITY,
                    offset: 0,
                },
                carrier_offset: Some(0),
            }),
        });
    }
    scope
}

mod axial;
