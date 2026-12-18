//! Tests for the `assembly` module.

use super::super::CLASS_MARKER;
use super::{
    configuration_name, empty_unfinished_marks, legacy_feature_input_section,
    scalar_archive_classes,
};
use crate::carchive::reader::{ParameterRecord, V};
use crate::carchive::{Status, Walk};
use crate::loss::SldprtLossCode;
use crate::records::ArchiveParameterClass;
use crate::test_support::carchive::{
    sldprt_with_archive_parameter, sldprt_with_stopped_archive_walk,
};
use crate::test_support::container::scan;
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::annotations::Annotations;
use cadmpeg_ir::report::loss::LossNote;
use std::sync::Arc;

#[test]
fn legacy_feature_input_section_is_an_exact_numeric_config_stream() {
    assert!(legacy_feature_input_section("Contents/Config-0"));
    assert!(legacy_feature_input_section("Contents\\Config-37"));
    assert!(!legacy_feature_input_section("Contents/Config-0-Partition"));
    assert!(!legacy_feature_input_section("Contents/Config-name"));
    assert!(!legacy_feature_input_section("Other/Config-0"));
}

#[test]
fn legacy_sketch_object_stream_requires_a_sketch_and_entity_declaration() {
    let declaration = |name: &str| {
        let mut bytes = CLASS_MARKER.to_vec();
        bytes.extend_from_slice(&u16::try_from(name.len()).unwrap().to_le_bytes());
        bytes.extend_from_slice(name.as_bytes());
        bytes
    };
    let mut payload = declaration("sgSketch");
    assert!(!super::legacy_sketch_object_stream(&payload).unwrap());

    payload.extend_from_slice(&declaration("sgPointHandle"));
    assert!(super::legacy_sketch_object_stream(&payload).unwrap());

    assert!(!super::legacy_sketch_object_stream(&declaration("sgPointHandle")).unwrap());
}

fn parameter(class: &str, value_at: usize) -> ParameterRecord {
    ParameterRecord {
        class: Arc::from(class),
        name: V::None,
        value: 0.0,
        at: 0,
        value_at,
        object_id: None,
    }
}

#[test]
fn configuration_names_strip_the_resolved_features_suffix() {
    assert_eq!(
        configuration_name("Contents/Config-3-ResolvedFeatures").as_deref(),
        Some("Contents/Config-3")
    );
    assert_eq!(
        configuration_name("contents\\config-0-resolvedfeatures").as_deref(),
        Some("contents/config-0")
    );
    assert_eq!(configuration_name("Contents/Config-3"), None);
    assert_eq!(configuration_name("Contents/Config-3-Other"), None);
}

#[test]
fn scalar_archive_classes_map_each_value_offset() {
    let walk = Walk {
        status: Status::End,
        sketch_profiles: Vec::new(),
        sketch_planes: Vec::new(),
        face_refs: Vec::new(),
        plane_face_refs: std::collections::HashMap::new(),
        known_tags: std::collections::HashMap::new(),
        marks: Vec::new(),
        native_body_lists: Vec::new(),
        hole_scopes: Vec::new(),
        cabinet_tails: Vec::new(),
        scale_tails: Vec::new(),
        macro_meshes: Vec::new(),
        layout_assumptions: Vec::new(),
        profile_inputs: Vec::new(),
        pattern_seeds: Vec::new(),
        base_bodies: Vec::new(),
        sheet_allowances: Vec::new(),
        trace: Vec::new(),
        parameters: vec![
            parameter("moLengthParameter_c", 42),
            parameter("moAngleParameter_c", 43),
            parameter("moNodeName_c", 44),
        ],
        tops: 1,
        stop_site: None,
        stop_at: 0,
    };
    let classes = scalar_archive_classes(&walk);
    assert_eq!(classes.get(&42), Some(&ArchiveParameterClass::Length));
    assert_eq!(classes.get(&43), Some(&ArchiveParameterClass::Angle));
    assert!(!classes.contains_key(&44));
}

#[test]
fn archive_parameter_classes_serialize_as_snake_case() {
    for (class, text) in [
        (ArchiveParameterClass::Length, "\"length\""),
        (ArchiveParameterClass::Angle, "\"angle\""),
        (ArchiveParameterClass::Scaler, "\"scaler\""),
        (ArchiveParameterClass::Integer, "\"integer\""),
    ] {
        assert_eq!(json::to_string(&class).unwrap(), text);
    }
}

fn lanes_of(bytes: &[u8]) -> (Vec<crate::records::FeatureInputLane>, Vec<LossNote>) {
    let scan = scan(bytes);
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let mut annotations = Annotations::default();
    let mut losses = Vec::new();
    let (lanes, _, _, _, _, _, _, _) =
        super::lanes(&ctx, &scan, &mut annotations, &mut losses, &mut [])
            .expect("lane assembly succeeds");
    (lanes, losses)
}

#[test]
fn a_reconciled_archive_walk_types_the_lane_scalar() {
    let (lanes, losses) = lanes_of(&sldprt_with_archive_parameter());
    assert_eq!(lanes.len(), 1);
    assert_eq!(lanes[0].scalars.len(), 1);
    assert_eq!(
        lanes[0].scalars[0].archive_class,
        Some(ArchiveParameterClass::Length)
    );
    assert_eq!(lanes[0].scalars[0].archive_object_id, Some(1));
    assert_eq!(losses.len(), 0);
}

#[test]
fn a_stopped_archive_walk_charges_a_loss_and_keeps_the_identifiers_it_read() {
    let (lanes, losses) = lanes_of(&sldprt_with_stopped_archive_walk());
    assert_eq!(lanes.len(), 1);
    assert_eq!(lanes[0].scalars.len(), 1);
    assert_eq!(lanes[0].scalars[0].archive_class, None);
    assert_eq!(lanes[0].scalars[0].archive_object_id, Some(1));
    assert!(losses
        .iter()
        .any(|note| note.code == SldprtLossCode::FeatureInputArchiveWalkStopped.kind()));
}

#[test]
fn a_macro_part_depth_stop_charges_the_archive_walk_loss() {
    use crate::test_support::carchive::{
        config_object_stream_declaring, macro_feature_depth_stream,
    };
    use crate::test_support::container::{make_block, outer_header};
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, ResourceLimits};

    let mut bytes = outer_header();
    bytes.extend(make_block(
        0x20,
        "Contents/Config-0",
        &config_object_stream_declaring("moMacroFeature_c"),
    ));
    bytes.extend(make_block(
        0x21,
        "Contents/Config-0-ResolvedFeatures",
        &macro_feature_depth_stream(),
    ));
    let scan = scan(&bytes);
    let policy = DecodePolicy {
        limits: ResourceLimits {
            max_recursion_depth: 2,
            ..ResourceLimits::desktop()
        },
    };
    let arena = DecodeArena::new();
    let (ctx, _root) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
    let mut annotations = Annotations::default();
    let mut losses = Vec::new();
    super::lanes(&ctx, &scan, &mut annotations, &mut losses, &mut []).unwrap();
    assert!(losses.iter().any(|note| {
        note.code == SldprtLossCode::FeatureInputArchiveWalkStopped.kind()
            && note.message.contains("nesting limit")
    }));
    assert!(ctx.resource_refusal().is_none());
}

#[test]
fn an_unconfirmed_map_keeps_a_walk_that_stopped_at_the_nesting_limit() {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, ResourceLimits};
    let bytes = crate::test_support::carchive::macro_feature_depth_stream();
    let policy = DecodePolicy {
        limits: ResourceLimits {
            max_recursion_depth: 1,
            ..ResourceLimits::desktop()
        },
    };
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
    let known = std::collections::BTreeMap::from([
        (4, "moNodeName_c".into()),
        (7, "moMacroFeature_c".into()),
    ]);
    let walk = crate::carchive::walk_configuration(&ctx, &known, &bytes, Some(17000), &[])
        .unwrap()
        .unwrap();
    assert_eq!(
        walk.status,
        Status::Stop(crate::carchive::reader::Stop::DepthLimit)
    );
    assert!(super::keep_archive_walk(false, &walk.status));
    assert!(walk.stop_description().unwrap().contains("nesting limit"));
    assert!(!super::keep_archive_walk(
        false,
        &Status::Stop(crate::carchive::reader::Stop::End(0))
    ));
}

#[test]
fn a_mark_record_in_the_object_a_walk_stopped_in_spans_nothing() {
    let mark = |at: usize, end: usize| crate::carchive::reader::MarkOwner {
        at,
        end,
        owner: Some("Chamfer1".to_owned()),
    };
    let mut marks = vec![mark(100, 160), mark(300, 900)];
    empty_unfinished_marks(&mut marks, 250);
    assert_eq!((marks[0].at, marks[0].end), (100, 160));
    assert_eq!((marks[1].at, marks[1].end), (300, 300));
    assert_eq!(marks[1].owner.as_deref(), Some("Chamfer1"));
}
