// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeSet;

use crate::design::profiles::{SketchProfileBoundaryUse, SketchProfileRegion};
use crate::design::sketches::{SketchEntityUse, SketchGeometry};
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange;
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::scalar::{Angle, Length, PositiveAngle};
use cadmpeg_ir::units::FinitePoint3;

use super::*;
use crate::records::feature::extrude::DesignExtrudeOperation;
use crate::records::feature::path_features::DesignRevolveTravel;
use crate::records::topology::construction::DesignConstructionOperandRole;
use crate::records::topology::edge_identity::DesignEdgeOperand;
use crate::test_support::extrusion::{group, profile_group};

fn scope(operation: DesignExtrudeOperation, angle: PositiveAngle) -> DesignParameterScope {
    DesignParameterScope::empty(
        "f3d:Design/BulkStream.dat:scope#12",
        DesignScopePayload::Revolve(Some(DesignRevolveConstruction {
            operation,
            operation_offset: 0,
            travel: DesignRevolveTravel::Angle(angle),
            angle_record_index: 300,
            angle_offset: 0,
            second_side: None,
            opposite_angle: None,
            solid: Some(true),
            reversed: false,
        })),
        12,
    )
}

fn axis_value(y: f64) -> AxisValue {
    AxisValue {
        origin: FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).unwrap(),
        direction: UnitVector3::new(Vector3::new(0.0, y, 0.0)).unwrap(),
    }
}

/// The edge at 106, whose curve shows the sketch Y axis.
fn edge() -> DesignEdgeOperand {
    json::from_value(cadmpeg_core::json!({
        "id": "f3d:Design/BulkStream.dat:edge-operand#106",
        "scope_record_index": 12,
        "scope_reference_ordinal": 1,
        "record_index": 106,
        "byte_offset": 0,
        "class_tag": "376",
        "paired_byte_offset": 16,
        "paired_class_tag": "260",
        "recipe_record_index": 109,
        "recipe_record_byte_offset": 32,
        "recipe_id": "f3d:Design/BulkStream.dat:recipe#109",
        "recipe_prefix_offset": 43,
        "recipe_prefix_bytes": "",
        "recipe_references": [],
        "recipe_program_offset": 0,
        "recipe_program": [-1, -1, 2],
        "resolved_axis_origin": [0.0, 0.0, 0.0],
        "resolved_axis_direction": [0.0, 1.0, 0.0],
        "next_record_index": 110,
        "next_byte_offset": 160
    }))
    .unwrap()
}

/// The axis of a revolution with one profile group, oriented by a line at `u`
/// beside it.
fn oriented(scope: &DesignParameterScope, u: f64) -> Option<AxisValue> {
    oriented_by(scope, &[(line((u, 0.0), (u, 5.0)), None)])
}

fn line(start: (f64, f64), end: (f64, f64)) -> SketchGeometry {
    SketchGeometry::line(Point2::new(start.0, start.1), Point2::new(end.0, end.1)).unwrap()
}

/// The axis along the sketch Y axis of a revolution whose profile `curves`
/// bound: the given parts of them, or the whole curves where no part is given.
fn oriented_by(
    scope: &DesignParameterScope,
    curves: &[(SketchGeometry, Option<[f64; 2]>)],
) -> Option<AxisValue> {
    let axis = DesignConstructionOperandRole::Other(DesignOperandRole::ROLE_0X21);
    let groups = [profile_group(12, 100), group(12, 105, &[106], axis)];
    let edges = [edge()];
    let sources = Sources {
        groups: &groups,
        faces: &[],
        axes: AxisSources {
            edges: &edges,
            entities: &[],
            placements: &[],
            curves: &[],
            foot_origin: &BTreeSet::default(),
            types: &[],
        },
        body: (&[], &[]),
    };
    let mut revolutions = read(std::slice::from_ref(scope), &sources);
    let [revolution] = revolutions.as_mut_slice() else {
        panic!("expected one revolution")
    };
    assert_eq!(revolution.group, groups[0].id);
    assert_eq!(revolution.axis, Some(axis_value(1.0)));
    let id = SketchId::mint("f3d:model:sketch#1").unwrap();
    let entities: Vec<_> = (1..)
        .zip(curves)
        .map(|(index, (geometry, _))| {
            let entity = SketchEntityId::mint(format!("f3d:model:sketch-entity#{index}"));
            SketchEntity::new(entity.unwrap(), id.clone(), geometry.clone())
        })
        .collect();
    let whole = entities.iter().map(|entity| SketchEntityUse {
        entity: entity.id().clone(),
        reversed: false,
    });
    let parts = entities.iter().zip(curves).map(|(entity, (_, part))| {
        Some(SketchProfileBoundaryUse {
            entity: entity.id().clone(),
            parameter_range: DirectedParameterRange::new((*part)?).unwrap(),
            reversed: false,
        })
    });
    let sketch = Sketch {
        id: id.clone(),
        name: None,
        visible: None,
        frame: crate::design::sketches::SketchFrame::new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
        origin: None,
        profiles: vec![whole.collect()],
        native_ref: None,
    };
    revolution.profile = match parts.collect::<Option<Vec<_>>>() {
        Some(outer) => {
            let region = SketchProfileRegion::trimmed(outer, Vec::new()).unwrap();
            PlanarProfileRef::sketch_regions(id, vec![region]).ok()
        }
        None => Some(PlanarProfileRef::Sketch(id)),
    };
    orient(&mut revolutions, &[sketch], &entities, (1e-6, 1e-6));
    revolutions.pop()?.axis
}

/// f3d.md: the axis is the cross product of the direction from the axis to the
/// profile and the sketch normal.
#[test]
fn an_axis_is_directed_by_the_side_of_its_profile() {
    let quarter = PositiveAngle::new(std::f64::consts::FRAC_PI_2).unwrap();
    for operation in [
        DesignExtrudeOperation::NewBody,
        DesignExtrudeOperation::Join,
    ] {
        let scope = scope(operation, quarter);
        assert_eq!(oriented(&scope, -2.0), Some(axis_value(1.0)));
        assert_eq!(oriented(&scope, 2.0), Some(axis_value(-1.0)));
        assert_eq!(oriented(&scope, 0.0), None);
    }
}

/// f3d.md: the part of a curve that bounds the profile shows the side of the
/// axis. The center of a circle, the ends of an arc and an end of a line can
/// lie on the other side.
#[test]
fn a_trimmed_profile_is_on_the_side_of_its_own_parts() {
    use std::f64::consts::{FRAC_PI_2, PI, TAU};
    let quarter = scope(
        DesignExtrudeOperation::NewBody,
        PositiveAngle::new(FRAC_PI_2).unwrap(),
    );
    let (positive, negative) = (Some(axis_value(-1.0)), Some(axis_value(1.0)));
    let chord = |half: f64| (line((0.0, -half), (0.0, half)), Some([0.0, 1.0]));

    let circle =
        |u: f64| SketchGeometry::circle(Point2::new(u, 0.0), Length::new(5.0).unwrap()).unwrap();
    let meet = 0.2_f64.acos();
    let half = 5.0 * meet.sin();
    for (part, axis) in [([-meet, meet], &positive), ([meet, TAU - meet], &negative)] {
        let curves = [(circle(-1.0), Some(part)), chord(half)];
        assert_eq!(oriented_by(&quarter, &curves), *axis, "{part:?}");
    }

    let arc = |start: f64, end: f64| {
        let [start, end] = [start, end].map(|angle| Angle::new(angle).unwrap());
        SketchGeometry::arc(Point2::new(0.0, 0.0), Length::new(5.0).unwrap(), start, end).unwrap()
    };
    let wide = arc(-0.75 * PI, 0.75 * PI);
    let curves = [(wide, Some([-FRAC_PI_2, FRAC_PI_2])), chord(5.0)];
    assert_eq!(oriented_by(&quarter, &curves), positive);

    let triangle = [
        (line((-3.0, 0.0), (5.0, 0.0)), Some([0.375, 1.0])),
        (line((5.0, 0.0), (0.0, 5.0)), Some([0.0, 1.0])),
        (line((0.0, 5.0), (0.0, 0.0)), Some([0.0, 1.0])),
    ];
    assert_eq!(oriented_by(&quarter, &triangle), positive);

    // The whole circle and the whole arc of a profile that no curve cuts.
    assert_eq!(oriented_by(&quarter, &[(circle(-6.0), None)]), negative);
    let half_disc = [
        (arc(-FRAC_PI_2, FRAC_PI_2), None),
        (line((0.0, 5.0), (0.0, -5.0)), None),
    ];
    assert_eq!(oriented_by(&quarter, &half_disc), positive);
}

#[test]
fn a_full_turn_keeps_the_axis_of_its_record() {
    let scope = scope(DesignExtrudeOperation::NewBody, PositiveAngle::FULL_TURN);
    for u in [-2.0, 0.0, 2.0] {
        assert_eq!(oriented(&scope, u), Some(axis_value(1.0)));
    }
}
