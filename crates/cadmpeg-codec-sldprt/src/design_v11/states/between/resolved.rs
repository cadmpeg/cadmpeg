// SPDX-License-Identifier: Apache-2.0
//! The records of a stored state that the picks of the next feature resolve
//! to (§5.8), joined by the `FACE_ID_2001` lists the picks store.

use std::cell::OnceCell;
use std::collections::{HashMap, HashSet};

use cadmpeg_ir::annotations::FieldName;
use cadmpeg_ir::design::construction::{Construction, ConstructionKind, InputReference};
use cadmpeg_ir::design::evaluation::HeldState;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::NativeNameValue;
use cadmpeg_ir::design::ops::body::{SplitMode, SplitTool};
use cadmpeg_ir::design::ops::dressup::{FilletSet, RoundSide};
use cadmpeg_ir::design::ops::shared::{Limit, PatternLayout, Span};
use cadmpeg_ir::design::ops::sheet_metal::SheetMetalKind;
use cadmpeg_ir::design::ops::surface::PatchBounds;
use cadmpeg_ir::design::refs::EntityRef;
use cadmpeg_ir::design::selection::{MemberOrder, Members, Picked, Picks, Selection};
use cadmpeg_ir::ids::{EdgeId, FaceId, VertexId};
use cadmpeg_ir::topology::EdgeEnds;

use crate::resolved_features::hops::face_lists;

/// The faces and edges of a state, by the lists of its faces.
struct Records<'a> {
    faces: HashMap<&'a [i64], Vec<&'a FaceId>>,
    /// The edges of each face.
    edges: HashMap<&'a FaceId, Vec<&'a EdgeId>>,
    /// The face of each coedge of an edge.
    beside: HashMap<&'a EdgeId, Vec<&'a FaceId>>,
    ends: HashMap<&'a EdgeId, &'a EdgeEnds>,
    /// The faces of the edges that end at a vertex.
    around: HashMap<&'a VertexId, HashSet<&'a FaceId>>,
}

impl<'a> Records<'a> {
    fn new(state: &'a HeldState) -> Self {
        let mut faces = HashMap::<_, Vec<_>>::new();
        for (entity, entry) in &state.names {
            let (EntityRef::Face(face), Some(native)) = (entity, &entry.native) else {
                continue;
            };
            if let NativeNameValue::Integers(list) = &native.value {
                faces.entry(list.as_slice()).or_default().push(face);
            }
        }
        let loops = state
            .records
            .loops
            .iter()
            .map(|record| (&record.id, &record.face))
            .collect::<HashMap<_, _>>();
        let ends = state
            .records
            .edges
            .iter()
            .filter_map(|edge| Some((&edge.id, edge.ends.as_ref()?)))
            .collect::<HashMap<_, _>>();
        let mut edges = HashMap::<_, Vec<_>>::new();
        let mut beside = HashMap::<_, Vec<_>>::new();
        let mut around = HashMap::<_, HashSet<_>>::new();
        for coedge in &state.records.coedges {
            let Some(&face) = loops.get(&coedge.owner_loop) else {
                continue;
            };
            edges.entry(face).or_default().push(&coedge.edge);
            beside.entry(&coedge.edge).or_default().push(face);
            for vertex in ends
                .get(&coedge.edge)
                .into_iter()
                .flat_map(|ends| [&ends.start, &ends.end])
            {
                around.entry(vertex).or_default().insert(face);
            }
        }
        Self {
            faces,
            edges,
            beside,
            ends,
            around,
        }
    }

    /// The one face or edge that `lists` name: a face by its list, an edge by
    /// the lists of the two faces beside it and, where several edges lie
    /// between them, of the two at its ends.
    fn entity(&self, lists: &[&[i64]]) -> Option<EntityRef> {
        match lists {
            [list] => one(self.faces(list).iter().copied())
                .cloned()
                .map(EntityRef::Face),
            [first, second, ends @ ..] => {
                let mut edges = self.between(self.faces(first), self.faces(second));
                if let (2.., [start, end]) = (edges.len(), ends) {
                    let (start, end) = (self.faces(start), self.faces(end));
                    edges.retain(|edge| self.ends_at(edge, start, end));
                }
                one(edges.into_iter()).cloned().map(EntityRef::Edge)
            }
            [] => None,
        }
    }

    fn faces(&self, list: &[i64]) -> &[&'a FaceId] {
        self.faces.get(list).map_or(&[], Vec::as_slice)
    }

    /// The edges between a face of `first` and a face of `second`.
    fn between(&self, first: &[&FaceId], second: &[&FaceId]) -> HashSet<&'a EdgeId> {
        let lies = |edge: &&EdgeId| {
            self.beside.get(edge).is_some_and(|faces| {
                let &[one, other] = faces.as_slice() else {
                    return false;
                };
                first.contains(&one) && second.contains(&other)
                    || first.contains(&other) && second.contains(&one)
            })
        };
        first
            .iter()
            .filter_map(|face| self.edges.get(face))
            .flatten()
            .copied()
            .filter(lies)
            .collect()
    }

    /// Whether `edge` ends at a face of `first` and at a face of `second`.
    fn ends_at(&self, edge: &EdgeId, first: &[&FaceId], second: &[&FaceId]) -> bool {
        let meets = |vertex: &VertexId, faces: &[&FaceId]| {
            self.around
                .get(vertex)
                .is_some_and(|around| faces.iter().any(|face| around.contains(face)))
        };
        self.ends.get(edge).is_some_and(|ends| {
            let (start, end) = (&ends.start, &ends.end);
            meets(start, first) && meets(end, second) || meets(start, second) && meets(end, first)
        })
    }
}

fn one<T>(mut items: impl Iterator<Item = T>) -> Option<T> {
    items.next().filter(|_| items.next().is_none())
}

/// `operation` with the records of `state`, the state it reads, that its picks
/// resolve to, and the paths of the `resolved` fields that are derived. `None`
/// where no pick resolves.
pub(super) fn resolved(
    operation: &FeatureOperation,
    state: &HeldState,
) -> Option<(FeatureOperation, Vec<FieldName>)> {
    let mut operation = operation.clone();
    let mut resolve = Resolve {
        state,
        records: OnceCell::new(),
        stated: false,
        derived: Vec::new(),
    };
    resolve.operation(&mut operation);
    resolve.stated.then_some((operation, resolve.derived))
}

struct Resolve<'a> {
    state: &'a HeldState,
    records: OnceCell<Records<'a>>,
    stated: bool,
    derived: Vec<FieldName>,
}

impl Resolve<'_> {
    fn entity(&self, pick: &Picked) -> Option<EntityRef> {
        let NativeNameValue::Integers(values) = &pick.native.as_ref()?.value else {
            return None;
        };
        let lists = face_lists(values)?;
        self.records
            .get_or_init(|| Records::new(self.state))
            .entity(&lists)
    }

    /// Resolve the picks of `selection`, the field `at` of the operation.
    fn picks<O: MemberOrder>(&mut self, at: &str, selection: &mut Selection<O>) {
        let Picks::Named(members) = &mut selection.picks else {
            return;
        };
        let mut picks = members.as_slice().to_vec();
        let mut derived = Vec::new();
        for (index, pick) in picks.iter_mut().enumerate() {
            let Some(entity) = self.entity(pick) else {
                continue;
            };
            if matches!(entity, EntityRef::Edge(_)) {
                let path = format!("definition.operation.value.{at}.picks.value.{index}.resolved");
                derived.extend(FieldName::try_from(path));
            }
            pick.resolved = Some(vec![entity]);
            self.stated = true;
        }
        if let Ok(picks) = Members::new(picks) {
            *members = picks;
            self.derived.append(&mut derived);
        }
    }

    fn construction<K: ConstructionKind>(&mut self, at: &str, construction: &mut Construction<K>) {
        for (index, input) in construction.inputs.iter_mut().enumerate() {
            if let Some(InputReference::Picks(picks)) = &mut input.reference {
                self.picks(&format!("{at}.inputs.{index}.reference.value"), picks);
            }
        }
    }

    /// The operands of an operation that the codec states as stored faces or
    /// edges.
    fn operation(&mut self, operation: &mut FeatureOperation) {
        match operation {
            FeatureOperation::Extrude(extrude) => {
                if let Some(Span::Between { start, end }) = &mut extrude.span {
                    for (name, limit) in [("start", start), ("end", end)] {
                        if let Limit::ToGeometry { target, .. } = &mut **limit {
                            self.picks(&format!("span.{name}.value.target"), target);
                        }
                    }
                }
            }
            FeatureOperation::Fillet(fillet) => {
                for (index, set) in fillet.sets.iter_mut().enumerate() {
                    match set {
                        FilletSet::Edges { edges, .. } => {
                            self.picks(&format!("sets.{index}.edges"), edges);
                        }
                        FilletSet::FullRound {
                            first,
                            center,
                            second,
                        } => {
                            self.picks(&format!("sets.{index}.center"), center);
                            for (name, side) in [("first", first), ("second", second)] {
                                if let RoundSide::Faces(faces) = side {
                                    self.picks(&format!("sets.{index}.{name}"), faces);
                                }
                            }
                        }
                        FilletSet::Faces { .. } => {}
                    }
                }
            }
            FeatureOperation::Chamfer(chamfer) => {
                for (index, set) in chamfer.sets.iter_mut().enumerate() {
                    self.picks(&format!("sets.{index}.edges"), &mut set.edges);
                }
            }
            FeatureOperation::Shell(shell) => self.picks("removed", &mut shell.removed),
            FeatureOperation::Draft(draft) => {
                for (index, set) in draft.sets.iter_mut().enumerate() {
                    if let Some(faces) = &mut set.faces {
                        self.picks(&format!("sets.{index}.faces"), faces);
                    }
                }
                if let Some(neutral) = &mut draft.neutral {
                    self.construction("neutral", neutral);
                }
                if let Some(parting) = &mut draft.parting {
                    self.picks("parting", parting);
                }
            }
            FeatureOperation::Dome(dome) => self.picks("faces", &mut dome.faces),
            FeatureOperation::Emboss(emboss) => {
                if let Some(face) = &mut emboss.face {
                    self.picks("face", face);
                }
            }
            FeatureOperation::SheetMetal(sheet) => {
                if let SheetMetalKind::Convert(convert) = &mut sheet.kind {
                    self.picks("kind.value.fixed", &mut convert.fixed);
                }
            }
            FeatureOperation::Thread(thread) => self.picks("face", &mut thread.face),
            FeatureOperation::Thicken(thicken) => self.picks("faces", &mut thicken.faces),
            FeatureOperation::Offset(offset) => {
                for (index, set) in offset.sets.iter_mut().enumerate() {
                    self.picks(&format!("sets.{index}.faces"), &mut set.faces);
                }
            }
            FeatureOperation::Knit(knit) => self.picks("elements", &mut knit.elements),
            FeatureOperation::Patch(patch) => {
                if let PatchBounds::Loops { outer, .. } = &mut patch.bounds {
                    for (index, edge) in outer.iter_mut().enumerate() {
                        self.picks(&format!("bounds.outer.{index}.curve"), &mut edge.curve);
                    }
                }
            }
            FeatureOperation::Split(split) => {
                if let SplitMode::ByTools { targets, tools, .. } = &mut split.mode {
                    if let Some(targets) = targets {
                        self.picks("mode.targets", targets);
                    }
                    if let SplitTool::Geometry { tools, .. } = tools {
                        self.picks("mode.tools.tools", tools);
                    }
                }
            }
            FeatureOperation::DeleteFaces(delete) => self.picks("faces", &mut delete.faces),
            FeatureOperation::MoveFaces(moved) => self.picks("faces", &mut moved.faces),
            FeatureOperation::Pattern(pattern) => {
                if let PatternLayout::Mirror(mirror) = &mut pattern.layout {
                    self.construction("layout.value.plane", &mut mirror.plane);
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests;
