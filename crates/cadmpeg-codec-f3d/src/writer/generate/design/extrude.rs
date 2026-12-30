// SPDX-License-Identifier: Apache-2.0
//! The source's one sketch-driven extrude as a Fusion `Extrude` item in
//! place of the Base Feature (cadir-v11.md §3.4, Geometry-true; f3d.md §3.1,
//! "Records of a sketch-driven Extrude", "Side faces" and "Side-face walk"):
//! the rows of an extrude after the shared rows of [`super::item`], and the
//! names of its result.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::HashMap;

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ops::shared::Span;
use cadmpeg_ir::design::ops::swept::Extrude;
use cadmpeg_ir::design::units::{Quantity, UnitSymbol};
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::ids::{BodyId, CoedgeId, EdgeId, FaceId};
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::UnitVector3;
use cadmpeg_ir::topology::Sense;

use super::expression;
use super::item::body_faces::BodyFaces;
use super::item::{new_solid, Profiled, Rows};
use super::parameters::{OwnedParameter, ParameterPlan};
use super::sketch::{CurveGeometry, PlannedSketch};

use profile::{ProfileLoop, ProfileRegion};

pub(super) mod profile;

const MM_PER_CM: f64 = 10.0;

#[derive(Debug)]
pub(super) struct ExtrudePlan<'a> {
    pub(super) feature: &'a FeatureId,
    pub(super) sketch: usize,
    pub(super) after: usize,
    pub(super) preceding: usize,
    pub(super) profile: Vec<ProfileLoop>,
    pub(super) open_curve: bool,
    /// Whether the extrude travels against its sketch's normal: its
    /// `AlongDistance` is negative and its side tokens run against each
    /// loop's ring (f3d.md §3.1, "Side-face walk").
    pub(super) reversed: bool,
    pub(super) along: OwnedParameter,
    pub(super) taper: OwnedParameter,
    pub(super) assumed_solid: bool,
    pub(super) result: Option<ExtrudeResult<'a>>,
}

#[derive(Debug)]
pub(super) struct ExtrudeResult<'a> {
    pub(super) body: &'a BodyId,
    pub(super) start_cap: &'a FaceId,
    pub(super) end_cap: &'a FaceId,
    pub(super) sides: Vec<&'a FaceId>,
    pub(super) links: Vec<Vec<&'a CoedgeId>>,
}

impl ExtrudePlan<'_> {
    pub(super) fn entries(&self) -> impl Iterator<Item = (&ProfileLoop, usize)> {
        entries(&self.profile, self.reversed)
    }
}

pub(super) fn entries(
    profile: &[ProfileLoop],
    reversed: bool,
) -> impl Iterator<Item = (&ProfileLoop, usize)> {
    profile.iter().flat_map(move |profile_loop| {
        let count = profile_loop.entries.len();
        let forward = 0..(if reversed { 0 } else { count });
        let backward_head = (reversed && count > 0).then_some(0).into_iter();
        let backward_tail = (1..(if reversed { count } else { 1 })).rev();
        forward
            .chain(backward_head)
            .chain(backward_tail)
            .map(move |at| (profile_loop, at))
    })
}

enum Amount<'a> {
    Literal(f64),
    Parameter(&'a cadmpeg_ir::design::ids::ParameterId),
}

pub(super) fn plan<'a>(
    rows: &Rows<'a, '_>,
    extrude: &'a Extrude,
    parameters: &mut ParameterPlan,
    ordinal: u32,
) -> Result<ExtrudePlan<'a>, &'static str> {
    let target = rows.target;
    let Profiled {
        body,
        sketch,
        planned,
        after,
        preceding,
        region: ProfileRegion { loops, open_curve },
        linear,
    } = rows.profiled(&extrude.profile, extrude.loops)?;
    let (amount, against) = amount(extrude)?;
    let base_reversed = direction(extrude, planned)? ^ against;
    let raw_distance = match amount {
        Amount::Literal(distance) => distance,
        Amount::Parameter(parameter) => parameters
            .length(parameter)
            .ok_or("its depth parameter is not written as a length")?,
    };
    if !raw_distance.is_finite() || raw_distance == 0.0 {
        return Err("its extent is not one-sided blind");
    }
    let reversed = base_reversed ^ (raw_distance < 0.0);
    let distance = raw_distance.abs();
    let sign = if reversed { -1.0 } else { 1.0 };
    new_solid(&extrude.output)?;
    let result = body
        .map(|body| {
            let faces = Faces::new(
                rows.body_faces(),
                body,
                linear,
                target.tolerances.angular.get(),
            )
            .matched(planned, &loops, distance, reversed)
            .ok_or("its faces do not match its profile")?;
            Ok::<_, &'static str>(ExtrudeResult {
                body,
                start_cap: faces.start_cap,
                end_cap: faces.end_cap,
                sides: faces.sides,
                links: faces.links,
            })
        })
        .transpose()?;
    let taper_ordinal = ordinal
        .checked_add(1)
        .ok_or("its parameters exceed the source ordinals")?;
    let taper_literal = expression::quantity_literal(0.0, Some(UnitSymbol::Deg))
        .ok_or("its taper has no Fusion literal")?;
    let along = match amount {
        Amount::Literal(_) => parameters.owned(
            ordinal,
            expression::quantity_literal(sign * distance, Some(UnitSymbol::Mm))
                .ok_or("its depth has no Fusion literal")?,
            UnitSymbol::Mm,
            sign * distance / MM_PER_CM,
            false,
        ),
        Amount::Parameter(parameter) if base_reversed => {
            let named = parameters
                .name(parameter)
                .ok_or("its depth parameter is not written as a length")?;
            // `-D1`, the form Fusion files hold (f3d.md §3.1).
            let negated = format!("-{named}");
            parameters.owned(
                ordinal,
                negated,
                UnitSymbol::Mm,
                -raw_distance / MM_PER_CM,
                true,
            )
        }
        Amount::Parameter(parameter) => {
            match parameters.claim(parameter, Quantity::LENGTH, ordinal) {
                Some(claimed) => claimed,
                None => {
                    let named = parameters
                        .name(parameter)
                        .ok_or("its depth parameter is not written as a length")?
                        .to_owned();
                    parameters.owned(
                        ordinal,
                        named,
                        UnitSymbol::Mm,
                        raw_distance / MM_PER_CM,
                        true,
                    )
                }
            }
        }
    };
    let taper = parameters.owned(taper_ordinal, taper_literal, UnitSymbol::Deg, 0.0, false);
    Ok(ExtrudePlan {
        feature: rows.feature,
        sketch,
        after,
        preceding,
        profile: loops,
        open_curve,
        reversed,
        along,
        taper,
        assumed_solid: extrude.output.body.is_none() && result.is_none(),
        result,
    })
}

fn direction(extrude: &Extrude, sketch: &PlannedSketch<'_>) -> Result<bool, &'static str> {
    let normal = sketch
        .origin_plane()
        .and_then(|plane| plane.entity().plane_normal());
    let reversed = match extrude.normal_reversal(normal) {
        Some(Dimension::Literal(reversed)) => Some(reversed),
        _ => None,
    };
    // Refuse any native option rather than inspecting foreign codec keys
    // (foreign_codec_semantics) or letting geometry-altering options such as
    // `fcstd:FaceMakerClass` or `f3d:Side1WallThickness` pass as a note.
    if !extrude.native_options.is_empty() {
        return Err("its native option is not established");
    }
    reversed
        .filter(|_| extrude.options().next().is_none())
        .ok_or("its direction, start or draft is not established")
}

fn amount(extrude: &Extrude) -> Result<(Amount<'_>, bool), &'static str> {
    match extrude.span.as_ref().and_then(Span::one_sided) {
        Some((Dimension::Literal(length), against)) => Ok((Amount::Literal(length.get()), against)),
        Some((Dimension::Parameter(parameter), against)) => {
            Ok((Amount::Parameter(parameter), against))
        }
        Some((Dimension::Negated(_), _)) | None => Err("its extent is not one-sided blind"),
    }
}

#[derive(Clone, Copy)]
enum Shape {
    Plane {
        origin: [f64; 3],
        normal: [f64; 3],
    },
    Cylinder {
        origin: [f64; 3],
        axis: [f64; 3],
        radius: f64,
    },
    Other,
}

struct Faces<'a, 'p> {
    shapes: Vec<(&'a FaceId, Shape)>,
    bodies: &'p BodyFaces<'a>,
    linear: f64,
    angular: f64,
}

struct Matched<'a> {
    start_cap: &'a FaceId,
    end_cap: &'a FaceId,
    sides: Vec<&'a FaceId>,
    links: Vec<Vec<&'a CoedgeId>>,
}

impl<'a, 'p> Faces<'a, 'p> {
    fn new(bodies: &'p BodyFaces<'a>, body: &BodyId, linear: f64, angular: f64) -> Self {
        let shapes = bodies
            .of(body)
            .into_iter()
            .map(|(face, surface)| {
                let sign = match face.sense {
                    Sense::Forward => 1.0,
                    Sense::Reversed => -1.0,
                };
                let shape = match surface {
                    Some(SolvedSurfaceGeometry::Plane(plane)) => Shape::Plane {
                        origin: point(plane.origin().get()),
                        normal: scale(vector(plane.frame().axis().as_raw()), sign),
                    },
                    Some(SolvedSurfaceGeometry::Cylinder(cylinder)) => Shape::Cylinder {
                        origin: point(cylinder.origin().get()),
                        axis: vector(cylinder.frame().axis().as_raw()),
                        radius: cylinder.radius().get(),
                    },
                    _ => Shape::Other,
                };
                (&face.id, shape)
            })
            .collect();
        Self {
            shapes,
            bodies,
            linear,
            angular,
        }
    }

    fn matched(
        &self,
        sketch: &PlannedSketch<'_>,
        profile: &[ProfileLoop],
        distance: f64,
        reversed: bool,
    ) -> Option<Matched<'a>> {
        let [u_axis, v_axis, normal] = sketch.origin_plane()?.axes();
        let sign = if reversed { -1.0 } else { 1.0 };
        let travel = scale(normal, sign);
        let model = |index: usize| {
            let [u, v] = *sketch.points.get(index)?;
            Some(add(
                scale(u_axis, u * MM_PER_CM),
                scale(v_axis, v * MM_PER_CM),
            ))
        };
        let along = |a: [f64; 3], b: [f64; 3]| parallel(a, b, self.angular) == Some(Sense::Forward);
        let across = |a: [f64; 3], b: [f64; 3]| dot(a, b).abs() <= self.angular;
        let cap = |outward: [f64; 3], offset: f64| {
            self.one(|shape| match shape {
                Shape::Plane { origin, normal: n } => {
                    along(n, outward) && (dot(origin, normal) - offset).abs() <= self.linear
                }
                Shape::Cylinder { .. } | Shape::Other => false,
            })
        };
        let start_cap = cap(scale(travel, -1.0), 0.0)?;
        let end_cap = cap(travel, sign * distance)?;
        let mut on_start_cap = HashMap::<&'a FaceId, Vec<&'a EdgeId>>::new();
        for &edge in self.bodies.edges_of(start_cap) {
            for (_, face) in self.bodies.edges[edge]
                .iter()
                .filter(|(_, face)| *face != start_cap)
            {
                let shared = on_start_cap.entry(*face).or_default();
                if !shared.contains(&edge) {
                    shared.push(edge);
                }
            }
        }
        let near = |a: [f64; 3], b: [f64; 3]| {
            let offset = sub(a, b);
            dot(offset, offset).sqrt() <= self.linear
        };
        let between = |face: &FaceId, [a, b]: [[f64; 3]; 2], middle: Option<[f64; 3]>| {
            on_start_cap.get(face).is_some_and(|shared| {
                shared.iter().any(|edge| {
                    let ends_match = self.bodies.ends.get(edge).is_some_and(|&[p, q]| {
                        (near(p, a) && near(q, b)) || (near(p, b) && near(q, a))
                    });
                    ends_match
                        && middle
                            .is_none_or(|mid| self.bodies.edge_covers_point(edge, mid, self.linear))
                })
            })
        };
        let mut sides = Vec::new();
        for (profile_loop, at) in entries(profile, reversed) {
            let curve = sketch.curves.get(profile_loop.entries[at].curve)?;
            let (shaped, ends, middle) = match curve.geometry {
                CurveGeometry::Line { start, end } => {
                    let (a, b) = (model(start)?, model(end)?);
                    let shaped = self.all(|shape| match shape {
                        Shape::Plane { origin, normal: n } => {
                            across(n, normal)
                                && dot(sub(a, origin), n).abs() <= self.linear
                                && dot(sub(b, origin), n).abs() <= self.linear
                        }
                        Shape::Cylinder { .. } | Shape::Other => false,
                    });
                    (shaped, Some([a, b]), None)
                }
                CurveGeometry::Circle { center, radius } => {
                    (self.on_cylinder(model(center)?, radius, normal), None, None)
                }
                CurveGeometry::Arc {
                    center,
                    start,
                    end,
                    radius,
                    angles,
                } => {
                    let [cu, cv] = *sketch.points.get(center)?;
                    let hi = if angles[1] < angles[0] {
                        angles[1] + std::f64::consts::TAU
                    } else {
                        angles[1]
                    };
                    let (sin, cos) = f64::midpoint(angles[0], hi).portable_sin_cos();
                    let mid = add(
                        scale(u_axis, (cu + radius * cos) * MM_PER_CM),
                        scale(v_axis, (cv + radius * sin) * MM_PER_CM),
                    );
                    (
                        self.on_cylinder(model(center)?, radius, normal),
                        Some([model(start)?, model(end)?]),
                        Some(mid),
                    )
                }
            };
            let side = if let [only] = shaped[..] {
                only
            } else {
                let ends = ends?;
                unique(
                    shaped
                        .into_iter()
                        .filter(|face| between(face, ends, middle)),
                )?
            };
            sides.push(side);
        }
        let mut all = sides.clone();
        all.extend([start_cap, end_cap]);
        if !one_face_each(&all, self.shapes.len()) {
            return None;
        }
        let links = sides
            .iter()
            .map(|side| {
                let shared = on_start_cap
                    .get(side)?
                    .iter()
                    .filter_map(|edge| self.bodies.edges.get(edge))
                    .flat_map(|coedges| {
                        coedges
                            .iter()
                            .filter(|(_, face)| face == side || *face == start_cap)
                            .map(|(coedge, _)| *coedge)
                    })
                    .collect::<Vec<_>>();
                (!shared.is_empty()).then_some(shared)
            })
            .collect::<Option<Vec<_>>>()?;
        Some(Matched {
            start_cap,
            end_cap,
            sides,
            links,
        })
    }

    fn one(&self, test: impl Fn(Shape) -> bool) -> Option<&'a FaceId> {
        unique(self.all(test).into_iter())
    }

    fn all(&self, test: impl Fn(Shape) -> bool) -> Vec<&'a FaceId> {
        self.shapes
            .iter()
            .filter(|(_, shape)| test(*shape))
            .map(|(face, _)| *face)
            .collect()
    }

    fn on_cylinder(&self, center: [f64; 3], radius: f64, normal: [f64; 3]) -> Vec<&'a FaceId> {
        let radius = radius * MM_PER_CM;
        self.all(|shape| match shape {
            Shape::Cylinder {
                origin,
                axis,
                radius: r,
            } => {
                parallel(axis, normal, self.angular).is_some()
                    && distance_to_axis(center, origin, axis) <= self.linear
                    && (r - radius).abs() <= self.linear
            }
            Shape::Plane { .. } | Shape::Other => false,
        })
    }
}

/// The sense of two parallel directions. `cosine` limits how far the cosine of
/// their angle is from one.
pub(super) fn parallel(left: [f64; 3], right: [f64; 3], cosine: f64) -> Option<Sense> {
    let unit = |[x, y, z]: [f64; 3]| UnitVector3::normalized(Vector3::new(x, y, z));
    let sine = (cosine * (2.0 - cosine)).max(0.0).sqrt();
    cadmpeg_ir::topology::parallel::directions(unit(left)?, unit(right)?, sine)
}

pub(super) fn one_face_each(named: &[&FaceId], stored: usize) -> bool {
    let distinct = named
        .iter()
        .collect::<std::collections::BTreeSet<_>>()
        .len();
    distinct == named.len() && named.len() == stored
}

pub(super) fn unique<T>(mut items: impl Iterator<Item = T>) -> Option<T> {
    let found = items.next()?;
    items.next().is_none().then_some(found)
}

pub(super) fn point(point: cadmpeg_ir::math::Point3) -> [f64; 3] {
    [point.x, point.y, point.z]
}

pub(super) fn vector(vector: &cadmpeg_ir::math::Vector3) -> [f64; 3] {
    [vector.x, vector.y, vector.z]
}

pub(super) fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub(super) fn add(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

pub(super) fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

pub(super) fn scale(a: [f64; 3], factor: f64) -> [f64; 3] {
    [a[0] * factor, a[1] * factor, a[2] * factor]
}

pub(super) fn distance_to_axis(at: [f64; 3], origin: [f64; 3], axis: [f64; 3]) -> f64 {
    let offset = sub(at, origin);
    let along = scale(axis, dot(offset, axis));
    let off = sub(offset, along);
    dot(off, off).sqrt()
}

/// The token of the start cap, the end cap and the first side face (f3d.md
/// §3.1, "Side faces"; cadir-v11.md §3.4, Names).
const START_TOKEN: u64 = 1;
const END_TOKEN: u64 = 2;
const FIRST_SIDE_TOKEN: u64 = 3;
const LINK_ROLE: i64 = 1;
const LINK_CLOSURE: i64 = 1;
const BODY_REFERENCE: i64 = 1;

/// Name the result body and its faces in `native` (f3d.md §3.1, "Side
/// faces", "Side-face walk" and "Profile with circular holes";
/// f3d-open-items.md DR-916): the body group `(3, "E", 1, 0, 0)`, the caps
/// `(1, "1", [E])` and `(1, "2", [E])`, side token `t` `(digits(t), t, [E])`
/// in entry order from `3`, and on each side face's edge with the start cap
/// the sketch link of its curve, whose sense is the traversal flag of an
/// exterior loop entry and the all-ones word of a hole entry (f3d.md §3.1,
/// "Sketch links of the start cap").
pub(super) fn stamp(
    plan: &ExtrudePlan<'_>,
    sketches: &[PlannedSketch<'_>],
    native: &mut cadmpeg_f3d_native::native::F3dNative,
) -> Result<(), cadmpeg_core::CodecError> {
    use cadmpeg_core::CodecError;
    use cadmpeg_f3d_native::records::sketch_links::{SketchCurveLink, SketchLinkSense};
    use cadmpeg_ir::attributes::AttributeTarget;
    let result = plan
        .result
        .as_ref()
        .ok_or_else(|| CodecError::Malformed("a rolled-back Extrude has no result".into()))?;
    let faces = [(START_TOKEN, result.start_cap), (END_TOKEN, result.end_cap)]
        .into_iter()
        .chain((FIRST_SIDE_TOKEN..).zip(result.sides.iter().copied()));
    name_result("extrude", plan.preceding, result.body, faces, native)?;
    for ((profile_loop, at), coedges) in plan.entries().zip(&result.links) {
        let entry = profile_loop.entries[at];
        let sense = if profile_loop.exterior {
            Some(
                SketchLinkSense::try_from(i64::from(entry.traversal_flag()))
                    .map_err(|error| CodecError::Malformed(error.into()))?,
            )
        } else {
            None
        };
        let curve = super::roster::sketches::curve_identity(sketches, plan.sketch, entry.curve)?;
        let curve = i64::try_from(curve)
            .map_err(|_| CodecError::NotImplemented("sketch curve identity".into()))?;
        for coedge in coedges {
            native.sketch_curve_links.push(SketchCurveLink {
                id: format!("f3d:generated:extrude-link#{coedge}"),
                target: AttributeTarget::Coedge((*coedge).clone()),
                sketch_curve_id: curve,
                ref_b: super::roster::sketches::CURVE_SECONDARY_IDENTITY,
                sense,
                role: LINK_ROLE,
                closure: LINK_CLOSURE,
            });
        }
    }
    Ok(())
}

/// Name the result `body` of the `family` item after `preceding` timeline
/// items and its `faces` in `native` (f3d.md §3.1, "Side faces"): the body
/// group `(3, "E", 1, 0, 0)` and face token `t` `(digits(t), t, [E])`.
pub(super) fn name_result<'f>(
    family: &str,
    preceding: usize,
    body: &BodyId,
    faces: impl Iterator<Item = (u64, &'f FaceId)>,
    native: &mut cadmpeg_f3d_native::native::F3dNative,
) -> Result<(), cadmpeg_core::CodecError> {
    use cadmpeg_core::CodecError;
    use cadmpeg_f3d_native::records::sketch_links::{
        DesignPersistentIdText, PersistentDesignLink, PersistentSubentityTag,
    };
    use cadmpeg_ir::attributes::AttributeTarget;
    let identity = super::base_feature::persistent_id(preceding)?;
    let reference = i64::try_from(identity)
        .map_err(|_| CodecError::malformed(format_args!("{family} identity")))?;
    native.persistent_design_links.push(PersistentDesignLink {
        id: format!("f3d:generated:{family}-body#{identity}"),
        target: AttributeTarget::Body(body.clone()),
        design_id: DesignPersistentIdText::try_from(identity.to_string())
            .map_err(CodecError::Malformed)?,
        design_reference: BODY_REFERENCE,
        ordinal: 0,
    });
    for (token, face) in faces {
        let text = token.to_string();
        native
            .persistent_subentity_tags
            .push(PersistentSubentityTag {
                id: format!("f3d:generated:{family}-face#{identity}.{token}"),
                target: AttributeTarget::Face(face.clone()),
                selector: i64::try_from(text.len())
                    .map_err(|_| CodecError::NotImplemented("face token".into()))?,
                token: cadmpeg_core::text::NonBlankString::new(text)
                    .ok_or_else(|| CodecError::Malformed("face token".into()))?,
                token_integer: 0,
                discriminator: 0,
                design_references: vec![reference],
                ordinal: 0,
            });
    }
    Ok(())
}
