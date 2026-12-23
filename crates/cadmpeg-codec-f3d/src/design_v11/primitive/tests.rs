// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::shared::RadialDimension;
use cadmpeg_ir::design::ops::swept::{Primitive, PrimitiveShape};
use cadmpeg_ir::design::options::{Boolean, BooleanOp, Targets};
use cadmpeg_ir::design::selection::{Anchor, Picks};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::PositiveLength;

use crate::design_v11::body::tests::{group, names, reference, scope, Document, Stated};
use crate::records::feature::extrude::DesignExtrudeOperation;
use crate::records::feature::primitives::{
    DesignBoxPrimitive, DesignCylinderBodies, DesignCylinderConstruction, DesignCylinderPrimitive,
    DesignSpherePrimitive, DesignTorusPrimitive,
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

fn diameter(value: f64) -> Option<RadialDimension<PositiveLength>> {
    length(value).map(RadialDimension::Diameter)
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
fn a_cylinder_states_its_sizes_and_its_stored_frame() {
    let stated = cylinder(2.0, None, Some(matrix()));
    assert!(stated.complete());
    assert_eq!(
        primitive(&stated).shape,
        PrimitiveShape::Cylinder {
            radius: diameter(10.0),
            height: length(20.0),
            angle: None,
        }
    );
    assert_eq!(origin(&stated), Some(Point3::new(10.0, 20.0, 30.0)));
}

#[test]
fn a_cylinder_that_cuts_states_its_target_bodies() {
    let stated = cylinder(2.0, None, Some(matrix()));
    let Some(Boolean::Apply {
        op: BooleanOp::Cut,
        targets: Some(Targets::Selected(targets)),
    }) = &primitive(&stated).output.boolean
    else {
        panic!("expected a cut with targets")
    };
    assert_eq!(names(targets), [101, 102]);

    let stated = cylinder_document(2.0, None, Some(matrix())).stated();
    assert!(stated.lost("the target bodies"));
    assert_eq!(
        primitive(&stated).output.boolean,
        Some(Boolean::Apply {
            op: BooleanOp::Cut,
            targets: Some(Targets::unread(Anchor::Input)),
        })
    );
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
fn a_cylinder_without_a_frame_names_its_placement_record_or_loses_it() {
    let construction = DesignCylinderConstruction {
        placement_record_index: 44,
        bodies: Some(DesignCylinderBodies::default()),
        local_frame: None,
    };
    let stated = cylinder(2.0, Some(construction), None);
    assert!(stated.complete());
    let placement = primitive(&stated).placement.as_ref().unwrap();
    assert_eq!(placement.resolved, None);
    assert_eq!(names(reference(&placement.inputs[0])), [44]);

    let stated = cylinder(2.0, None, None);
    assert!(stated.lost("the placement"));
    let placement = primitive(&stated).placement.as_ref().unwrap();
    assert_eq!(reference(&placement.inputs[0]).picks, Picks::Unread);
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

#[test]
fn a_box_states_its_sizes_along_the_axes_of_its_frame() {
    let stored: DesignBoxPrimitive = json::from_value(cadmpeg_core::json!({
        "length":2.0,"length_record_index":61,"length_offset":0,
        "width":3.0,"width_record_index":62,"width_offset":0,
        "height":4.0,"height_record_index":63,"height_offset":0,
        "offset_x":-1.0,"offset_x_record_index":64,"offset_x_offset":0,
        "offset_y":2.0,"offset_y_record_index":65,"offset_y_offset":0,
        "operation":"new_body","operation_offset":0
    }))
    .unwrap();
    let stated = stated(DesignFeatureKind::BoxPrimitive, |payload| {
        if let DesignScopePayloadMut::BoxPrimitive(slot) = payload {
            *slot = Some(stored);
        }
    });
    assert!(stated.complete());
    assert_eq!(
        primitive(&stated).shape,
        PrimitiveShape::Box {
            size: [length(20.0), length(30.0), length(40.0)],
        }
    );
    assert_eq!(origin(&stated), Some(Point3::new(-10.0, 20.0, 0.0)));
    assert_eq!(primitive(&stated).output.boolean, Some(Boolean::NewBody));
}

#[test]
fn a_sphere_and_a_torus_state_their_diameters() {
    let positive = |value| cadmpeg_ir::scalar::PositiveReal::new(value).unwrap();
    let sphere = stated(DesignFeatureKind::SpherePrimitive, |payload| {
        if let DesignScopePayloadMut::SpherePrimitive(slot) = payload {
            *slot = Some(DesignSpherePrimitive {
                diameter: positive(1.0),
                diameter_record_index: 41,
                diameter_offset: 0,
                transform: matrix(),
                transform_offset: Some(72),
                support_transform: None,
                prefix_framing_assumed: false,
                diameter_owner_assumed: false,
                diameter_source_assumed: false,
                local_frame_assumption: None,
                placement_record_index: Some(43),
                operation: DesignExtrudeOperation::NewBody,
                operation_offset: 22,
            });
        }
    });
    assert!(sphere.complete());
    assert_eq!(
        primitive(&sphere).shape,
        PrimitiveShape::Sphere {
            radius: diameter(10.0),
            latitudes: None,
            longitude: None,
        }
    );
    assert_eq!(origin(&sphere), Some(Point3::new(10.0, 20.0, 30.0)));
    let placement = primitive(&sphere).placement.as_ref().unwrap();
    assert_eq!(names(reference(&placement.inputs[0])), [43]);

    let torus = stated(DesignFeatureKind::TorusPrimitive, |payload| {
        if let DesignScopePayloadMut::TorusPrimitive(slot) = payload {
            *slot = Some(DesignTorusPrimitive {
                major_diameter: positive(4.0),
                major_diameter_record_index: 41,
                major_diameter_offset: 0,
                minor_diameter: positive(1.0),
                minor_diameter_record_index: 42,
                minor_diameter_offset: 0,
                transform: matrix(),
                transform_offset: 72,
                operation: DesignExtrudeOperation::NewBody,
                operation_offset: 22,
            });
        }
    });
    assert!(torus.complete());
    assert_eq!(
        primitive(&torus).shape,
        PrimitiveShape::Torus {
            radii: [diameter(40.0), diameter(10.0)],
            latitudes: None,
            longitude: None,
        }
    );
    assert_eq!(origin(&torus), Some(Point3::new(10.0, 20.0, 30.0)));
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
                draft.layout_fixture_references();
                draft.paired_byte_offset = draft.paired_byte_offset.max(draft.kind_offset + 96);
                draft.frame_length = draft.paired_byte_offset - draft.byte_offset;
                draft.layout_fixture_tail();
            })
            .unwrap();
        let stated = Document::new([box_scope]).stated();
        let placement = primitive(&stated).placement.as_ref().unwrap();
        assert_eq!(names(reference(&placement.inputs[0])), [11], "{members:?}");
    }
}

#[test]
fn a_box_of_negative_height_runs_against_the_z_axis_of_its_frame() {
    let stored: DesignBoxPrimitive = json::from_value(cadmpeg_core::json!({
        "length":2.0,"length_record_index":61,"length_offset":0,
        "width":3.0,"width_record_index":62,"width_offset":0,
        "height":-4.0,"height_record_index":63,"height_offset":0,
        "offset_x":0.0,"offset_x_record_index":64,"offset_x_offset":0,
        "offset_y":0.0,"offset_y_record_index":65,"offset_y_offset":0,
        "operation":"new_body","operation_offset":0
    }))
    .unwrap();
    let stated = stated(DesignFeatureKind::BoxPrimitive, |payload| {
        if let DesignScopePayloadMut::BoxPrimitive(slot) = payload {
            *slot = Some(stored);
        }
    });
    assert!(stated.complete());
    assert_eq!(
        primitive(&stated).shape,
        PrimitiveShape::Box {
            size: [length(20.0), length(30.0), length(40.0)],
        }
    );
    assert_eq!(origin(&stated), Some(Point3::new(0.0, 0.0, -40.0)));
}
