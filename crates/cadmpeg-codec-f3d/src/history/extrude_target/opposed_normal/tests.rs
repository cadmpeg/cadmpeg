// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::design::extrude_travel::{ExtrudeTravel, TravelStart};
use crate::design::profiles::{PlanarProfileRef, ProfileRef};
use crate::design::scope_histories::ScopeHistories;
use crate::history::extrude_target::tests::{add_plane, state};
use crate::test_support::extrusion::{distance, extrusion, prologue, travel};
use crate::test_support::history::{history_scope, plane_faces};
use crate::test_support::sketch_container::{sketch_container, ContainerVersion, HALF_TURN};
use cadmpeg_f3d_native::history_records::{AsmHistoricalFaceSense, AsmHistoricalTopology};
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeStart;
use cadmpeg_f3d_native::records::feature::scope::{
    DesignExtrudeScope, DesignFeatureKind, DesignScopePayloadMut,
};
use cadmpeg_f3d_native::records::sketch_placement::{DesignSketchFrame, DesignSketchFrameForm};
use cadmpeg_f3d_native::records::topology::sketch_profile::{
    DesignSketchProfileOperand, DesignSketchProfileOperandDraft,
};
use cadmpeg_ir::math::Point3;

const STREAM: &str = "f3d:Design/BulkStream.dat";
const INSERTED: i64 = 20;
const DOWN: [f64; 3] = [0.0, 0.0, -1.0];

type Face = (i64, f64, bool);

fn topology(faces: &[Face]) -> AsmHistoricalTopology {
    let mut topology = AsmHistoricalTopology::default();
    for &(face, z, forward) in faces {
        add_plane(&mut topology, face, z);
        topology
            .face_senses
            .push(AsmHistoricalFaceSense { face, forward });
    }
    topology
}

fn transition(before: &[Face], after: &[Face], updated: Option<i64>) -> AsmHistory {
    let mut made = state(2, topology(after));
    for version in &mut made.2 {
        if Some(version.entity_ref) == updated {
            version.record_ref += 1_000_000;
        }
    }
    crate::test_support::history::history(
        "f3d:history".into(),
        0,
        None,
        false,
        vec![made, state(1, topology(before))],
    )
}

fn placement() -> DesignSketchPlacement {
    DesignSketchPlacement {
        frame: DesignSketchFrame::new(0, DesignSketchFrameForm::ScopeCompact).unwrap(),
        id: format!("{STREAM}:placement#42"),
        scope_record_index: None,
        entity_id: "0_42".to_owned().try_into().unwrap(),
        visibility: None,
        class_tag: "256".to_owned().try_into().unwrap(),
        record_index: 42,
        paired_class_tag: "257".to_owned().try_into().unwrap(),
        display_name: None,
    }
}

fn scope(extent: DesignExtrudeExtent) -> DesignParameterScope {
    let id = format!("{STREAM}:design-parameter-scope#10");
    let mut scope = history_scope(&id, DesignFeatureKind::Extrude, 10, Some(2), Some(1));
    let profile = DesignSketchProfileOperand::try_new(DesignSketchProfileOperandDraft {
        sketch_absent: false,
        text_record_index: None,
        selection_unread: false,
        scope_reference_ordinal: 0,
        record_index: 101,
        byte_offset: 300,
        class_tag: "308".to_owned().try_into().unwrap(),
        asset_id: "e72ed0d8-58b4-4b8e-800d-5eaeea9c0c4b"
            .to_owned()
            .try_into()
            .unwrap(),
        asset_id_offset: 330,
        entity_id: "0_42".to_owned().try_into().unwrap(),
        entity_reference_offset: 420,
        compact_tail_flags: None,
        region_selection: None,
        paired_class_tag: "259".to_owned().try_into().unwrap(),
        paired_byte_offset: 520,
    })
    .unwrap();
    let DesignScopePayloadMut::Extrude(payload) = scope.payload_mut() else {
        panic!("an Extrude scope")
    };
    *payload = Some(DesignExtrudeScope {
        extrude_prologue: Some(prologue(extent, DesignExtrudeStart::ProfilePlane)),
        extrude_profile: Some(profile),
        ..DesignExtrudeScope::default()
    });
    scope
}

/// The operation fields of a scope at offset 0, with the profile normal
/// `normal`.
fn fields(normal: [f64; 3]) -> Vec<u8> {
    let mut bytes = vec![0; 18];
    for value in normal {
        bytes.extend_from_slice(&f64::to_le_bytes(value));
    }
    bytes
}

fn opposed_in(
    extent: DesignExtrudeExtent,
    normal: [f64; 3],
    travel: ExtrudeTravel,
    history: AsmHistory,
) -> Option<DesignExtrudeOpposedNormal> {
    opposed_from(&fields(normal), &scope(extent), travel, history)
}

fn opposed_from(
    bytes: &[u8],
    scope: &DesignParameterScope,
    travel: ExtrudeTravel,
    history: AsmHistory,
) -> Option<DesignExtrudeOpposedNormal> {
    let placements = [placement()];
    let sketch = Sketch {
        id: crate::record_ids::neutral_sketch_id(&placements[0]),
        name: None,
        visible: None,
        frame: SketchFrame::new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
        origin: None,
        profiles: Vec::new(),
        native_ref: None,
    };
    let profile = ProfileRef::Planar(PlanarProfileRef::Sketch(sketch.id.clone()));
    let extrusion = extrusion(scope, profile, travel);
    let inputs = Inputs {
        groups: &[],
        placements: &placements,
        sketches: &[sketch],
        histories: &[history],
        scope_histories: &ScopeHistories::default(),
        linear_tolerance: 1.0e-6,
        angular_tolerance: 1.0e-9,
    };
    let design = DesignStream {
        bytes,
        records: Arc::new(IndexedRecordOffsets::build(bytes)),
    };
    let groups = crate::design::scope_members::ScopeGroups::of(inputs.groups);
    inputs.opposed(&design, &extrusion, &inputs.placements(), &groups)
}

fn caps(
    operation: DesignExtrudeOperation,
    start: TravelStart,
    history: AsmHistory,
) -> Option<DesignExtrudeCapSide> {
    let mut travel = travel(operation, TravelSides::One(distance(8.0)));
    travel.start = start;
    let opposed = opposed_in(DesignExtrudeExtent::OneSidedDistance, DOWN, travel, history)
        .expect("an opposed normal");
    assert_eq!(opposed.normal, Vector3::new(0.0, 0.0, -1.0));
    assert_eq!(opposed.normal_offset, 18);
    opposed.caps
}

fn rod(faces: [Face; 2]) -> AsmHistory {
    transition(&[], &faces, None)
}

const UPWARD: [Face; 2] = [(INSERTED, 0.0, false), (INSERTED + 1, 8.0, true)];
const DOWNWARD: [Face; 2] = [(INSERTED, 0.0, true), (INSERTED + 1, -8.0, false)];

#[test]
fn the_caps_of_a_new_body_show_the_side_of_its_distance() {
    use DesignExtrudeOperation::NewBody;

    let side = |faces| caps(NewBody, TravelStart::ProfilePlane, rod(faces));
    assert_eq!(side(UPWARD), Some(DesignExtrudeCapSide::WithSketch));
    assert_eq!(side(DOWNWARD), Some(DesignExtrudeCapSide::AgainstSketch));
}

#[test]
fn a_negative_distance_turns_the_side_of_the_caps() {
    for (faces, side) in [
        (UPWARD, DesignExtrudeCapSide::AgainstSketch),
        (DOWNWARD, DesignExtrudeCapSide::WithSketch),
    ] {
        let mut travel = travel(
            DesignExtrudeOperation::NewBody,
            TravelSides::One(distance(8.0)),
        );
        travel.reversed = Some(true);
        let extent = DesignExtrudeExtent::OneSidedDistance;
        let opposed = opposed_in(extent, DOWN, travel, rod(faces)).expect("an opposed normal");
        assert_eq!(opposed.caps, Some(side));
    }
}

#[test]
fn a_normal_along_or_across_the_sketch_is_not_opposed() {
    let travel = || {
        travel(
            DesignExtrudeOperation::NewBody,
            TravelSides::One(distance(8.0)),
        )
    };
    let extent = DesignExtrudeExtent::OneSidedDistance;
    assert_eq!(
        opposed_in(extent, [0.0, 0.0, 1.0], travel(), rod(DOWNWARD)),
        None
    );
    let across = opposed_in(extent, [1.0, 0.0, 0.0], travel(), rod(DOWNWARD));
    assert_eq!(across, None);
}

fn opposed_beside(container: &[u8], scope: &DesignParameterScope) -> bool {
    let travel = travel(
        DesignExtrudeOperation::NewBody,
        TravelSides::One(distance(8.0)),
    );
    let bytes = [fields(DOWN).as_slice(), container].concat();
    opposed_from(&bytes, scope, travel, rod(DOWNWARD)).is_some()
}

#[test]
fn the_component_placement_that_turns_the_sketch_onto_the_normal_explains_it() {
    let quarter_turn = [
        [0.0, -1.0, 0.0, 5.0],
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    let scope = scope(DesignExtrudeExtent::OneSidedDistance);
    for (component, opposed) in [
        (Some(HALF_TURN), false),
        (Some(quarter_turn), true),
        (None, true),
    ] {
        let container = sketch_container(ContainerVersion::V18, 42, component);
        assert_eq!(opposed_beside(&container, &scope), opposed);
    }
    let of_another_sketch = sketch_container(ContainerVersion::V18, 43, Some(HALF_TURN));
    assert!(opposed_beside(&of_another_sketch, &scope));
}

#[test]
fn an_offset_start_moves_both_caps() {
    use DesignExtrudeOperation::NewBody;

    let side = |start, end| {
        let faces = [(INSERTED, start, true), (INSERTED + 1, end, false)];
        caps(NewBody, TravelStart::Offset(3.0), rod(faces))
    };
    assert_eq!(side(3.0, -5.0), Some(DesignExtrudeCapSide::AgainstSketch));
    assert_eq!(side(-3.0, -11.0), None);
}

#[test]
fn the_floor_of_a_cut_faces_its_start() {
    use DesignExtrudeOperation::Cut;

    let block = [(10, 0.0, true), (11, -20.0, false)];
    let side = |floor: Face, updated| {
        let after = [block[0], block[1], floor];
        caps(
            Cut,
            TravelStart::ProfilePlane,
            transition(&block, &after, updated),
        )
    };
    let floor = (INSERTED, -8.0, true);
    assert_eq!(
        side(floor, Some(10)),
        Some(DesignExtrudeCapSide::AgainstSketch)
    );
    assert_eq!(side(floor, None), None);
    assert_eq!(side((INSERTED, -8.0, false), Some(10)), None);
}

#[test]
fn a_face_that_was_there_or_a_face_on_each_side_decides_nothing() {
    use DesignExtrudeOperation::Join;

    let block = [(10, 0.0, true), (11, -8.0, false)];
    let side = |after: &[Face], updated| {
        caps(
            Join,
            TravelStart::ProfilePlane,
            transition(&block, after, updated),
        )
    };
    let boss = (INSERTED, 8.0, true);
    assert_eq!(
        side(&[block[0], block[1], boss], Some(10)),
        Some(DesignExtrudeCapSide::WithSketch)
    );
    assert_eq!(side(&[block[0], block[1]], Some(10)), None);
    let below = (INSERTED + 1, -8.0, false);
    assert_eq!(side(&[block[0], block[1], boss, below], Some(10)), None);
}

const UP: [f64; 3] = [0.0, 0.0, 1.0];

/// A cut through all along the Sketch normal from a block whose top is in the
/// Sketch plane. It inserts one face at each of `heights`.
fn cut_through(normal: [f64; 3], heights: &[f64]) -> Option<DesignExtrudeOpposedNormal> {
    cut_beside(normal, heights, None)
}

/// As [`cut_through`], where a face lies 2 above the Sketch plane before the
/// cut, which the cut can keep.
fn cut_beside(
    normal: [f64; 3],
    heights: &[f64],
    keeps_above: Option<bool>,
) -> Option<DesignExtrudeOpposedNormal> {
    let square = vec![(0.0, 0.0), (4.0, 0.0), (4.0, 4.0), (0.0, 4.0)];
    let face = |slot: i64, z: f64| (slot, z, vec![square.clone()]);
    let above = keeps_above.map(|_| face(11, 2.0));
    let before = [Some(face(10, 0.0)), above]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
    let after = before
        .iter()
        .filter(|(slot, ..)| *slot != 11 || keeps_above == Some(true))
        .cloned()
        .chain((INSERTED..).zip(heights).map(|(slot, z)| face(slot, *z)))
        .collect::<Vec<_>>();
    let history = crate::test_support::history::history(
        "f3d:history".into(),
        0,
        None,
        false,
        vec![
            state(2, plane_faces(&after)),
            state(1, plane_faces(&before)),
        ],
    );
    let travel = travel(
        DesignExtrudeOperation::Cut,
        TravelSides::One(TravelEnd::ThroughAll),
    );
    opposed_in(
        DesignExtrudeExtent::OneSidedThroughAll,
        normal,
        travel,
        history,
    )
}

#[test]
fn the_walls_of_a_through_all_cut_show_its_side() {
    use DesignExtrudeCapSide::{AgainstSketch, WithSketch};

    let side = |normal, heights: &[f64]| cut_through(normal, heights).map(|opposed| opposed.caps);
    assert_eq!(side(UP, &[0.0, -8.0]), Some(Some(AgainstSketch)));
    assert_eq!(side(UP, &[0.0, 8.0]), None);
    assert_eq!(side(UP, &[8.0, -8.0]), Some(None));
    assert_eq!(side(UP, &[0.0]), Some(None));
    assert_eq!(side(DOWN, &[0.0, -8.0]), Some(Some(AgainstSketch)));
    assert_eq!(side(DOWN, &[0.0, 8.0]), Some(Some(WithSketch)));
    assert_eq!(side(DOWN, &[8.0, -8.0]), Some(None));
}

/// The cut takes the part of the block above the Sketch plane away. The face at
/// -8 is an older one that it shortens.
#[test]
fn a_cut_that_takes_material_ahead_of_its_sketch_keeps_its_side() {
    use DesignExtrudeCapSide::AgainstSketch;

    let side =
        |normal, keeps| cut_beside(normal, &[0.0, -8.0], Some(keeps)).map(|opposed| opposed.caps);
    assert_eq!(side(UP, false), Some(None));
    assert_eq!(side(DOWN, false), Some(None));
    assert_eq!(side(UP, true), Some(Some(AgainstSketch)));
}
