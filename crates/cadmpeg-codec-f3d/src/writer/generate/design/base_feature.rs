// SPDX-License-Identifier: Apache-2.0
//! One `Base Feature` that stores the current bodies, the timeline that lists
//! it, and the records around them (f3d.md §3.1, "Records of a Base Feature
//! design", and the records of "Records of a sketch-and-extrude design" that
//! it names). Every reference is a same-segment reference in the plain form.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeSet, HashMap};

use cadmpeg_core::CodecError;
use cadmpeg_ir::attributes::AttributeTarget;
use cadmpeg_ir::codec::write::ListedExportLoss;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{BodyId, EdgeId, FaceId};
use cadmpeg_ir::report::loss::LossNote;

use super::frames::DesignRecords;
use super::history::{HEAD_STATE, ROOT_STATE};
use super::parameters::ParameterPlan;
use super::roster::planes::PlaneRecords;
use super::roster::sketches::SketchRecords;
use super::roster::values::Timestamps;
use super::roster::{self, Context, ItemRecords, RosterBody};
use super::types;
use crate::writer::generate::presentation::{deterministic_guid, GeneratedDesignRegistry, TypeRow};
use crate::writer::generate::records::ParameterRecords;
use cadmpeg_f3d_native::native::F3dNative;
use cadmpeg_f3d_native::records::references::DesignClassTag;
use cadmpeg_f3d_native::records::sketch_links::{
    DesignPersistentIdText, PersistentDesignLink, PersistentSubentityTag,
};

/// The first value of the persistent-identity counter: a `Sketch` or
/// `WorkPlane` scope owns one identity and the `Base Feature` scope the
/// next, in timeline order (f3d.md §3.1, "Design records of Sketch items"
/// and the design records of `WorkPlane` items).
pub(super) const FIRST_IDENTITY: u64 = 300;
const FAMILY: &str = "Base Feature";
pub(super) const ITEM_NAME: &str = "Base Feature1";
const NULL_GUID: &str = "00000000-0000-0000-0000-000000000000";
const FAMILY_COUNTER: &str = "DcBaseFeatureMetaType";
const SKETCH_COUNTER: &str = "DcSketchMetaType";
const WORKPLANE_COUNTER: &str = "DcWorkPlaneMetaType";
/// The flag of a dependency-table edge from a profile selection to its
/// `Sketch` scope (f3d-open-items.md DR-919), and from a placement path to
/// the `WorkPlane` scope of the plane it names.
pub(super) const SKETCH_EDGE: u32 = 4;
pub(super) const COMPONENT_EDGE: u32 = 0x1000;
pub(super) const EDGE: u32 = 1;
pub(super) const EPOCH: u32 = 250;
/// The evaluation duration of the item tail, the median of Fusion's Base
/// Feature items (DR-913).
pub(super) const DURATION: f64 = 0.000_631;

/// The note naming the item tail's evaluation values: the epoch written in
/// place of the `252` f3d.md §3.1 states for the stream's generation words,
/// and the duration DR-913 leaves open.
pub(super) fn item_tail_loss(scope: u32) -> Option<LossNote> {
    ListedExportLoss::RecordResidualUnavailable.note(
        "F3D",
        &format!(
            "writes evaluation epoch {EPOCH} in both epoch fields of the Base Feature item tail, where f3d.md §3.1 states 252 for the generation words 1234, 8, 36 the Design stream stores, because the decoder reads an empty-label tail of epoch 252 beside these record indices as named (F3D-EPOCH); and writes evaluation duration {DURATION}, which f3d-open-items.md DR-913 leaves open"
        ),
        [format!(
            "record {scope} (Base Feature scope: its item tail)"
        )],
    )
}

pub(super) struct BaseFeaturePlan<'a> {
    bodies: Vec<PlannedBody<'a>>,
    persistent_id: u64,
}

struct PlannedBody<'a> {
    id: &'a BodyId,
    faces: Vec<&'a FaceId>,
    edges: usize,
}

pub(super) fn push_face_tag(
    native: &mut F3dNative,
    id: String,
    face: &FaceId,
    token: u64,
    design_reference: i64,
) -> Result<(), CodecError> {
    let text = token.to_string();
    let selector =
        i64::try_from(text.len()).map_err(|_| CodecError::NotImplemented("face token".into()))?;
    native
        .persistent_subentity_tags
        .push(PersistentSubentityTag {
            id,
            target: AttributeTarget::Face(face.clone()),
            selector,
            token: cadmpeg_core::text::NonBlankString::new(text)
                .ok_or_else(|| CodecError::Malformed("face token".into()))?,
            token_integer: 0,
            discriminator: 0,
            design_references: vec![design_reference],
            ordinal: 0,
        });
    Ok(())
}

pub(super) fn persistent_id(preceding: usize) -> Result<u64, CodecError> {
    u64::try_from(preceding)
        .ok()
        .and_then(|items| FIRST_IDENTITY.checked_add(items))
        .ok_or_else(|| CodecError::NotImplemented("persistent identity overflow".into()))
}

pub(super) fn plan(target: &CadIr, items: usize) -> Result<BaseFeaturePlan<'_>, CodecError> {
    let geometry = &target.geometry;
    let children = geometry.child_lists();
    let mut bodies = Vec::new();
    let mut ordinals = HashMap::new();
    for (ordinal, body) in geometry.bodies.iter().enumerate() {
        let faces = children.stated_body_faces(&body.id).map(|face| &face.id);
        let faces = faces.collect();
        ordinals.insert(&body.id, ordinal);
        bodies.push((body, faces, BTreeSet::<&EdgeId>::new()));
    }
    for (body, edge) in geometry.body_edges() {
        if let Some(&ordinal) = ordinals.get(body) {
            bodies[ordinal].2.insert(edge);
        }
    }
    Ok(BaseFeaturePlan {
        bodies: bodies
            .into_iter()
            .map(|(body, faces, edges)| PlannedBody {
                id: &body.id,
                faces,
                edges: edges.len(),
            })
            .collect(),
        persistent_id: persistent_id(items)?,
    })
}

struct BodyRecords {
    design_reference: u32,
    parameter_reference: u32,
    node: u32,
    tracking: u32,
    node_guid: String,
    parameter_guid: String,
}

struct Indices {
    timeline: u32,
    context: u32,
    item: Option<ItemIndices>,
    owner_collection: u32,
    component: u32,
    component_timestamps: u32,
    component_link: u32,
    context_12d00ac0: u32,
    context_016d8c93: u32,
    context_members: u32,
    dependencies: u32,
    persistent_ids: u32,
    origin: u32,
    origin_point: u32,
    origin_axes: u32,
    origin_planes: u32,
    collection: u32,
    collection_companion: u32,
    aggregate: u32,
}

struct ItemIndices {
    scope: u32,
    result_owner: u32,
    result_companion: u32,
    tracked_results: u32,
    item_companion: u32,
    scope_timestamps: u32,
}

struct Classes {
    timeline: DesignClassTag,
    context: DesignClassTag,
    item: Option<ItemClasses>,
    timestamps: DesignClassTag,
    owner_collection: DesignClassTag,
    component: DesignClassTag,
    component_link: DesignClassTag,
    context_12d00ac0: DesignClassTag,
    context_016d8c93: DesignClassTag,
    context_members: DesignClassTag,
    dependencies: DesignClassTag,
    persistent_ids: DesignClassTag,
    origin: DesignClassTag,
    origin_point: DesignClassTag,
    origin_axis: DesignClassTag,
    origin_plane: DesignClassTag,
    collection: DesignClassTag,
    collection_companion: DesignClassTag,
    aggregate: DesignClassTag,
    body_reference: Option<DesignClassTag>,
    object: DesignClassTag,
    tracking_entry: DesignClassTag,
    collection_base: DesignClassTag,
}

impl BaseFeaturePlan<'_> {
    pub(super) fn without_bodies(mut self) -> Self {
        self.bodies.clear();
        self
    }

    pub(super) fn has_item(&self) -> bool {
        !self.bodies.is_empty()
    }

    /// Name each result body and each face it stores in the B-rep stream
    /// (f3d.md §3.1, "Names in the B-rep of a Base Feature"): the body group
    /// `(len(I), "I", j, 0, 0)` and the face group `(len(t), t, [-I])` of the
    /// scope's persistent identity `I`.
    /// Returns the losses of the face numbering of later bodies.
    pub(super) fn stamp(&self, native: &mut F3dNative) -> Result<Vec<LossNote>, CodecError> {
        let design_id = DesignPersistentIdText::try_from(self.persistent_id.to_string())
            .map_err(CodecError::Malformed)?;
        let reference = i64::try_from(self.persistent_id)
            .map_err(|_| CodecError::Malformed("Base Feature identity".into()))?;
        let negated_reference = reference
            .checked_neg()
            .ok_or_else(|| CodecError::Malformed("Base Feature identity".into()))?;
        let mut first = 0_u64;
        for (ordinal, body) in self.bodies.iter().enumerate() {
            let body_number = ordinal
                .checked_add(1)
                .and_then(|number| i64::try_from(number).ok())
                .ok_or_else(|| CodecError::NotImplemented("Base Feature body count".into()))?;
            native.persistent_design_links.push(PersistentDesignLink {
                id: format!("f3d:generated:base-feature-body#{ordinal}"),
                target: AttributeTarget::Body(body.id.clone()),
                design_id: design_id.clone(),
                design_reference: body_number,
                ordinal: 0,
            });
            for (token, face) in (first..).zip(&body.faces) {
                push_face_tag(
                    native,
                    format!("f3d:generated:base-feature-face#{token}"),
                    face,
                    token,
                    negated_reference,
                )?;
            }
            // The next body's first token follows the faces and edges of
            // this body and one more (DR-887, the one multi-body import).
            let used = u64::try_from(body.faces.len())
                .ok()
                .and_then(|faces| {
                    u64::try_from(body.edges)
                        .ok()
                        .and_then(|edges| faces.checked_add(edges))
                })
                .and_then(|count| count.checked_add(1))
                .ok_or_else(|| CodecError::NotImplemented("face token".into()))?;
            first = first.checked_add(used).ok_or_else(|| {
                CodecError::NotImplemented("Base Feature face tokens overflow".into())
            })?;
        }
        Ok(ListedExportLoss::RecordResidualUnavailable.note(
            "F3D",
            "numbers the faces of these later Base Feature bodies by the multi-body rule that f3d-open-items.md DR-887 leaves open",
            self.bodies.iter().skip(1).map(|body| body.id.to_string()),
        )
        .into_iter()
        .collect())
    }

    pub(super) fn encode(
        &self,
        parameters: &ParameterPlan,
        registry: &mut GeneratedDesignRegistry,
    ) -> Result<(ParameterRecords, DesignRecords, Vec<LossNote>), CodecError> {
        let bodies = self.body_records(registry)?;
        let parameter_indices = parameters.allocate(registry)?;
        let indices = Indices::allocate(registry)?;
        let classes = Classes::register(registry, &indices, &bodies)?;
        let parameter_records =
            parameters.encode(registry, &parameter_indices, Some(indices.collection), 0)?;
        let mut out = DesignRecords::default();
        let writer = Writer {
            indices: &indices,
            classes: &classes,
            bodies: &bodies,
            stamps: Timestamps::FIXED,
            act_component: None,
            sketches: &[],
            planes: &[],
            persistent_id: self.persistent_id,
            geometry: Vec::new(),
            context_value: 0,
        };
        writer.timeline(&mut out)?;
        writer.context(&mut out)?;
        writer.components(&mut out)?;
        writer.origin(&mut out)?;
        writer.parameter_collection(&mut out, &parameter_indices)?;
        out.record(&classes.aggregate, indices.aggregate);
        writer.body_references(&mut out)?;
        Ok((parameter_records, out, residual_losses(&indices, &bodies)?))
    }

    pub(super) fn roster_bodies<'a>(&self, target: &'a CadIr) -> Vec<RosterBody<'a>> {
        self.bodies
            .iter()
            .filter_map(|planned| {
                let body = target
                    .geometry
                    .bodies
                    .iter()
                    .find(|body| &body.id == planned.id)?;
                Some(RosterBody {
                    id: &body.id,
                    faces: planned.faces.len(),
                    edges: planned.edges,
                    sheet: body.kind == cadmpeg_ir::topology::BodyKind::Sheet,
                    node_guid: deterministic_guid("browser-node", body.id.as_str())
                        .to_ascii_lowercase(),
                    parameter_guid: deterministic_guid("body-parameter", body.id.as_str())
                        .to_ascii_lowercase(),
                })
            })
            .collect()
    }

    pub(super) fn roster_records(
        ctx: &Context<'_>,
        parameters: &ParameterPlan,
        out: &mut DesignRecords,
    ) -> Result<(), CodecError> {
        let mut indices = Indices::roster();
        let geometry = ctx
            .roster
            .geometry()
            .map(|records| {
                let profile = ctx
                    .roster
                    .sketches
                    .items
                    .get(records.sketch())
                    .map(|sketch| sketch.scope)
                    .ok_or_else(|| {
                        CodecError::malformed(format_args!(
                            "{} sketch {}",
                            records.family(),
                            records.sketch()
                        ))
                    })?;
                Ok::<_, CodecError>(GeometryItem { records, profile })
            })
            .collect::<Result<Vec<_>, _>>()?;
        if !ctx.roster.base_feature {
            indices.item = None;
        }
        let classes = Classes::of(ctx)?;
        let bodies = ctx
            .roster
            .bodies
            .iter()
            .zip(&ctx.bodies)
            .map(|(records, body)| BodyRecords {
                design_reference: records.design,
                parameter_reference: records.parameter,
                node: records.node,
                tracking: records.tracking,
                node_guid: body.node_guid.clone(),
                parameter_guid: body.parameter_guid.clone(),
            })
            .collect::<Vec<_>>();
        let preceding = ctx
            .roster
            .sketches
            .items
            .len()
            .checked_add(ctx.roster.planes.len())
            .ok_or_else(|| CodecError::NotImplemented("persistent identity overflow".into()))?;
        let writer = Writer {
            indices: &indices,
            classes: &classes,
            bodies: &bodies,
            stamps: ctx.values.stamps,
            act_component: Some(roster::ACT_COMPONENT),
            sketches: &ctx.roster.sketches.items,
            planes: &ctx.roster.planes,
            persistent_id: persistent_id(preceding)?,
            geometry,
            context_value: ctx.timeline_value.value(),
        };
        writer.timeline(out)?;
        writer.context(out)?;
        if let Some(item) = &indices.item {
            writer.item(out, item)?;
        }
        writer.components(out)?;
        writer.origin_container(out)?;
        writer.parameter_collection(out, &ctx.collected_parameters())?;
        if ctx.roster.parameters.is_empty() {
            return Ok(());
        }
        parameters.roster_records(
            &ctx.class(types::PARAMETER.guid)?,
            &ctx.roster.parameters,
            indices.collection,
            roster::PARAMETER_DISCRIMINATOR,
            out,
        )
    }

    fn body_records(
        &self,
        registry: &mut GeneratedDesignRegistry,
    ) -> Result<Vec<BodyRecords>, CodecError> {
        let nodes = registry
            .browser_nodes
            .as_ref()
            .map(|nodes| {
                nodes
                    .nodes
                    .iter()
                    .map(|node| (&node.body, node))
                    .collect::<HashMap<_, _>>()
            })
            .unwrap_or_default();
        let mut joined = Vec::new();
        for body in &self.bodies {
            let node = nodes.get(body.id).ok_or_else(|| {
                CodecError::malformed(format_args!(
                    "Base Feature body {} has no browser node",
                    body.id
                ))
            })?;
            let design_reference = u32::try_from(node.entity_suffix).map_err(|_| {
                CodecError::NotImplemented("Design body entity suffix exceeds u32".into())
            })?;
            joined.push((
                design_reference,
                node.record_index,
                node.node_guid.clone(),
                deterministic_guid("body-parameter", body.id.as_str()),
            ));
        }
        joined
            .into_iter()
            .map(|(design_reference, node, node_guid, parameter_guid)| {
                Ok(BodyRecords {
                    design_reference,
                    parameter_reference: registry.allocate()?,
                    node,
                    tracking: registry.allocate()?,
                    node_guid,
                    parameter_guid,
                })
            })
            .collect()
    }
}

impl Indices {
    fn roster() -> Self {
        Self {
            timeline: 207,
            context: roster::CONTEXT,
            item: Some(ItemIndices {
                scope: roster::SCOPE,
                result_owner: 213,
                result_companion: 214,
                tracked_results: 212,
                item_companion: 211,
                scope_timestamps: 210,
            }),
            owner_collection: 199,
            component: 205,
            component_timestamps: 206,
            component_link: 208,
            context_12d00ac0: 202,
            context_016d8c93: 204,
            context_members: 200,
            dependencies: 201,
            persistent_ids: 203,
            origin: roster::ORIGIN,
            origin_point: 25,
            origin_axes: 26,
            origin_planes: 29,
            collection: roster::PARAMETER_COLLECTION,
            collection_companion: 18,
            aggregate: roster::AGGREGATE,
        }
    }

    fn allocate(registry: &mut GeneratedDesignRegistry) -> Result<Self, CodecError> {
        let timeline = registry.allocate()?;
        let context = registry.allocate()?;
        Ok(Self {
            timeline,
            context,
            item: None,
            owner_collection: registry.allocate()?,
            component: registry.allocate()?,
            component_timestamps: registry.allocate()?,
            component_link: registry.allocate()?,
            context_12d00ac0: registry.allocate()?,
            context_016d8c93: registry.allocate()?,
            context_members: registry.allocate()?,
            dependencies: registry.allocate()?,
            persistent_ids: registry.allocate()?,
            origin: registry.allocate()?,
            origin_point: registry.allocate()?,
            origin_axes: registry.allocate_run(3)?,
            origin_planes: registry.allocate_run(3)?,
            collection: registry.allocate()?,
            collection_companion: registry.allocate()?,
            aggregate: registry.allocate()?,
        })
    }
}

impl Classes {
    fn build(
        has_item: bool,
        has_body_reference: bool,
        mut resolve: impl FnMut(TypeRow, &[u32]) -> Result<DesignClassTag, CodecError>,
        indices: Option<(&Indices, &[BodyRecords])>,
    ) -> Result<Self, CodecError> {
        let item = indices.and_then(|(indices, _)| indices.item.as_ref());
        let item_ids =
            |select: fn(&ItemIndices) -> u32| item.map(select).into_iter().collect::<Vec<_>>();
        let mut timestamps = item_ids(|item| item.result_companion);
        timestamps.extend(item_ids(|item| item.scope_timestamps));
        if let Some((indices, _)) = indices {
            timestamps.push(indices.component_timestamps);
        }
        let (body_references, tracking, origin_axes, origin_planes) = match indices {
            Some((indices, bodies)) => (
                bodies
                    .iter()
                    .flat_map(|body| [body.design_reference, body.parameter_reference])
                    .collect::<Vec<_>>(),
                bodies.iter().map(|body| body.tracking).collect::<Vec<_>>(),
                run_of_three(indices.origin_axes)?.to_vec(),
                run_of_three(indices.origin_planes)?.to_vec(),
            ),
            None => (Vec::new(), Vec::new(), Vec::new(), Vec::new()),
        };
        let one = |select: fn(&Indices) -> u32| {
            indices
                .map(|(indices, _)| select(indices))
                .into_iter()
                .collect::<Vec<_>>()
        };
        Ok(Self {
            timeline: resolve(types::TIMELINE, &one(|i| i.timeline))?,
            context: resolve(types::TIMELINE_CONTEXT, &one(|i| i.context))?,
            item: if has_item {
                Some(ItemClasses {
                    scope: resolve(types::BASE_FEATURE, &item_ids(|item| item.scope))?,
                    result_owner: resolve(
                        types::RESULT_OWNER,
                        &item_ids(|item| item.result_owner),
                    )?,
                    tracking: resolve(types::BODY_TRACKING, &tracking)?,
                    tracked_results: resolve(
                        types::TRACKED_RESULTS,
                        &item_ids(|item| item.tracked_results),
                    )?,
                    item_companion: resolve(
                        types::ITEM_TAIL_COMPANION,
                        &item_ids(|item| item.item_companion),
                    )?,
                })
            } else {
                None
            },
            timestamps: resolve(types::RECORD_TIMESTAMPS, &timestamps)?,
            owner_collection: resolve(types::OWNER_COLLECTION, &one(|i| i.owner_collection))?,
            component: resolve(types::COMPONENT_RECORD, &one(|i| i.component))?,
            component_link: resolve(types::CONTEXT_COMPONENT_LINK, &one(|i| i.component_link))?,
            context_12d00ac0: resolve(types::CONTEXT_12D00AC0, &one(|i| i.context_12d00ac0))?,
            context_016d8c93: resolve(types::CONTEXT_016D8C93, &one(|i| i.context_016d8c93))?,
            context_members: resolve(types::CONTEXT_MEMBERS, &one(|i| i.context_members))?,
            dependencies: resolve(types::DEPENDENCIES, &one(|i| i.dependencies))?,
            persistent_ids: resolve(types::PERSISTENT_IDS, &one(|i| i.persistent_ids))?,
            origin: resolve(types::ORIGIN, &one(|i| i.origin))?,
            origin_point: resolve(types::ORIGIN_POINT, &one(|i| i.origin_point))?,
            origin_axis: resolve(types::ORIGIN_AXIS, &origin_axes)?,
            origin_plane: resolve(types::ORIGIN_PLANE, &origin_planes)?,
            collection: resolve(types::PARAMETER_COLLECTION, &one(|i| i.collection))?,
            collection_companion: resolve(
                types::COLLECTION_COMPANION,
                &one(|i| i.collection_companion),
            )?,
            aggregate: resolve(types::COMPONENT_AGGREGATE, &one(|i| i.aggregate))?,
            body_reference: if has_body_reference {
                Some(resolve(types::BODY_REFERENCE, &body_references)?)
            } else {
                None
            },
            object: resolve(types::DATA_MODEL_OBJECT, &[])?,
            tracking_entry: resolve(types::TRACKING_ENTRY, &[])?,
            collection_base: resolve(types::COLLECTION, &[])?,
        })
    }

    fn of(ctx: &Context<'_>) -> Result<Self, CodecError> {
        Self::build(
            ctx.roster.base_feature,
            !ctx.roster.bodies.is_empty(),
            |row, _| ctx.class(row.guid),
            None,
        )
    }

    fn register(
        registry: &mut GeneratedDesignRegistry,
        indices: &Indices,
        bodies: &[BodyRecords],
    ) -> Result<Self, CodecError> {
        for ancestor in types::ANCESTORS {
            registry.register(ancestor, &[])?;
        }
        let classes = Self::build(
            true,
            true,
            |row, ids| registry.register(row, ids),
            Some((indices, bodies)),
        )?;
        registry.register(types::AGGREGATE, &[])?;
        Ok(classes)
    }
}

struct ItemClasses {
    scope: DesignClassTag,
    result_owner: DesignClassTag,
    tracking: DesignClassTag,
    tracked_results: DesignClassTag,
    item_companion: DesignClassTag,
}

struct Writer<'a> {
    indices: &'a Indices,
    classes: &'a Classes,
    bodies: &'a [BodyRecords],
    stamps: Timestamps,
    /// The ACT component record the `549FBB80` record names, where the
    /// archive holds an ACT segment.
    act_component: Option<u32>,
    sketches: &'a [SketchRecords],
    planes: &'a [PlaneRecords],
    persistent_id: u64,
    geometry: Vec<GeometryItem<'a>>,
    context_value: u64,
}

struct GeometryItem<'a> {
    records: &'a ItemRecords<'a>,
    profile: u32,
}

enum TimelineItem<'a> {
    Sketch(&'a SketchRecords),
    Plane(&'a PlaneRecords),
    Geometry(&'a GeometryItem<'a>),
}

#[derive(Clone, Copy)]
enum MemberList {
    Owners,
    Context,
}

impl Writer<'_> {
    fn items(&self) -> Vec<TimelineItem<'_>> {
        let mut items = Vec::new();
        let geometry = |position: usize| {
            self.geometry
                .iter()
                .filter(move |item| item.records.after() == position)
                .map(TimelineItem::Geometry)
        };
        for (position, sketch) in self.sketches.iter().enumerate() {
            items.extend(geometry(position));
            items.extend(
                self.planes
                    .iter()
                    .filter(|plane| plane.before == position)
                    .map(TimelineItem::Plane),
            );
            items.push(TimelineItem::Sketch(sketch));
        }
        items.extend(geometry(self.sketches.len()));
        items
    }
}

impl Writer<'_> {
    fn timeline(&self, out: &mut DesignRecords) -> Result<(), CodecError> {
        let indices = self.indices;
        let scopes = self
            .items()
            .iter()
            .map(|item| match item {
                TimelineItem::Sketch(sketch) => sketch.scope,
                TimelineItem::Plane(plane) => plane.scope,
                TimelineItem::Geometry(item) => item.records.scope(),
            })
            .chain(indices.item.as_ref().map(|item| item.scope))
            .collect::<Vec<_>>();
        out.record(&self.classes.timeline, indices.timeline)
            .zeros(10)
            .reference(indices.context)
            .u32(count(scopes.len())?);
        for scope in scopes {
            out.reference(scope);
        }
        Ok(())
    }

    /// The members of the owner collection (`Owners`) or `B65B5682` (`Context`).
    fn members(&self, list: MemberList) -> Vec<u32> {
        let mut members = vec![self.indices.component];
        for item in self.items() {
            match (list, item) {
                (MemberList::Owners, TimelineItem::Sketch(sketch)) => {
                    members.extend([sketch.scope, sketch.path, sketch.placement]);
                    members.extend(sketch.owners());
                }
                (MemberList::Context, TimelineItem::Sketch(sketch)) => {
                    members.extend([sketch.path, sketch.placement]);
                    members.extend(sketch.owners());
                    members.push(sketch.scope);
                }
                (MemberList::Owners, TimelineItem::Plane(plane)) => {
                    members.extend([
                        plane.along[1],
                        plane.path,
                        plane.placement,
                        plane.scope,
                        plane.extra[1],
                    ]);
                }
                (MemberList::Context, TimelineItem::Plane(plane)) => {
                    members.extend([
                        plane.along[1],
                        plane.path,
                        plane.extra[1],
                        plane.placement,
                        plane.scope,
                    ]);
                }
                (MemberList::Owners, TimelineItem::Geometry(item)) => {
                    members.extend(item.records.owners());
                }
                (MemberList::Context, TimelineItem::Geometry(item)) => {
                    members.extend(item.records.context_members());
                }
            }
        }
        if let Some(item) = &self.indices.item {
            members.extend([item.scope, item.result_owner]);
        }
        members
    }

    fn context(&self, out: &mut DesignRecords) -> Result<(), CodecError> {
        let indices = self.indices;
        let nodes = self
            .bodies
            .iter()
            .map(|body| body.node)
            .chain(
                self.geometry
                    .iter()
                    .filter_map(|item| item.records.place.rolled().map(|body| body.node)),
            )
            .collect::<Vec<_>>();
        out.record(&self.classes.context, indices.context)
            .zeros(10)
            .u32(count(nodes.len())?);
        for node in nodes {
            out.reference(node);
        }
        let mut counters = Vec::<(&str, u64)>::new();
        if indices.item.is_some() {
            counters.push((FAMILY_COUNTER, 1));
        }
        for item in &self.geometry {
            match counters
                .iter_mut()
                .find(|(name, _)| *name == item.records.counter())
            {
                Some((_, value)) => {
                    *value = value.checked_add(1).ok_or_else(|| {
                        CodecError::NotImplemented("Design counter overflow".into())
                    })?;
                }
                None => counters.push((item.records.counter(), 1)),
            }
        }
        if !self.sketches.is_empty() {
            counters.push((
                SKETCH_COUNTER,
                u64::try_from(self.sketches.len()).map_err(|_| {
                    CodecError::NotImplemented("Sketch item count exceeds u64".into())
                })?,
            ));
        }
        if !self.planes.is_empty() {
            counters.push((
                WORKPLANE_COUNTER,
                u64::try_from(self.planes.len()).map_err(|_| {
                    CodecError::NotImplemented("WorkPlane item count exceeds u64".into())
                })?,
            ));
        }
        out.u32(count(counters.len())?);
        for (name, value) in counters {
            out.lp_ascii(name)?.u64(value);
        }
        out.u64(self.context_value)
            .u32(1)
            .reference(indices.component_link);
        for record in [
            indices.context_12d00ac0,
            indices.context_members,
            indices.timeline,
            indices.dependencies,
            indices.persistent_ids,
            indices.owner_collection,
            indices.context_016d8c93,
        ] {
            out.reference(record);
        }
        out.header(&self.classes.object, indices.context)
            .zeros(8)
            .reference(indices.aggregate);
        Ok(())
    }

    fn item(&self, out: &mut DesignRecords, item: &ItemIndices) -> Result<(), CodecError> {
        let (indices, classes) = (self.indices, self.classes);
        let bodies = count(self.bodies.len())?;
        let item_classes = classes
            .item
            .as_ref()
            .ok_or_else(|| CodecError::Malformed("the Base Feature item has no classes".into()))?;
        out.record(&item_classes.scope, item.scope)
            .zeros(8)
            .byte(1)
            .u32(
                bodies
                    .checked_mul(2)
                    .ok_or_else(|| CodecError::NotImplemented("Base Feature body count".into()))?,
            );
        for body in self.bodies {
            out.member(body.design_reference, 0);
        }
        for body in self.bodies {
            out.member(body.parameter_reference, 0);
        }
        out.reference(0).u32(bodies);
        for body in self.bodies {
            out.reference(body.parameter_reference);
        }
        out.byte(0).member(item.result_owner, 0).u32(bodies);
        for body in self.bodies {
            out.reference(body.node);
        }
        out.zeros(8).lp_utf16(NULL_GUID)?;
        out.zeros(3)
            .u32(1)
            .reference(item.result_owner)
            .u32(HEAD_STATE)
            .lp_utf16(FAMILY)?;
        out.u32(1)
            .u32(0)
            .u32(0)
            .u32(0)
            .zeros(3)
            .reference(item.tracked_results)
            .byte(0)
            .u32(ROOT_STATE)
            .u32(EPOCH)
            .f64(DURATION)
            .u32(EPOCH)
            .reference(item.item_companion)
            .byte(1)
            .byte(0)
            .byte(0)
            .reference(item.scope_timestamps)
            .zeros(2);
        out.header(&classes.object, item.scope)
            .zeros(8)
            .reference(indices.owner_collection);

        out.record(&item_classes.result_owner, item.result_owner)
            .zeros(22)
            .reference(item.scope)
            .zeros(20)
            .byte(1)
            .zeros(2)
            .reference(item.result_companion)
            .byte(0)
            .reference(item.scope)
            .header(&classes.object, item.result_owner)
            .zeros(8)
            .reference(indices.owner_collection);
        timestamp_table(
            out,
            &classes.timestamps,
            item.result_companion,
            false,
            &[],
            (item.result_owner, self.stamps.result),
        )?;

        out.record(&item_classes.tracked_results, item.tracked_results)
            .zeros(10)
            .u32(bodies);
        for (key, body) in (1u64..).zip(self.bodies) {
            out.reference(body.tracking).u64(key);
        }
        let next_key = u64::from(bodies)
            .checked_add(1)
            .ok_or_else(|| CodecError::NotImplemented("Base Feature body key overflow".into()))?;
        out.u64(next_key)
            .header(&classes.object, item.tracked_results)
            .zeros(9);
        for body in self.bodies {
            out.record(&item_classes.tracking, body.tracking).zeros(14);
            out.lp_utf16(&body.parameter_guid)?
                .lp_utf16(&body.node_guid)?
                .header(&classes.tracking_entry, body.tracking)
                .zeros(9);
        }
        out.record(&item_classes.item_companion, item.item_companion)
            .zeros(9)
            .byte(1)
            .zeros(8)
            .u32(0);
        timestamp_table(
            out,
            &classes.timestamps,
            item.scope_timestamps,
            true,
            &[
                (indices.component, self.stamps.component),
                (item.scope, self.stamps.scope),
            ],
            (item.scope, self.stamps.scope),
        )?;
        Ok(())
    }

    fn components(&self, out: &mut DesignRecords) -> Result<(), CodecError> {
        let (indices, classes) = (self.indices, self.classes);
        let members = self.members(MemberList::Owners);
        out.record(&classes.owner_collection, indices.owner_collection)
            .zeros(10)
            .header(&classes.collection_base, indices.owner_collection)
            .zeros(8)
            .u32(count(members.len())?);
        for member in &members {
            out.reference(*member);
        }
        out.reference(indices.context);

        out.record(&classes.component, indices.component)
            .zeros(10)
            .byte(1)
            .reference(indices.aggregate)
            .byte(1)
            .zeros(2)
            .reference(indices.component_timestamps)
            .zeros(2)
            .header(&classes.object, indices.component)
            .zeros(8)
            .reference(indices.owner_collection);
        timestamp_table(
            out,
            &classes.timestamps,
            indices.component_timestamps,
            false,
            &[],
            (indices.component, self.stamps.component),
        )?;

        let (act_target, act_segment) = self.act_component.map_or((0, 0), |record| {
            (record, roster::segment::SegmentKind::Act.id())
        });
        out.record(&classes.component_link, indices.component_link)
            .zeros(22)
            .u32(3)
            .byte(0)
            .cross_segment_reference(u64::from(act_target), act_segment)
            .reference(indices.aggregate)
            .u32(u32::MAX)
            .u32(0);
        out.record(&classes.context_12d00ac0, indices.context_12d00ac0)
            .zeros(18)
            .reference(indices.context);
        out.record(&classes.context_016d8c93, indices.context_016d8c93)
            .zeros(14)
            .reference(indices.context);
        let context_members = self.members(MemberList::Context);
        out.record(&classes.context_members, indices.context_members)
            .zeros(10)
            .reference(indices.context)
            .byte(1)
            .u32(count(context_members.len())?);
        for member in &context_members {
            out.reference(*member);
        }

        let (inputs, dependents) = self.dependencies();
        out.record(&classes.dependencies, indices.dependencies)
            .zeros(10)
            .byte(u8::from(!inputs.is_empty()))
            .u32(count(inputs.len())?);
        dependency_entries(out, &inputs)?;
        out.reference(indices.context).u32(count(dependents.len())?);
        dependency_entries(out, &dependents)?;

        let identities = self.identities()?;
        let mut forward = identities.clone();
        forward.sort_unstable_by_key(|(scope, _)| *scope);
        out.record(&classes.persistent_ids, indices.persistent_ids)
            .zeros(10)
            .u32(count(forward.len())?);
        for (scope, owned) in &forward {
            out.u64(u64::from(*scope)).u32(count(owned.len())?);
            for identity in owned {
                out.u64(*identity);
            }
        }
        let pairs = identities
            .iter()
            .flat_map(|(scope, owned)| owned.iter().map(move |identity| (*identity, *scope)))
            .collect::<Vec<_>>();
        out.u32(count(pairs.len())?);
        for (identity, scope) in &pairs {
            out.u64(*identity).u64(u64::from(*scope));
        }
        out.u32(0).reference(indices.context);
        Ok(())
    }

    fn identities(&self) -> Result<Vec<(u32, Vec<u64>)>, CodecError> {
        let mut identities = Vec::new();
        let mut next = FIRST_IDENTITY;
        for item in self.items() {
            let (scope, owned) = match item {
                TimelineItem::Sketch(sketch) => (sketch.scope, 1_u64),
                TimelineItem::Plane(plane) => (plane.scope, 1_u64),
                TimelineItem::Geometry(item) => (item.records.scope(), 2_u64),
            };
            let end = next
                .checked_add(owned)
                .ok_or_else(|| CodecError::NotImplemented("persistent identity overflow".into()))?;
            identities.push((scope, (next..end).collect()));
            next = end;
        }
        if let Some(item) = &self.indices.item {
            identities.push((item.scope, vec![self.persistent_id]));
        }
        Ok(identities)
    }

    /// The input and dependent maps of the dependency table. A scope depends
    /// on the component record and a `Sketch` scope on its placement, which
    /// depends on its placement path; a `WorkPlane` placement depends on its
    /// owners and path, and the path of a sketch on its plane on the
    /// `WorkPlane` scope; the result owner depends on the `Base Feature`
    /// scope. A Base Feature design lists both maps in ascending record
    /// index. A design with a geometry item lists the inputs in timeline
    /// order with the item's in its own order (f3d-open-items.md DR-919),
    /// and the dependents in ascending record index. A record with edges
    /// from several items has one dependent entry.
    fn dependencies(&self) -> (Vec<Dependency>, Vec<Dependency>) {
        let component = self.indices.component;
        let mut inputs = Vec::new();
        let mut dependents = Vec::new();
        let mut scopes = Vec::new();
        for item in self.items() {
            match item {
                TimelineItem::Sketch(sketch) => {
                    let mut edges = vec![(component, COMPONENT_EDGE), (sketch.placement, EDGE)];
                    edges.extend(sketch.owners().map(|owner| (owner, EDGE)));
                    inputs.push((sketch.scope, edges));
                    inputs.push((sketch.placement, vec![(sketch.path, EDGE)]));
                    dependents.push((sketch.path, vec![(sketch.placement, EDGE)]));
                    dependents.push((sketch.placement, vec![(sketch.scope, EDGE)]));
                    dependents.extend(
                        sketch
                            .owners()
                            .map(|owner| (owner, vec![(sketch.scope, EDGE)])),
                    );
                    if let Some(plane) = sketch.plane_scope {
                        inputs.push((sketch.path, vec![(plane, SKETCH_EDGE)]));
                        dependents.push((plane, vec![(sketch.path, SKETCH_EDGE)]));
                    }
                    scopes.push(sketch.scope);
                }
                TimelineItem::Plane(plane) => {
                    let [along, extra] = [plane.along[1], plane.extra[1]];
                    inputs.push((
                        plane.scope,
                        vec![(component, COMPONENT_EDGE), (plane.placement, EDGE)],
                    ));
                    inputs.push((
                        plane.placement,
                        vec![(along, EDGE), (plane.path, EDGE), (extra, EDGE)],
                    ));
                    dependents.push((along, vec![(plane.placement, EDGE)]));
                    dependents.push((plane.path, vec![(plane.placement, EDGE)]));
                    dependents.push((extra, vec![(plane.placement, EDGE)]));
                    dependents.push((plane.placement, vec![(plane.scope, EDGE)]));
                    scopes.push(plane.scope);
                }
                TimelineItem::Geometry(item) => {
                    let (item_inputs, item_dependents) =
                        item.records.dependencies(component, item.profile);
                    inputs.extend(item_inputs);
                    dependents.extend(item_dependents);
                    scopes.push(item.records.scope());
                }
            }
        }
        if let Some(item) = &self.indices.item {
            inputs.push((item.scope, vec![(component, COMPONENT_EDGE)]));
            inputs.push((item.result_owner, vec![(item.scope, EDGE)]));
            dependents.push((item.scope, vec![(item.result_owner, EDGE)]));
            scopes.push(item.scope);
        }
        if !scopes.is_empty() {
            scopes.sort_unstable();
            dependents.push((
                component,
                scopes
                    .into_iter()
                    .map(|scope| (scope, COMPONENT_EDGE))
                    .collect(),
            ));
        }
        if self.geometry.is_empty() {
            inputs.sort_by_key(|&(record, _)| record);
        }
        dependents.sort_by_key(|&(record, _)| record);
        let mut merged = Vec::<Dependency>::with_capacity(dependents.len());
        for (record, edges) in dependents {
            match merged.last_mut() {
                Some((last, earlier)) if *last == record => earlier.extend(edges),
                _ => merged.push((record, edges)),
            }
        }
        (inputs, merged)
    }

    fn origin(&self, out: &mut DesignRecords) -> Result<(), CodecError> {
        let (indices, classes) = (self.indices, self.classes);
        self.origin_container(out)?;
        out.record(&classes.origin_point, indices.origin_point);
        for axis in run_of_three(indices.origin_axes)? {
            out.record(&classes.origin_axis, axis);
        }
        for plane in run_of_three(indices.origin_planes)? {
            out.record(&classes.origin_plane, plane);
        }
        Ok(())
    }

    fn origin_container(&self, out: &mut DesignRecords) -> Result<(), CodecError> {
        let (indices, classes) = (self.indices, self.classes);
        out.record(&classes.origin, indices.origin)
            .zeros(12)
            .u32(7)
            .reference(indices.origin_point);
        for axis in run_of_three(indices.origin_axes)? {
            out.reference(axis);
        }
        for plane in run_of_three(indices.origin_planes)? {
            out.reference(plane);
        }
        out.reference(indices.aggregate);
        Ok(())
    }

    fn parameter_collection(
        &self,
        out: &mut DesignRecords,
        parameters: &[u32],
    ) -> Result<(), CodecError> {
        let (indices, classes) = (self.indices, self.classes);
        let parameter_count = count(parameters.len())?;
        out.record(&classes.collection, indices.collection)
            .zeros(19)
            .u32(parameter_count)
            .reference(indices.collection_companion)
            .byte(0)
            .u32(parameter_count);
        for parameter in parameters {
            out.reference(*parameter);
        }
        out.reference(indices.aggregate);
        out.record(&classes.collection_companion, indices.collection_companion)
            .zeros(8)
            .byte(1)
            .u32(1)
            .reference(indices.collection)
            .zeros(9);
        Ok(())
    }

    fn body_references(&self, out: &mut DesignRecords) -> Result<(), CodecError> {
        for body in self.bodies {
            let class = self.classes.body_reference.as_ref().ok_or_else(|| {
                CodecError::Malformed("a result body with no body-reference class".into())
            })?;
            for (record, property, other) in [
                (
                    body.design_reference,
                    "BASEFEAT_DM_BODY_REF",
                    body.parameter_reference,
                ),
                (
                    body.parameter_reference,
                    "BASEFEAT_PM_BODY_REF",
                    body.design_reference,
                ),
            ] {
                out.record(class, record)
                    .zeros(9)
                    .byte(1)
                    .u32(1)
                    .lp_ascii(property)?
                    .lp_ascii("PassiveRefMetaType")?;
                out.reference(other).lp_utf16(&format!("0_{record}"))?;
            }
        }
        Ok(())
    }
}

pub(super) fn timestamp_table(
    out: &mut DesignRecords,
    class: &DesignClassTag,
    record: u32,
    scope: bool,
    entries: &[(u32, u64)],
    owner: (u32, u64),
) -> Result<(), CodecError> {
    let prefix = u8::from(scope);
    out.record(class, record)
        .zeros(14)
        .byte(prefix)
        .byte(prefix)
        .u32(count(entries.len())?);
    for (entry, timestamp) in entries.iter().chain([&owner]) {
        out.reference(*entry).u64(*timestamp);
    }
    out.zeros(8);
    Ok(())
}

pub(super) type Dependency = (u32, Vec<(u32, u32)>);

fn dependency_entries(out: &mut DesignRecords, entries: &[Dependency]) -> Result<(), CodecError> {
    for (record, edges) in entries {
        out.reference(*record).u32(count(edges.len())?);
        for (edge, flag) in edges {
            out.reference(*edge).u32(*flag);
        }
    }
    Ok(())
}

fn count(length: usize) -> Result<u32, CodecError> {
    u32::try_from(length).map_err(|_| CodecError::NotImplemented("Design run exceeds u32".into()))
}

fn run_of_three(start: u32) -> Result<[u32; 3], CodecError> {
    let second = start
        .checked_add(1)
        .ok_or_else(|| CodecError::NotImplemented("origin record index overflow".into()))?;
    let third = start
        .checked_add(2)
        .ok_or_else(|| CodecError::NotImplemented("origin record index overflow".into()))?;
    Ok([start, second, third])
}

fn residual_losses(indices: &Indices, bodies: &[BodyRecords]) -> Result<Vec<LossNote>, CodecError> {
    let mut records = vec![
        format!(
            "record {} (component aggregate E03784ED: its references and runs)",
            indices.aggregate
        ),
        format!(
            "record {} (E03784ED link 549FBB80: the target of its cross-segment reference)",
            indices.component_link
        ),
        format!(
            "record {} (origin point 0E18EEF2: its payload)",
            indices.origin_point
        ),
    ];
    records.extend(
        run_of_three(indices.origin_axes)?
            .into_iter()
            .map(|axis| format!("record {axis} (origin axis 19031004: its payload)")),
    );
    records.extend(
        run_of_three(indices.origin_planes)?
            .into_iter()
            .map(|plane| format!("record {plane} (origin plane 8D424E29: its payload and name)")),
    );
    records.extend(
        [indices.owner_collection, indices.context_members].map(|record| {
            format!("record {record} (member list of a design with no Base Feature)")
        }),
    );
    records.extend(bodies.iter().flat_map(|body| {
        [body.design_reference, body.parameter_reference].map(|record| {
            format!("record {record} (body-reference record D3937028: its GUID and presentation members)")
        })
    }));
    let stamp_records = [format!(
        "record {} (component record-timestamp table)",
        indices.component_timestamps
    )];
    Ok(ListedExportLoss::RecordResidualUnavailable
        .note(
            "F3D",
            "writes these Design records with zero bytes where the specification states no value",
            records,
        )
        .into_iter()
        .chain(ListedExportLoss::RecordResidualUnavailable.note(
            "F3D",
            roster::FIXED_CLOCK,
            stamp_records,
        ))
        .collect())
}
