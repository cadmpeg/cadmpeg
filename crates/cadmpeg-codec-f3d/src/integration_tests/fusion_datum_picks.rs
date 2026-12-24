// SPDX-License-Identifier: Apache-2.0
//! The B-rep entities that a work axis and a User Coordinate System pick.

use cadmpeg_ir::design::construction::{InputReference, Relation};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::datum::DatumElement;
use cadmpeg_ir::design::refs::EntityRef;
use cadmpeg_ir::design::selection::Picks;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::report::loss::LossNote;

use super::decode;
use crate::loss::F3dLossCode;

/// Each input of the one work axis or coordinate frame of `ir`: its relation
/// and the one entity that it resolves to.
fn inputs(ir: &CadIr) -> Vec<(Option<Relation>, EntityRef)> {
    let mut data = ir.design.features.iter().filter_map(|feature| {
        let FeatureOperation::Datum(datum) = &feature.definition.operation else {
            return None;
        };
        match &datum.element {
            DatumElement::Axis(axis) => Some(axis.inputs.as_slice()),
            DatumElement::Frame(frame) => Some(frame.inputs.as_slice()),
            DatumElement::Plane(_) | DatumElement::Points(_) => None,
        }
    });
    let inputs = data.next().expect("a datum");
    assert!(data.next().is_none(), "one datum");
    inputs
        .iter()
        .map(|input| {
            let Some(InputReference::Picks(selection)) = &input.reference else {
                panic!("a selection")
            };
            let Picks::Named(picks) = &selection.picks else {
                panic!("a named pick")
            };
            let [pick] = picks.as_slice() else {
                panic!("one pick")
            };
            let Some([entity]) = pick.resolved.as_deref() else {
                panic!("one entity, found {pick:?}")
            };
            let relation = input.role.as_ref().map(|role| role.relation.clone());
            (relation, entity.clone())
        })
        .collect()
}

fn charges(losses: &[LossNote], code: F3dLossCode) -> bool {
    losses.iter().any(|loss| loss.code == code.kind())
}

/// The axis goes through the vertices (0, 0, 0) and (40, 30, 10) mm.
#[test]
fn a_two_point_axis_names_its_vertices() {
    let result = decode(include_bytes!("../../../../corpus/f3d/axis_two_vertices.f3d").to_vec());
    let ir = result.ir();
    let position = |entity: &EntityRef| -> Point3 {
        let EntityRef::Vertex(id) = entity else {
            panic!("a vertex, found {entity:?}")
        };
        let vertex = ir
            .geometry
            .vertices
            .iter()
            .find(|vertex| vertex.id == *id)
            .expect("the vertex");
        let point = ir
            .geometry
            .points
            .iter()
            .find(|point| point.id == vertex.point)
            .expect("the point");
        point.position().get()
    };
    let inputs = inputs(ir);
    assert_eq!(inputs.len(), 2);
    for ((relation, entity), expected) in inputs
        .iter()
        .zip([Point3::new(0.0, 0.0, 0.0), Point3::new(40.0, 30.0, 10.0)])
    {
        assert_eq!(*relation, Some(Relation::Coincident));
        assert!(position(entity).distance(expected) < 1.0e-9, "{entity:?}");
    }
    assert!(charges(
        &result.report().losses,
        F3dLossCode::FeatureDatumRecipeAssumed
    ));
    assert!(!charges(
        &result.report().losses,
        F3dLossCode::FeatureDatumElementUnresolved
    ));
}

/// The coordinate system sits at the centre of the top face z = 10 mm, which
/// gives its origin and its z axis.
#[test]
fn a_coordinate_system_names_the_face_that_it_sits_on() {
    let result = decode(include_bytes!("../../../../corpus/f3d/ucs_face_center.f3d").to_vec());
    let ir = result.ir();
    let inputs = inputs(ir);
    let [(None, first), (None, second)] = inputs.as_slice() else {
        panic!("two inputs without a role, found {inputs:?}")
    };
    assert_eq!(first, second);
    let EntityRef::Face(id) = first else {
        panic!("a face, found {first:?}")
    };
    let face = ir
        .geometry
        .faces
        .iter()
        .find(|face| face.id == *id)
        .expect("the face");
    let surface = ir
        .geometry
        .surfaces
        .iter()
        .find(|surface| surface.id == face.surface)
        .expect("the surface");
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)) = &surface.geometry else {
        panic!("a plane")
    };
    assert!((plane.origin().get().z - 10.0).abs() < 1.0e-9);
    assert!((plane.frame().axis().as_raw().z.abs() - 1.0).abs() < 1.0e-9);
    assert!(!charges(
        &result.report().losses,
        F3dLossCode::FeatureDatumElementUnresolved
    ));
}
