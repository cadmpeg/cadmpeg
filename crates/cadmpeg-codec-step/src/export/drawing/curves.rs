// SPDX-License-Identifier: Apache-2.0
//! The curves and texts that a sheet or a view draws.

use cadmpeg_ir::drawings::DrawingCurveGeometry;
use cadmpeg_ir::geometry::pcurve::{PcurveGeometry, PcurveNurbs};
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::{Angle, PositiveReal};
use cadmpeg_ir::units::FiniteVector;

use super::{PlannedView, Writer};
use crate::geometry;
use crate::writer::{refs, Emitter, Ref};

impl<'a> Writer<'_, 'a> {
    /// The curves of a view. They are in the units of the sheet.
    pub(super) fn curves(&mut self, planned: &PlannedView<'a>) -> Vec<Ref> {
        let scale = planned.scale.map_or(1.0, PositiveReal::get);
        let mut items = Vec::new();
        for drawn in &planned.view.curves {
            let Some(curve) = curve(&mut self.b.emitter, &drawn.geometry, scale) else {
                self.charges
                    .reduced(planned.drawing, "a curve that STEP cannot state");
                continue;
            };
            if drawn.visibility.is_some() || drawn.displayed.is_some() || drawn.source.is_some() {
                let what = "whether a curve is hidden, is displayed, and where it comes from";
                self.charges.reduced(planned.drawing, what);
            }
            let curve = occurrence(&mut self.b.emitter, "ANNOTATION_CURVE_OCCURRENCE", curve);
            items.push(curve);
        }
        items
    }
}

/// An annotation occurrence, which ISO 10303-46 requires to be a geometric
/// representation item also, and so a complex instance.
pub(super) fn occurrence(e: &mut Emitter, entity: &'static str, item: Ref) -> Ref {
    let style = e.emit_interned("PRESENTATION_STYLE_ASSIGNMENT", "(NULL_STYLE(.NULL.))");
    let first = format!("{entity}() ANNOTATION_OCCURRENCE()");
    e.emit_raw(
        entity,
        &format!(
            "({first} GEOMETRIC_REPRESENTATION_ITEM() REPRESENTATION_ITEM('') STYLED_ITEM(({style}),{item}))"
        ),
    )
}

/// The curve `geometry`, `scale` times its size.
pub(super) fn curve(e: &mut Emitter, geometry: &DrawingCurveGeometry, scale: f64) -> Option<Ref> {
    let scaled = |point: &FiniteVector<2>| {
        let [x, y] = *point.as_raw();
        Point2::new(x * scale, y * scale)
    };
    let polyline = |e: &mut Emitter, points: &[&FiniteVector<2>]| {
        let points = points
            .iter()
            .map(|point| geometry::point2(e, scaled(point)))
            .collect::<Vec<_>>();
        e.emit("POLYLINE", &format!("'',{}", refs(&points)))
    };
    Some(match geometry {
        DrawingCurveGeometry::Line { start, end } => polyline(e, &[start, end]),
        DrawingCurveGeometry::Polyline { points } => {
            polyline(e, &points.iter().collect::<Vec<_>>())
        }
        DrawingCurveGeometry::Circle { center, radius } => {
            circle(e, scaled(center), radius.get() * scale)
        }
        DrawingCurveGeometry::Arc {
            center,
            radius,
            start,
            middle,
            end,
        } => {
            let basis = circle(e, scaled(center), radius.get() * scale);
            let trims = [start, end].map(|point| geometry::point2(e, scaled(point)));
            let [[sx, sy], [mx, my], [ex, ey]] = [start, middle, end].map(|point| *point.as_raw());
            let forward = (mx - sx) * (ey - my) - (my - sy) * (ex - mx) > 0.0;
            trimmed(
                e,
                basis,
                trims.map(|point| point.to_string()),
                forward,
                ".CARTESIAN.",
            )
        }
        DrawingCurveGeometry::Ellipse {
            center,
            major,
            radii,
            range,
        } => {
            let placement = geometry::placement2(
                e,
                scaled(center),
                Some({
                    let [x, y] = major.get();
                    Point2::new(x, y)
                }),
            );
            let [along, across] = radii.map(|radius| Emitter::real(radius.get() * scale));
            let basis = e.emit("ELLIPSE", &format!("'',{placement},{along},{across}"));
            let range = range.map(|range| range.map(Angle::get));
            match range {
                // Trims a turn apart are the same point of the curve.
                Some([start, end]) if (end - start).abs() < std::f64::consts::TAU => {
                    let trims =
                        [start, end].map(|at| format!("PARAMETER_VALUE({})", Emitter::real(at)));
                    trimmed(e, basis, trims, end > start, ".PARAMETER.")
                }
                _ => basis,
            }
        }
        DrawingCurveGeometry::Nurbs { nurbs } => {
            let poles = nurbs.control_points().into_iter().map(|pole| {
                let pole = pole.get();
                Point2::new(pole.u * scale, pole.v * scale)
            });
            let nurbs = PcurveNurbs::from_lanes(
                nurbs.degree(),
                nurbs.knots().as_slice().to_vec(),
                poles.collect(),
                nurbs.pole_rows().weights(),
                nurbs.periodic(),
            )
            .ok()?;
            geometry::pcurve(e, &PcurveGeometry::Nurbs { nurbs })?
        }
    })
}

fn circle(e: &mut Emitter, center: Point2, radius: f64) -> Ref {
    let placement = geometry::placement2(e, center, None);
    e.emit(
        "CIRCLE",
        &format!("'',{placement},{}", Emitter::real(radius)),
    )
}

fn trimmed(
    e: &mut Emitter,
    basis: Ref,
    [start, end]: [String; 2],
    forward: bool,
    master: &str,
) -> Ref {
    let sense = if forward { ".T." } else { ".F." };
    e.emit(
        "TRIMMED_CURVE",
        &format!("'',{basis},({start}),({end}),{sense},{master}"),
    )
}

/// The points of a plane box that holds the curves.
pub(super) fn bounds<'c>(curves: impl Iterator<Item = &'c DrawingCurveGeometry>) -> Vec<[f64; 2]> {
    let mut bounds = Vec::new();
    let mut hold = |[x, y]: [f64; 2], radius: f64| {
        bounds.extend([[x - radius, y - radius], [x + radius, y + radius]]);
    };
    for curve in curves {
        match curve {
            DrawingCurveGeometry::Line { start, end } => {
                hold(*start.as_raw(), 0.0);
                hold(*end.as_raw(), 0.0);
            }
            DrawingCurveGeometry::Polyline { points } => {
                for point in points {
                    hold(*point.as_raw(), 0.0);
                }
            }
            DrawingCurveGeometry::Circle { center, radius }
            | DrawingCurveGeometry::Arc { center, radius, .. } => {
                hold(*center.as_raw(), radius.get());
            }
            DrawingCurveGeometry::Ellipse { center, radii, .. } => {
                hold(*center.as_raw(), radii[0].get());
            }
            DrawingCurveGeometry::Nurbs { nurbs } => {
                for pole in nurbs.control_points() {
                    let pole = pole.get();
                    hold([pole.u, pole.v], 0.0);
                }
            }
        }
    }
    bounds
}
