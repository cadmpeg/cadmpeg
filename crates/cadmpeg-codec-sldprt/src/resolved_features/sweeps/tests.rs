use super::*;
use crate::records::{
    FeatureInputClass, FeatureInputName, FeatureSource, ObjectId, SketchInputEntity,
    SketchInputKind,
};
use crate::resolved_features::stream_votes::StreamVotes;
use crate::test_support::design::front_sketch;
use crate::test_support::history::bare_feature;
use crate::test_support::history::bare_lane;
use crate::test_support::history::history;
use crate::test_support::records::feature_node;
use crate::test_support::sketch_records::sketch_record_head;
use crate::test_support::sweeps::{put_sweep_twist, sweep_operand};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ids::{SketchId, SpatialSketchId};
use cadmpeg_test_support::bytes::push_fields;
use cadmpeg_test_support::ids::mint;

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
        push_fields(&mut bytes, "00*10 i32:-2 00*46");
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

fn input_along(mut lane: FeatureInputLane, spatial: bool, circular: bool) -> Input {
    let consumer = lane.native_payload.len();
    let mut bytes = lane.native_payload.to_vec();
    bytes.extend_from_slice(&[0; 32]);
    let (contact, _, _) = operand(&mut bytes, circular, false);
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
        Role::SpatialSketch(Some(mint::<SpatialSketchId>(
            "test:model:spatial-sketch#source",
        )))
    } else {
        let id = mint::<SketchId>("test:model:sketch#source");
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
        sketches,
        entities: Vec::new(),
        spatial_entities: Vec::new(),
    }
}

fn apply(input: &mut Input) -> Vec<LossNote> {
    read(input).0
}

fn read(input: &mut Input) -> (Vec<LossNote>, HashMap<String, SweepPath>) {
    let mut assumed = SweepAssumptions::default();
    let paths = sweeps(
        &input.nodes,
        std::slice::from_ref(&input.history),
        std::slice::from_ref(&input.lane),
        &StreamVotes::default(),
        Geometry {
            sketches: &input.sketches,
            entities: &mut input.entities,
            spatial_entities: &mut input.spatial_entities,
        },
        &mut assumed,
        &|_| None,
    );
    (assumed.into_notes().collect(), paths)
}

/// Writes a cross-section child in the sweep, before its wire contact: a source record at each of
/// `records`, its offset from the child's prefix and its source.
fn put_section(input: &mut Input, records: &[(usize, u32)]) {
    let name = input.lane.names.iter().find(|name| name.value == "sweep");
    let at = usize::try_from(name.unwrap().offset).unwrap() + 16;
    let mut section = Vec::new();
    for class in ["moGeneralCurveRef_w", "moCompProfile_c"] {
        section.extend_from_slice(&[0xff, 0xff, 1, 0]);
        section.extend_from_slice(&u16::try_from(class.len()).unwrap().to_le_bytes());
        section.extend_from_slice(class.as_bytes());
    }
    let prefix = section.len();
    section.extend_from_slice(&[0x2b, 0x80, 2]);
    section.resize(prefix + 160, 0);
    for (offset, source) in records {
        let record = prefix + offset;
        section[record..record + 4].copy_from_slice(&source.to_le_bytes());
        section[record + 4..record + 8].copy_from_slice(&0x0102_0304u32.to_le_bytes());
        for handle in [32, 36] {
            section[record + handle..record + handle + 4]
                .copy_from_slice(&[0xc7, 0xcf, 0xff, 0xff]);
        }
    }
    for class in &mut input.lane.classes {
        class.offset += u64::try_from(section.len()).unwrap();
    }
    input.lane.classes.push(FeatureInputClass {
        id: "section".into(),
        parent: input.lane.id.clone(),
        ordinal: 0,
        offset: u64::try_from(at).unwrap(),
        name: "moGeneralCurveRef_w".into(),
    });
    let mut payload = input.lane.native_payload.to_vec();
    payload.splice(at..at, section);
    input.lane.native_payload = payload.into();
}

#[test]
fn a_section_with_two_contradicting_sources_charges_the_earlier_one() {
    for (second, charged) in [(11, false), (12, true)] {
        let mut input = input(false, false);
        put_section(&mut input, &[(41, 11), (85, second)]);
        let losses = apply(&mut input);
        let (code, text) = SweepAssumption::SectionContradicted.loss();
        let stated = losses
            .iter()
            .filter(|note| note.code == code.kind() && note.message.contains(text))
            .count();
        assert_eq!(stated, usize::from(charged), "{losses:?}");
    }
}

#[test]
fn two_stored_wire_contacts_charge_the_retained_path() {
    let mut input = input(false, false);
    input.lane.classes.clear();
    let mut payload = input.lane.native_payload.to_vec();
    let (_, _, options) = operand(&mut payload, false, false);
    payload.truncate(options + 105);
    input.lane.native_payload = payload.into();
    let (_, paths) = read(&mut input);
    assert!(matches!(paths["sweep"], SweepPath::Retained(_)));
    assert!(input.entities.is_empty());
}

#[test]
fn configuration_geometry_must_agree_before_global_path_binding() {
    use crate::resolved_features::sketch_lists::{ListedRecord, SketchRecordLists};
    let mut input = input(true, true);
    let mut other = other_configuration(&input.lane);
    let lists = SketchRecordLists::new(&other.native_payload);
    let offset = usize::try_from(other.sketch_entities[0].offset()).unwrap();
    let Some(ListedRecord::Curve { sketch, .. }) = lists.record(offset) else {
        panic!("curve")
    };
    let point = sketch.point(2).unwrap();
    other.native_payload[point + 82..point + 90].copy_from_slice(&0.010f64.to_le_bytes());
    let mut assumed = SweepAssumptions::default();
    let paths = sweeps(
        &input.nodes,
        &[input.history],
        &[input.lane, other],
        &StreamVotes::default(),
        Geometry {
            sketches: &input.sketches,
            entities: &mut input.entities,
            spatial_entities: &mut input.spatial_entities,
        },
        &mut assumed,
        &|_| None,
    );
    assert!(input.spatial_entities.is_empty());
    assert!(matches!(paths["sweep"], SweepPath::Retained(_)));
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

fn other_configuration(lane: &FeatureInputLane) -> FeatureInputLane {
    let mut other = lane.clone();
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
    other
}

#[test]
fn a_configuration_path_that_differs_in_its_last_digits_is_the_same_path() {
    use crate::resolved_features::sketch_lists::{ListedRecord, SketchRecordLists};
    for spatial in [false, true] {
        let mut input = input(spatial, true);
        let mut other = other_configuration(&input.lane);
        let lists = SketchRecordLists::new(&other.native_payload);
        let offset = usize::try_from(other.sketch_entities[0].offset()).unwrap();
        let Some(ListedRecord::Curve { sketch, .. }) = lists.record(offset) else {
            panic!("curve")
        };
        let at = sketch.point(2).unwrap() + 82;
        let stored = cadmpeg_core::decode::View::f64_le_at(&other.native_payload, at).unwrap();
        other.native_payload[at..at + 8].copy_from_slice(&(stored + 1.0e-14).to_le_bytes());
        let mut assumed = SweepAssumptions::default();
        let paths = sweeps(
            &input.nodes,
            &[input.history],
            &[input.lane, other],
            &StreamVotes::default(),
            Geometry {
                sketches: &input.sketches,
                entities: &mut input.entities,
                spatial_entities: &mut input.spatial_entities,
            },
            &mut assumed,
            &|_| None,
        );
        assert!(matches!(
            paths["sweep"],
            SweepPath::Planar(_) | SweepPath::Spatial(_)
        ));
    }
}

#[test]
fn configurations_that_disagree_on_the_diameter_keep_the_path() {
    let input = input(false, true);
    let histories = std::slice::from_ref(&input.history);
    let sweep = &input.history.features[1];
    let at = input
        .lane
        .native_payload
        .windows(8)
        .position(|bytes| bytes == 0.008f64.to_le_bytes())
        .unwrap();
    let mut other = other_configuration(&input.lane);
    other.configuration = Some("1".into());
    other.native_payload[at..at + 8].copy_from_slice(&0.006f64.to_le_bytes());
    let read = |other: &FeatureInputLane, active| {
        let lanes = [input.lane.clone(), other.clone()];
        let found = operands(sweep, histories, &lanes, &StreamVotes::new(active)).unwrap();
        assert_eq!(found.path.as_deref(), Some("source"));
        found.radius
    };
    assert_eq!(read(&other, None), None);
    assert_eq!(read(&other, Some(1)), PositiveLength::new(3.0));
    other.classes.clear();
    other.native_payload.truncate(at - 40);
    assert_eq!(read(&other, None), PositiveLength::new(4.0));
    assert_eq!(read(&other, Some(1)), PositiveLength::new(4.0));
}

#[test]
fn configurations_that_disagree_on_the_twist_keep_the_path() {
    use cadmpeg_ir::scalar::Angle;

    let input = input(false, true);
    let histories = std::slice::from_ref(&input.history);
    let sweep = &input.history.features[1];
    let options = input
        .lane
        .native_payload
        .windows(8)
        .position(|bytes| bytes == 0.008f64.to_le_bytes())
        .unwrap()
        - 90;
    let twisted = |lane: &FeatureInputLane, turns: Option<f64>| {
        let mut lane = lane.clone();
        if let Some(turns) = turns {
            let twist = turns * std::f64::consts::TAU;
            put_sweep_twist(&mut lane.native_payload[options..], twist, turns);
        }
        lane
    };
    let quarter = SweepTwist::Angle(Angle::QUARTER_TURN);
    for (first, second, stated) in [
        (Some(0.25), Some(0.25), quarter),
        (Some(0.25), Some(-0.25), SweepTwist::Conflicting),
        (Some(0.25), Some(2.5), SweepTwist::Conflicting),
        (Some(0.25), None, SweepTwist::Conflicting),
        (Some(0.0), None, SweepTwist::Unstated),
        (None, None, SweepTwist::Unstated),
    ] {
        let lanes = [
            twisted(&input.lane, first),
            twisted(&other_configuration(&input.lane), second),
        ];
        let read = twist(sweep, histories, &lanes, &ExactProfiles::default());
        assert_eq!(read, Some(stated));
        let found = operands(sweep, histories, &lanes, &StreamVotes::default()).unwrap();
        assert_eq!(found.path.as_deref(), Some("source"));
        assert_eq!(found.radius, PositiveLength::new(4.0));
    }
}

#[test]
fn the_walk_states_the_twist_of_a_lane_whose_path_does_not_read() {
    use crate::carchive::reader::{
        WalkedSweep, WalkedSweepCurve, WalkedSweepOptions, WalkedSweepSection,
    };
    use cadmpeg_ir::scalar::Angle;

    let input = input(false, true);
    let histories = std::slice::from_ref(&input.history);
    let sweep = &input.history.features[1];
    let mut lane = input.lane.clone();
    lane.classes.clear();
    lane.native_payload.fill(0);
    let read = |exact: &ExactProfiles| twist(sweep, histories, std::slice::from_ref(&lane), exact);
    let mut exact = ExactProfiles::default();
    assert_eq!(read(&exact), None);
    let stated = SweepTwist::Angle(Angle::HALF_TURN);
    crate::test_support::carchive::walk_of(&mut exact, &lane.id).sweeps = vec![WalkedSweep {
        name: sweep.name.clone(),
        section: WalkedSweepSection::Unread,
        path: None,
        chain: None,
        partial: false,
        options: Some(WalkedSweepOptions {
            twist: stated,
            ..WalkedSweepOptions::default()
        }),
        curve: WalkedSweepCurve::Unread,
    }];
    assert_eq!(read(&exact), Some(stated));
}

#[test]
fn sweep_options_guard_scale_thin_and_zero_lead() {
    use crate::layout::sweep_options as options;

    let input = input(false, true);
    let base = input.lane.native_payload.clone();
    let opt = base
        .windows(8)
        .position(|bytes| bytes == 0.008_f64.to_le_bytes())
        .unwrap()
        - options::DIAMETER;

    // Non-unit scale must not yield a circular radius.
    let mut bad_scale = input.lane.clone();
    bad_scale.native_payload[opt + options::SCALE..opt + options::SCALE + 8]
        .copy_from_slice(&2.0_f64.to_le_bytes());
    let read = read::path(&bad_scale, 0..bad_scale.native_payload.len());
    assert_eq!(read.operand().and_then(|op| op.radius_mm), None);

    // Invalid thin byte (> 1) must not yield a circular radius.
    let mut bad_thin = input.lane.clone();
    bad_thin.native_payload[opt + options::THIN] = 2;
    let read = read::path(&bad_thin, 0..bad_thin.native_payload.len());
    assert_eq!(read.operand().and_then(|op| op.radius_mm), None);

    // Zero lead bytes between the 8x 0xff suffix and sweep_options must still decode.
    let mut zero_lead = input.lane.clone();
    let mut payload = base[..opt - 6].to_vec();
    payload.extend_from_slice(&base[opt..]);
    zero_lead.native_payload = payload.into();
    let read = read::path(&zero_lead, 0..zero_lead.native_payload.len());
    assert_eq!(read.operand().and_then(|op| op.radius_mm), Some(4.0));

    // Six non-zero bytes between the 8x 0xff suffix and sweep_options must be rejected.
    let mut garbage_lead = input.lane.clone();
    garbage_lead.native_payload[opt - 1] = 1;
    let read = read::path(&garbage_lead, 0..garbage_lead.native_payload.len());
    assert_eq!(read.operand().and_then(|op| op.radius_mm), None);
}
