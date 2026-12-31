// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::shared::RadialDimension;
use cadmpeg_ir::design::ops::swept::{Primitive, PrimitiveShape};
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::PositiveLength;

use crate::design_v11::body::tests::{
    group, names, noted_with, reference, referring, scope, Document, Stated,
};
use crate::loss::F3dLossCode;
use crate::test_support::placement_construction::placement;
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;
use cadmpeg_f3d_native::records::feature::primitives::{
    DesignBoxPrimitive, DesignCylinderBodies, DesignCylinderConstruction, DesignCylinderPrimitive,
    DesignTorusPosition, DesignTorusPrimitive,
};
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignScopePayloadMut};
use cadmpeg_f3d_native::records::identity::Located;
use cadmpeg_f3d_native::records::placement_construction::DesignPlacementConstruction;
use cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix;
use cadmpeg_f3d_native::records::topology::extrude_selection::DesignOperandRole;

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
            support_selection: None,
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
    stored.transform = Some(Located {
        value: matrix(),
        offset: 72,
    });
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
                    cadmpeg_f3d_native::records::identity::ReferenceRun::unlocated(members.clone());
                draft.layout_fixture_frame();
            })
            .unwrap();
        let stated = Document::new([box_scope]).stated();
        let placement = primitive(&stated).placement.as_ref().unwrap();
        assert_eq!(names(reference(&placement.inputs[0])), [11], "{members:?}");
    }
}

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
    stored.transform = Some(Located {
        value: SketchPlacementMatrix::IDENTITY,
        offset: 72,
    });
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
                assert!(noted_with(&stated, *code, "record 255 "));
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

#[test]
fn a_torus_beside_its_measured_circle_charges_the_parameter_of_that_circle() {
    use crate::design_v11::body::tests::place_last_parameter;
    use cadmpeg_ir::design::parameter::ParameterValue;
    use cadmpeg_ir::design::units::{Quantity, ValueKind};

    for (position, major, unbound) in [
        (DesignTorusPosition::OnCenter, 40.0, false),
        (DesignTorusPosition::Outside, 50.0, true),
        (DesignTorusPosition::Inside, 30.0, true),
    ] {
        let mut scope = scope(DesignFeatureKind::TorusPrimitive);
        if let DesignScopePayloadMut::TorusPrimitive(slot) = scope.payload_mut() {
            *slot = Some(torus(position));
        }
        let mut document = Document::new([scope]).parameter(
            "MajorDiameter",
            ValueKind::Quantity(Quantity::LENGTH),
            ParameterValue::Number(crate::test_support::real(40.0)),
        );
        document.records.design_placement_constructions = vec![placement()];
        let id = document.parameters[0].id.clone();
        let stated = place_last_parameter(document, 41, 4.0).stated();
        assert_eq!(
            stated
                .losses
                .iter()
                .filter(|loss| { loss.code == F3dLossCode::FeatureParameterValueUnbound.kind() })
                .count(),
            usize::from(unbound)
        );
        let expected = if unbound {
            diameter(major)
        } else {
            Some(RadialDimension::Diameter(Dimension::Parameter(id)))
        };
        let PrimitiveShape::Torus { radii, .. } = &primitive(&stated).shape else {
            panic!("expected a torus")
        };
        assert_eq!(radii, &[expected, diameter(10.0)]);
    }
}

mod support;
