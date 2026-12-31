// SPDX-License-Identifier: Apache-2.0

use crate::design::scope_histories::ScopeHistories;
use crate::design::scope_members::Operands;
use std::collections::BTreeSet;

use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::DirectedParameterRange;
use cadmpeg_ir::scalar::{Angle, Length, PositiveAngle, PositiveLength};
use cadmpeg_ir::scalar::{FinitePoint2, FinitePoint3, UnitVector2};

use super::*;
use crate::design::profile_select::EntitySelectionPathResolution;
use crate::design::profiles::SketchProfileRegion;
use crate::design::sketches::{Sketch, SketchGeometry};
use crate::test_support::extrusion::{group, profile_group};
use crate::test_support::region_selection::{fixture_with_pieces, line, sketch_placement};
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;
use cadmpeg_f3d_native::records::feature::path_features::DesignRevolveTravel;
use cadmpeg_f3d_native::records::identity::{DesignSecondaryIdentity, Located};
use cadmpeg_f3d_native::records::sketch_geometry::SketchCurveIdentity;
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandRole;
use cadmpeg_f3d_native::records::topology::edge_identity::DesignEdgeOperand;
use cadmpeg_f3d_native::records::topology::entity_selection::DesignEntitySelectionOperandDraft;
use cadmpeg_f3d_native::records::topology::sketch_profile::DesignSketchProfileOperand;
use cadmpeg_ir::design::regions::TrimmedBoundaryUse;

fn scope(operation: DesignExtrudeOperation, angle: PositiveAngle) -> DesignParameterScope {
    DesignParameterScope::try_empty(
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
    .unwrap()
}

fn axis_value(y: f64) -> AxisValue {
    AxisValue {
        origin: FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).unwrap(),
        direction: UnitVector3::new(Vector3::new(0.0, y, 0.0)).unwrap(),
    }
}

fn edge() -> DesignEdgeOperand {
    crate::design::test_support::edge_operand_with(
        "f3d:Design/BulkStream.dat:edge-operand#106",
        12,
        106,
        "376",
        "f3d:Design/BulkStream.dat:recipe#109",
        &[-1, -1, 2],
        &cadmpeg_core::json!({
            "scope_reference_ordinal": 1,
            "resolved_axis_origin": [0.0, 0.0, 0.0],
            "resolved_axis_direction": [0.0, 1.0, 0.0]
        }),
    )
}

struct Drawn {
    sketch: Sketch,
    entities: Vec<SketchEntity>,
    curves: Vec<SketchCurveIdentity>,
    operand: Option<DesignSketchProfileOperand>,
}

fn directed(
    scope: &DesignParameterScope,
    drawn: Drawn,
    profile: Option<PlanarProfileRef>,
) -> (Option<AxisValue>, Option<DesignAxisSense>) {
    directed_by(scope, drawn, profile, &[])
}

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
        places: &[],
    };
    let mut revolutions = read(std::slice::from_ref(scope), &sources);
    let [revolution] = revolutions.as_mut_slice() else {
        panic!("expected one revolution")
    };
    assert_eq!(revolution.group, groups[0].id);
    assert_eq!(revolution.axis, Some(axis_value(1.0)));
    revolution.profile = profile.map(ProfileRef::Planar);
    let resolution = SketchProfileResolution {
        entities: &[],
        histories: &[],
        scope_histories: &ScopeHistories::default(),
        linear_tolerance: 1e-6,
        angular_tolerance: 1e-6,
        paths: EntitySelectionPathResolution {
            profile_curves: &[],
            operands: Operands::held(picked),
            placements: &[sketch_placement()],
            curve_identities: &drawn.curves,
            sketches: &[drawn.sketch],
            sketch_entities: &drawn.entities,
            spatial_sketches: &[],
            spatial_sketch_entities: &[],
        },
    };
    orient(&mut revolutions, &groups, &resolution);
    let [revolution] = revolutions.as_slice() else {
        panic!("expected one revolution")
    };
    (revolution.axis.clone(), revolution.axis_sense)
}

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

fn oriented(scope: &DesignParameterScope, u: f64) -> (Option<AxisValue>, Option<DesignAxisSense>) {
    let drawn = drawn(&[u], &[]);
    let whole = PlanarProfileRef::Sketch(drawn.sketch.id.clone());
    directed(scope, drawn, Some(whole))
}

fn oriented_by(
    scope: &DesignParameterScope,
    curves: &[(SketchGeometry, Option<[f64; 2]>)],
) -> Option<AxisValue> {
    let geometry = curves.iter().map(|(curve, _)| curve.clone()).collect();
    let order: Vec<_> = (0..curves.len()).collect();
    let (sketch, entities, identities, _) = fixture_with_pieces(geometry, &[&order], &[]);
    let parts = entities.iter().zip(curves).map(|(entity, (_, part))| {
        Some(TrimmedBoundaryUse {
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

fn picked(sketch: u64, curve: u64) -> DesignEntitySelectionOperand {
    DesignEntitySelectionOperand::try_new(DesignEntitySelectionOperandDraft {
        class_tag: "277".to_owned().try_into().unwrap(),
        asset_id_offset: 0,
        context_id_offset: 0,
        identity_record_index: 104,
        identity_record_offset: 0,
        primary_identity_offset: 29,
        secondary: Some(DesignSecondaryIdentity {
            identity: Located {
                value: curve,
                offset: 37,
            },
            curve_identity: None,
        }),
        next_record_index: 105,
        next_byte_offset: 45,
        ..crate::design::test_support::entity_selection_draft(
            format!("f3d:Design/BulkStream.dat:entity-selection#{curve}"),
            12,
            101,
            sketch,
        )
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
    let selected = (Some(axis_value(1.0)), Some(DesignAxisSense::SelectedLine));
    for picks in [vec![picked(43, 1)], vec![picked(42, 1), picked(43, 1)]] {
        let read = directed_by(&quarter(), shared(&[2.0, 3.0]), None, &picks);
        assert_eq!(read, selected);
    }
}

#[test]
fn an_entity_selection_names_every_piece_of_a_split_curve() {
    let mut split = drawn(&[2.0, 3.0, -2.0, -3.0, -4.0], &[]);
    split.operand = None;
    split.curves[1].primary_id = split.curves[0].primary_id;
    for index in [0, 1] {
        split.entities[index] = SketchEntity::new(
            cadmpeg_f3d_native::ids::neutral_sketch_record_id(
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
    scope =
        DesignParameterScope::try_empty(&scope.id, DesignScopePayload::Revolve(Some(stored)), 12)
            .unwrap();
    let sense = Some(DesignAxisSense::NamedCurves);
    let directed = |u| directed(&scope, drawn(&[u], &[1]), None);
    assert_eq!(directed(2.0), (Some(axis_value(1.0)), sense));
    assert_eq!(directed(-2.0), (Some(axis_value(-1.0)), sense));
}

fn circle(u: f64) -> SketchGeometry {
    SketchGeometry::circle(Point2::new(u, 0.0), Length::new(5.0).unwrap()).unwrap()
}

fn ellipse(u: f64) -> SketchGeometry {
    SketchGeometry::Curve(PlanarCurve::Ellipse {
        center: FinitePoint2::new(Point2::new(u, 0.0)).unwrap(),
        major: UnitVector2::new([1.0, 0.0]).unwrap(),
        radii: [5.0, 3.0].map(|radius| PositiveLength::new(radius).unwrap()),
        range: None,
    })
}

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

mod stored_lines;

#[test]
fn a_partly_read_face_profile_gives_its_side_and_no_profile() {
    let mut scope = scope(
        DesignExtrudeOperation::NewBody,
        PositiveAngle::new(std::f64::consts::FRAC_PI_2).unwrap(),
    );
    scope
        .try_edit(|draft| {
            draft.previous_history_state_id = Some(6);
            draft.layout_fixture_tail();
        })
        .unwrap();
    let DesignScopePayload::Revolve(Some(stored)) = scope.payload() else {
        panic!("expected a revolve")
    };
    let profile = DesignConstructionOperandRole::Other(DesignOperandRole::PROFILE);
    let groups = [group(12, 100, &[101, 102], profile)];
    let face = |record: u32, ordinal: u32, slots: &[i64]| {
        crate::design::test_support::bounded_face_operand_with(
            &format!("f3d:Design/BulkStream.dat:face-operand#{record}"),
            12,
            100,
            record,
            ordinal,
            "f3d:Design/BulkStream.dat:recipe#109",
            &cadmpeg_core::json!({ "resolved_face_slots": slots }),
        )
    };
    let mut revolutions = [Revolution {
        scope: &scope,
        stored,
        group: groups[0].id.clone(),
        profile: None,
        inferred: false,
        axis_stored: false,
        axis: None,
        axis_sense: None,
        face_against: None,
        side_faces: None,
        elsewhere: false,
    }];
    bind_face_profiles(
        &mut revolutions,
        &groups,
        &[face(101, 0, &[7]), face(102, 1, &[])],
    );
    let [revolution] = &revolutions;
    assert_eq!(revolution.side_faces, Some((6, vec![7])));
    assert_eq!(revolution.profile, None);
}
