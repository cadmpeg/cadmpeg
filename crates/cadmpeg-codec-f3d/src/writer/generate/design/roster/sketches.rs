// SPDX-License-Identifier: Apache-2.0
//! The records of the `Sketch` items a Base Feature design writes before
//! its `Base Feature` (f3d.md §3.1, "Records of a Sketch item"): each item's
//! records in Fusion's creation order after the roster, the `SketchesRoot`
//! node, and the sketch collection that lists the sketches.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

pub(super) mod dimensions;

use std::collections::HashMap;

use cadmpeg_core::CodecError;

use super::super::base_feature::{timestamp_table, DURATION, EPOCH};
use super::super::frames::DesignRecords;
use super::super::shapes::{SketchPointShape, SketchRelationShape};
use super::super::sketch::{
    CurveGeometry, Entity, OriginPlane, PlannedSketch, RelationKind, Support,
};
use super::super::types;
use super::super::{Culprit, Part, RecordFailure};
use super::{count, Context, AGGREGATE};
use crate::writer::generate::presentation::TypeRow;
use cadmpeg_ir::math::portable::Portable;

const FIRST_IDENTITY: u64 = 100;
/// The record of type `0C5DAB90-715E-49EA-A56E-E30F2328F43E` the sketch
/// collection names.
const CURVE_COLLECTION: u32 = 22;
/// The component record (type `5D15E992-1E93-4D79-A553-10D2624148AE`).
pub(super) const COMPONENT: u32 = 205;
pub(super) const OWNER_COLLECTION: u32 = 199;
/// The secondary identity of every written sketch curve, the null value; a
/// profile-loop entry, its side face's curve record and its sketch links
/// store the curve's (f3d.md §3.1, "Tracked results of a profile with
/// circular holes" and "Sketch links of the start cap").
pub(in crate::writer::generate::design) const CURVE_SECONDARY_IDENTITY: u64 = 0;
pub(in crate::writer::generate::design) const ORIGIN_POINT: u32 = 25;
pub(in crate::writer::generate::design) const ORIGIN_AXES: u32 = 26;
pub(in crate::writer::generate::design) const ORIGIN_PLANES: u32 = 29;

/// The record of the origin plane `plane`.
pub(super) const fn origin_plane_record(plane: OriginPlane) -> u32 {
    match plane {
        OriginPlane::Xy => ORIGIN_PLANES,
        OriginPlane::Xz => ORIGIN_PLANES + 1,
        OriginPlane::Yz => ORIGIN_PLANES + 2,
    }
}
pub(in crate::writer::generate::design) const FAMILY: &str = "Sketch";
pub(super) const NULL_GUID: &str = "00000000-0000-0000-0000-000000000000";
const GENESIS: u64 = 2;
const CIRCULAR_GENESIS: u64 = 0;
const SKETCH_WORD: u32 = 7;
const ORIGIN_FLAGS: [u8; 8] = [0, 0, 0, 1, 1, 1, 0, 0];
const TRACKING_FLAGS: [u8; 3] = [1, 1, 0];
/// The relation masks of f3d.md §3.1, "Sketch relations".
const COINCIDENT: u64 = 0x1;
const COLLINEAR: u64 = 0x2;
const CONCENTRIC: u64 = 0x4;
const EQUAL_LENGTH: u64 = 0x8;
const PARALLEL: u64 = 0x10;
const PERPENDICULAR: u64 = 0x20;
const HORIZONTAL: u64 = 0x40;
const VERTICAL: u64 = 0x80;
const TANGENT: u64 = 0x100;
const CURVATURE: u64 = 0x200;
const SYMMETRIC: u64 = 0x400;
const EQUAL_RADIUS: u64 = 0x800;
const MIDPOINT: u64 = 0x1000;

#[derive(Clone, Debug)]
pub(in crate::writer::generate::design) struct SketchRecords {
    pub(in crate::writer::generate::design) container: u32,
    frame: u32,
    origin: [u32; 2],
    points: Vec<[u32; 2]>,
    curves: Vec<u32>,
    relations: Vec<u32>,
    pub(in crate::writer::generate::design) scope: u32,
    scope_stamps: u32,
    scope_companion: u32,
    tracked: u32,
    pub(in crate::writer::generate::design) path: u32,
    path_stamps: u32,
    path_companion: u32,
    first_identity: u32,
    pub(in crate::writer::generate::design) placement: u32,
    placement_stamps: u32,
    placement_companion: u32,
    tracking_flag: u32,
    transform: u32,
    target: u32,
    second_identity: u32,
    dimensions: Vec<DimensionRecords>,
    pub(in crate::writer::generate::design) plane_scope: Option<u32>,
}

#[derive(Clone, Copy, Debug)]
struct DimensionRecords {
    frame: u32,
    parameter: u32,
    owner: u32,
    companion: u32,
    driven: bool,
}

impl SketchRecords {
    pub(in crate::writer::generate::design) fn owners(&self) -> impl Iterator<Item = u32> + '_ {
        self.dimensions.iter().map(|dimension| dimension.owner)
    }

    pub(in crate::writer::generate::design) fn parameters(&self) -> impl Iterator<Item = u32> + '_ {
        self.dimensions.iter().map(|dimension| dimension.parameter)
    }
}

#[derive(Clone, Debug, Default)]
pub(in crate::writer::generate::design) struct SketchRoster {
    pub(in crate::writer::generate::design) items: Vec<SketchRecords>,
    root: Option<u32>,
}

impl SketchRoster {
    pub(super) fn allocate(
        &mut self,
        planned: &PlannedSketch<'_>,
        plane_scope: Option<u32>,
        mut next: u32,
        rows: &mut Vec<(u32, TypeRow)>,
    ) -> Result<u32, CodecError> {
        let mut take = |row: TypeRow| {
            let index = next;
            next = next
                .checked_add(1)
                .ok_or_else(|| CodecError::NotImplemented("Sketch record index overflow".into()))?;
            rows.push((index, row));
            Ok::<_, CodecError>(index)
        };
        let container = take(types::SKETCH_CONTAINER)?;
        if self.root.is_none() {
            self.root = Some(take(types::SKETCHES_ROOT)?);
        }
        let frame = take(types::SKETCH_FRAME)?;
        let origin = [
            take(types::SKETCH_POINT)?,
            take(types::SKETCH_POINT_COMPANION)?,
        ];
        let points = planned
            .points
            .iter()
            .map(|_| {
                Ok([
                    take(types::SKETCH_POINT)?,
                    take(types::SKETCH_POINT_COMPANION)?,
                ])
            })
            .collect::<Result<Vec<_>, CodecError>>()?;
        let curves = planned
            .curves
            .iter()
            .map(|curve| {
                take(match curve.geometry {
                    CurveGeometry::Line { .. } => types::SKETCH_LINE,
                    CurveGeometry::Arc { .. } | CurveGeometry::Circle { .. } => {
                        types::SKETCH_CIRCULAR_CURVE
                    }
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        let relations = planned
            .relations
            .iter()
            .map(|relation| take(relation_row(relation.kind)))
            .collect::<Result<Vec<_>, _>>()?;
        let (scope, scope_stamps, scope_companion) =
            super::swept::allocate_stamped(&mut take, types::SKETCH_SCOPE)?;
        let (path, path_stamps, path_companion) =
            super::swept::allocate_stamped(&mut take, types::DIRECT_SELECTION)?;
        let (placement, placement_stamps, placement_companion) =
            super::swept::allocate_stamped(&mut take, types::SKETCH_PLACEMENT)?;
        let mut records = SketchRecords {
            container,
            frame,
            origin,
            points,
            curves,
            relations,
            scope,
            scope_stamps,
            scope_companion,
            tracked: take(types::TRACKED_RESULTS)?,
            path,
            path_stamps,
            path_companion,
            first_identity: take(types::TRACKED_IDENTITY)?,
            placement,
            placement_stamps,
            placement_companion,
            tracking_flag: take(types::PLACEMENT_TRACKING_FLAG)?,
            transform: take(types::PLACEMENT_TRANSFORM)?,
            target: take(types::CARRIER_LINK)?,
            second_identity: take(types::TRACKED_IDENTITY)?,
            dimensions: Vec::new(),
            plane_scope,
        };
        for dimension in &planned.dimensions {
            records.dimensions.push(DimensionRecords {
                frame: take(dimensions::frame_row(dimension.kind))?,
                parameter: take(types::PARAMETER)?,
                owner: take(types::PARAMETER_OWNER)?,
                companion: take(types::RECORD_TIMESTAMPS)?,
                driven: dimension.driven,
            });
        }
        self.items.push(records);
        Ok(next)
    }

    pub(super) fn has_dimensions(&self) -> bool {
        self.items.iter().any(|item| !item.dimensions.is_empty())
    }

    pub(in crate::writer::generate::design) fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
}

pub(super) fn write(
    ctx: &Context<'_>,
    sketches: &[PlannedSketch<'_>],
    out: &mut DesignRecords,
) -> Result<(), RecordFailure> {
    let roster = &ctx.roster.sketches;
    let Some(root) = roster.root else {
        return Ok(());
    };
    #[cfg(test)]
    if let Some(error) = super::super::requested_sketch_failure() {
        return Err(error.into());
    }
    let classes = Classes::of(ctx)?;
    for (position, (ordinal, (records, planned))) in
        (1u32..).zip(roster.items.iter().zip(sketches)).enumerate()
    {
        let item = Item {
            ctx,
            classes: &classes,
            records,
            planned,
            ordinal,
            rolled_back: position >= ctx.marker,
        };
        item.write(out, position)
            .map_err(|failure| failure.or_named(|| Culprit::Sketch(planned.sketch.clone())))?;
    }
    let containers = roster
        .items
        .iter()
        .map(|records| records.container)
        .collect::<Vec<_>>();
    let k = count(containers.len())?;
    out.record(&classes.root, root)
        .u32(0)
        .lp_ascii("SketchesRoot")?
        .zeros(2)
        .lp_ascii("SketchesRoot")?
        .u32(k);
    for container in &containers {
        out.reference(*container);
    }
    out.byte(0);
    out.record(&ctx.class_of(super::SKETCHES)?, super::SKETCHES)
        .zeros(9)
        .byte(1)
        .u32(1)
        .lp_ascii("crv_tag_id_idx")?
        .lp_ascii("IntrinsicMetaTypeuint64")?
        .u64(sketch_identity_start(sketches, sketches.len())?)
        .u32(k);
    for container in &containers {
        out.reference(*container);
    }
    out.u32(k)
        .byte(1)
        .byte(1)
        .reference(CURVE_COLLECTION)
        .byte(0)
        .u32(k);
    for container in &containers {
        out.reference(*container);
    }
    out.reference(AGGREGATE);
    Ok(())
}

fn sketch_identity_overflow() -> CodecError {
    CodecError::NotImplemented("sketch identity overflow".into())
}

fn sketch_identity_start(sketches: &[PlannedSketch<'_>], sketch: usize) -> Result<u64, CodecError> {
    sketches
        .get(..sketch)
        .ok_or_else(|| CodecError::malformed(format_args!("sketch item {sketch}")))?
        .iter()
        .try_fold(FIRST_IDENTITY, |identity, item| {
            identity
                .checked_add(1)?
                .checked_add(u64::try_from(item.points.len()).ok()?)?
                .checked_add(u64::try_from(item.curves.len()).ok()?)
        })
        .ok_or_else(sketch_identity_overflow)
}

fn identity_at(origin_identity: u64, offset: usize) -> Result<u64, CodecError> {
    u64::try_from(offset)
        .ok()
        .and_then(|offset| origin_identity.checked_add(1)?.checked_add(offset))
        .ok_or_else(sketch_identity_overflow)
}

/// The identity `offset` entities after the origin point of `sketch`.
fn sketch_entity_identity(
    sketches: &[PlannedSketch<'_>],
    sketch: usize,
    offset: impl FnOnce(&PlannedSketch<'_>) -> Option<usize>,
) -> Result<u64, CodecError> {
    let planned = sketches
        .get(sketch)
        .ok_or_else(|| CodecError::malformed(format_args!("sketch item {sketch}")))?;
    let start = sketch_identity_start(sketches, sketch)?;
    let offset = offset(planned).ok_or_else(sketch_identity_overflow)?;
    identity_at(start, offset)
}

pub(in crate::writer::generate::design) fn curve_identity(
    sketches: &[PlannedSketch<'_>],
    sketch: usize,
    curve: usize,
) -> Result<u64, CodecError> {
    sketch_entity_identity(sketches, sketch, |planned| {
        planned.points.len().checked_add(curve)
    })
}

pub(super) fn point_identity(
    sketches: &[PlannedSketch<'_>],
    sketch: usize,
    point: usize,
) -> Result<u64, CodecError> {
    sketch_entity_identity(sketches, sketch, |_| Some(point))
}

/// The relation record class: only a tangency with an endpoint branch uses the
/// tangency subclass; a tangency without one uses the shared relation class
/// with mask `0x100` and no subclass bytes.
const fn relation_row(kind: RelationKind) -> TypeRow {
    match kind {
        RelationKind::Tangent(Some(_)) => types::SKETCH_TANGENCY,
        _ => types::SKETCH_RELATION,
    }
}

pub(super) struct Classes {
    pub(super) object: cadmpeg_f3d_native::records::references::DesignClassTag,
    scope: cadmpeg_f3d_native::records::references::DesignClassTag,
    container: cadmpeg_f3d_native::records::references::DesignClassTag,
    member: cadmpeg_f3d_native::records::references::DesignClassTag,
    frame: cadmpeg_f3d_native::records::references::DesignClassTag,
    point: cadmpeg_f3d_native::records::references::DesignClassTag,
    companion: cadmpeg_f3d_native::records::references::DesignClassTag,
    pub(super) stamps: cadmpeg_f3d_native::records::references::DesignClassTag,
    pub(super) item_companion: cadmpeg_f3d_native::records::references::DesignClassTag,
    tracked: cadmpeg_f3d_native::records::references::DesignClassTag,
    path: cadmpeg_f3d_native::records::references::DesignClassTag,
    identity: cadmpeg_f3d_native::records::references::DesignClassTag,
    pub(super) placement: cadmpeg_f3d_native::records::references::DesignClassTag,
    pub(super) tracking_flag: cadmpeg_f3d_native::records::references::DesignClassTag,
    transform: cadmpeg_f3d_native::records::references::DesignClassTag,
    target: cadmpeg_f3d_native::records::references::DesignClassTag,
    root: cadmpeg_f3d_native::records::references::DesignClassTag,
}

impl Classes {
    pub(super) fn of(ctx: &Context<'_>) -> Result<Self, CodecError> {
        let class = |row: TypeRow| ctx.class(row.guid);
        Ok(Self {
            object: class(types::DATA_MODEL_OBJECT)?,
            scope: class(types::SKETCH_SCOPE)?,
            container: class(types::SKETCH_CONTAINER)?,
            member: class(types::SKETCH_GEOMETRY_MEMBER)?,
            frame: class(types::SKETCH_FRAME)?,
            point: class(types::SKETCH_POINT)?,
            companion: class(types::SKETCH_POINT_COMPANION)?,
            stamps: class(types::RECORD_TIMESTAMPS)?,
            item_companion: class(types::ITEM_TAIL_COMPANION)?,
            tracked: class(types::TRACKED_RESULTS)?,
            path: class(types::DIRECT_SELECTION)?,
            identity: class(types::TRACKED_IDENTITY)?,
            placement: class(types::SKETCH_PLACEMENT)?,
            tracking_flag: class(types::PLACEMENT_TRACKING_FLAG)?,
            transform: class(types::PLACEMENT_TRANSFORM)?,
            target: class(types::CARRIER_LINK)?,
            root: class(types::SKETCHES_ROOT)?,
        })
    }
}

struct Item<'a> {
    ctx: &'a Context<'a>,
    classes: &'a Classes,
    records: &'a SketchRecords,
    planned: &'a PlannedSketch<'a>,
    ordinal: u32,
    rolled_back: bool,
}

impl Item<'_> {
    fn write(&self, out: &mut DesignRecords, sketch: usize) -> Result<(), RecordFailure> {
        #[cfg(test)]
        if let Some(error) = super::super::requested_record_failure(&self.planned.failure_id()) {
            return Err(error.into());
        }
        self.container(out)?;
        self.frame(out)?;
        let origin_identity = sketch_identity_start(self.ctx.sketches, sketch)?;
        let [record, companion] = self.records.origin;
        self.point(
            out,
            &PointRecord {
                record,
                companion,
                at: [0.0, 0.0],
                identity: origin_identity,
                origin: true,
            },
            &[],
        )?;
        let mut curves = vec![Vec::new(); self.planned.points.len()];
        for (curve, &record) in self.planned.curves.iter().zip(&self.records.curves) {
            let points = curve.geometry.points();
            for (i, &index) in points.iter().enumerate() {
                if points[..i].contains(&index) {
                    continue;
                }
                if let Some(records) = curves.get_mut(index) {
                    records.push(record);
                }
            }
        }
        let point_count = self.planned.points.len();
        for (index, (at, [record, companion])) in self
            .planned
            .points
            .iter()
            .zip(&self.records.points)
            .enumerate()
        {
            self.point(
                out,
                &PointRecord {
                    record: *record,
                    companion: *companion,
                    at: *at,
                    identity: identity_at(origin_identity, index)?,
                    origin: false,
                },
                &curves[index],
            )?;
        }
        for (index, (curve, record)) in self
            .planned
            .curves
            .iter()
            .zip(&self.records.curves)
            .enumerate()
        {
            let offset = point_count
                .checked_add(index)
                .ok_or_else(sketch_identity_overflow)?;
            self.curve(out, curve, *record, identity_at(origin_identity, offset)?)?;
        }
        let ordinals = self.relations(out)?;
        self.scope(out)?;
        self.placement_path(out)?;
        self.placement(out)?;
        self.dimensions(out, ordinals)
            .map_err(|failure| failure.or_named(|| Culprit::Part(Part::Dimensions)))?;
        Ok(())
    }

    fn record_of(&self, entity: Entity) -> Result<u32, CodecError> {
        match entity {
            Entity::Point(point) => self.records.points.get(point).map(|[point, _]| *point),
            Entity::Curve(curve) => self.records.curves.get(curve).copied(),
            Entity::Origin => Some(self.records.origin[0]),
        }
        .ok_or_else(|| CodecError::malformed(format_args!("sketch entity {entity:?}")))
    }

    fn container(&self, out: &mut DesignRecords) -> Result<(), CodecError> {
        let (records, classes) = (self.records, self.classes);
        out.record(&classes.container, records.container)
            .zeros(9)
            .byte(1)
            .u32(1);
        out.genesis(GENESIS)?
            .lp_utf16(&format!("0_{}", records.container))?
            .u32(u32::MAX)
            .u32(u32::MAX)
            .byte(1)
            .u32(count(records.relations.len())?);
        for relation in &records.relations {
            out.reference(*relation);
        }
        let frames = records
            .dimensions
            .iter()
            .map(|dimension| dimension.frame)
            .collect::<Vec<_>>();
        out.byte(1).u32(count(frames.len())?);
        for frame in &frames {
            out.reference(*frame);
        }
        out.byte(0)
            .u32(1)
            .u32(SKETCH_WORD)
            .byte(0)
            .byte(1)
            .u32(0)
            .byte(0)
            .byte(1)
            .reference(records.scope)
            .raw(&[0, 0, 1, 1]);
        let mut members = vec![records.origin[0]];
        members.extend(records.points.iter().map(|[point, _]| *point));
        members.extend(&records.curves);
        members.extend(frames);
        out.header(&classes.member, records.container)
            .zeros(8)
            .reference(records.frame)
            .u32(self.ordinal)
            .byte(0)
            .byte(1)
            .reference(super::SKETCHES)
            .lp_utf16(self.planned.name.unwrap_or(""))?
            .byte(0)
            .u32(count(members.len())?);
        for member in members {
            out.reference(member);
        }
        out.reference(super::SKETCHES);
        Ok(())
    }

    fn frame(&self, out: &mut DesignRecords) -> Result<(), CodecError> {
        out.record(&self.classes.frame, self.records.frame)
            .zeros(10);
        match self.support_frame()?.matrix {
            None => {
                out.byte(1).byte(0);
            }
            Some(matrix) => {
                out.byte(0);
                for value in matrix {
                    out.f64(value);
                }
                out.byte(0);
            }
        }
        out.reference(AGGREGATE);
        Ok(())
    }

    fn plane(
        &self,
        index: usize,
    ) -> Result<
        (
            &super::super::sketch::PlannedPlane<'_>,
            &super::planes::PlaneRecords,
        ),
        CodecError,
    > {
        self.ctx
            .planes
            .get(index)
            .zip(self.ctx.roster.planes.get(index))
            .ok_or_else(|| CodecError::malformed(format_args!("construction plane {index}")))
    }

    fn support_frame(&self) -> Result<SupportFrame, CodecError> {
        Ok(match self.planned.support {
            Support::Origin(plane) => SupportFrame {
                matrix: matrix(plane),
                entity: u64::from(origin_plane_record(plane)),
                transform: transform(plane),
            },
            Support::Construction(index) => {
                let (plane, records) = self.plane(index)?;
                let ([u, v, _], o) = (plane.axes(), plane.origin());
                SupportFrame {
                    matrix: Some(plane.matrix()),
                    entity: u64::from(records.entity),
                    transform: [o[0], o[1], o[2], u[0], u[1], u[2], v[0], v[1], v[2]],
                }
            }
        })
    }

    fn point(
        &self,
        out: &mut DesignRecords,
        point: &PointRecord,
        curves: &[u32],
    ) -> Result<(), CodecError> {
        let classes = self.classes;
        let &PointRecord {
            record,
            companion,
            at,
            identity,
            origin,
        } = point;
        out.sketch_point(&SketchPointShape {
            class: &classes.point,
            record,
            genesis: Some(GENESIS),
            identity,
            companion,
            companion_padding: 0,
            flags: if origin { ORIGIN_FLAGS } else { [0; 8] },
            at: [at[0], at[1], 0.0],
            closure: (0, u8::from(!origin)),
            owner: self.records.container,
        })?;
        out.sketch_point_companion(&classes.companion, companion, false, curves, record)
    }

    fn curve(
        &self,
        out: &mut DesignRecords,
        curve: &super::super::sketch::PlannedCurve,
        record: u32,
        identity: u64,
    ) -> Result<(), CodecError> {
        let (row, genesis_value) = match curve.geometry {
            CurveGeometry::Line { .. } => (types::SKETCH_LINE, GENESIS),
            CurveGeometry::Arc { .. } | CurveGeometry::Circle { .. } => {
                (types::SKETCH_CIRCULAR_CURVE, CIRCULAR_GENESIS)
            }
        };
        let payload = curve_payload(&curve.geometry, &self.planned.points)?;
        out.sketch_curve_head(
            &self.ctx.class(row.guid)?,
            record,
            Some(genesis_value),
            [identity, CURVE_SECONDARY_IDENTITY],
        )?;
        for value in payload {
            out.f64(value);
        }
        let references = curve.geometry.points();
        for point in &references {
            out.reference(self.record_of(Entity::Point(*point))?);
        }
        out.zeros(if references.len() == 1 { 2 } else { 0 })
            .sketch_curve_members(9, curve.construction, !self.planned.relations.is_empty())
            .zeros(4)
            .reference(self.records.container);
        Ok(())
    }

    fn relations(&self, out: &mut DesignRecords) -> Result<HashMap<u32, u32>, CodecError> {
        let mut named = HashMap::<u32, u32>::new();
        for (relation, record) in self.planned.relations.iter().zip(&self.records.relations) {
            let semantic = relation
                .members
                .iter()
                .map(|member| self.record_of(*member))
                .collect::<Result<Vec<_>, _>>()?;
            let mut ascending = semantic.clone();
            ascending.sort_unstable();
            ascending.dedup();
            let tangent = match relation.kind {
                RelationKind::Tangent(Some(ends)) => Some(ends.bytes()),
                _ => None,
            };
            let row = relation_row(relation.kind);
            let mut members = Vec::with_capacity(ascending.len());
            for member in &ascending {
                let slot = named.entry(*member).or_insert(0_u32);
                let current = *slot;
                *slot = current.checked_add(1).ok_or_else(|| {
                    CodecError::NotImplemented("relation ordinal overflow".into())
                })?;
                members.push((*member, current));
            }
            out.sketch_relation(&SketchRelationShape {
                class: &self.ctx.class(row.guid)?,
                record: *record,
                members: &members,
                genesis: None,
                subclass: tangent.as_ref().map_or(&[], |flags| flags.as_slice()),
                references: &[self.records.container],
                state: mask(relation.kind),
                results: &semantic,
                last: 0,
            })?;
        }
        Ok(named)
    }

    fn scope(&self, out: &mut DesignRecords) -> Result<(), CodecError> {
        let (records, classes) = (self.records, self.classes);
        let stamp = self.ctx.values.stamps.scope;
        let owners = records.owners().collect::<Vec<_>>();
        out.record(&classes.scope, records.scope)
            .zeros(9)
            .byte(0)
            .byte(0)
            .u32(count(owners.len())?);
        for owner in &owners {
            out.reference(*owner);
        }
        let reference_count = owners
            .len()
            .checked_add(2)
            .ok_or_else(|| CodecError::NotImplemented("Design run exceeds u32".into()))?;
        out.byte(1)
            .u32(0)
            .reference(records.container)
            .reference(records.placement)
            .u32(0)
            .u32(0)
            .u32(0)
            .lp_utf16(NULL_GUID)?
            .zeros(3)
            .u32(count(reference_count)?)
            .reference(records.path)
            .reference(records.placement);
        for owner in &owners {
            out.reference(*owner);
        }
        out.u32(u32::MAX).lp_utf16(FAMILY)?;
        item_tail(
            out,
            classes,
            &ItemTail {
                scope: records.scope,
                ordinal: self.ordinal,
                tracked: records.tracked,
                companion: records.scope_companion,
                stamps: records.scope_stamps,
                rolled_back: self.rolled_back,
            },
        );
        let mut entries = vec![
            (COMPONENT, self.ctx.values.stamps.component),
            (records.scope, stamp),
            (records.placement, stamp),
        ];
        entries.extend(owners.iter().map(|owner| (*owner, stamp)));
        timestamp_table(
            out,
            &classes.stamps,
            records.scope_stamps,
            true,
            &entries,
            (records.scope, stamp),
        )?;
        item_companion(out, &classes.item_companion, records.scope_companion);
        tracked_results(out, classes, records.tracked);
        Ok(())
    }

    fn path_records(&self) -> PathRecords {
        let records = self.records;
        PathRecords {
            word: SKETCH_PATH_WORD,
            scope: records.scope,
            path: records.path,
            stamps: records.path_stamps,
            companion: records.path_companion,
            first_identity: records.first_identity,
            transform: records.transform,
            target: records.target,
            second_identity: records.second_identity,
        }
    }

    fn placement_path(&self, out: &mut DesignRecords) -> Result<(), CodecError> {
        placement_path(
            self.ctx,
            self.classes,
            out,
            &self.path_records(),
            self.support_frame()?.entity,
        )
    }

    fn placement(&self, out: &mut DesignRecords) -> Result<(), CodecError> {
        let (records, classes) = (self.records, self.classes);
        let stamp = self.ctx.values.stamps.scope;
        let frame = self.support_frame()?;
        write_placement_record(
            out,
            classes,
            &PlacementBase {
                placement: records.placement,
                path: records.path,
                tracking_flag: records.tracking_flag,
                companion: records.placement_companion,
                stamps: records.placement_stamps,
                scope: records.scope,
            },
            frame.matrix,
            None,
            &[(records.path, stamp)],
            stamp,
        )?;
        placement_transform(
            classes,
            out,
            &self.path_records(),
            frame.transform,
            frame.entity,
        );
        Ok(())
    }
}

struct SupportFrame {
    matrix: Option<[f64; 16]>,
    entity: u64,
    transform: [f64; 9],
}

pub(super) fn write_placement_record(
    out: &mut DesignRecords,
    classes: &Classes,
    base: &PlacementBase,
    matrix: Option<[f64; 16]>,
    extra: Option<(u32, &[u32])>,
    stamp_entries: &[(u32, u64)],
    stamp: u64,
) -> Result<(), CodecError> {
    out.record(&classes.placement, base.placement)
        .zeros(10)
        .byte(0)
        .f64(0.0)
        .f64(0.0)
        .f64(0.0)
        .f64(0.0)
        .byte(0)
        .byte(1);
    let tail_refs = match extra {
        Some((extra_ref, tail_refs)) => {
            out.byte(0).reference(extra_ref).zeros(4);
            tail_refs
        }
        None => {
            out.zeros(6);
            &[]
        }
    };
    out.zeros(3);
    match matrix {
        None => {
            out.byte(1);
        }
        Some(matrix) => {
            out.byte(0);
            for value in matrix {
                out.f64(value);
            }
        }
    }
    out.f64(0.0)
        .f64(0.0)
        .f64(0.0)
        .u32(0)
        .byte(0)
        .u32(0)
        .byte(0)
        .byte(0)
        .u32(2)
        .byte(0)
        .u32(count(tail_refs.len())?);
    for &reference in tail_refs {
        out.reference(reference);
    }
    placement_tail(out, classes, base, stamp_entries, stamp)
}

/// The u32 at offset 219 of a `Sketch` item's placement path.
const SKETCH_PATH_WORD: u32 = 4;

pub(super) struct PathRecords {
    /// The u32 at offset 219 of the path.
    pub(super) word: u32,
    pub(super) scope: u32,
    pub(super) path: u32,
    pub(super) stamps: u32,
    pub(super) companion: u32,
    pub(super) first_identity: u32,
    pub(super) transform: u32,
    pub(super) target: u32,
    pub(super) second_identity: u32,
}

pub(super) fn placement_path(
    ctx: &Context<'_>,
    classes: &Classes,
    out: &mut DesignRecords,
    records: &PathRecords,
    entity: u64,
) -> Result<(), CodecError> {
    let stamp = ctx.values.stamps.scope;
    out.record(&classes.path, records.path)
        .zeros(10)
        .reference(records.first_identity)
        .u32(1)
        .lp_utf16(crate::manifest::GENERATED_ASSET_FOLDER_GUID)?
        .lp_utf16(&ctx.values.lower_guid("component-a"))?
        .u32(2)
        .u32(0)
        .u32(1)
        .reference(records.transform)
        .u32(0)
        .u32(0x21)
        .u32(records.word)
        .zeros(6)
        .u32(EPOCH)
        .f64(DURATION)
        .u32(EPOCH)
        .reference(records.companion)
        .raw(&[1, 0, 0])
        .reference(records.stamps)
        .byte(0)
        .reference(records.scope)
        .header(&classes.object, records.path)
        .zeros(8)
        .reference(OWNER_COLLECTION);
    timestamp_table(
        out,
        &classes.stamps,
        records.stamps,
        true,
        &[(records.path, stamp)],
        (records.path, stamp),
    )?;
    item_companion(out, &classes.item_companion, records.companion);
    identity(classes, out, records.first_identity, entity);
    Ok(())
}

pub(super) fn placement_transform(
    classes: &Classes,
    out: &mut DesignRecords,
    records: &PathRecords,
    triples: [f64; 9],
    entity: u64,
) {
    out.record(&classes.transform, records.transform)
        .zeros(10)
        .byte(0);
    for value in triples {
        out.f64(value);
    }
    out.byte(1).reference(records.target);
    out.record(&classes.target, records.target)
        .zeros(10)
        .reference(records.second_identity)
        .byte(0);
    identity(classes, out, records.second_identity, entity);
}

fn identity(classes: &Classes, out: &mut DesignRecords, record: u32, entity: u64) {
    out.record(&classes.identity, record).zeros(10).u64(entity);
}

pub(super) struct PlacementBase {
    pub(super) placement: u32,
    pub(super) path: u32,
    pub(super) tracking_flag: u32,
    pub(super) companion: u32,
    pub(super) stamps: u32,
    pub(super) scope: u32,
}

pub(super) fn placement_tail(
    out: &mut DesignRecords,
    classes: &Classes,
    base: &PlacementBase,
    stamped: &[(u32, u64)],
    stamp: u64,
) -> Result<(), CodecError> {
    out.u32(1)
        .reference(base.path)
        .zeros(2)
        .u32(1)
        .reference(base.tracking_flag)
        .u32(0)
        .u32(4)
        .zeros(10)
        .u32(EPOCH)
        .f64(DURATION)
        .u32(EPOCH)
        .reference(base.companion)
        .raw(&[1, 0, 0])
        .reference(base.stamps)
        .byte(0)
        .reference(base.scope)
        .header(&classes.object, base.placement)
        .zeros(8)
        .reference(OWNER_COLLECTION);
    timestamp_table(
        out,
        &classes.stamps,
        base.stamps,
        true,
        stamped,
        (base.placement, stamp),
    )?;
    item_companion(out, &classes.item_companion, base.companion);
    out.record(&classes.tracking_flag, base.tracking_flag)
        .zeros(10)
        .raw(&TRACKING_FLAGS);
    Ok(())
}

pub(super) struct ItemTail {
    pub(super) scope: u32,
    pub(super) ordinal: u32,
    pub(super) tracked: u32,
    pub(super) companion: u32,
    pub(super) stamps: u32,
    pub(super) rolled_back: bool,
}

/// The 78-byte feature item tail of an unsuppressed item with no label and
/// no history state, the paired header and the owner collection reference.
/// An item after the timeline marker sets both `s0` and `s1` (f3d.md §3.1,
/// "In every form, the state bytes").
pub(super) fn item_tail(out: &mut DesignRecords, classes: &Classes, tail: &ItemTail) {
    out.u32(tail.ordinal)
        .u32(0)
        .u32(0)
        .u32(0)
        .zeros(3)
        .reference(tail.tracked)
        .byte(0)
        .u32(u32::MAX)
        .u32(EPOCH)
        .f64(DURATION)
        .u32(EPOCH)
        .reference(tail.companion)
        .byte(1)
        .byte(u8::from(tail.rolled_back))
        .byte(u8::from(tail.rolled_back))
        .reference(tail.stamps)
        .zeros(2)
        .header(&classes.object, tail.scope)
        .zeros(8)
        .reference(OWNER_COLLECTION);
}

pub(super) fn tracked_results(out: &mut DesignRecords, classes: &Classes, record: u32) {
    out.record(&classes.tracked, record)
        .zeros(10)
        .u32(0)
        .u64(1)
        .header(&classes.object, record)
        .zeros(9);
}

fn curve_payload(geometry: &CurveGeometry, points: &[[f64; 2]]) -> Result<[f64; 12], CodecError> {
    use crate::writer::primitives::{sketch_arc_scalars, sketch_line_scalars};
    let at = |index: usize| {
        points
            .get(index)
            .copied()
            .ok_or_else(|| CodecError::malformed(format_args!("sketch point {index}")))
    };
    Ok(match *geometry {
        CurveGeometry::Line { start, end } => {
            let ([x0, y0], [x1, y1]) = (at(start)?, at(end)?);
            let (dx, dy) = (x1 - x0, y1 - y0);
            let length = dx.portable_hypot(dy);
            if length == 0.0 || !length.is_finite() {
                return Err(CodecError::malformed(
                    "zero-length sketch line has no unit direction",
                ));
            }
            let (ux, uy) = (dx / length, dy / length);
            sketch_line_scalars([x0, y0, 0.0], [dx, dy, 0.0], [ux, uy, 0.0], [0.0, 0.0, 1.0])
        }
        CurveGeometry::Arc {
            center,
            radius,
            angles,
            ..
        } => {
            let [cx, cy] = at(center)?;
            sketch_arc_scalars(
                [cx, cy, 0.0],
                [0.0, 0.0, 1.0],
                [1.0, 0.0, 0.0],
                radius,
                angles[0],
                angles[1],
            )
        }
        CurveGeometry::Circle { center, radius } => {
            let [cx, cy] = at(center)?;
            sketch_arc_scalars(
                [cx, cy, 0.0],
                [0.0, 0.0, 1.0],
                [1.0, 0.0, 0.0],
                radius,
                0.0,
                std::f64::consts::TAU,
            )
        }
    })
}

struct PointRecord {
    record: u32,
    companion: u32,
    at: [f64; 2],
    identity: u64,
    origin: bool,
}

pub(super) fn item_companion(
    out: &mut DesignRecords,
    class: &cadmpeg_f3d_native::records::references::DesignClassTag,
    record: u32,
) {
    out.record(class, record).zeros(9).byte(1).zeros(8).u32(0);
}

fn mask(kind: RelationKind) -> u64 {
    match kind {
        RelationKind::Coincident => COINCIDENT,
        RelationKind::Collinear => COLLINEAR,
        RelationKind::Concentric => CONCENTRIC,
        RelationKind::EqualLength => EQUAL_LENGTH,
        RelationKind::EqualRadius => EQUAL_RADIUS,
        RelationKind::Parallel => PARALLEL,
        RelationKind::Perpendicular => PERPENDICULAR,
        RelationKind::Horizontal => HORIZONTAL,
        RelationKind::Vertical => VERTICAL,
        RelationKind::Tangent(_) => TANGENT,
        RelationKind::Curvature => CURVATURE,
        RelationKind::Symmetric => SYMMETRIC,
        RelationKind::Midpoint => MIDPOINT,
    }
}

pub(super) fn matrix(plane: OriginPlane) -> Option<[f64; 16]> {
    match plane {
        OriginPlane::Xy => None,
        OriginPlane::Xz => Some([
            1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0,
        ]),
        OriginPlane::Yz => Some([
            0.0, 0.0, 1.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0,
        ]),
    }
}

pub(super) fn transform(plane: OriginPlane) -> [f64; 9] {
    let [o, u, v] = plane.entity_frame();
    [o[0], o[1], o[2], u[0], u[1], u[2], v[0], v[1], v[2]]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn curve_payload_refuses_zero_length_line() {
        let line = CurveGeometry::Line { start: 0, end: 0 };
        let points = [[1.0, 2.0]];
        assert!(
            curve_payload(&line, &points).is_err(),
            "zero-length line must be refused instead of fabricating direction (1, 0)"
        );
    }

    #[test]
    fn point_identity_rejects_out_of_bounds_sketch_index() {
        let err = point_identity(&[], 0, 0).expect_err("sketch index == len must fail");
        assert!(
            matches!(err, CodecError::Malformed(_)),
            "expected Malformed, got {err:?}"
        );
    }
}
