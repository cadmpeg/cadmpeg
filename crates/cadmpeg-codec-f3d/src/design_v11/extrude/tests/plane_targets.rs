// SPDX-License-Identifier: Apache-2.0

use super::*;
use cadmpeg_ir::design::construction::ScalarDimension;

/// An extrusion of the sketch on the xy plane to `offset` mm past the work
/// plane at (5, 0, 0) whose z axis is `normal` and whose y axis is +Y.
fn past_work_plane(normal: [f64; 3], offset: f64) -> Stated {
    let [x, _, z] = normal;
    let mut plane = work_plane(40);
    plane.with_work_plane_transform(
        [
            [z, 0.0, x, 0.5],
            [0.0, 1.0, 0.0, 0.0],
            [-x, 0.0, z, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ]
        .try_into()
        .unwrap(),
    );
    let mut document = over_face(to(DesignExtrudeExtent::OneSidedToFace), UP, false)
        .groups([end(1, 130, 131)])
        .entities([entity(131, 39, None)]);
    document.records.design_parameter_scopes.push(plane);
    length(document, "Side1Offset", offset).stated()
}

/// The stored offset runs along the normal of the work plane. Where the plane
/// does not face along the profile normal, the reading is an assumption.
#[test]
fn the_offset_of_a_work_plane_target_runs_along_its_normal() {
    for (normal, assumed) in [
        ([0.0, 0.0, 1.0], false),
        ([0.0, 0.0, -1.0], true),
        ([0.8, 0.0, 0.6], true),
    ] {
        for offset in [2.0, -3.0] {
            let stated = past_work_plane(normal, offset);
            assert!(!stated.lost("the side of a target offset"), "{normal:?}");
            assert_eq!(
                stated.noted(F3dLossCode::FeatureExtrudeTargetOffsetAssumed),
                assumed,
                "{normal:?}"
            );
            let Limit::ToPlane(plane) = limits(&stated).1 else {
                panic!("expected a target plane")
            };
            assert_eq!(
                plane.inputs[0].role.as_ref().unwrap().relation,
                Relation::Offset
            );
            assert_eq!(
                plane.inputs[0].value,
                Some(ScalarDimension::Length(parameter(0)))
            );
            let origin = plane.resolved.as_ref().unwrap().origin.get();
            let expected = Point3::new(5.0 + offset * normal[0], 0.0, offset * normal[2]);
            assert!(origin.distance(expected) < 1e-9, "{origin:?}");
        }
    }
}

#[test]
fn a_work_plane_target_without_an_offset_coincides_with_the_plane() {
    let stated = past_work_plane([0.8, 0.0, 0.6], 0.0);
    assert!(!stated.noted(F3dLossCode::FeatureExtrudeTargetOffsetAssumed));
    let Limit::ToPlane(plane) = limits(&stated).1 else {
        panic!("expected a target plane")
    };
    assert_eq!(
        plane.inputs[0].role.as_ref().unwrap().relation,
        Relation::Coincident
    );
    assert_eq!(
        plane.resolved.as_ref().unwrap().origin.get(),
        Point3::new(5.0, 0.0, 0.0)
    );
}

/// A target or start work plane that no plane entity references keeps its
/// plane as an assumption.
#[test]
fn a_work_plane_that_no_plane_entity_references_is_charged() {
    let form = || Form {
        start: DesignExtrudeStart::FromFace,
        ..to(DesignExtrudeExtent::OneSidedToFace)
    };
    let stated = |plane_entity: Option<u32>| {
        let mut plane = work_plane(40);
        plane.work_plane_frame_mut().unwrap().work_plane_entity = plane_entity;
        Document::new([extrusion(stored(form())), plane])
            .groups([
                group(0, 100, &[101], DesignOperandRole::PROFILE),
                faces(1, 120, 121, DesignExtrudeFaceRole::Start),
                end(2, 130, 131),
            ])
            .entities([entity(121, 39, None), entity(131, 39, None)])
            .stated()
    };
    for (entity, charges) in [(Some(39), 0), (None, 2)] {
        let stated = stated(entity);
        assert!(matches!(
            extrude(&stated).origin,
            Some(ExtrudeOrigin::Plane(_))
        ));
        assert!(matches!(limits(&stated).1, Limit::ToPlane(_)));
        let code = F3dLossCode::FeatureRevolvePlaneWorkPlaneAssumed.kind();
        assert_eq!(
            stated
                .losses
                .iter()
                .filter(|loss| loss.code == code)
                .count(),
            charges
        );
    }
}

/// A target identity names the work plane whose entity it is, at any record
/// distance, and not the work plane at the record after it.
#[test]
fn a_target_names_the_work_plane_that_its_entity_references() {
    let stated = |identity: u64| {
        let mut near = work_plane(39);
        near.work_plane_frame_mut().unwrap().work_plane_entity = Some(37);
        let mut far = work_plane(40);
        far.with_work_plane_transform(
            [
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 1.0],
                [0.0, 0.0, 0.0, 1.0],
            ]
            .try_into()
            .unwrap(),
        );
        far.work_plane_frame_mut().unwrap().work_plane_entity = Some(38);
        let mut document = over_face(to(DesignExtrudeExtent::OneSidedToFace), UP, false)
            .groups([end(1, 130, 131)])
            .entities([entity(131, identity, None)]);
        document.records.design_parameter_scopes.extend([near, far]);
        document.stated()
    };
    for (identity, origin) in [
        (37, Point3::new(5.0, 0.0, 0.0)),
        (38, Point3::new(0.0, 0.0, 10.0)),
    ] {
        let stated = stated(identity);
        assert!(!stated.noted(F3dLossCode::FeatureRevolvePlaneWorkPlaneAssumed));
        let Limit::ToPlane(plane) = limits(&stated).1 else {
            panic!("expected a target plane")
        };
        assert_eq!(plane.resolved.as_ref().unwrap().origin.get(), origin);
    }
    assert!(!matches!(limits(&stated(39)).1, Limit::ToPlane(_)));
}

/// An extrusion of the sketch on the xy plane by `distance` mm from `offset` mm
/// past the work plane at (5, 0, 0) with the normal (0, -`sin`, `cos`).
fn from_work_plane([sin, cos]: [f64; 2], distance: f64, offset: f64) -> Stated {
    let form = Form {
        start: DesignExtrudeStart::FromFace,
        ..DISTANCE
    };
    let mut plane = work_plane(40);
    plane.with_work_plane_transform(
        [
            [1.0, 0.0, 0.0, 0.5],
            [0.0, cos, -sin, 0.0],
            [0.0, sin, cos, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ]
        .try_into()
        .unwrap(),
    );
    let mut document = over_face(form, UP, false)
        .groups([faces(1, 130, 131, DesignExtrudeFaceRole::Start)])
        .entities([entity(131, 39, None)]);
    document.records.design_parameter_scopes.push(plane);
    let document = length(document, "ProfileOffset", offset);
    length(document, "AlongDistance", distance).stated()
}

/// The stored offset moves the start plane along its own normal, whichever way
/// the extrusion travels. For a plane inclined to the travel, the reading is an
/// assumption.
#[test]
fn the_offset_of_a_work_plane_start_runs_along_its_normal() {
    for ([sin, cos], distance, assumed) in [
        ([0.0, 1.0], 8.0, false),
        ([0.0, 1.0], -8.0, false),
        ([0.0, -1.0], 8.0, false),
        ([0.0, -1.0], -8.0, false),
        ([0.6, 0.8], 8.0, true),
        ([0.6, 0.8], -8.0, true),
    ] {
        for offset in [2.0, -3.0] {
            let stated = from_work_plane([sin, cos], distance, offset);
            assert_eq!(
                stated.noted(F3dLossCode::FeatureExtrudeStartOffsetDirectionAssumed),
                assumed,
                "{sin} {cos} {distance}"
            );
            let Some(ExtrudeOrigin::Plane(plane)) = &extrude(&stated).origin else {
                panic!("expected a start plane")
            };
            assert_eq!(
                plane.inputs[0].role.as_ref().unwrap().relation,
                Relation::Offset
            );
            assert_eq!(
                plane.inputs[0].value,
                Some(ScalarDimension::Length(parameter(0)))
            );
            let origin = plane.resolved.as_ref().unwrap().origin.get();
            let moved = Point3::new(5.0, -sin * offset, cos * offset);
            assert!(origin.distance(moved) < 1e-9, "{origin:?}");
        }
    }
}
