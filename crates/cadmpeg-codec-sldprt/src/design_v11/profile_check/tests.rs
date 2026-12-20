// SPDX-License-Identifier: Apache-2.0

use std::collections::{HashMap, HashSet};
use std::f64::consts::PI;

use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::{Angle, PositiveLength};
use cadmpeg_ir::units::FinitePoint2;

use super::{
    arrange, bounded_regions, check as compare, needed, whole_chains, Difference, Unchecked,
};

fn sketch() -> SketchId {
    SketchId::mint("synthetic:test:sketch#s".to_owned()).unwrap()
}

fn id(key: &str) -> SketchEntityId {
    SketchEntityId::mint(format!("synthetic:test:id#{key}")).unwrap()
}

fn at(u: f64, v: f64) -> FinitePoint2 {
    FinitePoint2::new(Point2::new(u, v)).unwrap()
}

fn line(from: [f64; 2], to: [f64; 2]) -> PlanarCurve {
    PlanarCurve::Line {
        start: at(from[0], from[1]),
        end: at(to[0], to[1]),
    }
}

fn circle(center: [f64; 2], radius: f64) -> PlanarCurve {
    PlanarCurve::Circle {
        center: at(center[0], center[1]),
        radius: PositiveLength::new(radius).unwrap(),
    }
}

fn arc(radius: f64, start: f64, end: f64) -> PlanarCurve {
    PlanarCurve::Arc {
        center: at(0.0, 0.0),
        radius: PositiveLength::new(radius).unwrap(),
        start: Angle::new(start).unwrap(),
        end: Angle::new(end).unwrap(),
    }
}

fn map(curves: &[(SketchEntityId, PlanarCurve)]) -> HashMap<&SketchEntityId, &PlanarCurve> {
    curves.iter().map(|(id, curve)| (id, curve)).collect()
}

/// The differences of a sketch of `curves` from the stored `loops`.
fn check(curves: &[(&str, PlanarCurve)], loops: &[&[&str]]) -> Result<Vec<Difference>, Unchecked> {
    let ids = curves
        .iter()
        .map(|(key, curve)| (id(key), curve.clone()))
        .collect::<Vec<_>>();
    let curves = map(&ids);
    let loops = loops
        .iter()
        .map(|uses| uses.iter().map(|key| id(key)).collect::<Vec<_>>())
        .collect::<Vec<_>>();
    compare(&sketch(), &loops, &curves)
}

/// A 50 by 30 rectangle, `l0` to `l3` counterclockwise from the origin.
fn rectangle() -> Vec<(&'static str, PlanarCurve)> {
    let corners = [[0.0, 0.0], [50.0, 0.0], [50.0, 30.0], [0.0, 30.0]];
    ["l0", "l1", "l2", "l3"]
        .into_iter()
        .enumerate()
        .map(|(index, key)| (key, line(corners[index], corners[(index + 1) % 4])))
        .collect()
}

const RECTANGLE: &[&str] = &["l0", "l1", "l2", "l3"];

/// The upper half of a ring about the origin, radii 5 and 10, and its loop.
fn c_ring() -> Vec<(&'static str, PlanarCurve)> {
    vec![
        ("outer", arc(10.0, 0.0, PI)),
        ("left", line([-10.0, 0.0], [-5.0, 0.0])),
        ("inner", arc(5.0, 0.0, PI)),
        ("right", line([5.0, 0.0], [10.0, 0.0])),
    ]
}

const C_RING: &[&str] = &["outer", "left", "inner", "right"];

#[test]
fn a_sketch_whose_regions_are_the_stored_loops_differs_in_nothing() {
    let mut curves = rectangle();
    curves.push(("hole", circle([25.0, 15.0], 5.0)));
    assert_eq!(check(&curves, &[RECTANGLE, &["hole"]]), Ok(vec![]));
    assert_eq!(check(&c_ring(), &[C_RING]), Ok(vec![]));
}

#[test]
fn a_line_closing_the_inner_arc_of_a_c_ring_is_an_extra_region() {
    let mut curves = c_ring();
    curves.push(("chord", line([-5.0, 0.0], [5.0, 0.0])));
    assert_eq!(check(&curves, &[C_RING]), Ok(vec![Difference::Extra]));
}

#[test]
fn a_diagonal_of_the_rectangle_is_an_internal_edge() {
    let mut curves = rectangle();
    curves.push(("diagonal", line([0.0, 0.0], [50.0, 30.0])));
    assert_eq!(
        check(&curves, &[RECTANGLE]),
        Ok(vec![Difference::InternalEdge])
    );
}

#[test]
fn a_circle_inside_the_profile_that_it_leaves_out_is_a_hole() {
    let mut curves = rectangle();
    curves.push(("hole", circle([25.0, 15.0], 5.0)));
    assert_eq!(check(&curves, &[RECTANGLE]), Ok(vec![Difference::Hole]));
}

#[test]
fn a_rectangle_around_the_profile_is_an_extra_region_that_leaves_the_profile_out() {
    let mut curves = vec![("disc", circle([25.0, 15.0], 5.0))];
    curves.extend(rectangle());
    assert_eq!(
        check(&curves, &[&["disc"]]),
        Ok(vec![Difference::Extra, Difference::Hole])
    );
}

#[test]
fn a_square_inside_with_a_corner_on_the_profile_closes_regions_that_meet() {
    let mut curves = rectangle();
    let corners = [[0.0, 0.0], [20.0, 5.0], [25.0, 20.0], [5.0, 15.0]];
    for (index, key) in ["i0", "i1", "i2", "i3"].into_iter().enumerate() {
        curves.push((key, line(corners[index], corners[(index + 1) % 4])));
    }
    assert_eq!(
        check(&curves, &[RECTANGLE]),
        Ok(vec![Difference::LoopsMeet])
    );
}

#[test]
fn dangling_curves_and_bridges_close_nothing_and_are_dangling() {
    let mut curves = rectangle();
    curves.push(("stray", line([0.0, 0.0], [20.0, 10.0])));
    curves.push(("bridge", line([50.0, 0.0], [60.0, 0.0])));
    for (index, (from, to)) in [
        ([60.0, 0.0], [70.0, 0.0]),
        ([70.0, 0.0], [70.0, 10.0]),
        ([70.0, 10.0], [60.0, 0.0]),
    ]
    .into_iter()
    .enumerate()
    {
        curves.push((["t0", "t1", "t2"][index], line(from, to)));
    }
    let triangle: &[&str] = &["t0", "t1", "t2"];
    assert_eq!(
        check(&curves, &[RECTANGLE, triangle]),
        Ok(vec![Difference::Dangling])
    );
}

#[test]
fn a_stored_curve_the_sketch_leaves_out_is_a_missing_region() {
    let curves = rectangle()
        .into_iter()
        .filter(|(key, _)| *key != "l2")
        .collect::<Vec<_>>();
    assert_eq!(check(&curves, &[RECTANGLE]), Ok(vec![Difference::Missing]));
}

#[test]
fn a_sketch_without_stored_loops_or_with_an_ellipse_is_not_compared() {
    let mut curves = rectangle();
    curves.push(("chord", line([0.0, 0.0], [50.0, 30.0])));
    assert_eq!(check(&curves, &[]), Err(Unchecked::NoStoredLoop));
    curves.push((
        "ellipse",
        PlanarCurve::Ellipse {
            center: at(25.0, 15.0),
            major: cadmpeg_ir::units::UnitVector2::new([1.0, 0.0]).unwrap(),
            radii: [
                PositiveLength::new(4.0).unwrap(),
                PositiveLength::new(2.0).unwrap(),
            ],
            range: None,
        },
    ));
    assert_eq!(check(&curves, &[RECTANGLE]), Err(Unchecked::CurveKind));
}

#[test]
fn a_sketch_of_points_only_or_a_zero_sweep_arc_is_not_compared() {
    assert_eq!(check(&[], &[RECTANGLE]), Err(Unchecked::NoProfileCurve));
    let mut curves = rectangle();
    curves.push(("flat", arc(5.0, 1.0, 1.0)));
    assert_eq!(check(&curves, &[RECTANGLE]), Err(Unchecked::Unplaced));
}

#[test]
fn a_block_instance_is_skipped() {
    use cadmpeg_ir::design::ops::sketch::{
        BlockInstance, EntityDefinition, EntityForm, SketchEntity,
    };
    use cadmpeg_ir::design::options::NativeOptions;
    let entity = SketchEntity {
        id: id("instance"),
        sketch: sketch(),
        definition: EntityDefinition::Defined {
            form: Box::new(EntityForm::BlockInstance(BlockInstance {
                block: sketch(),
                angle: None,
                scale: None,
                placement: None,
            })),
            solved: None,
        },
        roles: Vec::new(),
        construction: None,
        centerline: None,
        native: None,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
        native_ref: None,
    };
    assert_eq!(
        super::curves(&sketch(), std::slice::from_ref(&entity)),
        Err(Unchecked::BlockInstance)
    );
    let mut entities = vec![entity];
    for (key, curve) in rectangle() {
        entities.push(SketchEntity {
            id: id(key),
            sketch: sketch(),
            definition: EntityDefinition::Defined {
                form: Box::new(EntityForm::Instanced {
                    instance: id("instance"),
                    of: id(key),
                }),
                solved: Some(curve),
            },
            roles: Vec::new(),
            construction: None,
            centerline: None,
            native: None,
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
            native_ref: None,
        });
    }
    let curves = super::curves(&sketch(), &entities).unwrap();
    let stored = vec![RECTANGLE.iter().map(|key| id(key)).collect()];
    assert_eq!(compare(&sketch(), &stored, &curves), Ok(vec![]));
}

#[test]
fn a_second_copy_of_a_stored_curve_is_a_duplicate() {
    let mut curves = rectangle();
    curves.push(("hole", circle([25.0, 15.0], 5.0)));
    curves.push(("copy", circle([25.0, 15.0], 5.0)));
    assert_eq!(
        check(&curves, &[RECTANGLE, &["hole"]]),
        Ok(vec![Difference::Duplicate])
    );
    let mut curves = rectangle();
    curves.push(("copy", line([50.0, 30.0], [0.0, 30.0])));
    assert_eq!(
        check(&curves, &[RECTANGLE]),
        Ok(vec![Difference::Duplicate])
    );
}

/// The stored profile holds the circle twice: two stored curves that repeat
/// each other differ in nothing from the stored profile.
#[test]
fn stored_curves_that_repeat_each_other_differ_in_nothing() {
    let mut curves = rectangle();
    curves.push(("hole", circle([25.0, 15.0], 5.0)));
    curves.push(("again", circle([25.0, 15.0], 5.0)));
    assert_eq!(
        check(&curves, &[RECTANGLE, &["hole"], &["again"]]),
        Ok(vec![])
    );
}

/// A line along the bottom edge from its middle to past the corner: the
/// part along the edge repeats it, and the part past the corner dangles.
#[test]
fn a_line_along_part_of_a_stored_curve_repeats_that_part() {
    let mut curves = rectangle();
    curves.push(("along", line([25.0, 0.0], [70.0, 0.0])));
    assert_eq!(
        check(&curves, &[RECTANGLE]),
        Ok(vec![Difference::Duplicate, Difference::Dangling])
    );
}

/// Two circles joined by the two lines that touch both: the stored profile
/// is the circles, and the lines and the circles also bound the web between
/// them.
#[test]
fn lines_that_end_on_circles_close_a_region_through_them() {
    let curves = vec![
        ("hub", circle([0.0, 0.0], 10.0)),
        ("eye", circle([100.0, 0.0], 10.0)),
        ("upper", line([0.0, 10.0], [100.0, 10.0])),
        ("lower", line([0.0, -10.0], [100.0, -10.0])),
    ];
    assert_eq!(
        check(&curves, &[&["hub"], &["eye"]]),
        Ok(vec![Difference::Extra])
    );
}

#[test]
fn a_line_ending_mid_span_on_two_edges_is_an_internal_edge() {
    let mut curves = rectangle();
    curves.push(("split", line([25.0, 0.0], [25.0, 30.0])));
    assert_eq!(
        check(&curves, &[RECTANGLE]),
        Ok(vec![Difference::InternalEdge])
    );
}

/// A line across the rectangle and past both sides: the part inside splits
/// it, and the parts outside dangle.
#[test]
fn a_line_crossing_the_profile_is_cut_where_it_crosses() {
    let mut curves = rectangle();
    curves.push(("across", line([-10.0, 15.0], [60.0, 15.0])));
    assert_eq!(
        check(&curves, &[RECTANGLE]),
        Ok(vec![Difference::InternalEdge, Difference::Dangling])
    );
}

/// The top edge has state `0`, as do a second copy of the bottom edge and
/// a rectangle around the profile: the profile closes only through the top
/// edge, so every curve of state `0` of the sketch is needed. Where the top
/// edge has state `1`, none is.
#[test]
fn state_zero_curves_are_needed_where_live_curves_close_only_through_them() {
    let rectangle = rectangle();
    let outer = [[-10.0, -10.0], [60.0, -10.0], [60.0, 40.0], [-10.0, 40.0]];
    let mut zero = vec![("copy", line([0.0, 0.0], [50.0, 0.0]))];
    for index in 0..4 {
        zero.push((
            ["o0", "o1", "o2", "o3"][index],
            line(outer[index], outer[(index + 1) % 4]),
        ));
    }
    let mut with_top = zero.clone();
    with_top.push(("l2", rectangle[2].1.clone()));
    let keyed = |curves: &[(&str, PlanarCurve)]| {
        curves
            .iter()
            .map(|(key, curve)| (id(key), curve.clone()))
            .collect::<Vec<_>>()
    };
    let open = keyed(
        &rectangle
            .iter()
            .filter(|(key, _)| *key != "l2")
            .cloned()
            .collect::<Vec<_>>(),
    );
    let (closed, zero, with_top) = (keyed(&rectangle), keyed(&zero), keyed(&with_top));
    let all = map(&with_top).keys().copied().collect::<HashSet<_>>();
    assert_eq!(needed(&sketch(), &map(&open), &map(&with_top)), all);
    assert_eq!(
        needed(&sketch(), &map(&closed), &map(&zero)),
        HashSet::new()
    );
    assert_eq!(
        needed(&sketch(), &HashMap::new(), &map(&with_top)),
        HashSet::new()
    );
}

#[test]
fn stored_regions_keep_holes_with_their_nearest_outer_boundary() {
    let rings = [
        (id("outer"), circle([0.0, 0.0], 10.0)),
        (id("hole"), circle([0.0, 0.0], 7.0)),
        (id("island"), circle([0.0, 0.0], 4.0)),
        (id("island-hole"), circle([0.0, 0.0], 2.0)),
        (id("other"), circle([25.0, 0.0], 5.0)),
    ];
    let loops = rings
        .iter()
        .rev()
        .map(|(id, _)| vec![id.clone()])
        .collect::<Vec<_>>();
    let regions =
        super::stored_regions(&sketch(), &loops, &map(&rings)).expect("disjoint closed boundaries");
    let boundaries = regions
        .iter()
        .map(|region| {
            (
                &region.outer[0].entity,
                region
                    .holes
                    .iter()
                    .map(|hole| &hole[0].entity)
                    .collect::<Vec<_>>(),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        boundaries,
        vec![
            (&rings[4].0, vec![]),
            (&rings[2].0, vec![&rings[3].0]),
            (&rings[0].0, vec![&rings[1].0]),
        ]
    );
}

/// The whole chains of `curves` by their keys.
fn chains(curves: &[(&str, PlanarCurve)]) -> Option<Vec<Vec<String>>> {
    let ids = curves
        .iter()
        .map(|(key, curve)| (id(key), curve.clone()))
        .collect::<Vec<_>>();
    let curves = map(&ids);
    let arrangement = arrange(&sketch(), &curves, |_| false).expect("an arrangement");
    whole_chains(&arrangement, &curves).map(|chains| {
        chains
            .iter()
            .map(|chain| {
                let keys = chain.iter().map(|id| id.as_str().rsplit('#').next());
                keys.map(|key| key.unwrap_or_default().to_owned()).collect()
            })
            .collect()
    })
}

#[test]
fn the_whole_chains_are_the_rectangle_and_the_circles_in_it() {
    let mut curves = rectangle();
    curves.push(("c0", circle([25.0, 15.0], 8.0)));
    curves.push(("c1", circle([25.0, 15.0], 4.0)));
    let mut chains = chains(&curves).expect("closed disjoint chains");
    assert_eq!(
        chains.iter().map(Vec::len).collect::<Vec<_>>(),
        [1, 1, 4],
        "the chains stand by their first curve"
    );
    let rectangle = chains.pop().expect("three chains");
    assert_eq!(rectangle[0], "l0");
    assert!(matches!(rectangle[2].as_str(), "l2"), "{rectangle:?}");
}

#[test]
fn open_crossing_or_touching_curves_are_no_whole_chains() {
    let mut open = rectangle();
    open.pop();
    assert_eq!(chains(&open), None, "open");
    let mut crossing = rectangle();
    crossing.push(("x", line([-5.0, 15.0], [55.0, 15.0])));
    assert_eq!(chains(&crossing), None, "crossing");
    let circles = [
        ("c0", circle([0.0, 0.0], 5.0)),
        ("c1", circle([6.0, 0.0], 5.0)),
    ];
    assert_eq!(chains(&circles), None, "intersecting circles");
    let mut repeated = rectangle();
    repeated.push(("twin", line([0.0, 0.0], [50.0, 0.0])));
    assert_eq!(chains(&repeated), None, "a repeated curve");
}

#[test]
fn a_profile_that_the_sketch_holds_no_curve_of_is_only_missing() {
    assert_eq!(
        check(&rectangle(), &[&["hole"]]),
        Ok(vec![Difference::Missing])
    );
}

/// More curves than an arrangement holds.
const MANY_CURVES: usize = 2049;

#[test]
fn state_zero_curves_of_a_sketch_too_large_to_compare_are_needed() {
    let many = (0..MANY_CURVES)
        .map(|index| {
            let at = f64::from(u32::try_from(index).unwrap());
            (id(&format!("c{index}")), circle([3.0 * at, 0.0], 1.0))
        })
        .collect::<Vec<_>>();
    let zero = [(id("zero"), circle([0.0, 9.0], 1.0))];
    let all = map(&zero).keys().copied().collect::<HashSet<_>>();
    assert_eq!(needed(&sketch(), &map(&many), &map(&zero)), all);
    assert_eq!(
        needed(&sketch(), &map(&many[..4]), &map(&zero)),
        HashSet::new()
    );
}

#[test]
fn a_stored_loop_that_runs_parts_of_curves_bounds_the_one_face_inside_it() {
    let ids = [
        ("bottom", line([0.0, 0.0], [20.0, 0.0])),
        ("right", line([20.0, 0.0], [20.0, 10.0])),
        ("top", line([20.0, 10.0], [0.0, 10.0])),
        ("left", line([0.0, 10.0], [0.0, 0.0])),
        ("across", line([8.0, -2.0], [8.0, 12.0])),
    ]
    .into_iter()
    .map(|(key, curve)| (id(key), curve))
    .collect::<Vec<_>>();
    let curves = map(&ids);
    let stored = vec![vec![id("bottom"), id("across"), id("top"), id("left")]];

    let regions = bounded_regions(&sketch(), &stored, &curves).expect("the loop bounds a face");
    let [region] = regions.as_slice() else {
        panic!("one region: {regions:?}");
    };
    assert!(region.holes.is_empty());
    assert_eq!(region.outer.len(), 4);
    for side in ["bottom", "top", "across"] {
        let usage = region
            .outer
            .iter()
            .find(|usage| usage.entity == id(side))
            .expect("the side bounds the region");
        assert!(usage.fragment.is_some(), "{side} runs a piece of its curve");
    }
    let left = region.outer.iter().find(|usage| usage.entity == id("left"));
    assert!(left.is_some_and(|usage| usage.fragment.is_none()));
}
