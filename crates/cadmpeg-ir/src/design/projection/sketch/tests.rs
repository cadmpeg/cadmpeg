// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::serde_erase::json;
use serde_json::json;

use super::{dimension, planar_curve, Loci};
use crate::design::dimension::Dimension;
use crate::design::ops::sketch::{DistanceAxis, Operand, Planar, PlanarCurve, SketchRelation};
use crate::features::ParameterId;
use crate::sketches::{
    SketchConstraintDefinitionInput as Kind, SketchEntityId, SketchGeometry, SketchLocus,
};

fn geometry(value: serde_json::Value) -> SketchGeometry {
    json::from_value(value).expect("valid geometry")
}

#[test]
fn a_reference_line_states_its_unit_direction() {
    let curve = planar_curve(&geometry(json!({"kind": "reference_line",
        "origin": {"u": 1.0, "v": 2.0}, "direction": {"u": 3.0, "v": 4.0}})));
    let Some(PlanarCurve::InfiniteLine { through, direction }) = curve else {
        panic!("an infinite line: {curve:?}");
    };
    let through = through.get();
    assert_eq!([through.u, through.v], [1.0, 2.0]);
    let direction = direction.get();
    assert!((direction[0] - 0.6).abs() < 1e-12 && (direction[1] - 0.8).abs() < 1e-12);
}

#[test]
fn an_ellipse_states_its_major_direction_from_its_angle() {
    let curve = planar_curve(&geometry(json!({"kind": "ellipse",
        "center": {"u": 0.0, "v": 0.0}, "major_angle": std::f64::consts::FRAC_PI_2,
        "major_radius": 2.0, "minor_radius": 1.0})));
    let Some(PlanarCurve::Ellipse { major, radii, .. }) = curve else {
        panic!("an ellipse: {curve:?}");
    };
    let major = major.get();
    assert!(major[0].abs() < 1e-12 && (major[1] - 1.0).abs() < 1e-12);
    assert_eq!(radii.map(crate::scalar::PositiveLength::get), [2.0, 1.0]);
}

#[test]
fn a_hyperbola_states_its_major_direction_and_radii() {
    let curve = planar_curve(&geometry(json!({"kind": "hyperbola",
        "center": {"u": 1.0, "v": 0.0}, "major_angle": std::f64::consts::FRAC_PI_2,
        "major_radius": 3.0, "minor_radius": 2.0, "bounds": [-1.0, 1.0]})));
    let Some(PlanarCurve::Hyperbola {
        major,
        radii,
        range,
        ..
    }) = curve
    else {
        panic!("a hyperbola: {curve:?}");
    };
    let major = major.get();
    assert!(major[0].abs() < 1e-12 && (major[1] - 1.0).abs() < 1e-12);
    assert_eq!(radii.map(crate::scalar::PositiveLength::get), [3.0, 2.0]);
    assert!(range.is_some());
}

#[test]
fn a_parabola_states_its_axis_and_focal_length() {
    let curve = planar_curve(&geometry(json!({"kind": "parabola",
        "vertex": {"u": 0.0, "v": 0.0}, "axis_angle": std::f64::consts::PI,
        "focal_length": 0.5, "bounds": [-2.0, 2.0]})));
    let Some(PlanarCurve::Parabola { axis, focal, .. }) = curve else {
        panic!("a parabola: {curve:?}");
    };
    let axis = axis.get();
    assert!((axis[0] + 1.0).abs() < 1e-12 && axis[1].abs() < 1e-12);
    assert_eq!(focal.get(), 0.5);
}

#[test]
fn a_native_geometry_has_no_planar_curve() {
    assert_eq!(
        planar_curve(&geometry(
            json!({"kind": "native", "native_kind": "test:text"})
        )),
        None
    );
}

struct Points;

impl Loci for Points {
    fn operand(&self, locus: &SketchLocus) -> Option<Operand<Planar>> {
        match locus {
            SketchLocus::Entity(id) => Some(Operand::Entity(id.clone())),
            _ => None,
        }
    }

    fn position(&self, locus: &SketchLocus) -> Option<[f64; 2]> {
        match locus {
            SketchLocus::Entity(id) if id.as_str() == "test:model:sketch-entity#a" => {
                Some([20.0, 0.0])
            }
            SketchLocus::Entity(id) if id.as_str() == "test:model:sketch-entity#b" => {
                Some([5.0, 0.0])
            }
            _ => None,
        }
    }
}

fn kind(value: serde_json::Value) -> Kind {
    json::from_value(value).expect("valid relation")
}

#[test]
fn a_horizontal_distance_orders_its_points_by_their_u_coordinate() {
    let kind = kind(json!({"kind": "horizontal_distance",
        "first": {"kind": "entity", "value": "test:model:sketch-entity#a"},
        "second": {"kind": "entity", "value": "test:model:sketch-entity#b"},
        "parameter": "test:model:parameter#width"}));
    let width = ParameterId::mint("test:model:parameter#width").unwrap();
    let point = |id: &str| Operand::Entity(SketchEntityId::mint(id).unwrap());
    assert_eq!(
        dimension(&kind, &width, &Points),
        Some(SketchRelation::Distance {
            a: point("test:model:sketch-entity#b"),
            b: point("test:model:sketch-entity#a"),
            along: Some(DistanceAxis::Horizontal),
            doubled: None,
            value: Dimension::Parameter(width.clone()),
        })
    );
}
