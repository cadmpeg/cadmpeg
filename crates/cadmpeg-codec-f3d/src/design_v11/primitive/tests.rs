// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::shared::RadialDimension;
use cadmpeg_ir::design::ops::swept::{Primitive, PrimitiveShape};
use cadmpeg_ir::design::options::{Boolean, BooleanOp, NativeOption, Targets};
use cadmpeg_ir::design::selection::{Anchor, Picks};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::PositiveLength;

use crate::design_v11::body::tests::{
    group, names, noted_with, reference, referring, scope, Document, Stated,
};
use crate::loss::F3dLossCode;
use crate::records::feature::extrude::DesignExtrudeOperation;
use crate::records::feature::primitives::{
    DesignBoxPrimitive, DesignCylinderBodies, DesignCylinderConstruction, DesignCylinderPrimitive,
    DesignSpherePrimitive, DesignTorusPosition, DesignTorusPrimitive,
};
use crate::records::feature::scope::{DesignFeatureKind, DesignScopePayloadMut};
use crate::records::identity::Located;
use crate::records::placement_construction::DesignPlacementConstruction;
use crate::records::sketch_placement::SketchPlacementMatrix;
use crate::records::topology::extrude_selection::DesignOperandRole;
use crate::test_support::placement_construction::placement;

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
fn a_box_states_its_sizes_along_the_axes_of_its_frame() {
    let stated = stated_box(4.0, -1.0, 2.0);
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
fn a_sphere_states_its_diameter() {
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
}

/// A torus of 40 mm and 10 mm whose placement record is 255.
fn torus(position: DesignTorusPosition) -> DesignTorusPrimitive {
    let positive = |value| cadmpeg_ir::scalar::PositiveReal::new(value).unwrap();
    DesignTorusPrimitive {
        placement_record_index: 255,
        local_frame_assumed: false,
        position,
        major_diameter: positive(4.0),
        major_diameter_record_index: 41,
        major_diameter_offset: 0,
        minor_diameter: positive(1.0),
        minor_diameter_record_index: 42,
        minor_diameter_offset: 0,
        transform: matrix(),
        transform_offset: Some(72),
        operation: DesignExtrudeOperation::NewBody,
        operation_offset: 22,
    }
}

fn stated_torus(
    stored: DesignTorusPrimitive,
    placements: Vec<DesignPlacementConstruction>,
) -> Stated {
    let mut scope = scope(DesignFeatureKind::TorusPrimitive);
    if let DesignScopePayloadMut::TorusPrimitive(slot) = scope.payload_mut() {
        *slot = Some(stored);
    }
    let mut document = Document::new([scope]);
    document.records.design_placement_constructions = placements;
    document.stated()
}

#[test]
fn a_torus_lies_in_the_support_frame_that_its_scope_names() {
    let stated = stated_torus(torus(DesignTorusPosition::OnCenter), vec![placement()]);
    assert!(stated.complete());
    assert!(!stated.noted(F3dLossCode::TorusPlacementFrameAssumed));
    let primitive = primitive(&stated);
    assert_eq!(
        primitive.shape,
        PrimitiveShape::Torus {
            radii: [diameter(40.0), diameter(10.0)],
            latitudes: None,
            longitude: None,
        }
    );
    assert!(primitive.source_settings.is_empty());
    // The support turns y to -z and z to y, and starts at (1, 2, 3) mm.
    let placement = primitive.placement.as_ref().unwrap();
    assert_eq!(names(reference(&placement.inputs[0])), [255]);
    let frame = placement.resolved.as_ref().unwrap();
    let origin = frame.origin.get();
    for (actual, expected) in [origin.x, origin.y, origin.z]
        .into_iter()
        .zip([11.0, 32.0, -17.0])
    {
        assert!((actual - expected).abs() < 1.0e-9, "{origin:?}");
    }
    assert_eq!(Vector3::from(frame.z_axis), Vector3::new(0.0, 0.0, 1.0));
}

#[test]
fn a_torus_states_the_centre_circle_of_its_position() {
    for (position, major, circle) in [
        (DesignTorusPosition::Outside, 50.0, "outside"),
        (DesignTorusPosition::Inside, 30.0, "inside"),
    ] {
        let stated = stated_torus(torus(position), vec![placement()]);
        assert!(stated.complete());
        let primitive = primitive(&stated);
        assert!(matches!(
            &primitive.shape,
            PrimitiveShape::Torus { radii, .. } if *radii == [diameter(major), diameter(10.0)]
        ));
        assert!(matches!(
            primitive.source_settings.values().next(),
            Some(NativeOption::Text(Dimension::Literal(text))) if text.as_str() == circle
        ));
        assert!(stated
            .marks
            .iter()
            .any(|mark| mark.field == "value.shape.value.radii.0"));
    }

    // The tube fills the measured circle: no centre circle remains.
    let mut stored = torus(DesignTorusPosition::Inside);
    stored.minor_diameter = stored.major_diameter;
    let stated = stated_torus(stored, vec![placement()]);
    assert!(stated.lost("the diameter"));
    assert!(stated.marks.is_empty());
    assert!(matches!(
        &primitive(&stated).shape,
        PrimitiveShape::Torus {
            radii: [None, Some(_)],
            ..
        }
    ));
}

#[test]
fn an_assumed_torus_reading_names_its_loss() {
    let codes = [
        F3dLossCode::TorusPlacementFrameAssumed,
        F3dLossCode::TorusPlacementFlagsAssumed,
        F3dLossCode::TorusLocalFrameAssumed,
        F3dLossCode::TorusPositionAssumed,
    ];
    let mut flagged = placement();
    flagged.fields.inferred_x_axis.value = 1;
    let mut marked = torus(DesignTorusPosition::OnCenter);
    marked.local_frame_assumed = true;
    let settled = torus(DesignTorusPosition::OnCenter);
    for (stored, placements, expected) in [
        (settled.clone(), vec![], codes[0]),
        (settled, vec![flagged], codes[1]),
        (marked, vec![placement()], codes[2]),
        (
            torus(DesignTorusPosition::Unknown(3)),
            vec![placement()],
            codes[3],
        ),
    ] {
        let stated = stated_torus(stored, placements);
        assert!(stated.complete());
        for code in codes {
            assert_eq!(stated.noted(code), code == expected, "{code:?}");
        }
        assert!(matches!(
            &primitive(&stated).shape,
            PrimitiveShape::Torus { radii, .. } if *radii == [diameter(40.0), diameter(10.0)]
        ));
        if expected == F3dLossCode::TorusPlacementFrameAssumed {
            assert_eq!(origin(&stated), Some(Point3::new(10.0, 20.0, 30.0)));
        }
        if expected == F3dLossCode::TorusPositionAssumed {
            assert!(matches!(
                primitive(&stated).native_options.values().next(),
                Some(NativeOption::Integer(Dimension::Literal(3)))
            ));
        }
    }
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

/// A 2 by 3 by 4 box offset by `offset_x` along the x axis of a stored frame
/// that lies in the support frame of `placement`, whose record is 255.
fn supported_box(offset_x: f64, placement: Option<DesignPlacementConstruction>) -> Stated {
    let mut stored: DesignBoxPrimitive = json::from_value(cadmpeg_core::json!({
        "length":2.0,"length_record_index":61,"length_offset":0,
        "width":3.0,"width_record_index":62,"width_offset":0,
        "height":4.0,"height_record_index":63,"height_offset":0,
        "offset_x":offset_x,"offset_x_record_index":64,"offset_x_offset":0,
        "offset_y":0.0,"offset_y_record_index":65,"offset_y_offset":0,
        "operation":"new_body","operation_offset":0
    }))
    .unwrap();
    stored.transform = Some(SketchPlacementMatrix::IDENTITY);
    let mut scope = scope(DesignFeatureKind::BoxPrimitive);
    if let DesignScopePayloadMut::BoxPrimitive(slot) = scope.payload_mut() {
        *slot = Some(stored);
    }
    let mut document = Document::new([referring(scope, &[255, 61, 62, 63, 64, 65])]);
    document
        .records
        .design_placement_constructions
        .extend(placement);
    document.stated()
}

#[test]
fn each_assumption_on_the_frame_of_a_box_is_a_loss() {
    use crate::test_support::placement_construction::placement;
    let offset = F3dLossCode::FeatureBoxOffsetFrameAssumed;
    let support = F3dLossCode::FeatureBoxSupportFrameAssumed;
    let flags = F3dLossCode::FeatureBoxSupportFlagsAssumed;
    let mut inferred = placement();
    inferred.fields.inferred_x_axis.value = 1;
    let at = |x, y, z| Point3::new(x, y, z);
    for (offset_x, record, expected, corner) in [
        (0.0, Some(placement()), &[][..], at(1.0, 2.0, 3.0)),
        (1.0, Some(placement()), &[offset][..], at(11.0, 2.0, 3.0)),
        (0.0, Some(inferred), &[flags][..], at(1.0, 2.0, 3.0)),
        (0.0, None, &[support][..], at(0.0, 0.0, 0.0)),
    ] {
        let stated = supported_box(offset_x, record);
        for code in [offset, support, flags] {
            assert_eq!(stated.noted(code), expected.contains(&code), "{code:?}");
        }
        if !expected.contains(&offset) {
            for code in expected {
                assert!(noted_with(&stated, *code, "(DR-123)"));
            }
        }
        let found = origin(&stated).unwrap();
        for (found, expected) in [
            (found.x, corner.x),
            (found.y, corner.y),
            (found.z, corner.z),
        ] {
            assert!((found - expected).abs() < 1e-9, "{found} at {corner:?}");
        }
        assert_eq!(
            primitive(&stated).shape,
            PrimitiveShape::Box {
                size: [length(20.0), length(30.0), length(40.0)],
            }
        );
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

#[test]
fn a_placed_primitive_whose_frame_is_left_handed_loses_its_frame() {
    let mirrored = [
        [-1.0, 0.0, 0.0, 1.0],
        [0.0, 1.0, 0.0, 2.0],
        [0.0, 0.0, 1.0, 3.0],
        [0.0, 0.0, 0.0, 1.0],
    ]
    .try_into()
    .unwrap();
    for (transform, lost) in [(matrix(), false), (mirrored, true)] {
        let construction = DesignCylinderConstruction {
            placement_record_index: 44,
            bodies: Some(DesignCylinderBodies::default()),
            local_frame: None,
        };
        let stated = cylinder(2.0, Some(construction), Some(transform));
        assert_eq!(stated.lost("the placement frame"), lost);
        assert_eq!(origin(&stated).is_none(), lost);
        let placement = primitive(&stated).placement.as_ref().unwrap();
        assert_eq!(names(reference(&placement.inputs[0])), [44]);
    }
}
