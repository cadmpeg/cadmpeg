// SPDX-License-Identifier: Apache-2.0
//! `SWObjects` document-metadata decode and write-back tests.

use std::io::Cursor;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::codec::{Codec, DecodeOptions};

use crate::test_support::container::make_block;
use crate::test_support::container::outer_header;
use crate::test_support::container::sldprt_with_body;
use crate::test_support::container::sldprt_with_body_and_envelope;
use crate::test_support::parasolid::triangle_body;
use crate::SldprtCodec;

#[test]
fn metadata_from_nameless_block_keeps_annotation_owner() {
    let payload = br"<swSolidWorks><SW_UnitsLinear>1</SW_UnitsLinear></swSolidWorks>";
    let (attributes, annotations, _) = parsed_attributes("", payload);

    assert!(attributes
        .iter()
        .any(|attribute| attribute.name == "source_linear_unit_code"));
    assert!(annotations
        .provenance
        .values()
        .any(|provenance| provenance.stream() == "block@8"));
}

#[test]
fn transformed_reference_enclosure_requires_complete_direct_declaration() {
    let mut source = sldprt_with_body(&triangle_body());
    let mut payload = b"moTransRefPlaneData_c".to_vec();
    payload.extend_from_slice(&[0; 8]);
    for value in [0.01f64, 0.02, 0.03, 0.1, 0.2, 1.0, 0.0, -1.0, 0.5] {
        payload.extend_from_slice(&value.to_le_bytes());
    }
    source.extend(make_block(0x43, "SWObjects", &payload));

    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();

    assert!(!decoded
        .ir()
        .model
        .attributes
        .iter()
        .any(|attribute| attribute.name == "transformed_reference_enclosure"));
}

#[test]
fn summary_information_stream_is_decoded_or_reported() {
    let source = crate::test_support::container::scrub_property_fixture(1252, b"PartTitle\0");
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let has_title = decoded
        .ir()
        .model
        .attributes
        .iter()
        .any(|attr| attr.name.eq_ignore_ascii_case("title"));
    let has_loss = decoded
        .report()
        .losses
        .iter()
        .any(|loss| loss.message.contains("SummaryInformation"));
    assert!(
        has_title || has_loss,
        "SummaryInformation title must be decoded as an attribute or reported as a loss"
    );
}

#[test]
fn semantic_writer_preserves_transformed_reference_enclosure_prefix() {
    use cadmpeg_ir::attributes::AttributeValue;

    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body_and_envelope(&triangle_body())),
            &DecodeOptions::default(),
        )
        .unwrap();
    let mut decoded = cadmpeg_test_support::EditableDecodeResult::from(decoded);
    {
        let mut ir = decoded.ir_mut();
        let transformed = ir
            .model
            .attributes
            .iter_mut()
            .find(|attribute| attribute.name == "transformed_reference_enclosure")
            .unwrap();
        let Some(AttributeValue::Vector(center)) = &mut transformed.values[0] else {
            panic!("transformed plane center");
        };
        center[0] = cadmpeg_ir::scalar::FiniteReal::new(25.0).unwrap();
    }

    let mut written = Vec::new();
    crate::test_support::plan_inherited_write(
        decoded.ir(),
        decoded.source_fidelity(),
        &mut written,
    )
    .unwrap();

    let scan = crate::test_support::container::scan(&written);
    let payload = scan
        .blocks
        .iter()
        .find(|block| {
            block
                .payload
                .windows(b"moTransRefPlaneData_c".len())
                .any(|bytes| bytes == b"moTransRefPlaneData_c")
        })
        .map(|block| block.payload.as_slice())
        .unwrap();
    let token = b"moTransRefPlaneData_c";
    let offset = payload
        .windows(token.len())
        .position(|bytes| bytes == token)
        .unwrap()
        + token.len();
    assert_eq!(
        &payload[offset..offset + 25],
        &[1, 0, 0, 0, 1, 0, 0, 0, 0xff, 0x80, 0, 0, 0x80, 0x40, 0, 0, 95, 0, 0, 0, 0, 0, 0, 0, 1]
    );
    let regenerated = SldprtCodec
        .decode(&mut Cursor::new(written), &DecodeOptions::default())
        .unwrap();
    let transformed = regenerated
        .ir()
        .model
        .attributes
        .iter()
        .find(|attribute| attribute.name == "transformed_reference_enclosure")
        .unwrap();
    assert!(transformed.id.as_str().ends_with(":165"));
}

#[test]
fn semantic_writer_preserves_document_metadata() {
    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body_and_envelope(&triangle_body())),
            &DecodeOptions::default(),
        )
        .unwrap();
    let mut decoded = cadmpeg_test_support::EditableDecodeResult::from(decoded);
    let moved = decoded.ir_mut().geometry.points[0].position().get();
    decoded.ir_mut().geometry.points[0].set_position(
        cadmpeg_ir::scalar::FinitePoint3::new(cadmpeg_ir::math::Point3::new(
            moved.x,
            moved.y,
            moved.z + 1.0,
        ))
        .expect("a finite position is a point"),
    );

    let expected = decoded
        .ir()
        .model
        .attributes
        .iter()
        .map(|attribute| (attribute.name.clone(), attribute.values.clone()))
        .collect::<std::collections::BTreeMap<_, _>>();
    let mut encoded = Vec::new();
    crate::test_support::plan_inherited_write(
        decoded.ir(),
        decoded.source_fidelity(),
        &mut encoded,
    )
    .unwrap();
    let regenerated = SldprtCodec
        .decode(&mut Cursor::new(encoded), &DecodeOptions::default())
        .unwrap();
    let actual = regenerated
        .ir()
        .model
        .attributes
        .iter()
        .map(|attribute| (attribute.name.clone(), attribute.values.clone()))
        .collect::<std::collections::BTreeMap<_, _>>();

    assert_eq!(actual, expected);
}

#[test]
fn decode_extracts_document_envelope() {
    use cadmpeg_ir::attributes::AttributeValue;
    let mut cur = Cursor::new(sldprt_with_body_and_envelope(&triangle_body()));
    let result = SldprtCodec
        .decode(&mut cur, &DecodeOptions::default())
        .unwrap();
    let envelope = result
        .ir()
        .model
        .attributes
        .iter()
        .find(|attribute| attribute.name == "bounding_envelope")
        .expect("envelope");
    let Some(AttributeValue::Vector(values)) = &envelope.values[0] else {
        panic!("vector")
    };
    assert_eq!(
        cadmpeg_ir::scalar::FiniteReal::raw_lane(values),
        [10.0, 20.0, -30.0, 40.0]
    );
    let plane = result
        .ir()
        .model
        .attributes
        .iter()
        .find(|attribute| attribute.name == "default_reference_plane")
        .expect("reference plane");
    let Some(AttributeValue::Vector(origin)) = &plane.values[0] else {
        panic!("origin")
    };
    let Some(AttributeValue::Vector(frame)) = &plane.values[1] else {
        panic!("frame")
    };
    assert_eq!(
        cadmpeg_ir::scalar::FiniteReal::raw_lane(origin),
        [1.0, 2.0, 3.0]
    );
    assert_eq!(frame[2].get(), 1.0);
    let transformed = result
        .ir()
        .model
        .attributes
        .iter()
        .find(|attribute| attribute.name == "transformed_reference_enclosure")
        .expect("transformed reference plane");
    assert!(transformed.id.as_str().ends_with(":165"));
    assert_eq!(
        transformed.values,
        vec![
            Some(AttributeValue::vector([10.0, 20.0, 30.0]).unwrap()),
            Some(AttributeValue::vector([100.0, 200.0, 300.0]).unwrap()),
            Some(AttributeValue::vector([-100.0, -200.0, -300.0]).unwrap()),
            Some(AttributeValue::float(500.0).unwrap()),
        ]
    );
    let part = result
        .ir()
        .model
        .attributes
        .iter()
        .find(|attribute| attribute.name == "part_record")
        .unwrap();
    assert_eq!(
        part.values,
        vec![
            Some(AttributeValue::Integer(42)),
            Some(AttributeValue::Integer(2026))
        ]
    );
    let manager = result
        .ir()
        .model
        .attributes
        .iter()
        .find(|attribute| attribute.name == "configuration_manager")
        .unwrap();
    assert_eq!(
        manager.values,
        vec![
            Some(AttributeValue::Integer(17)),
            Some(AttributeValue::Integer(3)),
            Some(AttributeValue::Integer(132_537_600_000_000_000)),
        ]
    );
    let units = result
        .ir()
        .model
        .attributes
        .iter()
        .find(|attribute| attribute.name == "source_linear_unit_code")
        .unwrap();
    assert_eq!(units.values, vec![Some(AttributeValue::Integer(0))]);
}

type Append = fn(
    &DecodeContext<'_>,
    &crate::container::ContainerScan<'_>,
    &mut Vec<cadmpeg_ir::attributes::SourceAttribute>,
    &mut cadmpeg_ir::annotations::Annotations,
    &mut Vec<cadmpeg_ir::report::loss::LossNote>,
    &mut Vec<cadmpeg_ir::unknown::part::GivenUpPart>,
) -> Result<(), cadmpeg_core::CodecError>;

type Appended = (
    Vec<cadmpeg_ir::attributes::SourceAttribute>,
    cadmpeg_ir::annotations::Annotations,
    Vec<cadmpeg_ir::report::loss::LossNote>,
);

pub(super) fn appended(members: &[(&str, &[u8])], append: Append) -> Appended {
    appended_to(members, |_| (), append)
}

pub(super) fn appended_to(
    members: &[(&str, &[u8])],
    adjust: impl FnOnce(&mut crate::container::ContainerScan<'_>),
    append: Append,
) -> Appended {
    let mut source = outer_header();
    for (name, payload) in members {
        source.extend(make_block(0x43, name, payload));
    }
    let arena = DecodeArena::new();
    let (ctx, root) =
        DecodeContext::from_root_bytes(&source, &arena, &DecodePolicy::service()).unwrap();
    let mut scan = crate::container::scan(&ctx, root).unwrap();
    adjust(&mut scan);
    let mut annotations = cadmpeg_ir::annotations::Annotations::default();
    let (mut attributes, mut losses, mut given_up) = (Vec::new(), Vec::new(), Vec::new());
    append(
        &ctx,
        &scan,
        &mut attributes,
        &mut annotations,
        &mut losses,
        &mut given_up,
    )
    .unwrap();
    losses.extend(
        given_up
            .iter()
            .map(cadmpeg_ir::unknown::part::GivenUpPart::loss),
    );
    (attributes, annotations, losses)
}

fn parsed_attributes(
    name: &str,
    payload: &[u8],
) -> (
    Vec<cadmpeg_ir::attributes::SourceAttribute>,
    cadmpeg_ir::annotations::Annotations,
    Vec<cadmpeg_ir::report::loss::LossNote>,
) {
    let mut source = outer_header();
    source.extend(make_block(0x43, name, payload));
    let scan = crate::test_support::container::scan(&source);
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&source, &arena, &DecodePolicy::service()).unwrap();
    let mut annotations = cadmpeg_ir::annotations::Annotations::default();
    let mut losses = Vec::new();
    let attributes = super::attributes(
        &ctx,
        &scan,
        None,
        &mut annotations,
        &mut losses,
        &mut Vec::new(),
    )
    .unwrap();
    (attributes, annotations, losses)
}

fn scanned_metadata(payload: &[u8]) -> Vec<cadmpeg_ir::attributes::SourceAttribute> {
    parsed_attributes("SWObjects", payload).0
}

#[test]
fn a_bounding_envelope_that_overflows_in_millimetres_is_not_admitted() {
    let mut payload = crate::test_support::container::declared_class("moBBoxCenterData_c");
    payload.extend_from_slice(&1u32.to_le_bytes());
    for value in [1.0e306f64, 0.02, -0.03, 0.04] {
        payload.extend_from_slice(&value.to_le_bytes());
    }

    let attributes = scanned_metadata(&payload);
    assert!(
        !attributes
            .iter()
            .any(|attribute| attribute.name == "bounding_envelope"),
        "{attributes:?}"
    );
}

#[test]
fn a_reference_plane_origin_that_overflows_in_millimetres_is_not_admitted() {
    let mut payload = crate::test_support::container::declared_class("moDefaultRefPlnData_c");
    for value in [0.001f64, -1.0e306, 0.003, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0] {
        payload.extend_from_slice(&value.to_le_bytes());
    }

    let attributes = scanned_metadata(&payload);
    assert!(
        !attributes
            .iter()
            .any(|attribute| attribute.name == "default_reference_plane"),
        "{attributes:?}"
    );
}

fn authored_enclosure(flag: u8, opaque: u8, values: [f64; 10]) -> Vec<u8> {
    let mut bytes = vec![0xff, 0xff, 1, 0, 21, 0];
    bytes.extend(b"moTransRefPlaneData_c");
    bytes.extend([opaque; 24]);
    bytes.push(flag);
    if flag == 1 {
        for value in values {
            bytes.extend(value.to_le_bytes());
        }
    }
    bytes
}

#[test]
fn transformed_enclosure_preserves_asymmetric_center_and_radius() {
    let values = [0.01, 0.02, 0.03, 0.2, 0.3, 0.4, -0.1, -0.2, -0.3, 0.6];
    for opaque in [0, 0xff, 0x53] {
        let bytes = authored_enclosure(1, opaque, values);
        assert_eq!(super::transformed_enclosure(&bytes, 6), Some(values));
    }
}

#[test]
fn absent_enclosure_never_backfills_from_a_later_extent() {
    let values = [0., 0., 0., 1., 1., 1., -1., -1., -1., 2.];
    let mut bytes = authored_enclosure(0, 0xff, values);
    let boundary = bytes.len();
    bytes.extend(authored_enclosure(1, 0, values));
    assert_eq!(super::transformed_enclosure(&bytes, 6), None);
    assert_eq!(
        super::transformed_enclosure(&bytes, boundary + 6),
        Some(values)
    );
}

#[test]
fn transformed_enclosure_requires_the_complete_optional_extent() {
    let values = [0., 0., 0., 1., 1., 1., -1., -1., -1., 2.];
    let bytes = authored_enclosure(1, 0, values);
    for end in 27..bytes.len() {
        assert_eq!(super::transformed_enclosure(&bytes[..end], 6), None);
    }
    assert_eq!(super::transformed_enclosure(&bytes, 6), Some(values));
}

#[test]
fn transformed_enclosure_rejects_wrong_declaration_and_presence_domain() {
    let values = [0., 0., 0., 1., 1., 1., -1., -1., -1., 2.];
    for at in [0, 2, 4, 6 + b"moTransRefPlaneData_c".len() + 24] {
        let mut bytes = authored_enclosure(1, 0, values);
        bytes[at] ^= 2;
        assert_eq!(super::transformed_enclosure(&bytes, 6), None);
    }
}

#[test]
fn transformed_enclosure_requires_finite_ordered_stored_values() {
    let values = [0., 0., 0., 1., 1., 1., -1., -1., -1., 2.];
    for (at, value) in [(0, f64::NAN), (3, -2.), (6, 2.), (9, -1.)] {
        let mut changed = values;
        changed[at] = value;
        assert_eq!(
            super::transformed_enclosure(&authored_enclosure(1, 0, changed), 6),
            None
        );
    }
}

#[test]
fn enclosure_metadata_edit_preserves_config_owner_and_opaque_prologue() {
    use cadmpeg_ir::attributes::AttributeValue;
    let values = [
        0.01,
        0.02,
        0.03,
        0.2,
        0.3,
        0.4,
        -0.1,
        -0.2,
        -0.3,
        0.473_913_743_529_674_7,
    ];
    let payload = authored_enclosure(1, 0x53, values);
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(0x43, "Contents/Config-7", &payload));
    let source = crate::test_support::container::native_envelope_fixture(&source);
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let mut decoded = cadmpeg_test_support::EditableDecodeResult::from(decoded);
    {
        let mut ir = decoded.ir_mut();
        let attribute = ir
            .model
            .attributes
            .iter_mut()
            .find(|a| a.name == "transformed_reference_enclosure")
            .unwrap();
        let Some(AttributeValue::Vector(center)) = &mut attribute.values[0] else {
            panic!("center");
        };
        center[0] = cadmpeg_ir::scalar::FiniteReal::new(25.).unwrap();
    }
    let mut written = Vec::new();
    crate::test_support::plan_inherited_write(
        decoded.ir(),
        decoded.source_fidelity(),
        &mut written,
    )
    .unwrap();
    let scan = crate::test_support::container::scan(&written);
    let members: Vec<_> = scan
        .blocks
        .iter()
        .filter(|b| b.section.name() == Some("Contents/Config-7"))
        .collect();
    assert_eq!(members.len(), 1);
    let bytes = &members[0].payload;
    assert_eq!(&bytes[..52], &payload[..52]);
    assert_eq!(super::transformed_enclosure(bytes, 6).unwrap()[0], 0.025);
    assert_eq!(&bytes[60..], &payload[60..]);
}

fn authored_part_root(words: &[u32]) -> Vec<u8> {
    let mut bytes = vec![255, 255, 1, 0, 8, 0];
    bytes.extend_from_slice(b"moPart_c");
    for word in words {
        bytes.extend(word.to_le_bytes());
    }
    let successor: &[u8] = if words.len() == 1 {
        b"moHeader_c"
    } else {
        b"moNodeName_c"
    };
    bytes.extend([255, 255, 1, 0]);
    bytes.extend(u16::try_from(successor.len()).unwrap().to_le_bytes());
    bytes.extend(successor);
    bytes.extend_from_slice(b"authored continuation");
    bytes
}

#[test]
fn unsupported_part_roots_report_loss_and_embedded_tokens_do_not_create_metadata() {
    for (payload, unsupported) in [
        (authored_part_root(&[7, 3, 11]), true),
        (
            b"unqlite\xa5class\xa8moPart_c\0\0\0\0\0\0\0\0\0\0\0\0".to_vec(),
            false,
        ),
        (
            [
                b"\xff\xff\x01\x00\x05\x00Other".as_slice(),
                &authored_part_root(&[7, 0, 11]),
            ]
            .concat(),
            false,
        ),
        (b"moPart_c\0\0\0\0\0\0\0\0\0\0\0\0\0".to_vec(), false),
    ] {
        let (attributes, _, losses) = parsed_attributes("AuthoredMetadata", &payload);
        assert!(!attributes
            .iter()
            .any(|attribute| attribute.name == "part_record"));
        assert_eq!(losses.len(), usize::from(unsupported));
        if unsupported {
            assert_eq!(
                losses[0].code.local_code(),
                "metadata.part-root-unsupported"
            );
        }
    }
}

#[test]
fn retained_part_roots_preserve_scalar_form_and_all_other_owned_bytes() {
    use cadmpeg_ir::attributes::AttributeValue;
    for words in [vec![17], vec![29, 0, 37]] {
        let payload = authored_part_root(&words);
        let mut source = sldprt_with_body(&triangle_body());
        source.extend(make_block(0x43, "AuthoredPartRoot", &payload));
        let source = crate::test_support::container::native_envelope_fixture(&source);
        let decoded = SldprtCodec
            .decode(&mut Cursor::new(&source), &DecodeOptions::default())
            .unwrap();
        let mut decoded = cadmpeg_test_support::EditableDecodeResult::from(decoded);
        let attribute = decoded
            .ir()
            .model
            .attributes
            .iter()
            .find(|attribute| attribute.name == "part_record")
            .unwrap();
        let mut expected_values = vec![Some(AttributeValue::Integer(i64::from(words[0])))];
        if let Some(last) = words.get(2) {
            expected_values.push(Some(AttributeValue::Integer(i64::from(*last))));
        }
        assert_eq!(attribute.values, expected_values);
        let mut unchanged = Vec::new();
        crate::test_support::plan_inherited_write(
            decoded.ir(),
            decoded.source_fidelity(),
            &mut unchanged,
        )
        .unwrap();
        assert_eq!(unchanged, source);
        let mut edited = decoded.ir_mut();
        let attribute = edited
            .model
            .attributes
            .iter_mut()
            .find(|attribute| attribute.name == "part_record")
            .unwrap();
        attribute.values[0] = Some(AttributeValue::Integer(73));
        if attribute.values.len() == 2 {
            attribute.values[1] = Some(AttributeValue::Integer(89));
        }
        drop(edited);
        let mut encoded = Vec::new();
        crate::test_support::plan_inherited_write(
            decoded.ir(),
            decoded.source_fidelity(),
            &mut encoded,
        )
        .unwrap();
        let scan = crate::test_support::container::scan(&encoded);
        let block = scan
            .blocks
            .iter()
            .find(|block| block.section.name() == Some("AuthoredPartRoot"))
            .unwrap();
        let mut expected = payload;
        expected[14..18].copy_from_slice(&73u32.to_le_bytes());
        if words.len() == 3 {
            expected[22..26].copy_from_slice(&89u32.to_le_bytes());
        }
        assert_eq!(block.payload, expected);
        let reread = SldprtCodec
            .decode(&mut Cursor::new(encoded), &DecodeOptions::default())
            .unwrap();
        let values = &reread
            .ir()
            .model
            .attributes
            .iter()
            .find(|attribute| attribute.name == "part_record")
            .unwrap()
            .values;
        assert_eq!(values[0], Some(AttributeValue::Integer(73)));
        assert_eq!(values.len(), if words.len() == 1 { 1 } else { 2 });
    }
}

#[test]
fn unsupported_configuration_manager_roots_retain_bytes_without_scalar_attributes() {
    for width in [113, 139] {
        let mut payload = vec![255, 255, 1, 0, 20, 0];
        payload.extend(b"moConfigurationMgr_c");
        payload.extend(vec![0x35; width]);
        payload.extend([255, 255, 1, 0, 21, 0]);
        payload.extend(b"moPartConfiguration_c");
        payload.extend([0xde, 0xad, 0xbe, 0xef]);
        let mut source = outer_header();
        source.extend(make_block(0x43, "Contents/CMgr", &payload));
        let scan = crate::test_support::container::scan(&source);
        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(&source, &arena, &DecodePolicy::service()).unwrap();
        let mut annotations = cadmpeg_ir::annotations::Annotations::default();
        let mut losses = Vec::new();
        let attributes = super::attributes(
            &ctx,
            &scan,
            None,
            &mut annotations,
            &mut losses,
            &mut Vec::new(),
        )
        .unwrap();
        assert!(!attributes.iter().any(|a| a.name == "configuration_manager"));
        assert_eq!(losses.len(), 1);
        assert_eq!(
            losses[0].code,
            crate::loss::SldprtLossCode::MetadataConfigurationManagerOpaque
                .note("")
                .code
        );
        assert!(!annotations
            .provenance
            .keys()
            .any(|id| id.as_str().contains(":configuration_manager#")));
        assert_eq!(scan.sections().next().unwrap().payload(), payload);
    }
}

#[test]
fn embedded_or_truncated_manager_tokens_do_not_establish_an_mfc_root() {
    for payload in [
        b"unqlite\xa5class\xb4moConfigurationMgr_c".to_vec(),
        b"moConfigurationMgr_c".to_vec(),
        b"\xff\xff\x01\x00\x14\x00moConfigurationMgr".to_vec(),
    ] {
        let (attributes, _, losses) = parsed_attributes("Opaque", &payload);
        assert!(!attributes.iter().any(|a| a.name == "configuration_manager"));
        assert!(losses.is_empty());
    }
}

fn decoded_member(name: &str, payload: &[u8]) -> cadmpeg_ir::codec::DecodeResult {
    use cadmpeg_ir::codec::Codec as _;
    let mut source = crate::test_support::container::outer_header();
    source.extend(crate::test_support::container::make_block(
        0x43, name, payload,
    ));
    crate::SldprtCodec
        .decode(
            &mut std::io::Cursor::new(source),
            &cadmpeg_ir::codec::DecodeOptions::default(),
        )
        .expect("a permissive decode succeeds")
}

fn carrier_charges(
    decoded: &cadmpeg_ir::codec::DecodeResult,
) -> Vec<&cadmpeg_ir::report::loss::LossNote> {
    decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == cadmpeg_ir::unknown::part::record_unreadable_kind())
        .filter(|loss| loss.message.starts_with("part property-carrier "))
        .collect()
}

fn assert_carrier_given_up(decoded: &cadmpeg_ir::codec::DecodeResult, unsupported: &str) {
    let [charge] = carrier_charges(decoded)[..] else {
        panic!("one charge names the carrier part");
    };
    assert!(decoded
        .ir()
        .native
        .namespace_any("sldprt")
        .unwrap()
        .arenas()["unknowns"]
        .iter()
        .any(|stub| charge.message.contains(&format!(" record={}: ", stub.id()))));
    assert!(decoded
        .ir()
        .model
        .attributes
        .iter()
        .all(|attribute| !super::is_saved_property_attribute(attribute)));
    assert!(decoded
        .report()
        .losses
        .iter()
        .all(|loss| loss.code.local_code() != unsupported));
}

const CONFIGURATION_RECORD: &str =
    r#"<property name="Designer" pid="3" IsEquation="False"><v:lpstr>Ada</v:lpstr></property>"#;

fn configuration_xml(records: &str) -> String {
    format!(
        r#"<ConfigProperties xmlns="http://www.solidworks.com/config-properties" xmlns:v="http://schemas.openxmlformats.org/officeDocument/2006/docPropsVTypes"><propertySection xmlns="" fmtid="{{D5CDD505-2E9C-101B-9397-08002B2CF9AE}}">{records}</propertySection></ConfigProperties>"#
    )
}

#[test]
fn a_malformed_configuration_property_carrier_is_given_up_as_a_part() {
    let source = configuration_xml(&CONFIGURATION_RECORD.replace("pid=\"3\"", "pid=\"\""));
    let decoded = decoded_member("docProps/Config-3-Properties.xml", source.as_bytes());
    assert_carrier_given_up(
        &decoded,
        "metadata.configuration-property-carrier-unsupported",
    );
}

#[test]
fn an_unsupported_configuration_property_form_charges_no_part() {
    let source = configuration_xml(CONFIGURATION_RECORD).replace("ConfigProperties", "Other");
    let decoded = decoded_member("docProps/Config-3-Properties.xml", source.as_bytes());
    assert!(carrier_charges(&decoded).is_empty());
    assert!(decoded.report().losses.iter().any(
        |loss| loss.code.local_code() == "metadata.configuration-property-carrier-unsupported"
    ));
}

#[test]
fn a_malformed_default_property_carrier_is_given_up_as_a_part() {
    let source = r#"<p:Properties xmlns:p="http://schemas.openxmlformats.org/officeDocument/2006/SolidworksInformation-properties" xmlns:v="http://schemas.openxmlformats.org/officeDocument/2006/docPropsVTypes"><propertySection fmtid="{D5CDD505-2E9C-101B-9397-08002B2CF9AE}"/><propertySection fmtid="{D5CDD505-2E9C-101B-9397-08002B2CF9AE}"/></p:Properties>"#;
    let decoded = decoded_member("docProps/ISolidWorksInformation.xml", source.as_bytes());
    assert_carrier_given_up(&decoded, "metadata.default-carrier-unsupported");
}

#[test]
fn a_class_name_that_declares_no_record_gives_no_vectors() {
    for token in [&b"moBBoxCenterData_c"[..], b"moDefaultRefPlnData_c"] {
        let mut payload = b"<prop>".to_vec();
        payload.extend_from_slice(token);
        payload.extend_from_slice(&[0; 96]);
        let attributes = scanned_metadata(&payload);
        assert!(
            !attributes.iter().any(|attribute| {
                attribute.name == "bounding_envelope" || attribute.name == "default_reference_plane"
            }),
            "{attributes:?}"
        );
    }
}

#[test]
fn a_metadata_section_of_undeclared_vector_records_is_read() {
    let mut payload = b"moBBoxCenterData_c".to_vec();
    payload.extend_from_slice(&1u32.to_le_bytes());
    for value in [0.01f64, 0.02, -0.03, 0.04] {
        payload.extend_from_slice(&value.to_le_bytes());
    }
    payload.extend_from_slice(b"moDefaultRefPlnData_c");
    for value in [0.001f64, 0.002, 0.003, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0] {
        payload.extend_from_slice(&value.to_le_bytes());
    }
    let names = |section: &str, payload: &[u8]| {
        parsed_attributes(section, payload)
            .0
            .into_iter()
            .map(|attribute| attribute.name)
            .collect::<Vec<_>>()
    };

    assert_eq!(
        names("SWObjects/DocumentMetadata", &payload),
        ["bounding_envelope", "default_reference_plane"]
    );
    assert!(names("SWObjects", &payload).is_empty());
    payload.push(0);
    assert!(names("SWObjects/DocumentMetadata", &payload).is_empty());
}

#[test]
fn a_configuration_manager_name_that_declares_no_class_gives_no_scalars() {
    let mut scalars = [0u8; 125];
    scalars[117..].copy_from_slice(&132_537_600_000_000_000u64.to_le_bytes());
    let mut payload = b"<prop>moConfigurationMgr_c".to_vec();
    payload.extend_from_slice(&scalars);

    let attributes = scanned_metadata(&payload);
    assert!(
        !attributes
            .iter()
            .any(|attribute| attribute.name == "configuration_manager"),
        "{attributes:?}"
    );
}
