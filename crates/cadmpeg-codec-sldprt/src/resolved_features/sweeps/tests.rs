use super::*;
use crate::records::{
    FeatureInputClass, FeatureInputName, FeatureSource, ObjectId, SketchInputEntity,
    SketchInputKind,
};
use crate::resolved_features::terminations::enrich_history_sweep_profiles;
use crate::test_support::design::front_sketch;
use crate::test_support::history::bare_feature;
use crate::test_support::history::bare_lane;
use crate::test_support::history::history;
use crate::test_support::put_class_declaration;
use crate::test_support::records::feature_node;
use crate::test_support::records::input_class;
use crate::test_support::sketch_records::{coded_point_record, sketch_record_head, spline_record};
use crate::test_support::sweeps::sweep_operand;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ids::{SketchId, SpatialSketchId};

pub(super) fn lane(payload: Vec<u8>) -> FeatureInputLane {
    FeatureInputLane {
        native_payload: payload.into(),
        ..bare_lane("lane#1")
    }
}

pub(super) fn operand(
    bytes: &mut Vec<u8>,
    circular: bool,
    repeated: bool,
) -> (usize, usize, usize) {
    sweep_operand(
        bytes,
        (!repeated).then_some("moCompProfile_c"),
        circular.then_some(0.008),
    )
}

pub(super) fn sketch(spatial: bool) -> FeatureInputLane {
    let mut bytes = vec![0; 32];
    let points: &[[f64; 3]] = if spatial {
        &[[0.0, 0.0, 0.0], [0.012, 0.0, 0.0], [0.012, 0.014, 0.009]]
    } else {
        &[
            [0.0, 0.0, 0.0],
            [0.012, 0.006, 0.0],
            [0.012, 0.0, 0.0],
            [0.018, 0.006, 0.0],
            [0.018, 0.022, 0.0],
        ]
    };
    bytes.extend_from_slice(&u32::try_from(points.len()).unwrap().to_le_bytes());
    bytes.extend_from_slice(&[0; 6]);
    bytes.extend_from_slice(&1u32.to_le_bytes());
    for point in points {
        sketch_record_head(&mut bytes);
        bytes.extend_from_slice(&(if spatial { 0x0eu16 } else { 0x1e }).to_le_bytes());
        for value in &point[..if spatial { 3 } else { 2 }] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes.extend_from_slice(&[0; 10]);
        bytes.extend_from_slice(&(-2i32).to_le_bytes());
        bytes.extend_from_slice(&[0; 46]);
    }
    bytes.extend_from_slice(&[0; 4]);
    let definitions: &[(u16, u16, Option<u16>)] = if spatial {
        &[(1, 2, None), (0, 1, None)]
    } else {
        &[(0, 2, None), (3, 4, None), (2, 3, Some(1))]
    };
    let mut offsets = Vec::new();
    for &(start, end, center) in definitions {
        offsets.push(bytes.len());
        sketch_record_head(&mut bytes);
        bytes.extend_from_slice(&start.to_le_bytes());
        bytes.extend_from_slice(&end.to_le_bytes());
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&(-1.0f64).to_le_bytes());
        bytes.extend_from_slice(&i32::from(center.is_some()).to_le_bytes());
        if let Some(center) = center {
            bytes.extend_from_slice(&center.to_le_bytes());
            for _ in 0..4 {
                bytes.extend_from_slice(&(-2i32).to_le_bytes());
            }
        }
        if center.is_some() {
            bytes.extend_from_slice(&[0; 10]);
        } else {
            bytes.extend_from_slice(&[0; 8]);
        }
    }
    let mut lane = lane(bytes);
    for (ordinal, offset) in offsets.into_iter().enumerate() {
        let mut marker = SketchInputEntity::new(
            format!("marker#{offset}"),
            "lane#1",
            u32::try_from(ordinal).unwrap(),
            u64::try_from(offset).unwrap(),
            SketchInputKind::LineOrCircle,
        );
        marker.feature_ref = Some("source".into());
        lane.sketch_entities.push(marker);
    }
    lane
}

/// A sketch of three points and one spline through them.
fn spline_sketch() -> FeatureInputLane {
    let mut bytes = vec![0; 32];
    bytes.extend_from_slice(&3u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 6]);
    bytes.extend_from_slice(&1u32.to_le_bytes());
    for [u, v] in [[0.0, 0.0], [0.01, 0.01], [0.02, 0.0]] {
        coded_point_record(&mut bytes, 1, u, v);
    }
    bytes.extend_from_slice(&[0; 4]);
    let offset = spline_record(
        &mut bytes,
        &[0, 1, 2],
        &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        &[[0.0, 0.0, 0.0], [0.01, 0.02, 0.0], [0.02, 0.0, 0.0]],
        0,
    );
    let mut lane = lane(bytes);
    let mut marker = SketchInputEntity::new(
        format!("marker#{offset}"),
        "lane#1",
        0,
        u64::try_from(offset).unwrap(),
        SketchInputKind::LineOrCircle,
    );
    marker.feature_ref = Some("source".into());
    lane.sketch_entities.push(marker);
    lane
}

/// Removes the `sgSketch` frame of the [`sketch`]`(true)` records at the start
/// of `lane`: the point count becomes `0`, the line indices become one-based
/// positions, and each point record becomes a primary point marker.
pub(super) fn unframe(lane: &mut FeatureInputLane) {
    use super::super::sketch_lists::{ListedRecord, SketchRecordLists};
    use cadmpeg_core::decode::View;
    let lists = SketchRecordLists::new(&lane.native_payload);
    let offset = usize::try_from(lane.sketch_entities[0].offset()).unwrap();
    let Some(ListedRecord::Curve { sketch, .. }) = lists.record(offset) else {
        panic!("curve")
    };
    let points = (0..3)
        .map(|index| sketch.point(index).unwrap())
        .collect::<Vec<_>>();
    let mut payload = lane.native_payload.to_vec();
    payload[32..36].fill(0);
    for marker in &lane.sketch_entities {
        let offset = usize::try_from(marker.offset()).unwrap();
        for field in [64, 66] {
            let index = View::u16_le_at(&payload, offset + field).unwrap() + 1;
            payload[offset + field..offset + field + 2].copy_from_slice(&index.to_le_bytes());
        }
    }
    lane.native_payload = payload.into();
    for (ordinal, offset) in points.into_iter().enumerate() {
        let mut marker = SketchInputEntity::new(
            format!("point#{offset}"),
            "lane#1",
            u32::try_from(ordinal).unwrap(),
            u64::try_from(offset).unwrap(),
            SketchInputKind::Point,
        );
        marker.feature_ref = Some("source".into());
        lane.sketch_entities.push(marker);
    }
}

fn native(id: &str, source: u32, class: &str) -> crate::records::Feature {
    crate::records::Feature {
        source_id: FeatureSource::from_value(source),
        ordinal: source,
        input_class: Some(class.into()),
        ..bare_feature(id)
    }
}

struct Input {
    nodes: Vec<Node>,
    history: FeatureHistory,
    lane: FeatureInputLane,
    source: usize,
    sketches: Vec<Sketch>,
    entities: Vec<SketchEntity>,
    spatial_entities: Vec<SpatialSketchEntity>,
}

fn node(id: &str, role: Role) -> Node {
    feature_node(
        FeatureId::mint(format!("test:model:feature#{id}")).unwrap(),
        None,
        id,
        role,
    )
}

fn input(spatial: bool, circular: bool) -> Input {
    input_along(sketch(spatial), spatial, circular)
}

/// A sweep along the sketch of `lane`.
fn input_along(mut lane: FeatureInputLane, spatial: bool, circular: bool) -> Input {
    let consumer = lane.native_payload.len();
    let mut bytes = lane.native_payload.to_vec();
    bytes.extend_from_slice(&[0; 32]);
    let (contact, source, _) = operand(&mut bytes, circular, false);
    lane.native_payload = bytes.into();
    lane.classes.push(FeatureInputClass {
        id: "contact".into(),
        parent: lane.id.clone(),
        ordinal: 0,
        offset: u64::try_from(contact).unwrap(),
        name: "moWireContact_c".into(),
    });
    for (id, source, offset) in [("source", 11, 16), ("sweep", 31, consumer)] {
        lane.names.push(FeatureInputName {
            id: id.into(),
            parent: lane.id.clone(),
            ordinal: 0,
            offset: u64::try_from(offset).unwrap(),
            object_id: ObjectId::from_value(source),
            value: id.into(),
        });
    }
    let history = history(vec![
        native(
            "source",
            11,
            if spatial {
                "mo3DProfileFeature_c"
            } else {
                "moProfileFeature_c"
            },
        ),
        native("sweep", 31, "moSweep_c"),
    ]);
    let mut sketches = Vec::new();
    let source_role = if spatial {
        Role::SpatialSketch(Some(
            SpatialSketchId::mint("test:model:spatial-sketch#source").unwrap(),
        ))
    } else {
        let id = SketchId::mint("test:model:sketch#source").unwrap();
        sketches.push(front_sketch(id.clone()));
        Role::Sketch(Some(id))
    };
    let nodes = vec![
        node("source", source_role),
        node(
            "sweep",
            Role::Sweep {
                profile: crate::design_read::nodes::Profile::Unread,
                path: false,
            },
        ),
    ];
    Input {
        nodes,
        history,
        lane,
        source,
        sketches,
        entities: Vec::new(),
        spatial_entities: Vec::new(),
    }
}

fn apply(input: &mut Input) -> Vec<LossNote> {
    let mut losses = Vec::new();
    sweeps(
        &input.nodes,
        std::slice::from_ref(&input.history),
        std::slice::from_ref(&input.lane),
        Geometry {
            sketches: &input.sketches,
            entities: &mut input.entities,
            spatial_entities: &mut input.spatial_entities,
        },
        &mut losses,
        &|_| None,
    );
    losses
}

#[test]
fn circular_spatial_path_reads_curves_and_radius() {
    let mut input = input(true, true);
    let operand = operands(
        &input.history.features[1],
        &[input.history.clone()],
        &[input.lane.clone()],
    )
    .unwrap();
    assert_eq!(operand.path.as_deref(), Some("source"));
    assert_eq!(operand.radius.unwrap().get(), 4.0);
    apply(&mut input);
    assert_eq!(input.spatial_entities.len(), 2);
}

#[test]
fn planar_path_reads_its_curves() {
    let mut input = input(false, false);
    let losses = apply(&mut input);
    assert_eq!(input.entities.len(), 3);
    assert!(!charged(
        &losses,
        SldprtLossCode::FeatureSweepPathOrientationAssumed
    ));
}

#[test]
fn a_reversed_arc_orders_the_path_and_states_the_assumption() {
    let mut input = input(false, false);
    let offset = usize::try_from(input.lane.sketch_entities[2].offset()).unwrap();
    input.lane.native_payload[offset + 80..offset + 84].copy_from_slice(&(-1i32).to_le_bytes());
    let losses = apply(&mut input);
    assert_eq!(input.entities.len(), 3);
    assert!(charged(
        &losses,
        SldprtLossCode::FeatureSweepPathOrientationAssumed
    ));
    assert!(!charged(&losses, SldprtLossCode::FeatureSweepPathRetained));
}

#[test]
fn resolved_paths_return_exact_curve_ids() {
    use crate::design_read::SweepPath;
    for spatial in [false, true] {
        let mut input = input(spatial, false);
        let mut losses = Vec::new();
        let paths = sweeps(
            &input.nodes,
            std::slice::from_ref(&input.history),
            std::slice::from_ref(&input.lane),
            Geometry {
                sketches: &input.sketches,
                entities: &mut input.entities,
                spatial_entities: &mut input.spatial_entities,
            },
            &mut losses,
            &|_| None,
        );
        match paths.get("sweep").unwrap() {
            SweepPath::Planar(ids) if !spatial => assert_eq!(ids.len(), 3),
            SweepPath::Spatial(ids) if spatial => assert_eq!(ids.len(), 2),
            path => panic!("unexpected resolved path: {path:?}"),
        }
    }
}

#[test]
fn malformed_source_is_a_native_path_loss() {
    let mut input = input(false, false);
    input.lane.native_payload[input.source + 32] = 0;
    let losses = apply(&mut input);
    assert!(charged(&losses, SldprtLossCode::FeatureSweepPathRetained));
    assert!(input.entities.is_empty());
}

#[test]
fn a_duplicate_producer_keeps_its_native_path() {
    let mut input = input(false, false);
    input
        .history
        .features
        .push(native("duplicate", 11, "moProfileFeature_c"));
    let losses = apply(&mut input);
    assert!(charged(&losses, SldprtLossCode::FeatureSweepPathRetained));
    assert!(input.entities.is_empty());
}

#[test]
fn an_unreadable_wire_contact_is_a_loss() {
    let mut input = input(false, false);
    let offset = usize::try_from(input.lane.classes[0].offset).unwrap();
    let body = offset + 6 + "moWireContact_c".len();
    input.lane.native_payload[body + 24..body + 28].copy_from_slice(&7u32.to_le_bytes());
    let losses = apply(&mut input);
    assert!(charged(&losses, SldprtLossCode::FeatureSweepPathRetained));
    assert!(input.entities.is_empty());
}

/// A sweep object that the walk names no class for still stores the wire
/// contact, its reference and its child: the stored body places the path, and
/// the path states that reading.
#[test]
fn a_path_reads_by_its_stored_wire_contact_without_a_class_entry() {
    let mut input = input(false, false);
    input.lane.classes.clear();
    let losses = apply(&mut input);
    assert_eq!(input.entities.len(), 3);
    assert!(!charged(&losses, SldprtLossCode::FeatureSweepPathRetained));
    assert!(charged(
        &losses,
        SldprtLossCode::FeatureSweepPathContactAssumed
    ));
}

/// A class-named wire contact places the path without the stored-contact
/// reading, so the path states no assumed contact.
#[test]
fn a_named_wire_contact_states_no_assumed_contact() {
    let mut input = input(false, false);
    let losses = apply(&mut input);
    assert_eq!(input.entities.len(), 3);
    assert!(!charged(
        &losses,
        SldprtLossCode::FeatureSweepPathContactAssumed
    ));
}

/// A run of `ff` bytes early in the span states no body: the scan skips that
/// candidate and finds the contact further in.
#[test]
fn an_all_ones_run_before_the_contact_does_not_abort_the_stored_scan() {
    let mut input = input(false, false);
    input.lane.classes.clear();
    let start = usize::try_from(input.lane.names[1].offset).unwrap();
    let mut payload = input.lane.native_payload.to_vec();
    payload[start + 4..start + 8].fill(0xff);
    input.lane.native_payload = payload.into();
    let losses = apply(&mut input);
    assert_eq!(input.entities.len(), 3);
    assert!(!charged(&losses, SldprtLossCode::FeatureSweepPathRetained));
}

/// Two stored wire contacts in one object do not state which one its path is:
/// the sweep keeps the path native and says so.
#[test]
fn two_stored_wire_contacts_charge_the_retained_path() {
    let mut input = input(false, false);
    input.lane.classes.clear();
    let mut payload = input.lane.native_payload.to_vec();
    let (_, _, options) = operand(&mut payload, false, false);
    payload.truncate(options + 105);
    input.lane.native_payload = payload.into();
    let losses = apply(&mut input);
    assert!(charged(&losses, SldprtLossCode::FeatureSweepPathRetained));
    assert!(input.entities.is_empty());
}

#[test]
fn an_extended_path_header_has_a_pinned_loss() {
    let mut input = input(false, false);
    let mut payload = input.lane.native_payload.to_vec();
    payload.splice(input.source..input.source, 17000u32.to_le_bytes());
    input.lane.native_payload = payload.into();
    let losses = apply(&mut input);
    assert_eq!(input.entities.len(), 3);
    assert!(charged(
        &losses,
        SldprtLossCode::FeatureSweepPathHeaderAssumed
    ));
}

#[test]
fn configuration_geometry_must_agree_before_global_path_binding() {
    use crate::resolved_features::sketch_lists::{ListedRecord, SketchRecordLists};
    let mut input = input(true, true);
    let mut other = input.lane.clone();
    other.id = "lane#2".into();
    other.configuration = Some("other".into());
    for class in &mut other.classes {
        class.parent = other.id.clone();
    }
    for name in &mut other.names {
        name.parent = other.id.clone();
    }
    for marker in &mut other.sketch_entities {
        marker.set_test_parent(other.id.clone());
        marker.set_test_id(format!("other:{}", marker.id()));
    }
    let lists = SketchRecordLists::new(&other.native_payload);
    let offset = usize::try_from(other.sketch_entities[0].offset()).unwrap();
    let Some(ListedRecord::Curve { sketch, .. }) = lists.record(offset) else {
        panic!("curve")
    };
    let point = sketch.point(2).unwrap();
    other.native_payload[point + 82..point + 90].copy_from_slice(&0.010f64.to_le_bytes());
    let mut losses = Vec::new();
    sweeps(
        &input.nodes,
        &[input.history],
        &[input.lane, other],
        Geometry {
            sketches: &input.sketches,
            entities: &mut input.entities,
            spatial_entities: &mut input.spatial_entities,
        },
        &mut losses,
        &|_| None,
    );
    assert!(input.spatial_entities.is_empty());
    assert!(charged(&losses, SldprtLossCode::FeatureSweepPathRetained));
}

/// Two configurations store one sweep at different offsets, because the bytes
/// before its object differ in length.
#[test]
fn lanes_that_store_the_sweep_at_different_offsets_agree() {
    let mut input = input(false, true);
    let mut other = input.lane.clone();
    other.id = "lane#2".into();
    let consumer = usize::try_from(other.names[1].offset).unwrap();
    let mut payload = other.native_payload.to_vec();
    payload.splice(consumer..consumer, [0; 4]);
    other.native_payload = payload.into();
    other.names[1].offset += 4;
    other.classes[0].offset += 4;
    let lanes = [input.lane, other];
    let histories = [input.history];
    let operand = operands(&histories[0].features[1], &histories, &lanes).unwrap();
    assert_eq!(operand.path.as_deref(), Some("source"));
    assert_eq!(operand.radius.unwrap().get(), 4.0);
    let mut losses = Vec::new();
    sweeps(
        &input.nodes,
        &histories,
        &lanes,
        Geometry {
            sketches: &input.sketches,
            entities: &mut input.entities,
            spatial_entities: &mut input.spatial_entities,
        },
        &mut losses,
        &|_| None,
    );
    assert_eq!(input.entities.len(), 3);
    assert!(!charged(&losses, SldprtLossCode::FeatureSweepPathRetained));
}

#[test]
fn an_existing_path_is_not_replaced() {
    let mut input = input(false, false);
    let Role::Sweep { path, .. } = &mut input.nodes[1].role else {
        panic!("sweep")
    };
    *path = true;
    assert!(apply(&mut input).is_empty());
    assert!(input.entities.is_empty());
}

fn set(input: &mut Input, marker: usize, at: usize, bytes: &[u8]) {
    let offset = usize::try_from(input.lane.sketch_entities[marker].offset()).unwrap() + at;
    let mut payload = input.lane.native_payload.to_vec();
    payload[offset..offset + bytes.len()].copy_from_slice(bytes);
    input.lane.native_payload = payload.into();
}

fn charged(losses: &[LossNote], code: SldprtLossCode) -> bool {
    losses.iter().any(|note| note.code == code.kind())
}

const GEOMETRY_LOCUS: [u8; 4] = [0x05, 0x00, 0x01, 0x00];

/// `docs/formats/sldprt.md` §2.3: a line with an identifier trailer off locus
/// `05 00 01 00` indexes the point records of its sketch by position, like
/// any other line, so the path states no assumed reading.
#[test]
fn an_identifier_trailer_path_line_reads_its_point_record_positions() {
    let mut input = input(false, false);
    set(
        &mut input,
        0,
        crate::layout::sketch_line_record::TRAILER,
        &1u32.to_le_bytes(),
    );
    let losses = apply(&mut input);
    assert_eq!(input.entities.len(), 3);
    for code in [
        SldprtLossCode::FeatureSweepPathRetained,
        SldprtLossCode::FeatureSweepPathRosterAssumed,
    ] {
        assert!(!charged(&losses, code), "{code:?}");
    }
}

/// `docs/formats/sldprt.md` §2.3: the entity list of a planar sketch confirms
/// that the indices of a curve record on locus `05 00 01 00` are point-record
/// positions, so a planar path that reads them so charges nothing.
#[test]
fn a_planar_path_arc_on_the_geometry_locus_charges_nothing() {
    let mut input = input(false, false);
    set(
        &mut input,
        2,
        crate::layout::sketch_record_head::LOCUS,
        &GEOMETRY_LOCUS,
    );
    let losses = apply(&mut input);
    assert_eq!(input.entities.len(), 3);
    for code in [
        SldprtLossCode::FeatureSweepPathRetained,
        SldprtLossCode::FeatureSweepPathRosterAssumed,
        SldprtLossCode::FeatureSweepPathOrientationAssumed,
    ] {
        assert!(!charged(&losses, code), "{code:?}");
    }
}

/// `docs/formats/sldprt.md` §2.3: the indices of a line record on locus
/// `05 00 01 00` are point-record positions in a spatial sketch as in a planar
/// one, and no stored result tests that basis in a spatial sketch, so the path
/// charges that reading. The word at +68 is not `1`, so the line is not the
/// object-index line that §2 reads.
#[test]
fn a_spatial_path_line_on_the_geometry_locus_charges_its_point_basis() {
    let mut input = input(true, false);
    set(
        &mut input,
        0,
        crate::layout::sketch_record_head::LOCUS,
        &GEOMETRY_LOCUS,
    );
    set(&mut input, 0, 68, &0u32.to_le_bytes());
    let losses = apply(&mut input);
    assert_eq!(input.spatial_entities.len(), 2);
    assert!(charged(
        &losses,
        SldprtLossCode::FeatureSweepPathPointBasisAssumed
    ));
    for code in [
        SldprtLossCode::FeatureSweepPathRetained,
        SldprtLossCode::FeatureSweepPathRosterAssumed,
        SldprtLossCode::FeatureSweepPathOrientationAssumed,
    ] {
        assert!(!charged(&losses, code), "{code:?}");
    }
}

/// `docs/formats/sldprt.md` §2: an unframed spatial path line with an
/// identifier trailer is read by one-based primary-point position, which no
/// file establishes for that record form; a line without the trailer is not.
#[test]
fn an_unframed_spatial_trailer_line_charges_the_roster_assumption() {
    let mut plain = input(true, false);
    unframe(&mut plain.lane);
    let losses = apply(&mut plain);
    assert_eq!(plain.spatial_entities.len(), 2);
    assert!(!charged(
        &losses,
        SldprtLossCode::FeatureSweepPathRosterAssumed
    ));
    let mut input = input(true, false);
    unframe(&mut input.lane);
    set(
        &mut input,
        0,
        crate::layout::sketch_line_record::TRAILER,
        &1u32.to_le_bytes(),
    );
    let losses = apply(&mut input);
    assert_eq!(input.spatial_entities.len(), 2);
    assert!(charged(
        &losses,
        SldprtLossCode::FeatureSweepPathRosterAssumed
    ));
}

#[test]
fn a_represented_path_curve_keeps_its_model_identity() {
    for (lane, curves) in [(sketch(false), 3), (spline_sketch(), 1)] {
        let mut input = input_along(lane, false, false);
        let first = paths::planar(&input.lane, "source", None)
            .unwrap()
            .curves
            .remove(0);
        let id = SketchEntityId::mint("test:model:sketch-entity#represented").unwrap();
        input.entities.push(
            SketchEntity::new(id.clone(), input.sketches[0].id.clone(), first.geometry)
                .with_native_ref(Some(first.native)),
        );
        apply(&mut input);
        assert_eq!(input.entities.len(), curves);
        assert_eq!(input.entities[0].id(), &id);
    }
}

/// A component source at prefix +41 charges only when that prefix is the
/// section the sweep uses or its path prefix. Another short child in the
/// same span does not.
#[test]
fn a_short_source_charges_only_the_used_section_or_path_prefix() {
    fn source(bytes: &mut Vec<u8>, short: bool) -> usize {
        let prefix = bytes.len();
        bytes.extend_from_slice(&0x80d4u16.to_le_bytes());
        bytes.push(0x02);
        bytes.extend_from_slice(&[0; 7]);
        bytes.resize(prefix + if short { 41 } else { 45 }, 0);
        bytes.extend_from_slice(&166u32.to_le_bytes());
        bytes.extend_from_slice(&0x52f8_dda9u32.to_le_bytes());
        bytes.extend_from_slice(&[0; 8]);
        bytes.extend_from_slice(&0x65u32.to_le_bytes());
        bytes.extend_from_slice(&[0; 4]);
        bytes.extend_from_slice(&u32::MAX.to_le_bytes());
        bytes.extend_from_slice(&[0; 4]);
        bytes.extend_from_slice(&[0xc7, 0xcf, 0xff, 0xff]);
        bytes.extend_from_slice(&[0xc7, 0xcf, 0xff, 0xff]);
        bytes.extend_from_slice(&[0; 4]);
        bytes.extend_from_slice(&4400u32.to_le_bytes());
        prefix
    }
    let sweep = native("sweep", 31, "moSweep_c");
    let history = history(vec![sweep.clone()]);
    let lane_with = |section_short: bool, path_short: Option<bool>| {
        let mut bytes = Vec::new();
        source(&mut bytes, !section_short && path_short != Some(true));
        let curve = put_class_declaration(&mut bytes, 1, "moGeneralCurveRef_w");
        put_class_declaration(&mut bytes, 1, "moCompProfile_c");
        source(&mut bytes, section_short);
        let mut classes = vec![input_class(
            "section",
            "lane",
            u64::try_from(curve).unwrap(),
            "moGeneralCurveRef_w",
        )];
        if let Some(short) = path_short {
            let contact = put_class_declaration(&mut bytes, 1, "moWireContact_c");
            for value in [0.0f64, 0.0, 1.0] {
                bytes.extend_from_slice(&value.to_le_bytes());
            }
            for value in [0u32, 1, u32::MAX] {
                bytes.extend_from_slice(&value.to_le_bytes());
            }
            bytes.extend_from_slice(&2u16.to_le_bytes());
            for value in [0.0f64, 0.0, -1.0] {
                bytes.extend_from_slice(&value.to_le_bytes());
            }
            put_class_declaration(&mut bytes, 1, "moGeneralCurveRef_w");
            put_class_declaration(&mut bytes, 1, "moCompProfile_c");
            source(&mut bytes, short);
            classes.push(FeatureInputClass {
                ordinal: 1,
                ..input_class(
                    "contact",
                    "lane",
                    u64::try_from(contact).unwrap(),
                    "moWireContact_c",
                )
            });
        }
        let mut lane = lane(bytes);
        lane.classes = classes;
        lane.names.push(FeatureInputName {
            id: "sweep".into(),
            parent: lane.id.clone(),
            ordinal: 0,
            offset: 0,
            object_id: ObjectId::from_value(31),
            value: "sweep".into(),
        });
        lane
    };
    let charged = |lane: FeatureInputLane| forms_of(&history, &lane).short;
    assert!(!charged(lane_with(false, None)));
    assert!(charged(lane_with(true, None)));
    assert!(!charged(lane_with(false, Some(false))));
    assert!(charged(lane_with(false, Some(true))));
}

/// The unconfirmed placements of the first feature of `history` in `lane`.
fn forms_of(history: &FeatureHistory, lane: &FeatureInputLane) -> SourceForms {
    source_forms(
        &history.features[0],
        &LaneObjects::new(std::slice::from_ref(history), std::slice::from_ref(lane)),
    )
}

/// The child prefix of the cross-section in the whole of `lane`.
fn section_prefix(lane: &FeatureInputLane) -> Option<usize> {
    let section = section::section(lane, 0..lane.native_payload.len())?;
    Some(section.source?.prefix)
}

/// A cross-section child and the prefix it starts at: the form that states no
/// class when `classless` holds, and the declared compact form otherwise. Its
/// source record at prefix +45 holds the feature identifier exactly in the
/// classless form.
fn section_child(bytes: &mut Vec<u8>, classless: bool) -> usize {
    let prefix = bytes.len();
    if classless {
        bytes.extend_from_slice(&0x80d4u16.to_le_bytes());
        bytes.push(0x02);
    } else {
        bytes.extend_from_slice(&[0x2b, 0x80, 0x02]);
    }
    bytes.extend_from_slice(&[0; 7]);
    bytes.resize(prefix + 17, 0);
    bytes.extend_from_slice(&31000u32.to_le_bytes());
    bytes.resize(prefix + 45, 0);
    bytes.extend_from_slice(&166u32.to_le_bytes());
    bytes.extend_from_slice(&0x52f8_dda9u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 8]);
    bytes.extend_from_slice(&0x65u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 4]);
    bytes.extend_from_slice(&if classless { 0x65u32 } else { 0 }.to_le_bytes());
    bytes.extend_from_slice(&[0; 4]);
    bytes.extend_from_slice(&[0xc7, 0xcf, 0xff, 0xff]);
    bytes.extend_from_slice(&[0xc7, 0xcf, 0xff, 0xff]);
    bytes.extend_from_slice(&[0; 4]);
    bytes.extend_from_slice(&4400u32.to_le_bytes());
    prefix
}

/// A cross-section child whose source record sits at prefix +45 behind a
/// feature identifier is read as the cross-section and states no component
/// source form, whether or not a class declaration also reaches its prefix.
#[test]
fn a_classless_section_child_states_no_short_source_form() {
    let sweep = native("sweep", 31, "moSweep_c");
    let history = history(vec![sweep.clone()]);
    let lane_of = |declared: bool| {
        let mut bytes = Vec::new();
        let mut classes = Vec::new();
        if declared {
            let curve = put_class_declaration(&mut bytes, 1, "moGeneralCurveRef_w");
            put_class_declaration(&mut bytes, 1, "moCompProfile_c");
            classes.push(input_class(
                "section",
                "lane",
                u64::try_from(curve).unwrap(),
                "moGeneralCurveRef_w",
            ));
        }
        let prefix = section_child(&mut bytes, true);
        let mut lane = lane(bytes);
        lane.classes = classes;
        lane.names.push(FeatureInputName {
            id: "sweep".into(),
            parent: lane.id.clone(),
            ordinal: 0,
            offset: 0,
            object_id: ObjectId::from_value(31),
            value: "sweep".into(),
        });
        (lane, prefix)
    };
    for declared in [false, true] {
        let (lane, prefix) = lane_of(declared);
        assert_eq!(
            crate::resolved_features::selections::sweep_section_source_at(
                &lane.native_payload,
                prefix
            ),
            Some((166, true))
        );
        assert_eq!(section_prefix(&lane), Some(prefix));
        let mut histories = vec![history.clone()];
        enrich_history_sweep_profiles(&mut histories, std::slice::from_ref(&lane));
        let profile = histories[0].features[0]
            .properties
            .get("Profile")
            .unwrap_or_else(|| panic!("the section of the object is read: {declared}"));
        assert!(
            profile.ends_with(&format!(":{prefix}")),
            "{profile} names no prefix {prefix}"
        );
        assert_eq!(forms_of(&history, &lane), SourceForms::default());
    }
}

/// A declared component profile states the cross-section of its object, so a
/// classless child in the same span does not withdraw it.
#[test]
fn a_classless_child_does_not_withdraw_a_declared_section() {
    let mut bytes = vec![0; 8];
    let curve = put_class_declaration(&mut bytes, 1, "moGeneralCurveRef_w");
    put_class_declaration(&mut bytes, 1, "moCompProfile_c");
    let declared = section_child(&mut bytes, false);
    let later = section_child(&mut bytes, true);
    let mut lane = lane(bytes);
    lane.classes.push(input_class(
        "section",
        "lane",
        u64::try_from(curve).unwrap(),
        "moGeneralCurveRef_w",
    ));
    lane.names.push(FeatureInputName {
        id: "sweep".into(),
        parent: lane.id.clone(),
        ordinal: 0,
        offset: 0,
        object_id: ObjectId::from_value(31),
        value: "sweep".into(),
    });
    assert_ne!(declared, later);
    assert_eq!(section_prefix(&lane), Some(declared));
}

/// `docs/formats/sldprt.md` §2: a cross-section child of the extended form names
/// its sketch in the source record after a u32 header word. That placement is
/// the section of its object, and the sweep charges the placement.
#[test]
fn a_section_after_a_header_word_charges_its_placement() {
    let sweep = native("sweep", 31, "moSweep_c");
    let history = FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: std::collections::BTreeMap::new(),
        content: Vec::new(),
        configurations: Vec::new(),
        features: vec![sweep],
    };
    let forms = |header: bool| {
        let mut bytes = Vec::new();
        let curve = put_class_declaration(&mut bytes, 1, "moGeneralCurveRef_w");
        put_class_declaration(&mut bytes, 1, "moCompProfile_c");
        let prefix = bytes.len();
        bytes.extend_from_slice(&[0x2b, 0x80, 2, 0, 0, 0, 0, 0, 0, 0]);
        bytes.resize(prefix + 45, 0);
        bytes.extend_from_slice(&[0xff; 16]);
        bytes.resize(prefix + 81, 0);
        if header {
            bytes.extend_from_slice(&17000u32.to_le_bytes());
        }
        let source = bytes.len();
        bytes.resize(source + 52, 0);
        bytes[source..source + 4].copy_from_slice(&19u32.to_le_bytes());
        bytes[source + 4..source + 8].copy_from_slice(&7u32.to_le_bytes());
        for at in [32, 36, 40] {
            bytes[source + at..source + at + 4].copy_from_slice(&(-12345i32).to_le_bytes());
        }
        bytes[source + 48..source + 52].copy_from_slice(&17000u32.to_le_bytes());
        let mut lane = lane(bytes);
        lane.classes = vec![FeatureInputClass {
            id: "section".into(),
            parent: lane.id.clone(),
            ordinal: 0,
            offset: u64::try_from(curve).unwrap(),
            name: "moGeneralCurveRef_w".into(),
        }];
        lane.names.push(FeatureInputName {
            id: "sweep".into(),
            parent: lane.id.clone(),
            ordinal: 0,
            offset: 0,
            object_id: ObjectId::from_value(31),
            value: "sweep".into(),
        });
        assert_eq!(section_prefix(&lane), Some(prefix));
        forms_of(&history, &lane)
    };
    assert_eq!(
        forms(true),
        SourceForms {
            short: false,
            section_header: true
        }
    );
    assert_eq!(forms(false), SourceForms::default());
}
