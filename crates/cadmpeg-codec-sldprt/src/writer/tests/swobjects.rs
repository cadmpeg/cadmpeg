// SPDX-License-Identifier: Apache-2.0
//! Semantic writer tests.

use cadmpeg_test_support::EditableDecodeResult;

use cadmpeg_ir::codec::write::target::TargetRequest;
use cadmpeg_ir::codec::write::EncodeInput;
use std::io::Cursor;

use cadmpeg_ir::codec::write::Encoder;
use cadmpeg_ir::codec::{Codec, DecodeOptions};

use crate::test_support::appearance::material_payload;
use crate::test_support::appearance::sldprt_with_body_and_material;
use crate::test_support::container::make_block;
use crate::test_support::container::sldprt_with_body;
use crate::test_support::parasolid::triangle_body;
use crate::writer::{Held, Unwritten, UnwrittenAttributes};
use crate::SldprtCodec;

#[test]
fn semantic_writer_replays_unchanged_swobjects_payload() {
    let mut payload = material_payload("Steel", [32, 64, 128]);
    payload.extend([0xde, 0xad, 0xbe, 0xef]);
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(0x40, "SWObjects", &payload));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let mut decoded = EditableDecodeResult::from(decoded);
    decoded.source_fidelity_mut().content_digest = None;

    let mut encoded = Vec::new();
    let path = crate::test_support::plan_fixture_write_with_native_envelope(
        decoded.ir(),
        decoded.source_fidelity(),
        &mut encoded,
    )
    .unwrap();
    assert!(matches!(
        path,
        cadmpeg_ir::report::export::WritePath::Patched { .. }
    ));
    let regenerated = EditableDecodeResult::from(
        SldprtCodec
            .decode(&mut Cursor::new(encoded), &DecodeOptions::default())
            .unwrap(),
    );
    let retained = regenerated
        .source_fidelity()
        .retained_records()
        .values()
        .find(|record| record.stream() == "SWObjects")
        .unwrap();
    assert_eq!(retained.data(), Some(payload.as_slice()));
}

#[test]
fn semantic_writer_keeps_retained_materials_and_drops_their_edit() {
    let source = sldprt_with_body_and_material(&triangle_body(), "Steel", [32, 64, 128]);
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source.clone()), &DecodeOptions::default())
        .unwrap();
    let mut decoded = EditableDecodeResult::from(decoded);
    decoded.ir_mut().model.appearances[0].base_color =
        Some(cadmpeg_ir::topology::Color::new(1.0, 0.0, 0.0, 1.0).expect("valid color"));
    let appearance = decoded.ir().model.appearances[0].id.as_str().to_owned();

    let (written, losses) = crate::test_support::write_with_unwritten_attributes(
        decoded.ir(),
        decoded.source_fidelity(),
    )
    .unwrap();
    assert!(
        losses.dropped.iter().any(|message| {
            message.contains("keeps the retained SWObjects materials")
                && message.contains(&appearance)
        }),
        "{losses:?}"
    );
    let members = |bytes: &[u8]| {
        crate::test_support::container::scan(bytes)
            .blocks
            .into_iter()
            .find(|block| block.section.name() == Some("SWObjects"))
            .unwrap()
            .payload
    };
    assert_eq!(members(&written), members(&source));
}

/// A material record the write skips is named when it keeps the retained
/// `SWObjects` materials; a record the retained materials hold is not.
#[test]
fn a_material_skipped_beside_retained_swobjects_is_named() {
    let source = sldprt_with_body_and_material(&triangle_body(), "Steel", [32, 64, 128]);
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source.clone()), &DecodeOptions::default())
        .unwrap();
    let mut decoded = EditableDecodeResult::from(decoded);
    let steel = decoded.ir().model.appearances[0].id.as_str().to_owned();
    let plain = "synthetic:test:appearance#plain";
    decoded
        .ir_mut()
        .model
        .appearances
        .push(cadmpeg_ir::appearance::Appearance {
            id: cadmpeg_ir::ids::AppearanceId::mint(plain).unwrap(),
            name: Some("Plain".into()),
            asset_guid: None,
            library_id: None,
            visual_guid: None,
            physical_token: None,
            schema: Some("moVisualProperties_c".into()),
            category: None,
            base_color: None,
            properties: std::collections::BTreeMap::new(),
            textures: Vec::new(),
            native_ref: None,
        });

    let plan = SldprtCodec
        .plan(EncodeInput::new(
            decoded.ir(),
            Some(decoded.source_fidelity()),
        ))
        .unwrap();
    let mut written = Vec::new();
    let report = plan.write_to(&mut written).unwrap();
    let omitted = report
        .losses
        .iter()
        .filter(|loss| loss.code == crate::loss::SldprtLossCode::WriterMaterialsOmitted.kind())
        .map(|loss| loss.message.as_str())
        .collect::<Vec<_>>();
    assert_eq!(
        omitted,
        [format!(
            "1 appearance or body record(s) state no base colour, so the SLDPRT write writes no \
             material for them, and the retained SWObjects materials it keeps hold none: {plain}"
        )
        .as_str()],
        "{:?}",
        report.losses
    );
    let members = |bytes: &[u8]| {
        crate::test_support::container::scan(bytes)
            .blocks
            .into_iter()
            .find(|block| block.section.name() == Some("SWObjects"))
            .unwrap()
            .payload
    };
    assert_eq!(members(&written), members(&source));

    // Clearing the colour of the retained material is an edit the retained
    // records drop, named once as dropped and not as omitted.
    decoded.ir_mut().model.appearances[0].base_color = None;
    let report = SldprtCodec
        .plan(EncodeInput::new(
            decoded.ir(),
            Some(decoded.source_fidelity()),
        ))
        .unwrap()
        .write_to(&mut Vec::new())
        .unwrap();
    let names = |loss: &&cadmpeg_ir::report::loss::LossNote| loss.message.contains(&steel);
    assert!(
        report
            .losses
            .iter()
            .filter(names)
            .all(|loss| loss.code.local_code() == "edit.dropped"),
        "{:?}",
        report.losses
    );
    assert!(report.losses.iter().any(|loss| names(&loss)));
}

#[test]
fn encoder_writes_authored_with_retained_native_envelope_ir() {
    let mut ir = cadmpeg_ir::examples::unit_cube().expect("unit cube fixture is admitted");
    ir.geometry.bodies[0].name = None;
    ir.geometry
        .faces
        .iter_mut()
        .for_each(|face| face.name = None);
    ir.geometry
        .edges
        .iter_mut()
        .for_each(|edge| edge.set_param_range(None));

    let mut encoded = Vec::new();
    let report = crate::test_support::plan_fixture_with_native_envelope(
        EncodeInput::new(&ir, None),
        TargetRequest::Unnamed,
    )
    .and_then(|plan| plan.write_to(&mut encoded))
    .unwrap();
    // Geometry is authored in the explicit retained envelope.
    assert!(matches!(
        report.write_path(),
        cadmpeg_ir::report::export::WritePath::Patched { .. }
    ));
    let scan = crate::test_support::container::scan(&encoded);
    // The fixture's source image holds one token member, which the write
    // carries as stored.
    assert_eq!(scan.blocks.len(), 2);
    assert_eq!(scan.directory.len(), 2);
    let names: std::collections::BTreeSet<_> = scan
        .blocks
        .iter()
        .map(|block| block.section.name().unwrap())
        .collect();
    assert_eq!(
        names,
        std::collections::BTreeSet::from([
            "Contents/Config-0-Partition",
            "FixtureEnvelopeTokenSource",
        ])
    );
    let token = scan
        .blocks
        .iter()
        .find(|block| block.section.name() == Some("FixtureEnvelopeTokenSource"))
        .unwrap();
    assert_eq!(token.payload, b"authored envelope fixture");
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(encoded), &DecodeOptions::default())
        .unwrap();

    assert_eq!(decoded.ir().geometry.bodies.len(), 1);
    assert_eq!(decoded.ir().geometry.faces.len(), 6);
    assert_eq!(decoded.ir().geometry.edges.len(), 12);
    assert_eq!(decoded.ir().geometry.vertices.len(), 8);
}

#[test]
fn semantic_writer_emits_face_records_deterministically() {
    use cadmpeg_ir::topology::Color;

    let mut ir = cadmpeg_ir::examples::unit_cube().expect("unit cube fixture is admitted");
    ir.geometry.bodies[0].name = None;
    ir.geometry
        .faces
        .iter_mut()
        .for_each(|face| face.name = None);
    ir.geometry
        .edges
        .iter_mut()
        .for_each(|edge| edge.set_param_range(None));
    for (index, face) in ir.geometry.faces.iter_mut().enumerate() {
        face.color = Some(
            Color::new(
                f64::from(u16::try_from(index).expect("index fits u16")) / 10.0,
                f64::from(u16::try_from(index + 1).expect("index fits u16")) / 10.0,
                f64::from(u16::try_from(index + 2).expect("index fits u16")) / 10.0,
                1.0,
            )
            .expect("valid color"),
        );
    }

    let mut expected = None;
    for _ in 0..4 {
        let mut encoded = Vec::new();
        crate::test_support::plan_fixture_with_native_envelope(
            EncodeInput::new(&ir, None),
            TargetRequest::Unnamed,
        )
        .and_then(|plan| plan.write_to(&mut encoded))
        .unwrap();
        if let Some(expected) = &expected {
            assert_eq!(expected, &encoded);
        } else {
            expected = Some(encoded);
        }
    }
}

/// A finite millimetre length whose product with the length scale is not
/// finite has no source-unit value, so its record cannot hold it.
#[test]
fn the_metadata_projection_cannot_hold_a_length_that_overflows_in_source_units() {
    use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};

    let attribute = SourceAttribute {
        id: cadmpeg_ir::ids::AttributeId::mint("sldprt:metadata:default_reference_plane#0")
            .unwrap(),
        target: AttributeTarget::Document.into(),
        name: "default_reference_plane".into(),
        values: vec![
            Some(AttributeValue::vector([1.0e10, 2.0, 3.0]).unwrap()),
            Some(AttributeValue::vector([0.0, 0.0, 1.0, 1.0, 0.0, 0.0]).unwrap()),
        ],
        native_ref: None,
    };
    assert!(crate::writer::MetadataRecord::project(&attribute, 0.001, |_| Ok(())).is_ok());
    assert!(matches!(
        crate::writer::MetadataRecord::project(&attribute, 1.0e300, |_| Ok(())),
        Err(Unwritten::Unrepresentable)
    ));
}

/// The retained `SWObjects` section `payload` after the patch writer states
/// the document attribute `name` with `values` in the record at byte zero,
/// and what it did not write.
fn patched_retained_metadata(
    name: &str,
    values: Vec<cadmpeg_ir::attributes::AttributeValue>,
    payload: Vec<u8>,
) -> Result<(Vec<u8>, UnwrittenAttributes), cadmpeg_core::CodecError> {
    use cadmpeg_ir::attributes::{AttributeTarget, SourceAttribute};

    let id = format!("sldprt:metadata:{name}#0:0");
    let mut ir = cadmpeg_ir::CadIr::empty();
    ir.model.attributes.push(SourceAttribute {
        id: cadmpeg_ir::ids::AttributeId::mint(&id).unwrap(),
        target: AttributeTarget::Document.into(),
        name: name.into(),
        values: values.into_iter().map(Some).collect(),
        native_ref: None,
    });
    let mut annotations = cadmpeg_ir::annotations::Annotations::default();
    crate::annotations::note(
        &mut annotations,
        cadmpeg_ir::ids::Identity::new(id.as_str()).expect("identity grammar"),
        &cadmpeg_ir::stream_name!("SWObjects"),
        0,
        "metadata",
        cadmpeg_ir::Exactness::ByteExact,
    )?;
    let mut sections = vec![("SWObjects".to_owned(), payload)];
    let owners = crate::writer::metadata_owners::MetadataOwners {
        patchable: sections.clone(),
        ..Default::default()
    };
    let mut unwritten = UnwrittenAttributes::default();
    crate::writer::patch_retained_swobjects_metadata(
        &ir,
        &annotations,
        &owners,
        &mut sections,
        1.0,
        &mut unwritten,
    );
    Ok((sections.remove(0).1, unwritten))
}

/// The patch writer leaves `payload` as it was for `values` of `name`, and
/// records `expected`.
fn assert_unwritten(
    name: &str,
    values: Vec<cadmpeg_ir::attributes::AttributeValue>,
    payload: &[u8],
    expected: Unwritten,
) {
    let (patched, unwritten) = patched_retained_metadata(name, values, payload.to_vec()).unwrap();
    assert_eq!(patched, payload);
    assert_eq!(
        unwritten.reason(&format!("sldprt:metadata:{name}#0:0")),
        Some(expected)
    );
}

/// A unit name too long for its length byte, in a record whose token does
/// not match, is kept as stored, judged by its token first.
#[test]
fn a_retained_unit_name_is_judged_by_its_token_before_its_length() {
    assert_unwritten(
        "source_linear_unit_name",
        vec![cadmpeg_ir::attributes::AttributeValue::String(
            "u".repeat(200),
        )],
        b"moLengthUserUnitsXc\xff\xfe\xff\x02I\x00",
        Unwritten::RetainedMismatch,
    );
}

/// An empty unit name, in a record whose marker does not match, is kept as
/// stored, judged by its marker first.
#[test]
fn a_retained_unit_name_is_judged_by_its_marker_before_its_emptiness() {
    assert_unwritten(
        "source_linear_unit_name",
        vec![cadmpeg_ir::attributes::AttributeValue::String(String::new())],
        b"moLengthUserUnits_c\x00\x00\x00\x02I\x00",
        Unwritten::RetainedMismatch,
    );
}

/// A unit name too long for its length byte, in a record truncated before
/// that byte, is kept as stored, judged by its truncation first.
#[test]
fn a_retained_unit_name_is_judged_by_its_truncation_before_its_length() {
    assert_unwritten(
        "source_linear_unit_name",
        vec![cadmpeg_ir::attributes::AttributeValue::String(
            "u".repeat(200),
        )],
        b"moLengthUserUnits_c\xff\xfe\xff",
        Unwritten::RetainedMismatch,
    );
}

/// A part identity outside `u32`, in a record whose token does not match,
/// is kept as stored, judged by its token first.
#[test]
fn a_retained_part_record_is_judged_by_its_token_before_its_identity() {
    assert_unwritten(
        "part_record",
        vec![
            cadmpeg_ir::attributes::AttributeValue::Integer(-1),
            cadmpeg_ir::attributes::AttributeValue::Integer(1),
        ],
        &[b"moPartXc".as_slice(), &[0; 16]].concat(),
        Unwritten::RetainedMismatch,
    );
}

/// No serializer owns the manager fields: a retained edit keeps the stored
/// record and generation writes none.
#[test]
fn configuration_manager_metadata_is_neither_patched_nor_generated() {
    use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
    let values = vec![
        AttributeValue::Integer(1),
        AttributeValue::Integer(3),
        AttributeValue::Integer(0),
    ];
    assert_unwritten(
        "configuration_manager",
        values.clone(),
        &[b"moConfigurationMgr_c".as_slice(), &[0; 125]].concat(),
        Unwritten::NoSerializer,
    );
    let attribute = SourceAttribute {
        id: cadmpeg_ir::ids::AttributeId::mint("sldprt:metadata:configuration_manager#0:0")
            .unwrap(),
        target: AttributeTarget::Document.into(),
        name: "configuration_manager".into(),
        values: values.into_iter().map(Some).collect(),
        native_ref: None,
    };
    assert!(matches!(
        crate::writer::MetadataRecord::project(&attribute, 0.001, |_| {
            panic!("unsupported scalar roles cannot reach a retained-byte patch")
        }),
        Err(Unwritten::NoSerializer)
    ));
}

#[test]
fn retained_part_edits_require_root_ownership_and_preserve_scalar_form() {
    use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
    for (payload, offset, values) in [
        (
            b"unqlite\xa5class\xa8moPart_c\0\0\0\0\0\0\0\0\0\0\0\0".to_vec(),
            14,
            vec![AttributeValue::Integer(17), AttributeValue::Integer(19)],
        ),
        (
            [
                b"\xff\xff\x01\x00\x08\x00moPart_c".as_slice(),
                &7u32.to_le_bytes(),
                b"\xff\xff\x01\x00\x0a\x00moHeader_c",
            ]
            .concat(),
            6,
            vec![AttributeValue::Integer(17), AttributeValue::Integer(19)],
        ),
    ] {
        let mut ir = cadmpeg_ir::CadIr::empty();
        let id = "sldprt:metadata:part_record#0:6";
        ir.model.attributes.push(SourceAttribute {
            id: cadmpeg_ir::ids::AttributeId::mint(id).unwrap(),
            target: AttributeTarget::Document.into(),
            name: "part_record".into(),
            values: values.into_iter().map(Some).collect(),
            native_ref: None,
        });
        let mut annotations = cadmpeg_ir::annotations::Annotations::default();
        crate::annotations::note(
            &mut annotations,
            cadmpeg_ir::ids::Identity::new(id).expect("identity grammar"),
            &cadmpeg_ir::stream_name!("SWObjects"),
            offset,
            "moPart_c",
            cadmpeg_ir::Exactness::ByteExact,
        )
        .unwrap();
        let mut sections = vec![("SWObjects".to_owned(), payload.clone())];
        let owners = crate::writer::metadata_owners::MetadataOwners {
            patchable: sections.clone(),
            ..Default::default()
        };
        let mut unwritten = UnwrittenAttributes::default();
        crate::writer::patch_retained_swobjects_metadata(
            &ir,
            &annotations,
            &owners,
            &mut sections,
            1.0,
            &mut unwritten,
        );
        assert_eq!(unwritten.reason(id), Some(Unwritten::NoSerializer));
        assert_eq!(sections[0].1, payload);
    }
}

/// Without a retained root serializer no Part record is generated; beside a
/// retained section the retained record stands for it.
#[test]
fn generated_part_metadata_needs_a_retained_root_serializer() {
    use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
    let id = "sldprt:metadata:part_record#0:6";
    let mut ir = cadmpeg_ir::CadIr::empty();
    ir.model.attributes.push(SourceAttribute {
        id: cadmpeg_ir::ids::AttributeId::mint(id).unwrap(),
        target: AttributeTarget::Document.into(),
        name: "part_record".into(),
        values: vec![Some(AttributeValue::Integer(17))],
        native_ref: None,
    });
    let mut unwritten = UnwrittenAttributes::default();
    let (objects, units) =
        crate::writer::metadata_payloads(&ir, 1.0, false, &mut unwritten, &mut Vec::new());
    assert!(objects.is_empty());
    assert_eq!(units, None);
    assert_eq!(unwritten.reason(id), Some(Unwritten::NoSerializer));
    let mut retained = UnwrittenAttributes::default();
    assert!(
        crate::writer::metadata_payloads(&ir, 1.0, true, &mut retained, &mut Vec::new())
            .0
            .is_empty()
    );
    assert_eq!(retained.reason(id), None);
}

/// A generated metadata record that states no value at a position is not
/// written, and the others still are.
#[test]
fn generated_metadata_skips_a_record_with_a_null_value() {
    use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
    let attribute = |name: &str, values: Vec<Option<AttributeValue>>| SourceAttribute {
        id: cadmpeg_ir::ids::AttributeId::mint(format!("sldprt:metadata:{name}#0:0")).unwrap(),
        target: AttributeTarget::Document.into(),
        name: name.into(),
        values,
        native_ref: None,
    };
    let mut ir = cadmpeg_ir::CadIr::empty();
    ir.model
        .attributes
        .push(attribute("bounding_envelope", vec![None]));
    ir.model.attributes.push(attribute(
        "source_linear_unit_name",
        vec![Some(AttributeValue::String("mm".into()))],
    ));
    let mut unwritten = UnwrittenAttributes::default();
    let (objects, units) =
        crate::writer::metadata_payloads(&ir, 1.0, false, &mut unwritten, &mut Vec::new());
    assert_eq!(objects, b"moLengthUserUnits_c\xff\xfe\xff\x04m\x00m\x00");
    assert_eq!(units, None);
    assert_eq!(
        unwritten.reason("sldprt:metadata:bounding_envelope#0:0"),
        Some(Unwritten::NoValue)
    );
}

/// The generator writes every record it can hold and records each one it
/// cannot: a wrong-typed value, an unknown name, a record on a part element,
/// and the configuration manager, which it has no serializer for.
#[test]
fn generated_metadata_skips_each_record_it_cannot_hold() {
    use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
    let attribute = |name: &str, offset: u32, values: Vec<AttributeValue>| SourceAttribute {
        id: cadmpeg_ir::ids::AttributeId::mint(format!("sldprt:metadata:{name}#0:{offset}"))
            .unwrap(),
        target: AttributeTarget::Document.into(),
        name: name.into(),
        values: values.into_iter().map(Some).collect(),
        native_ref: None,
    };
    let mut on_body = attribute(
        "default_reference_plane",
        1,
        vec![
            AttributeValue::vector([0.0, 0.0, 0.0]).unwrap(),
            AttributeValue::vector([1.0, 0.0, 0.0, 0.0, 1.0, 0.0]).unwrap(),
        ],
    );
    on_body.target =
        AttributeTarget::Body(cadmpeg_ir::ids::BodyId::mint("sldprt:parasolid:body#1").unwrap())
            .into();
    let mut ir = cadmpeg_ir::CadIr::empty();
    ir.model.attributes.extend([
        attribute(
            "bounding_envelope",
            0,
            vec![AttributeValue::String("wide".into())],
        ),
        on_body,
        attribute("surface_finish", 2, vec![AttributeValue::Integer(3)]),
        attribute(
            "configuration_manager",
            3,
            vec![
                AttributeValue::Integer(1),
                AttributeValue::Integer(3),
                AttributeValue::Integer(0),
            ],
        ),
        attribute(
            "source_linear_unit_name",
            4,
            vec![AttributeValue::String("mm".into())],
        ),
    ]);
    let mut unwritten = UnwrittenAttributes::default();
    let (objects, units) =
        crate::writer::metadata_payloads(&ir, 1.0, false, &mut unwritten, &mut Vec::new());
    assert_eq!(objects, b"moLengthUserUnits_c\xff\xfe\xff\x04m\x00m\x00");
    assert_eq!(units, None);
    for (id, reason) in [
        ("bounding_envelope#0:0", Unwritten::Unrepresentable),
        ("default_reference_plane#0:1", Unwritten::EntityTarget),
        ("surface_finish#0:2", Unwritten::UnknownName),
        ("configuration_manager#0:3", Unwritten::NoSerializer),
    ] {
        assert_eq!(
            unwritten.reason(&format!("sldprt:metadata:{id}")),
            Some(reason)
        );
    }
    assert_eq!(
        unwritten.reason("sldprt:metadata:source_linear_unit_name#0:4"),
        None
    );
}

/// A decoded part whose metadata attributes state a null value writes a file:
/// each record keeps its retained bytes, and the export names the attributes
/// in one `export:edit.dropped` loss.
#[test]
fn a_null_metadata_value_keeps_the_retained_record_and_charges_a_loss() {
    use crate::test_support::container::{native_envelope_fixture, sldprt_with_body_and_envelope};
    let source = native_envelope_fixture(&sldprt_with_body_and_envelope(&triangle_body()));
    let swobjects = |bytes: &[u8]| {
        crate::test_support::container::scan(bytes)
            .blocks
            .into_iter()
            .find(|block| block.section.name() == Some("SWObjects"))
            .unwrap()
            .payload
    };
    let original = swobjects(&source);
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let (mut ir, _, fidelity) = decoded.into_parts();
    for name in ["bounding_envelope", "configuration_manager"] {
        ir.model
            .attributes
            .iter_mut()
            .find(|attribute| attribute.name == name)
            .unwrap()
            .values[0] = None;
    }
    let plan = SldprtCodec
        .plan(EncodeInput::new(&ir, Some(&fidelity)))
        .unwrap();
    let loss = plan
        .report()
        .losses
        .iter()
        .find(|loss| {
            loss.code.namespace() == "export"
                && loss.code.local_code() == "edit.dropped"
                && loss.message.contains("null value")
        })
        .unwrap();
    assert_eq!(loss.severity, cadmpeg_ir::report::Severity::Error);
    assert!(
        loss.message.starts_with(
            "the SLDPRT write names sldprt metadata attribute records that state a null value"
        ) && loss.message.contains(" (2): "),
        "{}",
        loss.message
    );
    assert!(loss.message.contains("sldprt:metadata:bounding_envelope#"));
    let mut written = Vec::new();
    plan.write_to(&mut written).unwrap();
    assert_eq!(swobjects(&written), original);
}

#[test]
fn retained_configuration_manager_writes_only_the_unchanged_raw_tuple() {
    use cadmpeg_ir::attributes::AttributeValue;
    let mut payload = b"moConfigurationMgr_c".to_vec();
    let mut body = [0; 125];
    body[66..70].copy_from_slice(&17u32.to_le_bytes());
    body[107] = 3;
    body[117..125].copy_from_slice(&132_537_600_000_000_000u64.to_le_bytes());
    payload.extend(body);
    let values = vec![
        AttributeValue::Integer(17),
        AttributeValue::Integer(3),
        AttributeValue::Integer(132_537_600_000_000_000),
    ];
    let (patched, unwritten) =
        patched_retained_metadata("configuration_manager", values.clone(), payload.clone())
            .unwrap();
    assert_eq!(patched, payload);
    assert_eq!(
        unwritten.reason("sldprt:metadata:configuration_manager#0:0"),
        None
    );
    for lane in 0..3 {
        let mut edited = values.clone();
        let AttributeValue::Integer(value) = &mut edited[lane] else {
            panic!("integer lane")
        };
        *value += 1;
        assert_unwritten(
            "configuration_manager",
            edited,
            &payload,
            Unwritten::NoSerializer,
        );
    }
}

#[test]
fn configuration_manager_edits_keep_the_retained_tuple_at_the_writer_entry() {
    use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue};
    let source = crate::test_support::container::sldprt_with_body_and_envelope(&triangle_body());
    let original = crate::test_support::container::scan(&source)
        .blocks
        .into_iter()
        .find(|block| block.section.name() == Some("SWObjects"))
        .unwrap()
        .payload;
    let manager_at = original
        .windows(b"moConfigurationMgr_c".len())
        .position(|bytes| bytes == b"moConfigurationMgr_c")
        .unwrap();
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let (baseline, _, fidelity) = decoded.into_parts();
    for change in 0..6 {
        let mut ir = baseline.clone();
        if change == 1 {
            let bbox = ir
                .model
                .attributes
                .iter_mut()
                .find(|a| a.name == "bounding_envelope")
                .unwrap();
            let Some(AttributeValue::Vector(values)) = &mut bbox.values[0] else {
                panic!("vector")
            };
            values[0] = cadmpeg_ir::scalar::FiniteReal::new(11.0).unwrap();
        } else if (2..5).contains(&change) {
            let manager = ir
                .model
                .attributes
                .iter_mut()
                .find(|a| a.name == "configuration_manager")
                .unwrap();
            let Some(AttributeValue::Integer(value)) = &mut manager.values[change - 2] else {
                panic!("integer")
            };
            *value += 1;
        } else if change == 5 {
            let body = ir.geometry.bodies[0].id.clone();
            ir.model
                .attributes
                .iter_mut()
                .find(|a| a.name == "configuration_manager")
                .unwrap()
                .target = AttributeTarget::Body(body).into();
        }
        let records = crate::source_records(&ir, &fidelity).unwrap();
        let mut written = Vec::new();
        let output = crate::writer::write_semantic_with_records(
            &ir,
            &fidelity.annotations,
            &fidelity.codec_digests,
            &records,
            &[],
            &[],
            &mut written,
        )
        .unwrap();
        let manager = ir
            .model
            .attributes
            .iter()
            .find(|a| a.name == "configuration_manager")
            .unwrap();
        let expected = match change {
            2..=4 => Some(Unwritten::NoSerializer),
            5 => Some(Unwritten::EntityTarget),
            _ => None,
        };
        assert_eq!(
            output.unwritten.reason(manager.id.as_str()),
            expected,
            "change {change}"
        );
        let current = crate::test_support::container::scan(&written)
            .blocks
            .into_iter()
            .find(|block| block.section.name() == Some("SWObjects"))
            .unwrap()
            .payload;
        if change == 0 {
            assert_eq!(current, original);
        }
        assert_eq!(
            &current[manager_at..manager_at + 145],
            &original[manager_at..manager_at + 145]
        );
    }
    // With no retained record every metadata record is generated, and the
    // manager tuple has no generator.
    let output = crate::writer::write_semantic_with_records(
        &baseline,
        &fidelity.annotations,
        &fidelity.codec_digests,
        &[],
        &[],
        &[],
        &mut Vec::new(),
    )
    .unwrap();
    let manager = baseline
        .model
        .attributes
        .iter()
        .find(|a| a.name == "configuration_manager")
        .unwrap();
    assert_eq!(
        output.unwritten.reason(manager.id.as_str()),
        Some(Unwritten::NoSerializer)
    );
}

/// A decoded part whose `SWObjects` section holds its metadata records, its
/// fidelity, and that section's bytes.
fn retained_metadata_part() -> (cadmpeg_ir::CadIr, cadmpeg_ir::SourceFidelity, Vec<u8>) {
    use crate::test_support::container::{native_envelope_fixture, sldprt_with_body_and_envelope};
    let source = native_envelope_fixture(&sldprt_with_body_and_envelope(&triangle_body()));
    let original = swobjects_payload(&source);
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let (ir, _, fidelity) = decoded.into_parts();
    (ir, fidelity, original)
}

fn swobjects_payload(bytes: &[u8]) -> Vec<u8> {
    crate::test_support::container::scan(bytes)
        .blocks
        .into_iter()
        .find(|block| block.section.name() == Some("SWObjects"))
        .unwrap()
        .payload
}

/// The `SWObjects` bytes an inherited write of `ir` produces, and its
/// unwritten-attribute losses.
fn written_metadata(
    ir: &cadmpeg_ir::CadIr,
    fidelity: &cadmpeg_ir::SourceFidelity,
) -> (Vec<u8>, crate::test_support::UnwrittenLosses) {
    let (bytes, losses) =
        crate::test_support::write_with_unwritten_attributes(ir, fidelity).unwrap();
    (swobjects_payload(&bytes), losses)
}

fn metadata_attribute<'a>(
    ir: &'a mut cadmpeg_ir::CadIr,
    name: &str,
) -> &'a mut cadmpeg_ir::attributes::SourceAttribute {
    ir.model
        .attributes
        .iter_mut()
        .find(|attribute| attribute.name == name)
        .unwrap()
}

/// A metadata value of a type its record cannot hold keeps the retained
/// record, and `export:edit.dropped` names the attribute.
#[test]
fn a_wrong_typed_metadata_value_keeps_the_retained_record_and_charges_a_loss() {
    let (mut ir, fidelity, original) = retained_metadata_part();
    let bbox = metadata_attribute(&mut ir, "bounding_envelope");
    bbox.values = vec![Some(cadmpeg_ir::attributes::AttributeValue::String(
        "wide".into(),
    ))];
    let id = bbox.id.as_str().to_owned();
    let (written, losses) = written_metadata(&ir, &fidelity);
    assert_eq!(written, original);
    losses.assert_charged(Held::Source, "hold a value whose type, count or range", &id);
}

/// A document metadata attribute moved onto a part element keeps the
/// retained record, and `export:edit.dropped` names the attribute.
#[test]
fn an_entity_metadata_attribute_keeps_the_retained_record_and_charges_a_loss() {
    let (mut ir, fidelity, original) = retained_metadata_part();
    let body = ir.geometry.bodies[0].id.clone();
    let bbox = metadata_attribute(&mut ir, "bounding_envelope");
    bbox.target = cadmpeg_ir::attributes::AttributeTarget::Body(body).into();
    let id = bbox.id.as_str().to_owned();
    let (written, losses) = written_metadata(&ir, &fidelity);
    assert_eq!(written, original);
    losses.assert_charged(Held::Source, "are attached to a part element", &id);
}

/// An added attribute no SLDPRT record has a name for is not written and is
/// omitted; a record the document no longer states keeps its retained bytes,
/// and its removal is a dropped edit.
#[test]
fn an_unknown_or_removed_metadata_attribute_is_written_around_and_named() {
    use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
    let (mut ir, fidelity, original) = retained_metadata_part();
    let added = "sldprt:metadata:surface_finish#0:0";
    ir.model.attributes.push(SourceAttribute {
        id: cadmpeg_ir::ids::AttributeId::mint(added).unwrap(),
        target: AttributeTarget::Document.into(),
        name: "surface_finish".into(),
        values: vec![Some(AttributeValue::Integer(3))],
        native_ref: None,
    });
    let bbox = ir
        .model
        .attributes
        .iter()
        .position(|attribute| attribute.name == "bounding_envelope")
        .unwrap();
    let removed = ir.model.attributes.remove(bbox).id.as_str().to_owned();
    let (written, losses) = written_metadata(&ir, &fidelity);
    assert_eq!(written, original);
    losses.assert_charged(Held::Nothing, "name no SLDPRT metadata record", added);
    losses.assert_charged(
        Held::Source,
        "are no longer stated by the document",
        &removed,
    );
}

/// An edited configuration-manager tuple keeps the retained record, which no
/// serializer can rewrite, and `export:edit.dropped` names the attribute.
#[test]
fn an_edited_configuration_manager_keeps_its_retained_tuple_and_charges_a_loss() {
    let (mut ir, fidelity, original) = retained_metadata_part();
    let manager = metadata_attribute(&mut ir, "configuration_manager");
    let Some(cadmpeg_ir::attributes::AttributeValue::Integer(value)) = &mut manager.values[0]
    else {
        panic!("integer manager field")
    };
    *value += 1;
    let id = manager.id.as_str().to_owned();
    let (written, losses) = written_metadata(&ir, &fidelity);
    assert_eq!(written, original);
    losses.assert_charged(Held::Source, "cannot add, regenerate or edit in place", &id);
}

/// A part-record word wider than 32 bits is a value the record cannot hold:
/// `export:value.unwritable` names the attribute (§3.4).
#[test]
fn a_part_record_word_wider_than_32_bits_is_a_value_unwritable() {
    use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
    let id = "sldprt:metadata:part_record#0:6";
    let attribute = SourceAttribute {
        id: cadmpeg_ir::ids::AttributeId::mint(id).unwrap(),
        target: AttributeTarget::Document.into(),
        name: "part_record".into(),
        values: vec![Some(AttributeValue::Integer(1 << 32))],
        native_ref: None,
    };
    assert!(matches!(
        crate::writer::MetadataRecord::project(&attribute, 1.0, |_| Ok(())),
        Err(Unwritten::TooWide)
    ));
    let mut unwritten = UnwrittenAttributes::default();
    unwritten.record(id, Unwritten::TooWide, crate::writer::Held::Source);
    let notes = unwritten.notes();
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].code.local_code(), "value.unwritable");
    assert!(notes[0].message.contains(id), "{}", notes[0].message);
}
