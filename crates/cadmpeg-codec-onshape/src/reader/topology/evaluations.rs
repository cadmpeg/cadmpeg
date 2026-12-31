// SPDX-License-Identifier: Apache-2.0
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::serde_erase::json;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::{decode::DecodeContext, json, CodecError};
use cadmpeg_ir::design::evaluation::{
    BaseChain, Evaluation, EvaluationStatus, HeldChain, HeldState, StateBase, StateDelta,
};
use cadmpeg_ir::design::ids::{ContainerId, EvaluationId};
use cadmpeg_ir::design::names::{NameEntry, NativeName};
use cadmpeg_ir::design::refs::{EntityRef, Evaluated, Member, Position};
use cadmpeg_ir::ids::{BodyId, EdgeId, FaceId, ProductDefinitionId, VertexId};
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::reference::ReferenceRule;
use cadmpeg_ir::scalar::UnitVector3;
use cadmpeg_ir::CadIr;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

use super::{optional_rows, point as xyz, rows, text, vector, Inputs};
use crate::loss::OnshapeLossCode;
use crate::reader::id;

mod boundaries;

impl Inputs<'_> {
    pub(in crate::reader) fn evaluations(
        &self,
        ctx: &DecodeContext<'_>,
        ir: &mut CadIr,
        scope: &ProductDefinitionId,
    ) -> Result<(), CodecError> {
        let current: Vec<Position> = ir
            .design
            .scopes
            .iter()
            .filter(|s| s.definition == *scope)
            .flat_map(|s| &s.current)
            .map(|state| state.at.clone())
            .collect();
        let start = Position::Start(
            ContainerId::mint(id("container", "Part Studio")).map_err(CodecError::malformed)?,
        );
        let feature_positions: std::collections::HashMap<String, usize> = ir
            .design
            .features
            .iter()
            .enumerate()
            .map(|(i, f)| (f.id.as_str().to_owned(), i))
            .collect();
        let effective_current: Vec<Position> = current
            .iter()
            .map(|at| {
                let mut pos = at.clone();
                while let Position::After(Member::Feature(ref fid)) = pos {
                    let Some(&index) = feature_positions.get(fid.as_str()) else {
                        break;
                    };
                    if !ir.design.features[index].is_stateless() {
                        break;
                    }
                    pos = match index.checked_sub(1) {
                        None => start.clone(),
                        Some(prev) => {
                            Position::After(Member::Feature(ir.design.features[prev].id.clone()))
                        }
                    };
                }
                pos
            })
            .collect();
        let mut emitted: BTreeSet<Option<String>> = BTreeSet::new();
        let mut name_index = NameIndex::default();
        let earlier_notes = self.sampling_report.borrow().notes.len();
        let mut assumed = BTreeSet::new();
        let mut chain = HeldChain::new(
            BaseChain::new(StateBase::Empty, 0, &ctx.policy().limits),
            HeldState::default(),
        );
        let mut owners = Owners::new();
        let mut decoded_state: Option<Position> = None;
        let mut previous = start;
        for (ordinal, feature) in self.features.iter().enumerate() {
            let Some(native) = feature.get("featureId").and_then(Value::as_str) else {
                continue;
            };
            let feature_id = id("feature", native);
            let Some(&feature_index) = feature_positions.get(&feature_id) else {
                continue;
            };
            let decoded = &ir.design.features[feature_index];
            let feature_id = decoded.id.clone();
            let changes_state = !decoded.is_stateless();
            let position_key = match &previous {
                Position::Start(_) => None,
                Position::After(Member::Feature(id)) => Some(id.as_str().to_owned()),
                Position::After(_) => Some(format!("{previous:?}")),
            };
            if self.indices.contains(&ordinal)
                && !current.contains(&previous)
                && !emitted.contains(&position_key)
            {
                emitted.insert(position_key);
                let result = self
                    .bundle
                    .json(&format!("{}/bodydetails/{ordinal}.json", self.prefix))
                    .map_err(|e| e.to_string())
                    .and_then(|response| {
                        crate::archive::microversion(response, "microversionId", self.mid)?;
                        records(
                            response,
                            scope,
                            &mut self.sampling_report.borrow_mut(),
                            &mut assumed,
                        )
                    });
                match result {
                    Ok((state, state_owners)) => {
                        let charge =
                            cadmpeg_core::decode::u64_from_index(state.records.entity_count())
                                .checked_add(1)
                                .ok_or_else(|| {
                                    CodecError::malformed("rollback evaluation entity overflow")
                                })?;
                        ctx.charge_entities(charge, "Onshape rollback evaluation")?;
                        let evaluation_id = EvaluationId::mint(id(
                            "evaluation",
                            &format!("{}:{ordinal}", self.prefix),
                        ))
                        .map_err(CodecError::malformed)?;
                        let mut content = chain.push(evaluation_id.clone(), state)?;
                        content.delta.owners = StateDelta::entries_between(&state_owners, &owners);
                        owners = state_owners;
                        ir.design.evaluations.push(Evaluation {
                            content: Some(content),
                            ..Evaluation::new(
                                evaluation_id,
                                scope.clone(),
                                Evaluated::State(previous.clone()),
                                EvaluationStatus::Current,
                            )
                        });
                        name_index = NameIndex::from_names(&chain.state().names);
                        decoded_state = Some(previous.clone());
                    }
                    Err(reason) => self.sampling_report.borrow_mut().push_coded(
                        native,
                        OnshapeLossCode::EvaluationUnresolved,
                        reason,
                    ),
                }
            }
            if decoded_state.as_ref() == Some(&previous) && !effective_current.contains(&previous) {
                resolve_feature_picks(&mut ir.design.features[feature_index], &name_index)?;
            }
            if changes_state {
                previous = Position::After(Member::Feature(feature_id));
            }
        }
        for code in assumed {
            let detail = match code {
                OnshapeLossCode::EvaluationFaceSenseAssumed => "a rollback face takes the reversed sense where its orientation is false and the forward sense otherwise; the relation of orientation to the surface normal is assumed",
                OnshapeLossCode::EvaluationReferenceDirectionAssumed => "a rollback plane, cylinder, or circle stores no in-plane or reference direction; the reader takes the axis crossed with the x axis, or with the y axis where the absolute x component of the axis is 0.9 or more",
                OnshapeLossCode::EvaluationCoedgeSenseAssumed => "rollback coedges keep stored order and take orientation false as reversed and true as forward relative to the edge carrier; that orientation relation and radial order by stored occurrence are assumed",
                _ => "a rollback cylinder takes its stored axis as the cylinder axis",
            };
            self.sampling_report.borrow_mut().push_coded(
                "Part Studio rollback states",
                code,
                detail,
            );
        }
        let mut stated = BTreeSet::new();
        let mut position = 0_usize;
        self.sampling_report.borrow_mut().notes.retain(|note| {
            if let Some(next) = position.checked_add(1) {
                position = next;
            }
            position <= earlier_notes
                // message-text: a note that repeats word for word tells the reader nothing new
                || stated.insert((note.code.to_string(), note.message.clone()))
        });
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum EntityKind {
    Body,
    Face,
    Edge,
}

#[derive(Default)]
struct NameIndex {
    entries: BTreeMap<(EntityKind, NativeName), Option<EntityRef>>,
}

impl NameIndex {
    fn from_names(names: &BTreeMap<EntityRef, NameEntry>) -> Self {
        let mut entries: BTreeMap<(EntityKind, NativeName), Option<EntityRef>> = BTreeMap::new();
        for (entity, entry) in names {
            let Some(native) = entry.native.as_ref() else {
                continue;
            };
            let kind = match entity {
                EntityRef::Body(_) => EntityKind::Body,
                EntityRef::Face(_) => EntityKind::Face,
                EntityRef::Edge(_) => EntityKind::Edge,
                _ => continue,
            };
            entries
                .entry((kind, native.clone()))
                .and_modify(|slot| *slot = None)
                .or_insert_with(|| Some(entity.clone()));
        }
        Self { entries }
    }

    fn unique(&self, kind: Option<EntityKind>, native: &NativeName) -> Option<EntityRef> {
        if let Some(kind) = kind {
            return self
                .entries
                .get(&(kind, native.clone()))
                .and_then(Clone::clone);
        }
        let mut found: Option<EntityRef> = None;
        for kind in [EntityKind::Body, EntityKind::Face, EntityKind::Edge] {
            match self.entries.get(&(kind, native.clone())) {
                Some(None) => return None,
                Some(Some(entity)) => {
                    if found.is_some() {
                        return None;
                    }
                    found = Some(entity.clone());
                }
                None => {}
            }
        }
        found
    }
}

fn resolve_members<O: cadmpeg_ir::design::selection::MemberOrder>(
    members: &mut cadmpeg_ir::design::selection::Members<cadmpeg_ir::design::selection::Picked, O>,
    kind: Option<EntityKind>,
    names: &NameIndex,
) -> Result<(), CodecError> {
    use cadmpeg_ir::design::selection::Members;
    let mut picks = members.as_slice().to_vec();
    let mut changed = false;
    for picked in &mut picks {
        if picked.resolved.is_some() {
            continue;
        }
        let Some(native) = picked.native.as_ref() else {
            continue;
        };
        if let Some(entity) = names.unique(kind, native) {
            picked.resolved = Some(vec![entity]);
            changed = true;
        }
    }
    if changed {
        *members = Members::new(picks).map_err(CodecError::malformed)?;
    }
    Ok(())
}

fn resolve_selection<O: cadmpeg_ir::design::selection::MemberOrder>(
    selection: &mut cadmpeg_ir::design::selection::Selection<O>,
    kind: Option<EntityKind>,
    names: &NameIndex,
) -> Result<(), CodecError> {
    use cadmpeg_ir::design::selection::{Anchor, Picks};
    if selection.at != Anchor::Input {
        return Ok(());
    }
    match &mut selection.picks {
        Picks::Named(members) => resolve_members(members, kind, names)?,
        Picks::Rule {
            terms, excluded, ..
        } => {
            for term in terms.iter_mut().chain(excluded.iter_mut()) {
                resolve_members(&mut term.seeds, kind, names)?;
            }
        }
        Picks::Unread => {}
    }
    Ok(())
}

fn resolve_boolean(
    boolean: &mut cadmpeg_ir::design::options::Boolean,
    names: &NameIndex,
) -> Result<(), CodecError> {
    use cadmpeg_ir::design::options::{Boolean, Targets};
    if let Boolean::Apply {
        targets: Some(Targets::Selected(targets)),
        ..
    } = boolean
    {
        resolve_selection(targets, Some(EntityKind::Body), names)?;
    }
    Ok(())
}

fn resolve_inputs(
    inputs: &mut [cadmpeg_ir::design::construction::ConstructionInput],
    names: &NameIndex,
) -> Result<(), CodecError> {
    use cadmpeg_ir::design::construction::InputReference;
    for input in inputs {
        if let Some(InputReference::Picks(picks)) = &mut input.reference {
            resolve_selection(picks, None, names)?;
        }
    }
    Ok(())
}

fn resolve_limit<Q>(
    limit: &mut cadmpeg_ir::design::ops::shared::Limit<Q>,
    names: &NameIndex,
) -> Result<(), CodecError> {
    use cadmpeg_ir::design::ops::shared::Limit;
    match limit {
        Limit::ToGeometry { target, .. } => resolve_selection(target, None, names)?,
        Limit::ToPlane(plane) => resolve_inputs(&mut plane.inputs, names)?,
        Limit::ToPoint(point) => resolve_inputs(&mut point.inputs, names)?,
        _ => {}
    }
    Ok(())
}

fn resolve_span<Q>(
    span: &mut Option<cadmpeg_ir::design::ops::shared::Span<Q>>,
    names: &NameIndex,
) -> Result<(), CodecError> {
    use cadmpeg_ir::design::ops::shared::Span;
    if let Some(Span::Between { start, end }) = span {
        resolve_limit(start, names)?;
        resolve_limit(end, names)?;
    }
    Ok(())
}

fn resolve_feature_picks(
    feature: &mut cadmpeg_ir::design::feature::Feature,
    names: &NameIndex,
) -> Result<(), CodecError> {
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::ops::body::{PatternSeeds, SplitMode, SplitTool};
    use cadmpeg_ir::design::ops::datum::DatumElement;
    use cadmpeg_ir::design::ops::dressup::{FilletSet, RoundSide};
    use cadmpeg_ir::design::ops::shared::PatternLayout;
    use cadmpeg_ir::design::ops::sheet_metal::{BendSet, SheetMetalKind};
    use cadmpeg_ir::design::ops::swept::SweepOrientation;
    use cadmpeg_ir::design::options::{NativeOption, Targets};
    match &mut feature.definition.operation {
        FeatureOperation::Datum(datum) => {
            if let DatumElement::Plane(plane) = &mut datum.element {
                resolve_inputs(&mut plane.inputs, names)?;
            }
        }
        FeatureOperation::Extrude(extrude) => {
            use cadmpeg_ir::design::ops::swept::ExtrudeOrigin;
            resolve_selection(&mut extrude.profile, None, names)?;
            match &mut extrude.origin {
                Some(ExtrudeOrigin::Faces { faces, .. }) => {
                    resolve_selection(faces, Some(EntityKind::Face), names)?;
                }
                Some(ExtrudeOrigin::Plane(plane)) => resolve_inputs(&mut plane.inputs, names)?,
                Some(ExtrudeOrigin::Point(point)) => resolve_inputs(&mut point.inputs, names)?,
                _ => {}
            }
            resolve_span(&mut extrude.span, names)?;
            if let Some(boolean) = &mut extrude.output.boolean {
                resolve_boolean(boolean, names)?;
            }
        }
        FeatureOperation::Revolve(revolve) => {
            resolve_selection(&mut revolve.profile, None, names)?;
            if let Some(axis) = &mut revolve.axis {
                resolve_inputs(&mut axis.inputs, names)?;
            }
            resolve_span(&mut revolve.span, names)?;
            if let Some(boolean) = &mut revolve.output.boolean {
                resolve_boolean(boolean, names)?;
            }
        }
        FeatureOperation::Sweep(sweep) => {
            if let Some(SweepOrientation::Surface(faces)) = &mut sweep.controls.orientation {
                resolve_selection(faces, Some(EntityKind::Face), names)?;
            } else if let Some(SweepOrientation::Direction(direction)) =
                &mut sweep.controls.orientation
            {
                resolve_inputs(&mut direction.inputs, names)?;
            }
            if let Some(boolean) = &mut sweep.output.boolean {
                resolve_boolean(boolean, names)?;
            }
        }
        FeatureOperation::Loft(loft) => {
            if let Some(boolean) = &mut loft.output.boolean {
                resolve_boolean(boolean, names)?;
            }
        }
        FeatureOperation::Combine(combine) => {
            if let Some(target) = &mut combine.target {
                resolve_selection(target, Some(EntityKind::Body), names)?;
            }
            resolve_selection(&mut combine.tools, Some(EntityKind::Body), names)?;
        }
        FeatureOperation::Shell(shell) => {
            resolve_selection(&mut shell.removed, Some(EntityKind::Face), names)?;
            if let Some(bodies) = &mut shell.bodies {
                resolve_selection(bodies, Some(EntityKind::Body), names)?;
            }
        }
        FeatureOperation::Fillet(fillet) => {
            if let Some(keep) = &mut fillet.controls.keep {
                resolve_selection(keep, Some(EntityKind::Edge), names)?;
            }
            for set in &mut fillet.sets {
                match set {
                    FilletSet::Edges { edges, hold, .. } => {
                        resolve_selection(edges, Some(EntityKind::Edge), names)?;
                        for line in hold.iter_mut().flatten() {
                            resolve_selection(line, Some(EntityKind::Edge), names)?;
                        }
                    }
                    FilletSet::Faces { first, second, .. } => {
                        resolve_selection(&mut first.faces, Some(EntityKind::Face), names)?;
                        resolve_selection(&mut second.faces, Some(EntityKind::Face), names)?;
                    }
                    FilletSet::FullRound {
                        first,
                        center,
                        second,
                    } => {
                        resolve_selection(center, Some(EntityKind::Face), names)?;
                        for side in [first, second] {
                            if let RoundSide::Faces(faces) = side {
                                resolve_selection(faces, Some(EntityKind::Face), names)?;
                            }
                        }
                    }
                }
            }
        }
        FeatureOperation::Chamfer(chamfer) => {
            for set in &mut chamfer.sets {
                resolve_selection(&mut set.edges, Some(EntityKind::Edge), names)?;
                if let Some(reference) = &mut set.reference {
                    resolve_selection(reference, Some(EntityKind::Face), names)?;
                }
            }
            if let Some(NativeOption::OrderedSelection(order)) =
                chamfer.native_options.get_mut("chamfer_seed_order")
            {
                resolve_selection(order, Some(EntityKind::Edge), names)?;
            }
        }
        FeatureOperation::Hole(hole) => {
            if let Some(Targets::Selected(targets)) = &mut hole.targets {
                resolve_selection(targets, Some(EntityKind::Body), names)?;
            }
        }
        FeatureOperation::Split(split) => {
            if let SplitMode::ByTools { targets, tools, .. } = &mut split.mode {
                if let Some(targets) = targets {
                    resolve_selection(targets, None, names)?;
                }
                if let SplitTool::Geometry { tools, .. } = tools {
                    resolve_selection(tools, None, names)?;
                }
            }
        }
        FeatureOperation::Pattern(pattern) => {
            match &mut pattern.seeds {
                PatternSeeds::Bodies { bodies, .. } => {
                    resolve_selection(bodies, Some(EntityKind::Body), names)?;
                }
                PatternSeeds::Faces(faces) => {
                    resolve_selection(faces, Some(EntityKind::Face), names)?;
                }
                PatternSeeds::Features { .. } => {}
            }
            if let PatternLayout::Mirror(mirror) = &mut pattern.layout {
                resolve_inputs(&mut mirror.plane.inputs, names)?;
            }
        }
        FeatureOperation::Extend(extend) => {
            resolve_selection(&mut extend.edges, Some(EntityKind::Edge), names)?;
        }
        FeatureOperation::SheetMetal(sheet_metal) => match &mut sheet_metal.kind {
            SheetMetalKind::Flange(flange) => {
                resolve_selection(&mut flange.edges, Some(EntityKind::Edge), names)?;
            }
            SheetMetalKind::Hem(hem) => {
                resolve_selection(&mut hem.edges, Some(EntityKind::Edge), names)?;
            }
            SheetMetalKind::BreakCorner { corners, .. } => {
                resolve_selection(corners, Some(EntityKind::Edge), names)?;
            }
            SheetMetalKind::Refold {
                bends: Some(BendSet::Selected(bends)),
            } => {
                resolve_selection(bends, None, names)?;
            }
            SheetMetalKind::Unfold {
                fixed: Some(fixed), ..
            } => {
                resolve_selection(fixed, None, names)?;
            }
            SheetMetalKind::Convert(convert) => {
                resolve_selection(&mut convert.body, Some(EntityKind::Body), names)?;
                resolve_selection(&mut convert.fixed, Some(EntityKind::Face), names)?;
            }
            _ => {}
        },
        FeatureOperation::Draft(draft) => {
            for set in &mut draft.sets {
                if let Some(faces) = &mut set.faces {
                    resolve_selection(faces, Some(EntityKind::Face), names)?;
                }
                if let Some(fixed) = &mut set.fixed {
                    resolve_selection(fixed, Some(EntityKind::Edge), names)?;
                }
            }
        }
        FeatureOperation::Offset(offset) => {
            for set in &mut offset.sets {
                resolve_selection(&mut set.faces, Some(EntityKind::Face), names)?;
            }
        }
        FeatureOperation::Thicken(thicken) => {
            resolve_selection(&mut thicken.faces, Some(EntityKind::Face), names)?;
            if let Some(boolean) = &mut thicken.boolean {
                resolve_boolean(boolean, names)?;
            }
        }
        FeatureOperation::MoveFaces(move_faces) => {
            resolve_selection(&mut move_faces.faces, Some(EntityKind::Face), names)?;
        }
        FeatureOperation::DeleteFaces(delete_faces) => {
            resolve_selection(&mut delete_faces.faces, Some(EntityKind::Face), names)?;
        }
        FeatureOperation::DeleteBodies(delete_bodies) => {
            resolve_selection(&mut delete_bodies.bodies, Some(EntityKind::Body), names)?;
        }
        FeatureOperation::TransformBodies(transform) => {
            resolve_selection(&mut transform.bodies, Some(EntityKind::Body), names)?;
        }
        _ => {}
    }
    Ok(())
}

type Owners = BTreeMap<BodyId, ProductDefinitionId>;

fn records(
    response: &Value,
    scope: &ProductDefinitionId,
    report: &mut crate::reader::Report,
    assumed: &mut BTreeSet<OnshapeLossCode>,
) -> Result<(HeldState, Owners), String> {
    let mut topology = cadmpeg_ir::brep::Topology::default();
    let mut owners = Owners::new();
    let mut names = BTreeMap::new();
    let codec = cadmpeg_ir::codec_id!(crate::dialect::registry_ids::FORMAT);
    let mut name = |entity: EntityRef, native: &str| -> Result<(), String> {
        let native = NonBlankString::new(native).ok_or("a rollback entity id is blank")?;
        let entry = NameEntry {
            native: Some(NativeName::text(codec.clone(), native)),
            ..NameEntry::new()
        };
        names.insert(entity, entry);
        Ok(())
    };
    let mut edges = BTreeSet::new();
    for body in rows(response, "bodies")? {
        let native = text(body, "id")?;
        let body_id = id("body", native);
        let region = id("region", native);
        let shell = id("shell", native);
        let owned = BodyId::mint(body_id.as_str()).map_err(|e| e.to_string())?;
        owners.insert(owned.clone(), scope.clone());
        name(EntityRef::Body(owned), native)?;
        add(&mut topology.bodies, json!({"id":body_id,"kind":"general"}))?;
        add(
            &mut topology.regions,
            json!({"id":region,"body":body_id,"shells":[shell]}),
        )?;
        report.push_coded(native, OnshapeLossCode::EvaluationBoundaryPartial,
            "rollback body uses one general region and shell; exporter must store region and shell membership to prove that grouping; this loss does not mark retained face loops or edge endpoints incomplete");
        let mut vertices = std::collections::BTreeSet::new();
        for vertex in optional_rows(body, "vertices")? {
            let native = text(vertex, "id")?;
            vertices.insert(native);
        }
        let mut members = Vec::new();
        let first_edge = topology.edges.len();
        for edge in optional_rows(body, "edges")? {
            let edge_native = text(edge, "id")?;
            let edge_id = id("edge", edge_native);
            let curve_id = id("curve", text(edge, "id")?);
            let curve = edge.get("curve").unwrap_or(&Value::Null);
            let geometry = retained_carrier(curve, edge_native, false, report, assumed);
            let ends = match optional_rows(edge, "vertices")?
                .iter()
                .map(Value::as_str)
                .collect::<Option<Vec<_>>>()
                .as_deref()
            {
                Some([start, end]) if vertices.contains(start) && vertices.contains(end) => {
                    json!({"start":id("vertex", start),"end":id("vertex", end)})
                }
                Some([closed]) if vertices.contains(closed) => {
                    json!({"start":id("vertex", closed),"end":id("vertex", closed)})
                }
                _ => Value::Null,
            };
            let circle = geometry.pointer("/value/kind").and_then(Value::as_str) == Some("circle");
            let ends = if ends.is_null() {
                match stated_ends(edge)? {
                    Some((start, end)) if !(circle && start == end) => {
                        let mut minted = Vec::new();
                        for (role, position) in [("start", start), ("end", end)] {
                            let native = format!("{edge_native}/{role}");
                            add(
                                &mut topology.points,
                                json!({"id":id("point", &native),"position":xyz(position)}),
                            )?;
                            add(
                                &mut topology.vertices,
                                json!({"id":id("vertex", &native),"point":id("point", &native)}),
                            )?;
                            minted.push(id("vertex", &native));
                        }
                        json!({"start":minted[0],"end":minted[1]})
                    }
                    _ => Value::Null,
                }
            } else {
                ends
            };
            if ends.is_null() && !circle {
                report.push_coded(edge_native, OnshapeLossCode::EvaluationBoundaryPartial,
                    "rollback open edge has no end vertices or end points and is omitted; exporter must store its end vertex ids and points or geometry.startPoint and geometry.endPoint");
                continue;
            }
            add(
                &mut topology.curves,
                json!({"id":curve_id,"geometry":geometry}),
            )?;
            let mut record = json!({"id":edge_id,"carrier":{"curve":curve_id}});
            if !ends.is_null() {
                record["ends"] = ends;
            }
            name(
                EntityRef::Edge(EdgeId::mint(edge_id.as_str()).map_err(|e| e.to_string())?),
                edge_native,
            )?;
            add(&mut topology.edges, record)?;
            edges.insert(edge_id.clone());
            members.push(json!({"kind":"wire_edge","id":edge_id}));
        }
        let used: BTreeSet<_> = topology.edges[first_edge..]
            .iter()
            .filter_map(|edge| edge.ends.as_ref())
            .flat_map(|ends| [ends.start.as_str(), ends.end.as_str()])
            .map(str::to_owned)
            .collect();
        for vertex in optional_rows(body, "vertices")? {
            let native = text(vertex, "id")?;
            let vertex_id = id("vertex", native);
            if !used.contains(&vertex_id) {
                members.push(json!({"kind":"free_vertex","id":vertex_id}));
                if body.get("type").and_then(Value::as_str) != Some("POINT") {
                    report.push_coded(
                        native,
                        OnshapeLossCode::EvaluationVertexUnowned,
                        "rollback vertex has no retained edge and is not in a point body; it is kept as a free vertex",
                    );
                }
            }
            let position = vector(
                vertex
                    .get("point")
                    .ok_or("rollback vertex point is missing")?,
                1000.0,
            )?;
            add(
                &mut topology.points,
                json!({"id":id("point", native),"position":xyz(position)}),
            )?;
            add(
                &mut topology.vertices,
                json!({"id":vertex_id,"point":id("point", native)}),
            )?;
            name(
                EntityRef::Vertex(VertexId::mint(vertex_id.as_str()).map_err(|e| e.to_string())?),
                native,
            )?;
        }
        add(
            &mut topology.shells,
            json!({"id":shell,"region":region,"members":members,"unstated":"members"}),
        )?;
        for face in optional_rows(body, "faces")? {
            let face_native = text(face, "id")?;
            let face_id = id("face", face_native);
            name(
                EntityRef::Face(FaceId::mint(face_id.as_str()).map_err(|e| e.to_string())?),
                face_native,
            )?;
            let surface_id = id("surface", text(face, "id")?);
            let surface = face.get("surface").unwrap_or(&Value::Null);
            add(
                &mut topology.surfaces,
                json!({"id":surface_id,"geometry":retained_carrier(surface, face_native, true, report, assumed)}),
            )?;
            let loops = boundaries::face_loops(face, &mut topology, &edges, report, assumed)?;
            add(
                &mut topology.faces,
                json!({"id":face_id,"shell":shell,"surface":surface_id,
                "sense":sense(face, assumed),
                "loops":loops}),
            )?;
        }
    }
    boundaries::radial_rings(&mut topology);
    topology.finalize();
    Ok((
        HeldState {
            names,
            ..HeldState::new(topology)
        },
        owners,
    ))
}

type Ends = ([f64; 3], [f64; 3]);

fn stated_ends(edge: &Value) -> Result<Option<Ends>, String> {
    let Some(geometry) = edge.get("geometry") else {
        return Ok(None);
    };
    match (geometry.get("startPoint"), geometry.get("endPoint")) {
        (Some(start), Some(end)) => Ok(Some((vector(start, 1000.0)?, vector(end, 1000.0)?))),
        _ => Ok(None),
    }
}

fn add<T: serde::de::DeserializeOwned>(arena: &mut Vec<T>, value: Value) -> Result<(), String> {
    arena.push(json::from_value(value).map_err(|e| e.to_string())?);
    Ok(())
}

fn validated_carrier<T: serde::de::DeserializeOwned + serde::Serialize>(
    value: &Value,
    missing: &str,
) -> Result<Value, String> {
    let validated: T =
        json::from_value(json!({"kind":"solved","value":value})).map_err(|e| e.to_string())?;
    json::to_value(validated)
        .map_err(|e| e.to_string())?
        .get("value")
        .cloned()
        .ok_or_else(|| missing.to_owned())
}

fn carrier(
    row: &Value,
    surface: bool,
    assumed: &mut BTreeSet<OnshapeLossCode>,
) -> Result<Value, String> {
    let point = |key| {
        vector(
            row.get(key).ok_or_else(|| {
                format!("rollback carrier point {key} is missing; the exporter must store {key}")
            })?,
            1000.0,
        )
    };
    let direction = |key| {
        let [x, y, z] = vector(
            row.get(key).ok_or_else(|| {
                format!(
                    "rollback carrier direction {key} is missing; the exporter must store {key}"
                )
            })?,
            1.0,
        )?;
        UnitVector3::normalized(Vector3::new(x, y, z))
            .ok_or_else(|| "geometry has no finite direction".to_owned())
    };
    let along = |direction: UnitVector3| xyz((*direction.as_raw()).into());
    let reference = |axis: UnitVector3| along(ReferenceRule::ONSHAPE_EVALUATION.direction(axis));
    let kind = text(row, "type")?;
    match (surface, kind) {
        (true, "PLANE" | "CYLINDER") | (false, "CIRCLE") => {
            assumed.insert(OnshapeLossCode::EvaluationReferenceDirectionAssumed);
        }
        _ => {}
    }
    if surface && kind == "CYLINDER" {
        assumed.insert(OnshapeLossCode::EvaluationCylinderAxisAssumed);
    }
    let geometry = match (surface, kind) {
        (true, "PLANE") => {
            let normal = direction("normal")?;
            json!({"kind":"plane","origin":xyz(point("origin")?),"normal":along(normal),"u_axis":reference(normal)})
        }
        (true, "CYLINDER") => {
            let (origin, axis) = super::cylinder_axis_frame(row)?;
            let axis = UnitVector3::normalized(Vector3::from(axis))
                .ok_or_else(|| "geometry has no finite direction".to_owned())?;
            let cylinder = json!({"kind":"cylinder","origin":xyz(origin),"axis":along(axis),"ref_direction":reference(axis),"radius":crate::reader::number(row,"radius")?*1000.0});
            validated_carrier::<cadmpeg_ir::geometry::SurfaceGeometry>(
                &cylinder,
                "validated cylinder has no solved carrier",
            )?
        }
        (false, "LINE") => {
            json!({"kind":"line","origin":xyz(point("origin")?),"direction":along(direction("direction")?)})
        }
        (false, "CIRCLE") => {
            let axis = if row.get("normal").is_some() {
                direction("normal")?
            } else {
                direction("direction")?
            };
            let circle = json!({"kind":"circle","center":xyz(point("origin")?),"axis":along(axis),"ref_direction":reference(axis),"radius":crate::reader::number(row,"radius")?*1000.0});
            validated_carrier::<cadmpeg_ir::geometry::CurveGeometry>(
                &circle,
                "validated circle has no solved carrier",
            )?
        }
        (false, "ELLIPSE") => {
            let ellipse = json!({"kind":"ellipse","center":xyz(point("origin")?),
                "axis":along(direction("normal")?),
                "major_direction":along(direction("majorAxis")?),
                "major_radius":crate::reader::number(row,"majorRadius")?*1000.0,
                "minor_radius":crate::reader::number(row,"minorRadius")?*1000.0});
            validated_carrier::<cadmpeg_ir::geometry::CurveGeometry>(
                &ellipse,
                "validated ellipse has no solved carrier",
            )?
        }
        _ => {
            return Err(format!(
                "rollback carrier type {kind} is not supported; the exporter must store a supported analytic carrier or a complete spline definition"
            ));
        }
    };
    Ok(json!({"kind":"solved","value":geometry}))
}

fn retained_carrier(
    row: &Value,
    native: &str,
    surface: bool,
    report: &mut crate::reader::Report,
    assumed: &mut BTreeSet<OnshapeLossCode>,
) -> Value {
    let mut found = BTreeSet::new();
    let result = carrier(row, surface, &mut found);
    if result.is_ok() {
        assumed.append(&mut found);
    }
    result.unwrap_or_else(|reason| {
        report.push_coded(native, OnshapeLossCode::EvaluationUnresolved, reason);
        json!({"kind":"solved","value":{"kind":"unknown"}})
    })
}

fn sense(face: &Value, assumed: &mut BTreeSet<OnshapeLossCode>) -> &'static str {
    assumed.insert(OnshapeLossCode::EvaluationFaceSenseAssumed);
    if face.get("orientation").and_then(Value::as_bool) == Some(false) {
        "reversed"
    } else {
        "forward"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ellipse_carrier_keeps_the_stored_frame_and_radii() {
        let row = json!({"type":"ELLIPSE",
            "origin":{"x":0.003,"y":0.0,"z":0.0},
            "normal":{"x":0.0,"y":0.0,"z":1.0},
            "majorAxis":{"x":1.0,"y":0.0,"z":0.0},
            "majorRadius":0.004,"minorRadius":0.002});
        let mut assumed = BTreeSet::new();
        let result = carrier(&row, false, &mut assumed).unwrap();
        let validated: cadmpeg_ir::geometry::CurveGeometry =
            json::from_value(result.clone()).unwrap();
        assert_eq!(json::to_value(validated).unwrap(), result);
        assert_eq!(result["value"]["center"]["x"], 3.0);
        assert_eq!(result["value"]["major_radius"], 4.0);
        assert_eq!(result["value"]["minor_radius"], 2.0);
        assert_eq!(result["value"]["major_direction"]["x"], 1.0);
        assert!(assumed.is_empty());
        let mut invalid = row;
        invalid["minorRadius"] = json!(-0.002);
        assert!(carrier(&invalid, false, &mut assumed).is_err());
    }

    #[test]
    fn bad_circle_or_cylinder_radius_degrades_only_its_carrier() {
        let response = json!({
            "bodies": [{
                "id": "b",
                "type": "SOLID",
                "vertices": [{"id": "v0", "point": [0.0, 0.0, 0.0]}],
                "edges": [
                    {
                        "id": "bad_circle",
                        "vertices": ["v0"],
                        "curve": {"type": "CIRCLE", "origin": [0.0, 0.0, 0.0], "normal": [0.0, 0.0, 1.0], "radius": 0.0}
                    }
                ],
                "faces": [
                    {
                        "id": "plane_ok",
                        "orientation": true,
                        "surface": {"type": "PLANE", "origin": [0.0, 0.0, 0.0], "normal": [0.0, 0.0, 1.0]},
                        "loops": []
                    },
                    {
                        "id": "bad_cyl",
                        "orientation": true,
                        "surface": {"type": "CYLINDER", "origin": [0.0, 0.0, 0.0], "axis": [0.0, 0.0, 1.0], "radius": -0.001},
                        "loops": []
                    }
                ]
            }]
        });
        let scope = ProductDefinitionId::mint("onshape:model:product#studio").unwrap();
        let mut report = crate::reader::Report::default();
        let mut assumed = BTreeSet::new();
        let (state, _) = records(&response, &scope, &mut report, &mut assumed).unwrap();
        assert_eq!(state.records.faces.len(), 2);
        assert_eq!(state.records.edges.len(), 1);
    }

    #[test]
    fn resolve_feature_picks_resolves_revolve_span_limits() {
        use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation};
        use cadmpeg_ir::design::ids::FeatureId;
        use cadmpeg_ir::design::ops::shared::{Limit, Span};
        use cadmpeg_ir::design::ops::swept::Revolve;
        use cadmpeg_ir::design::options::SolidOutput;
        use cadmpeg_ir::design::selection::{Anchor, PickTarget, Picked, Selection};
        use cadmpeg_ir::ids::FaceId;

        let codec = cadmpeg_ir::codec_id!(crate::dialect::registry_ids::FORMAT);
        let face_id = FaceId::mint("onshape:model:face#stop").unwrap();
        let face_ref = EntityRef::Face(face_id.clone());
        let native = NonBlankString::new("stop").unwrap();
        let names = NameIndex::from_names(&BTreeMap::from([(
            face_ref.clone(),
            NameEntry {
                native: Some(NativeName::text(codec.clone(), native.clone())),
                ..NameEntry::new()
            },
        )]));
        let mut target_pick = Picked::new(PickTarget::Native { within: None });
        target_pick.native = Some(NativeName::text(codec, native));
        let mut feature = Feature::new(
            FeatureId::mint("onshape:model:feature#rev").unwrap(),
            FeatureDefinition::new(FeatureOperation::Revolve(Box::new(Revolve {
                span: Some(Span::between(
                    Limit::AtOrigin,
                    Limit::ToGeometry {
                        target: Selection::named(Anchor::Input, vec![target_pick]).unwrap(),
                        offset: None,
                        extend: None,
                        far: None,
                    },
                )),
                ..Revolve::new(
                    Selection::new(Anchor::Input, cadmpeg_ir::design::selection::Picks::Unread),
                    SolidOutput::new(),
                )
            }))),
        );
        resolve_feature_picks(&mut feature, &names).unwrap();
        let FeatureOperation::Revolve(revolve) = &feature.definition.operation else {
            panic!("expected revolve");
        };
        let Some(Span::Between { end, .. }) = &revolve.span else {
            panic!("expected span");
        };
        let Limit::ToGeometry { target, .. } = end.as_ref() else {
            panic!("expected to_geometry");
        };
        let cadmpeg_ir::design::selection::Picks::Named(members) = &target.picks else {
            panic!("expected named picks");
        };
        assert_eq!(
            members.as_slice()[0].resolved.as_deref(),
            Some(&[face_ref][..])
        );
    }

    #[test]
    fn resolve_feature_picks_resolves_the_edges_a_fillet_keeps() {
        use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation};
        use cadmpeg_ir::design::ids::FeatureId;
        use cadmpeg_ir::design::ops::dressup::{Fillet, FilletSet, RoundSide};
        use cadmpeg_ir::design::selection::{Anchor, PickTarget, Picked, Picks, Selection};
        use cadmpeg_ir::ids::EdgeId;

        let codec = cadmpeg_ir::codec_id!(crate::dialect::registry_ids::FORMAT);
        let edge = EntityRef::Edge(EdgeId::mint("onshape:model:edge#kept").unwrap());
        let native = NonBlankString::new("kept").unwrap();
        let names = NameIndex::from_names(&BTreeMap::from([(
            edge.clone(),
            NameEntry {
                native: Some(NativeName::text(codec.clone(), native.clone())),
                ..NameEntry::new()
            },
        )]));
        let mut pick = Picked::new(PickTarget::Native { within: None });
        pick.native = Some(NativeName::text(codec, native));
        let mut fillet = Fillet::single_set(FilletSet::FullRound {
            first: RoundSide::Automatic {},
            center: Selection::new(Anchor::Input, Picks::Unread),
            second: RoundSide::Automatic {},
        });
        fillet.controls.keep = Some(Selection::named(Anchor::Input, vec![pick]).unwrap());
        let mut feature = Feature::new(
            FeatureId::mint("onshape:model:feature#fillet").unwrap(),
            FeatureDefinition::new(FeatureOperation::Fillet(Box::new(fillet))),
        );
        resolve_feature_picks(&mut feature, &names).unwrap();
        let FeatureOperation::Fillet(fillet) = &feature.definition.operation else {
            panic!("expected fillet");
        };
        let Some(Picks::Named(members)) = fillet.controls.keep.as_ref().map(|keep| &keep.picks)
        else {
            panic!("expected named picks");
        };
        assert_eq!(members.as_slice()[0].resolved.as_deref(), Some(&[edge][..]));
    }
}
