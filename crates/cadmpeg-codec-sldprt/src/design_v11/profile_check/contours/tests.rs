// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::design::selection::SketchRegion;
use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::{FinitePoint2, FinitePoint3, FiniteVector3};
use cadmpeg_ir::scalar::{PositiveLength, UnitVector2};
use cadmpeg_test_support::design::line;

use super::{chosen_curves, chosen_regions, open, NamedRegion, RegionCurve};
use crate::carchive::reader::ContourBox;

fn id(key: &str) -> SketchEntityId {
    SketchEntityId::mint(format!("synthetic:test:id#{key}")).unwrap()
}

/// A rectangle of 50 x 30, whose line `cut` divides it at a third, and a hole on the right.
fn divided() -> Vec<(SketchEntityId, PlanarCurve)> {
    let hole = PlanarCurve::Circle {
        center: FinitePoint2::new(Point2::new(35.0, 15.0)).unwrap(),
        radius: PositiveLength::new(5.0).unwrap(),
    };
    vec![
        (id("low"), line([0.0, 0.0], [50.0, 0.0])),
        (id("right"), line([50.0, 0.0], [50.0, 30.0])),
        (id("high"), line([50.0, 30.0], [0.0, 30.0])),
        (id("left"), line([0.0, 30.0], [0.0, 0.0])),
        (id("cut"), line([20.0, 0.0], [20.0, 30.0])),
        (id("hole"), hole),
    ]
}

fn curve(key: &str, [first, second]: [&str; 2]) -> RegionCurve {
    (id(key), [Some(id(first)), Some(id(second))])
}

fn by_curves(curves: Vec<RegionCurve>) -> NamedRegion {
    NamedRegion {
        curves: Some(curves),
        around: None,
    }
}

/// A region known by its box alone, on a sketch in the plane y = 10 mm whose u axis is z.
fn by_box(center: [f64; 3], size: [f64; 2]) -> NamedRegion {
    let vector = |x, y, z| FiniteVector3::new(Vector3::new(x, y, z)).unwrap();
    let frame = (
        FinitePoint3::new(Point3::new(0.0, 10.0, 0.0)).unwrap(),
        vector(0.0, 1.0, 0.0),
        vector(0.0, 0.0, 1.0),
    );
    let around = ContourBox {
        center,
        diagonal: size[0].hypot(size[1]),
    };
    NamedRegion {
        curves: None,
        around: Some((around, frame)),
    }
}

fn chosen(regions: &[NamedRegion], chains: &[Vec<SketchEntityId>]) -> Option<(Vec<Ring>, bool)> {
    let curves = divided();
    let curves = curves.iter().map(|(id, curve)| (id, curve)).collect();
    let sketch = SketchId::mint("synthetic:test:sketch#s".to_owned()).unwrap();
    let chosen = chosen_regions(&sketch, regions, chains, &curves)?;
    let lost = regions.iter().any(|region| region.curves.is_none());
    assert!(lost || !chosen.passed_over);
    Some((chosen.regions.iter().map(rings).collect(), chosen.whole))
}

/// The uses of the outer ring, each as its curve with the piece of it, and the number of holes.
type Ring = (Vec<(String, Option<(u32, u32)>)>, usize);

fn rings(region: &SketchRegion) -> Ring {
    let mut outer = region
        .outer
        .iter()
        .map(|usage| {
            let key = usage.entity.as_str().rsplit('#').next().unwrap();
            let piece = usage.fragment.map(|piece| (piece.index, piece.count));
            (key.to_owned(), piece)
        })
        .collect::<Vec<_>>();
    outer.sort_unstable();
    (outer, region.holes.len())
}

fn left_part() -> Ring {
    let outer = [
        ("cut", None),
        ("high", Some((1, 2))),
        ("left", None),
        ("low", Some((0, 2))),
    ];
    (outer.map(|(key, piece)| (key.to_owned(), piece)).into(), 0)
}

fn right_part() -> Ring {
    let outer = [
        ("cut", None),
        ("high", Some((0, 2))),
        ("low", Some((1, 2))),
        ("right", None),
    ];
    (outer.map(|(key, piece)| (key.to_owned(), piece)).into(), 1)
}

fn left_curves() -> Vec<RegionCurve> {
    vec![
        curve("low", ["left", "cut"]),
        curve("cut", ["low", "high"]),
        curve("high", ["cut", "left"]),
        curve("left", ["high", "low"]),
    ]
}

#[test]
fn the_curves_of_a_contour_name_the_region_that_they_close() {
    assert_eq!(
        chosen(&[by_curves(left_curves())], &[]),
        Some((vec![left_part()], false))
    );
    // An edge that names no curve at one of its ends.
    let mut curves = left_curves();
    curves[0].1[1] = None;
    assert_eq!(
        chosen(&[by_curves(curves)], &[]),
        Some((vec![left_part()], false))
    );
}

#[test]
fn contours_that_are_all_regions_take_the_whole_sketch() {
    let right = vec![
        curve("low", ["cut", "right"]),
        curve("right", ["low", "high"]),
        curve("high", ["right", "cut"]),
        curve("cut", ["high", "low"]),
        curve("hole", ["hole", "hole"]),
    ];
    let named = [by_curves(left_curves()), by_curves(right)];
    let (mut regions, whole) = chosen(&named, &[]).unwrap();
    regions.sort_unstable();
    let mut both = vec![left_part(), right_part()];
    both.sort_unstable();
    assert_eq!((regions, whole), (both, true));
}

#[test]
fn a_box_names_a_region_whose_curves_the_sketch_lost() {
    // The u axis of the sketch is z and its v axis is x.
    let right = by_box([0.015, 0.01, 0.035], [0.03, 0.03]);
    assert_eq!(chosen(&[right], &[]), Some((vec![right_part()], false)));
    let moved = by_box([0.015, 0.01, 0.036], [0.03, 0.03]);
    assert_eq!(chosen(&[moved], &[]), None);
    let raised = by_box([0.015, 0.03, 0.035], [0.03, 0.03]);
    assert_eq!(chosen(&[raised], &[]), Some((vec![right_part()], false)));
    let larger = by_box([0.015, 0.01, 0.035], [0.03, 0.031]);
    assert_eq!(chosen(&[larger], &[]), None);
}

/// The passed over contour takes nothing, unless it is the only one or its curves are all held.
#[test]
fn a_contour_that_names_a_lost_curve_is_passed_over_beside_another() {
    let lost = || by_box([0.015, 0.01, 0.036], [0.03, 0.03]);
    let left = || by_curves(left_curves());
    let curves = divided();
    let curves = curves.iter().map(|(id, curve)| (id, curve)).collect();
    let sketch = SketchId::mint("synthetic:test:sketch#s".to_owned()).unwrap();
    let taken = chosen_regions(&sketch, &[left(), lost()], &[], &curves).unwrap();
    let regions = taken.regions.iter().map(rings).collect::<Vec<_>>();
    assert_eq!(
        (regions, taken.whole, taken.passed_over),
        (vec![left_part()], false, true)
    );
    let open = by_curves(vec![curve("low", ["left", "cut"])]);
    assert!(chosen_regions(&sketch, &[left(), open], &[], &curves).is_none());
}

#[test]
fn chains_take_the_regions_that_they_close_alternately() {
    let hole = vec![id("hole")];
    let outline = ["low", "right", "high", "left"].map(id).to_vec();
    let (regions, whole) = chosen(&[], &[outline, hole.clone()]).unwrap();
    let [(outer, holes)] = &regions[..] else {
        panic!("one region: {regions:?}");
    };
    assert_eq!((outer.len(), *holes, whole), (4, 1, true));
    let (regions, whole) = chosen(&[], &[hole]).unwrap();
    assert_eq!(
        (regions, whole),
        (vec![(vec![("hole".to_owned(), None)], 0)], false)
    );
    assert_eq!(chosen(&[], &[vec![id("low"), id("cut")]]), None);
}

#[test]
fn chains_that_close_no_region_are_open() {
    let sketch = SketchId::mint("synthetic:test:sketch#s".to_owned()).unwrap();
    let curves = divided();
    let curves = curves.iter().map(|(id, curve)| (id, curve)).collect();
    for (chains, expected) in [
        (vec![vec!["low", "cut"]], true),
        (vec![vec!["low"], vec!["cut"]], true),
        (vec![vec!["hole"]], false),
        (vec![vec!["low", "cut"], vec!["hole"]], false),
        (vec![], false),
    ] {
        let named = chains
            .iter()
            .map(|chain| chain.iter().map(|key| id(key)).collect());
        let named = named.collect::<Vec<_>>();
        assert_eq!(open(&sketch, &named, &curves), expected, "{chains:?}");
    }
}

/// A rectangle of 50 x 30, an ellipse about (80, 15) that a line halves, and a spline of the poles
/// (100, 0), (110, 20) and (120, 0), whose top is at 10, over a line. `weight` is that of the
/// middle pole.
fn bent(weight: Option<f64>) -> Vec<(SketchEntityId, PlanarCurve)> {
    let at = |u, v| FinitePoint2::new(Point2::new(u, v)).unwrap();
    let ellipse = PlanarCurve::Ellipse {
        center: at(80.0, 15.0),
        major: UnitVector2::new([1.0, 0.0]).unwrap(),
        radii: [10.0, 5.0].map(|radius| PositiveLength::new(radius).unwrap()),
        range: None,
    };
    let poles = [[100.0, 0.0], [110.0, 20.0], [120.0, 0.0]].map(|[u, v]| Point2::new(u, v));
    let weights = weight.map(|weight| vec![1.0, weight, 1.0]);
    let knots = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
    let spline = PcurveNurbs::from_lanes(2, knots, poles.to_vec(), weights, false).unwrap();
    let mut curves = divided();
    curves.retain(|(curve, _)| ![id("cut"), id("hole")].contains(curve));
    curves.extend([
        (id("ellipse"), ellipse),
        (id("half"), line([80.0, 0.0], [80.0, 30.0])),
        (id("spline"), PlanarCurve::Nurbs(spline)),
        (id("chord"), line([100.0, 0.0], [120.0, 0.0])),
    ]);
    curves
}

/// The u axis of the sketch is z and its v axis is x.
#[test]
fn a_box_names_a_region_with_an_ellipse_or_a_spline() {
    let sketch = SketchId::mint("synthetic:test:sketch#s".to_owned()).unwrap();
    let taken = |curves: &[(SketchEntityId, PlanarCurve)], named: &[NamedRegion]| {
        let curves = curves.iter().map(|(id, curve)| (id, curve)).collect();
        let taken = chosen_regions(&sketch, named, &[], &curves)?;
        let regions = taken.regions.iter().map(|region| rings(region).0);
        Some((regions.collect::<Vec<_>>(), taken.passed_over))
    };
    let piece = |key: &str, piece| (key.to_owned(), piece);
    let half = by_box([0.015, 0.01, 0.085], [0.01, 0.01]);
    let (regions, _) = taken(&bent(None), &[half]).unwrap();
    let [half] = &regions[..] else {
        panic!("one region: {regions:?}");
    };
    let names = half.iter().map(|(key, _)| key.as_str());
    assert_eq!(names.collect::<Vec<_>>(), ["ellipse", "half"]);
    let under = || by_box([0.005, 0.01, 0.11], [0.02, 0.01]);
    let spline = vec![piece("chord", None), piece("spline", None)];
    assert_eq!(taken(&bent(None), &[under()]), Some((vec![spline], false)));
    // The bounds of a rational spline are not known, so no contour is passed over.
    let outline = || by_box([0.015, 0.01, 0.025], [0.05, 0.03]);
    assert!(taken(&bent(None), &[outline(), under()]).is_some());
    assert_eq!(taken(&bent(Some(2.0)), &[outline(), under()]), None);
}

/// A sheet or a thin wall takes the curves of its chains, then those around its contours.
#[test]
fn chains_and_contours_name_the_curves_of_a_wall() {
    let curves = divided();
    let curves = curves.iter().map(|(id, curve)| (id, curve)).collect();
    let sketch = SketchId::mint("synthetic:test:sketch#s".to_owned()).unwrap();
    let hole = || by_curves(vec![curve("hole", ["hole", "hole"])]);
    let taken = |named: &[NamedRegion], chains: &[&[&str]]| {
        let chains = chains
            .iter()
            .map(|chain| chain.iter().copied().map(id).collect());
        let chosen = chosen_curves(&sketch, named, &chains.collect::<Vec<_>>(), &curves)?;
        Some((chosen.curves, chosen.whole))
    };
    let named = |names: &[&str]| names.iter().copied().map(id).collect::<Vec<_>>();
    assert_eq!(
        taken(&[], &[&["low", "right"]]),
        Some((named(&["low", "right"]), false))
    );
    assert_eq!(
        taken(&[hole()], &[&["cut"], &["cut"]]),
        Some((named(&["cut", "hole"]), false))
    );
    let (all, whole) = taken(&[hole()], &[&["low", "right", "high", "left", "cut"]]).unwrap();
    assert_eq!((all.len(), whole), (6, true));
    // The left region takes pieces of two lines.
    assert_eq!(taken(&[by_curves(left_curves())], &[]), None);
    assert_eq!(taken(&[], &[]), None);
}
