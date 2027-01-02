// SPDX-License-Identifier: Apache-2.0
//! Extrudes that start or end at a point.

use cadmpeg_ir::design::construction::InputReference;
use cadmpeg_ir::design::ids::{SpatialSketchEntityId, SpatialSketchId};
use cadmpeg_ir::design::ops::sketch::{Spatial, SpatialCurve};
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::transform::Transform;

use super::other_component::place;
use super::*;
use cadmpeg_f3d_native::records::feature::datum_input::{
    DesignDatumEntity, DesignDatumEntityKind, DesignDatumInput,
};
use cadmpeg_f3d_native::records::feature::extrude::limit_face::DesignExtrudeLimitVertex;

const DIRECTION: F3dLossCode = F3dLossCode::FeatureExtrudeTargetDirectionAssumed;
const START: F3dLossCode = F3dLossCode::FeatureExtrudeStartPointAssumed;
const SKETCH_POINT: &str = "f3d:Design/BulkStream.dat:sketch-point#7";

fn at(z: f64) -> FinitePoint3 {
    FinitePoint3::new(Point3::new(30.0, -20.0, z)).unwrap()
}

fn vertex(record_index: u32, z: f64) -> DesignDatumInput {
    DesignDatumInput {
        record_index,
        entity: Some(DesignDatumEntity {
            state_id: 4,
            kind: DesignDatumEntityKind::Vertex,
            slot: 40,
            brep_source: None,
            ranked: false,
        }),
        point_native_id: None,
        sketch_scope_record_index: None,
        position: Some(at(z)),
    }
}

fn limited(form: Form, inputs: Vec<DesignDatumInput>) -> Document {
    let mut document = over_face(form, UP, false);
    document.records.design_parameter_scopes[0].datum_inputs = inputs;
    document
}

fn to_point(reversed: bool) -> Form {
    Form {
        reversed,
        ..to(DesignExtrudeExtent::OneSidedToFace)
    }
}

#[track_caller]
fn assert_point(point: &Construction<kinds::Point>, record: i64, z: f64) {
    assert_eq!(point.resolved, Some(at(z)));
    let [ConstructionInput {
        reference: Some(InputReference::Picks(selection)),
        ..
    }] = point.inputs.as_slice()
    else {
        panic!("one picked point: {point:?}")
    };
    assert_eq!(names(selection), [record]);
}

#[test]
fn a_vertex_ends_the_travel_at_its_height_above_the_profile() {
    for (z, stored, expected) in [
        (8.0, false, false),
        (8.0, true, false),
        (-8.0, false, true),
        (-8.0, true, true),
    ] {
        let stated = limited(to_point(stored), vec![vertex(131, z)])
            .groups([end(1, 130, 131)])
            .stated();
        assert!(stated.complete(), "{:?}", stated.losses);
        assert_eq!(reversed(&stated), Some(expected), "{z} {stored}");
        assert_eq!(stated.noted(DIRECTION), stored && !expected, "{z} {stored}");
        assert!(!stated.noted(START));
        let Limit::ToPoint(point) = limits(&stated).1 else {
            panic!("a point: {:?}", limits(&stated).1)
        };
        assert_point(point, 131, z);
    }
}

#[test]
fn a_vertex_in_the_start_plane_leaves_the_direction_to_the_stored_reversal() {
    for stored in [false, true] {
        let stated = limited(to_point(stored), vec![vertex(131, 0.0)])
            .groups([end(1, 130, 131)])
            .stated();
        assert_eq!(reversed(&stated), Some(stored));
        assert!(stated.noted(DIRECTION));
    }
}

#[test]
fn an_offset_from_a_vertex_is_a_native_option_and_gives_no_direction() {
    let document = limited(to_point(false), vec![vertex(131, -8.0)]).groups([end(1, 130, 131)]);
    let stated = length(document, "Side1Offset", 2.0).stated();
    assert!(matches!(limits(&stated).1, Limit::ToPoint(_)));
    let options = &extrude(&stated).native_options;
    assert!(options.contains_key(&cadmpeg_ir::codec_name!("f3d:Side1Offset")));
    assert!(stated.lost("the side of a target offset"));
    assert_eq!(reversed(&stated), Some(false));
    assert!(stated.noted(DIRECTION));
}

#[test]
fn two_vertices_end_the_two_sides() {
    let form = to(DesignExtrudeExtent::TwoSidedToFaces);
    let stated = limited(form, vec![vertex(131, -8.0), vertex(141, 5.0)])
        .groups([end(1, 130, 131), end(2, 140, 141)])
        .stated();
    assert_eq!(reversed(&stated), Some(true));
    assert!(stated.noted(DIRECTION));
    let (Limit::ToPoint(second), Limit::ToPoint(first)) = limits(&stated) else {
        panic!("two points: {:?}", limits(&stated))
    };
    assert_point(first, 131, -8.0);
    assert_point(second, 141, 5.0);
}

#[test]
fn a_start_and_an_end_at_points_give_the_direction_in_both_orders() {
    for (start, stop, expected) in [
        (5.0, 3.0, true),
        (3.0, 5.0, false),
        (5.0, -8.0, true),
        (-8.0, 5.0, false),
    ] {
        for stored in [false, true] {
            let form = Form {
                start: DesignExtrudeStart::FromFace,
                ..to_point(stored)
            };
            let from_start = limited(form, vec![vertex(131, start), vertex(141, stop)])
                .groups([
                    faces(1, 130, 131, DesignExtrudeFaceRole::Start),
                    end(2, 140, 141),
                ])
                .stated();
            let form = Form {
                reversed: stored,
                ..to(DesignExtrudeExtent::TwoSidedToFaces)
            };
            let two_sides = limited(form, vec![vertex(131, stop), vertex(141, start)])
                .groups([end(1, 130, 131), end(2, 140, 141)])
                .stated();
            let case = format!("{start} {stop} {stored}");
            assert_eq!(reversed(&from_start), Some(expected), "{case}");
            assert_eq!(from_start.noted(DIRECTION), stored != expected, "{case}");
            assert!(from_start.noted(START), "{case}");
            if start * stop < 0.0 {
                assert_eq!(reversed(&two_sides), Some(expected), "{case}");
                assert!(two_sides.noted(DIRECTION), "{case}");
                assert!(!two_sides.noted(START), "{case}");
            }
        }
    }
}

#[test]
fn a_vertex_starts_the_travel_without_a_start_offset() {
    let form = Form {
        start: DesignExtrudeStart::FromFace,
        ..to_point(false)
    };
    for (offset, starts_at_point) in [(0.0, true), (2.0, false)] {
        let document = limited(form, vec![vertex(131, 5.0), vertex(141, 3.0)]).groups([
            faces(1, 130, 131, DesignExtrudeFaceRole::Start),
            end(2, 140, 141),
        ]);
        let stated = length(document, "ProfileOffset", offset).stated();
        assert_eq!(reversed(&stated), Some(starts_at_point), "{offset}");
        assert_eq!(stated.noted(START), starts_at_point, "{offset}");
        match &extrude(&stated).origin {
            Some(ExtrudeOrigin::Point(point)) if starts_at_point => assert_point(point, 131, 5.0),
            Some(ExtrudeOrigin::Faces {
                offset: Some(held), ..
            }) if !starts_at_point => assert_eq!(*held, parameter(0)),
            origin => panic!("{offset}: {origin:?}"),
        }
    }
}

#[test]
fn a_sketch_point_ends_the_travel_as_a_pick_of_its_sketch() {
    let entity = SpatialSketchEntityId::mint("f3d:model:spatial-sketch-entity#1").unwrap();
    let input = DesignDatumInput {
        record_index: 131,
        entity: None,
        point_native_id: Some(SKETCH_POINT.to_owned()),
        sketch_scope_record_index: None,
        position: None,
    };
    let held = SketchEntity::<Spatial> {
        native_ref: cadmpeg_ir::native::native_record_id(SKETCH_POINT.to_owned()),
        ..SketchEntity::<Spatial>::new(
            entity.clone(),
            SpatialSketchId::mint("f3d:model:spatial-sketch#1").unwrap(),
            EntityDefinition::Free(SpatialCurve::Point(at(-8.0))),
        )
    };
    let sketched = |stored| {
        let mut document =
            limited(to_point(stored), vec![input.clone()]).groups([end(1, 130, 131)]);
        document.sketches.spatial_entities = vec![held.clone()];
        document.stated()
    };
    let along = sketched(true);
    assert_eq!(reversed(&along), Some(true));
    assert!(!along.noted(DIRECTION));
    let stated = sketched(false);
    assert_eq!(reversed(&stated), Some(true));
    assert!(stated.noted(DIRECTION));
    let Limit::ToPoint(point) = limits(&stated).1 else {
        panic!("a point: {:?}", limits(&stated).1)
    };
    assert_point(point, 131, -8.0);
    let Some(InputReference::Picks(selection)) = &point.inputs[0].reference else {
        panic!("a pick")
    };
    assert_eq!(
        picks(selection)[0].target,
        PickTarget::SpatialSketchEntity(entity)
    );
}

#[test]
fn a_target_without_a_read_point_stays_a_pick_of_geometry() {
    let unresolved = DesignDatumInput {
        entity: None,
        position: None,
        ..vertex(131, 0.0)
    };
    for inputs in [Vec::new(), vec![unresolved], vec![vertex(132, 8.0)]] {
        let stated = limited(to_point(false), inputs)
            .groups([end(1, 130, 131)])
            .stated();
        assert_eq!(names(target(limits(&stated).1).0), [131]);
        assert!(stated.noted(DIRECTION));
    }
}

#[test]
fn a_target_plane_and_a_target_vertex_leave_the_order_of_the_sides_assumed() {
    let document = limited(
        to(DesignExtrudeExtent::TwoSidedToFaces),
        vec![vertex(141, -3.0)],
    )
    .groups([end(1, 120, 121), end(2, 140, 141)]);
    let stated = document.stated();
    assert_eq!(reversed(&stated), Some(false));
    assert!(stated.noted(DIRECTION));
}

/// An Extrude to a vertex at the height 8 mm that another occurrence holds,
/// which stands `now` millimetres above the root. A new face lies at `height`
/// from the vertex.
fn to_vertex_elsewhere(offset: f64, height: f64, now: f64) -> Stated {
    length(vertex_elsewhere(height, now), "Side1Offset", offset).stated()
}

fn vertex_elsewhere(height: f64, now: f64) -> Document {
    let mut document = over_face(to_point(false), UP, false)
        .groups([end(1, 130, 131)])
        .occurrences(&["1", "2"]);
    let places = [("own", 10.0), ("a", now)];
    for (occurrence, (name, z)) in document.occurrences.iter_mut().zip(places) {
        occurrence.prototype =
            ProductDefinitionId::mint(format!("f3d:model:component#{name}")).unwrap();
        occurrence.transform = Transform::affine([
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, z],
        ]);
    }
    document.component = Some(document.occurrences[0].prototype.clone());
    let scope = &mut document.records.design_parameter_scopes[0];
    scope.extrude_mut().unwrap().extrude_limit_vertices = vec![DesignExtrudeLimitVertex {
        group_record_index: 130,
        record_index: 131,
        own: place("1", 1.0),
        target: place("2", 1.7),
        brep_source: "a.smbh".into(),
        state_id: 3,
        slot: 40,
        position: at(1.0),
        height: FiniteReal::new(height).unwrap(),
    }];
    document
}

#[test]
fn a_vertex_of_another_occurrence_ends_the_travel_in_its_context() {
    let stated = to_vertex_elsewhere(0.0, 0.0, 17.0);
    assert_eq!(reversed(&stated), Some(false));
    let Limit::ToPoint(point) = limits(&stated).1 else {
        panic!("a point: {:?}", limits(&stated).1)
    };
    assert_point(point, 131, 8.0);
    let Some(InputReference::Picks(selection)) = &point.inputs[0].reference else {
        panic!("a pick")
    };
    let [pick] = picks(selection) else {
        panic!("one pick")
    };
    assert!(pick.context.is_some());
    assert_eq!(
        pick.witness.as_ref().and_then(|witness| witness.point),
        Some(at(1.0))
    );
}

#[test]
fn an_offset_from_a_vertex_runs_to_the_side_of_the_new_face() {
    for (offset, height, expected) in [
        (2.0, 2.0, parameter(0)),
        (2.0, -2.0, negated(0)),
        (-2.0, -2.0, parameter(0)),
        (-2.0, 2.0, negated(0)),
    ] {
        let stated = to_vertex_elsewhere(offset, height, 17.0);
        assert_eq!(reversed(&stated), Some(false), "{offset} {height}");
        assert!(!stated.noted(DIRECTION), "{offset} {height}");
        assert!(!stated.lost("the side of a target offset"));
        let Limit::ToPlane(plane) = limits(&stated).1 else {
            panic!("a plane: {:?}", limits(&stated).1)
        };
        let resolved = plane.resolved.as_ref().unwrap();
        assert_eq!(resolved.origin, at(8.0 + height), "{offset} {height}");
        assert_eq!(Vector3::from(resolved.normal), UP);
        let [ConstructionInput {
            role: Some(role),
            value: Some(ScalarDimension::Length(distance)),
            ..
        }] = plane.inputs.as_slice()
        else {
            panic!("one offset: {plane:?}")
        };
        assert_eq!(role.relation, Relation::Offset);
        assert_eq!(*distance, expected, "{offset} {height}");
    }
}

#[test]
fn an_offset_from_a_vertex_can_cross_the_start_plane() {
    for offset in [-12.0, 12.0] {
        let stated = to_vertex_elsewhere(offset, -12.0, 17.0);
        assert_eq!(reversed(&stated), Some(true), "{offset}");
        assert!(stated.noted(DIRECTION), "{offset}");
    }
}

#[test]
fn a_vertex_of_an_occurrence_that_moved_stays_a_pick_of_geometry() {
    let stated = to_vertex_elsewhere(0.0, 0.0, 18.0);
    assert_eq!(names(target(limits(&stated).1).0), [131]);
    assert!(stated.noted(DIRECTION));
}

/// The Extrude of the archive member lies in occurrence 1, and its feature
/// states the root component, which holds the vertex.
#[test]
fn a_vertex_in_the_frame_of_the_feature_has_its_witness_there() {
    let mut document = vertex_elsewhere(0.0, 17.0);
    let extrude = document.records.design_parameter_scopes[0].extrude_mut();
    extrude.unwrap().extrude_limit_vertices[0].target = super::profile_place::place(&[], 0.0);
    let stated = document.in_archive().stated();
    let Limit::ToPoint(point) = limits(&stated).1 else {
        panic!("a point: {:?}", limits(&stated).1)
    };
    assert_point(point, 131, -9.0);
    let Some(InputReference::Picks(selection)) = &point.inputs[0].reference else {
        panic!("a pick")
    };
    let [pick] = picks(selection) else {
        panic!("one pick")
    };
    assert_eq!(pick.context, None);
    assert_eq!(
        pick.witness.as_ref().and_then(|witness| witness.point),
        Some(at(-9.0))
    );
}
