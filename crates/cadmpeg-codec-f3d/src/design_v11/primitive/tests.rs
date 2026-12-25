// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::swept::{Primitive, PrimitiveShape};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::PositiveLength;

use crate::design_v11::body::tests::{group, names, reference, scope, Document, Stated};
use crate::records::feature::extrude::DesignExtrudeOperation;
use crate::records::feature::primitives::{
    DesignBoxPrimitive, DesignCylinderConstruction, DesignCylinderPrimitive,
};
use crate::records::feature::scope::{DesignFeatureKind, DesignScopePayloadMut};
use crate::records::identity::Located;
use crate::records::sketch_placement::SketchPlacementMatrix;
use crate::records::topology::extrude_selection::DesignOperandRole;

/// A frame with its z axis along -y and its origin at (10, 20, 30) mm.
fn matrix() -> SketchPlacementMatrix {
    [
        [1.0, 0.0, 0.0, 1.0],
        [0.0, 0.0, -1.0, 2.0],
        [0.0, 1.0, 0.0, 3.0],
        [0.0, 0.0, 0.0, 1.0],
    ]
    .try_into()
    .unwrap()
}

fn stated(kind: DesignFeatureKind, set: impl FnOnce(DesignScopePayloadMut<'_>)) -> Stated {
    let mut scope = scope(kind);
    set(scope.payload_mut());
    Document::new([scope]).stated()
}

fn primitive(stated: &Stated) -> &Primitive {
    let FeatureOperation::Primitive(primitive) = &stated.operation else {
        panic!("expected a primitive")
    };
    primitive
}

fn length(value: f64) -> Option<Dimension<PositiveLength>> {
    PositiveLength::new(value).map(Dimension::Literal)
}

fn origin(stated: &Stated) -> Option<Point3> {
    let placement = primitive(stated).placement.as_ref().unwrap();
    placement.resolved.as_ref().map(|frame| frame.origin.get())
}

fn cylinder(
    height: f64,
    construction: Option<DesignCylinderConstruction>,
    transform: Option<SketchPlacementMatrix>,
) -> Stated {
    cylinder_document(height, construction, transform)
        .groups([group(0, 100, &[101, 102], DesignOperandRole::BODIES_A)])
        .stated()
}

fn cylinder_document(
    height: f64,
    construction: Option<DesignCylinderConstruction>,
    transform: Option<SketchPlacementMatrix>,
) -> Document {
    let mut scope = scope(DesignFeatureKind::CylinderPrimitive);
    if let DesignScopePayloadMut::CylinderPrimitive(slot) = scope.payload_mut() {
        *slot = Some(DesignCylinderPrimitive {
            height: cadmpeg_ir::scalar::NonZeroReal::new(height).unwrap(),
            height_record_index: 41,
            height_offset: 0,
            diameter: cadmpeg_ir::scalar::PositiveReal::new(1.0).unwrap(),
            diameter_record_index: 42,
            diameter_offset: 0,
            construction,
            transform: transform.map(|value| Located { value, offset: 72 }),
            operation: DesignExtrudeOperation::Cut,
            operation_offset: 22,
        });
    }
    Document::new([scope])
}

#[test]
fn a_negative_height_turns_the_axis_of_the_frame() {
    let stated = cylinder(-2.0, None, Some(matrix()));
    assert!(stated.complete());
    let primitive = primitive(&stated);
    assert!(matches!(
        &primitive.shape,
        PrimitiveShape::Cylinder { height, .. } if *height == length(20.0)
    ));
    let placement = primitive.placement.as_ref().unwrap();
    let axis = placement.resolved.as_ref().unwrap().z_axis;
    assert_eq!(Vector3::from(axis), Vector3::new(0.0, 1.0, 0.0));
}

#[test]
fn a_cylinder_at_the_origin_without_a_placement_record_has_no_placement() {
    let identity = [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ]
    .try_into()
    .unwrap();
    let stated = cylinder(2.0, None, Some(identity));
    assert!(stated.complete());
    assert_eq!(primitive(&stated).placement, None);
}

/// A 2 by 3 box of `height` whose frame is offset by `offset_x` and `offset_y`.
fn stated_box(height: f64, offset_x: f64, offset_y: f64) -> Stated {
    let stored: DesignBoxPrimitive = json::from_value(cadmpeg_core::json!({
        "length":2.0,"length_record_index":61,"length_offset":0,
        "width":3.0,"width_record_index":62,"width_offset":0,
        "height":height,"height_record_index":63,"height_offset":0,
        "offset_x":offset_x,"offset_x_record_index":64,"offset_x_offset":0,
        "offset_y":offset_y,"offset_y_record_index":65,"offset_y_offset":0,
        "operation":"new_body","operation_offset":0
    }))
    .unwrap();
    stated(DesignFeatureKind::BoxPrimitive, |payload| {
        if let DesignScopePayloadMut::BoxPrimitive(slot) = payload {
            *slot = Some(stored);
        }
    })
}

#[test]
fn a_box_reads_its_placement_before_its_owners_whatever_the_target_group_position() {
    let mut stored: DesignBoxPrimitive = json::from_value(cadmpeg_core::json!({
        "length":2.0,"length_record_index":61,"length_offset":0,
        "width":3.0,"width_record_index":62,"width_offset":0,
        "height":4.0,"height_record_index":63,"height_offset":0,
        "offset_x":0.0,"offset_x_record_index":64,"offset_x_offset":0,
        "offset_y":0.0,"offset_y_record_index":65,"offset_y_offset":0,
        "operation":"join","operation_offset":0
    }))
    .unwrap();
    stored.transform = Some(matrix());
    // The owner members need not follow the box fields: the length owner
    // is the third of them here.
    let box_members = [10, 11, 62, 64, 61, 63, 65, 66];
    let mut leading = vec![70, 71];
    leading.extend(box_members);
    let mut trailing = box_members.to_vec();
    trailing.extend([70, 71]);
    for members in [leading, trailing] {
        let mut box_scope = scope(DesignFeatureKind::BoxPrimitive);
        if let DesignScopePayloadMut::BoxPrimitive(slot) = box_scope.payload_mut() {
            *slot = Some(stored.clone());
        }
        box_scope
            .try_edit(|draft| {
                draft.reference_members =
                    crate::records::identity::ReferenceRun::unlocated(members.clone());
                draft.layout_fixture_frame();
            })
            .unwrap();
        let stated = Document::new([box_scope]).stated();
        let placement = primitive(&stated).placement.as_ref().unwrap();
        assert_eq!(names(reference(&placement.inputs[0])), [11], "{members:?}");
    }
}

#[test]
fn a_box_of_negative_height_runs_against_the_z_axis_of_its_frame() {
    let stated = stated_box(-4.0, 0.0, 0.0);
    assert!(stated.complete());
    assert_eq!(
        primitive(&stated).shape,
        PrimitiveShape::Box {
            size: [length(20.0), length(30.0), length(40.0)],
        }
    );
    assert_eq!(origin(&stated), Some(Point3::new(0.0, 0.0, -40.0)));
}
