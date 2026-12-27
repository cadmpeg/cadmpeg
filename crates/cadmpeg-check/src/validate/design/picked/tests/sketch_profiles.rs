// SPDX-License-Identifier: Apache-2.0
//! The chain rules on profiles that pick the curves of a sketch.

use crate::validate::design::fixture::{line, point2};
use std::collections::BTreeMap;
use std::f64::consts::{FRAC_PI_2, PI};

use cadmpeg_ir::test_support::design::id;

use super::{bend, positive, ruled, sheet, with};
use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::ops::sheet_metal::SheetMetalKind;
use cadmpeg_ir::design::ops::sketch::{
    BoundedCurve, EntityDefinition, PlanarCurve, Sketch, SketchEntity, SketchPlane, SketchSolve,
    SketchSpace, SpatialCurve, SpatialSketch,
};
use cadmpeg_ir::design::ops::swept::Revolve;
use cadmpeg_ir::design::options::{
    BodyForm, CornerRound, SolidOutput, Thickness, ThinWall, WallSide,
};
use cadmpeg_ir::design::selection::{
    Anchor, BoundaryUse, MemberOrder, Members, OrderedSelection, PickDomain, PickTarget, Picked,
    Picks, Selection, SketchRegion,
};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::analytic::{CircleCurve, LineCurve};
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
use cadmpeg_ir::geometry::InlineCurve;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::{Angle, FiniteReal, PositiveLength};
use cadmpeg_ir::topology::IncreasingParameterInterval;
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_ir::units::{UnitVector2, UnitVector3};

fn square() -> Vec<PlanarCurve> {
    vec![
        line([0.0, 0.0], [10.0, 0.0]),
        line([10.0, 0.0], [10.0, 10.0]),
        line([10.0, 10.0], [0.0, 10.0]),
        line([0.0, 10.0], [0.0, 0.0]),
    ]
}

fn free_entities<S>(
    kind: &str,
    sketch: &S::Sketch,
    curves: impl IntoIterator<Item = S::Curve>,
) -> Vec<SketchEntity<S>>
where
    S: SketchSpace,
    S::Entity: TryFrom<String>,
    <S::Entity as TryFrom<String>>::Error: std::fmt::Debug,
{
    curves
        .into_iter()
        .enumerate()
        .map(|(at, curve)| SketchEntity {
            id: id(kind, &format!("c{at}")),
            sketch: sketch.clone(),
            definition: EntityDefinition::Free(curve),
            roles: Vec::new(),
            construction: None,
            centerline: None,
            native: None,
            native_options: BTreeMap::new(),
            source_settings: BTreeMap::new(),
            native_ref: None,
        })
        .collect()
}

fn sketched(ir: &mut CadIr, curves: Vec<PlanarCurve>) -> Vec<SketchEntityId> {
    ir.design.sketches = vec![Sketch {
        loops: Vec::new(),
        id: id("sketch", "profile"),
        owner: cadmpeg_ir::test_support::design::feature("extrude"),
        name: None,
        plane: SketchPlane::Block,
        origin: None,
        solve: SketchSolve {
            state: None,
            status: EvaluationStatus::Current,
        },
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
        native_ref: None,
    }];
    ir.design.sketch_entities = free_entities("sketch-entity", &id("sketch", "profile"), curves);
    ir.design
        .sketch_entities
        .iter()
        .map(|entity| entity.id.clone())
        .collect()
}

fn selection<O: MemberOrder>(targets: Vec<PickTarget>) -> Selection<O> {
    let picks = targets.into_iter().map(Picked::new).collect();
    Selection {
        at: Anchor::Input,
        picks: Picks::Named(Members::new(picks).unwrap()),
        native: None,
    }
}

fn curves<O: MemberOrder>(ids: &[SketchEntityId]) -> Selection<O> {
    selection(ids.iter().cloned().map(PickTarget::SketchEntity).collect())
}

fn region<O: MemberOrder>(ids: &[SketchEntityId]) -> Selection<O> {
    let outer = ids
        .iter()
        .map(|entity| BoundaryUse::whole(entity.clone()))
        .collect();
    selection(vec![PickTarget::SketchRegion {
        sketch: id("sketch", "profile"),
        region: SketchRegion {
            outer,
            holes: Vec::new(),
        },
    }])
}

fn revolve(
    profile: OrderedSelection,
    side: WallSide,
    corners: Option<CornerRound>,
) -> FeatureOperation {
    let wall = ThinWall {
        corner_round: corners,
        ..ThinWall::new(Thickness::OneSide {
            value: Some(positive(1.0)),
            side: Some(side),
        })
    };
    FeatureOperation::Revolve(Box::new(Revolve {
        profile,
        loops: None,
        axis: None,
        span: None,
        fit: None,
        output: SolidOutput {
            body: Some(BodyForm::Thin(wall)),
            boolean: None,
        },
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    }))
}

#[test]
fn a_thin_wall_side_and_corners_fit_whether_its_sketch_profile_closes() {
    let side = "design.wall-side-profile-closure";
    let closed = "design.corner-round-closed-profile";
    let lines = "design.round-corner-profile-not-lines";
    let mut ir = cadmpeg_ir::test_support::design::document();
    let around = sketched(&mut ir, square());
    with(&mut ir, |_| {
        revolve(curves(&around), WallSide::Inside, None)
    });
    assert!(ruled(&ir, side).is_empty());
    with(&mut ir, |_| revolve(curves(&around), WallSide::Left, None));
    assert_eq!(ruled(&ir, side).len(), 1);
    with(&mut ir, |_| revolve(region(&around), WallSide::Left, None));
    assert_eq!(ruled(&ir, side).len(), 1);
    with(&mut ir, |_| {
        revolve(curves(&around), WallSide::Inside, Some(CornerRound::Sharp))
    });
    assert_eq!(ruled(&ir, closed).len(), 1);
    let three = &around[..3];
    with(&mut ir, |_| revolve(curves(three), WallSide::Outside, None));
    assert_eq!(ruled(&ir, side).len(), 1);
    let round = || Some(CornerRound::Round(positive(1.0)));
    with(&mut ir, |_| revolve(curves(three), WallSide::Left, round()));
    assert!(ruled(&ir, side).is_empty());
    assert!(ruled(&ir, closed).is_empty());
    assert!(ruled(&ir, lines).is_empty());
    let mut bent = square();
    bent[1] = PlanarCurve::Arc {
        center: point2(10.0, 5.0),
        radius: PositiveLength::new(5.0).unwrap(),
        start: Angle::new(-FRAC_PI_2).unwrap(),
        end: Angle::new(FRAC_PI_2).unwrap(),
    };
    let bent = sketched(&mut ir, bent);
    with(&mut ir, |_| {
        revolve(curves(&bent[..3]), WallSide::Left, round())
    });
    assert!(ruled(&ir, side).is_empty());
    assert_eq!(ruled(&ir, lines).len(), 1);
}

#[test]
fn a_contour_flange_sketch_profile_is_one_open_chain() {
    let contour = |profile| {
        sheet(SheetMetalKind::ContourFlange {
            profile,
            edges: None,
            width: None,
            extent: None,
            thickness: None,
            bend: bend(),
            vertex_bends: Vec::new(),
            rule: None,
        })
    };
    let open = "design.contour-flange-profile-not-open-chain";
    let mut ir = cadmpeg_ir::test_support::design::document();
    let around = sketched(&mut ir, square());
    with(&mut ir, |_| contour(curves(&around[..3])));
    assert!(ruled(&ir, open).is_empty());
    with(&mut ir, |_| contour(curves(&around)));
    assert_eq!(ruled(&ir, open).len(), 1);
    let apart = sketched(
        &mut ir,
        vec![line([0.0, 0.0], [1.0, 0.0]), line([5.0, 0.0], [6.0, 0.0])],
    );
    with(&mut ir, |_| contour(curves(&apart)));
    assert_eq!(ruled(&ir, open).len(), 1);
}

fn quadratic<P>(
    points: [P; 3],
    build: impl FnOnce(Vec<f64>, Vec<P>) -> PlanarCurve,
) -> PlanarCurve {
    build(vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], points.into())
}

fn spline(points: [Point2; 3]) -> PlanarCurve {
    quadratic(points, |knots, points| {
        PlanarCurve::Nurbs(PcurveNurbs::from_lanes(2, knots, points, None, false).unwrap())
    })
}

fn spatial(carrier: InlineCurve) -> PlanarCurve {
    PlanarCurve::Spatial(SpatialCurve::Bounded(BoundedCurve {
        carrier,
        range: None,
    }))
}

fn spatial_spline(points: [Point3; 3]) -> PlanarCurve {
    quadratic(points, |knots, points| {
        spatial(InlineCurve::Nurbs(
            NurbsCurve::from_lanes(2, knots, points, None, false).unwrap(),
        ))
    })
}

#[test]
fn round_corners_judge_spline_and_spatial_sketch_curves() {
    let lines = "design.round-corner-profile-not-lines";
    let round = || Some(CornerRound::Round(positive(1.0)));
    let found = |curve: PlanarCurve| {
        let mut ir = cadmpeg_ir::test_support::design::document();
        let picked = sketched(&mut ir, vec![curve]);
        with(&mut ir, |_| {
            revolve(curves(&picked), WallSide::Left, round())
        });
        ruled(&ir, lines)
    };
    let p2 = |u, v| Point2 { u, v };
    assert!(found(spline([p2(0.0, 0.0), p2(5.0, 0.0), p2(10.0, 0.0)])).is_empty());
    let bent = found(spline([p2(0.0, 0.0), p2(5.0, 5.0), p2(10.0, 0.0)]));
    assert_eq!(bent.len(), 1);
    assert!(bent[0].contains("picks curve "), "{bent:?}");
    let p3 = |x, y| Point3::new(x, y, 0.0);
    assert!(found(spatial_spline([p3(0.0, 0.0), p3(5.0, 0.0), p3(10.0, 0.0)])).is_empty());
    assert_eq!(
        found(spatial_spline([p3(0.0, 0.0), p3(5.0, 5.0), p3(10.0, 0.0)])).len(),
        1
    );
    let axis = LineCurve::new(FinitePoint3::ZERO, UnitVector3::X_AXIS);
    assert!(found(spatial(InlineCurve::Line(axis))).is_empty());
}

#[test]
fn a_profile_chain_reads_the_ends_of_splines_and_elliptical_arcs() {
    let side = "design.wall-side-profile-closure";
    let mut spanned = square();
    spanned[1] = spline([(10.0, 0.0), (15.0, 5.0), (10.0, 10.0)].map(|(u, v)| Point2 { u, v }));
    spanned[3] = PlanarCurve::Ellipse {
        center: point2(0.0, 5.0),
        major: UnitVector2::new([0.0, 1.0]).unwrap(),
        radii: [5.0, 2.0].map(|radius| PositiveLength::new(radius).unwrap()),
        range: Some([0.0, PI].map(|angle| Angle::new(angle).unwrap())),
    };
    let mut ir = cadmpeg_ir::test_support::design::document();
    let around = sketched(&mut ir, spanned);
    with(&mut ir, |_| revolve(curves(&around), WallSide::Left, None));
    assert_eq!(ruled(&ir, side).len(), 1);
    with(&mut ir, |_| {
        revolve(curves(&around), WallSide::Inside, None)
    });
    assert!(ruled(&ir, side).is_empty());
    with(&mut ir, |_| {
        revolve(curves(&around[..3]), WallSide::Left, None)
    });
    assert!(ruled(&ir, side).is_empty());
}

fn spatially_sketched(ir: &mut CadIr, pieces: Vec<BoundedCurve>) -> Vec<PickTarget> {
    ir.design.spatial_sketches = vec![SpatialSketch {
        id: id("spatial-sketch", "path"),
        owner: cadmpeg_ir::test_support::design::feature("extrude"),
        name: None,
        solve: SketchSolve {
            state: None,
            status: EvaluationStatus::Current,
        },
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
        native_ref: None,
    }];
    ir.design.spatial_sketch_entities = free_entities(
        "spatial-sketch-entity",
        &id("spatial-sketch", "path"),
        pieces.into_iter().map(SpatialCurve::Bounded),
    );
    ir.design
        .spatial_sketch_entities
        .iter()
        .map(|entity| PickTarget::SpatialSketchEntity(entity.id.clone()))
        .collect()
}

#[test]
fn a_profile_chain_reads_the_pieces_of_a_spatial_sketch() {
    let side = "design.wall-side-profile-closure";
    let segment = |carrier, range| BoundedCurve {
        carrier,
        range: Some(IncreasingParameterInterval::new(range).unwrap()),
    };
    let half = CircleCurve::try_new(
        Point3::new(10.0, 5.0, 1.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(0.0, -1.0, 0.0),
        5.0,
    )
    .unwrap();
    let along = |origin: [f64; 2], direction: [f64; 2]| {
        InlineCurve::Line(
            LineCurve::try_new(
                Point3::new(origin[0], origin[1], 1.0),
                Vector3::new(direction[0], direction[1], 0.0),
            )
            .unwrap(),
        )
    };
    let pieces = vec![
        segment(along([0.0, 0.0], [1.0, 0.0]), [0.0, 10.0]),
        segment(InlineCurve::Circle(half), [0.0, PI]),
        BoundedCurve {
            carrier: InlineCurve::Nurbs(
                NurbsCurve::from_lanes(
                    1,
                    vec![0.0, 0.0, 1.0, 1.0],
                    vec![Point3::new(10.0, 10.0, 1.0), Point3::new(0.0, 10.0, 1.0)],
                    None,
                    false,
                )
                .unwrap(),
            ),
            range: None,
        },
        segment(along([0.0, -5.0], [0.0, 1.0]), [5.0, 15.0]),
    ];
    let mut ir = cadmpeg_ir::test_support::design::document();
    let around = spatially_sketched(&mut ir, pieces);
    let chain = |count: usize, wall| revolve(selection(around[..count].to_vec()), wall, None);
    with(&mut ir, |_| chain(4, WallSide::Left));
    assert_eq!(ruled(&ir, side).len(), 1);
    with(&mut ir, |_| chain(4, WallSide::Inside));
    assert!(ruled(&ir, side).is_empty());
    with(&mut ir, |_| chain(3, WallSide::Left));
    assert!(ruled(&ir, side).is_empty());
}

#[test]
fn a_piece_of_a_curve_states_no_closed_or_open_chain() {
    let side = "design.wall-side-profile-closure";
    let mut ir = cadmpeg_ir::test_support::design::document();
    let around = sketched(&mut ir, square());
    with(&mut ir, |_| revolve(curves(&around), WallSide::Left, None));
    assert_eq!(ruled(&ir, side).len(), 1);
    with(&mut ir, |_| {
        let mut picks: Vec<_> = around
            .iter()
            .cloned()
            .map(|id| Picked::new(PickTarget::SketchEntity(id)))
            .collect();
        picks[0].domain = Some(PickDomain::EdgeInterval {
            start: FiniteReal::new(0.0).unwrap(),
            end: FiniteReal::new(0.5).unwrap(),
        });
        let mut profile: OrderedSelection = curves(&around);
        profile.picks = Picks::Named(Members::new(picks).unwrap());
        revolve(profile, WallSide::Left, None)
    });
    assert!(ruled(&ir, side).is_empty());
}
