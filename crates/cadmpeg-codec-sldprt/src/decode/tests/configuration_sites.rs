// SPDX-License-Identifier: Apache-2.0
//! Configuration site selection and partition-synthesis decode tests.

use cadmpeg_test_support::bytes::push_fields;
use cadmpeg_test_support::ids::mint;
use cadmpeg_test_support::EditableDecodeResult;

use std::io::Cursor;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::codec::{Codec, DecodeOptions};

use crate::container;
use crate::test_support::container::make_block;
use crate::test_support::container::outer_header;
use crate::test_support::container::sldprt_with_body;
use crate::test_support::container::sldprt_with_colliding_sites;
use crate::test_support::container::sldprt_with_partition_and_deltas;
use crate::test_support::history::{resolved_feature_classes_with_ids, with_history};
use crate::test_support::parasolid::owned_triangle;
use crate::test_support::parasolid::parasolid_with_body;
use crate::test_support::parasolid::triangle_body;
use crate::test_support::parasolid::triangle_sheet;
use crate::writer::digests::LocalDigest;
use crate::SldprtCodec;

#[test]
fn configuration_property_carrier_facts_do_not_create_swobjects_semantics() {
    let mut source = outer_header();
    source.extend(make_block(
        0x43,
        "docProps/Config-3-Properties.xml",
        br#"<ConfigProperties xmlns="http://www.solidworks.com/config-properties" xmlns:v="http://schemas.openxmlformats.org/officeDocument/2006/docPropsVTypes"><propertySection xmlns="" fmtid="{D5CDD505-2E9C-101B-9397-08002B2CF9AE}"><property name="Designer" pid="3" IsEquation="False"><v:lpstr>Merlin</v:lpstr></property></propertySection></ConfigProperties>"#,
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    assert_eq!(
        decoded
            .ir()
            .model
            .attributes
            .iter()
            .filter(|attribute| crate::metadata::is_saved_property_attribute(attribute))
            .count(),
        1
    );
    let source = decoded.ir().source.as_ref().unwrap();
    assert!(!source
        .attributes
        .keys()
        .any(|key| key.as_str().starts_with("sldprt_swobjects_")));
}

#[test]
fn a_configuration_property_is_an_attribute_of_its_configuration() {
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Configuration Name="Default" id="0"/></Keywords>"#,
    ));
    source.extend(make_block(
        0x43,
        "docProps/Config-0-Properties.xml",
        br#"<ConfigProperties xmlns="http://www.solidworks.com/config-properties" xmlns:v="http://schemas.openxmlformats.org/officeDocument/2006/docPropsVTypes"><propertySection xmlns="" fmtid="{D5CDD505-2E9C-101B-9397-08002B2CF9AE}"><property name="Designer" pid="3" IsEquation="False"><v:lpstr>Ada</v:lpstr></property></propertySection></ConfigProperties>"#,
    ));
    let decoded = EditableDecodeResult::from(
        SldprtCodec
            .decode(&mut Cursor::new(source), &DecodeOptions::default())
            .unwrap(),
    );
    let assert_stated = |ir: &cadmpeg_ir::document::CadIr| {
        let [configuration] = ir.design.configurations.as_slice() else {
            panic!("one stated configuration")
        };
        let saved = ir
            .model
            .attributes
            .iter()
            .filter(|attribute| crate::metadata::is_saved_property_attribute(attribute))
            .collect::<Vec<_>>();
        let [property] = saved.as_slice() else {
            panic!("one saved property")
        };
        assert_eq!(property.name, "Designer");
        assert_eq!(
            property.target,
            cadmpeg_ir::attributes::AttributeTarget::Configuration(configuration.id.clone()).into()
        );
        assert_eq!(
            property.values,
            [Some(cadmpeg_ir::attributes::AttributeValue::String(
                "Ada".into()
            ))]
        );
    };
    assert_stated(decoded.ir());
    assert!(cadmpeg_check::validate::validate_neutral(decoded.ir())
        .expect("validate the neutral model")
        .is_ok());
    let mut written = Vec::new();
    crate::test_support::plan_inherited_write(
        decoded.ir(),
        decoded.source_fidelity(),
        &mut written,
    )
    .unwrap();
    let round_trip = SldprtCodec
        .decode(&mut Cursor::new(written), &DecodeOptions::default())
        .unwrap();
    assert_stated(round_trip.ir());
}

#[test]
fn decode_preserves_unresolved_active_configuration() {
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Configuration Name="Default"/><Configuration Name="Manufacturing"/></Keywords>"#,
    ));
    source.extend(make_block(
        0x43,
        "Contents/SolidWorks",
        br#"<?xml version="1.0"?><swSolidWorks swVersion="34000"><swModel swName="Part" swConfigurationName="Missing"/></swSolidWorks>"#,
    ));
    assert_eq!(
        container::active_configuration_index(&crate::test_support::container::scan(&source)),
        None
    );

    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();

    assert!(decoded
        .ir()
        .design
        .scopes
        .iter()
        .all(|scope| scope.active_configuration.is_none()));
    assert!(decoded.report().losses.iter().any(|loss| {
        loss.code == crate::loss::SldprtLossCode::ConfigActiveIdentityUnresolved.kind()
            && loss.message.contains("0 of 3")
    }));
    assert!(cadmpeg_check::validate::validate_neutral(decoded.ir())
        .expect("validate the neutral model")
        .is_ok());
}

#[test]
fn decode_assigns_selected_partition_bodies_to_configuration() {
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Configuration Name="Default" SourceIndex="0"/></Keywords>"#,
    ));
    let decoded = EditableDecodeResult::from(
        SldprtCodec
            .decode(&mut Cursor::new(source), &DecodeOptions::default())
            .unwrap(),
    );
    let [configuration] = decoded.ir().design.configurations.as_slice() else {
        panic!("one stated configuration")
    };
    let [scope] = decoded.ir().design.scopes.as_slice() else {
        panic!("one scope")
    };
    assert_eq!(scope.active_configuration.as_ref(), Some(&configuration.id));
    assert_eq!(
        scope.unproduced,
        decoded
            .ir()
            .geometry
            .bodies
            .iter()
            .map(|body| body.id.clone())
            .collect::<std::collections::BTreeSet<_>>()
    );
    let mut written = Vec::new();
    crate::test_support::plan_inherited_write(
        decoded.ir(),
        decoded.source_fidelity(),
        &mut written,
    )
    .unwrap();
    let round_trip = SldprtCodec
        .decode(&mut Cursor::new(written), &DecodeOptions::default())
        .unwrap();
    let [configuration] = round_trip.ir().design.configurations.as_slice() else {
        panic!("one stated configuration")
    };
    let [scope] = round_trip.ir().design.scopes.as_slice() else {
        panic!("one scope")
    };
    assert_eq!(scope.active_configuration.as_ref(), Some(&configuration.id));
    assert_eq!(
        scope.unproduced,
        round_trip
            .ir()
            .geometry
            .bodies
            .iter()
            .map(|body| body.id.clone())
            .collect::<std::collections::BTreeSet<_>>()
    );
}

#[test]
fn decode_synthesizes_sparse_partition_configuration() {
    let mut source = outer_header();
    source.extend(make_block(
        0x20,
        "Contents/Config-3-Partition",
        &parasolid_with_body("partition body", "SCH_SW_33103_11000", &triangle_body()),
    ));
    assert_eq!(
        crate::test_support::container::scan(&source).blocks[0]
            .section
            .name(),
        Some("Contents/Config-3-Partition")
    );
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    assert!(decoded.ir().design.configurations.is_empty());
    assert_eq!(
        decoded.ir().source.as_ref().unwrap().attributes["active_parasolid_block"],
        "Contents/Config-3-Partition"
    );
    assert!(!decoded.ir().geometry.bodies.is_empty());

    let (mut edited, _, fidelity) = decoded.into_parts();
    let moved = edited.geometry.points[0].position().get();
    edited.geometry.points[0].set_position(
        cadmpeg_ir::scalar::FinitePoint3::new(cadmpeg_ir::math::Point3::new(
            moved.x + 1.0,
            moved.y,
            moved.z,
        ))
        .expect("a finite position is a point"),
    );
    let mut written = Vec::new();
    crate::test_support::plan_fixture_write_with_native_envelope(&edited, &fidelity, &mut written)
        .unwrap();
    let scan = crate::test_support::container::scan(&written);
    assert!(scan
        .blocks
        .iter()
        .any(|block| block.section.name() == Some("Contents/Config-3-Partition")));
    assert!(!scan
        .blocks
        .iter()
        .any(|block| block.section.name() == Some("Contents/Config-0-Partition")));
}

#[test]
fn decode_merges_colliding_configuration_sites_with_disjoint_identities() {
    let mut cur = Cursor::new(sldprt_with_colliding_sites());
    let result = SldprtCodec
        .decode(&mut cur, &DecodeOptions::default())
        .unwrap();
    assert_eq!(result.ir().geometry.faces.len(), 2);
    assert!(result
        .ir()
        .geometry
        .points
        .iter()
        .any(|point| point.position().get().x == 0.0));
    assert!(result
        .ir()
        .geometry
        .points
        .iter()
        .any(|point| point.position().get().x == 10_000.0));
    let ids: std::collections::HashSet<_> = result
        .ir()
        .geometry
        .points
        .iter()
        .map(|point| &point.id)
        .collect();
    assert_eq!(ids.len(), result.ir().geometry.points.len());
    assert!(result
        .ir()
        .geometry
        .points
        .iter()
        .all(|point| point.id.as_str().contains("@block@")));
    let report =
        cadmpeg_check::validate::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(report.is_ok(), "validation findings: {:?}", report.findings);
}

#[test]
fn decode_does_not_infer_a_source_header_for_unresolved_partition_sites() {
    let mut source = outer_header();
    source.extend(make_block(
        0x20,
        "Contents/Config-0-Partition",
        &parasolid_with_body(
            "first partition header",
            "SCH_SW_33103_11000",
            &triangle_sheet(&[owned_triangle(0, 700, 0.0)]).stream_body(),
        ),
    ));
    source.extend(make_block(
        0x21,
        "Contents/Config-1-Partition",
        &parasolid_with_body(
            "second partition header",
            "SCH_SW_33104_12000",
            &triangle_sheet(&[owned_triangle(0, 701, 10_000.0)]).stream_body(),
        ),
    ));

    let result = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let attributes = &result.ir().source.as_ref().unwrap().attributes;

    assert_eq!(
        attributes.get("sldprt_active_partition_unresolved"),
        Some(&"true".to_string())
    );
    assert!(!attributes.contains_key("parasolid_schema"));
    assert!(!attributes.contains_key("parasolid_description"));
    assert!(result
        .ir()
        .geometry
        .points
        .iter()
        .all(|point| point.id.as_str().contains("@block@")));
}

#[test]
fn decode_uses_the_active_configuration_source_site() {
    let mut source = sldprt_with_colliding_sites();
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Configuration Name="First" SourceIndex="0"/><Configuration Name="Second" SourceIndex="1"/></Keywords>"#,
    ));
    source.extend(make_block(
        0x43,
        "Contents/SolidWorks",
        br#"<swSolidWorks><swModel swConfigurationName="Second"/></swSolidWorks>"#,
    ));

    let result = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();

    let active_points = result
        .ir()
        .geometry
        .points
        .iter()
        .filter(|point| !point.id.as_str().contains("@block@"))
        .collect::<Vec<_>>();
    assert_eq!(active_points.len(), 3);
    assert!(active_points
        .iter()
        .all(|point| point.position().get().x >= 10_000.0));
    assert_eq!(
        result.ir().source.as_ref().unwrap().attributes["active_parasolid_block"],
        "Contents/Config-1-Partition"
    );
    let unplaced = result
        .report()
        .losses
        .iter()
        .find(|loss| {
            loss.code == crate::loss::SldprtLossCode::DesignConfigurationStateUnplaced.kind()
        })
        .expect("a note names the unplaced bodies");
    let [scope] = result.ir().design.scopes.as_slice() else {
        panic!("one scope: {:#?}", result.ir().design.scopes);
    };
    assert_eq!(
        scope.unproduced.len(),
        result.ir().geometry.bodies.len(),
        "{scope:#?}"
    );
    for body in &result.ir().geometry.bodies {
        assert!(scope.unproduced.contains(&body.id));
    }
    assert!(
        result
            .ir()
            .geometry
            .bodies
            .iter()
            .any(|body| unplaced.message.contains(body.id.as_str())),
        "{}",
        unplaced.message
    );
    assert!(cadmpeg_check::validate::validate_neutral(result.ir())
        .expect("validate the neutral model")
        .is_ok());
}

#[test]
fn decode_uses_the_namespaced_manifest_site_without_source_indices() {
    let mut source = sldprt_with_colliding_sites();
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Configuration Name="First"/><Configuration Name="Second"/></Keywords>"#,
    ));
    source.extend(make_block(
        0x43,
        "Contents/Features",
        br#"<?xml version="1.0"?><swSolidWorks xmlns="http://www.solidworks.com/sw2003/schema"><swModel id="model-0" swConfigurationName="First" swConfigurationId="0"/><swModel id="model-1" swConfigurationName="Second" swConfigurationId="1"/><swConfigurationList><swConfiguration swName="First" swID="0" swModelRef="model-0" swMostRecentConfiguration="NO" swConfigurationNeedsUpdate="NO"/><swConfiguration swName="Second" swID="1" swModelRef="model-1" swMostRecentConfiguration="YES" swConfigurationNeedsUpdate="NO"/></swConfigurationList></swSolidWorks>"#,
    ));

    let result = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let second = result
        .ir()
        .design
        .configurations
        .iter()
        .find(|configuration| {
            configuration
                .name
                .as_ref()
                .is_some_and(|name| name.as_str() == "Second")
        })
        .expect("manifest configuration is projected");
    let [scope] = result.ir().design.scopes.as_slice() else {
        panic!("one scope")
    };
    assert_eq!(scope.active_configuration.as_ref(), Some(&second.id));
    assert!(!result.ir().geometry.bodies.is_empty());
    assert_eq!(
        result.ir().source.as_ref().unwrap().attributes["sw_configuration_name"],
        "Second"
    );
    assert_eq!(
        result.ir().source.as_ref().unwrap().attributes["active_parasolid_block"],
        "Contents/Config-1-Partition"
    );
    assert!(!result.report().losses.iter().any(|loss| loss
        .message
        .contains("active configuration identity is unresolved")));
}

#[test]
fn multiple_model_names_without_manifest_rows_do_not_mark_the_first_active() {
    let mut source = sldprt_with_colliding_sites();
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Configuration Name="First"/><Configuration Name="Second"/></Keywords>"#,
    ));
    source.extend(make_block(0x43, "Contents/Features", br#"<swSolidWorks><swModel swConfigurationName="First"/><swModel swConfigurationName="Second"/></swSolidWorks>"#));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    assert!(!decoded
        .ir()
        .source
        .as_ref()
        .unwrap()
        .attributes
        .contains_key("sw_configuration_name"));
    assert!(decoded
        .ir()
        .design
        .scopes
        .iter()
        .all(|scope| scope.active_configuration.is_none()));
}

#[test]
fn decode_preserves_saved_manifest_name_and_body_without_keywords_or_fresh_design_claim() {
    for needs_update in ["YES", "NO"] {
        let mut source = sldprt_with_body(&triangle_body());
        let xml = format!(
            r#"<swSolidWorks xmlns="http://www.solidworks.com/sw2003/schema"><swModel id="m" swConfigurationName="Saved" swConfigurationId="0"/><swConfiguration swName="Saved" swID="0" swModelRef="m" swMostRecentConfiguration="YES" swConfigurationNeedsUpdate="{needs_update}"/></swSolidWorks>"#
        );
        source.extend(make_block(0x43, "Contents/Features", xml.as_bytes()));
        let decoded = SldprtCodec
            .decode(&mut Cursor::new(source), &DecodeOptions::default())
            .unwrap();
        assert!(decoded.ir().design.configurations.is_empty());
        assert!(!decoded.ir().geometry.bodies.is_empty());
        assert_eq!(
            decoded.ir().source.as_ref().unwrap().attributes["active_parasolid_block"],
            "Contents/Config-0-Partition"
        );
        assert_eq!(
            decoded.ir().source.as_ref().unwrap().attributes["sw_configuration_name"],
            "Saved"
        );
    }
}

#[test]
fn a_single_saved_inactive_manifest_does_not_become_active_from_body_count() {
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(0x43, "Contents/Features", br#"<swSolidWorks xmlns="http://www.solidworks.com/sw2003/schema"><swModel id="m" swConfigurationName="Saved" swConfigurationId="0"/><swConfiguration swName="Saved" swID="0" swModelRef="m" swMostRecentConfiguration="NO" swConfigurationNeedsUpdate="YES"/></swSolidWorks>"#));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    assert!(decoded.ir().design.configurations.is_empty());
    assert!(!decoded.ir().geometry.bodies.is_empty());
    let attributes = &decoded.ir().source.as_ref().unwrap().attributes;
    assert_eq!(
        attributes
            .get("sldprt_active_partition_unresolved")
            .map(String::as_str),
        Some("true")
    );
    assert!(!attributes.contains_key("active_parasolid_block"));
    assert!(!attributes.contains_key("sw_configuration_name"));
}
/// A `Config-<configuration>-FeatureBodies/LocalBodies` block with one
/// Imported feature per plain stream body (spec §3.3).
fn local_bodies_block(configuration: usize, bodies: &[Vec<u8>]) -> Vec<u8> {
    let streams = bodies
        .iter()
        .map(|body| {
            parasolid_with_body(
                ": TRANSMIT FILE created by modeller version 3500125",
                "SCH_SW_33103_11000",
                body,
            )
        })
        .collect::<Vec<_>>();
    local_streams_block(configuration, &streams)
}

fn local_streams_block(configuration: usize, streams: &[Vec<u8>]) -> Vec<u8> {
    let mut payload = u32::try_from(streams.len()).unwrap().to_le_bytes().to_vec();
    for (index, stream) in streams.iter().enumerate() {
        let name: Vec<u16> = format!("Imported{}", index + 1).encode_utf16().collect();
        payload.extend([0xff, 0xfe, 0xff, u8::try_from(name.len()).unwrap()]);
        payload.extend(name.iter().flat_map(|unit| unit.to_le_bytes()));
        push_fields(&mut payload, "u32:0 u32:1 00*5");
        payload.extend(u32::try_from(stream.len() + 5).unwrap().to_le_bytes());
        payload.push(0);
        payload.extend(stream);
    }
    make_block(
        0x46,
        &format!("Config-{configuration}-FeatureBodies/LocalBodies"),
        &payload,
    )
}

fn decode(source: Vec<u8>) -> cadmpeg_ir::codec::DecodeResult {
    SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap()
}

#[test]
fn an_empty_partition_takes_the_bodies_of_its_imported_features() {
    let mut source = sldprt_with_partition_and_deltas(&[], &[]);
    source.extend(local_bodies_block(0, &[triangle_body(), triangle_body()]));

    let decoded = decode(source);

    assert!(decoded.report().geometry_transferred());
    assert!(untaken_imported_bodies(&decoded).is_empty());
    assert_eq!(decoded.ir().geometry.bodies.len(), 2);
    assert_eq!(decoded.ir().geometry.faces.len(), 2);
    let ids: std::collections::BTreeSet<_> = decoded
        .ir()
        .geometry
        .bodies
        .iter()
        .map(|body| body.id.as_str())
        .collect();
    assert_eq!(ids.len(), 2);
    assert!(cadmpeg_check::validate::validate_neutral(decoded.ir())
        .expect("validate the neutral model")
        .is_ok());
}

#[test]
fn an_empty_partition_records_the_tolerance_of_its_imported_bodies_for_the_writer() {
    let mut source = sldprt_with_partition_and_deltas(&[], &[]);
    source.extend(local_bodies_block(
        0,
        &[crate::test_support::parasolid::triangle_body_with_resolution(1.0e-6)],
    ));

    let decoded = decode(source);

    assert_eq!(
        Some(decoded.ir().tolerances.linear),
        cadmpeg_parasolid::precision::linear_precision(1.0e-6)
    );
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let digests = &decoded.source_fidelity().codec_digests;
    assert!(LocalDigest::LinearTolerance
        .matches(&ctx, digests, decoded.ir())
        .unwrap());
}

#[test]
fn an_empty_partition_without_deltas_takes_the_bodies_of_its_imported_features() {
    let mut source = outer_header();
    source.extend(make_block(
        0x20,
        "Contents/Config-0-Partition",
        &parasolid_with_body("partition body", "SCH_SW_33103_11000", &[]),
    ));
    let alone = decode(source.clone());
    assert!(!alone.report().geometry_transferred());
    source.extend(local_bodies_block(0, &[triangle_body()]));

    let decoded = decode(source);

    assert!(decoded.report().geometry_transferred());
    assert_eq!(decoded.ir().geometry.bodies.len(), 1);
    assert_eq!(decoded.ir().geometry.faces.len(), 1);
}

fn triangle_body_with_face_tolerance(tolerance: f64) -> Vec<u8> {
    let mut body = triangle_body();
    let face = body
        .windows(3)
        .position(|head| head == [0x00, 0x0e, 0xff])
        .unwrap();
    let at = face + 11;
    assert_eq!(
        body[at..at + 8],
        cadmpeg_parasolid::records::fields::NULL_REAL_BYTES
    );
    body[at..at + 8].copy_from_slice(&tolerance.to_be_bytes());
    body
}

#[test]
fn a_partition_face_with_a_stored_tolerance_decodes() {
    let body = triangle_body_with_face_tolerance(1.0e-8);
    let decoded = decode(sldprt_with_body(&body));
    assert_eq!(decoded.ir().geometry.bodies.len(), 1);
    assert_eq!(decoded.ir().geometry.faces.len(), 1);
    assert_eq!(decoded.ir().geometry.loops.len(), 1);
    assert_eq!(decoded.ir().geometry.coedges.len(), 3);
    assert!(cadmpeg_check::validate::validate_neutral(decoded.ir())
        .unwrap()
        .is_ok());
}

/// A `Config-<configuration>-FeatureBodies/LocalBodies` block using the chained
/// entry framing (spec §3.3), with `(feature_name, in_partition_flag, stream)`.
fn chained_local_bodies_block(configuration: usize, entries: &[(&str, u32, Vec<u8>)]) -> Vec<u8> {
    use std::io::Write;
    let mut payload = u32::try_from(entries.len()).unwrap().to_le_bytes().to_vec();
    for (feature, flag, stream) in entries {
        let name: Vec<u16> = feature.encode_utf16().collect();
        payload.extend([0xff, 0xfe, 0xff, u8::try_from(name.len()).unwrap()]);
        payload.extend(name.iter().flat_map(|unit| unit.to_le_bytes()));
        payload.extend(flag.to_le_bytes());
        payload.push(0);
        let mut encoder =
            flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        encoder.write_all(stream).unwrap();
        let compressed = encoder.finish().unwrap();
        let mut chain = crate::layout::zlb_wrapper_header::MAGIC_VALUE.to_vec();
        chain.extend(u32::try_from(stream.len()).unwrap().to_le_bytes());
        chain.extend(u32::try_from(compressed.len()).unwrap().to_le_bytes());
        chain.extend(&compressed);
        chain.extend([0; 8]);
        let chain_len = u32::try_from(chain.len()).unwrap();
        payload.extend((chain_len + 5).to_le_bytes());
        payload.push(0);
        payload.extend(chain_len.to_le_bytes());
        payload.extend(chain);
    }
    make_block(
        0x46,
        &format!("Config-{configuration}-FeatureBodies/LocalBodies"),
        &payload,
    )
}

fn plain_imported_stream(body: &[u8]) -> Vec<u8> {
    parasolid_with_body(
        ": TRANSMIT FILE created by modeller version 3500125",
        "SCH_SW_33103_11000",
        body,
    )
}

#[test]
fn a_partition_with_geometry_keeps_its_own_bodies() {
    let mut source = sldprt_with_body(&triangle_body());
    let alone = decode(source.clone());
    source.extend(chained_local_bodies_block(
        0,
        &[("Imported1", 1, plain_imported_stream(&triangle_body()))],
    ));

    let decoded = decode(source);

    assert_eq!(
        decoded.ir().geometry.bodies.len(),
        alone.ir().geometry.bodies.len()
    );
    assert_eq!(
        decoded.ir().geometry.faces.len(),
        alone.ir().geometry.faces.len()
    );
    assert!(untaken_imported_bodies(&decoded).is_empty());
}

#[test]
fn a_partition_with_mixed_imported_bodies_merges_only_untouched_ones() {
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(chained_local_bodies_block(
        0,
        &[
            ("Imported3", 1, plain_imported_stream(&triangle_body())),
            ("Imported2", 0, plain_imported_stream(&triangle_body())),
            ("Imported1", 0, plain_imported_stream(&triangle_body())),
        ],
    ));

    let decoded = decode(source);

    assert!(decoded.report().geometry_transferred());
    assert!(untaken_imported_bodies(&decoded).is_empty());
    assert_eq!(decoded.ir().geometry.bodies.len(), 3);
    assert_eq!(decoded.ir().geometry.faces.len(), 3);
    assert!(cadmpeg_check::validate::validate_neutral(decoded.ir())
        .expect("validate the neutral model")
        .is_ok());
}

/// The number of bodies that each `Imported` feature of `ir` states as its
/// own, by feature name.
fn owned_body_counts(ir: &cadmpeg_ir::document::CadIr) -> Vec<(&str, Option<usize>)> {
    use cadmpeg_ir::design::feature::FeatureOperation;
    ir.design
        .features
        .iter()
        .filter_map(|feature| {
            let FeatureOperation::Stored { bodies, .. } = &feature.definition.operation else {
                return None;
            };
            Some((feature.name.as_deref()?, bodies.as_ref().map(Vec::len)))
        })
        .collect()
}

#[test]
fn an_imported_feature_states_the_untouched_bodies_that_its_entries_name() {
    let mut source = with_history(
        sldprt_with_body(&triangle_body()),
        br#"<Keywords Name="Part"><Feature Name="Imported1" id="11"/><Feature Name="Imported2" id="12"/><Feature Name="Imported3" id="13"/></Keywords>"#,
        &[
            ("moBaseBody_c", "Imported1", 11),
            ("moBaseBody_c", "Imported2", 12),
            ("moBaseBody_c", "Imported3", 13),
        ],
    );
    source.extend(chained_local_bodies_block(
        0,
        &[
            ("Imported3", 1, plain_imported_stream(&triangle_body())),
            ("Imported2", 0, plain_imported_stream(&triangle_body())),
            ("Imported1", 0, plain_imported_stream(&triangle_body())),
            ("Imported1", 0, plain_imported_stream(&triangle_body())),
        ],
    ));

    let decoded = decode(source);

    assert_eq!(decoded.ir().geometry.bodies.len(), 4);
    assert_eq!(
        owned_body_counts(decoded.ir()),
        [
            ("Imported1", Some(2)),
            ("Imported2", Some(1)),
            ("Imported3", None)
        ]
    );
    assert!(cadmpeg_check::validate::validate_neutral(decoded.ir())
        .expect("validate the neutral model")
        .is_ok());
}

#[test]
fn an_imported_feature_states_its_bodies_in_the_active_configuration_alone() {
    use cadmpeg_ir::design::feature::FeatureOperation;

    let mut source = outer_header();
    for configuration in 0..2 {
        source.extend(make_block(
            0x21,
            &format!("Contents/Config-{configuration}-Partition"),
            &parasolid_with_body("partition body", "SCH_SW_33103_11000", &triangle_body()),
        ));
        source.extend(make_block(
            0x44,
            &format!("Contents/Config-{configuration}-ResolvedFeatures"),
            &resolved_feature_classes_with_ids(&[("moBaseBody_c", "Imported1", 11)]),
        ));
    }
    source.extend(chained_local_bodies_block(
        1,
        &[("Imported1", 0, plain_imported_stream(&triangle_body()))],
    ));
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords Name="Part"><Configuration Name="First" SourceIndex="0"/><Configuration Name="Second" SourceIndex="1"/><Feature Name="Imported1" id="11"/></Keywords>"#,
    ));
    source.extend(make_block(
        0x43,
        "Contents/SolidWorks",
        br#"<swSolidWorks><swModel swConfigurationName="Second"/></swSolidWorks>"#,
    ));

    let decoded = decode(source);

    let design = &decoded.ir().design;
    assert_eq!(owned_body_counts(decoded.ir()), [("Imported1", Some(1))]);
    let [feature] = design.features.as_slice() else {
        panic!("one feature: {:#?}", design.features);
    };
    let stated = |name: &str| {
        let mut records = design.configurations.iter();
        let record = records.find(|own| own.name.as_ref().is_some_and(|own| own.as_str() == name));
        let state = record.unwrap().overrides.features.get(&feature.id)?;
        Some(state.definition.as_ref()?.operation.clone())
    };
    assert_eq!(stated("Second"), None);
    assert!(
        matches!(
            stated("First"),
            Some(FeatureOperation::Stored { bodies: None, .. })
        ),
        "{:#?}",
        design.configurations
    );
    assert!(
        design
            .evaluations
            .iter()
            .any(|evaluation| evaluation.configuration.is_some()),
        "{:#?}",
        design.evaluations
    );
    let validation = cadmpeg_check::validate::validate_neutral(decoded.ir())
        .expect("validate the neutral model");
    assert!(validation.is_ok(), "{validation:#?}");
}

#[test]
fn two_imported_features_of_one_name_state_no_bodies() {
    let mut source = with_history(
        sldprt_with_body(&triangle_body()),
        br#"<Keywords Name="Part"><Feature Name="Imported1" id="11"/><Feature Name="Imported1" id="12"/></Keywords>"#,
        &[
            ("moBaseBody_c", "Imported1", 11),
            ("moBaseBody_c", "Imported1", 12),
        ],
    );
    source.extend(chained_local_bodies_block(
        0,
        &[("Imported1", 0, plain_imported_stream(&triangle_body()))],
    ));

    let decoded = decode(source);

    assert_eq!(decoded.ir().geometry.bodies.len(), 2);
    assert!(owned_body_counts(decoded.ir())
        .iter()
        .all(|(_, bodies)| bodies.is_none()));
}

#[test]
fn an_imported_body_that_is_not_transferred_is_counted() {
    let mut stream = crate::test_support::parasolid::sequence::body_without_a_stored_surface();
    let (partition, plain) = (b"(partition)", b"created now");
    let at = stream
        .windows(partition.len())
        .position(|bytes| bytes == partition)
        .unwrap();
    stream[at..at + plain.len()].copy_from_slice(plain);
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(chained_local_bodies_block(0, &[("Imported1", 0, stream)]));

    let decoded = decode(source);

    assert_eq!(decoded.ir().geometry.bodies.len(), 1);
    assert_eq!(untransferred_bodies(&decoded).len(), 1);
    assert!(untransferred_bodies(&decoded)[0].starts_with("1 stored face-bearing body/bodies"));
}

fn untransferred_bodies(decoded: &cadmpeg_ir::codec::DecodeResult) -> Vec<&str> {
    let code = crate::loss::SldprtLossCode::GeometryBodiesNotTransferred.kind();
    decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == code)
        .map(|loss| loss.message.as_str())
        .collect()
}

#[test]
fn an_unframed_local_bodies_section_beside_geometry_reports_loss() {
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(local_bodies_block(0, &[triangle_body()]));

    let decoded = decode(source);

    assert_eq!(decoded.ir().geometry.bodies.len(), 1);
    assert_eq!(
        untaken_imported_bodies(&decoded),
        [(
            "geometry.imported-bodies-not-transferred",
            "configuration index 0: 1 imported body stream(s) of its Config-0-FeatureBodies \
             lie in a section that does not follow the framed entry layout, alongside a \
             populated partition, and are not decoded."
        )]
    );
}

#[test]
fn a_partition_with_unknown_local_body_flag_reports_loss_without_merging() {
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(chained_local_bodies_block(
        0,
        &[("Imported1", 2, plain_imported_stream(&triangle_body()))],
    ));

    let decoded = decode(source);

    assert_eq!(decoded.ir().geometry.bodies.len(), 1);
    assert_eq!(
        untaken_imported_bodies(&decoded),
        [(
            "geometry.imported-bodies-not-transferred",
            "configuration index 0: 1 imported body stream(s) of its Config-0-FeatureBodies \
             carry an unrecognized entry flag or offset alongside a populated partition and are \
             not decoded."
        )]
    );
}

#[test]
fn an_alternate_partition_with_geometry_merges_its_untouched_imported_bodies() {
    let mut source = outer_header();
    source.extend(make_block(
        0x21,
        "Contents/Config-0-Partition",
        &parasolid_with_body("partition body", "SCH_SW_33103_11000", &triangle_body()),
    ));
    source.extend(make_block(
        0x21,
        "Contents/Config-1-Partition",
        &parasolid_with_body("partition body", "SCH_SW_33103_11000", &triangle_body()),
    ));
    source.extend(chained_local_bodies_block(
        1,
        &[
            ("Imported1", 0, plain_imported_stream(&triangle_body())),
            ("Imported2", 1, plain_imported_stream(&triangle_body())),
        ],
    ));

    let decoded = decode(source);

    assert!(untaken_imported_bodies(&decoded).is_empty());
    assert_eq!(decoded.ir().geometry.bodies.len(), 3);
    let ids: std::collections::BTreeSet<_> = decoded
        .ir()
        .geometry
        .bodies
        .iter()
        .map(|body| body.id.as_str())
        .collect();
    assert_eq!(ids.len(), 3);
    assert!(ids.iter().any(|id| id.contains('+')));
    assert!(cadmpeg_check::validate::validate_neutral(decoded.ir())
        .expect("validate the neutral model")
        .is_ok());
}

#[test]
fn an_unreadable_untouched_imported_body_is_given_up_without_losing_partition_geometry() {
    let mut source = sldprt_with_body(&triangle_body());
    let mut bad_block = chained_local_bodies_block(
        0,
        &[("Imported1", 0, plain_imported_stream(&triangle_body()))],
    );
    *bad_block.last_mut().unwrap() ^= 0xff;
    source.extend(bad_block);

    let decoded = decode(source);

    assert!(decoded.report().geometry_transferred());
    assert_eq!(decoded.ir().geometry.bodies.len(), 1);
    assert!(!decoded.report().losses.is_empty());
}

#[test]
fn local_bodies_entries_accept_extended_names_and_reject_malformed_framing() {
    use super::super::{local_bodies_entries, LocalBodyEntry};
    let mut payload = 1u32.to_le_bytes().to_vec();
    let long_name = "I".repeat(260);
    let units: Vec<u16> = long_name.encode_utf16().collect();
    payload.extend([0xff, 0xfe, 0xff, 0xff]);
    payload.extend(u16::try_from(units.len()).unwrap().to_le_bytes());
    payload.extend(units.iter().flat_map(|unit| unit.to_le_bytes()));
    payload.extend(0u32.to_le_bytes());
    payload.push(0);
    let chain = vec![0xaa; 12];
    payload.extend(u32::try_from(chain.len() + 5).unwrap().to_le_bytes());
    payload.push(0);
    let chain_offset = payload.len();
    payload.extend(u32::try_from(chain.len()).unwrap().to_le_bytes());
    payload.extend(&chain);

    assert_eq!(
        local_bodies_entries(&payload),
        Some(std::collections::BTreeMap::from([(
            chain_offset,
            LocalBodyEntry {
                feature: Some(long_name),
                flag: 0
            }
        )]))
    );

    let mut trailing = payload.clone();
    trailing.push(0);
    assert_eq!(local_bodies_entries(&trailing), None);

    let mut bad_pad = payload.clone();
    bad_pad[chain_offset - 6] = 1;
    assert_eq!(local_bodies_entries(&bad_pad), None);

    let mut bad_span = payload;
    bad_span[chain_offset - 5] ^= 1;
    assert_eq!(local_bodies_entries(&bad_span), None);
}

/// `docs/formats/sldprt.md` §3.3: an entry can count the bodies of its feature, each with a state
/// flag.
#[test]
fn an_entry_can_list_several_bodies() {
    use super::super::{local_bodies_entries, LocalBodyEntry};
    let name = |name: &str| {
        let units = name.encode_utf16().flat_map(u16::to_le_bytes);
        let head = [0xff, 0xfe, 0xff, u8::try_from(name.len()).unwrap()];
        head.into_iter().chain(units).collect::<Vec<_>>()
    };
    let chain = [0xaa; 12];
    let body = |payload: &mut Vec<u8>, flag: u32| {
        payload.extend(flag.to_le_bytes());
        payload.push(0);
        payload.extend(17u32.to_le_bytes());
        payload.push(0);
        let at = payload.len();
        payload.extend(12u32.to_le_bytes());
        payload.extend(chain);
        at
    };
    let mut payload = 3u32.to_le_bytes().to_vec();
    payload.extend(name("One"));
    payload.extend([0, 0, 0, 0, 2, 0, 0, 0]);
    let first = body(&mut payload, 1);
    let second = body(&mut payload, 0);
    payload.extend(name("Two"));
    payload.extend([0, 0, 0, 0, 1, 0, 0, 0]);
    let third = body(&mut payload, 0);
    payload.extend(name("Three"));
    let fourth = body(&mut payload, 1);
    let entry = |feature: &str, flag| LocalBodyEntry {
        feature: Some(feature.to_owned()),
        flag,
    };
    let entries = std::collections::BTreeMap::from([
        (first, entry("One", 1)),
        (second, entry("One", 0)),
        (third, entry("Two", 0)),
        (fourth, entry("Three", 1)),
    ]);
    assert_eq!(local_bodies_entries(&payload), Some(entries));
    let count = first - 14;
    payload[count] = 3;
    assert_eq!(local_bodies_entries(&payload), None);
    payload[count] = 0;
    assert_eq!(local_bodies_entries(&payload), None);
}

fn empty_model_block(section: &str) -> Vec<u8> {
    let mut payload = parasolid_with_body("partition body", "SCH_SW_33103_11000", &[]);
    payload.extend(parasolid_with_body(
        "deltas body",
        "SCH_SW_33103_11000",
        &[],
    ));
    make_block(0x20, section, &payload)
}

#[test]
fn imported_bodies_stay_out_while_another_site_has_geometry() {
    let mut source = outer_header();
    source.extend(make_block(
        0x21,
        "Contents/Config-0-Partition",
        &parasolid_with_body("partition body", "SCH_SW_33103_11000", &triangle_body()),
    ));
    source.extend(empty_model_block("Contents/Config-1-Partition"));
    let alone = decode(source.clone());
    source.extend(local_bodies_block(1, &[triangle_body()]));

    let decoded = decode(source);

    assert_eq!(
        decoded.ir().geometry.bodies.len(),
        alone.ir().geometry.bodies.len()
    );
    assert_eq!(
        untaken_imported_bodies(&decoded),
        [(
            "config.state-imported-bodies-not-transferred",
            "configuration index 1: its partition holds no body, and the 1 imported body \
             stream(s) of its Config-1-FeatureBodies are not decoded."
        )]
    );
}

#[test]
fn imported_bodies_of_a_given_up_partition_name_it_given_up() {
    let mut source = outer_header();
    source.extend(make_block(
        0x21,
        "Contents/Config-0-Partition",
        &parasolid_with_body("partition body", "SCH_SW_33103_11000", &triangle_body()),
    ));
    let mut damaged = make_block(
        0x21,
        "Contents/Config-1-Partition",
        &parasolid_with_body("partition body", "SCH_SW_33103_11000", &triangle_body()),
    );
    damaged[crate::layout::block_frame_header::CRC32] ^= 0xff;
    source.extend(damaged);
    source.extend(local_bodies_block(1, &[triangle_body()]));

    let decoded = decode(source);

    assert_eq!(
        untaken_imported_bodies(&decoded),
        [(
            "config.state-imported-bodies-not-transferred",
            "configuration index 1: its partition is given up, and the 1 imported body \
             stream(s) of its Config-1-FeatureBodies are not decoded."
        )]
    );
}

#[test]
fn a_given_up_container_part_names_the_partition_of_its_configuration() {
    use cadmpeg_ir::unknown::part::{DecodeParts, Part};
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let parts = [
        (container::NATIVE_BLOCK_PART, "Contents/Config-2-Partition"),
        (
            container::PARASOLID_STREAMS_PART,
            "Contents/Config-3-Deltas",
        ),
        (container::COMPOUND_STREAM_PART, "Config-4-Properties"),
        ("parasolid-site", "Contents/Config-5-Partition"),
        (container::COMPOUND_STREAM_PART, "Contents/Config-6-Body"),
    ]
    .map(|(kind, name)| {
        ctx.give_up_part(
            Part::at(
                "sldprt",
                kind,
                0,
                b"bytes",
                [cadmpeg_core::decode::ArenaClass::Model],
            )
            .named(name),
            cadmpeg_ir::unknown::part::Cause::Unreadable,
            cadmpeg_core::CodecError::malformed("damaged"),
        )
        .unwrap()
    });
    let mut scan = container::ContainerScan {
        source_image: &[],
        version: None,
        blocks: Vec::new(),
        directory: Vec::new(),
        cache_cells: Vec::new(),
        compound_streams: Vec::new(),
        solidworks: container::SolidWorksEnvelopeScan::default(),
        given_up: Vec::new(),
        noncanonical: Vec::new(),
        configuration_bodies: false,
    };
    assert_eq!(
        super::super::partitions_given_up(&scan, &parts),
        std::collections::BTreeSet::from([2])
    );
    scan.configuration_bodies = true;
    assert_eq!(
        super::super::partitions_given_up(&scan, &parts),
        std::collections::BTreeSet::from([2, 6])
    );
}

#[test]
fn a_partition_without_content_is_given_up_beside_the_bodies_of_a_component() {
    let mut records = crate::test_support::parasolid::entity51(1, 10, 0, &[]);
    records.extend([0; 8]);
    let partition = |body: &[u8]| parasolid_with_body("partition body", "SCH_SW_33103_11000", body);
    let mut source = outer_header();
    source.extend(make_block(
        0x20,
        "Contents/Config-0-Partition",
        &partition(&records),
    ));
    source.extend(make_block(
        0x20,
        "Attachments/Config-0_caBodyPartition_00000000000000a1",
        &partition(&triangle_body()),
    ));
    let arena = DecodeArena::new();
    let (ctx, root) =
        DecodeContext::from_root_bytes(&source, &arena, &DecodePolicy::service()).unwrap();
    let mut scan = container::scan(&ctx, root).unwrap();
    let scan = super::super::ScannedPart::Owned(&mut scan);
    let changed = scan
        .sections()
        .filter(|section| {
            section
                .name()
                .is_some_and(|name| container::component_body_section(name).is_some())
        })
        .map(container::Section::site_key)
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(changed.len(), 1);
    let placed = crate::assembly::ComponentSites {
        changed: Some(changed),
        ..Default::default()
    };
    let classification = crate::dialect::classify_layers(&scan).unwrap();
    let streams = super::super::active_body_streams(&scan);
    assert_eq!(streams.len(), 1);

    let mut given_up = Vec::new();
    let (decoded, _) = super::super::try_decode_brep(
        &ctx,
        &scan,
        &streams,
        &placed,
        &classification,
        &mut Vec::new(),
        &mut given_up,
    )
    .unwrap()
    .expect("the bodies of the component");

    assert_eq!(decoded.brep.bodies.len(), 1);
    assert_eq!(given_up.len(), 1);
    assert_eq!(
        decoded.given_up_partitions,
        std::collections::BTreeSet::from([0])
    );
}

#[test]
fn a_given_up_active_partition_states_no_body_of_the_active_configuration() {
    let a = mint::<cadmpeg_ir::ids::BodyId>("test:model:body#a");
    let b = mint::<cadmpeg_ir::ids::BodyId>("test:model:body#b");
    let ir = cadmpeg_ir::document::CadIr::empty();
    let partitions = [(0, vec![a.clone()]), (2, vec![b.clone()])];
    let (current, others) = super::super::configuration_body_roles(&ir, &partitions, true);
    assert!(current.is_empty());
    assert_eq!(others, std::collections::HashSet::from([a, b]));
}

fn untaken_imported_bodies(decoded: &cadmpeg_ir::codec::DecodeResult) -> Vec<(&str, &str)> {
    use crate::loss::SldprtLossCode;
    let kinds = [
        SldprtLossCode::ConfigStateImportedBodiesNotTransferred.kind(),
        SldprtLossCode::GeometryImportedBodiesNotTransferred.kind(),
    ];
    decoded
        .report()
        .losses
        .iter()
        .filter(|loss| kinds.contains(&loss.code))
        .map(|loss| (loss.code.local_code(), loss.message.as_str()))
        .collect()
}

#[test]
fn imported_bodies_need_a_configuration() {
    let mut source = outer_header();
    source.extend(empty_model_block("Contents/Model"));
    source.extend(local_bodies_block(0, &[triangle_body()]));

    let decoded = decode(source);

    assert!(decoded.ir().geometry.bodies.is_empty());
}

#[test]
fn imported_bodies_of_another_configuration_are_not_taken() {
    let mut source = sldprt_with_partition_and_deltas(&[], &[]);
    source.extend(local_bodies_block(1, &[triangle_body()]));

    let decoded = decode(source);

    assert!(decoded.ir().geometry.bodies.is_empty());
    assert_eq!(
        untaken_imported_bodies(&decoded),
        [(
            "config.state-imported-bodies-not-transferred",
            "configuration index 1: the file stores no partition of it, and the 1 imported \
             body stream(s) of its Config-1-FeatureBodies are not decoded."
        )]
    );
}

#[test]
fn untaken_imported_bodies_of_the_active_configuration_are_an_error() {
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(0x43, "Contents/Features", br#"<swSolidWorks xmlns="http://www.solidworks.com/sw2003/schema"><swModel id="2" swConfigurationName="Default" swConfigurationId="0"/><swModel id="9" swConfigurationName="Other" swConfigurationId="1"/><swConfiguration id="1" swName="Default" swID="0" swModelRef="2" swMostRecentConfiguration="NO" swConfigurationNeedsUpdate="NO"/><swConfiguration id="8" swName="Other" swID="1" swModelRef="9" swMostRecentConfiguration="YES" swConfigurationNeedsUpdate="NO"/></swSolidWorks>"#));
    source.extend(local_bodies_block(1, &[triangle_body()]));

    let decoded = decode(source);

    assert_eq!(
        untaken_imported_bodies(&decoded),
        [(
            "geometry.imported-bodies-not-transferred",
            "configuration index 1: the file stores no partition of it, and the 1 imported \
             body stream(s) of its Config-1-FeatureBodies are not decoded."
        )]
    );
}

#[test]
fn imported_body_topology_preserves_wide_node_references() {
    for base in [0x7ff0, 0xffe0, 0x17ee0, 0x17f00, 0x17fe0, 0x12b00, 0x12d00] {
        let stream = crate::test_support::parasolid::wide::triangle(base);
        let mut source = sldprt_with_partition_and_deltas(&[], &[]);
        source.extend(local_streams_block(0, &[stream]));
        let decoded = decode(source);
        let geometry = &decoded.ir().geometry;
        assert_eq!(
            geometry.bodies.len(),
            1,
            "{base:#x}: {:?}",
            decoded.report().losses
        );
        assert_eq!(geometry.faces.len(), 1);
        assert_eq!(geometry.loops.len(), 1);
        assert_eq!(geometry.coedges.len(), 3);
        assert_eq!(geometry.vertices.len(), 3);
        assert!(geometry
            .points
            .iter()
            .any(|point| point.position().get().x == 1.0));
        assert!(geometry
            .points
            .iter()
            .any(|point| point.position().get().y == 1.0));
        assert!(cadmpeg_check::validate::validate_neutral(decoded.ir())
            .unwrap()
            .is_ok());
    }
}
