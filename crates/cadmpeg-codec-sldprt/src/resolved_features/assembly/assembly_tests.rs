//! Tests for the `assembly` module.

use super::super::parameter_classes::{stated_parameters, StatedParameter, Statement};
use super::{chamfer_identity_tail_losses, helix_range_losses, stopped_chamfer_operand_loss};
use crate::carchive::reader::MarkOwner;
use crate::loss::SldprtLossCode;
use crate::records::ArchiveParameterClass;
use crate::test_support::carchive::{
    compound_parameters, declaration, parameter_trailer, resolved_features_stream,
    sldprt_with_archive_parameter, sldprt_with_resolved_features, sldprt_with_stopped_archive_walk,
    sldprt_with_version, Written,
};
use crate::test_support::container::{make_block, outer_header, scan};
use crate::test_support::recursion_depth_policy;
use cadmpeg_ir::annotations::Annotations;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_test_support::bytes::push_fields;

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
fn helix_range_records_emit_the_native_range_table_loss() {
    let losses = helix_range_losses(
        "Config-0",
        vec![(Some(12), vec![vec![0.002], vec![0.004, 1.5]])],
    );
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        SldprtLossCode::FeatureHelixRangeTableNative.kind()
    );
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
fn a_parameter_whose_name_no_scalar_takes_charges_a_loss() {
    let mut stream = resolved_features_stream();
    let name = [0xff, 0xfe, 0xff, 1, b'A', 0];
    let at = stream
        .windows(name.len())
        .position(|cells| cells == name)
        .expect("the parameter name");
    stream[at + 4] = 1;
    let (lanes, losses) = lanes_of(&sldprt_with_resolved_features(&stream));
    assert_eq!(lanes[0].scalars.len(), 0);
    let codes = losses.iter().map(|loss| loss.code.local_code());
    assert_eq!(
        codes.collect::<Vec<_>>(),
        ["feature.input-parameter-without-scalar"]
    );
}

/// A compound stream with one parameter of `class` behind the 18-byte header, and its lane.
fn behind_the_compact_header(
    class: &str,
    value: &[u8],
) -> (Vec<crate::records::FeatureInputLane>, Vec<LossNote>) {
    let mut stream = vec![0, 0];
    stream.extend(declaration(class));
    push_fields(
        &mut stream,
        "04 80 ff fe ff 01 41 00 00*4 00 00 00 40 ff*4 00*4 00 00",
    );
    stream.extend_from_slice(value);
    stream.extend_from_slice(&parameter_trailer());
    lanes_of(&sldprt_with_version(&stream, Some(COMPOUND_VERSION)))
}

#[test]
fn a_count_behind_the_compact_header_takes_its_class_and_identifier_from_the_walk() {
    for count in [0_i32, 4] {
        let (lanes, losses) =
            behind_the_compact_header("moIntegerParameter_c", &count.to_le_bytes());
        let [scalar] = lanes[0].scalars.as_slice() else {
            panic!("one scalar");
        };
        assert_eq!(scalar.archive_class, Some(ArchiveParameterClass::Integer));
        assert_eq!(scalar.archive_object_id, Some(1));
        let stated = stated_parameters(&lanes[0], None);
        assert_eq!(
            stated.get(scalar.id.as_str()).copied(),
            Some(Statement::Parameter(StatedParameter::Count(count)))
        );
        assert!(!charged(
            &losses,
            SldprtLossCode::FeatureInputParameterWithoutScalar
        ));
    }
}

#[test]
fn a_length_behind_the_compact_header_is_no_count() {
    let (lanes, losses) = behind_the_compact_header("moLengthParameter_c", &0.5_f64.to_le_bytes());
    let [scalar] = lanes[0].scalars.as_slice() else {
        panic!("one scalar");
    };
    assert_eq!(scalar.archive_class, Some(ArchiveParameterClass::Length));
    assert_eq!(
        scalar.value.map(cadmpeg_ir::scalar::FiniteReal::get),
        Some(0.5)
    );
    assert!(!charged(
        &losses,
        SldprtLossCode::FeatureInputParameterWithoutScalar
    ));
}

/// The bytes of a dimension after its parameter, where no operand and no object follow.
const DIMENSION_TAIL: usize = 34;

const NO_NAME: &str = "00 00";
const A_NAME: &str = "04 80 ff fe ff 01 41 00";

/// The codes that a stream charges for its one length parameter, which a sketch dimension of
/// `class` writes in place with `name` and the object identifier `object`.
fn dimension_parameter_codes(class: &str, name: &str, object: u32) -> [bool; 2] {
    let mut stream = 9_u32.to_le_bytes().to_vec();
    stream.extend_from_slice(&[0, 0]);
    stream.extend(declaration(class));
    push_fields(&mut stream, "00*4 07 80");
    push_fields(&mut stream, name);
    push_fields(
        &mut stream,
        "00*4 00 00 00 40 ff*4 00*4 ff fe ff 00 00 00 f64:0.002",
    );
    let mut trailer = parameter_trailer();
    trailer[3..7].copy_from_slice(&object.to_le_bytes());
    stream.extend_from_slice(&trailer);
    stream.extend_from_slice(&[0; DIMENSION_TAIL]);
    let (_, losses) = lanes_of(&sldprt_with_resolved_features(&stream));
    assert!(!charged(
        &losses,
        SldprtLossCode::FeatureInputArchiveWalkStopped
    ));
    [
        SldprtLossCode::FeatureInputParameterUnowned,
        SldprtLossCode::FeatureInputParameterWithoutScalar,
    ]
    .map(|code| charged(&losses, code))
}

#[test]
fn the_unnamed_second_size_of_a_circle_belongs_to_no_feature() {
    assert_eq!(
        dimension_parameter_codes("sgSameCircleDim", NO_NAME, u32::MAX),
        [true, false]
    );
}

#[test]
fn a_nameless_parameter_of_another_form_stays_a_loss() {
    assert_eq!(
        dimension_parameter_codes("sgSameCircleDim", NO_NAME, 12),
        [false, true]
    );
    assert_eq!(
        dimension_parameter_codes("sgPntPntDist", NO_NAME, u32::MAX),
        [false, true]
    );
}

#[test]
fn a_named_second_size_of_a_circle_keeps_its_scalar() {
    assert_eq!(
        dimension_parameter_codes("sgSameCircleDim", A_NAME, 12),
        [false, false]
    );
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

const COMPOUND_VERSION: u32 = 7000;

const ANGLE: Written = Written::Declared("moAngleParameter_c");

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

fn mark(at: usize, holder: Option<usize>) -> MarkOwner {
    MarkOwner {
        at,
        end: at + 50,
        owner: None,
        holder,
    }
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

/// Only a length parameter outside the feature objects gives a length.
#[test]
fn a_configuration_stream_gives_its_loose_length_parameters() {
    use crate::resolved_features::{NAME_MARKER, SCALAR_HEADER};
    use crate::test_support::carchive::declaration;
    use crate::test_support::container::{make_block, outer_header};

    let parameter = |class: &str, name: u8, value: f64| {
        let mut bytes = declaration(class);
        bytes.extend(NAME_MARKER);
        bytes.extend([2, b'D', 0, name, 0]);
        bytes.extend(SCALAR_HEADER);
        bytes.extend(value.to_le_bytes());
        bytes.push(0);
        bytes
    };
    let mut stream = parameter("moLengthParameter_c", b'1', 0.01);
    stream.extend(parameter("moScalerParameter_c", b'2', 0.5));
    stream.extend(declaration("moEnvFolder_c"));
    stream.extend(NAME_MARKER);
    stream.extend([1, b'A', 0]);
    stream.extend([0; 64]);
    let mut bytes = outer_header();
    bytes.extend(make_block(0x20, "Contents/Config-0", &stream));
    let scan = scan(&bytes);
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let read = super::configuration_parameters(&ctx, &scan).unwrap();
    assert_eq!(read, [("D1".to_owned(), 0.01)]);
}

/// The search for a class map walks the stream, and a second walk would charge its objects again.
#[test]
fn a_configuration_stream_with_a_kept_walk_is_not_walked_again() {
    let config = crate::test_support::carchive::inline_declaration("moPart_c");
    let policy = recursion_depth_policy(0);
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) =
        cadmpeg_core::decode::DecodeContext::from_root_bytes(&config, &arena, &policy).unwrap();
    let source = outer_header();
    let scan = scan(&source);
    let lane = crate::records::FeatureInputLane {
        native_payload: config.clone().into(),
        ..crate::test_support::history::bare_lane("lane")
    };
    let read = |kept: bool| {
        let mut exact = crate::resolved_features::profiles::ExactProfiles::default();
        if kept {
            exact.config_walks.insert(lane.id.clone(), None);
        }
        let lanes = std::slice::from_ref(&lane);
        super::walk_config_lanes(
            &ctx,
            &scan,
            lanes,
            &mut exact,
            &mut super::WalkedPatterns::default(),
        )
    };
    assert!(read(true).is_ok());
    assert!(read(false).is_err());
}

/// The object of a feature can stand in the `Config-N` stream only, with other features in place
/// in it. The bytes after those are its own there too.
#[test]
fn a_configuration_stream_keeps_the_features_that_stand_in_place() {
    let policy = recursion_depth_policy(0);
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let empty = [0; 6];
    let (ctx, _) =
        cadmpeg_core::decode::DecodeContext::from_root_bytes(&empty, &arena, &policy).unwrap();
    let classes = std::collections::BTreeMap::new();
    let opening = crate::carchive::Opening::stated(&empty).expect("the stream holds a count");
    let mut walk =
        crate::carchive::walk_configuration(&ctx, &classes, &empty, opening, Some(17000), &[])
            .unwrap();
    walk.nested_features = vec![crate::carchive::reader::NestedFeature {
        parent: 33,
        at: 20,
        end: 40,
        headed: false,
    }];
    let lane = crate::test_support::history::bare_lane("lane");
    let mut exact = crate::resolved_features::profiles::ExactProfiles::default();
    exact.config_walks.insert(lane.id.clone(), Some(walk));
    let source = outer_header();
    super::walk_config_lanes(
        &ctx,
        &scan(&source),
        std::slice::from_ref(&lane),
        &mut exact,
        &mut super::WalkedPatterns::default(),
    )
    .unwrap();
    assert_eq!(
        exact.own_spans(&lane.id, 33, 10..20 + 1, |_| 60),
        [10..20, 40..60]
    );
}
