// SPDX-License-Identifier: Apache-2.0
//! Sketch constraints and dimensions (`docs/formats/solidedge.md` §5.5).
//!
//! Each supported profile member is projected into neutral planar sketch
//! constraints over the owning sketch's entities. Unread members, proxy
//! operands and unsupported selector bits stay counted by class in
//! `sketch.relations-unread`.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::construction::FrameValue;
use cadmpeg_ir::design::ids::{SketchConstraintId, SketchEntityId, SketchId};
use cadmpeg_ir::design::ops::sketch::{
    DefiningRole, EntityDefinition, EntityRole, Operand, Planar, PlanarCurve, SketchConstraint,
    SketchEntity, SketchRelation,
};
use cadmpeg_ir::design::options::NativeOptions;
use cadmpeg_ir::design::sketch_measure::Shape;
use cadmpeg_ir::design::selection::PrincipalEntity;
use cadmpeg_ir::ids::IdentityKey;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::units::FinitePoint2;

use super::current_members::curve_ends;
use super::KEYPOINT_CLASS;
use crate::features::ListedIndex;
use crate::layout::{align_2d, intersect_2d, keypoint_2d, point_on_2d};
use crate::proxy::PROXY_CLASS;
use crate::psm::{Cluster, Object, TypeTable};

mod dimensions;
mod geometric;
mod origin_proxy;

const POINT_ON_CLASS: &str = "CLSID_JPointOn2d";
const ALIGN_HZ_CLASS: &str = "CLSID_JAlignHz2d";
const ALIGN_VT_CLASS: &str = "CLSID_JAlignVt2d";
const INTERSECT_CLASS: &str = "CLSID_JIntersect2d";

/// Keypoint selector bits in stored curve coordinates (§5.5).
pub(super) const SEL_START: u32 = 0x1;
pub(super) const SEL_END: u32 = 0x2;
pub(super) const SEL_CENTER: u32 = 0x4;
pub(super) const SEL_MIDPOINT: u32 = 0x20;

const EPS_DIR: f64 = 1e-6;
const EPS_ORIGIN_FIT_MM: f64 = 1e-2;

pub(super) enum MemberOutcome {
    Emitted,
    Unread(&'static str),
    Disagrees(&'static str),
}

pub(super) struct RelationCtx<'a, 'c> {
    pub(super) ctx: &'a DecodeContext<'c>,
    pub(super) cluster: &'a Cluster<'c>,
    pub(super) types: &'a TypeTable,
    pub(super) listed_index: &'a ListedIndex<'a>,
    pub(super) sketch: &'a SketchContext,
    pub(super) source_profile: u32,
    class: &'a str,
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
        let residual = relation.residual(
            |operand| match operand {
                Operand::Entity(id) => self
                    .sketch
                    .curves
                    .values()
                    .find(|(curve_id, _)| curve_id == id)
                    .and_then(|(_, curve)| Shape::of_planar(curve))
                    .or_else(|| {
                        self.out
                            .entities
                            .iter()
                            .find(|entity| &entity.id == id)
                            .and_then(|entity| entity.definition.solved_curve())
                            .and_then(Shape::of_planar)
                    }),
                Operand::Frame(entity) => Shape::of_frame(*entity),
                _ => None,
            },
            None,
            &dimensions::SavedGeometry,
        );
        if residual.is_some_and(|residual| !residual.holds()) {
            add_count(
                &mut self.out.disagrees,
                self.class,
                "operands do not meet the relation",
            )?;
        }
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
                .object(id)
                .and_then(|object| self.types.class_name(object.form, object.flags))
                == Some(PROXY_CLASS)
        }) {
            "proxy operand"
        } else {
            "operand not in sketch"
        }
    }
}

pub(super) struct SketchContext {
    pub(super) profile: u32,
    pub(super) owner_object: u32,
    pub(super) sketch: SketchId,
    pub(super) frame: FrameValue,
    pub(super) curves: BTreeMap<u32, (SketchEntityId, PlanarCurve)>,
    pub(super) construction: BTreeSet<u32>,
    pub(super) cw_arcs: BTreeSet<u32>,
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
            return (selector == SEL_CENTER).then(|| PointPlan::Existing {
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
                    id: id.clone(),
                    sketch: self.sketch.clone(),
                    definition: EntityDefinition::Free(PlanarCurve::Point(position)),
                    roles,
                    construction: self.construction.contains(&member).then_some(true),
                    centerline: None,
                    native: None,
                    native_options: NativeOptions::new(),
                    source_settings: NativeOptions::new(),
                    native_ref: None,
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
    SketchConstraint {
        id,
        sketch,
        relation,
        name: None,
        active: None,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
        native_ref: None,
    }
}

pub(super) fn aligned_to_x(dx: f64, dy: f64) -> bool {
    dx.is_finite() && dy.is_finite() && (dx.hypot(dy) - 1.0).abs() <= EPS_DIR && dy.abs() <= EPS_DIR
}

pub(super) fn project(
    ctx: &DecodeContext<'_>,
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed_index: &ListedIndex<'_>,
    sketches: &[SketchContext],
) -> Result<ProjectedRelations, CodecError> {
    let mut out = ProjectedRelations {
        entities: Vec::new(),
        constraints: Vec::new(),
        unread: BTreeMap::new(),
        disagrees: BTreeMap::new(),
        assumed_dimensions: 0,
    };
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
        for &(source_profile, member_id) in &sketch.members {
            let Some(object) = cluster.object(member_id) else {
                add_count(&mut out.unread, "unknown", "member object absent")?;
                continue;
            };
            let Some(class) = types.class_name(object.form, object.flags) else {
                add_count(&mut out.unread, "unknown", "member has no class")?;
                continue;
            };
            let mut rctx = RelationCtx {
                ctx,
                cluster,
                types,
                listed_index,
                sketch,
                source_profile,
                class,
                keypoints: &mut keypoints,
                out: &mut out,
            };
            match project_member(&mut rctx, class, &object)? {
                MemberOutcome::Emitted => {}
                MemberOutcome::Unread(reason) => add_count(&mut out.unread, class, reason)?,
                MemberOutcome::Disagrees(reason) => add_count(&mut out.disagrees, class, reason)?,
            }
        }
    }
    out.entities.sort_by(|a, b| a.id.cmp(&b.id));
    out.constraints.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(out)
}

pub(super) struct ProjectedRelations {
    pub(super) assumed_dimensions: usize,
    pub(super) entities: Vec<SketchEntity<Planar>>,
    pub(super) constraints: Vec<SketchConstraint<Planar>>,
    pub(super) unread: BTreeMap<(String, &'static str), usize>,
    pub(super) disagrees: BTreeMap<(String, &'static str), usize>,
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
                .unwrap_or(MemberOutcome::Unread("unsupported relation class")))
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
    let b = object.bytes;
    if b.len() != keypoint_2d::LEN {
        return Ok(MemberOutcome::Unread("unexpected record length"));
    }
    let (Some(first), Some(second), Some(sel_a), Some(sel_b)) = (
        View::u32_le_at(b, keypoint_2d::FIRST),
        View::u32_le_at(b, keypoint_2d::SECOND),
        View::u32_le_at(b, keypoint_2d::FIRST_SELECTOR),
        View::u32_le_at(b, keypoint_2d::SECOND_SELECTOR),
    ) else {
        return Ok(MemberOutcome::Unread("unexpected record length"));
    };
    if first == second {
        return Ok(MemberOutcome::Unread("self-referencing keypoint"));
    }
    project_points(
        rctx,
        object,
        [(first, sel_a), (second, sel_b)],
        "project Solid Edge sketch keypoint constraint",
        PointRelationKind::Coincident,
    )
}

fn origin_fit(kind: PointRelationKind, (u, v): (f64, f64)) -> bool {
    match kind {
        PointRelationKind::Coincident => u.hypot(v) <= EPS_ORIGIN_FIT_MM,
        PointRelationKind::Horizontal => v.abs() <= EPS_ORIGIN_FIT_MM,
        PointRelationKind::Vertical => u.abs() <= EPS_ORIGIN_FIT_MM,
    }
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
    [(first, sel_a), (second, sel_b)]: [(u32, u32); 2],
    operation: &'static str,
    kind: PointRelationKind,
) -> Result<MemberOutcome, CodecError> {
    let has_first = rctx.sketch.curves.contains_key(&first);
    let has_second = rctx.sketch.curves.contains_key(&second);
    if has_first && has_second {
        let (Some(plan_a), Some(plan_b)) = (
            rctx.keypoints.plan(rctx.sketch, first, sel_a),
            rctx.keypoints.plan(rctx.sketch, second, sel_b),
        ) else {
            return Ok(MemberOutcome::Unread("unsupported keypoint selector"));
        };
        let a = rctx.keypoints.realize(rctx.ctx, plan_a, rctx.out)?;
        let b = rctx.keypoints.realize(rctx.ctx, plan_b, rctx.out)?;
        rctx.emit(
            constraint_id(rctx.source_profile, object.id),
            operation,
            build_point_relation(kind, Operand::Entity(a), Operand::Entity(b)),
        )?;
        return Ok(MemberOutcome::Emitted);
    }
    if has_first ^ has_second {
        let (curve_member, curve_sel, proxy_member, proxy_sel, proxy_first) = if has_first {
            (first, sel_a, second, sel_b, false)
        } else {
            (second, sel_b, first, sel_a, true)
        };
        if origin_proxy::resolves_to_frame_origin(
            rctx.cluster,
            rctx.types,
            &rctx.sketch.frame,
            proxy_member,
            proxy_sel,
        ) {
            let Some(plan) = rctx.keypoints.plan(rctx.sketch, curve_member, curve_sel) else {
                return Ok(MemberOutcome::Unread("unsupported keypoint selector"));
            };
            if rctx
                .keypoints
                .coords(&plan)
                .is_some_and(|coords| origin_fit(kind, coords))
            {
                let entity = rctx.keypoints.realize(rctx.ctx, plan, rctx.out)?;
                let (a, b) = if proxy_first {
                    (
                        Operand::Frame(PrincipalEntity::Origin),
                        Operand::Entity(entity),
                    )
                } else {
                    (
                        Operand::Entity(entity),
                        Operand::Frame(PrincipalEntity::Origin),
                    )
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
    let b = object.bytes;
    if b.len() != point_on_2d::LEN {
        return Ok(MemberOutcome::Unread("unexpected record length"));
    }
    let (Some(owner), Some(curve), Some(sel)) = (
        View::u32_le_at(b, point_on_2d::POINT_OWNER),
        View::u32_le_at(b, point_on_2d::CURVE),
        View::u32_le_at(b, point_on_2d::POINT_SELECTOR),
    ) else {
        return Ok(MemberOutcome::Unread("unexpected record length"));
    };
    let Some(plan_a) = rctx.keypoints.plan(rctx.sketch, owner, sel) else {
        if !rctx.sketch.curves.contains_key(&owner) {
            return Ok(MemberOutcome::Unread(
                rctx.missing_operand_reason(&[owner, curve]),
            ));
        }
        return Ok(MemberOutcome::Unread("unsupported keypoint selector"));
    };
    if let Some((curve_id, _)) = rctx.sketch.curves.get(&curve) {
        let curve_id = curve_id.clone();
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
    if let Some(line) = origin_proxy::resolve_ref_plane_line(
        rctx.cluster,
        rctx.types,
        rctx.listed_index,
        rctx.sketch.owner_object,
        &rctx.sketch.frame,
        curve,
    ) {
        if rctx
            .keypoints
            .coords(&plan_a)
            .is_some_and(|coords| line.signed_distance(coords).abs() <= EPS_ORIGIN_FIT_MM)
        {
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
    let b = object.bytes;
    if b.len() != align_2d::LEN {
        return Ok(MemberOutcome::Unread("unexpected record length"));
    }
    let (Some(ref_word), Some(first), Some(second), Some(sel_a), Some(sel_b), Some(dx), Some(dy)) = (
        View::u32_le_at(b, align_2d::REF_WORD),
        View::u32_le_at(b, align_2d::FIRST),
        View::u32_le_at(b, align_2d::SECOND),
        View::u32_le_at(b, align_2d::FIRST_SELECTOR),
        View::u32_le_at(b, align_2d::SECOND_SELECTOR),
        View::f64_le_at(b, align_2d::DIR_X),
        View::f64_le_at(b, align_2d::DIR_Y),
    ) else {
        return Ok(MemberOutcome::Unread("unexpected record length"));
    };
    if ref_word != 0 {
        return Ok(MemberOutcome::Unread("non-zero reference word"));
    }
    if !aligned_to_x(dx, dy) {
        return Ok(MemberOutcome::Unread("rotated reference direction"));
    }
    project_points(
        rctx,
        object,
        [(first, sel_a), (second, sel_b)],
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
    let (true, Some((c1, _)), Some((c2, _))) = (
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
