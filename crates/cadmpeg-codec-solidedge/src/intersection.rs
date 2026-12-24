// SPDX-License-Identifier: Apache-2.0
//! Exact analytic sections selected by Parasolid support references.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::analytic::{CircleCurve, EllipseCurve, LineCurve, PlaneSurface};
use cadmpeg_ir::geometry::section::{
    plane_cone, plane_cylinder, plane_plane, plane_sphere, CylinderSection, CylinderSectionLimits,
};
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::units::UnitVector3;
use cadmpeg_parasolid::records::primary::Node;

use crate::geometry::{self, Nodes};

const EPS_PLANAR_SUPPORT_MM: f64 = 1.0e-9;

/// Sine of the largest angle at which two unit directions count as parallel,
/// and cosine of the largest deviation from a right angle at which a plane
/// normal counts as perpendicular to a cylinder axis.
const EPS_PARALLEL: f64 = 1.0e-9;

/// Largest distance between a cylinder and a plane at which the two touch, as a
/// part of the radius.
const EPS_CONTACT: f64 = 1.0e-9;

const CYLINDER_SECTION: CylinderSectionLimits = CylinderSectionLimits {
    parallel: EPS_PARALLEL,
    perpendicular: EPS_PARALLEL,
    contact: EPS_CONTACT,
};

const MM_PER_METRE: f64 = cadmpeg_ir::scalar::Magnification::MILLIMETERS_PER_METER.get();

/// Whether both ends of an edge invert on a NURBS section within `tolerance`.
/// A section of another form, or an edge without vertices, is not tested.
pub(crate) fn reaches_vertices(
    ctx: &DecodeContext<'_>,
    curve: &CurveGeometry,
    ends: Option<[Point3; 2]>,
    tolerance: f64,
) -> Result<bool, CodecError> {
    let (CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)), Some(ends)) = (curve, ends)
    else {
        return Ok(true);
    };
    let mut seed = cadmpeg_ir::eval::nurbs_curve_parameter_domain(curve)
        .map_or(0.0, |domain| domain.endpoints()[0]);
    for point in ends {
        let Some(parameter) =
            cadmpeg_ir::eval::nurbs_curve_parameter_near_point(ctx, curve, point, tolerance, seed)?
        else {
            return Ok(false);
        };
        seed = parameter.get();
    }
    Ok(true)
}

pub(crate) fn support_kinds(nodes: &Nodes<'_>, node: Node<'_>) -> Vec<u16> {
    if node.kind() == cadmpeg_parasolid::records::node_type::SP_CURVE {
        return node
            .pointer("surface")
            .and_then(|index| nodes.get(&index))
            .map(|support| vec![support.kind()])
            .unwrap_or_default();
    }
    node.pointer_array::<2>("surface")
        .into_iter()
        .flatten()
        .filter_map(|index| nodes.get(&index).map(Node::kind))
        .collect()
}

pub(crate) fn planar_nurbs_support(nodes: &Nodes<'_>, node: Node<'_>) -> bool {
    node.pointer_array::<2>("surface")
        .into_iter()
        .flatten()
        .filter_map(|index| nodes.get(&index).copied())
        .filter(|support| support.kind() == cadmpeg_parasolid::records::node_type::B_SURFACE)
        .filter_map(|support| geometry::surface(nodes, support))
        .any(|surface| surface.solved().and_then(plane_support).is_some())
}

pub(crate) fn nurbs_isoline(
    ctx: &DecodeContext<'_>,
    nodes: &Nodes<'_>,
    node: Node<'_>,
) -> Result<Option<CurveGeometry>, CodecError> {
    let Some(supports) = node.pointer_array::<2>("surface") else {
        return Ok(None);
    };
    let surfaces = supports.map(|index| {
        nodes
            .get(&index)
            .copied()
            .and_then(|node| geometry::surface(nodes, node))
    });
    let [Some(SurfaceGeometry::Solved(first)), Some(SurfaceGeometry::Solved(second))] = surfaces
    else {
        return Ok(None);
    };
    let ((SolvedSurfaceGeometry::Plane(plane), SolvedSurfaceGeometry::Nurbs(surface))
    | (SolvedSurfaceGeometry::Nurbs(surface), SolvedSurfaceGeometry::Plane(plane))) =
        (&first, &second)
    else {
        return Ok(None);
    };
    let Ok(witnesses) = chart_direction(nodes, node) else {
        return Ok(None);
    };
    Ok(crate::isocurve::interior(ctx, plane, surface, witnesses)?
        .map(|curve| CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve))))
}

pub(crate) fn curve(nodes: &Nodes<'_>, node: Node<'_>) -> Result<CurveGeometry, &'static str> {
    let supports = node
        .pointer_array::<2>("surface")
        .ok_or("support references are absent")?;
    let [first, second] = supports.map(|index| nodes.get(&index).copied());
    let [Some(first), Some(second)] = [first, second] else {
        return Err("support references do not resolve");
    };
    let support_reversed =
        (first.char("sense") == Some(b'-')) != (second.char("sense") == Some(b'-'));
    let [Some(SurfaceGeometry::Solved(first)), Some(SurfaceGeometry::Solved(second))] = [
        geometry::surface(nodes, first),
        geometry::surface(nodes, second),
    ] else {
        return Err("support carriers are unsupported");
    };
    let witnesses = chart_direction(nodes, node).ok();
    let mut geometry = solve_supports(&first, &second, witnesses)?;
    if witnesses.is_none() && support_reversed {
        match &mut geometry {
            SolvedCurveGeometry::Line(curve) => curve.reverse_parameterization(),
            SolvedCurveGeometry::Circle(curve) => curve.reverse_parameterization(),
            SolvedCurveGeometry::Ellipse(curve) => curve.reverse_parameterization(),
            _ => return Err("section parameter reversal is unsupported"),
        }
    }
    Ok(CurveGeometry::Solved(geometry))
}

fn chart_direction(nodes: &Nodes<'_>, node: Node<'_>) -> Result<[Point3; 2], &'static str> {
    let chart_index = node.pointer("chart").ok_or("chart reference is absent")?;
    let chart = nodes
        .get(&chart_index)
        .ok_or("chart reference does not resolve")?;
    let scale = chart.real("base_scale").ok_or("chart scale is absent")?;
    if chart.is_null("base_scale") == Some(true) || !scale.is_finite() || scale == 0.0 {
        return Err("chart scale is invalid");
    }
    let chart_points = chart.hvec_points("hvec").ok_or("chart points are absent")?;
    let points: Option<Vec<_>> = chart_points
        .iter()
        .map(|p| {
            cadmpeg_ir::units::FinitePoint3::new(Point3::new(
                p[0] * MM_PER_METRE,
                p[1] * MM_PER_METRE,
                p[2] * MM_PER_METRE,
            ))
            .map(cadmpeg_ir::units::FinitePoint3::get)
        })
        .collect();
    let points = points.ok_or("chart points are nonfinite")?;
    let start = *points.first().ok_or("chart is empty")?;
    let next = *points
        .iter()
        .skip(1)
        .find(|point| **point != start)
        .ok_or("chart has no parameter direction")?;
    Ok(if scale > 0.0 {
        [start, next]
    } else {
        [next, start]
    })
}

pub(crate) fn frame_from_chart(nodes: &Nodes<'_>, node: Node<'_>) -> bool {
    chart_direction(nodes, node).is_ok()
}

fn solve_supports(
    first: &SolvedSurfaceGeometry,
    second: &SolvedSurfaceGeometry,
    points: Option<[Point3; 2]>,
) -> Result<SolvedCurveGeometry, &'static str> {
    let (plane, other) = if let Some(plane) = plane_support(first) {
        (plane, second)
    } else {
        let mut plane = plane_support(second).ok_or("supports have no planar carrier")?;
        if points.is_none() {
            plane = PlaneSurface::try_new(
                plane.origin().get(),
                plane.frame().axis().as_raw().scale(-1.0),
                *plane.frame().reference().as_raw(),
            )
            .map_err(|_| "support plane frame is invalid")?;
        }
        (plane, first)
    };
    section(&plane, other, points).ok_or(if points.is_some() {
        "planar support section is unsupported"
    } else {
        "planar support section needs chart witnesses"
    })
}

fn plane_support(surface: &SolvedSurfaceGeometry) -> Option<PlaneSurface> {
    match surface {
        SolvedSurfaceGeometry::Plane(plane) => Some(*plane),
        SolvedSurfaceGeometry::Nurbs(surface) => {
            let plane = planar_poles(&surface.poles())?;
            let origin = surface.pole(0, 0)?.get();
            let u = (1..surface.u_count())
                .filter_map(|index| surface.pole(index, 0))
                .map(|point| point.get().vector_from(origin))
                .max_by(|first, second| first.norm().total_cmp(&second.norm()))?;
            let v = (1..surface.v_count())
                .filter_map(|index| surface.pole(0, index))
                .map(|point| point.get().vector_from(origin))
                .max_by(|first, second| first.norm().total_cmp(&second.norm()))?;
            let normal = if surface.normal_reversed() {
                u.cross(v).scale(-1.0)
            } else {
                u.cross(v)
            };
            if plane.frame().axis().as_raw().dot(normal) < 0.0 {
                PlaneSurface::try_new(
                    plane.origin().get(),
                    plane.frame().axis().as_raw().scale(-1.0),
                    *plane.frame().reference().as_raw(),
                )
                .ok()
            } else {
                Some(plane)
            }
        }
        _ => None,
    }
}

fn planar_poles(points: &[cadmpeg_ir::units::FinitePoint3]) -> Option<PlaneSurface> {
    let origin = points.first()?.get();
    let direction = points
        .iter()
        .map(|point| point.get().vector_from(origin))
        .max_by(|first, second| first.norm().total_cmp(&second.norm()))?;
    let reference = UnitVector3::normalized(direction)?;
    let cross = points
        .iter()
        .map(|point| reference.as_raw().cross(point.get().vector_from(origin)))
        .max_by(|first, second| first.norm().total_cmp(&second.norm()))?;
    let normal = UnitVector3::normalized(cross)?;
    if points.iter().any(|point| {
        point.get().vector_from(origin).dot(*normal.as_raw()).abs() > EPS_PLANAR_SUPPORT_MM
    }) {
        return None;
    }
    PlaneSurface::try_new(origin, *normal.as_raw(), *reference.as_raw()).ok()
}

fn oriented_normal(normal: UnitVector3, center: Point3, points: [Point3; 2]) -> UnitVector3 {
    let turn = points[0]
        .vector_from(center)
        .cross(points[1].vector_from(center));
    along(normal, turn)
}

/// `direction`, or its opposite where that one runs along `witness`.
fn along(direction: UnitVector3, witness: Vector3) -> UnitVector3 {
    if witness.dot(*direction.as_raw()) < 0.0 {
        direction.negated()
    } else {
        direction
    }
}

fn section(
    plane: &PlaneSurface,
    other: &SolvedSurfaceGeometry,
    points: Option<[Point3; 2]>,
) -> Option<SolvedCurveGeometry> {
    let normal = *plane.frame().axis();
    let cutting = (plane.origin().get(), normal);
    let turned = |center: Point3| {
        *points
            .map_or(normal, |points| oriented_normal(normal, center, points))
            .as_raw()
    };
    match other {
        SolvedSurfaceGeometry::Cylinder(cylinder) => {
            let axis = *cylinder.frame().axis();
            let radius = cylinder.radius().get();
            match plane_cylinder(
                cutting,
                (cylinder.origin().get(), axis),
                radius,
                CYLINDER_SECTION,
            )? {
                CylinderSection::Rulings { middle, across } => {
                    let points = points?;
                    let [first, second] = [1.0, -1.0].map(|side| middle.translated(across, side));
                    let radial_distance = |ruling: Point3| {
                        axis.perpendicular_part(points[0].vector_from(ruling))
                            .norm()
                    };
                    let origin = if radial_distance(first) <= radial_distance(second) {
                        first
                    } else {
                        second
                    };
                    let direction = along(axis, points[1].vector_from(points[0]));
                    LineCurve::try_new(origin, *direction.as_raw())
                        .ok()
                        .map(SolvedCurveGeometry::Line)
                }
                CylinderSection::Circle { center } => {
                    let reference = UnitVector3::normalized(
                        normal.perpendicular_part(*cylinder.frame().reference().as_raw()),
                    )?;
                    CircleCurve::try_new(center, turned(center), *reference.as_raw(), radius)
                        .ok()
                        .map(SolvedCurveGeometry::Circle)
                }
                CylinderSection::Ellipse {
                    center,
                    major_direction,
                    major_radius,
                } => EllipseCurve::try_new(
                    center,
                    turned(center),
                    *major_direction.as_raw(),
                    major_radius,
                    radius,
                )
                .ok()
                .map(SolvedCurveGeometry::Ellipse),
            }
        }
        SolvedSurfaceGeometry::Cone(cone) => {
            let points = points?;
            let mut curve = plane_cone(cutting, cone, EPS_PARALLEL)?;
            let backward = |center: Point3| oriented_normal(normal, center, points) != normal;
            match &mut curve {
                SolvedCurveGeometry::Circle(circle) => {
                    if backward(circle.center().get()) {
                        circle.reverse_parameterization();
                    }
                }
                SolvedCurveGeometry::Ellipse(ellipse) => {
                    if backward(ellipse.center().get()) {
                        ellipse.reverse_parameterization();
                    }
                }
                _ => return None,
            }
            Some(curve)
        }
        SolvedSurfaceGeometry::Sphere(sphere) => {
            let (center, radius) =
                plane_sphere(cutting, sphere.center().get(), sphere.radius().get())?;
            CircleCurve::try_new(
                center,
                turned(center),
                *plane.frame().reference().as_raw(),
                radius,
            )
            .ok()
            .map(SolvedCurveGeometry::Circle)
        }
        SolvedSurfaceGeometry::Plane(second) => {
            let mut line = plane_plane(
                cutting,
                (second.origin().get(), *second.frame().axis()),
                EPS_PARALLEL,
            )?;
            if points.is_some_and(|points| {
                let direction = line.direction();
                along(direction, points[1].vector_from(points[0])) != direction
            }) {
                line.reverse_parameterization();
            }
            Some(SolvedCurveGeometry::Line(line))
        }
        SolvedSurfaceGeometry::Nurbs(surface) => {
            crate::isocurve::section(plane, surface, points?).map(SolvedCurveGeometry::Nurbs)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{planar_poles, plane_support, section, solve_supports};
    use cadmpeg_ir::geometry::analytic::{ConeSurface, CylinderSurface, PlaneSurface};
    use cadmpeg_ir::geometry::SolvedCurveGeometry;
    use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
    use cadmpeg_ir::math::{Point3, Vector3};

    const EPS_SECTION_RADIUS: f64 = 1.0e-12;
    const EPS_SECTION_LOCATION: f64 = 1.0e-12;

    fn cylinder() -> SolvedSurfaceGeometry {
        SolvedSurfaceGeometry::Cylinder(
            CylinderSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                2.0,
            )
            .expect("cylinder"),
        )
    }

    #[test]
    fn inclined_plane_cuts_a_cylinder_in_an_ellipse() {
        let diagonal = std::f64::consts::FRAC_1_SQRT_2;
        let plane = PlaneSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(diagonal, 0.0, diagonal),
            Vector3::new(0.0, 1.0, 0.0),
        )
        .expect("plane");
        let curve = section(
            &plane,
            &cylinder(),
            Some([Point3::new(-2.0, 0.0, 2.0), Point3::new(0.0, 2.0, 0.0)]),
        )
        .expect("ellipse section");
        let SolvedCurveGeometry::Ellipse(ellipse) = curve else {
            panic!("ellipse section");
        };
        assert!(
            (ellipse.major_radius().get() - 2.0 * std::f64::consts::SQRT_2).abs()
                < EPS_SECTION_RADIUS
        );
        assert!((ellipse.minor_radius().get() - 2.0).abs() < EPS_SECTION_RADIUS);
    }

    #[test]
    fn a_plane_across_a_cone_cuts_an_ellipse_that_runs_with_the_chart() {
        let cone = SolvedSurfaceGeometry::Cone(
            ConeSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                2.0,
                1.0,
                std::f64::consts::FRAC_PI_4,
            )
            .expect("cone"),
        );
        let plane = PlaneSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(-0.6, 0.0, 0.8),
            Vector3::new(0.0, 1.0, 0.0),
        )
        .expect("plane");
        // The plane meets the cone at x = 8 and x = -8/7 where y is zero.
        let ends = [Point3::new(8.0, 0.0, 6.0), Point3::new(0.0, 2.0, 0.0)];
        for (points, sense) in [(ends, 1.0), ([ends[1], ends[0]], -1.0)] {
            let Some(SolvedCurveGeometry::Ellipse(ellipse)) = section(&plane, &cone, Some(points))
            else {
                panic!("ellipse section");
            };
            let center = Point3::new(24.0 / 7.0, 0.0, 18.0 / 7.0);
            assert!(ellipse.center().get().distance(center) < EPS_SECTION_LOCATION);
            assert!((ellipse.major_radius().get() - 40.0 / 7.0).abs() < EPS_SECTION_RADIUS);
            assert_eq!(
                ellipse.frame().axis().as_raw().z.signum(),
                sense,
                "the ellipse runs from the first point of the chart to the next one"
            );
        }
        assert!(section(&plane, &cone, None).is_none());
    }

    #[test]
    fn parallel_plane_uses_the_chart_to_select_a_generator() {
        let plane = PlaneSurface::try_new(
            Point3::new(0.0, 1.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .expect("plane");
        let start = Point3::new(3.0f64.sqrt(), 1.0, 0.0);
        let curve = section(
            &plane,
            &cylinder(),
            Some([start, Point3::new(start.x, start.y, 1.0)]),
        )
        .expect("line section");
        let SolvedCurveGeometry::Line(line) = curve else {
            panic!("line section");
        };
        assert!(line.origin().get().distance(start) < EPS_SECTION_LOCATION);
    }
    #[test]
    fn near_parallel_plane_gives_a_generator_line() {
        let tilt = 1.0e-12_f64;
        let norm = (1.0 + tilt * tilt).sqrt();
        let plane = PlaneSurface::try_new(
            Point3::new(0.0, 1.0, 0.0),
            Vector3::new(0.0, 1.0 / norm, tilt / norm),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .expect("plane");
        let start = Point3::new(3.0f64.sqrt(), 1.0, 0.0);
        let curve = section(
            &plane,
            &cylinder(),
            Some([start, Point3::new(start.x, start.y, 1.0)]),
        )
        .expect("line section");
        assert!(matches!(curve, SolvedCurveGeometry::Line(_)));
    }

    #[test]
    fn near_parallel_planes_have_no_section_line() {
        let tilt = 1.0e-12_f64;
        let norm = (1.0 + tilt * tilt).sqrt();
        let first = PlaneSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .expect("plane");
        let second = SolvedSurfaceGeometry::Plane(
            PlaneSurface::try_new(
                Point3::new(0.0, 0.0, 1.0),
                Vector3::new(tilt / norm, 0.0, 1.0 / norm),
                Vector3::new(1.0 / norm, 0.0, -tilt / norm),
            )
            .expect("plane"),
        );
        assert!(section(&first, &second, None).is_none());
    }
    #[test]
    fn planar_support_requires_all_poles_on_one_plane() {
        let mut poles = [
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(2.0, 0.0, 0.0),
            Point3::new(0.0, 3.0, 0.0),
            Point3::new(2.0, 3.0, 0.0),
        ]
        .map(|point| cadmpeg_ir::units::FinitePoint3::new(point).expect("finite pole"));
        assert!(planar_poles(&poles).is_some());
        poles[3] =
            cadmpeg_ir::units::FinitePoint3::new(Point3::new(2.0, 3.0, 1.0)).expect("finite pole");
        assert!(planar_poles(&poles).is_none());
    }
    #[test]
    fn collinear_leading_poles_preserve_a_planar_support() {
        let poles = [
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(1.0, 2.0, 3.0),
            Point3::new(3.0, 6.0, 9.0),
            Point3::new(4.0, 1.0, 0.0),
            Point3::new(5.0, 3.0, 3.0),
        ]
        .map(|point| cadmpeg_ir::units::FinitePoint3::new(point).expect("finite pole"));
        assert!(planar_poles(&poles).is_some());
    }
    #[test]
    fn absent_chart_uses_ordered_support_normals_for_an_exact_circle() {
        let plane = SolvedSurfaceGeometry::Plane(
            PlaneSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .expect("plane"),
        );
        let cylinder = cylinder();
        let first = solve_supports(&plane, &cylinder, None).expect("circle");
        let second = solve_supports(&cylinder, &plane, None).expect("circle");
        let (SolvedCurveGeometry::Circle(first), SolvedCurveGeometry::Circle(second)) =
            (first, second)
        else {
            panic!("a plane across the axis cuts a circle");
        };
        assert!((first.radius().get() - 2.0).abs() < EPS_SECTION_RADIUS);
        assert!((second.radius().get() - 2.0).abs() < EPS_SECTION_RADIUS);
        assert!(
            first
                .frame()
                .axis()
                .as_raw()
                .dot(*second.frame().axis().as_raw())
                < 0.0
        );
    }
    #[test]
    fn planar_nurbs_support_keeps_its_parameter_normal() {
        use cadmpeg_ir::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
        for reversed in [false, true] {
            let surface = NurbsSurface::from_lanes(
                NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
                NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
                NurbsSurfaceLanes::new(
                    vec![
                        vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 1.0, 0.0)],
                        vec![Point3::new(1.0, 0.0, 0.0), Point3::new(1.0, 1.0, 0.0)],
                    ],
                    None::<Vec<Vec<f64>>>,
                ),
                reversed,
            )
            .expect("bilinear plane");
            let plane = plane_support(&SolvedSurfaceGeometry::Nurbs(surface)).expect("plane");
            let expected = Vector3::new(0.0, 0.0, if reversed { -1.0 } else { 1.0 });
            assert!(plane.frame().axis().as_raw().dot(expected) > 0.0);
        }
    }
}
