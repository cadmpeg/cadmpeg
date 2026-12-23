// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::records::sketch_geometry::{SketchCurveGeometry, SketchCurveIdentity};
use cadmpeg_ir::design::construction::{FrameValue, InputReference};
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::ops::sketch::{
    EntityDefinition, EntityForm, Planar, PlanarCurve, Sketch, SketchEntity, SketchPlane,
    SketchSolve,
};
use cadmpeg_ir::design::selection::{PickTarget, Picks};
use cadmpeg_ir::geometry::InlineSurface;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::units::{FinitePoint2, FinitePoint3, UnitVector3};

const OWNER: u32 = 471;
const AXIS: u32 = 476;
const SKETCH_PLACE: u32 = 100;
const CURVE: u64 = 11;
/// The sketch origin and the start of the axis line, in millimetres.
const START: [f64; 3] = [10.0, 20.0, 30.0];

fn vector([x, y, z]: [f64; 3]) -> Vector3 {
    Vector3::new(x, y, z)
}

/// A compact angle plane whose selection names the curve from `START` along
/// the x axis of a sketch with the axes `line` and `sketch_y`. The solved
/// frame has the unit normal `normal` and holds the point `at` (millimetres).
fn compact_plane(
    line: [f64; 3],
    sketch_y: [f64; 3],
    angle: f64,
    (normal, at): ([f64; 3], [f64; 3]),
    curve: EntityDefinition<Planar>,
    selected: u64,
) -> crate::design_v11::body::tests::Stated {
    use crate::design::decode::placement_construction::work_planes::bind;
    use crate::design_v11::parameters::OwnerPlace;
    use crate::records::entity_header::{BaseTypeGuid, SegmentType, SegmentTypeData};
    use crate::records::feature::path_features::pipe::{PERSISTENT_GUID, SELECTION_BASE};
    use crate::records::feature::scope::{DesignWorkPlaneInput, DesignWorkPlaneSketchCurveInput};
    use crate::records::placement_construction::PlacementReference;
    use crate::records::sketch_placement::{
        DesignSketchFrame, DesignSketchFrameForm, DesignSketchPlacement,
    };
    use cadmpeg_ir::design::parameter::ParameterValue;

    let mut placement = crate::test_support::work_plane::placements().remove(0);
    let fields = &mut placement.fields;
    fields.ref_type.value = 3;
    fields.values.count.value = 1;
    let mut owner = vec![1];
    owner.extend_from_slice(&u64::from(OWNER).to_le_bytes());
    owner.extend_from_slice(&[0, 0]);
    fields.values.members = vec![PlacementReference::new(0, owner).unwrap()];
    fields.extra_offset = None;
    fields.plane_references.count.value = 0;
    fields.edge_references.as_mut().unwrap().count.value = 0;
    let y = vector(normal).cross(vector(line));
    fields.matrix.as_mut().unwrap().value = [
        [line[0], y.x, normal[0], at[0] / 10.0],
        [line[1], y.y, normal[1], at[1] / 10.0],
        [line[2], y.z, normal[2], at[2] / 10.0],
        [0.0, 0.0, 0.0, 1.0],
    ]
    .try_into()
    .unwrap();
    let mut scope = crate::test_support::work_plane::scope_referencing(&[
        u64::from(OWNER),
        u64::from(AXIS),
        placement.record_index,
    ]);
    assert!(bind(
        std::slice::from_mut(&mut scope),
        std::slice::from_ref(&placement)
    )
    .is_empty());
    scope.work_plane_frame_mut().unwrap().input_selections =
        Some(vec![DesignWorkPlaneInput::SketchCurve(
            DesignWorkPlaneSketchCurveInput {
                record_index: AXIS,
                sketch_placement_record: u64::from(SKETCH_PLACE),
                curve_identity: selected,
                sketch_placement_offset: 29,
            },
        )]);
    let list = (
        crate::ids::native_stream(&scope.id).unwrap().to_owned(),
        scope.record_index,
    );
    let sketch_owner = crate::record_ids::neutral_feature_id(&scope);
    let mut document = Document::new([scope]);
    document
        .records
        .design_placement_constructions
        .push(placement);
    document.records.design_types.push(
        SegmentType::try_new(
            "f3d:Design/MetaStream.dat:design-type#0".to_string(),
            SegmentTypeData {
                byte_offset: 0,
                type_guid: PERSISTENT_GUID.to_owned().try_into().unwrap(),
                type_guid_offset: 0,
                base_type_guid: BaseTypeGuid::Guid {
                    value: SELECTION_BASE.to_owned().try_into().unwrap(),
                    offset: 0,
                },
                version: 1,
                version_offset: 0,
                module: "Fusion".into(),
                entities: crate::records::identity::ReferenceRun::unlocated(vec![u64::from(AXIS)]),
            },
        )
        .unwrap(),
    );
    let sketch_placement = DesignSketchPlacement {
        id: "f3d:Design/BulkStream.dat:design-sketch-placement#100".to_owned(),
        scope_record_index: None,
        entity_id: format!("Sketch_{SKETCH_PLACE}").try_into().unwrap(),
        display_name: None,
        visibility: None,
        class_tag: "400".to_owned().try_into().unwrap(),
        record_index: SKETCH_PLACE,
        paired_class_tag: "400".to_owned().try_into().unwrap(),
        frame: DesignSketchFrame::new(0, DesignSketchFrameForm::ScopeCompact).unwrap(),
    };
    let sketch = crate::record_ids::neutral_sketch_id(&sketch_placement);
    document
        .records
        .design_sketch_placements
        .push(sketch_placement);
    document.sketches.records.push(Sketch {
        id: sketch.clone(),
        owner: sketch_owner,
        name: None,
        plane: SketchPlane::Placed(Box::new(cadmpeg_ir::design::construction::Construction {
            inputs: Vec::new(),
            after: Vec::new(),
            solution: None,
            mode: None,
            resolved: Some(FrameValue {
                origin: FinitePoint3::new(Point3::new(START[0], START[1], START[2])).unwrap(),
                x_axis: UnitVector3::normalized(vector(line)).unwrap(),
                y_axis: UnitVector3::normalized(vector(sketch_y)).unwrap(),
                z_axis: UnitVector3::normalized(vector(line).cross(vector(sketch_y))).unwrap(),
            }),
            resolved_in: BTreeMap::default(),
        })),
        origin: None,
        solve: SketchSolve {
            state: None,
            status: cadmpeg_ir::design::evaluation::EvaluationStatus::Current,
        },
        loops: Vec::new(),
        native_options: BTreeMap::default(),
        source_settings: BTreeMap::default(),
        native_ref: None,
    });
    let native_curve = "f3d:Design/BulkStream.dat:sketch-curve-identity#1".to_owned();
    document
        .records
        .sketch_curve_identities
        .push(SketchCurveIdentity {
            id: native_curve.clone(),
            record_index: 1,
            owner_reference: Some(SKETCH_PLACE),
            geometry_group: None,
            class_tag: "289".to_owned().try_into().unwrap(),
            byte_offset: 1,
            geometry_offset: 0,
            entity_genesis: None,
            primary_id: std::num::NonZeroU64::new(CURVE).unwrap(),
            secondary_id: 0,
            geometry: Some(SketchCurveGeometry::Line {
                start: FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).unwrap(),
                end: FinitePoint3::new(Point3::new(50.0, 0.0, 0.0)).unwrap(),
                direction: UnitVector3::X_AXIS,
                normal: UnitVector3::Z_AXIS,
            }),
            planar_z_noise: None,
            tail_marker: Some(0),
            construction: Some(false),
            fixed: Some(false),
        });
    document.sketches.entities.push(SketchEntity {
        id: SketchEntityId::mint("f3d:model:sketch-entity#11".to_owned()).unwrap(),
        sketch,
        definition: curve,
        roles: Vec::new(),
        construction: Some(false),
        centerline: None,
        native: None,
        native_options: BTreeMap::default(),
        source_settings: BTreeMap::default(),
        native_ref: cadmpeg_ir::native::native_record_id(native_curve),
    });
    document = document.parameter(
        "RotateAngle",
        cadmpeg_ir::design::units::ValueKind::Quantity(cadmpeg_ir::design::units::Quantity::ANGLE),
        ParameterValue::Number(FiniteReal::new(angle).unwrap()),
    );
    let native = format!("f3d:Design/BulkStream.dat:design-parameter#{OWNER}");
    document.parameters[0].native_ref = cadmpeg_ir::native::native_record_id(native.clone());
    document.places.insert(
        native,
        OwnerPlace {
            list,
            ordinal: 0,
            owner_index: OWNER,
            evaluated: FiniteReal::new(angle).unwrap(),
        },
    );
    document.stated()
}

/// The axis pick, the witness plane of the angle parent, and the unchecked
/// note of a stated compact angle plane.
fn read_back(
    stated: crate::design_v11::body::tests::Stated,
) -> (PickTarget, Option<(Point3, Vector3)>, Option<String>) {
    let unchecked = stated
        .losses
        .iter()
        .find(|loss| loss.code == F3dLossCode::WorkPlaneInputRolesUnchecked.kind())
        .map(|loss| loss.message.clone());
    let FeatureOperation::Datum(datum) = stated.operation else {
        panic!("expected a datum")
    };
    let DatumElement::Plane(plane) = datum.element else {
        panic!("expected a plane")
    };
    let [axis, parent] = plane.inputs.as_slice() else {
        panic!("one axis and one angle input")
    };
    assert_eq!(axis.role.as_ref().unwrap().relation, Relation::Coincident);
    assert_eq!(parent.role.as_ref().unwrap().relation, Relation::Angle);
    assert!(matches!(
        parent.value,
        Some(ScalarDimension::Angle(Dimension::Parameter(_)))
    ));
    let one = |input: &ConstructionInput| {
        let Some(InputReference::Picks(selection)) = &input.reference else {
            panic!("expected picks")
        };
        match &selection.picks {
            Picks::Named(members) => {
                let [pick] = members.as_slice() else {
                    panic!("one pick")
                };
                Some(pick.clone())
            }
            _ => None,
        }
    };
    let witness = one(parent).map(|pick| {
        assert_eq!(pick.target, PickTarget::Native { within: None });
        let Some(InlineSurface::Plane(surface)) = pick.witness.and_then(|witness| witness.surface)
        else {
            panic!("a witness plane")
        };
        (
            surface.origin().get(),
            Vector3::from(*surface.frame().axis()),
        )
    });
    (one(axis).unwrap().target, witness, unchecked)
}

fn line() -> EntityDefinition<Planar> {
    EntityDefinition::Free(PlanarCurve::Line {
        start: FinitePoint2::new(Point2::new(0.0, 0.0)).unwrap(),
        end: FinitePoint2::new(Point2::new(50.0, 0.0)).unwrap(),
    })
}

#[test]
fn a_compact_angle_plane_turns_the_reference_normal_of_its_sketch_line() {
    const EPS: f64 = 1e-9;
    let half = 0.5_f64.sqrt();
    let (sin60, cos60) = (0.75_f64.sqrt(), 0.5);
    for (label, along, sketch_y, degrees, normal, reference) in [
        (
            "x axis, from +z",
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            -60.0_f64,
            [0.0, sin60, cos60],
            [0.0, 0.0, 1.0],
        ),
        (
            "y axis of a sketch normal to x, from +z",
            [0.0, -1.0, 0.0],
            [0.0, 0.0, -1.0],
            0.0,
            [0.0, 0.0, 1.0],
            [0.0, 0.0, 1.0],
        ),
        (
            "z axis, from +y",
            [0.0, 0.0, 1.0],
            [0.0, -1.0, 0.0],
            30.0,
            [-cos60, sin60, 0.0],
            [0.0, 1.0, 0.0],
        ),
        (
            "skew axis, from +z without its part along the axis",
            [half, 0.0, half],
            [half, 0.0, -half],
            0.0,
            [-half, 0.0, half],
            [-half, 0.0, half],
        ),
    ] {
        let at = [
            START[0] + 20.0 * along[0],
            START[1] + 20.0 * along[1],
            START[2] + 20.0 * along[2],
        ];
        let (axis, parent, unchecked) = read_back(compact_plane(
            along,
            sketch_y,
            degrees.to_radians(),
            (normal, at),
            line(),
            CURVE,
        ));
        assert!(matches!(axis, PickTarget::SketchEntity(_)), "{label}");
        assert!(unchecked.is_none(), "{label}: {unchecked:?}");
        let (origin, measured) = parent.expect(label);
        assert!(
            (measured - vector(reference)).norm() < EPS,
            "{label}: {measured:?}"
        );
        assert_eq!(origin, Point3::new(START[0], START[1], START[2]), "{label}");
    }
}

#[test]
fn a_compact_angle_plane_that_does_not_follow_its_line_keeps_its_parent_unread() {
    const X: [f64; 3] = [1.0, 0.0, 0.0];
    const Y: [f64; 3] = [0.0, 1.0, 0.0];
    let (sin60, cos60) = (0.75_f64.sqrt(), 0.5);
    for (label, normal, at) in [
        ("turned the other way", [0.0, -sin60, cos60], START),
        ("reversed normal", [0.0, -sin60, -cos60], START),
        (
            "beside the line",
            [0.0, sin60, cos60],
            [START[0], START[1] + sin60, START[2] + cos60],
        ),
        ("another angle", [0.0, 0.0, 1.0], START),
    ] {
        let (axis, parent, unchecked) = read_back(compact_plane(
            X,
            Y,
            (-60.0_f64).to_radians(),
            (normal, at),
            line(),
            CURVE,
        ));
        assert!(matches!(axis, PickTarget::SketchEntity(_)), "{label}");
        assert!(parent.is_none(), "{label}");
        let note = unchecked.expect(label);
        assert!(note.contains("the sketch line taken as the axis"), "{note}");
    }
}

#[test]
fn a_compact_angle_plane_without_a_sketch_line_is_not_checked() {
    let point = EntityDefinition::Free(PlanarCurve::Point(
        FinitePoint2::new(Point2::new(0.0, 0.0)).unwrap(),
    ));
    let normal = [0.0, 0.0, 1.0];
    let unsolved = EntityDefinition::Defined {
        form: Box::new(EntityForm::Frame),
        solved: None,
    };
    for (label, curve, selected, named) in [
        ("a sketch point", point, CURVE, true),
        ("a curve without a solved value", unsolved, CURVE, true),
        ("an identity of no curve", line(), CURVE + 1, false),
    ] {
        let (axis, parent, unchecked) = read_back(compact_plane(
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            0.0,
            (normal, START),
            curve,
            selected,
        ));
        assert_eq!(
            matches!(axis, PickTarget::SketchEntity(_)),
            named,
            "{label}"
        );
        assert!(parent.is_none(), "{label}");
        let note = unchecked.expect(label);
        assert!(
            note.contains("not checked against the solved frame"),
            "{note}"
        );
    }
}

#[test]
fn a_line_in_another_direction_at_a_nonzero_angle_states_its_parent_with_an_assumption() {
    let half = 0.5_f64.sqrt();
    let (sin30, cos30) = (0.5, 0.75_f64.sqrt());
    for (along, sketch_y, normal, reference) in [
        (
            [half, 0.0, half],
            [half, 0.0, -half],
            [-half * cos30, -sin30, half * cos30],
            [-half, 0.0, half],
        ),
        (
            [-1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, sin30, cos30],
            [0.0, 0.0, 1.0],
        ),
    ] {
        let (axis, parent, unchecked) = read_back(compact_plane(
            along,
            sketch_y,
            30.0_f64.to_radians(),
            (normal, START),
            line(),
            CURVE,
        ));
        assert!(matches!(axis, PickTarget::SketchEntity(_)));
        let (_, measured) = parent.expect("a parent");
        assert!((measured - vector(reference)).norm() < 1e-9, "{measured:?}");
        let note = unchecked.expect("an assumed turn");
        assert!(note.contains("open item DR-12"), "{note}");
    }
}

#[test]
fn the_turn_is_specified_for_the_positive_axis_directions_and_the_zero_angle() {
    for axis in [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]] {
        let line = vector(axis);
        for (line, angle, specified) in [
            (line, 1.0, true),
            (line.scale(-1.0), 1.0, false),
            (line.scale(-1.0), 0.0, true),
        ] {
            assert_eq!(
                super::super::line_turn_specified(line, angle, 1e-3),
                specified,
                "{line:?} {angle}"
            );
        }
    }
}

#[test]
fn a_line_within_the_angular_tolerance_of_z_is_measured_from_y() {
    const SIN: f64 = 1e-3;
    for (sin, from_y) in [(0.5 * SIN, true), (2.0 * SIN, false)] {
        let line = Vector3::new(sin, 0.0, (1.0 - sin * sin).sqrt());
        let normal = super::super::line_reference_normal(line, SIN).unwrap();
        assert_eq!(normal.y.abs() > 0.5, from_y, "{sin}");
        assert!(normal.dot(line).abs() < 1e-9);
        assert_eq!(super::super::line_turn_specified(line, 1.0, SIN), from_y);
    }
}

#[test]
fn a_defined_line_is_read_from_its_solved_value() {
    let EntityDefinition::Free(solved) = line() else {
        unreachable!()
    };
    let defined = EntityDefinition::Defined {
        form: Box::new(EntityForm::Native(
            cadmpeg_core::text::NonBlankString::new("line").unwrap(),
        )),
        solved: Some(solved),
    };
    let (_, parent, unchecked) = read_back(compact_plane(
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        0.0,
        ([0.0, 0.0, 1.0], START),
        defined,
        CURVE,
    ));
    assert!(parent.is_some());
    assert!(unchecked.is_none(), "{unchecked:?}");
}

#[test]
fn the_plane_that_the_angle_is_measured_from_is_marked_inferred() {
    let witness = "value.element.value.inputs.1.reference.value.picks.value.0.witness";
    for (normal, marked) in [([0.0, 0.0, 1.0], true), ([0.0, 1.0, 0.0], false)] {
        let stated = compact_plane(
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            0.0,
            (normal, START),
            line(),
            CURVE,
        );
        assert_eq!(
            stated.marks.iter().any(|mark| mark.field.ends_with(witness)
                && mark.exactness == cadmpeg_ir::Exactness::Inferred),
            marked
        );
    }
}
