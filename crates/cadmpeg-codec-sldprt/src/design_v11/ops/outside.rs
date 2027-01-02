// SPDX-License-Identifier: Apache-2.0
//! The rows of the sketch relation tables that name entities outside their sketch.

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::construction::FrameValue;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::Feature;
use cadmpeg_ir::design::ids::{FeatureId, SketchConstraintId, SketchEntityId, SketchId};
use cadmpeg_ir::design::names::{
    CodecName, GenerationRole, Generator, NameKind, NativeName, NativeNameValue, TopoName,
};
use cadmpeg_ir::design::ops::sketch::{
    DefiningRole, Derivation, DerivationMode, EntityDefinition, EntityForm, EntityRole, Operand,
    Planar, PlanarCurve, SketchConstraint, SketchEntity, SketchOffset, SketchRelation, SketchSpace,
};
use cadmpeg_ir::design::selection::{
    Anchor, OrderedSelection, PickTarget, Picked, Selection, Witness,
};
use cadmpeg_ir::design::stated_relation::Statement;
use cadmpeg_ir::eval::sketch_offset::EndFrames;
use cadmpeg_ir::eval::{nurbs_pcurve_contains_point, SpanBasis};
use cadmpeg_ir::geometry::analytic::CircleCurve;
use cadmpeg_ir::geometry::nurbs::nurbs_pcurve_parameter_domain;
use cadmpeg_ir::geometry::pcurve::{PcurveNurbs, PcurveNurbsPoles};
use cadmpeg_ir::geometry::InlineCurve;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::FinitePoint2;
use cadmpeg_ir::scalar::{FinitePoint3, FiniteReal, Length, UnitVector3};

use super::super::sketch::block_entity;
use super::super::swept::Context;
use super::agreement::{agrees, Reach};
use super::picks::TEMPORARY_AXIS_CLASS;
use super::sizes::{Value, LENGTH};
use super::{Out, Reader};
use crate::carchive::reader::{HeldCopy, SilhouettePlace, WalkedEntity, WalkedProjection};
use crate::design_read::relations::{ArrayKind, RowRelations};
use crate::resolved_features::relation_table::{
    EQUAL_CURVATURE, EQUAL_TANGENT, INTERSECTION, OFFSET_EDGE, SKETCH_OFFSET,
};
use crate::stored::NATIVE_TO_IR;

/// The end of the id of the second relation of a coradial row.
const EQUAL_TAIL: &str = "equal";

/// The largest difference between an offset dimension and the distance of two curves, in
/// millimetres.
const EPS_OFFSET_MM: f64 = 1.0e-6;
/// The largest sine of the angle between the tangents at the ends of a spline and of its offset.
const WIDEST_TANGENT_SINE: f64 = 1.0e-6;
/// The places of a spline that show whether it is a piece of another one.
const PIECE_SAMPLES: u32 = 32;

/// The code of a row whose first entity is the projection of the second.
pub(super) const USE_EDGE: u32 = 32;

/// The code of a row whose two curves have one centre.
const CONCENTRIC: u32 = 10;

/// The end of the id of the second relation of a point at an intersection.
const SECOND_CURVE_TAIL: &str = "second";

/// The largest distance of a copied point from the plane of its sketch, in metres.
const EPS_COPY_HEIGHT: f64 = 1.0e-9;

/// An operand of a row: an entity of its sketch, or what the row names outside it.
#[derive(Debug, Clone)]
pub(in crate::design_v11) enum Place {
    Own(SketchEntityId),
    Outside(Option<WalkedProjection>),
}

/// A row of the relation table of a sketch of the feature `owner`.
#[derive(Debug, Clone)]
pub(in crate::design_v11) struct Row {
    pub(in crate::design_v11) relation: SketchConstraintId,
    pub(in crate::design_v11) owner: FeatureId,
    pub(in crate::design_v11) code: u32,
    pub(in crate::design_v11) operands: Vec<(ArrayKind, Place)>,
    /// The name of the dimension that sizes the relation.
    pub(in crate::design_v11) size: Option<String>,
}

impl Row {
    /// The curve and the piece of its carrier that the row relates, both of the sketch.
    pub(in crate::design_v11) fn piece(&self) -> Option<[SketchEntityId; 2]> {
        let [(first, Place::Own(curve)), (second, Place::Own(piece))] = &self.operands[..] else {
            return None;
        };
        let states =
            self.code == INTERSECTION && states_offset(self.code, [*first, *second].into_iter());
        states.then(|| [curve.clone(), piece.clone()])
    }
}

/// What the rows state.
#[derive(Debug, Default)]
pub(in crate::design_v11) struct Stated {
    pub(in crate::design_v11) relations: Vec<(SketchConstraintId, Statement<Planar>)>,
    /// The entities that are projections of model geometry, by the row that states each.
    pub(in crate::design_v11) derived: Vec<(SketchConstraintId, SketchEntityId, Derivation)>,
    /// The other rows of the polygons and the patterns, which hold their members.
    pub(in crate::design_v11) members: Vec<SketchConstraintId>,
    /// The rows with an operand that has no name in the design.
    pub(in crate::design_v11) unnamed: Vec<SketchConstraintId>,
    /// The offsets whose dimension has no parameter in the design.
    pub(in crate::design_v11) unsized_offsets: Vec<SketchConstraintId>,
    /// The offsets whose dimension has another value than their geometry.
    pub(in crate::design_v11) differing: Vec<SketchConstraintId>,
    /// The points and the tangents on an ellipse past the ends of its arc.
    pub(in crate::design_v11) past_arcs: Vec<SketchConstraintId>,
}

pub(in crate::design_v11) fn rows(
    features: &[Feature],
    context: &Context<'_>,
    (rows, read): (&[Row], &RowRelations),
    constraints: &[SketchConstraint<Planar>],
    out: &mut Out,
) -> Stated {
    let mut stated = Stated::default();
    let geometry_hole_profiles = std::collections::HashMap::new();
    for row in rows {
        let feature = context.sketch_feature(features, &row.owner);
        let at = context.sketch_anchor(&row.owner);
        let Some((feature, record)) =
            feature.and_then(|feature| Some((feature, context.read.record(feature)?)))
        else {
            continue;
        };
        let mut reader = Reader {
            feature,
            record,
            context,
            geometry_hole_profiles: &geometry_hole_profiles,
            body: true,
            out,
        };
        let native = constraints.iter().find(|native| native.id == row.relation);
        let Some(SketchRelation::Native { operands, .. }) = native.map(|native| &native.relation)
        else {
            continue;
        };
        let mut unnamed = false;
        let operands = row
            .operands
            .iter()
            .zip(operands)
            .map(|((kind, place), stored)| {
                let operand = match place {
                    Place::Own(entity) => Operand::Entity(kept(context, entity).clone()),
                    Place::Outside(projection) => {
                        let picked = projection
                            .as_ref()
                            .and_then(|projection| reader.projected(projection, read));
                        unnamed |= picked.is_none();
                        picked.map_or_else(
                            || stored.clone(),
                            |picked| Operand::Model(Box::new(Selection::one(at.clone(), picked))),
                        )
                    }
                };
                (*kind, operand)
            });
        let operands = operands.collect::<Vec<_>>();
        let kinds = operands.iter().map(|(kind, _)| *kind);
        if states_offset(row.code, kinds) {
            let measure = if row.code == INTERSECTION {
                piece_distance
            } else {
                offset_distance
            };
            let Some((offset, held)) = reader.offset(operands, row.size.as_deref(), measure) else {
                continue;
            };
            if row.size.is_some() && matches!(offset.distance, Dimension::Literal(_)) {
                stated.unsized_offsets.push(row.relation.clone());
            }
            if !held {
                stated.differing.push(row.relation.clone());
            }
            let statement = Statement::Relations(SketchRelation::Offset(offset), Vec::new());
            stated.relations.push((row.relation.clone(), statement));
        } else if row.code == USE_EDGE {
            let Some((entity, source)) = projection(operands) else {
                continue;
            };
            let derivation = Derivation::new(DerivationMode::Project, source);
            let relation = row.relation.clone();
            stated.derived.push((relation, entity, derivation));
        } else {
            let named = halved(context.entities, row.code, &operands)
                .or_else(|| centred(context.entities, row.code, &operands));
            let statement = if let Some(named) = named {
                Some(Statement::Relations(named, Vec::new()))
            } else {
                relation(row.code, operands)
            };
            let mut own = row.operands.iter();
            let own = own.all(|(_, place)| matches!(place, Place::Own(_)));
            let statement = statement
                .and_then(|statement| Some((agrees(context, &statement, own)?, statement)));
            let Some((reach, statement)) = statement else {
                continue;
            };
            if reach == Reach::Past {
                stated.past_arcs.push(row.relation.clone());
            }
            stated.relations.push((row.relation.clone(), statement));
        }
        if unnamed {
            stated.unnamed.push(row.relation.clone());
        }
    }
    stated
}

/// The operand that `place` states. `None` where the design has no name for what lies outside.
pub(super) fn place_operand(
    reader: &mut Reader<'_>,
    place: &Place,
    read: &RowRelations,
    at: &Anchor,
) -> Option<Operand<Planar>> {
    match place {
        Place::Own(entity) => Some(Operand::Entity(kept(reader.context, entity).clone())),
        Place::Outside(projection) => {
            let picked = reader.projected(projection.as_ref()?, read)?;
            let pick = Selection::one(at.clone(), picked);
            Some(Operand::Model(Box::new(pick)))
        }
    }
}

/// Whether a row of code `code` between curves of `kinds` states an offset. An intersection and a
/// piece of it do so where they are splines or ellipses, and have a relation of their own elsewhere.
fn states_offset(code: u32, mut kinds: impl Iterator<Item = ArrayKind>) -> bool {
    match code {
        OFFSET_EDGE | SKETCH_OFFSET => true,
        INTERSECTION => kinds.all(|kind| matches!(kind, ArrayKind::Spline | ArrayKind::Ellipse)),
        _ => false,
    }
}

/// The entity that states what `entity` stated, where the design leaves that out as a repeat.
pub(super) fn kept<'a>(context: &'a Context<'_>, entity: &'a SketchEntityId) -> &'a SketchEntityId {
    let mut merged = context.merged.iter();
    let kept = merged.find(|(dropped, _)| &dropped.id == entity);
    kept.map_or(entity, |(_, kept)| kept)
}

/// A midpoint relation whose point lies outside the sketch, by the ends of its line: they mirror
/// each other about that point. `Midpoint` takes a point of the sketch alone.
fn halved(
    entities: &[SketchEntity<Planar>],
    code: u32,
    operands: &[(ArrayKind, Operand<Planar>)],
) -> Option<SketchRelation<Planar>> {
    use ArrayKind::{Line, Point};
    let (
        12,
        [(Point, about), (Line, Operand::Entity(line))]
        | [(Line, Operand::Entity(line)), (Point, about)],
    ) = (code, operands)
    else {
        return None;
    };
    if !matches!(about, Operand::Model(_)) {
        return None;
    }
    let end = |role: &DefiningRole| {
        let defines = |entity: &&SketchEntity<Planar>| {
            let mut roles = entity.roles.iter();
            roles.any(|held| &held.of == line && &held.role == role)
        };
        let point = crate::sole::sole(entities.iter().filter(defines))?;
        Some(Operand::Entity(point.id.clone()))
    };
    Some(SketchRelation::Symmetric {
        a: end(&DefiningRole::Start)?,
        b: end(&DefiningRole::End)?,
        about: about.clone(),
    })
}

/// A concentric relation of a curve outside the sketch and a point of the sketch that is the centre
/// of a curve of the sketch, by that curve. `Concentric` takes no point.
fn centred(
    entities: &[SketchEntity<Planar>],
    code: u32,
    operands: &[(ArrayKind, Operand<Planar>)],
) -> Option<SketchRelation<Planar>> {
    use ArrayKind::{Arc, Ellipse, Point};
    let (
        CONCENTRIC,
        [(Point, Operand::Entity(point)), (Arc | Ellipse, curve)]
        | [(Arc | Ellipse, curve), (Point, Operand::Entity(point))],
    ) = (code, operands)
    else {
        return None;
    };
    if !matches!(curve, Operand::Model(_)) {
        return None;
    }
    let point = entities.iter().find(|entity| &entity.id == point)?;
    let centre = |role: &&EntityRole<Planar>| role.role == DefiningRole::Center;
    let own = point.roles.iter().find(centre)?;
    Some(SketchRelation::Concentric {
        a: Operand::Entity(own.of.clone()),
        b: curve.clone(),
    })
}

/// The entity of the sketch and the model entity that a use-edge row names.
pub(super) fn projection<S: SketchSpace>(
    operands: Vec<(ArrayKind, Operand<S>)>,
) -> Option<(S::Entity, OrderedSelection)> {
    let [(_, one), (_, other)] = <[_; 2]>::try_from(operands).ok()?;
    match (one, other) {
        (Operand::Entity(entity), Operand::Model(source))
        | (Operand::Model(source), Operand::Entity(entity)) => Some((entity, *source)),
        _ => None,
    }
}

/// The relation of a row of code `code` between `operands`, in stored order.
pub(super) fn relation<S: SketchSpace + Clone>(
    code: u32,
    operands: Vec<(ArrayKind, Operand<S>)>,
) -> Option<Statement<S>> {
    use ArrayKind::{Arc, Ellipse, Line, Plane, Point, Spline, Surface};
    let mut points = Vec::new();
    let mut curves = Vec::new();
    let kinds = operands.iter().map(|(kind, _)| *kind).collect::<Vec<_>>();
    let mut stored = operands.into_iter().map(|(_, operand)| operand);
    let one = |relation| Some(Statement::Relations(relation, Vec::new()));
    match (code, kinds.as_slice()) {
        (4, [Line]) | (4 | 25, [Point, Point]) => one(SketchRelation::Horizontal {
            a: stored.next()?,
            b: stored.next(),
        }),
        (5, [Line]) | (5 | 26, [Point, Point]) => one(SketchRelation::Vertical {
            a: stored.next()?,
            b: stored.next(),
        }),
        // The tangency or the equal curvature of two lines says nothing that a design states (`sldprt.md` §2).
        (6 | EQUAL_TANGENT | EQUAL_CURVATURE, [Line, Line]) => None,
        (6 | EQUAL_TANGENT, [first, second]) if first.is_curve() && second.is_curve() => {
            one(SketchRelation::Tangent {
                a: stored.next()?,
                b: stored.next()?,
                contact: None,
            })
        }
        (EQUAL_CURVATURE, [first, second]) if first.is_curve() && second.is_curve() => {
            one(SketchRelation::Curvature {
                a: stored.next()?,
                b: stored.next()?,
                contact: None,
            })
        }
        (7, [Line, Line | Plane] | [Plane, Line]) => one(SketchRelation::Parallel {
            a: stored.next()?,
            b: stored.next()?,
        }),
        (8, [Line, Line | Plane] | [Plane, Line]) => one(SketchRelation::Perpendicular {
            a: stored.next()?,
            b: stored.next()?,
        }),
        (27, [Line, Line]) => one(SketchRelation::Collinear {
            a: stored.next()?,
            b: stored.next()?,
        }),
        (CONCENTRIC, [Arc | Ellipse, Arc | Ellipse]) => one(SketchRelation::Concentric {
            a: stored.next()?,
            b: stored.next()?,
        }),
        (14, [Line, Line] | [Arc, Arc]) => one(SketchRelation::Equal {
            members: stored.collect(),
        }),
        (28, [Arc, Arc]) => {
            let (a, b) = (stored.next()?, stored.next()?);
            let members = vec![a.clone(), b.clone()];
            Some(Statement::Relations(
                SketchRelation::Concentric { a, b },
                vec![(EQUAL_TAIL.to_owned(), SketchRelation::Equal { members })],
            ))
        }
        (11, [Point, Point, Line | Plane] | [Arc, Arc, Line | Plane] | [Spline, Spline, Plane]) => {
            one(SketchRelation::Symmetric {
                a: stored.next()?,
                b: stored.next()?,
                about: stored.next()?,
            })
        }
        (13, [first, second, Point]) if *first != Point && *second != Point => {
            let (a, b, point) = (stored.next()?, stored.next()?, stored.next()?);
            let on = |b| SketchRelation::Coincident {
                a: point.clone(),
                b,
            };
            Some(Statement::Relations(
                on(a),
                vec![(SECOND_CURVE_TAIL.to_owned(), on(b))],
            ))
        }
        (40, [Point, Point]) => match (stored.next()?, stored.next()?) {
            (Operand::Entity(point), curve @ Operand::Model(_))
            | (curve @ Operand::Model(_), Operand::Entity(point)) => {
                one(SketchRelation::Pierce { point, curve })
            }
            _ => None,
        },
        (9, [Plane | Surface, Line | Arc | Spline]) => {
            let (b, a) = (stored.next()?, stored.next()?);
            one(SketchRelation::Coincident { a, b })
        }
        (9, [Line | Arc | Spline, Plane | Surface]) => one(SketchRelation::Coincident {
            a: stored.next()?,
            b: stored.next()?,
        }),
        (17, [_]) => one(SketchRelation::Fixed { of: stored.next()? }),
        (9, [Point, _] | [_, Point]) | (12, [Point, Line | Arc] | [Line | Arc, Point]) => {
            for (kind, operand) in kinds.iter().zip(stored) {
                match kind {
                    Point => points.push(operand),
                    _ => curves.push(operand),
                }
            }
            let mut places = points.into_iter().chain(curves);
            let (a, b) = (places.next()?, places.next()?);
            match (code, a) {
                (9, a) => one(SketchRelation::Coincident { a, b }),
                (_, Operand::Entity(point)) => one(SketchRelation::Midpoint { point, of: b }),
                _ => None,
            }
        }
        _ => None,
    }
}

/// The signed distance of `result` from `source` along the left normal of `source`, in
/// millimetres, where the two are parallel lines or circles and arcs of one center.
fn offset_distance(source: &PlanarCurve, result: &PlanarCurve) -> Option<f64> {
    use PlanarCurve::{Arc, Circle, Ellipse, Line, Nurbs};
    match (source, result) {
        (
            Line { start, end },
            Line {
                start: first,
                end: last,
            },
        ) => {
            let (start, end) = (start.get(), end.get());
            let (u, v) = (end.u - start.u, end.v - start.v);
            let length = u.hypot(v);
            let from = |at: &FinitePoint2| {
                let at = at.get();
                ((at.v - start.v) * u - (at.u - start.u) * v) / length
            };
            let (near, far) = (from(first), from(last));
            ((near - far).abs() <= EPS_OFFSET_MM).then_some(near)
        }
        (
            Circle { center, radius } | Arc { center, radius, .. },
            Circle {
                center: other,
                radius: result,
            }
            | Arc {
                center: other,
                radius: result,
                ..
            },
        ) => {
            let (center, other) = (center.get(), other.get());
            let apart = (center.u - other.u).hypot(center.v - other.v);
            (apart <= EPS_OFFSET_MM).then(|| radius.get() - result.get())
        }
        (Nurbs(source), Nurbs(result)) => spline_offset(source, result),
        (Ellipse { .. }, Ellipse { .. }) => pieces_of_one_ellipse(source, result).then_some(0.0),
        _ => None,
    }
}

/// The distance `0` where one of the two curves is a piece of the other.
fn piece_distance(source: &PlanarCurve, result: &PlanarCurve) -> Option<f64> {
    let pieces = match (source, result) {
        (PlanarCurve::Nurbs(source), PlanarCurve::Nurbs(result)) => {
            piece_of(result, source) || piece_of(source, result)
        }
        _ => pieces_of_one_ellipse(source, result),
    };
    pieces.then_some(0.0)
}

/// Whether the two curves are one ellipse and one of them runs along the other.
fn pieces_of_one_ellipse(one: &PlanarCurve, other: &PlanarCurve) -> bool {
    let carrier = |curve: &PlanarCurve| match curve {
        PlanarCurve::Ellipse {
            center,
            major,
            radii: [a, b],
            range,
        } => {
            let (center, major, a) = (center.get(), major.get(), a.get());
            // The end of the major axis, which the length of the axis scales.
            let end = [center.u + a * major[0], center.v + a * major[1]];
            Some(([center.u, center.v, end[0], end[1], b.get()], *range))
        }
        _ => None,
    };
    let (Some((one, range)), Some((other, across))) = (carrier(one), carrier(other)) else {
        return false;
    };
    let one_carrier = one
        .into_iter()
        .zip(other)
        .all(|(one, other)| (one - other).abs() <= EPS_OFFSET_MM);
    let within = |inner: Option<[_; 2]>, outer: Option<[_; 2]>| match (inner, outer) {
        (_, None) => true,
        (None, Some(_)) => false,
        (Some([start, end]), Some([low, high])) => low <= start && end <= high,
    };
    one_carrier && (within(range, across) || within(across, range))
}

/// The distance of `result` from `source` as [`offset_distance`] states it: that of their ends, or
/// `0` where one is a piece of the other.
fn spline_offset(source: &PcurveNurbs, result: &PcurveNurbs) -> Option<f64> {
    let frames = EndFrames::of_clamped(source).zip(EndFrames::of_clamped(result));
    let apart = frames
        .and_then(|(source, result)| source.offset_to(&result, EPS_OFFSET_MM, WIDEST_TANGENT_SINE));
    let one_curve = || piece_of(result, source) || piece_of(source, result);
    apart
        .map(FiniteReal::get)
        .or_else(|| one_curve().then_some(0.0))
}

/// Whether `piece` runs along `whole`.
fn piece_of(piece: &PcurveNurbs, whole: &PcurveNurbs) -> bool {
    let poles = |curve: &PcurveNurbs| match curve.pole_rows() {
        PcurveNurbsPoles::Polynomial { points } => Some(
            points
                .iter()
                .copied()
                .map(FinitePoint2::get)
                .collect::<Vec<_>>(),
        ),
        PcurveNurbsPoles::Rational { .. } => None,
    };
    let (Some(own), Some(other)) = (poles(piece), poles(whole)) else {
        return false;
    };
    let Some(domain) = nurbs_pcurve_parameter_domain(piece.degree(), piece.knots(), own.len())
    else {
        return false;
    };
    let [low, high] = domain.endpoints();
    (0..=PIECE_SAMPLES).all(|sample| {
        let at = low + (high - low) * f64::from(sample) / f64::from(PIECE_SAMPLES);
        let basis = SpanBasis::at(piece.knots(), own.len(), at);
        let place =
            basis.and_then(|basis| basis.blend(|index| own.get(index).copied().map(Into::into)));
        place.is_some_and(|[u, v]| {
            let (degree, knots) = (whole.degree(), whole.knots());
            let place = Point2::new(u, v);
            nurbs_pcurve_contains_point(degree, knots, &other, None, place, EPS_OFFSET_MM)
                == Some(true)
        })
    })
}

/// The native name `name` of a silhouette, with its place on its face.
fn placed(name: Option<NativeName>, place: SilhouettePlace) -> Option<NativeName> {
    let name = name?;
    let text = match &name.value {
        NativeNameValue::Text(text) => text.as_str().to_owned(),
        NativeNameValue::Integers(words) => {
            let words = words.iter().map(i64::to_string).collect::<Vec<_>>();
            words.join(",")
        }
        NativeNameValue::Bytes(_) => return Some(name),
    };
    let [u, v] = place.parameters;
    let end = place.end.map_or_else(String::new, |end| format!(",{end}"));
    let text = NonBlankString::new(format!("{text};place={u},{v}{end}"))?;
    Some(NativeName {
        value: NativeNameValue::Text(text),
        ..name
    })
}

/// The geometry that `held` states in a sketch whose frame is `frame`.
fn witness(frame: Option<&FrameValue>, held: &HeldCopy) -> Option<Witness> {
    let place = |[u, v, w]: [f64; 3]| {
        if w.abs() > EPS_COPY_HEIGHT {
            return None;
        }
        let [u, v] = [u, v].map(|value| value * NATIVE_TO_IR);
        FinitePoint3::new(frame?.model_point(Point2::new(u, v)))
    };
    let mut witness = Witness::default();
    match *held {
        HeldCopy::Point(point) => witness.point = Some(place(point)?),
        HeldCopy::Line([start, end]) => witness.endpoints = Some([place(start)?, place(end)?]),
        HeldCopy::Arc {
            ends: [start, end],
            center,
        } => {
            let [start, end, center] = [place(start)?, place(end)?, place(center)?];
            let radius = start.get().vector_from(center.get()).norm();
            let frame = frame?;
            let (axis, across) = (*frame.z_axis.as_raw(), *frame.x_axis.as_raw());
            let circle = CircleCurve::try_new(center.get(), axis, across, radius).ok()?;
            witness.curves = vec![InlineCurve::Circle(circle)];
            witness.endpoints = (start != end).then_some([start, end]);
        }
        HeldCopy::Axis { point, direction } => {
            let [x, y, z] = point.map(|value| value * NATIVE_TO_IR);
            witness.point = Some(FinitePoint3::new(Point3::new(x, y, z))?);
            let [x, y, z] = direction;
            witness.direction = Some(UnitVector3::normalized(Vector3::new(x, y, z))?);
        }
    }
    Some(witness)
}

/// The form that defines `entity`, where its curve alone does not.
fn form(entity: &SketchEntity<Planar>) -> Option<&EntityForm<Planar>> {
    match &entity.definition {
        EntityDefinition::Defined { form, .. } => Some(form),
        EntityDefinition::Free(_) => None,
    }
}

/// The one entity of `entities` that the block instance `instance` places from a source that
/// `is_source` accepts.
fn placed_copy<'a>(
    entities: impl Iterator<Item = &'a SketchEntity<Planar>>,
    instance: &SketchEntityId,
    is_source: impl Fn(&SketchEntityId) -> bool,
) -> Option<&'a SketchEntity<Planar>> {
    crate::sole::sole(entities.filter(|entity| {
        matches!(form(entity), Some(EntityForm::Instanced { instance: by, of })
            if by == instance && is_source(of))
    }))
}

impl Reader<'_> {
    /// The offset of the second operand from the first, which is the older curve. The distance is
    /// the one that `measure` gives, or the dimension `size` in its direction. The flag is unset
    /// where the two have not the same value.
    fn offset(
        &mut self,
        operands: Vec<(ArrayKind, Operand<Planar>)>,
        size: Option<&str>,
        measure: fn(&PlanarCurve, &PlanarCurve) -> Option<f64>,
    ) -> Option<(SketchOffset<Planar>, bool)> {
        let [(_, source), (_, result)] = <[_; 2]>::try_from(operands).ok()?;
        let (Operand::Entity(source), Operand::Entity(result)) = (source, result) else {
            return None;
        };
        let curves =
            [&source, &result].map(|entity| super::relation_groups::curve(self.context, entity));
        let [Some(from), Some(to)] = curves else {
            return None;
        };
        let distance = measure(from, to)?;
        let held = std::cell::Cell::new(true);
        let sized = size.and_then(|size| {
            let Value(value) = self.value(size, &LENGTH, |value| {
                held.set((value.abs() - distance.abs()).abs() <= EPS_OFFSET_MM);
                Length::new(value)
            })?;
            let negative = value.is_some_and(|value| value.get() < 0.0);
            Some((self.bind(size, &LENGTH, value)?, negative))
        });
        let distance = match sized {
            Some((Dimension::Parameter(parameter), negative)) if negative != (distance < 0.0) => {
                Dimension::Negated(parameter)
            }
            Some((bound @ Dimension::Parameter(_), _)) => bound,
            _ => Dimension::Literal(Length::new(distance)?),
        };
        let offset = SketchOffset {
            pairs: vec![[source, result]],
            ..SketchOffset::new(distance)
        };
        Some((offset, held.get()))
    }

    /// The pick of what a record projected from outside its sketch names.
    pub(super) fn projected(
        &mut self,
        projection: &WalkedProjection,
        read: &RowRelations,
    ) -> Option<Picked> {
        if let Some(foreign) = &projection.foreign {
            let witness = self.backed_up(projection);
            let picked = self.foreign_copy(foreign, witness.is_some())?;
            return Some(Picked { witness, ..picked });
        }
        let entity = projection.entity.as_ref()?;
        match entity {
            WalkedEntity::SketchPoint { sketch, slot, .. } => match &projection.blocks {
                Some(blocks) => {
                    self.block_record(*sketch, blocks, ArrayKind::Point, (*slot)?, read)
                }
                None => self
                    .vertex_entity(entity, None)
                    .or_else(|| self.sketch_record(*sketch, ArrayKind::Point, (*slot)?, read)),
            },
            WalkedEntity::SketchCurve {
                sketch,
                handle,
                slot,
            } => {
                let kind = crate::resolved_features::relation_table::class_kind(handle)?;
                match &projection.blocks {
                    Some(blocks) => self.block_record(*sketch, blocks, kind, *slot, read),
                    None => self.sketch_record(*sketch, kind, *slot, read),
                }
            }
            WalkedEntity::Face(list) if projection.axis => {
                let (_, feature) = self.preceding(*list.get(1)?)?;
                let face = self.named_face(list)?;
                let PickTarget::Entity(name) = face.target else {
                    return None;
                };
                let class = CodecName::new(&cadmpeg_ir::codec_id!("sldprt"), TEMPORARY_AXIS_CLASS);
                let mut picked = Picked::new(PickTarget::Entity(TopoName::Generated {
                    kind: NameKind::Curve,
                    feature: feature.clone(),
                    role: class.map(GenerationRole::Other),
                    generator: Some(Generator::Entity(Box::new(name))),
                    index: None,
                }));
                picked.native = face.native;
                Some(picked)
            }
            WalkedEntity::Axis(_) if projection.axis => self.entity(entity),
            WalkedEntity::Axis(_) => None,
            _ if projection.axis => None,
            WalkedEntity::Silhouette { .. } | WalkedEntity::FacetVertex { .. } => {
                let mut picked = self.entity(entity)?;
                let witness = self.backed_up(projection);
                if let Some(place) = projection.place {
                    picked.native = placed(picked.native, place);
                }
                if witness.is_none() {
                    self.out.silhouettes.push(self.feature.id.clone());
                }
                Some(Picked { witness, ..picked })
            }
            _ => self.entity(entity),
        }
    }

    /// The copy of its entity that a reference of this sketch keeps.
    fn backed_up(&self, projection: &WalkedProjection) -> Option<Witness> {
        let frame = self.context.sketch_of.get(&self.feature.id);
        let frame = frame.and_then(|sketch| self.context.frames.get(sketch));
        witness(frame, projection.held.as_ref()?)
    }

    /// The sketch of the earlier feature with the number `source`.
    fn sketch_numbered(&self, source: u32) -> Option<&SketchId> {
        let context = self.context;
        let (_, feature) = self.preceding(source)?;
        let owner = context.sketch_aliases.get(feature).unwrap_or(feature);
        context.sketch_of.get(owner)
    }

    /// The entity that one of the block instances `instances` places in the sketch `source`, by
    /// the record at `slot` of the records of `kind` of the block definition.
    fn block_record(
        &self,
        source: u32,
        instances: &[u32],
        kind: ArrayKind,
        slot: u16,
        read: &RowRelations,
    ) -> Option<Picked> {
        let context = self.context;
        let host = self.sketch_numbered(source)?;
        let entities = || context.entities.iter().filter(|one| &one.sketch == host);
        let instances = instances.iter().filter_map(|instance| {
            let record = context.read.record_of_source(*instance)?;
            let id = block_entity(context.features.get(&record.id)?)?;
            entities().find(|entity| entity.id == id)
        });
        let instance = crate::sole::sole(instances)?;
        let EntityForm::BlockInstance(stated) = form(instance)? else {
            return None;
        };
        let defined = read.slots.get(&(stated.block.clone(), kind, slot))?;
        let copy = placed_copy(entities(), &instance.id, |source| {
            kept(context, source) == kept(context, defined)
        })?;
        Some(Picked::new(PickTarget::SketchEntity(copy.id.clone())))
    }

    /// The entity of the record at `slot` of the records of `kind` of the sketch `source`.
    fn sketch_record(
        &self,
        source: u32,
        kind: ArrayKind,
        slot: u16,
        read: &RowRelations,
    ) -> Option<Picked> {
        let context = self.context;
        let sketch = self.sketch_numbered(source)?;
        let entity = read.slots.get(&(sketch.clone(), kind, slot))?;
        let entity = kept(context, entity);
        let stated = context.entities.iter().any(|stated| &stated.id == entity);
        stated.then(|| Picked::new(PickTarget::SketchEntity(entity.clone())))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_ir::scalar::{Angle, FiniteVector3, PositiveLength, UnitVector2};
    use cadmpeg_test_support::ids::mint;

    fn entity(name: &str) -> SketchEntityId {
        mint(&format!("sldprt:model:sketch-entity#test:{name}"))
    }

    fn own(name: &str) -> Operand<Planar> {
        Operand::Entity(entity(name))
    }

    #[test]
    fn an_entity_of_a_block_is_found_in_the_instance_that_places_it() {
        let copy = |id: &str, instance: &str, of: &str| {
            let form = EntityForm::Instanced {
                instance: entity(instance),
                of: entity(of),
            };
            let definition = EntityDefinition::Defined {
                form: Box::new(form),
                solved: None,
            };
            SketchEntity::new(entity(id), mint("sldprt:model:sketch#host"), definition)
        };
        let copies = [
            copy("first-line", "first", "line"),
            copy("first-arc", "first", "arc"),
            copy("second-line", "second", "line"),
            copy("second-twice", "second", "arc"),
            copy("second-again", "second", "arc"),
        ];
        let placed = |instance: &str, of: &str| {
            placed_copy(copies.iter(), &entity(instance), |source| {
                *source == entity(of)
            })
            .map(|copy| copy.id.clone())
        };
        assert_eq!(placed("first", "line"), Some(entity("first-line")));
        assert_eq!(placed("second", "line"), Some(entity("second-line")));
        assert_eq!(placed("third", "line"), None);
        assert_eq!(placed("second", "arc"), None);
    }

    fn model() -> Operand<Planar> {
        let pick = Picked::new(PickTarget::Native { within: None });
        Operand::Model(Box::new(Selection::one(Anchor::Input, pick)))
    }

    #[test]
    fn a_silhouette_keeps_its_place_in_its_native_name() {
        let text = |text: &str| NativeNameValue::Text(NonBlankString::new(text).unwrap());
        for (value, end, expected) in [
            (
                NativeNameValue::Integers(vec![74, 7, 1]),
                Some(2),
                "74,7,1;place=1.5,-0.25,2",
            ),
            (
                text("sldprt:identity"),
                None,
                "sldprt:identity;place=1.5,-0.25",
            ),
        ] {
            let place = SilhouettePlace {
                parameters: [1.5, -0.25],
                end,
            };
            let codec = cadmpeg_ir::codec_id!("sldprt");
            let name = placed(Some(NativeName { codec, value }), place).unwrap();
            assert_eq!(name.value, text(expected));
        }
    }

    #[test]
    fn a_copy_lies_in_the_frame_of_its_sketch() {
        let at = |x, y, z| Point3::new(x, y, z);
        let frame = FrameValue::from_normal_and_u_axis(
            FinitePoint3::new(at(5.0, 0.0, 0.0)).unwrap(),
            FiniteVector3::new(Vector3::new(0.0, -1.0, 0.0)).unwrap(),
            FiniteVector3::new(Vector3::new(1.0, 0.0, 0.0)).unwrap(),
        )
        .unwrap();
        let near = |a: FinitePoint3, b: Point3| a.get().vector_from(b).norm() < 1.0e-9;
        let [start, end] = [[0.002, 0.0, 0.0], [0.0, 0.002, 0.0]];

        let point = witness(Some(&frame), &HeldCopy::Point(end)).unwrap();
        assert!(near(point.point.unwrap(), at(5.0, 0.0, 2.0)));
        assert!(point.endpoints.is_none() && point.curves.is_empty());

        let line = witness(Some(&frame), &HeldCopy::Line([start, end])).unwrap();
        let [first, last] = line.endpoints.unwrap();
        assert!(near(first, at(7.0, 0.0, 0.0)) && near(last, at(5.0, 0.0, 2.0)));

        let center = [0.0; 3];
        let arc = |ends| witness(Some(&frame), &HeldCopy::Arc { ends, center }).unwrap();
        for (held, open) in [(arc([start, end]), true), (arc([start, start]), false)] {
            let [InlineCurve::Circle(circle)] = held.curves.as_slice() else {
                panic!("a circle: {:?}", held.curves)
            };
            assert!((circle.radius().get() - 2.0).abs() < 1.0e-9);
            // The arc runs from its first end to its second about the normal of the sketch.
            assert!(
                circle
                    .frame()
                    .axis()
                    .as_raw()
                    .dot(Vector3::new(0.0, -1.0, 0.0))
                    > 0.999
            );
            assert_eq!(held.endpoints.is_some(), open);
        }
        // A temporary axis is in the frame of the part.
        let axis = HeldCopy::Axis {
            point: [0.001, 0.002, 0.003],
            direction: [0.0, 1.0, 0.0],
        };
        for frame in [Some(&frame), None] {
            let axis = witness(frame, &axis).unwrap();
            assert!(near(axis.point.unwrap(), at(1.0, 2.0, 3.0)));
            let along = *axis.direction.unwrap().as_raw();
            assert!(along.dot(Vector3::new(0.0, 1.0, 0.0)) > 0.999);
        }
        // A point off the plane of the sketch is not in its frame.
        assert!(witness(Some(&frame), &HeldCopy::Point([0.0, 0.0, 0.01])).is_none());
    }

    #[test]
    fn a_row_of_two_splines_names_the_piece_second() {
        let row = |code, kind| Row {
            relation: mint("sldprt:model:sketch-constraint#test:0"),
            owner: mint("sldprt:model:feature#test:0"),
            code,
            operands: ["curve", "piece"]
                .map(|name| (kind, Place::Own(entity(name))))
                .to_vec(),
            size: None,
        };
        let spline = ArrayKind::Spline;
        assert_eq!(
            row(INTERSECTION, spline).piece(),
            Some([entity("curve"), entity("piece")])
        );
        assert_eq!(row(9, spline).piece(), None);
        assert_eq!(row(INTERSECTION, ArrayKind::Point).piece(), None);
    }

    #[test]
    fn a_row_states_the_relation_of_its_code_with_the_point_first() {
        use ArrayKind::{Arc, Line, Plane, Point, Spline};
        let one = |relation| Some(Statement::Relations(relation, Vec::new()));
        assert_eq!(
            relation(9, vec![(Line, own("line")), (Point, model())]),
            one(SketchRelation::Coincident {
                a: model(),
                b: own("line"),
            })
        );
        assert_eq!(
            relation(6, vec![(Line, own("line")), (Line, own("other"))]),
            None
        );
        for code in [EQUAL_TANGENT, EQUAL_CURVATURE] {
            let lines = vec![(Line, own("line")), (Line, own("other"))];
            assert_eq!(relation(code, lines), None);
        }
        let Operand::Entity(point) = own("point") else {
            panic!("an entity of the sketch");
        };
        assert_eq!(
            relation(12, vec![(Line, model()), (Point, own("point"))]),
            one(SketchRelation::Midpoint { point, of: model() })
        );
        assert_eq!(
            relation(12, vec![(Line, own("line")), (Point, model())]),
            None
        );
        assert_eq!(
            relation(28, vec![(Arc, own("arc")), (Arc, model())]),
            Some(Statement::Relations(
                SketchRelation::Concentric {
                    a: own("arc"),
                    b: model(),
                },
                vec![(
                    EQUAL_TAIL.to_owned(),
                    SketchRelation::Equal {
                        members: vec![own("arc"), model()],
                    }
                )],
            ))
        );
        assert_eq!(
            relation(9, vec![(Plane, model()), (Spline, own("spline"))]),
            one(SketchRelation::Coincident {
                a: own("spline"),
                b: model(),
            })
        );
        assert_eq!(
            relation(80, vec![(Line, model()), (Spline, own("spline"))]),
            one(SketchRelation::Curvature {
                a: model(),
                b: own("spline"),
                contact: None,
            })
        );
        assert_eq!(relation(7, vec![(Line, own("line")), (Arc, model())]), None);
        assert_eq!(
            relation(40, vec![(Point, model()), (Point, own("point"))]),
            one(SketchRelation::Pierce {
                point: entity("point"),
                curve: model(),
            })
        );
        assert_eq!(
            relation(
                13,
                vec![
                    (Line, own("line")),
                    (Arc, own("arc")),
                    (Point, own("point"))
                ]
            ),
            Some(Statement::Relations(
                SketchRelation::Coincident {
                    a: own("point"),
                    b: own("line"),
                },
                vec![(
                    SECOND_CURVE_TAIL.to_owned(),
                    SketchRelation::Coincident {
                        a: own("point"),
                        b: own("arc"),
                    }
                )],
            ))
        );
    }

    /// The point `name` that has the role `role` of the curve `of`.
    fn defining_point(name: &str, of: &str, role: DefiningRole) -> SketchEntity<Planar> {
        let place = PlanarCurve::Point(cadmpeg_ir::scalar::FinitePoint2::ZERO);
        let sketch = mint("sldprt:model:sketch#test");
        let of = entity(of);
        SketchEntity {
            roles: vec![EntityRole { of, role }],
            ..SketchEntity::new(entity(name), sketch, EntityDefinition::Free(place))
        }
    }

    #[test]
    fn a_curve_concentric_with_a_center_point_is_concentric_with_its_curve() {
        use ArrayKind::{Arc, Point};

        let points = [
            defining_point("center", "circle", DefiningRole::Center),
            defining_point("end", "line", DefiningRole::End),
        ];
        let concentric = SketchRelation::Concentric {
            a: own("circle"),
            b: model(),
        };
        let centred = |code, operands: &[_]| centred(&points, code, operands);
        let center = || (Point, own("center"));
        assert_eq!(
            centred(10, &[center(), (Arc, model())]),
            Some(concentric.clone())
        );
        assert_eq!(centred(10, &[(Arc, model()), center()]), Some(concentric));
        assert_eq!(centred(10, &[center(), (Arc, own("circle"))]), None);
        assert_eq!(centred(10, &[(Point, own("end")), (Arc, model())]), None);
        assert_eq!(centred(9, &[center(), (Arc, model())]), None);
    }

    #[test]
    fn a_line_halved_by_a_point_outside_the_sketch_has_its_ends_symmetric_about_it() {
        use ArrayKind::{Line, Point};

        let ends = [
            defining_point("first", "line", DefiningRole::Start),
            defining_point("last", "line", DefiningRole::End),
        ];
        let line = || (Line, own("line"));
        let symmetric = SketchRelation::Symmetric {
            a: own("first"),
            b: own("last"),
            about: model(),
        };
        let halved = |code, operands: &[_]| halved(&ends, code, operands);
        assert_eq!(
            halved(12, &[(Point, model()), line()]),
            Some(symmetric.clone())
        );
        assert_eq!(halved(12, &[line(), (Point, model())]), Some(symmetric));
        assert_eq!(halved(12, &[line(), (Point, own("first"))]), None);
        assert_eq!(halved(9, &[(Point, model()), line()]), None);
    }

    #[test]
    fn an_offset_is_positive_on_the_left_of_its_source() {
        let point = |u, v| FinitePoint2::new(cadmpeg_ir::math::Point2::new(u, v)).expect("finite");
        let line = |start: [f64; 2], end: [f64; 2]| PlanarCurve::Line {
            start: point(start[0], start[1]),
            end: point(end[0], end[1]),
        };
        let circle = |u, radius| PlanarCurve::Circle {
            center: point(u, 0.0),
            radius: cadmpeg_ir::scalar::PositiveLength::new(radius).expect("a radius"),
        };
        let source = line([0.0, 0.0], [4.0, 0.0]);
        assert_eq!(
            offset_distance(&source, &line([4.0, 2.0], [1.0, 2.0])),
            Some(2.0)
        );
        assert_eq!(
            offset_distance(&source, &line([0.0, -3.0], [4.0, -3.0])),
            Some(-3.0)
        );
        assert_eq!(
            offset_distance(&source, &line([0.0, 1.0], [4.0, 2.0])),
            None
        );
        assert_eq!(
            offset_distance(&circle(0.0, 2.0), &circle(0.0, 5.0)),
            Some(-3.0)
        );
        assert_eq!(offset_distance(&circle(0.0, 2.0), &circle(1.0, 5.0)), None);
    }

    #[test]
    fn a_piece_of_a_spline_is_its_offset_of_no_distance() {
        let spline = |poles: [[f64; 2]; 3], knots: [f64; 2]| {
            let points = poles.map(|[u, v]| Point2::new(u, v)).to_vec();
            let [low, high] = knots;
            let knots = vec![low, low, low, high, high, high];
            let poles = PcurveNurbsPoles::Polynomial { points };
            PcurveNurbs::new(2, knots, poles, false).expect("a spline")
        };
        // (t, t (1 - t)) times 100, its half, and its copy 5 mm above it.
        let whole = spline([[0.0, 0.0], [50.0, 50.0], [100.0, 0.0]], [0.0, 1.0]);
        let half = spline([[0.0, 0.0], [25.0, 25.0], [50.0, 25.0]], [0.0, 1.0]);
        let above = spline([[0.0, 5.0], [50.0, 55.0], [100.0, 5.0]], [0.0, 1.0]);
        assert_eq!(spline_offset(&whole, &half), Some(0.0));
        assert_eq!(spline_offset(&half, &whole), Some(0.0));
        assert_eq!(spline_offset(&whole, &above), None);
        let level = spline([[0.0, 0.0], [50.0, 0.0], [100.0, 0.0]], [0.0, 1.0]);
        let left = spline([[0.0, 5.0], [50.0, 5.0], [100.0, 5.0]], [0.0, 1.0]);
        assert_eq!(spline_offset(&level, &left), Some(5.0));
        // A row of code 56 states pieces of one curve, and no other offset.
        let [whole, half, level, left] = [whole, half, level, left].map(PlanarCurve::Nurbs);
        assert_eq!(piece_distance(&whole, &half), Some(0.0));
        assert_eq!(piece_distance(&half, &whole), Some(0.0));
        assert_eq!(piece_distance(&level, &left), None);
    }

    #[test]
    fn a_piece_of_an_ellipse_is_its_offset_of_no_distance() {
        use ArrayKind::{Ellipse, Line, Spline};
        for (code, kinds, stated) in [
            (INTERSECTION, [Ellipse; 2], true),
            (INTERSECTION, [Spline; 2], true),
            (INTERSECTION, [Line; 2], false),
            (OFFSET_EDGE, [Line; 2], true),
            (6, [Ellipse; 2], false),
        ] {
            assert_eq!(states_offset(code, kinds.into_iter()), stated);
        }
        let ellipse = |minor: f64, [start, end]: [f64; 2]| PlanarCurve::Ellipse {
            center: FinitePoint2::new(Point2::new(20.0, 10.0)).expect("a point"),
            major: UnitVector2::new([0.6, 0.8]).expect("a direction"),
            radii: [30.0, minor].map(|radius| PositiveLength::new(radius).expect("a radius")),
            range: Some([start, end].map(|angle| Angle::new(angle).expect("an angle"))),
        };
        let whole = ellipse(5.0, [0.2, 1.4]);
        let piece = ellipse(5.0, [0.9, 1.4]);
        assert_eq!(offset_distance(&whole, &piece), Some(0.0));
        assert_eq!(offset_distance(&piece, &whole), Some(0.0));
        let apart = ellipse(5.0, [0.0, 0.8]);
        assert_eq!(offset_distance(&piece, &apart), None);
        assert_eq!(offset_distance(&whole, &ellipse(6.0, [0.9, 1.4])), None);
        assert_eq!(piece_distance(&whole, &piece), Some(0.0));
        assert_eq!(piece_distance(&piece, &apart), None);
    }

    #[test]
    fn a_use_edge_row_projects_the_model_entity_in_either_order() {
        use ArrayKind::Line;
        let (Operand::Entity(line), Operand::Model(edge)) = (own("line"), model()) else {
            panic!("an entity and a model pick");
        };
        let projected = Some((line, *edge));
        let row = vec![(Line, own("line")), (Line, model())];
        let turned = row.iter().rev().cloned().collect();
        assert_eq!(projection(row), projected);
        assert_eq!(projection(turned), projected);
        assert_eq!(
            projection(vec![(Line, own("line")), (Line, own("other"))]),
            None
        );
    }
}
