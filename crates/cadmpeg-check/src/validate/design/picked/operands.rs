// SPDX-License-Identifier: Apache-2.0
//! The rules of §6.5 and §6.6 that read what an operation's operands
//! resolve to in a stored state: a split's piece picks lie in its targets or
//! elements, a constrained mate's first connector picks a moved body, a
//! knit's federation seeds are its elements, and a break corner's edges are
//! no shorter than the sheet is thick.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::ops::body::{Kept, SplitMode, TransformBodies, TransformStep};
use cadmpeg_ir::design::ops::shared::{JointConnector, JointKind};
use cadmpeg_ir::design::ops::surface::Knit;
use cadmpeg_ir::design::selection::{
    Anchor, MemberOrder, OrderedSelection, Picked, Picks, Selection, SetSelection,
};
use cadmpeg_ir::queries::design::MemberKey;

use super::super::constructions::input_selections;
use super::super::matching::StateTopology;
use super::super::sheets;
use super::apart::straight_length;
use super::{
    all_from, all_resolvable_picks, entities_from, has_resolvable_picks, is_resolvable_pick,
    push_ids, resolve_pick_ids, resolve_selection_ids, resolved_from, Entity, Probe,
};

struct Operands<'a> {
    bodies: BTreeSet<&'a str>,
    faces: BTreeSet<&'a str>,
}

impl<'a> Operands<'a> {
    fn of_groups(topology: &StateTopology<'a>, groups: &[Option<Vec<&'a str>>]) -> Option<Self> {
        let mut operands = Self {
            bodies: BTreeSet::new(),
            faces: BTreeSet::new(),
        };
        for entity in all_from(topology, groups)? {
            match entity {
                Entity::Body(body) => operands.bodies.insert(body),
                Entity::Face(face) => operands.faces.insert(face),
                Entity::Edge(_) | Entity::Vertex(_) | Entity::Other => return None,
            };
        }
        Some(operands)
    }

    fn holds_face(&self, topology: &StateTopology<'a>, face: &str) -> bool {
        self.faces.contains(face)
            || topology
                .face_body(face)
                .is_some_and(|body| self.bodies.contains(body.id.as_str()))
    }

    fn outside(&self, topology: &StateTopology<'a>, entity: Entity<'a>) -> Option<&'a str> {
        match entity {
            Entity::Face(face) => (topology.face_body(face).is_some()
                && !self.holds_face(topology, face))
            .then_some(face),
            Entity::Body(body) => {
                let holds = self.bodies.contains(body)
                    || self.faces.iter().any(|face| {
                        topology
                            .face_body(face)
                            .is_some_and(|owner| owner.id.as_str() == body)
                    });
                (!holds).then_some(body)
            }
            Entity::Edge(edge) => {
                let faces = topology.edge_faces.get(edge)?;
                let apart = faces.iter().all(|face| {
                    topology.face_body(face).is_some() && !self.holds_face(topology, face)
                });
                (!faces.is_empty() && apart).then_some(edge)
            }
            Entity::Vertex(_) | Entity::Other => None,
        }
    }
}

fn holding_bodies<'a>(
    topology: &StateTopology<'a>,
    entity: Entity<'a>,
) -> Option<BTreeSet<&'a str>> {
    let bodies: BTreeSet<&'a str> = match entity {
        Entity::Body(body) => BTreeSet::from([body]),
        Entity::Face(face) => BTreeSet::from([topology.face_body(face)?.id.as_str()]),
        Entity::Edge(edge) => topology.edge_bodies(edge),
        Entity::Vertex(vertex) => topology.vertex_bodies(vertex),
        Entity::Other => return None,
    };
    (!bodies.is_empty()).then_some(bodies)
}

fn connector_selections(connector: &JointConnector) -> Vec<&OrderedSelection> {
    match connector {
        JointConnector::Frame(frame) => input_selections(&frame.inputs),
        JointConnector::Plane(plane) => input_selections(&plane.inputs),
        JointConnector::Axis(axis) => input_selections(&axis.inputs),
        JointConnector::Direction(direction) => input_selections(&direction.inputs),
        JointConnector::Point(point) => input_selections(&point.inputs),
        JointConnector::Entity(selection) => vec![selection],
    }
}

fn seeds<O: MemberOrder>(selection: &Selection<O>) -> Vec<&Picked> {
    match &selection.picks {
        Picks::Named(members) => members.as_slice().iter().collect(),
        Picks::Rule { terms, .. } => terms
            .iter()
            .flat_map(|term| term.seeds.as_slice())
            .collect(),
        Picks::Unread => Vec::new(),
    }
}

impl<'a> Probe<'_, 'a> {
    /// A split's piece picks target entities of its targets or elements
    /// (§6.5).
    pub(super) fn split_pieces(&mut self, mode: &'a SplitMode) {
        match mode {
            SplitMode::ByTools {
                targets: Some(targets),
                kept: Some(Kept::Pieces { keep, remove }),
                ..
            } => self.pieces(targets, [keep, remove]),
            SplitMode::Mutual {
                elements,
                kept: Some(Kept::Pieces { keep, remove }),
            } => self.pieces(elements, [keep, remove]),
            SplitMode::ByTools { .. } | SplitMode::Mutual { .. } => {}
        }
    }

    fn pieces<O: MemberOrder>(
        &mut self,
        operands: &'a Selection<O>,
        lists: [&'a Option<Box<SetSelection>>; 2],
    ) {
        if !all_resolvable_picks(operands) {
            return;
        }
        let mut outside = BTreeSet::new();
        for list in lists.into_iter().flatten() {
            if list.at != operands.at || !has_resolvable_picks(list) {
                continue;
            }
            for state in self.states(&operands.at) {
                let op_groups = resolve_selection_ids(&state.matcher, operands);
                if op_groups.iter().any(Option::is_none) {
                    continue;
                }
                let list_groups = resolve_selection_ids(&state.matcher, list);
                let mut seeds = Vec::new();
                push_ids(&op_groups, &mut seeds);
                push_ids(&list_groups, &mut seeds);
                let Some(topology) = self.topology_for(&state, &seeds, false) else {
                    continue;
                };
                let Some(found) = Operands::of_groups(&topology, &op_groups) else {
                    continue;
                };
                for entity in resolved_from(&topology, &list_groups) {
                    outside.extend(found.outside(&topology, entity));
                }
            }
        }
        for entity in outside {
            self.error(cadmpeg_ir::rule!(
                "design.piece-pick-outside-split-operands",
                "a Kept::Pieces piece pick resolves to {entity}, which is no entity of the split's targets or elements"
            ));
        }
    }

    /// A `Constrained` mate's first connector picks a moved body (§6.5).
    pub(super) fn mates(&mut self, transform: &'a TransformBodies) {
        let mut apart = BTreeSet::new();
        let moved_at = &transform.bodies.at;
        for (step_at, step) in transform.transformation.steps.iter().enumerate() {
            let TransformStep::Constrained { mates } = step else {
                continue;
            };
            for (mate_at, mate) in mates.iter().enumerate() {
                if !matches!(
                    mate.kind,
                    JointKind::Coincident { .. }
                        | JointKind::Parallel
                        | JointKind::Perpendicular
                        | JointKind::Tangent { .. }
                        | JointKind::Concentric { .. }
                        | JointKind::Distance { .. }
                        | JointKind::Angle { .. }
                ) {
                    continue;
                }
                let [first, _] = &mate.connectors;
                let selections = connector_selections(first);
                if selections.is_empty()
                    || !all_resolvable_picks(&transform.bodies)
                    || selections
                        .iter()
                        .any(|s| s.at != *moved_at || !all_resolvable_picks(s))
                {
                    continue;
                }
                for state in self.states(moved_at) {
                    let moved_groups = resolve_selection_ids(&state.matcher, &transform.bodies);
                    if moved_groups.iter().any(Option::is_none) {
                        continue;
                    }
                    let mut seeds = Vec::new();
                    push_ids(&moved_groups, &mut seeds);
                    let mut sel_groups = Vec::with_capacity(selections.len());
                    let mut complete = true;
                    for selection in &selections {
                        let groups = resolve_selection_ids(&state.matcher, selection);
                        if groups.iter().any(Option::is_none) {
                            complete = false;
                            break;
                        }
                        push_ids(&groups, &mut seeds);
                        sel_groups.push(groups);
                    }
                    if !complete {
                        continue;
                    }
                    let Some(topology) = self.topology_for(&state, &seeds, false) else {
                        continue;
                    };
                    let moved: Option<BTreeSet<&str>> = all_from(&topology, &moved_groups)
                        .and_then(|found| {
                            found
                                .into_iter()
                                .map(|entity| match entity {
                                    Entity::Body(body) => Some(body),
                                    _ => None,
                                })
                                .collect()
                        });
                    let Some(moved) = moved else {
                        continue;
                    };
                    let held = sel_groups
                        .iter()
                        .try_fold(BTreeSet::new(), |mut held, groups| {
                            for entity in all_from(&topology, groups)? {
                                held.extend(holding_bodies(&topology, entity)?);
                            }
                            Some(held)
                        });
                    if held.is_some_and(|held| held.is_disjoint(&moved)) {
                        apart.insert((step_at, mate_at));
                    }
                }
            }
        }
        for (step, mate) in apart {
            self.error(cadmpeg_ir::rule!(
                "design.constrained-mate-connector-off-moved-body",
                "the first connector of mate {mate} of transformation step {step} picks no moved body"
            ));
        }
    }

    /// `Knit.federation`'s seeds pick elements of the knit's result (§6.6),
    /// read where the federation anchors with the elements: in that state
    /// the result's elements are the faces of the knit's elements.
    pub(super) fn federation(&mut self, knit: &'a Knit) {
        let Some(federation) = &knit.federation else {
            return;
        };
        if federation.at != knit.elements.at || !all_resolvable_picks(&knit.elements) {
            return;
        }
        let picked = seeds(federation);
        if !picked.iter().any(|pick| is_resolvable_pick(pick)) {
            return;
        }
        let mut outside = BTreeSet::new();
        for state in self.states(&knit.elements.at) {
            let elem_groups = resolve_selection_ids(&state.matcher, &knit.elements);
            if elem_groups.iter().any(Option::is_none) {
                continue;
            }
            let pick_groups: Vec<_> = picked
                .iter()
                .map(|pick| resolve_pick_ids(&state.matcher, pick))
                .collect();
            let mut seeds = Vec::new();
            push_ids(&elem_groups, &mut seeds);
            push_ids(&pick_groups, &mut seeds);
            let Some(topology) = self.topology_for(&state, &seeds, false) else {
                continue;
            };
            let Some(elements) = Operands::of_groups(&topology, &elem_groups) else {
                continue;
            };
            for group in &pick_groups {
                for entity in entities_from(&topology, group.as_deref())
                    .into_iter()
                    .flatten()
                {
                    outside.extend(elements.outside(&topology, entity));
                }
            }
        }
        for entity in outside {
            self.error(cadmpeg_ir::rule!(
                "design.federation-seed-outside-knit-elements",
                "a Knit.federation seed resolves to {entity}, which is no element of the knit"
            ));
        }
    }

    /// A `BreakCorner.corners` picks edges of the sheet's thickness (§6.6):
    /// a straight edge shorter than every sheet's thickness entering the
    /// feature is none.
    pub(super) fn break_corner(&mut self, corners: &'a SetSelection) {
        if corners.at != Anchor::Input || !has_resolvable_picks(corners) {
            return;
        }
        let readings = sheets::readings(self.index, MemberKey::Feature(self.feature.id.as_str()));
        let mut short = BTreeMap::new();
        for state in self.states(&corners.at) {
            let Some(thinnest) = readings
                .iter()
                .copied()
                .filter(|reading| {
                    reading.configuration == state.configuration
                        && reading.suppressed(self.index, self.feature) != Some(true)
                        && self
                            .index
                            .records
                            .definition_in(self.feature, reading.configuration, reading.arrangement)
                            .is_some_and(|definition| std::ptr::eq(definition, self.definition))
                })
                .filter_map(|reading| {
                    sheets::entering(self.index, self.feature.id.as_str(), reading)
                        .and_then(|entering| entering.thicknesses)
                        .and_then(|thicknesses| thicknesses.into_iter().reduce(f64::min))
                })
                .reduce(f64::max)
            else {
                continue;
            };
            let groups = resolve_selection_ids(&state.matcher, corners);
            let mut seeds = Vec::new();
            push_ids(&groups, &mut seeds);
            let Some(topology) = self.topology_for(&state, &seeds, false) else {
                continue;
            };
            for entity in resolved_from(&topology, &groups) {
                let Entity::Edge(edge) = entity else {
                    continue;
                };
                if let Some(length) = straight_length(&topology, edge) {
                    if length < thinnest - self.linear {
                        short.insert(edge, (length, thinnest));
                    }
                }
            }
        }
        for (edge, (length, thinnest)) in short {
            self.error(cadmpeg_ir::rule!(
                "design.break-corner-edge-shorter-than-sheet",
                "BreakCorner.corners picks edge {edge} of length {length}, shorter than the sheet's thickness {thinnest}"
            ));
        }
    }
}
