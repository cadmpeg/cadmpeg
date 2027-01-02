// SPDX-License-Identifier: Apache-2.0

use super::{height, plane};
use crate::design::extrude_travel::{ExtrudeTravel, TravelEnd, TravelSides, TravelStart};
use crate::design::extrusions::Extrusion;
use crate::design::geometry::ProfileGeometryWork;
use crate::design::profile_select::cap_regions::material::tests::{body, Block};
use crate::design::profile_select::ExtrudeProfileResolution;
use crate::design::profiles::{PlanarProfileRef, ProfileRef};
use crate::design::scope_histories::ScopeHistories;
use crate::design::sketches::{Sketch, SketchEntity, SketchEntityUse, SketchGeometry};
use crate::design::test_support::empty_sketch;
use crate::test_support::extrusion::{extrusion, travel};
use crate::test_support::history::{delta_state, history};
use cadmpeg_f3d_native::history_records::{AsmHistoricalTopology, AsmHistory};
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::math::{Point2, Point3, Vector3};

const TOLERANCE: f64 = 1.0e-6;
const HISTORY: &str = "synthetic:test:history#end-face";

/// A Sketch in the plane z 0 with one profile, the square from 0 to 2 in x and y.
pub(crate) fn square() -> (Sketch, Vec<SketchEntity>) {
    let mut sketch = empty_sketch(SketchId::mint("synthetic:test:sketch#end-face").unwrap());
    let corners = [(0.0, 0.0), (2.0, 0.0), (2.0, 2.0), (0.0, 2.0)];
    let entities = ["bottom", "right", "top", "left"]
        .into_iter()
        .enumerate()
        .map(|(side, name)| {
            let [from, to] = [corners[side], corners[(side + 1) % 4]];
            SketchEntity::new(
                SketchEntityId::mint(format!("synthetic:test:curve#{name}")).unwrap(),
                sketch.id.clone(),
                SketchGeometry::line(Point2::new(from.0, from.1), Point2::new(to.0, to.1)).unwrap(),
            )
        })
        .collect::<Vec<_>>();
    sketch.profiles = vec![entities
        .iter()
        .map(|entity| SketchEntityUse {
            entity: entity.id().clone(),
            reversed: false,
        })
        .collect()];
    (sketch, entities)
}

pub(crate) fn whole(sketch: &Sketch) -> ProfileRef {
    ProfileRef::Planar(PlanarProfileRef::sketch_profiles(sketch.id.clone(), vec![0]).unwrap())
}

fn block(slot: i64, x: [f64; 2], heights: [f64; 2]) -> Block {
    Block {
        slot,
        x,
        y: [0.0, 2.0],
        bottom: heights[0],
        tops: [heights[1]; 2],
    }
}

/// The states 1 and 2 of one history.
fn steps(before: AsmHistoricalTopology, after: AsmHistoricalTopology) -> AsmHistory {
    let states = [(2, after), (1, before)]
        .into_iter()
        .map(|(state, topology)| {
            let id = format!("synthetic:test:state#{state}");
            (delta_state(id, HISTORY, state), Some(topology), Vec::new())
        })
        .collect();
    history(HISTORY.into(), 0, None, false, states)
}

/// The history of a new body over [`square`] up to a plane that rises from the
/// height 3 at x = 0 to the height 4 at x = 2.
pub(crate) fn inclined() -> AsmHistory {
    steps(body(&[]), body(&[sloped()]))
}

fn sloped() -> Block {
    Block {
        tops: [3.0, 4.0],
        ..block(11, [0.0, 2.0], [0.0, 3.0])
    }
}

/// The history of a new body over [`square`] up to the height `top`.
pub(crate) fn raised(top: f64) -> AsmHistory {
    steps(body(&[]), body(&[block(11, [0.0, 2.0], [0.0, top])]))
}

pub(crate) fn in_step(scope: &mut DesignParameterScope) {
    scope
        .try_edit(|draft| {
            draft.frame_length = 124;
            draft.paired_byte_offset = 124;
            draft.history_state_id = Some(2);
            draft.previous_history_state_id = Some(1);
            draft.previous_history_state_id_offset = Some(78);
        })
        .unwrap();
}

fn to_target(operation: DesignExtrudeOperation) -> ExtrudeTravel {
    let end = TravelEnd::Faces {
        group: "synthetic:test:group#end".into(),
        offset: Some(0.0),
    };
    travel(operation, TravelSides::One(end))
}

fn end(history: &AsmHistory, travel: ExtrudeTravel) -> Option<f64> {
    read(history, travel, |extrusion, sketch, resolution| {
        height(extrusion, sketch, resolution).unwrap()
    })
    .map(cadmpeg_ir::scalar::FiniteReal::get)
}

fn read<T>(
    history: &AsmHistory,
    travel: ExtrudeTravel,
    reader: impl FnOnce(&Extrusion<'_>, &Sketch, &ExtrudeProfileResolution<'_>) -> T,
) -> T {
    let (sketch, entities) = square();
    let mut scope =
        DesignParameterScope::try_empty("f3d:test:scope#7", DesignFeatureKind::Extrude, 7).unwrap();
    in_step(&mut scope);
    let extrusion = extrusion(&scope, whole(&sketch), travel);
    crate::test_support::with_decode_context(|ctx| {
        let resolution = ExtrudeProfileResolution {
            entities: &entities,
            spatial_sketches: &[],
            spatial_entities: &[],
            histories: std::slice::from_ref(history),
            scope_histories: &ScopeHistories::default(),
            linear_tolerance: TOLERANCE,
            angular_tolerance: TOLERANCE,
            profile_work: &ProfileGeometryWork::new(),
            ctx,
        };
        reader(&extrusion, &sketch, &resolution)
    })
}

#[test]
fn the_end_face_of_a_new_body_or_a_join_shows_the_end() {
    let new = to_target(DesignExtrudeOperation::NewBody);
    assert_eq!(end(&raised(3.0), new), Some(3.0));

    let old = block(10, [0.0, 5.0], [-1.0, 0.0]);
    let added = block(11, [0.0, 2.0], [0.0, 3.0]);
    let joined = steps(body(&[old]), body(&[old, added]));
    let join = to_target(DesignExtrudeOperation::Join);
    assert_eq!(end(&joined, join), Some(3.0));
}

/// The faces of a pocket have the places of the faces of a block and face its
/// inside.
#[test]
fn the_floor_of_a_cut_shows_the_end_below_the_profile_plane() {
    let old = block(10, [0.0, 5.0], [-9.0, 0.0]);
    let mut after = body(&[old, block(11, [0.0, 2.0], [-4.0, 0.0])]);
    for sense in &mut after.face_senses {
        sense.forward ^= sense.face / 1000 == 11;
    }
    let history = steps(body(&[old]), after);
    for (reversed, expected) in [(true, Some(-4.0)), (false, None)] {
        let down = ExtrudeTravel {
            reversed: Some(reversed),
            ..to_target(DesignExtrudeOperation::Cut)
        };
        assert_eq!(end(&history, down), expected, "{reversed}");
    }
}

#[test]
fn another_shape_of_the_step_shows_no_end() {
    let whole = [0.0, 2.0];
    for (case, blocks) in [
        (
            "part of the profile",
            vec![block(11, [0.0, 1.0], [0.0, 3.0])],
        ),
        (
            "more than the profile",
            vec![block(11, [0.0, 5.0], [0.0, 3.0])],
        ),
        (
            "two end planes",
            vec![
                block(11, [0.0, 1.0], [0.0, 3.0]),
                block(12, [1.0, 2.0], [0.0, 4.0]),
            ],
        ),
        ("a slanted end", vec![sloped()]),
        (
            "a start above the plane",
            vec![block(11, whole, [1.0, 3.0])],
        ),
        (
            "an end below the plane",
            vec![block(11, whole, [-3.0, 0.0])],
        ),
        ("no new face", Vec::new()),
    ] {
        let history = steps(body(&[]), body(&blocks));
        let new = to_target(DesignExtrudeOperation::NewBody);
        assert_eq!(end(&history, new), None, "{case}");
    }
}

#[test]
fn another_form_of_the_travel_shows_no_end() {
    let raised = raised(3.0);
    let new = || to_target(DesignExtrudeOperation::NewBody);
    let TravelSides::One(side) = new().sides else {
        panic!("one side");
    };
    for travel in [
        to_target(DesignExtrudeOperation::Intersect),
        ExtrudeTravel {
            reversed: Some(true),
            ..new()
        },
        ExtrudeTravel {
            reversed: None,
            ..new()
        },
        ExtrudeTravel {
            start: TravelStart::Offset(1.0),
            ..new()
        },
        ExtrudeTravel {
            sides: TravelSides::Two(side.clone(), side),
            ..new()
        },
    ] {
        let case = format!("{travel:?}");
        assert_eq!(end(&raised, travel), None, "{case}");
    }
}

/// The point and the normal of the plane that the step shows for its end.
fn end_plane(history: &AsmHistory, travel: ExtrudeTravel) -> Option<(Point3, Vector3)> {
    let (origin, normal) = read(history, travel, plane)?;
    Some((origin, Vector3::from(normal)))
}

#[test]
fn one_plane_across_the_travel_holds_the_new_end_faces() {
    let new = || to_target(DesignExtrudeOperation::NewBody);
    for (history, rise) in [(raised(3.0), 0.0), (inclined(), 0.5)] {
        let (origin, normal) = end_plane(&history, new()).unwrap();
        let across = Vector3::new(-rise, 0.0, 1.0).unit().unwrap();
        assert!(normal.cross(across).norm() < TOLERANCE);
        let depth = Point3::new(0.0, 0.0, 3.0).vector_from(origin).dot(across);
        assert!(depth.abs() < TOLERANCE, "{depth}");
    }
}

#[test]
fn several_end_planes_or_another_travel_show_no_plane() {
    let steep = Block {
        tops: [4.0, 3.0],
        ..block(12, [2.0, 4.0], [0.0, 3.0])
    };
    let apart = steps(body(&[]), body(&[sloped(), steep]));
    let new = || to_target(DesignExtrudeOperation::NewBody);
    assert_eq!(end_plane(&apart, new()), None);
    for travel in [
        to_target(DesignExtrudeOperation::Intersect),
        ExtrudeTravel {
            reversed: Some(true),
            ..new()
        },
        ExtrudeTravel {
            reversed: None,
            ..new()
        },
        ExtrudeTravel {
            start: TravelStart::Offset(1.0),
            ..new()
        },
    ] {
        let case = format!("{travel:?}");
        assert_eq!(end_plane(&inclined(), travel), None, "{case}");
    }
}
