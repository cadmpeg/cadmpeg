// SPDX-License-Identifier: Apache-2.0
//! Sketch constraints and dimensions (`docs/formats/solidedge.md` §5.5).
//!
//! Each supported profile member is projected into neutral planar sketch
//! constraints over the owning sketch's entities. Unread members, unread proxy
//! operands and unsupported selector bits stay counted by class in
//! `sketch.relations-unread`.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::construction::FrameValue;
use cadmpeg_ir::design::ids::{SketchConstraintId, SketchEntityId, SketchId};
use cadmpeg_ir::design::ops::sketch::{
    DefiningRole, Derivation, EntityDefinition, EntityRole, Operand, Planar, PlanarCurve,
    SketchConstraint, SketchEntity, SketchRelation,
};
use cadmpeg_ir::design::sketch_measure::{Residual, Shape};
use cadmpeg_ir::ids::IdentityKey;
use cadmpeg_ir::math::{Point2, Vector3};
use cadmpeg_ir::scalar::FinitePoint2;

use super::current_members::curve_ends;
use super::KEYPOINT_CLASS;
use crate::feature_list::ListedIndex;
use crate::layout::intersect_2d;
use crate::proxy::PROXY_CLASS;
use crate::psm::{Cluster, Object, TypeTable};
use crate::slots::unit_axis;

pub(crate) mod axis;
mod dimensions;
mod extreme_points;
mod geometric;
mod hole_diameters;
mod operands;
mod origin_proxy;
mod projected;

pub(crate) use hole_diameters::HoleDiameter;
use operands::{Form, PointPair};

const POINT_ON_CLASS: &str = "CLSID_JPointOn2d";
const ALIGN_HZ_CLASS: &str = "CLSID_JAlignHz2d";
const ALIGN_VT_CLASS: &str = "CLSID_JAlignVt2d";
const INTERSECT_CLASS: &str = "CLSID_JIntersect2d";

/// Keypoint selector bits in stored curve coordinates (§5.5).
pub(super) const SEL_START: u32 = 0x1;
pub(super) const SEL_END: u32 = 0x2;
pub(super) const SEL_CENTER: u32 = 0x4;
pub(super) const SEL_MIDPOINT: u32 = 0x20;
/// The selector of a sketch point itself.
pub(super) const SEL_POINT: u32 = 0x40;

/// The reason for a shorter record whose relation the saved geometry does not
/// decide.
const UNDECIDED: &str = "saved geometry does not decide the relation";

/// Why a relation is unread that names a topology proxy.
const PROXY_OPERAND: &str = "proxy operand";
/// Why a member is unread that is no relation the decoder knows.
pub(super) const UNSUPPORTED_CLASS: &str = "unsupported relation class";

const EPS_DIR: f64 = 1e-6;
const EPS_POINT_FIT_MM: f64 = 1e-2;

/// The keypoint selector of point `number` of a line, an arc or a circle, in
/// stored curve coordinates (§5.5).
pub(super) fn point_selector(curve: &PlanarCurve, number: u32) -> Option<u32> {
    match (curve, number) {
        (PlanarCurve::Line { .. }, 0) | (PlanarCurve::Arc { .. }, 1) => Some(SEL_START),
        (PlanarCurve::Line { .. }, 1) | (PlanarCurve::Arc { .. }, 2) => Some(SEL_END),
        (PlanarCurve::Line { .. }, 2) => Some(SEL_MIDPOINT),
        (PlanarCurve::Arc { .. } | PlanarCurve::Circle { .. }, 0) => Some(SEL_CENTER),
        _ => None,
    }
}

/// [`point_selector`], and the ends of a spline and a hole or sketch point.
pub(super) fn point_number_selector(curve: &PlanarCurve, number: u32) -> Option<u32> {
    match (curve, number) {
        (PlanarCurve::Nurbs(_), 0) => Some(SEL_START),
        (PlanarCurve::Nurbs(_), 1) => Some(SEL_END),
        (PlanarCurve::Point(_), 0) => Some(SEL_CENTER),
        _ => point_selector(curve, number),
    }
}

pub(super) enum MemberOutcome {
    Emitted,
    Unread(&'static str),
    Disagrees(&'static str),
    /// A diameter that the hole step of the profile can state (§5.5).
    HoleDiameter(HoleDiameter),
}

pub(super) struct RelationCtx<'a, 'c> {
    pub(super) ctx: &'a DecodeContext<'c>,
    pub(super) cluster: &'a Cluster<'c>,
    pub(super) types: &'a TypeTable,
    pub(super) listed_index: &'a ListedIndex<'a>,
    pub(super) sketch: &'a SketchContext,
    pub(super) source_profile: u32,
    pub(super) keypoints: &'a mut Keypoints,
    pub(super) out: &'a mut ProjectedRelations,
}

impl RelationCtx<'_, '_> {
    pub(super) fn emit(
        &mut self,
        id: SketchConstraintId,
        operation: &'static str,
        relation: SketchRelation<Planar>,
    ) -> Result<(), CodecError> {
        self.ctx.charge_entities(1, operation)?;
        let sketch = self.sketch.sketch.clone();
        self.out
            .constraints
            .push(make_constraint(id, sketch, relation));
        Ok(())
    }

    pub(super) fn missing_operand_reason(&self, ids: &[u32]) -> &'static str {
        if ids.contains(&0) {
            "null operand"
        } else if ids.iter().any(|&id| {
            self.cluster
                .object_of_class(self.types, id, PROXY_CLASS)
                .is_some()
        }) {
            PROXY_OPERAND
        } else {
            "operand not in sketch"
        }
    }
}

pub(super) struct SketchContext {
    pub(super) profile: u32,
    /// The first feature that uses the sketch.
    pub(super) user_object: u32,
    pub(super) sketch: SketchId,
    pub(super) frame: FrameValue,
    pub(super) curves: BTreeMap<u32, (SketchEntityId, PlanarCurve)>,
    pub(super) construction: BTreeSet<u32>,
    pub(super) cw_arcs: BTreeSet<u32>,
    /// The members that are sketch points and not hole positions.
    pub(super) points: BTreeSet<u32>,
    pub(super) members: Vec<(u32, u32)>,
    pub(super) extra_unread: Vec<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum PointKind {
    Start,
    End,
    Center,
    Midpoint,
}

impl PointKind {
    fn tag(self) -> IdentityKey {
        match self {
            Self::Start => cadmpeg_ir::identity_key!("start"),
            Self::End => cadmpeg_ir::identity_key!("end"),
            Self::Center => cadmpeg_ir::identity_key!("center"),
            Self::Midpoint => cadmpeg_ir::identity_key!("midpoint"),
        }
    }

    fn role(self) -> Option<DefiningRole> {
        match self {
            Self::Start => Some(DefiningRole::Start),
            Self::End => Some(DefiningRole::End),
            Self::Center => Some(DefiningRole::Center),
            Self::Midpoint => None,
        }
    }
}

pub(super) enum PointPlan {
    Existing {
        id: SketchEntityId,
        coords: Option<(f64, f64)>,
    },
    Mint {
        member: u32,
        curve_id: SketchEntityId,
        kind: PointKind,
        position: FinitePoint2,
    },
}

pub(super) struct Keypoints {
    profile: u32,
    sketch: SketchId,
    construction: BTreeSet<u32>,
    minted: BTreeMap<(u32, PointKind), SketchEntityId>,
    coords: BTreeMap<SketchEntityId, (f64, f64)>,
}

impl Keypoints {
    fn new(profile: u32, sketch: SketchId, construction: BTreeSet<u32>) -> Self {
        Self {
            profile,
            sketch,
            construction,
            minted: BTreeMap::new(),
            coords: BTreeMap::new(),
        }
    }

    pub(super) fn coords(&self, plan: &PointPlan) -> Option<(f64, f64)> {
        match plan {
            PointPlan::Mint { position, .. } => {
                let p = position.get();
                Some((p.u, p.v))
            }
            PointPlan::Existing { id, coords } => {
                (*coords).or_else(|| self.coords.get(id).copied())
            }
        }
    }

    fn plan(&self, sketch: &SketchContext, member: u32, selector: u32) -> Option<PointPlan> {
        let (curve_id, curve) = sketch.curves.get(&member)?;
        if let PlanarCurve::Point(point) = curve {
            let p = point.get();
            let named = selector == SEL_CENTER
                || (selector == SEL_POINT && sketch.points.contains(&member));
            return named.then(|| PointPlan::Existing {
                id: curve_id.clone(),
                coords: Some((p.u, p.v)),
            });
        }
        let cw = sketch.cw_arcs.contains(&member);
        let kind = match selector {
            SEL_START if cw => PointKind::End,
            SEL_START => PointKind::Start,
            SEL_END if cw => PointKind::Start,
            SEL_END => PointKind::End,
            SEL_CENTER => PointKind::Center,
            SEL_MIDPOINT => PointKind::Midpoint,
            _ => return None,
        };
        self.plan_canonical(sketch, member, kind)
    }

    /// Resolve a canonical curve point kind without clockwise arc swapping.
    pub(super) fn plan_canonical(
        &self,
        sketch: &SketchContext,
        member: u32,
        kind: PointKind,
    ) -> Option<PointPlan> {
        let (curve_id, curve) = sketch.curves.get(&member)?;
        let key = (member, kind);
        if let Some(id) = self.minted.get(&key) {
            return Some(PointPlan::Existing {
                id: id.clone(),
                coords: self.coords.get(id).copied(),
            });
        }
        let coords = point_position(curve, kind)?;
        let position = FinitePoint2::new(Point2 {
            u: coords.0,
            v: coords.1,
        })?;
        Some(PointPlan::Mint {
            member,
            curve_id: curve_id.clone(),
            kind,
            position,
        })
    }

    pub(super) fn realize(
        &mut self,
        ctx: &DecodeContext<'_>,
        plan: PointPlan,
        out: &mut ProjectedRelations,
    ) -> Result<SketchEntityId, CodecError> {
        match plan {
            PointPlan::Existing { id, .. } => Ok(id),
            PointPlan::Mint {
                member,
                curve_id,
                kind,
                position,
            } => {
                let entity_ns =
                    cadmpeg_ir::identity_namespace!("solidedge", "model", "sketch_entity");
                let id = SketchEntityId::compose(
                    &entity_ns,
                    IdentityKey::from(self.profile)
                        .dash(member)
                        .dash(kind.tag()),
                );
                let roles = kind
                    .role()
                    .into_iter()
                    .map(|role| EntityRole {
                        of: curve_id.clone(),
                        role,
                    })
                    .collect();
                ctx.charge_entities(1, "project Solid Edge sketch keypoint entity")?;
                out.entities.push(SketchEntity {
                    roles,
                    construction: self.construction.contains(&member).then_some(true),
                    ..SketchEntity::new(
                        id.clone(),
                        self.sketch.clone(),
                        EntityDefinition::Free(PlanarCurve::Point(position)),
                    )
                });
                if kind == PointKind::Midpoint {
                    let ns =
                        cadmpeg_ir::identity_namespace!("solidedge", "model", "sketch_constraint");
                    let constraint_id = SketchConstraintId::compose(
                        &ns,
                        IdentityKey::from(self.profile)
                            .dash(member)
                            .dash(cadmpeg_ir::identity_key!("midpoint")),
                    );
                    ctx.charge_entities(1, "project Solid Edge sketch midpoint constraint")?;
                    out.constraints.push(make_constraint(
                        constraint_id,
                        self.sketch.clone(),
                        SketchRelation::Midpoint {
                            point: id.clone(),
                            of: Operand::Entity(curve_id),
                        },
                    ));
                }
                self.minted.insert((member, kind), id.clone());
                let p = position.get();
                self.coords.insert(id.clone(), (p.u, p.v));
                Ok(id)
            }
        }
    }
}

pub(super) fn point_position(curve: &PlanarCurve, kind: PointKind) -> Option<(f64, f64)> {
    match kind {
        PointKind::Start => curve_ends(curve).ok().flatten().map(|[start, _]| start),
        PointKind::End => curve_ends(curve).ok().flatten().map(|[_, end]| end),
        PointKind::Center => curve.center().map(|center| (center.u, center.v)),
        PointKind::Midpoint => match curve {
            PlanarCurve::Line { start, end } => {
                let (a, b) = (start.get(), end.get());
                Some(((a.u + b.u) * 0.5, (a.v + b.v) * 0.5))
            }
            PlanarCurve::Arc { start, end, .. }
            | PlanarCurve::Ellipse {
                range: Some([start, end]),
                ..
            } => curve
                .conic_point(0.5 * (start.get() + end.get()))
                .map(|point| (point.u, point.v)),
            _ => None,
        },
    }
}

pub(crate) fn constraint_id(profile: u32, member: u32) -> SketchConstraintId {
    let ns = cadmpeg_ir::identity_namespace!("solidedge", "model", "sketch_constraint");
    SketchConstraintId::compose(&ns, IdentityKey::from(profile).dash(member))
}

pub(super) fn constraint_id_indexed(profile: u32, member: u32, index: u32) -> SketchConstraintId {
    let ns = cadmpeg_ir::identity_namespace!("solidedge", "model", "sketch_constraint");
    SketchConstraintId::compose(&ns, IdentityKey::from(profile).dash(member).dash(index))
}

pub(super) fn make_constraint(
    id: SketchConstraintId,
    sketch: SketchId,
    relation: SketchRelation<Planar>,
) -> SketchConstraint<Planar> {
    SketchConstraint::new(id, sketch, relation)
}

pub(super) fn aligned_to_x(dx: f64, dy: f64) -> bool {
    unit_axis(Vector3::new(dx, dy, 0.0), EPS_DIR).is_some() && dy.abs() <= EPS_DIR
}

pub(super) fn project(
    ctx: &DecodeContext<'_>,
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed_index: &ListedIndex<'_>,
    sketches: &[SketchContext],
) -> Result<ProjectedRelations, CodecError> {
    let mut out = ProjectedRelations::default();
    for sketch in sketches {
        for &member_id in &sketch.extra_unread {
            let class = cluster
                .object(member_id)
                .and_then(|object| types.class_name(object.form, object.flags))
                .unwrap_or("unknown");
            add_count(&mut out.unread, class, "unmatched trailing-list entry")?;
        }
        let mut keypoints = Keypoints::new(
            sketch.profile,
            sketch.sketch.clone(),
            sketch.construction.clone(),
        );
        let mut unused_proxies = projected::listed_proxies(cluster, types, sketch);
        for &(source_profile, member_id) in &sketch.members {
            let Some(object) = cluster.object(member_id) else {
                add_count(&mut out.unread, "unknown", "member object absent")?;
                continue;
            };
            let Some(class) = types.class_name(object.form, object.flags) else {
                add_count(&mut out.unread, "unknown", "member has no class")?;
                continue;
            };
            if class == PROXY_CLASS {
                continue;
            }
            let mut rctx = RelationCtx {
                ctx,
                cluster,
                types,
                listed_index,
                sketch,
                source_profile,
                keypoints: &mut keypoints,
                out: &mut out,
            };
            if !unused_proxies.is_empty() {
                for operand in projected::operand_ids(&rctx, class, object.bytes) {
                    unused_proxies.remove(&operand);
                }
            }
            let outcome = match project_member(&mut rctx, class, &object)? {
                MemberOutcome::Unread(PROXY_OPERAND) => {
                    projected::project_member(&mut rctx, class, &object)?
                        .unwrap_or(MemberOutcome::Unread(PROXY_OPERAND))
                }
                outcome => outcome,
            };
            match outcome {
                MemberOutcome::Emitted => {}
                MemberOutcome::Unread(reason) => add_count(&mut out.unread, class, reason)?,
                MemberOutcome::Disagrees(reason) => add_count(&mut out.disagrees, class, reason)?,
                MemberOutcome::HoleDiameter(dimension) => out.hole_diameters.push(dimension),
            }
        }
        out.unused_proxies.extend(unused_proxies);
    }
    out.projections_with_other_ends
        .retain(|id| !out.derived.contains_key(id));
    out.entities.sort_by(|a, b| a.id.cmp(&b.id));
    out.constraints.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(out)
}

#[derive(Default)]
pub(super) struct ProjectedRelations {
    /// The topology proxies that a sketch lists and that none of its relations
    /// names, for each sketch.
    pub(super) unused_proxies: Vec<u32>,
    /// Fix relations whose point number is read by an assumption (§5.5).
    pub(super) assumed_fixed_points: usize,
    pub(super) assumed_states: usize,
    pub(super) assumed_points: usize,
    /// The dimensions of a kind whose meaning is an assumption (§5.5).
    pub(super) assumed_kinds: usize,
    /// The dimensions between two sketch curves that use an assumed reference
    /// line (§5.5).
    pub(super) assumed_references: usize,
    /// The dimensions that use a point by a point index whose meaning in their
    /// record form is an assumption (§5.5).
    pub(super) assumed_indices: usize,
    /// The relations and dimensions that read a selector as an extreme point of
    /// an arc or a circle (§5.5).
    pub(super) assumed_extremes: usize,
    /// Sketch curves without a derivation that lie on a projected curve with
    /// other ends.
    pub(super) projections_with_other_ends: BTreeSet<SketchEntityId>,
    /// The relations to a proxy that has the tag of an older save (§5.5).
    pub(super) assumed_proxy_tags: usize,
    /// The relations that use a projected curve by assumption (§5.5).
    pub(super) assumed_projected_operands: usize,
    /// The sketch curves that are projections of an element of another
    /// document (§5.5).
    pub(super) external_projections: usize,
    /// The relations that use a projected spline, which is read as polynomial.
    pub(super) polynomial_operands: usize,
    pub(super) entities: Vec<SketchEntity<Planar>>,
    pub(super) constraints: Vec<SketchConstraint<Planar>>,
    pub(super) derived: BTreeMap<SketchEntityId, Derivation>,
    pub(super) unread: BTreeMap<(String, &'static str), usize>,
    pub(super) disagrees: BTreeMap<(String, &'static str), usize>,
    pub(super) hole_diameters: Vec<HoleDiameter>,
}

fn add_count(
    counts: &mut BTreeMap<(String, &'static str), usize>,
    class: &str,
    reason: &'static str,
) -> Result<(), CodecError> {
    let slot = counts.entry((class.to_owned(), reason)).or_insert(0);
    *slot = slot
        .checked_add(1)
        .ok_or_else(|| CodecError::malformed("sketch member count overflows"))?;
    Ok(())
}

fn project_member(
    rctx: &mut RelationCtx<'_, '_>,
    class: &str,
    object: &Object<'_>,
) -> Result<MemberOutcome, CodecError> {
    match class {
        KEYPOINT_CLASS => project_keypoint(rctx, object),
        POINT_ON_CLASS => project_point_on(rctx, object),
        ALIGN_HZ_CLASS => project_align(rctx, object, false),
        ALIGN_VT_CLASS => project_align(rctx, object, true),
        INTERSECT_CLASS => project_intersect(rctx, object),
        _ => {
            if let Some(outcome) = geometric::project_member(rctx, class, object)? {
                return Ok(outcome);
            }
            Ok(dimensions::project_member(rctx, class, object)?
                .unwrap_or(MemberOutcome::Unread(UNSUPPORTED_CLASS)))
        }
    }
}

#[derive(Clone, Copy)]
enum PointRelationKind {
    Coincident,
    Horizontal,
    Vertical,
}

fn project_keypoint(
    rctx: &mut RelationCtx<'_, '_>,
    object: &Object<'_>,
) -> Result<MemberOutcome, CodecError> {
    let pair = match operands::keypoint(rctx, object.bytes) {
        Ok(pair) => pair,
        Err(reason) => return Ok(MemberOutcome::Unread(reason)),
    };
    let [(first, _), (second, _)] = pair.points;
    if first == second {
        return Ok(MemberOutcome::Unread("self-referencing keypoint"));
    }
    if let Some(outcome) = extreme_points::project_shared(rctx, object, &pair)? {
        return Ok(outcome);
    }
    project_points(
        rctx,
        object,
        &pair,
        "project Solid Edge sketch keypoint constraint",
        PointRelationKind::Coincident,
    )
}

/// Whether two points a step `(u, v)` apart have the relation.
fn points_fit(kind: PointRelationKind, (u, v): (f64, f64)) -> bool {
    let [first, second] = [Shape::point([0.0, 0.0]), Shape::point([u, v])];
    let within = dimensions::Within(EPS_POINT_FIT_MM);
    match kind {
        PointRelationKind::Coincident => first.meets(second, &within),
        PointRelationKind::Horizontal => first.one_height(second, &within),
        PointRelationKind::Vertical => first.one_width(second, &within),
    }
    .is_some_and(Residual::holds)
}

/// Whether the saved point is on the line or the circle of `curve`. Another
/// curve does not decide it.
fn meets_curve(point: Option<(f64, f64)>, curve: &PlanarCurve) -> Option<bool> {
    point
        .zip(Shape::of_planar(curve))
        .and_then(|((u, v), curve)| Shape::point([u, v]).meets(curve, &dimensions::SavedGeometry))
        .filter(|residual| !residual.off().is_nan())
        .map(|residual| residual.holds() || residual.off() <= EPS_POINT_FIT_MM)
}

fn misses_curve(point: Option<(f64, f64)>, curve: &PlanarCurve) -> bool {
    meets_curve(point, curve) == Some(false)
}

/// [`meets_curve`], and for another curve whether the point is on it. An
/// elliptical arc counts with its whole ellipse, as an arc does with its circle.
fn lies_on_curve(point: Option<(f64, f64)>, curve: &PlanarCurve) -> bool {
    meets_curve(point, curve).unwrap_or_else(|| {
        let mut whole = curve.clone();
        if let PlanarCurve::Ellipse { range, .. } = &mut whole {
            *range = None;
        }
        point.is_some_and(|(u, v)| whole.passes_through(Point2 { u, v }, EPS_POINT_FIT_MM))
    })
}

fn build_point_relation(
    kind: PointRelationKind,
    a: Operand<Planar>,
    b: Operand<Planar>,
) -> SketchRelation<Planar> {
    match kind {
        PointRelationKind::Coincident => SketchRelation::Coincident { a, b },
        PointRelationKind::Horizontal => SketchRelation::Horizontal { a, b: Some(b) },
        PointRelationKind::Vertical => SketchRelation::Vertical { a, b: Some(b) },
    }
}

fn project_points(
    rctx: &mut RelationCtx<'_, '_>,
    object: &Object<'_>,
    pair: &PointPair,
    operation: &'static str,
    kind: PointRelationKind,
) -> Result<MemberOutcome, CodecError> {
    let [(first, sel_a), (second, sel_b)] = pair.points;
    let has_first = rctx.sketch.curves.contains_key(&first);
    let has_second = rctx.sketch.curves.contains_key(&second);
    if has_first && has_second {
        let (Some(plan_a), Some(plan_b)) = (
            rctx.keypoints.plan(rctx.sketch, first, sel_a),
            rctx.keypoints.plan(rctx.sketch, second, sel_b),
        ) else {
            return Ok(MemberOutcome::Unread("unsupported keypoint selector"));
        };
        if let (Some(a), Some(b)) = (
            rctx.keypoints.coords(&plan_a),
            rctx.keypoints.coords(&plan_b),
        ) {
            if !points_fit(kind, (a.0 - b.0, a.1 - b.1)) {
                return Ok(MemberOutcome::Disagrees(
                    "the saved points do not have the relation",
                ));
            }
        } else if pair.form == Form::Short {
            return Ok(MemberOutcome::Unread(UNDECIDED));
        }
        let a = rctx.keypoints.realize(rctx.ctx, plan_a, rctx.out)?;
        let b = rctx.keypoints.realize(rctx.ctx, plan_b, rctx.out)?;
        rctx.emit(
            constraint_id(rctx.source_profile, object.id),
            operation,
            build_point_relation(kind, Operand::Entity(a), Operand::Entity(b)),
        )?;
        return Ok(MemberOutcome::Emitted);
    }
    if pair.form == Form::Full && has_first ^ has_second {
        let (curve_member, curve_sel, proxy_member, proxy_sel, proxy_first) = if has_first {
            (first, sel_a, second, sel_b, false)
        } else {
            (second, sel_b, first, sel_a, true)
        };
        if let Some(target) = origin_proxy::resolve_origin_point(
            rctx.cluster,
            rctx.types,
            rctx.listed_index,
            &rctx.sketch.frame,
            proxy_member,
            proxy_sel,
        )
        .or_else(|| {
            origin_proxy::resolve_projected_point(
                rctx.cluster,
                rctx.types,
                &rctx.sketch.frame,
                proxy_member,
                proxy_sel,
            )
        }) {
            let Some(plan) = rctx.keypoints.plan(rctx.sketch, curve_member, curve_sel) else {
                return Ok(MemberOutcome::Unread("unsupported keypoint selector"));
            };
            if rctx
                .keypoints
                .coords(&plan)
                .is_some_and(|(u, v)| points_fit(kind, (u - target.u, v - target.v)))
            {
                let entity = rctx.keypoints.realize(rctx.ctx, plan, rctx.out)?;
                projected::count_spline(rctx, &target.operand)?;
                let (a, b) = if proxy_first {
                    (target.operand, Operand::Entity(entity))
                } else {
                    (Operand::Entity(entity), target.operand)
                };
                rctx.emit(
                    constraint_id(rctx.source_profile, object.id),
                    operation,
                    build_point_relation(kind, a, b),
                )?;
                return Ok(MemberOutcome::Emitted);
            }
        }
    }
    Ok(MemberOutcome::Unread(
        rctx.missing_operand_reason(&[first, second]),
    ))
}

fn project_point_on(
    rctx: &mut RelationCtx<'_, '_>,
    object: &Object<'_>,
) -> Result<MemberOutcome, CodecError> {
    let operands::PointOnCurve {
        owner,
        selector: sel,
        curve,
        form,
    } = match operands::point_on(rctx, object.bytes) {
        Ok(operands) => operands,
        Err(reason) => return Ok(MemberOutcome::Unread(reason)),
    };
    let Some(plan_a) = rctx.keypoints.plan(rctx.sketch, owner, sel) else {
        if !rctx.sketch.curves.contains_key(&owner) {
            return Ok(MemberOutcome::Unread(
                rctx.missing_operand_reason(&[owner, curve]),
            ));
        }
        return Ok(MemberOutcome::Unread("unsupported keypoint selector"));
    };
    if let Some((curve_id, saved)) = rctx.sketch.curves.get(&curve) {
        let curve_id = curve_id.clone();
        let coords = rctx.keypoints.coords(&plan_a);
        let misses = match form {
            Form::Full => misses_curve(coords, saved),
            Form::Short => !lies_on_curve(coords, saved),
        };
        if misses {
            return Ok(MemberOutcome::Disagrees(
                "the saved point is not on the curve",
            ));
        }
        let a = rctx.keypoints.realize(rctx.ctx, plan_a, rctx.out)?;
        rctx.emit(
            constraint_id(rctx.source_profile, object.id),
            "project Solid Edge sketch point-on constraint",
            SketchRelation::Coincident {
                a: Operand::Entity(a),
                b: Operand::Entity(curve_id),
            },
        )?;
        return Ok(MemberOutcome::Emitted);
    }
    if form == Form::Short {
        return Ok(MemberOutcome::Unread(
            rctx.missing_operand_reason(&[owner, curve]),
        ));
    }
    if let Some(line) = origin_proxy::resolve_ref_plane_line(
        rctx.cluster,
        rctx.types,
        rctx.listed_index,
        rctx.sketch.user_object,
        &rctx.sketch.frame,
        curve,
    ) {
        if rctx.keypoints.coords(&plan_a).is_some_and(|(u, v)| {
            let within = dimensions::Within(EPS_POINT_FIT_MM);
            Shape::point([u, v])
                .meets(Shape::Line(line.straight()), &within)
                .is_some_and(Residual::holds)
        }) {
            let a = rctx.keypoints.realize(rctx.ctx, plan_a, rctx.out)?;
            rctx.emit(
                constraint_id(rctx.source_profile, object.id),
                "project Solid Edge sketch point-on constraint",
                SketchRelation::Coincident {
                    a: Operand::Entity(a),
                    b: line.operand,
                },
            )?;
            return Ok(MemberOutcome::Emitted);
        }
    }
    Ok(MemberOutcome::Unread(
        rctx.missing_operand_reason(&[owner, curve]),
    ))
}

fn project_align(
    rctx: &mut RelationCtx<'_, '_>,
    object: &Object<'_>,
    vertical: bool,
) -> Result<MemberOutcome, CodecError> {
    let pair = match operands::align(rctx, object.bytes) {
        Ok(pair) => pair,
        Err(reason) => return Ok(MemberOutcome::Unread(reason)),
    };
    project_points(
        rctx,
        object,
        &pair,
        "project Solid Edge sketch alignment constraint",
        if vertical {
            PointRelationKind::Vertical
        } else {
            PointRelationKind::Horizontal
        },
    )
}

fn project_intersect(
    rctx: &mut RelationCtx<'_, '_>,
    object: &Object<'_>,
) -> Result<MemberOutcome, CodecError> {
    let b = object.bytes;
    if b.len() != intersect_2d::LEN {
        return Ok(MemberOutcome::Unread("unexpected record length"));
    }
    let (Some(target), Some(first), Some(second), Some(sel)) = (
        View::u32_le_at(b, intersect_2d::TARGET),
        View::u32_le_at(b, intersect_2d::FIRST_CURVE),
        View::u32_le_at(b, intersect_2d::SECOND_CURVE),
        View::u32_le_at(b, intersect_2d::TARGET_SELECTOR),
    ) else {
        return Ok(MemberOutcome::Unread("unexpected record length"));
    };
    let (true, Some((c1, saved_1)), Some((c2, saved_2))) = (
        rctx.sketch.curves.contains_key(&target),
        rctx.sketch.curves.get(&first),
        rctx.sketch.curves.get(&second),
    ) else {
        return Ok(MemberOutcome::Unread(
            rctx.missing_operand_reason(&[target, first, second]),
        ));
    };
    let (c1, c2) = (c1.clone(), c2.clone());
    let Some(plan_pt) = rctx.keypoints.plan(rctx.sketch, target, sel) else {
        return Ok(MemberOutcome::Unread("unsupported keypoint selector"));
    };
    let coords = rctx.keypoints.coords(&plan_pt);
    if misses_curve(coords, saved_1) || misses_curve(coords, saved_2) {
        return Ok(MemberOutcome::Disagrees(
            "the saved point is not on both curves",
        ));
    }
    let point = rctx.keypoints.realize(rctx.ctx, plan_pt, rctx.out)?;
    for (curve, index) in [(c1, 0_u32), (c2, 1_u32)] {
        rctx.emit(
            constraint_id_indexed(rctx.source_profile, object.id, index),
            "project Solid Edge sketch intersection constraint",
            SketchRelation::Coincident {
                a: Operand::Entity(point.clone()),
                b: Operand::Entity(curve),
            },
        )?;
    }
    Ok(MemberOutcome::Emitted)
}

#[cfg(test)]
mod tests;
