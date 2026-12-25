// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeSet;

use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
use cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::{Angle, Length, PositiveAngle, PositiveLength};
use cadmpeg_ir::units::{FinitePoint2, FinitePoint3, UnitVector2};

use super::*;
use crate::design::profiles::{SketchProfileBoundaryUse, SketchProfileRegion};
use crate::design::sketches::{Sketch, SketchGeometry};
use crate::records::feature::extrude::DesignExtrudeOperation;
use crate::records::feature::path_features::DesignRevolveTravel;
use crate::records::identity::{DesignSecondaryIdentity, Located};
use crate::records::sketch_geometry::SketchCurveIdentity;
use crate::records::topology::construction::DesignConstructionOperandRole;
use crate::records::topology::edge_identity::DesignEdgeOperand;
use crate::records::topology::entity_selection::{
    DesignEntitySelectionOperand, DesignEntitySelectionOperandDraft, SelectionSerializationForm,
};
use crate::records::topology::sketch_profile::DesignSketchProfileOperand;
use crate::test_support::extrusion::{group, profile_group};
use crate::test_support::region_selection::{fixture_with_pieces, line, sketch_placement};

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

/// The sketch records that direct an axis.
struct Drawn {
    sketch: Sketch,
    entities: Vec<SketchEntity>,
    curves: Vec<SketchCurveIdentity>,
    /// The boundary that the profile selection stores.
    operand: Option<DesignSketchProfileOperand>,
}

/// The axis along +y of a revolution of `profile`, after its direction is
/// read, and what an assumed direction follows.
fn directed(
    scope: &DesignParameterScope,
    drawn: Drawn,
    profile: Option<PlanarProfileRef>,
) -> (Option<AxisValue>, Option<DesignAxisSense>) {
    directed_by(scope, drawn, profile, &[])
}

/// As `directed`, where the profile group holds the entity selections `picked`.
fn directed_by(
    scope: &DesignParameterScope,
    drawn: Drawn,
    profile: Option<PlanarProfileRef>,
    picked: &[DesignEntitySelectionOperand],
) -> (Option<AxisValue>, Option<DesignAxisSense>) {
    let axis = DesignConstructionOperandRole::Other(DesignOperandRole::ROLE_0X21);
    let mut groups = [profile_group(12, 100), group(12, 105, &[106], axis)];
    groups[0].sketch_profile = drawn.operand;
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
    revolution.profile = profile;
    let resolution = SketchProfileResolution {
        profile_curves: &[],
        entities: &[],
        entity_selection_operands: picked,
        placements: &[sketch_placement()],
        curve_identities: &drawn.curves,
        sketches: &[drawn.sketch],
        sketch_entities: &drawn.entities,
        spatial_sketches: &[],
        spatial_sketch_entities: &[],
        linear_tolerance: 1e-6,
        angular_tolerance: 1e-6,
    };
    orient(&mut revolutions, &groups, &resolution);
    let [revolution] = revolutions.as_slice() else {
        panic!("expected one revolution")
    };
    (revolution.axis.clone(), revolution.axis_sense)
}

/// A sketch with one upright line at each of `places`, whose profile selection
/// names the lines `named`, counted from one.
fn drawn(places: &[f64], named: &[u32]) -> Drawn {
    let lines = places.iter().map(|u| line((*u, 0.0), (*u, 5.0))).collect();
    let members: Vec<_> = named.iter().map(|name| (*name, false, [1, 1])).collect();
    let (sketch, entities, curves, scope) = fixture_with_pieces(lines, &[&[0]], &members);
    Drawn {
        sketch,
        entities,
        curves,
        operand: scope.extrude_profile().cloned(),
    }
}

/// The axis of a revolution of a whole sketch with one line at `u`.
fn oriented(scope: &DesignParameterScope, u: f64) -> (Option<AxisValue>, Option<DesignAxisSense>) {
    let drawn = drawn(&[u], &[]);
    let whole = PlanarProfileRef::Sketch(drawn.sketch.id.clone());
    directed(scope, drawn, Some(whole))
}

/// The axis of a revolution whose profile `curves` bound: the given parts of
/// them, or the whole curves where no part is given.
fn oriented_by(
    scope: &DesignParameterScope,
    curves: &[(SketchGeometry, Option<[f64; 2]>)],
) -> Option<AxisValue> {
    let geometry = curves.iter().map(|(curve, _)| curve.clone()).collect();
    let order: Vec<_> = (0..curves.len()).collect();
    let (sketch, entities, identities, _) = fixture_with_pieces(geometry, &[&order], &[]);
    let parts = entities.iter().zip(curves).map(|(entity, (_, part))| {
        Some(SketchProfileBoundaryUse {
            entity: entity.id().clone(),
            parameter_range: DirectedParameterRange::new((*part)?).unwrap(),
            reversed: false,
        })
    });
    let id = sketch.id.clone();
    let profile = match parts.collect::<Option<Vec<_>>>() {
        Some(outer) => {
            let region = SketchProfileRegion::trimmed(outer, Vec::new()).unwrap();
            PlanarProfileRef::sketch_regions(id, vec![region]).ok()
        }
        None => Some(PlanarProfileRef::Sketch(id)),
    };
    let drawn = Drawn {
        sketch,
        entities,
        curves: identities,
        operand: None,
    };
    let (axis, assumed) = directed(scope, drawn, profile);
    assert_eq!(assumed, None);
    axis
}

fn quarter() -> DesignParameterScope {
    let angle = PositiveAngle::new(std::f64::consts::FRAC_PI_2).unwrap();
    scope(DesignExtrudeOperation::NewBody, angle)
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
        assert_eq!(oriented(&scope, -2.0), (Some(axis_value(1.0)), None));
        assert_eq!(oriented(&scope, 2.0), (Some(axis_value(-1.0)), None));
    }
}

/// f3d.md: where the profile shows no side of the axis, the direction follows
/// the named curves, then the curves of the sketch, then the selected line.
#[test]
fn an_axis_whose_profile_shows_no_side_has_an_assumed_direction() {
    let native = |drawn: &Drawn| {
        PlanarProfileRef::sketch_selection(drawn.sketch.id.clone(), vec!["group".to_owned()]).ok()
    };
    let cases: [(&[f64], &[u32], f64, DesignAxisSense); 6] = [
        (&[2.0, -2.0, -3.0], &[1], -1.0, DesignAxisSense::NamedCurves),
        (&[-2.0, 2.0, 3.0], &[1], 1.0, DesignAxisSense::NamedCurves),
        (&[2.0, 3.0, -2.0], &[], -1.0, DesignAxisSense::SketchCurves),
        (&[-2.0, -3.0, 2.0], &[9], 1.0, DesignAxisSense::SketchCurves),
        (&[2.0, -2.0], &[1, 2], 1.0, DesignAxisSense::SelectedLine),
        (&[0.0], &[1], 1.0, DesignAxisSense::SelectedLine),
    ];
    for (places, named, y, sense) in cases {
        let expected = (Some(axis_value(y)), Some(sense));
        let selection = drawn(places, named);
        let profile = native(&selection);
        assert_eq!(directed(&quarter(), selection, profile), expected);
        // The selection names its sketch where no profile is bound.
        assert_eq!(directed(&quarter(), drawn(places, named), None), expected);
    }
    let selected = (Some(axis_value(1.0)), Some(DesignAxisSense::SelectedLine));
    assert_eq!(oriented(&quarter(), 0.0), selected);
    let mut unnamed = drawn(&[2.0], &[]);
    unnamed.operand = None;
    assert_eq!(directed(&quarter(), unnamed, None), selected);
    let mut construction = drawn(&[2.0], &[]);
    construction.entities[0].construction = true;
    assert_eq!(directed(&quarter(), construction, None), selected);
}

/// The nested entity selection of the profile group that names the curve
/// `curve` of the Sketch `sketch`.
fn picked(sketch: u64, curve: u64) -> DesignEntitySelectionOperand {
    DesignEntitySelectionOperand::try_new(DesignEntitySelectionOperandDraft {
        id: format!("f3d:Design/BulkStream.dat:entity-selection#{curve}"),
        scope_record_index: 12,
        group_record_index: 100,
        group_member_ordinal: 0,
        record_index: 101,
        byte_offset: 0,
        class_tag: "277".to_owned().try_into().unwrap(),
        asset_id: "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d"
            .to_owned()
            .try_into()
            .unwrap(),
        asset_id_offset: 0,
        context_id: "1b2c3d4e-5f6a-4b7c-8d9e-0f1a2b3c4d5e"
            .to_owned()
            .try_into()
            .unwrap(),
        context_id_offset: 0,
        serialization_form: SelectionSerializationForm::Zero,
        identity_record_index: 104,
        identity_record_offset: 0,
        primary_identity: sketch,
        primary_identity_offset: 29,
        secondary: Some(DesignSecondaryIdentity {
            identity: Located {
                value: curve,
                offset: 37,
            },
            curve_identity: None,
        }),
        historical_edge_candidates: Vec::new(),
        historical_face_candidates: Vec::new(),
        resolved_edge_slot: None,
        next_record_index: 105,
        next_byte_offset: 45,
    })
    .unwrap()
}

/// f3d.md: the primary identity of a nested entity selection names the Sketch
/// and the secondary identity names one curve. A curve in two profile loops
/// leaves the profile unresolved, and the axis follows the named curve.
#[test]
fn an_entity_selection_of_a_curve_in_two_loops_directs_the_axis() {
    let shared = |places: &[f64]| {
        let mut selection = drawn(places, &[]);
        selection.operand = None;
        let first = selection.sketch.profiles[0].clone();
        selection.sketch.profiles.push(first);
        selection
    };
    let cases: [(&[f64], &[u64], f64, DesignAxisSense); 5] = [
        (&[2.0, 3.0], &[1], -1.0, DesignAxisSense::NamedCurves),
        (&[2.0, -2.0, -3.0], &[1], -1.0, DesignAxisSense::NamedCurves),
        (&[-2.0, 2.0, 3.0], &[1], 1.0, DesignAxisSense::NamedCurves),
        (
            &[2.0, -2.0, -3.0],
            &[1, 9],
            -1.0,
            DesignAxisSense::NamedCurves,
        ),
        (&[2.0, 3.0, -2.0], &[9], -1.0, DesignAxisSense::SketchCurves),
    ];
    for (places, names, y, sense) in cases {
        let picks: Vec<_> = names.iter().map(|name| picked(42, *name)).collect();
        let read = directed_by(&quarter(), shared(places), None, &picks);
        assert_eq!(read, (Some(axis_value(y)), Some(sense)), "{places:?}");
    }
    // The selections name no Sketch, or two.
    let selected = (Some(axis_value(1.0)), Some(DesignAxisSense::SelectedLine));
    for picks in [vec![picked(43, 1)], vec![picked(42, 1), picked(43, 1)]] {
        let read = directed_by(&quarter(), shared(&[2.0, 3.0]), None, &picks);
        assert_eq!(read, selected);
    }
}

/// The pieces of one source curve share its identity pair, and an entity
/// selection of that curve names each piece.
#[test]
fn an_entity_selection_names_every_piece_of_a_split_curve() {
    let mut split = drawn(&[2.0, 3.0, -2.0, -3.0, -4.0], &[]);
    split.operand = None;
    split.curves[1].primary_id = split.curves[0].primary_id;
    for index in [0, 1] {
        split.entities[index] = SketchEntity::new(
            crate::ids::neutral_sketch_record_id(
                &split.sketch.id,
                split.curves[index].record_index,
            ),
            split.sketch.id.clone(),
            split.entities[index].geometry.clone(),
        );
    }
    let expected = (Some(axis_value(-1.0)), Some(DesignAxisSense::NamedCurves));
    let read = directed_by(&quarter(), split, None, &[picked(42, 1)]);
    assert_eq!(read, expected);
}

/// f3d.md: a negative angle turns the profile toward the negative normal.
#[test]
fn a_negative_angle_reverses_an_assumed_side() {
    let mut scope = quarter();
    let DesignScopePayload::Revolve(Some(stored)) = scope.payload() else {
        panic!("expected a revolution")
    };
    let mut stored = *stored;
    stored.reversed = true;
    scope = DesignParameterScope::empty(&scope.id, DesignScopePayload::Revolve(Some(stored)), 12);
    let sense = Some(DesignAxisSense::NamedCurves);
    let directed = |u| directed(&scope, drawn(&[u], &[1]), None);
    assert_eq!(directed(2.0), (Some(axis_value(1.0)), sense));
    assert_eq!(directed(-2.0), (Some(axis_value(-1.0)), sense));
}

/// A circle of radius 5 about the point at `u` on the first sketch axis.
fn circle(u: f64) -> SketchGeometry {
    SketchGeometry::circle(Point2::new(u, 0.0), Length::new(5.0).unwrap()).unwrap()
}

/// An ellipse about the point at `u` on the first sketch axis, with the radius
/// 5 along that axis and 3 across it.
fn ellipse(u: f64) -> SketchGeometry {
    SketchGeometry::Curve(PlanarCurve::Ellipse {
        center: FinitePoint2::new(Point2::new(u, 0.0)).unwrap(),
        major: UnitVector2::new([1.0, 0.0]).unwrap(),
        radii: [5.0, 3.0].map(|radius| PositiveLength::new(radius).unwrap()),
        range: None,
    })
}

/// A closed curve that meets the axis has points on both sides of it, on
/// whichever side its center lies. A curve wholly beside the axis shows its
/// side.
#[test]
fn a_whole_curve_shows_a_side_only_where_it_does_not_cross_the_axis() {
    let whole = |geometry: SketchGeometry| {
        let (sketch, entities, curves, scope) = fixture_with_pieces(vec![geometry], &[&[0]], &[]);
        let profile = PlanarProfileRef::Sketch(sketch.id.clone());
        let drawn = Drawn {
            sketch,
            entities,
            curves,
            operand: scope.extrude_profile().cloned(),
        };
        directed(&quarter(), drawn, Some(profile))
    };
    let spline = |ends: [f64; 2]| {
        let [start, end] = ends;
        let poles = [(start, 0.0), (0.5 * (start + end), 4.0), (end, 0.0)];
        let poles = poles.map(|(u, v)| Point2::new(u, v)).to_vec();
        let knots = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        let curve = PcurveNurbs::from_lanes(2, knots, poles, None, false).unwrap();
        SketchGeometry::Curve(PlanarCurve::Nurbs(curve))
    };

    let unknown = (Some(axis_value(1.0)), Some(DesignAxisSense::SelectedLine));
    for u in [1.0, -1.0] {
        assert_eq!(whole(circle(u)), unknown, "circle at {u}");
        assert_eq!(whole(ellipse(u)), unknown, "ellipse at {u}");
    }
    assert_eq!(whole(spline([-1.0, 3.0])), unknown);

    let (positive, negative) = (
        (Some(axis_value(-1.0)), None),
        (Some(axis_value(1.0)), None),
    );
    for (sign, side) in [(1.0, positive), (-1.0, negative)] {
        assert_eq!(whole(circle(6.0 * sign)), side);
        assert_eq!(whole(ellipse(6.0 * sign)), side);
        assert_eq!(whole(spline([sign, 3.0 * sign])), side);
    }
}

/// f3d.md: the part of a curve that bounds the profile shows the side of the
/// axis. The center of a circle, the ends of an arc and an end of a line can
/// lie on the other side.
#[test]
fn a_trimmed_profile_is_on_the_side_of_its_own_parts() {
    use std::f64::consts::{FRAC_PI_2, PI, TAU};
    let quarter = quarter();
    let (positive, negative) = (Some(axis_value(-1.0)), Some(axis_value(1.0)));
    let chord = |half: f64| (line((0.0, -half), (0.0, half)), Some([0.0, 1.0]));

    let meet = 0.2_f64.acos();
    let half = 5.0 * meet.sin();
    for (part, axis) in [([-meet, meet], &positive), ([meet, TAU - meet], &negative)] {
        let curves = [(circle(-1.0), Some(part)), chord(half)];
        assert_eq!(oriented_by(&quarter, &curves), *axis, "{part:?}");
    }

    let half = 3.0 * meet.sin();
    for (part, axis) in [([-meet, meet], &positive), ([meet, TAU - meet], &negative)] {
        let curves = [(ellipse(-1.0), Some(part)), chord(half)];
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
        assert_eq!(oriented(&scope, u), (Some(axis_value(1.0)), None));
    }
}
