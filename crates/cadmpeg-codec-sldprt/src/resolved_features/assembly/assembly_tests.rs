//! Tests for the `assembly` module.

use super::{
    chamfer_identity_tail_losses, configuration_name, edge_mark_spans, empty_unfinished_marks,
    fillet_zero_block_losses, keep_settled_marks, legacy_feature_input_section,
    scalar_archive_classes, stopped_chamfer_operand_loss,
};
use crate::carchive::reader::{MarkOwner, ParameterRecord, V};
use crate::carchive::{Status, Walk};
use crate::loss::SldprtLossCode;
use crate::records::ArchiveParameterClass;
use crate::test_support::carchive::{
    compound_parameters, declaration, resolved_features_stream, sldprt_with_archive_parameter,
    sldprt_with_stopped_archive_walk, sldprt_with_version, Written,
};
use crate::test_support::container::{make_block, outer_header, scan};
use crate::test_support::recursion_depth_policy;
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

/// A walk that read `parameters` and `marks` and ended.
fn walk_of(parameters: Vec<ParameterRecord>, marks: Vec<MarkOwner>) -> Walk {
    Walk {
        status: Status::End,
        sketch_profiles: Vec::new(),
        sketch_planes: Vec::new(),
        texts: Vec::new(),
        sweeps: Vec::new(),
        face_refs: Vec::new(),
        end_specs: Vec::new(),
        edge_refs: Vec::new(),
        entities: Vec::new(),
        fillet_lists: Vec::new(),
        edge_radii: Vec::new(),
        contexts: Vec::new(),
        threads: Vec::new(),
        flat_faces: Vec::new(),
        lines: Vec::new(),
        thread_values: Vec::new(),
        thin_walls: Vec::new(),
        turn_ends: Vec::new(),
        surface_turns: Vec::new(),
        reference_lists: Vec::new(),
        chamfers: Vec::new(),
        combine_words: Vec::new(),
        mesh_sources: Vec::new(),
        displayed: Vec::new(),
        feature_children: Vec::new(),
        extensions: Vec::new(),
        curve_contacts: Vec::new(),
        loft_merges: Vec::new(),
        mirrors: Vec::new(),
        starts: Vec::new(),
        start_types: Vec::new(),
        plane_face_refs: std::collections::HashMap::new(),
        known_tags: std::collections::HashMap::new(),
        long_tags: std::collections::HashMap::new(),
        marks,
        jumped: false,
        native_body_lists: Vec::new(),
        hole_scopes: Vec::new(),
        made_bodies: Vec::new(),
        hole_targets: Vec::new(),
        cabinet_tails: Vec::new(),
        block_flags: Vec::new(),
        scale_tails: Vec::new(),
        macro_meshes: Vec::new(),
        layout_assumptions: Vec::new(),
        chamfer_identity_tails: Vec::new(),
        fillet_zero_blocks: Vec::new(),
        profile_inputs: Vec::new(),
        pattern_seeds: Vec::new(),
        base_bodies: Vec::new(),
        sheet_allowances: Vec::new(),
        trace: Vec::new(),
        parameters,
        tops: 1,
        stop_site: None,
        stop_at: 0,
        counter: 0,
        open_at_stop: Vec::new(),
        stopped_in: None,
    }
}

#[test]
fn scalar_archive_classes_map_each_value_offset() {
    let walk = walk_of(
        vec![
            parameter("moLengthParameter_c", 42),
            parameter("moAngleParameter_c", 43),
            parameter("moNodeName_c", 44),
        ],
        Vec::new(),
    );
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

fn charged(losses: &[LossNote], code: SldprtLossCode) -> bool {
    losses.iter().any(|note| note.code == code.kind())
}

/// A `swVersion` of a compound-file part.
const COMPOUND_VERSION: u32 = 7000;

const ANGLE: Written = Written::Declared("moAngleParameter_c");
const INTEGER: Written = Written::Declared("moIntegerParameter_c");

/// The lanes and losses of a part whose `Config-0` stream ends at map count
/// 9 and whose `ResolvedFeatures` stream holds `objects` in the compound-file
/// form, optionally followed by an object of an unknown class.
fn compound_lanes(
    objects: &[(Written, bool)],
    stopped: bool,
) -> (Vec<crate::records::FeatureInputLane>, Vec<LossNote>) {
    let mut stream = compound_parameters(objects);
    if stopped {
        stream.extend(declaration("xyz"));
        stream.extend_from_slice(&[0; 8]);
    }
    lanes_of(&sldprt_with_version(&stream, Some(COMPOUND_VERSION)))
}

fn every_scalar_typed(lanes: &[crate::records::FeatureInputLane]) -> bool {
    lanes[0]
        .scalars
        .iter()
        .all(|scalar| scalar.archive_class.is_some())
}

#[test]
fn a_class_tag_of_a_compound_stream_pins_its_opening_count() {
    let (lanes, losses) = compound_lanes(&[(ANGLE, false), (Written::Tagged(9), false)], false);
    assert_eq!(lanes.len(), 1);
    assert_eq!(lanes[0].scalars.len(), 2);
    for scalar in &lanes[0].scalars {
        assert_eq!(scalar.archive_class, Some(ArchiveParameterClass::Angle));
    }
    assert!(!charged(
        &losses,
        SldprtLossCode::FeatureInputMapCountUnstated
    ));
    assert!(!charged(
        &losses,
        SldprtLossCode::FeatureInputArchiveWalkStopped
    ));
}

/// A declared parameter takes three map indices: its class, its object and
/// its name object. The tag `12` names the second declared class from count
/// 9 and the first from count 12; only the walk from 9 reads its object, so
/// 9 is pinned, where `Config-0` ends.
#[test]
fn the_candidate_count_whose_walk_reads_furthest_is_pinned() {
    let objects = [
        (INTEGER, true),
        (ANGLE, false),
        (Written::Tagged(12), false),
    ];
    let (lanes, losses) = compound_lanes(&objects, false);
    assert_eq!(lanes[0].scalars.len(), 3);
    assert!(every_scalar_typed(&lanes));
    assert!(!charged(
        &losses,
        SldprtLossCode::FeatureInputMapCountUnstated
    ));
}

/// Two candidate counts whose walks both read to the end pin none.
#[test]
fn two_candidate_counts_that_read_equally_far_pin_none() {
    let objects = [
        (ANGLE, false),
        (Written::Declared("moLengthParameter_c"), false),
        (Written::Tagged(12), false),
    ];
    let (_, losses) = compound_lanes(&objects, false);
    assert!(charged(
        &losses,
        SldprtLossCode::FeatureInputMapCountUnstated
    ));
}

/// A walk from a pinned count that the class-index scan of `Config-0`
/// reconciles is kept when it stops past the pinning tag, and the count is
/// charged as unconfirmed.
#[test]
fn a_stopped_walk_from_a_reconciled_pinned_count_is_kept() {
    let objects = [
        (INTEGER, true),
        (ANGLE, false),
        (Written::Tagged(12), false),
    ];
    let (_, losses) = compound_lanes(&objects, true);
    assert!(charged(
        &losses,
        SldprtLossCode::FeatureInputArchiveWalkStopped
    ));
    assert!(losses.iter().any(|note| {
        note.code == SldprtLossCode::FeatureArchiveLayoutAssumed.kind()
            && note
                .message
                .contains("no walk to the end of the stream confirms the count")
    }));
    assert!(!charged(
        &losses,
        SldprtLossCode::FeatureInputMapCountUnstated
    ));
}

/// The tag `14` pins count 14, but `Config-0` ends at 9: the walk is kept
/// only when it reads to the end of the stream.
#[test]
fn a_walk_from_an_unconfirmed_pinned_count_is_kept_only_when_it_ends() {
    let objects = [
        (ANGLE, false),
        (INTEGER, true),
        (Written::Tagged(14), false),
    ];
    let (lanes, losses) = compound_lanes(&objects, false);
    assert!(every_scalar_typed(&lanes));
    assert!(!charged(
        &losses,
        SldprtLossCode::FeatureInputMapCountUnstated
    ));
    let (_, losses) = compound_lanes(&objects, true);
    assert!(charged(
        &losses,
        SldprtLossCode::FeatureInputMapCountUnstated
    ));
    assert!(!charged(
        &losses,
        SldprtLossCode::FeatureInputArchiveWalkStopped
    ));
}

#[test]
fn a_compound_stream_without_a_pinning_tag_opens_at_the_scanned_count() {
    let (lanes, losses) = compound_lanes(&[(ANGLE, false)], false);
    assert_eq!(lanes[0].scalars.len(), 1);
    assert_eq!(
        lanes[0].scalars[0].archive_class,
        Some(ArchiveParameterClass::Angle)
    );
    assert!(charged(
        &losses,
        SldprtLossCode::FeatureArchiveLayoutAssumed
    ));
    assert!(!charged(
        &losses,
        SldprtLossCode::FeatureInputMapCountUnstated
    ));
}

#[test]
fn a_compound_stream_whose_count_no_tag_pins_charges_a_loss() {
    let mut stream = vec![0, 0];
    stream.extend(declaration("xyz"));
    stream.extend_from_slice(&[0; 8]);
    let (lanes, losses) = lanes_of(&sldprt_with_version(&stream, Some(COMPOUND_VERSION)));
    assert_eq!(lanes.len(), 1);
    assert!(charged(
        &losses,
        SldprtLossCode::FeatureInputMapCountUnstated
    ));
}

#[test]
fn a_config_section_that_does_not_read_charges_a_loss_and_keeps_the_lane() {
    let mut config = vec![0; 22];
    config.extend_from_slice(b"moScale_c");
    let mut file = outer_header();
    file.extend_from_slice(&make_block(0x20, "Contents/Config-0", &config));
    file.extend_from_slice(&make_block(
        0x21,
        "Contents/Config-0-ResolvedFeatures",
        &resolved_features_stream(),
    ));
    let (lanes, losses) = lanes_of(&file);
    assert_eq!(lanes.len(), 1);
    let note = losses
        .iter()
        .find(|note| note.code == SldprtLossCode::FeatureScaleConfigUnread.kind())
        .expect("the unread config section");
    assert!(
        note.message.contains("Contents/Config-0"),
        "{}",
        note.message
    );
    assert!(note.message.contains("moScale_c"), "{}", note.message);
}

#[test]
fn a_lane_whose_file_states_no_swversion_charges_a_loss() {
    let compound = compound_parameters(&[(ANGLE, false), (Written::Tagged(9), false)]);
    for stream in [compound, resolved_features_stream()] {
        let (lanes, losses) = lanes_of(&sldprt_with_version(&stream, None));
        assert_eq!(lanes.len(), 1);
        assert!(lanes[0]
            .scalars
            .iter()
            .all(|scalar| scalar.archive_class.is_none()));
        assert!(charged(
            &losses,
            SldprtLossCode::FeatureInputArchiveVersionUnstated
        ));
        assert!(!charged(
            &losses,
            SldprtLossCode::FeatureInputMapCountUnstated
        ));
    }
}

#[test]
fn a_walk_whose_last_object_moves_past_the_end_of_the_stream_stops() {
    let mut stream = resolved_features_stream();
    stream.extend(declaration("gcCurvatureObject_c"));
    // Five f64 and four of the eight bytes after them.
    stream.extend_from_slice(&[0; 44]);
    let (lanes, losses) = lanes_of(&sldprt_with_version(&stream, Some(17000)));
    assert!(lanes[0]
        .scalars
        .iter()
        .all(|scalar| scalar.archive_class.is_none()));
    assert!(losses.iter().any(|note| {
        note.code == SldprtLossCode::FeatureInputArchiveWalkStopped.kind()
            && note.message.contains("past the end of the stream")
    }));
}

/// A mark record at `at` held by the object whose tag stands at `holder`.
fn mark(at: usize, holder: Option<usize>) -> MarkOwner {
    MarkOwner {
        at,
        end: at + 50,
        owner: None,
        holder,
    }
}

#[test]
fn a_stopped_walk_keeps_the_mark_records_of_the_objects_it_finished() {
    let mut walk = walk_of(
        Vec::new(),
        vec![mark(110, Some(100)), mark(310, Some(300)), mark(410, None)],
    );
    // The walk stopped inside the object at 300, which the object at 200 holds.
    walk.open_at_stop = vec![200, 300];
    keep_settled_marks(&mut walk);
    let kept: Vec<usize> = walk.marks.iter().map(|mark| mark.at).collect();
    assert_eq!(kept, [110, 410]);
    assert!(walk.open_at_stop.is_empty());
}

#[test]
fn a_chamfer_the_walk_stopped_in_does_not_bound_its_edge_references() {
    let marks = vec![mark(110, Some(100)), mark(310, Some(300)), mark(410, None)];
    // The chamfer at 300 is the object the walk stopped in. Its record does not bound edges.
    // The finished object's record and a record with no holder still do. No stop keeps all three.
    assert_eq!(
        edge_mark_spans(&marks, Some(300)),
        vec![(110, 160), (410, 460)]
    );
    assert_eq!(
        edge_mark_spans(&marks, None),
        vec![(110, 160), (310, 360), (410, 460)]
    );
}

#[test]
fn a_chamfer_surface_identity_tail_is_charged_by_the_counts_it_states() {
    let notes = chamfer_identity_tail_losses(vec![(1, 0), (2, 3)]);
    assert_eq!(notes.len(), 2);
    assert!(notes
        .iter()
        .all(|note| { note.code == SldprtLossCode::FeatureChamferSurfaceIdentityAssumed.kind() }));
    assert!(notes[1]
        .message
        .contains("2 identity reps and 3 edge references"));
    assert!(chamfer_identity_tail_losses(Vec::new()).is_empty());
}

#[test]
fn a_fillet_zero_block_is_charged_by_the_position_and_the_u32_it_states() {
    let notes = fillet_zero_block_losses(vec![(42, 107)]);
    assert_eq!(notes.len(), 1);
    assert_eq!(
        notes[0].code,
        SldprtLossCode::FeatureArchiveLayoutAssumed.kind()
    );
    assert!(notes[0].message.contains("at 42"), "{}", notes[0].message);
    assert!(
        notes[0].message.contains("the u32 107"),
        "{}",
        notes[0].message
    );
    assert!(notes[0].message.contains("EV-12"), "{}", notes[0].message);
    assert!(fillet_zero_block_losses(Vec::new()).is_empty());
}

#[test]
fn a_stopped_chamfer_whose_span_is_dropped_names_itself_in_the_operand_loss() {
    let mut named = mark(310, Some(300));
    named.owner = Some("Label A".to_string());
    let marks = vec![mark(110, Some(100)), named];
    let note = stopped_chamfer_operand_loss(&marks, Some(300)).expect("a dropped span");
    assert_eq!(
        note.code,
        SldprtLossCode::FeatureChamferStoppedOperandsKept.kind()
    );
    assert_eq!(
        note.message,
        "chamfer Label A: its edge vectors were kept as operands because the walk stopped inside it"
    );
    assert!(stopped_chamfer_operand_loss(&marks, None).is_none());
    assert!(stopped_chamfer_operand_loss(&marks, Some(999)).is_none());
    let unnamed = vec![mark(310, Some(300))];
    let note = stopped_chamfer_operand_loss(&unnamed, Some(300)).expect("a dropped span");
    assert_eq!(
        note.message,
        "chamfer Chamfer_c: its edge vectors were kept as operands because the walk stopped inside it"
    );
}

#[test]
fn a_macro_part_depth_stop_charges_the_archive_walk_loss() {
    use crate::test_support::carchive::{
        config_object_stream_declaring, macro_feature_depth_stream,
    };
    use crate::test_support::container::{make_block, outer_header};
    use cadmpeg_core::decode::{DecodeArena, DecodeContext};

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
    let policy = recursion_depth_policy(2);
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
    use cadmpeg_core::decode::{DecodeArena, DecodeContext};
    let bytes = crate::test_support::carchive::macro_feature_depth_stream();
    let policy = recursion_depth_policy(1);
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
        holder: None,
    };
    let mut marks = vec![mark(100, 160), mark(300, 900)];
    empty_unfinished_marks(&mut marks, 250);
    assert_eq!((marks[0].at, marks[0].end), (100, 160));
    assert_eq!((marks[1].at, marks[1].end), (300, 300));
    assert_eq!(marks[1].owner.as_deref(), Some("Chamfer1"));
}
