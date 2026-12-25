// SPDX-License-Identifier: Apache-2.0
//! Sketch-coordinate curves of an admitted compact sketch.
//!
//! The roster is the `_FtrList` list of the compact sketch's paired object
//! record. A member transfers only when its property `DataBloc` has the scalars
//! that `catia.md` §7.3 states for its class. A member that is a set of
//! projected elements lists them. The curves stay in sketch coordinates. A
//! support chart does not place them.

use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::{nonblank_literal, CodecError};
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::design::ops::sketch::{
    DefiningRole, DerivationMode, EllipseAxes, EntityRole, Planar, PlanarCurve,
};
use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::{Angle, FiniteReal, PositiveLength};
use cadmpeg_ir::units::{FinitePoint2, UnitVector2};

use super::record::{SketchCurve, SketchProjection, SketchRecord, SketchSpline};
use super::SketchRecords;
use crate::checked::RelaxedUnitVector2;
use crate::design_feature::DesignFeatureTransfer;
use crate::design_v11::classes::{EARLY_SKETCH, SKETCH_SUPPORTS};
use crate::ids::neutral_history_id;
use crate::native::entity_record::CatiaEntityRecord;
use crate::native::named_records::{NamedRecord, NamedRecords};

/// A spline bound within this fraction of the chord length is its end.
const CHORD_PARAMETER_REL: f64 = 1.0e-6;
const FULL_TURN: f64 = std::f64::consts::TAU;
/// A stored span within this of one full turn is the full curve.
const FULL_TURN_EPS: f64 = 1.0e-9;

/// Read the roster curves of each admitted compact sketch.
pub(super) fn transfer(
    ctx: &DecodeContext<'_>,
    records: &SketchRecords<'_, '_>,
    feature_transfer: &mut DesignFeatureTransfer,
) -> Result<(), CodecError> {
    for sketch in feature_transfer.sketches_mut() {
        if let Some(record) = records.compact_sketch(sketch) {
            read_roster(ctx, sketch, record, records.named)?;
        }
    }
    Ok(())
}

fn read_roster(
    ctx: &DecodeContext<'_>,
    sketch: &mut SketchRecord,
    record: &NamedRecord<'_>,
    named: &NamedRecords<'_>,
) -> Result<(), CodecError> {
    let early = record.class() == EARLY_SKETCH;
    let roster = named
        .members(ctx, record)?
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
    let mut seen = HashSet::new();
    let mut curves = Vec::new();
    let mut splines = Vec::new();
    let mut projected = Projected::default();
    let mut curve_records = HashMap::new();
    for record in &roster {
        if !seen.insert(record.entity.id.as_str()) {
            continue;
        }
        if let Some(mode) = projection_mode(record.class()) {
            projected.read(ctx, &sketch.id, (record, &mode), named)?;
        } else if record.class() == SPLINE_CLASS {
            splines.push((*record, fit_points(ctx, record, named)?));
        } else if let Some(curve) = sketch_curve(&sketch.id, record) {
            curve_records.insert(record.entity.id.as_str(), *record);
            curves.push(curve);
        }
    }
    for record in splines.iter().flat_map(|(_, fits)| fits) {
        if seen.insert(record.entity.id.as_str()) {
            if let Some(curve) = sketch_curve(&sketch.id, record) {
                curve_records.insert(record.entity.id.as_str(), *record);
                curves.push(curve);
            }
        }
    }
    if let Some(center_line) = named.target(record, "CurrentCenterLine") {
        let target = center_line.entity.id.as_str();
        if let Some(curve) = curves.iter_mut().find(|curve| {
            curve.native_ref == target && matches!(curve.curve, PlanarCurve::Line { .. })
        }) {
            curve.centerline = Some(true);
        } else if let Some(element) = projected.elements.iter_mut().find(|element| {
            element.native_ref == target && matches!(element.curve, Some(PlanarCurve::Line { .. }))
        }) {
            element.centerline = Some(true);
        }
    }
    let points = curves
        .iter()
        .filter_map(|curve| match &curve.curve {
            PlanarCurve::Point(position) => {
                Some((curve.native_ref.as_str(), (&curve.id, position.get())))
            }
            _ => None,
        })
        .chain(
            projected
                .elements
                .iter()
                .filter_map(|element| match element.curve.as_ref()? {
                    PlanarCurve::Point(position) => {
                        Some((element.native_ref.as_str(), (&element.id, position.get())))
                    }
                    _ => None,
                }),
        )
        .collect::<HashMap<_, _>>();
    let mut roles = Vec::new();
    for curve in &curves {
        if let Some(source) = curve_records.get(curve.native_ref.as_str()) {
            roles.extend(defining_roles(
                source,
                &curve.id,
                &curve.curve,
                &points,
                named,
            ));
        }
    }
    for element in &projected.elements {
        if let (Some(source), Some(curve)) = (
            projected.records.get(element.native_ref.as_str()),
            element.curve.as_ref(),
        ) {
            roles.extend(defining_roles(source, &element.id, curve, &points, named));
        }
    }
    sketch.splines = splines
        .iter()
        .filter_map(|(record, fits)| spline(&sketch.id, record, fits, &points))
        .collect();
    let read = curves
        .iter()
        .map(|curve| curve.native_ref.as_str())
        .chain(
            sketch
                .splines
                .iter()
                .map(|spline| spline.native_ref.as_str()),
        )
        .collect::<HashSet<_>>();
    let unread = roster.iter().any(|record| {
        is_element(record.class(), early) && !read.contains(record.entity.id.as_str())
    });
    sketch.unread_entities = unread || projected.unread;
    sketch.projections = projected.elements;
    sketch.roles = roles;
    sketch.curves = curves;
    Ok(())
}

/// Whether a roster member of `class` is an element of the sketch. An `early`
/// sketch gives its elements no common name.
fn is_element(class: &str, early: bool) -> bool {
    if !early {
        return class.starts_with(ELEMENT_PREFIX);
    }
    !(SKETCH_SUPPORTS.contains(&class)
        || matches!(class, "SolveManager" | "ConstraintDYS")
        || class.starts_with("Feature")
        || projection_mode(class).is_some())
}

/// Whether a record of `class` is a point or a curve of a sketch.
pub(crate) fn is_drawn_class(class: &str) -> bool {
    class.starts_with(ELEMENT_PREFIX)
        || matches!(class, "Point" | "Line" | "Circle" | "Ellipse")
        || PROJECTED_CLASSES.contains(&class)
}

/// How the elements of a roster member of `class` come from model geometry.
/// `None` where the member holds no such elements.
pub(super) fn projection_mode(class: &str) -> Option<DerivationMode> {
    Some(match class {
        "R21ProjectedGeometrySet"
        | "R7ProjectedGeometrySet"
        | "R6ProjectedGeometrySet"
        | "Projected3DGeometrySet"
        | "ProjectedGeomSet" => DerivationMode::Project,
        "R21IntersectedGeometrySet"
        | "R7IntersectedGeometrySet"
        | "R6IntersectedGeometrySet"
        | "Intersected3DGeometrySet"
        | "IntersectedGeomSet" => DerivationMode::Intersect,
        "OffsetGeometrySet" | "Offset" => {
            DerivationMode::Native(nonblank_literal!("catia:OffsetGeometrySet"))
        }
        _ => return None,
    })
}

/// The classes of the elements that a set of projected elements lists.
pub(crate) const PROJECTED_CLASSES: [&str; 4] = [
    "R7Imported3DGeometry",
    "Imported3DGeometry",
    "ImportedGeometry",
    "Imported3DArc",
];

/// The elements that a sketch computes from model geometry.
#[derive(Default)]
struct Projected<'n, 'a> {
    elements: Vec<SketchProjection>,
    records: HashMap<&'a str, &'n NamedRecord<'a>>,
    /// The entities of the elements that a set lists.
    listed: HashSet<u32>,
    /// A source, an offset, an element, or its curve has no reading.
    unread: bool,
}

impl<'n, 'a> Projected<'n, 'a> {
    /// Add the elements that `set` lists.
    fn read(
        &mut self,
        ctx: &DecodeContext<'_>,
        sketch: &SketchId,
        (set, mode): (&NamedRecord<'_>, &DerivationMode),
        named: &'n NamedRecords<'a>,
    ) -> Result<(), CodecError> {
        let source = named
            .target(set, "ImportedGeometry")
            .map(|source| source.entity.entity_id);
        let elements = named
            .members(ctx, set)?
            .into_iter()
            .flatten()
            .filter(|member| PROJECTED_CLASSES.contains(&member.class()))
            .collect::<Vec<_>>();
        if elements.is_empty() {
            self.unread |= source.is_some();
            return Ok(());
        }
        self.unread |= source.is_none() || matches!(mode, DerivationMode::Native(_));
        for (index, record) in (0_u32..).zip(&elements) {
            if !self.listed.insert(record.entity.entity_id) {
                continue;
            }
            let Some(id) = entity_identity(sketch, record.entity) else {
                self.unread = true;
                continue;
            };
            let curve = projected_curve(record);
            self.unread |= curve.is_none();
            let (construction, centerline) = curve.as_ref().map_or((None, None), |curve| {
                marks(record.properties().octets("MngFlgs"), curve)
            });
            self.records.insert(record.entity.id.as_str(), *record);
            self.elements.push(SketchProjection {
                id,
                native_ref: record.entity.id.clone(),
                curve,
                construction,
                centerline,
                mode: mode.clone(),
                source,
                piece: (elements.len() > 1).then_some(index),
            });
        }
        Ok(())
    }
}

/// The defining roles that `StartPoint`, `EndPoint`, and `Center` state for
/// transferred point entities of the sketch. Targets outside `points` (such as
/// the sketch origin or an unread point) are skipped.
fn defining_roles(
    record: &NamedRecord<'_>,
    of: &SketchEntityId,
    curve: &PlanarCurve,
    points: &HashMap<&str, (&SketchEntityId, Point2)>,
    named: &NamedRecords<'_>,
) -> Vec<(SketchEntityId, EntityRole<Planar>)> {
    let fields: &[(&str, DefiningRole)] = match curve {
        PlanarCurve::Line { .. } => &[
            ("StartPoint", DefiningRole::Start),
            ("EndPoint", DefiningRole::End),
        ],
        PlanarCurve::Circle { .. } | PlanarCurve::Arc { .. } | PlanarCurve::Ellipse { .. } => {
            &[("Center", DefiningRole::Center)]
        }
        _ => &[],
    };
    fields
        .iter()
        .filter_map(|(field, role)| {
            let target = named.target(record, field)?;
            let (point_id, _) = points.get(target.entity.id.as_str())?;
            Some((
                (*point_id).clone(),
                EntityRole {
                    of: of.clone(),
                    role: role.clone(),
                },
            ))
        })
        .collect()
}

/// The scalars of the curve of an element.
fn scalars(record: &NamedRecord<'_>) -> Option<Vec<FiniteReal>> {
    let reals = record.properties().reals("DataBloc")?;
    reals.into_iter().map(FiniteReal::new).collect()
}

/// The curve of a projected element. `DataType` names the layout of the
/// scalars.
fn projected_curve(record: &NamedRecord<'_>) -> Option<PlanarCurve> {
    let scalars = scalars(record)?;
    match record.properties().integer("DataType")? {
        1 => Some(point_of(scalars.try_into().ok()?)),
        2 => line_of(scalars.try_into().ok()?),
        20 => circle_of(scalars.try_into().ok()?),
        21 => ellipse_of(scalars.try_into().ok()?),
        _ => None,
    }
}

/// The mark of a curve that no profile uses.
pub(crate) const CONSTRUCTION_MARK: u8 = 0x02;
/// The mark of a line that is a rotation axis.
pub(crate) const CENTERLINE_MARK: u8 = 0x01;

/// The construction and centerline marks that the `MngFlgs` octets of a curve
/// state. A curve without octets has no mark. A point has a mark that is not
/// settled.
pub(crate) fn marks(octets: &[u8], curve: &PlanarCurve) -> (Option<bool>, Option<bool>) {
    let marks = octets.first().copied().unwrap_or(0) & (CONSTRUCTION_MARK | CENTERLINE_MARK);
    match curve {
        PlanarCurve::Point(_) => (None, None),
        PlanarCurve::Line { .. } => {
            let centerline = marks == CENTERLINE_MARK;
            (
                Some(centerline || marks & CONSTRUCTION_MARK != 0),
                Some(centerline),
            )
        }
        _ => (Some(marks & CONSTRUCTION_MARK != 0), None),
    }
}

/// The fit points of a spline record. The list is empty when it holds a
/// member that is no control point.
fn fit_points<'n, 'a>(
    ctx: &DecodeContext<'_>,
    record: &NamedRecord<'_>,
    named: &'n NamedRecords<'a>,
) -> Result<Vec<&'n NamedRecord<'a>>, CodecError> {
    Ok(named
        .members(ctx, record)?
        .into_iter()
        .map(|member| member.filter(|member| member.class() == FIT_POINT_CLASS))
        .collect::<Option<Vec<_>>>()
        .unwrap_or_default())
}

const SPLINE_CLASS: &str = "2DSplineCurve";
pub(crate) const FIT_POINT_CLASS: &str = "2DCstPoint";
/// The names of the element classes of a `PRTSketch` start with this.
const ELEMENT_PREFIX: &str = "2D";

fn sketch_curve(sketch: &SketchId, record: &NamedRecord<'_>) -> Option<SketchCurve> {
    let entity = record.entity;
    let curve = element_curve(record.class(), scalars(record)?)?;
    let (construction, centerline) = marks(record.properties().octets("MngFlgs"), &curve);
    Some(SketchCurve {
        id: entity_identity(sketch, entity)?,
        native_ref: entity.id.clone(),
        curve,
        construction,
        centerline,
    })
}

/// The curve that `scalars` state for a roster member of `class`.
fn element_curve(class: &str, scalars: Vec<FiniteReal>) -> Option<PlanarCurve> {
    match class {
        "2DPoint" | "Point" | FIT_POINT_CLASS => Some(point_of(scalars.try_into().ok()?)),
        "2DLine" | "Line" => line_of(scalars.try_into().ok()?),
        "2DCircle" | "Circle" => circle_of(scalars.try_into().ok()?),
        "2DEllipse" | "Ellipse" => ellipse_of(scalars.try_into().ok()?),
        "2DPolyline" => polyline_of(&scalars),
        _ => None,
    }
}

fn entity_identity(sketch: &SketchId, entity: &CatiaEntityRecord) -> Option<SketchEntityId> {
    let (_, sketch_key) = sketch.as_str().split_once('#')?;
    let (_, entity_key) = entity.id.split_once('#')?;
    neutral_history_id(
        &format!("catia:outer:entity-record#{sketch_key}:{entity_key}"),
        &cadmpeg_ir::identity_component!("sketch-entity"),
    )
    .ok()
    .map(SketchEntityId::from)
}

fn point_of([origin_u, origin_v]: [FiniteReal; 2]) -> PlanarCurve {
    PlanarCurve::Point(FinitePoint2::from_coordinates(origin_u, origin_v))
}

/// The line that a sketch line's seven scalars state.
pub(crate) fn line_of(scalars: [FiniteReal; 7]) -> Option<PlanarCurve> {
    let [origin_u, origin_v, dir_u, dir_v, bound0, bound1, marker] = scalars;
    RelaxedUnitVector2::from_hypot([dir_u.get(), dir_v.get()])?;
    trace(marker)?;
    if bound0.get() == bound1.get() {
        return None;
    }
    Some(PlanarCurve::Line {
        start: point_on_line(origin_u, origin_v, dir_u, dir_v, bound0)?,
        end: point_on_line(origin_u, origin_v, dir_u, dir_v, bound1)?,
    })
}

/// The circle or the arc that a sketch circle's seven scalars state.
pub(crate) fn circle_of(scalars: [FiniteReal; 7]) -> Option<PlanarCurve> {
    let [center_u, center_v, rotation, radius, bound0, bound1, sense] = scalars;
    let radius = PositiveLength::from_assigned_real(radius)?;
    let center = FinitePoint2::from_coordinates(center_u, center_v);
    Some(match turn(bound0, bound1, sense)? {
        Turn::Full => PlanarCurve::Circle { center, radius },
        Turn::Range([start, end]) => PlanarCurve::Arc {
            center,
            radius,
            start: Angle::new(start + rotation.get())?,
            end: Angle::new(end + rotation.get())?,
        },
    })
}

/// The ellipse or the elliptic arc that a sketch ellipse's eight scalars state.
pub(crate) fn ellipse_of(scalars: [FiniteReal; 8]) -> Option<PlanarCurve> {
    let [center_u, center_v, rotation, radius0, radius1, bound0, bound1, sense] = scalars;
    let axes = EllipseAxes {
        angle: rotation.get(),
        radii: [radius0.get(), radius1.get()],
        range: match turn(bound0, bound1, sense)? {
            Turn::Full => None,
            Turn::Range(range) => Some(range),
        },
    }
    .major_first();
    let (sin, cos) = axes.angle.portable_sin_cos();
    let [major, minor] = axes.radii;
    let range = match axes.range {
        None => None,
        Some([start, end]) => Some([Angle::new(start)?, Angle::new(end)?]),
    };
    Some(PlanarCurve::Ellipse {
        center: FinitePoint2::from_coordinates(center_u, center_v),
        major: UnitVector2::new([cos, sin])?,
        radii: [PositiveLength::new(major)?, PositiveLength::new(minor)?],
        range,
    })
}

/// The scalars bound a chord-length parameter over the fit points. A spline
/// that ends inside its fit points stays native.
fn spline(
    sketch: &SketchId,
    record: &NamedRecord<'_>,
    fits: &[&NamedRecord<'_>],
    points: &HashMap<&str, (&SketchEntityId, Point2)>,
) -> Option<SketchSpline> {
    let entity = record.entity;
    let [bound0, bound1, sense] = scalars(record)?.try_into().ok()?;
    let mut fits = fits
        .iter()
        .map(|fit| points.get(fit.entity.id.as_str()).copied())
        .collect::<Option<Vec<_>>>()?;
    if fits.len() < 2 {
        return None;
    }
    let length = fits
        .windows(2)
        .map(|pair| {
            let [from, to] = [pair[0].1, pair[1].1];
            (to.u - from.u).portable_hypot(to.v - from.v)
        })
        .sum::<f64>();
    let tolerance = length * CHORD_PARAMETER_REL;
    if bound0.get().abs() > tolerance || (bound1.get() - length).abs() > tolerance {
        return None;
    }
    if trace(sense)? == Trace::Reversed {
        fits.reverse();
    }
    Some(SketchSpline {
        id: entity_identity(sketch, entity)?,
        native_ref: entity.id.clone(),
        fits: fits.into_iter().map(|(id, _)| id.clone()).collect(),
    })
}

/// A polyline is a degree-one curve through its vertices. Its parameter is
/// the vertex index, and a closed polyline returns to its first vertex.
fn polyline_of(scalars: &[FiniteReal]) -> Option<PlanarCurve> {
    let (head, rest) = scalars.split_at_checked(2)?;
    let (coordinates, tail) = rest.split_at_checked(rest.len().checked_sub(3)?)?;
    let (&[vertices, closed], &[bound0, bound1, sense]) = (head, tail) else {
        return None;
    };
    let (pairs, []) = coordinates.as_chunks::<2>() else {
        return None;
    };
    let mut points = pairs
        .iter()
        .map(|&[u, v]| FinitePoint2::from_coordinates(u, v))
        .collect::<Vec<_>>();
    let count = u32::try_from(points.len()).ok()?;
    if vertices.get() != f64::from(count) {
        return None;
    }
    if closed.get() == 1.0 {
        points.push(*points.first()?);
    } else if closed.get() != 0.0 {
        return None;
    }
    let last = u32::try_from(points.len()).ok()?.checked_sub(1)?;
    if last == 0 || bound0.get() != 0.0 || bound1.get() != f64::from(last) {
        return None;
    }
    if trace(sense)? == Trace::Reversed {
        points.reverse();
    }
    let knots = std::iter::once(0)
        .chain(0..=last)
        .chain(std::iter::once(last))
        .map(|knot| FiniteReal::new(f64::from(knot)))
        .collect::<Option<Vec<_>>>()?;
    PcurveNurbs::from_finite_lanes(1, knots, points, None, false)
        .ok()
        .map(PlanarCurve::Nurbs)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Trace {
    Forward,
    Reversed,
}

fn trace(sense: FiniteReal) -> Option<Trace> {
    if sense.get() == 1.0 {
        Some(Trace::Forward)
    } else if sense.get() == -1.0 {
        Some(Trace::Reversed)
    } else {
        None
    }
}

/// The part of a conic that the scalars cover, counterclockwise.
enum Turn {
    Full,
    Range([f64; 2]),
}

/// Equal bounds and a span of one turn are the full curve.
fn turn(bound0: FiniteReal, bound1: FiniteReal, sense: FiniteReal) -> Option<Turn> {
    let trace = trace(sense)?;
    let (bound0, bound1) = (bound0.get(), bound1.get());
    let span = (bound1 - bound0).abs();
    if span == 0.0 || (span - FULL_TURN).abs() <= FULL_TURN_EPS {
        return Some(Turn::Full);
    }
    (span <= FULL_TURN).then_some(Turn::Range(match trace {
        Trace::Forward => [bound0, bound1],
        Trace::Reversed => [bound1, bound0],
    }))
}

fn point_on_line(
    origin_u: FiniteReal,
    origin_v: FiniteReal,
    dir_u: FiniteReal,
    dir_v: FiniteReal,
    param: FiniteReal,
) -> Option<FinitePoint2> {
    let coord_u = FiniteReal::new(origin_u.get() + param.get() * dir_u.get())?;
    let coord_v = FiniteReal::new(origin_v.get() + param.get() * dir_v.get())?;
    Some(FinitePoint2::from_coordinates(coord_u, coord_v))
}

#[cfg(test)]
mod tests;
