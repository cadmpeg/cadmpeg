// SPDX-License-Identifier: Apache-2.0

use cadmpeg_container::property_set::value::{StoredText, Value};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, View};

use crate::container::InventorContainer;
use crate::decode::Decoded;
use crate::decode::{decode_container, known_property_set_fmtid};
use crate::property_set::{
    Property, PropertySection, PropertySetDescriptor, PropertySetState, PropertySetStream,
    PropertyValue,
};
use crate::test_support::test_fixtures::primary_envelope_fixture;

fn decode_with_property_section(
    path: &str,
    version: u16,
    clsid: [u8; 16],
    section: PropertySection<'_>,
) -> Decoded {
    let bytes = primary_envelope_fixture();
    let arena = DecodeArena::new();
    let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service())
        .expect("fixture context");
    let mut container = InventorContainer::open(&ctx, root).expect("fixture container");
    container.property_sets.push(PropertySetDescriptor {
        stream: container.rse.segments[0].pair.metadata,
        path: path.into(),
        state: PropertySetState::Parsed(PropertySetStream {
            version,
            system_identifier: 0,
            clsid,
            sections: vec![Some(section)],
        }),
    });
    decode_container(
        &ctx,
        cadmpeg_ir::codec::Codec::native_token(&crate::InventorCodec),
        root,
        &container,
    )
    .expect("property projection")
}

#[test]
fn a_title_with_a_control_character_is_an_attribute_without_it_and_a_loss() {
    let decoded = decode_with_property_section(
        "\u{5}summary",
        0,
        [0; 16],
        PropertySection {
            fmtid: known_property_set_fmtid("Inventor Summary Information").expect("summary fmtid"),
            code_page: Some(1200),
            offsets_ordered: true,
            code_page_assumed: false,
            dictionary_entries: 0,
            properties: vec![Property {
                id: 2,
                name: None,
                value: PropertyValue::Typed {
                    type_code: 31,
                    value: Value::Text(StoredText {
                        view: View::over_retained(b"A\0\x01\0B\0\0\0"),
                        code_page: 1200,
                    }),
                },
                scalar: Some("A\u{1}B".into()),
                raw: View::over_retained(b"raw"),
            }],
        },
    );
    let source = decoded.ir.source.as_ref().expect("source metadata");
    assert_eq!(
        source.attributes.get("title").map(String::as_str),
        Some("AB")
    );
    assert!(decoded
        .body
        .losses
        .iter()
        .any(|loss| loss.code == crate::loss::InventorLossCode::HeaderControlsOmitted.kind()));
}

#[test]
fn preview_with_unknown_image_type_reports_loss() {
    let bytes = primary_envelope_fixture();
    let arena = DecodeArena::new();
    let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service())
        .expect("fixture context");
    let mut container = InventorContainer::open(&ctx, root).expect("fixture container");
    let raw_preview = b"\xd7\xcd\xc6\x9a\0\0\0\0"; // WMF magic
    container.property_sets.push(PropertySetDescriptor {
        stream: container.rse.segments[0].pair.metadata,
        path: "\u{5}SummaryInformation".into(),
        state: PropertySetState::Parsed(PropertySetStream {
            version: 0,
            system_identifier: 0,
            clsid: [0; 16],
            sections: vec![Some(PropertySection {
                fmtid: cadmpeg_container::property_set::SUMMARY_INFORMATION,
                code_page: Some(1200),
                offsets_ordered: true,
                code_page_assumed: false,
                dictionary_entries: 0,
                properties: vec![Property {
                    id: 17,
                    name: None,
                    value: PropertyValue::Typed {
                        type_code: 0x0041,
                        value: Value::Binary(View::over_retained(raw_preview)),
                    },
                    scalar: None,
                    raw: View::over_retained(raw_preview),
                }],
            })],
        }),
    });
    let decoded = decode_container(
        &ctx,
        cadmpeg_ir::codec::Codec::native_token(&crate::InventorCodec),
        root,
        &container,
    )
    .expect("preview decode");
    assert!(decoded.ir.model.assets.is_empty());
    assert!(
        decoded.body.losses.iter().any(|loss| loss.code
            == crate::loss::InventorLossCode::MetadataPropertyUnmapped.kind()
            || loss.message.contains("preview")
            || loss.message.contains("thumbnail")),
        "expected a loss for dropped preview, got: {:#?}",
        decoded.body.losses
    );
}

#[test]
fn conflicting_model_information_unit_codes_keep_the_first_and_report_loss() {
    let model_info =
        known_property_set_fmtid("_Private Model Information").expect("model information fmtid");
    let unit_section = |code: i64| PropertySection {
        fmtid: model_info,
        code_page: Some(1200),
        offsets_ordered: true,
        code_page_assumed: false,
        dictionary_entries: 0,
        properties: vec![Property {
            id: 8,
            name: None,
            value: PropertyValue::Typed {
                type_code: 3,
                value: Value::Signed(code),
            },
            scalar: Some(code.to_string()),
            raw: View::over_retained(b"raw"),
        }],
    };
    let bytes = primary_envelope_fixture();
    let arena = DecodeArena::new();
    let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service())
        .expect("fixture context");
    let mut container = InventorContainer::open(&ctx, root).expect("fixture container");
    container.property_sets.push(PropertySetDescriptor {
        stream: container.rse.segments[0].pair.metadata,
        path: "\u{5}summary".into(),
        state: PropertySetState::Parsed(PropertySetStream {
            version: 0,
            system_identifier: 0,
            clsid: [0; 16],
            sections: vec![Some(unit_section(11269)), Some(unit_section(11272))],
        }),
    });
    let decoded = decode_container(
        &ctx,
        cadmpeg_ir::codec::Codec::native_token(&crate::InventorCodec),
        root,
        &container,
    )
    .expect("unit conflict decode");
    assert!(
        decoded.body.losses.iter().any(|loss| loss.code
            == crate::loss::InventorLossCode::ParameterDisplayUnitConflict.kind()
            && loss.message.contains("kept the first")),
        "expected ParameterDisplayUnitConflict loss keeping first code, got: {:#?}",
        decoded.body.losses
    );
}

#[test]
fn unresolved_default_style_reports_loss_without_protein_package() {
    let bytes = crate::test_support::test_fixtures::primary_envelope_fixture_with_design(
        &crate::test_support::test_fixtures::acis_sphere_kernel_stream(21_800),
        &[(
            [
                0xcd, 0xec, 0xfb, 0x11, 0xd1, 0x11, 0x6b, 0x25, 0x00, 0x08, 0xeb, 0xbb, 0x21, 0xed,
                0xdc, 0x09,
            ],
            {
                let mut default_bytes = Vec::new();
                default_bytes.extend(0_u32.to_le_bytes());
                default_bytes.extend(1_u16.to_le_bytes());
                for reference in 8_u32..=16 {
                    default_bytes.extend((reference | 0x8000_0000).to_le_bytes());
                }
                default_bytes.push(0);
                default_bytes.extend(0x8000_0011_u32.to_le_bytes());
                default_bytes.extend([0; 8]);
                default_bytes
            },
        )],
    );
    let arena = DecodeArena::new();
    let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service())
        .expect("fixture context");
    let mut container = InventorContainer::open(&ctx, root).expect("fixture container");
    assert!(matches!(
        container.protein,
        crate::protein::ProteinState::Absent
    ));
    let segment = container
        .rse
        .segments
        .iter_mut()
        .find(|segment| segment.kind == crate::rse::SegmentKind::PmDc)
        .expect("design segment");
    segment.kind = crate::rse::SegmentKind::PmApp;
    if let Some(join) = segment.registry.as_mut() {
        join.version_major = 26;
    }
    let decoded = decode_container(
        &ctx,
        cadmpeg_ir::codec::Codec::native_token(&crate::InventorCodec),
        root,
        &container,
    )
    .expect("default style decode");
    assert!(
        decoded
            .body
            .losses
            .iter()
            .any(|loss| loss.code
                == crate::loss::InventorLossCode::AppearanceDefaultUnresolved.kind()),
        "expected AppearanceDefaultUnresolved loss, got: {:#?}",
        decoded.body.losses
    );
}

fn work_plane_v18_bytes() -> Vec<u8> {
    let mut bytes = Vec::new();
    // content_header v18: u32 value, u16 id, u32 next, u32 flags, u32 context, u32 source_index
    bytes.extend(0_u32.to_le_bytes());
    bytes.extend(1_u16.to_le_bytes());
    bytes.extend(0_u32.to_le_bytes());
    bytes.extend(0_u32.to_le_bytes());
    bytes.extend(0_u32.to_le_bytes());
    bytes.extend(1_u32.to_le_bytes());
    // entity_flags + 2 entity_values + trailing value
    for _ in 0..4 {
        bytes.extend(0_u32.to_le_bytes());
    }
    // origin, u_axis, v_axis
    for value in [0.0_f64, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0] {
        bytes.extend(value.to_le_bytes());
    }
    bytes
}

fn spatial_sketch_v18_bytes() -> Vec<u8> {
    let mut bytes = Vec::new();
    // state_content_header v18: u32 value, u16 id, u32 next, u32 flags, u32 context, u32 source_index
    bytes.extend(0_u32.to_le_bytes());
    bytes.extend(1_u16.to_le_bytes());
    bytes.extend(0_u32.to_le_bytes());
    bytes.extend(0_u32.to_le_bytes());
    bytes.extend(0_u32.to_le_bytes());
    bytes.extend(1_u32.to_le_bytes());
    // state, count_value
    bytes.extend(0_u32.to_le_bytes());
    bytes.extend(0_u32.to_le_bytes());
    // empty reference list (marker 8)
    crate::test_support::reference_list::push_list(&mut bytes, 8, &[], &[]);
    // values: [u32; 2] (check exact size if needed)
    for _ in 0..2 {
        bytes.extend(0_u32.to_le_bytes());
    }
    // lower, upper: [f64; 3] each
    for _ in 0..6 {
        bytes.extend(0.0_f64.to_le_bytes());
    }
    bytes
}

#[test]
fn assembly_work_geometry_with_two_roots_or_unlabelled_root_reports_loss() {
    for records in [
        vec![
            (crate::design::ASSEMBLY_ROOT_TYPE, Vec::new()),
            (crate::design::ASSEMBLY_ROOT_TYPE, Vec::new()),
            (crate::feature::WORK_PLANE_TYPE, work_plane_v18_bytes()),
        ],
        vec![
            (crate::design::ASSEMBLY_ROOT_TYPE, Vec::new()),
            (crate::feature::WORK_PLANE_TYPE, work_plane_v18_bytes()),
        ],
    ] {
        let bytes =
            crate::test_support::test_fixtures::primary_envelope_fixture_with_amdc_design_version(
                &crate::test_support::test_fixtures::acis_sphere_kernel_stream(21_800),
                &records,
                18,
            );
        let arena = DecodeArena::new();
        let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service())
            .expect("fixture context");
        let container = InventorContainer::open(&ctx, root).expect("fixture container");
        let decoded = decode_container(
            &ctx,
            cadmpeg_ir::codec::Codec::native_token(&crate::InventorCodec),
            root,
            &container,
        )
        .expect("assembly work geometry decode");
        assert!(
            decoded.body.losses.iter().any(|loss| loss.code
                == crate::loss::InventorLossCode::DesignRecordsNotStated.kind()
                || loss.code == crate::loss::InventorLossCode::FeatureLabelUnusable.kind()),
            "expected a loss for dropped assembly work geometry, got: {:#?}",
            decoded.body.losses
        );
    }
}

#[test]
fn assembly_spatial_sketch_is_projected_or_reports_loss() {
    let records = vec![(crate::sketch::spatial::TYPE, spatial_sketch_v18_bytes())];
    let bytes =
        crate::test_support::test_fixtures::primary_envelope_fixture_with_amdc_design_version(
            &crate::test_support::test_fixtures::acis_sphere_kernel_stream(21_800),
            &records,
            18,
        );
    let arena = DecodeArena::new();
    let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service())
        .expect("fixture context");
    let container = InventorContainer::open(&ctx, root).expect("fixture container");
    let decoded = decode_container(
        &ctx,
        cadmpeg_ir::codec::Codec::native_token(&crate::InventorCodec),
        root,
        &container,
    )
    .expect("assembly spatial sketch decode");
    let projected = !decoded.ir.design.spatial_sketches.is_empty();
    let reported = decoded
        .body
        .losses
        .iter()
        .any(|loss| loss.code == crate::loss::InventorLossCode::DesignRecordsNotStated.kind());
    assert!(
        projected || reported,
        "assembly 3D sketch was silently dropped; losses: {:#?}",
        decoded.body.losses
    );
}
