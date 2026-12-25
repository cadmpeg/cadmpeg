// SPDX-License-Identifier: Apache-2.0

use cadmpeg_test_support::ids::mint;
use std::collections::{HashMap, HashSet};

use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ops::dressup::{FilletSet, FilletSize};
use cadmpeg_ir::design::ops::shared::Interpolation;
use cadmpeg_ir::design::parameter::DesignParameter;
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::NonNegativeLength;
use cadmpeg_ir::topology::{EdgeCarrier, ParameterInterval};
use serde_json::Value;

/// A fillet of the edge of the cube from (0, 0, 10) to (10, 0, 10), with a
/// radius at each fraction of `stations` and the curve `curve` of its edge.
fn fillet(stations: &[f64], curve: &Value) -> Feature {
    fillet_chain(stations, curve, &[[0.0, 10.0]])
}

/// A fillet of the parts of that edge from the first to the second x of each of
/// `parts`.
fn fillet_chain(stations: &[f64], curve: &Value, parts: &[[f64; 2]]) -> Feature {
    let points = stations
        .iter()
        .map(|fraction| {
            json!({"at": {"kind": "parameter", "value": {
                "along": {"kind": "chain"},
                "fraction": {"kind": "literal", "value": fraction}
            }}})
        })
        .collect::<Vec<_>>();
    let point = |x: f64| json!({"x": x, "y": 0.0, "z": 10.0});
    let picks = parts
        .iter()
        .map(|&[from, to]| {
            json!({
                "target": {"kind": "native", "value": {}},
                "native": {"codec": "sldprt", "value": {
                    "kind": "text", "value": format!("the edge from {from}")
                }},
                "witness": {"endpoints": [point(from), point(to)], "curves": [curve]}
            })
        })
        .collect::<Vec<_>>();
    let edges = json!({"at": {"kind": "input"}, "picks": {"kind": "named", "value": picks}});
    let operation: FeatureOperation = json::from_value(json!({"kind": "fillet", "value": {
        "sets": [{
            "kind": "edges",
            "edges": edges,
            "section": {"size": {"kind": "variable", "value": {"points": points}}},
            "hold": [null, null]
        }],
        "controls": {"corners": [], "limits": [], "transitions": []},
        "native_options": {},
        "source_settings": {}
    }}))
    .unwrap();
    Feature {
        unstated: None,
        id: mint::<FeatureId>("sldprt:model:feature#fillet"),
        name: None,
        suppressed: None,
        definition: FeatureDefinition {
            operation,
            assembly: None,
            refine: None,
            fuzzy_tolerance: None,
        },
        placement: None,
        component: None,
        driven_by: None,
        native_ref: None,
    }
}

fn line() -> Value {
    json!({
        "kind": "line",
        "origin": {"x": 0.0, "y": 0.0, "z": 10.0},
        "direction": {"x": 1.0, "y": 0.0, "z": 0.0}
    })
}

/// The cube, whose right face stands for the blend of the edge. The poles of
/// its rail on the front lie `front` below the edge, and those of its rail on
/// the top lie `top` behind it, evenly from x 0 to x `reach`.
fn blend(front: &[f64], top: &[f64], reach: f64) -> Topology {
    let mut geometry = cadmpeg_ir::examples::unit_cube().unwrap().geometry;
    let place = |plane, x, depth| match plane {
        "front" => Point3::new(x, 0.0, 10.0 - depth),
        _ => Point3::new(x, depth, 10.0),
    };
    for (plane, depths) in [("front", front), ("top", top)] {
        let steps = u32::try_from(depths.len() - 1).unwrap();
        let poles = depths
            .iter()
            .zip(0..=steps)
            .map(|(&depth, step)| place(plane, reach * f64::from(step) / f64::from(steps), depth))
            .collect::<Vec<_>>();
        let knots = [vec![0.0; poles.len()], vec![1.0; poles.len()]].concat();
        let nurbs = NurbsCurve::from_lanes(steps, knots, poles, None, false).unwrap();
        let [right, other] = ["right", plane].map(|name| {
            let edges = geometry.coedges.iter().filter(|coedge| {
                let owner = coedge.owner_loop.as_str();
                owner.rsplit('#').next() == Some(name)
            });
            edges.map(|coedge| &coedge.edge).collect::<HashSet<_>>()
        });
        let rail = right.intersection(&other).next().copied().cloned().unwrap();
        let mut edges = geometry.edges.iter_mut();
        let edge = edges.find(|edge| edge.id == rail).unwrap();
        let (EdgeCarrier::Bounded(id, _) | EdgeCarrier::Curve(id)) = &edge.carrier else {
            panic!("expected a curve")
        };
        let id = id.clone();
        let mut curves = geometry.curves.iter_mut();
        let curve = curves.find(|curve| curve.id == id).unwrap();
        curve.geometry = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs));
        edge.carrier = EdgeCarrier::Bounded(id, ParameterInterval::new([0.0, 1.0]).unwrap());
    }
    geometry
}

/// The law that `feature` states after the pass, where the feature at `maker`
/// made the right face of `geometry`, and the fields that the pass states.
fn law(
    feature: Feature,
    geometry: &Topology,
    maker: usize,
) -> (Option<Interpolation>, Vec<String>) {
    law_with(feature, &[], geometry, maker)
}

/// [`law`], where the feature binds its radii to `parameters`.
fn law_with(
    feature: Feature,
    parameters: &[DesignParameter],
    geometry: &Topology,
    maker: usize,
) -> (Option<Interpolation>, Vec<String>) {
    let mut features = vec![feature];
    let right = geometry
        .faces
        .iter()
        .find(|face| face.id.as_str().ends_with("#right"))
        .unwrap();
    let makers = HashMap::from([(&right.id, maker)]);
    let stated = super::apply(&mut features, parameters, &makers, geometry).unwrap();
    let FeatureOperation::Fillet(fillet) = &features[0].definition.operation else {
        panic!("expected a fillet")
    };
    let [FilletSet::Edges { section, .. }] = fillet.sets.as_slice() else {
        panic!("expected one set")
    };
    let Some(FilletSize::Variable(stations)) = &section.size else {
        panic!("expected stations")
    };
    let fields = stated.into_iter().map(|(_, field)| field.into());
    (stations.law.clone(), fields.collect())
}

const ENDS: [f64; 2] = [0.0, 1.0];

#[test]
fn straight_rails_that_open_along_the_edge_state_a_linear_radius() {
    let field = "definition.operation.value.sets.0.section.size.value.law";
    let linear = (Some(Interpolation::Linear), vec![field.to_owned()]);
    for depths in [&[3.0, 1.0][..], &[1.0, 3.0], &[1.0, 2.0, 3.0, 4.0]] {
        let geometry = blend(depths, depths, 10.0);
        assert_eq!(law(fillet(&ENDS, &line()), &geometry, 0), linear);
    }
}

#[test]
fn rails_that_are_level_at_both_ends_state_a_smooth_radius() {
    let field = "definition.operation.value.sets.0.section.size.value.law";
    let depths = [3.0, 3.0, 1.0, 1.0];
    let geometry = blend(&depths, &depths, 10.0);
    assert_eq!(
        law(fillet(&ENDS, &line()), &geometry, 0),
        (Some(Interpolation::Smooth), vec![field.to_owned()])
    );
}

#[test]
fn a_chain_states_a_linear_radius_only_where_its_edges_follow_each_other() {
    let geometry = blend(&[3.0, 1.0], &[3.0, 1.0], 10.0);
    let stated = |parts: &[[f64; 2]]| law(fillet_chain(&ENDS, &line(), parts), &geometry, 0).0;
    let linear = Some(Interpolation::Linear);
    assert_eq!(stated(&[[0.0, 4.0], [4.0, 10.0]]), linear);
    assert_eq!(stated(&[[0.0, 4.0], [10.0, 4.0]]), linear);
    assert_eq!(stated(&[[0.0, 4.0], [5.0, 10.0]]), None);
    // A radius that is smooth over the chain is not smooth over each edge.
    let smooth = [3.0, 3.0, 1.0, 1.0];
    let geometry = blend(&smooth, &smooth, 10.0);
    let feature = fillet_chain(&ENDS, &line(), &[[0.0, 4.0], [4.0, 10.0]]);
    assert_eq!(law(feature, &geometry, 0).0, None);
}

#[test]
fn a_closed_edge_states_no_law() {
    let geometry = blend(&[3.0, 1.0], &[3.0, 1.0], 10.0);
    let circle = json!({
        "kind": "circle",
        "center": {"x": 5.0, "y": 0.0, "z": 10.0},
        "axis": {"x": 0.0, "y": 1.0, "z": 0.0},
        "ref_direction": {"x": 1.0, "y": 0.0, "z": 0.0},
        "radius": 5.0
    });
    let feature = fillet_chain(&ENDS, &circle, &[[0.0, 0.0]]);
    assert_eq!(law(feature, &geometry, 0), (None, Vec::new()));
}

#[test]
fn rails_that_do_not_prove_a_radius_state_no_law() {
    let none = (None, Vec::new());
    for (front, top, reach) in [
        // A radius that is level at the end only.
        (&[3.0, 1.0, 1.0][..], &[3.0, 1.0, 1.0][..], 10.0),
        // One rail bends.
        (&[3.0, 2.0, 1.0], &[3.0, 2.5, 1.0], 10.0),
        // The rails open unlike each other.
        (&[3.0, 1.0], &[1.0, 3.0], 10.0),
        // One radius along the edge fits every law.
        (&[2.0, 2.0], &[2.0, 2.0], 10.0),
        // The rails stop short of the end of the edge.
        (&[3.0, 1.0], &[3.0, 1.0], 9.0),
    ] {
        let geometry = blend(front, top, reach);
        assert_eq!(law(fillet(&ENDS, &line()), &geometry, 0), none);
    }
}

#[test]
fn a_fillet_without_its_own_blend_on_its_edge_states_no_law() {
    let none = (None, Vec::new());
    let geometry = blend(&[3.0, 1.0], &[3.0, 1.0], 10.0);
    // Another feature made the face.
    assert_eq!(law(fillet(&ENDS, &line()), &geometry, 1), none);
    assert_eq!(law(fillet(&[0.0, 0.5, 1.0], &line()), &geometry, 0), none);
    let circle = json!({
        "kind": "circle",
        "center": {"x": 5.0, "y": 0.0, "z": 10.0},
        "axis": {"x": 0.0, "y": 1.0, "z": 0.0},
        "ref_direction": {"x": 1.0, "y": 0.0, "z": 0.0},
        "radius": 5.0
    });
    assert_eq!(law(fillet(&ENDS, &circle), &geometry, 0), none);
}

/// `feature` with the values `radii` at its two stations.
fn with_radii(mut feature: Feature, radii: [Dimension<NonNegativeLength>; 2]) -> Feature {
    let FeatureOperation::Fillet(fillet) = &mut feature.definition.operation else {
        panic!("expected a fillet")
    };
    let [FilletSet::Edges { section, .. }] = fillet.sets.as_mut_slice() else {
        panic!("expected one set")
    };
    let Some(FilletSize::Variable(stations)) = &mut section.size else {
        panic!("expected stations")
    };
    for (station, radius) in stations.points.iter_mut().zip(radii) {
        station.value = Some(radius);
    }
    feature
}

/// A length parameter of `value` millimetres.
fn length(ordinal: usize, value: f64) -> DesignParameter {
    json::from_value(json!({
        "id": format!("sldprt:model:parameter#900:7:{ordinal}"),
        "scope": "sldprt:model:product-definition#root",
        "name": "D7",
        "kind": {"kind": "quantity", "value": {"length": 1, "mass": 0, "angle": 0, "time": 0}},
        "definition": {"kind": "expression", "value": {"kind": "neutral",
            "value": {"text": "1", "refs": [], "measures": []}}},
        "value": {"kind": "number", "value": value},
        "native_options": {},
        "source_settings": {}
    }))
    .unwrap()
}

#[test]
fn a_blend_states_a_law_only_between_the_stored_radii() {
    // Between two perpendicular planes a rail lies one radius from the edge.
    let geometry = blend(&[3.0, 1.0], &[3.0, 1.0], 10.0);
    let linear = Some(Interpolation::Linear);
    for (radii, expected) in [
        ([3.0, 1.0], linear.clone()),
        // The chain runs against the stored direction of the edge.
        ([1.0, 3.0], linear),
        ([3.0, 2.0], None),
        ([3.0, 3.0], None),
    ] {
        let literal =
            radii.map(|radius| Dimension::Literal(NonNegativeLength::new(radius).unwrap()));
        let feature = with_radii(fillet(&ENDS, &line()), literal);
        assert_eq!(law(feature, &geometry, 0).0, expected, "{radii:?}");
        let parameters = [length(0, radii[0]), length(1, radii[1])];
        let bound = [0, 1].map(|at: usize| Dimension::Parameter(parameters[at].id.clone()));
        let feature = with_radii(fillet(&ENDS, &line()), bound);
        let stated = law_with(feature, &parameters, &geometry, 0).0;
        assert_eq!(stated, expected, "{radii:?}");
    }
}
