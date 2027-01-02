// SPDX-License-Identifier: Apache-2.0
//! The motion joints that the mates of a document leave between its parts.
//!
//! A mate relates a plane, a line, or a point of two components, and several
//! mates between two parts hold them together. [`solve`] gives each such pair
//! the joint that all its mates leave. Parts that nothing moves apart count as
//! one, so that a part whose mates are on two of them has one joint, too. A
//! pair that a motion joint of the document connects keeps that joint alone.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::construction::{ConstructionInput, FrameValue, InputReference, Relation};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ops::shared::{
    Alignment, Joint, JointConnector, JointKind, JointMotion, JointOffset, TangentContact,
    WidthMode,
};
use cadmpeg_ir::design::selection::{Anchor, Picks, Witness};
use cadmpeg_ir::disjoint_set::{root, union_to_least};
use cadmpeg_ir::geometry::{InlineCurve, InlineSurface};
use cadmpeg_ir::ids::OccurrenceId;
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::queries::joint_sides::{Attached, JointSides, ROTATION_TOLERANCE};
use cadmpeg_ir::queries::joint_trees::applied_motion;
use cadmpeg_ir::scalar::{Length, UnitVector3};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;

use crate::freedom::{left, Equation, Freed, Freedom};
use crate::parts::{Assembly, Part};
use crate::{joint_id, parts_of};

/// The largest sine of the angle between a direction and the one that a mate
/// holds, in a document that states its placements with six digits.
const PARALLEL: f64 = 1e-4;

/// The largest difference, in millimetres, between a distance and the one that
/// a mate holds, in a document that states its placements with six digits.
const TOUCHING: f64 = 1e-3;

/// What a mate relates, in the coordinates of the document.
#[derive(Debug, Clone, Copy)]
enum Element {
    Point(Point3),
    Line(Point3, UnitVector3),
    Plane(Point3, UnitVector3),
    Direction(UnitVector3),
}

/// What an [`Element`] stands for, in millimetres and radians.
#[derive(Debug, Clone, Copy)]
enum Face {
    /// The element itself.
    Bare,
    /// A circle, a cylinder, or a sphere of this radius about the element.
    Round(f64),
    Cone {
        apex: Point3,
        half_angle: f64,
    },
    /// A face that the source does not state.
    Unstated,
}

/// A side of a mate.
#[derive(Debug, Clone, Copy)]
struct Side {
    element: Element,
    face: Face,
}

/// What a mate holds.
#[derive(Debug, Default)]
struct Hold {
    equations: Vec<Equation>,
    /// Whether the mate also states a range, or a value that is not read.
    open: bool,
}

/// A mate between two parts; `None` is the fixed world.
struct Mate<'ir> {
    feature: &'ir FeatureId,
    parts: [Option<usize>; 2],
    equations: Vec<Equation>,
}

/// What [`solve`] adds and what it leaves out.
#[derive(Debug, Default)]
pub(crate) struct Solved {
    /// The joints of the pairs that move.
    pub(crate) joints: Vec<Feature>,
    /// Mates with geometry that is not read, or that do not hold where the
    /// document places their components.
    pub(crate) unread: Vec<FeatureId>,
    /// Mates that state a range, or a value that is not read.
    pub(crate) open: Vec<FeatureId>,
    /// The mates of pairs that move as no joint does.
    pub(crate) unnamed: Vec<FeatureId>,
    /// Components whose placement mirrors or shears them.
    pub(crate) bent: BTreeSet<OccurrenceId>,
}

/// Finds the joint between each pair of parts that mates relate. A pair that
/// cannot move is tied in `assembly`.
pub(crate) fn solve(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    assembly: &mut Assembly,
) -> Result<Solved, CodecError> {
    let sides = JointSides::new(ir);
    let of = parts_of(&assembly.parts);
    let mut solved = Solved::default();
    let stated: BTreeSet<&FeatureId> = assembly.mates.iter().collect();
    let mut mates = Vec::new();
    let mut fixed = Vec::new();
    let mut moving = Vec::new();
    for feature in &ir.design.features {
        if let Some((joint, motion)) = applied_motion(feature) {
            let joined = match motion {
                JointMotion::Rigid => &mut fixed,
                _ => &mut moving,
            };
            let pair = sides.of(feature, joint);
            joined.extend(pair.map(|pair| pair.map(|side| part(&of, side.component))));
        }
        if !stated.contains(&feature.id) {
            continue;
        }
        let FeatureOperation::Joint(joint) = &feature.definition.operation else {
            continue;
        };
        let owner = sides.owner(feature);
        let attached = joint
            .connectors
            .each_ref()
            .map(|connector| sides.attached(owner, connector.component_path()));
        // The parts report a component that is placed more than once.
        let [Some(first), Some(second)] = attached.map(|side| match side {
            Attached::World => Some(None),
            Attached::Component(component) => Some(Some(component)),
            Attached::Repeated(_) | Attached::Absent => None,
        }) else {
            continue;
        };
        let place = |connector: &JointConnector| {
            let placement = sides.coordinates(owner, connector.component_path())?;
            Side::all_of(connector, &placement)
        };
        // A connector without a component is on the definition that owns the
        // joint only where it says what it relates there.
        let lost = |connector: &JointConnector| {
            connector.component_path().is_none() && place(connector).is_none()
        };
        // Walls of two components hold the tab between them, not to one. The
        // first connector picks both, and the walls themselves say where.
        let parted = match &joint.kind {
            JointKind::Width { pair, .. } => pair
                .iter()
                .any(|wall| sides.attached(owner, wall.component_path()) != attached[0]),
            _ => false,
        };
        let [on, tab] = &joint.connectors;
        let unplaced = match &joint.kind {
            JointKind::Width { pair, .. } => pair.iter().any(lost),
            _ => lost(on),
        };
        if parted || unplaced || lost(tab) {
            solved.unread.push(feature.id.clone());
            continue;
        }
        if first == second {
            continue;
        }
        // A stated length is one of the definition that owns the joint.
        let scale = sides
            .coordinates(owner, None)
            .and_then(|placement| placement.scaled_rigid(ROTATION_TOLERANCE))
            .map_or(1.0, |(_, scale)| scale.get());
        let Some(hold) = Hold::of(ir, joint, scale, place) else {
            solved.unread.push(feature.id.clone());
            continue;
        };
        if hold.open {
            solved.open.push(feature.id.clone());
        }
        mates.push(Mate {
            feature: &feature.id,
            parts: [first, second].map(|component| part(&of, component)),
            equations: hold.equations,
        });
    }
    let world = assembly.parts.len();
    let node = |part: Option<usize>| part.unwrap_or(world);
    let mut parents: Vec<usize> = (0..=world).collect();
    for &part in &assembly.grounded {
        union_to_least(&mut parents, world, part);
    }
    for [first, second] in &assembly.tied {
        union_to_least(&mut parents, *first, *second);
    }
    for pair in fixed {
        let [first, second] = pair.map(node);
        union_to_least(&mut parents, first, second);
    }
    let mut graph = MateGraph::new(ctx, &mates, world, parents, &moving)?;
    graph.run(ctx, assembly)?;
    let (pairs, moving, mut slot_parents, min_node) = graph.finish(ctx)?;
    let jointed = pairs
        .iter()
        .filter_map(|(pair, (_, freedom))| matches!(freedom, Freedom::Joint(_)).then_some(*pair));
    let world_root = min_node[root(&mut slot_parents, world)];
    let ranks = ranks(world_root, jointed.chain(moving));
    let present: BTreeSet<&FeatureId> = ir.design.features.iter().map(|held| &held.id).collect();
    for (pair, (pair_mates, freedom)) in pairs {
        let Freedom::Joint(freed) = freedom else {
            let unnamed = pair_mates
                .iter()
                .map(|&index| &mates[index])
                .filter(|mate| !mate.equations.is_empty())
                .map(|mate| mate.feature.clone());
            solved.unnamed.extend(unnamed);
            continue;
        };
        let Some(&first_mate) = pair_mates.first() else {
            continue;
        };
        let mate = &mates[first_mate];
        let first_group = min_node[root(&mut slot_parents, node(mate.parts[0]))];
        let second_group = min_node[root(&mut slot_parents, node(mate.parts[1]))];
        let exchanged = first_group > second_group;
        // The index in the mate of the side that is the first of the joint. The
        // side nearer to the ground comes first, so that a tree of joints from
        // the ground holds each joint as it is stated.
        let first = freed
            .first
            .unwrap_or_else(|| usize::from(ranks[&pair[1]] < ranks[&pair[0]]));
        let first = usize::from((first == 1) != exchanged);
        let ends =
            [first, 1 - first].map(|side| mate.parts[side].map(|index| &assembly.parts[index]));
        match between(&freed, ends) {
            Ok(joint) if present.contains(&joint.id) => {}
            Ok(joint) => solved.joints.push(joint),
            Err(bent) => solved.bent.extend(bent),
        }
    }
    Ok(solved)
}

/// The active mate and motion-joint edge between two rigid groups.
struct PairEdge {
    /// Indices into `mates`, sorted when `sorted` is true. Empty when `moving`.
    mates: Vec<usize>,
    /// Whether `mates` is already in ascending index order.
    sorted: bool,
    /// Whether a stated motion joint connects these two groups.
    moving: bool,
    /// Whether `mates` changed and `left` must be evaluated again.
    dirty: bool,
    /// Cached result of `left`, paired with the slot that served as part 0.
    cached: Option<(usize, Freedom)>,
}

/// Incremental pair graph over rigid groups of parts.
///
/// Groups keep stable storage slots merged small-to-large by initial degree
/// weight, while `min_node` tracks the least original node in each group so
/// canonical pair ordering matches `union_to_least`.
struct MateGraph<'a, 'ir> {
    mates: &'a [Mate<'ir>],
    world: usize,
    slot_parents: Vec<usize>,
    min_node: Vec<usize>,
    weight: Vec<usize>,
    neighbors: Vec<BTreeSet<usize>>,
    edges: BTreeMap<[usize; 2], PairEdge>,
    dirty_candidates: Vec<[usize; 2]>,
}

type FinishedGraph = (
    BTreeMap<[usize; 2], (Vec<usize>, Freedom)>,
    Vec<[usize; 2]>,
    Vec<usize>,
    Vec<usize>,
);

impl<'a, 'ir> MateGraph<'a, 'ir> {
    fn new(
        ctx: &DecodeContext<'_>,
        mates: &'a [Mate<'ir>],
        world: usize,
        mut parents: Vec<usize>,
        moving: &[[Option<usize>; 2]],
    ) -> Result<Self, CodecError> {
        let mut slot_parents: Vec<usize> =
            (0..=world).map(|index| root(&mut parents, index)).collect();
        let min_node: Vec<usize> = (0..=world).collect();
        let mut neighbors: Vec<BTreeSet<usize>> = (0..=world).map(|_| BTreeSet::new()).collect();
        let mut edges: BTreeMap<[usize; 2], PairEdge> = BTreeMap::new();
        for pair in moving {
            let [first, second] = pair.map(|part| root(&mut slot_parents, part.unwrap_or(world)));
            if first == second {
                continue;
            }
            let key = ordered([first, second]);
            neighbors[first].insert(second);
            neighbors[second].insert(first);
            edges.entry(key).or_insert_with(|| PairEdge {
                mates: Vec::new(),
                sorted: true,
                moving: true,
                dirty: false,
                cached: None,
            });
        }
        let mut dirty_candidates = Vec::new();
        for (index, mate) in mates.iter().enumerate() {
            ctx.charge_entities(1, "group assembly mate")?;
            let [first, second] = mate
                .parts
                .map(|part| root(&mut slot_parents, part.unwrap_or(world)));
            if first == second {
                continue;
            }
            let key = ordered([first, second]);
            if let Some(edge) = edges.get_mut(&key) {
                if edge.moving {
                    continue;
                }
                edge.mates.push(index);
            } else {
                neighbors[first].insert(second);
                neighbors[second].insert(first);
                edges.insert(
                    key,
                    PairEdge {
                        mates: vec![index],
                        sorted: true,
                        moving: false,
                        dirty: true,
                        cached: None,
                    },
                );
                dirty_candidates.push(key);
            }
        }
        let weight: Vec<usize> = neighbors.iter().map(BTreeSet::len).collect();
        Ok(Self {
            mates,
            world,
            slot_parents,
            min_node,
            weight,
            neighbors,
            edges,
            dirty_candidates,
        })
    }

    fn run(&mut self, ctx: &DecodeContext<'_>, assembly: &mut Assembly) -> Result<(), CodecError> {
        loop {
            let mut wave: BTreeMap<[usize; 2], [usize; 2]> = BTreeMap::new();
            for [first, second] in std::mem::take(&mut self.dirty_candidates) {
                let first = root(&mut self.slot_parents, first);
                let second = root(&mut self.slot_parents, second);
                if first == second {
                    continue;
                }
                let slot_pair = ordered([first, second]);
                if self
                    .edges
                    .get(&slot_pair)
                    .is_some_and(|edge| edge.dirty && !edge.moving)
                {
                    let canonical = ordered([self.min_node[first], self.min_node[second]]);
                    wave.insert(canonical, slot_pair);
                }
            }
            if wave.is_empty() {
                break;
            }
            let mut rigid = Vec::new();
            for (canonical, slot_pair) in wave {
                let Some(edge) = self.edges.get_mut(&slot_pair) else {
                    continue;
                };
                if !edge.sorted {
                    ctx.charge_entities(u64_from_index(edge.mates.len()), "group assembly mate")?;
                    edge.mates.sort_unstable();
                    edge.sorted = true;
                }
                let first_slot = if self.min_node[slot_pair[0]] == canonical[0] {
                    slot_pair[0]
                } else {
                    slot_pair[1]
                };
                let equations = equations_of(
                    self.mates,
                    &mut self.slot_parents,
                    self.world,
                    &edge.mates,
                    first_slot,
                );
                let freedom = left(ctx, &equations)?;
                if matches!(freedom, Freedom::Rigid) {
                    if let Some(&first_mate) = edge.mates.first() {
                        rigid.push((slot_pair, self.mates[first_mate].parts));
                    }
                }
                edge.dirty = false;
                edge.cached = Some((first_slot, freedom));
            }
            if rigid.is_empty() {
                break;
            }
            for ([first, second], parts) in rigid {
                match parts {
                    [Some(first), Some(second)] => assembly.tied.push([first, second]),
                    [Some(part), None] | [None, Some(part)] => {
                        assembly.grounded.insert(part);
                    }
                    [None, None] => {}
                }
                self.merge_slots(ctx, first, second)?;
            }
        }
        Ok(())
    }

    fn merge_slots(
        &mut self,
        ctx: &DecodeContext<'_>,
        first: usize,
        second: usize,
    ) -> Result<(), CodecError> {
        let first = root(&mut self.slot_parents, first);
        let second = root(&mut self.slot_parents, second);
        if first == second {
            return Ok(());
        }
        let (small, large) = if self.weight[first] <= self.weight[second] {
            (first, second)
        } else {
            (second, first)
        };
        self.slot_parents[small] = large;
        self.min_node[large] = self.min_node[large].min(self.min_node[small]);
        if let Some(total) = self.weight[large].checked_add(self.weight[small]) {
            self.weight[large] = total;
        }
        let moved_neighbors = std::mem::take(&mut self.neighbors[small]);
        for neighbor in moved_neighbors {
            self.neighbors[neighbor].remove(&small);
            let old_key = ordered([small, neighbor]);
            let Some(mut moved_edge) = self.edges.remove(&old_key) else {
                continue;
            };
            if neighbor == large {
                continue;
            }
            let new_key = ordered([large, neighbor]);
            if let Some(target) = self.edges.get_mut(&new_key) {
                if target.moving || moved_edge.moving {
                    ctx.charge_entities(1, "group assembly mate")?;
                    target.moving = true;
                    target.mates.clear();
                    target.sorted = true;
                    target.dirty = false;
                    target.cached = None;
                } else {
                    let (shorter_len, swapped) = if target.mates.len() < moved_edge.mates.len() {
                        (target.mates.len(), true)
                    } else {
                        (moved_edge.mates.len(), false)
                    };
                    ctx.charge_entities(u64_from_index(shorter_len), "group assembly mate")?;
                    if swapped {
                        std::mem::swap(&mut target.mates, &mut moved_edge.mates);
                    }
                    target.mates.extend(moved_edge.mates);
                    target.sorted = false;
                    target.dirty = true;
                    self.dirty_candidates.push(new_key);
                }
            } else {
                ctx.charge_entities(1, "group assembly mate")?;
                self.neighbors[large].insert(neighbor);
                self.neighbors[neighbor].insert(large);
                let was_dirty = moved_edge.dirty;
                self.edges.insert(new_key, moved_edge);
                if was_dirty {
                    self.dirty_candidates.push(new_key);
                }
            }
        }
        Ok(())
    }

    fn finish(mut self, ctx: &DecodeContext<'_>) -> Result<FinishedGraph, CodecError> {
        let mut surviving: Vec<([usize; 2], [usize; 2], PairEdge)> = self
            .edges
            .into_iter()
            .map(|(slot_pair, edge)| {
                let canonical = ordered([self.min_node[slot_pair[0]], self.min_node[slot_pair[1]]]);
                (canonical, slot_pair, edge)
            })
            .collect();
        surviving.sort_unstable_by_key(|(canonical, _, _)| *canonical);
        let mut pairs: BTreeMap<[usize; 2], (Vec<usize>, Freedom)> = BTreeMap::new();
        let mut moving = Vec::new();
        for (canonical, slot_pair, mut edge) in surviving {
            if edge.moving {
                moving.push(canonical);
                continue;
            }
            if !edge.sorted {
                ctx.charge_entities(u64_from_index(edge.mates.len()), "group assembly mate")?;
                edge.mates.sort_unstable();
                edge.sorted = true;
            }
            let first_slot = if self.min_node[slot_pair[0]] == canonical[0] {
                slot_pair[0]
            } else {
                slot_pair[1]
            };
            let freedom = match edge.cached {
                Some((cached_first_slot, freedom))
                    if root(&mut self.slot_parents, cached_first_slot) == first_slot =>
                {
                    freedom
                }
                _ => {
                    ctx.charge_entities(u64_from_index(edge.mates.len()), "group assembly mate")?;
                    let equations = equations_of(
                        self.mates,
                        &mut self.slot_parents,
                        self.world,
                        &edge.mates,
                        first_slot,
                    );
                    left(ctx, &equations)?
                }
            };
            pairs.insert(canonical, (edge.mates, freedom));
        }
        Ok((pairs, moving, self.slot_parents, self.min_node))
    }
}

fn equations_of(
    mates: &[Mate<'_>],
    slot_parents: &mut [usize],
    world: usize,
    mate_indices: &[usize],
    first_slot: usize,
) -> Vec<Equation> {
    let mut equations = Vec::new();
    for &mate_index in mate_indices {
        let mate = &mates[mate_index];
        let mate_first = root(slot_parents, mate.parts[0].unwrap_or(world));
        let exchanged = mate_first != first_slot;
        for &equation in &mate.equations {
            equations.push(if exchanged {
                equation.exchanged()
            } else {
                equation
            });
        }
    }
    equations
}

fn ordered([first, second]: [usize; 2]) -> [usize; 2] {
    [first.min(second), first.max(second)]
}

/// The place of each group of `joints` in a breadth-first walk from `ground`,
/// then from the least group that it does not reach.
fn ranks(ground: usize, joints: impl Iterator<Item = [usize; 2]>) -> BTreeMap<usize, usize> {
    let mut near: BTreeMap<usize, BTreeSet<usize>> = BTreeMap::new();
    for [first, second] in joints {
        near.entry(first).or_default().insert(second);
        near.entry(second).or_default().insert(first);
    }
    let mut ranks = BTreeMap::new();
    for start in std::iter::once(ground).chain(near.keys().copied()) {
        let mut queue = VecDeque::from([start]);
        while let Some(group) = queue.pop_front() {
            if ranks.contains_key(&group) {
                continue;
            }
            ranks.insert(group, ranks.len());
            queue.extend(near.get(&group).into_iter().flatten());
        }
    }
    ranks
}

fn part(of: &BTreeMap<&OccurrenceId, usize>, component: Option<&OccurrenceId>) -> Option<usize> {
    of.get(component?).copied()
}

/// The joint `freed` between two parts, or the components of those whose
/// placement mirrors or shears them.
fn between(freed: &Freed, ends: [Option<&Part>; 2]) -> Result<Feature, Vec<OccurrenceId>> {
    let frame = freed.frame.to_transform();
    let connector = |part: Option<&Part>| {
        let Some(part) = part else {
            return Some(JointConnector::on_component(None, Anchor::Current, frame));
        };
        part.placement.scaled_rigid(ROTATION_TOLERANCE)?;
        let inside = part.placement.try_inverse_affine().ok()?;
        let inside = inside.compose(frame).ok()?;
        // A scaled component keeps unit axes.
        let inside = FrameValue::from_transform(&inside)?;
        Some(JointConnector::on_component(
            Some(part.chain.iter().cloned().collect()),
            Anchor::Current,
            inside.to_transform(),
        ))
    };
    let [Some(first), Some(second)] = ends.map(connector) else {
        let bent = ends.into_iter().flatten();
        let bent = bent.filter(|part| part.placement.scaled_rigid(ROTATION_TOLERANCE).is_none());
        return Err(bent.filter_map(|part| part.chain.last().cloned()).collect());
    };
    let joint = Joint {
        alignment: Some(Alignment::Aligned),
        ..Joint::new(
            [first, second],
            JointKind::Motion {
                motion: freed.motion.clone(),
                axes: None,
                offset: JointOffset::new(),
                limits: freed.limits.clone(),
                drives: Vec::new(),
            },
        )
    };
    Ok(Feature {
        suppressed: Some(Dimension::Literal(false)),
        ..Feature::new(
            joint_id(ends),
            FeatureDefinition::new(FeatureOperation::Joint(Box::new(joint))),
        )
    })
}

impl Side {
    /// The sides that `connector` states, whose component `placement` places:
    /// one, or that of each pick of a connector on entities.
    fn all_of(connector: &JointConnector, placement: &Transform) -> Option<Vec<Self>> {
        let (element, face) = match connector {
            JointConnector::Frame(_) => {
                let (_, frame) = connector.component_frame()?;
                let axis = UnitVector3::normalized(frame.linear_columns()[2].get())?;
                (Element::Direction(axis), Face::Bare)
            }
            JointConnector::Plane(plane) => {
                let plane = plane.resolved.as_ref()?;
                let plane = Element::Plane(plane.origin.get(), plane.normal);
                (plane, Face::Bare)
            }
            JointConnector::Axis(axis) => {
                let face = picked(&axis.inputs).map_or(Face::Unstated, Face::witnessed);
                let axis = axis.resolved.as_ref()?;
                (Element::Line(axis.origin.get(), axis.direction), face)
            }
            JointConnector::Direction(direction) => {
                let direction = *direction.resolved.as_ref()?;
                (Element::Direction(direction), Face::Bare)
            }
            JointConnector::Point(point) => {
                let centered = |input: &ConstructionInput| {
                    let role = input.role.as_ref();
                    role.is_some_and(|role| role.relation == Relation::Center)
                };
                let face = if point.inputs.iter().any(centered) {
                    picked(&point.inputs).map_or(Face::Unstated, Face::witnessed)
                } else {
                    Face::Bare
                };
                (Element::Point(point.resolved.as_ref()?.get()), face)
            }
            JointConnector::Entity(selection) => {
                let Picks::Named(picks) = &selection.picks else {
                    return None;
                };
                let picks = picks.as_slice();
                if picks
                    .windows(2)
                    .any(|pair| pair[0].context != pair[1].context)
                {
                    return None;
                }
                return picks
                    .iter()
                    .map(|pick| {
                        let witness = pick.witness.as_ref()?;
                        let element = Element::witnessed(witness)?;
                        let face = Face::witnessed(witness);
                        Self { element, face }.placed(placement)
                    })
                    .collect();
            }
        };
        Some(vec![Self { element, face }.placed(placement)?])
    }

    fn placed(self, placement: &Transform) -> Option<Self> {
        let scale = placement.scaled_rigid(ROTATION_TOLERANCE);
        let scale = scale.map(|(_, scale)| scale.get());
        let face = match (self.face, scale) {
            (Face::Bare, _) => Face::Bare,
            (Face::Round(radius), Some(scale)) => Face::Round(radius * scale),
            (Face::Cone { apex, half_angle }, Some(_)) => Face::Cone {
                apex: placement.apply_point(apex)?.get(),
                half_angle,
            },
            (_, _) => Face::Unstated,
        };
        let element = self.element.placed(placement)?;
        Some(Self { element, face })
    }

    /// The radius of the side about its element, where the source states it.
    fn radius(self) -> Option<f64> {
        match self.face {
            Face::Bare => Some(0.0),
            Face::Round(radius) => Some(radius),
            Face::Cone { .. } | Face::Unstated => None,
        }
    }

    /// Whether the two sides touch from `contact`, or from any side where the
    /// source does not state it. `None` where a side states no radius.
    fn touch(self, other: Self, contact: Option<TangentContact>) -> Option<bool> {
        let [first, second] = [self.radius()?, other.radius()?];
        let gap = gap(self.element, other.element);
        let outside = (gap - (first + second)).abs() <= TOUCHING;
        let inside = (gap - (first - second).abs()).abs() <= TOUCHING;
        Some(match contact {
            Some(TangentContact::Outside) => outside,
            Some(TangentContact::Inside) => inside,
            None => outside || inside,
        })
    }

    /// Whether the two sides are at a stated `distance`. Sources measure from
    /// a round face to its axis, to its near side, or to its far side. One that
    /// states no radius is not compared.
    fn measured(self, other: Self, distance: f64) -> Option<()> {
        let [Some(first), Some(second)] = [self.radius(), other.radius()] else {
            return Some(());
        };
        let gap = gap(self.element, other.element);
        let senses = [0.0, 1.0, -1.0];
        senses
            .iter()
            .flat_map(|one| senses.map(|two| gap + one * first + two * second))
            .any(|apart| (apart.abs() - distance.abs()).abs() <= TOUCHING)
            .then_some(())
    }
}

/// The witness of the one pick of a construction.
fn picked(inputs: &[ConstructionInput]) -> Option<&Witness> {
    let [input] = inputs else {
        return None;
    };
    let Some(InputReference::Picks(selection)) = &input.reference else {
        return None;
    };
    let Picks::Named(picks) = &selection.picks else {
        return None;
    };
    match picks.as_slice() {
        [pick] => pick.witness.as_ref(),
        _ => None,
    }
}

impl Face {
    fn witnessed(witness: &Witness) -> Self {
        match (&witness.surface, witness.curves.as_slice()) {
            (Some(InlineSurface::Plane(_)), _) | (None, [InlineCurve::Line(_)]) => Self::Bare,
            (Some(InlineSurface::Cylinder(cylinder)), _) => Self::Round(cylinder.radius().get()),
            (Some(InlineSurface::Sphere(sphere)), _) => Self::Round(sphere.radius().get().abs()),
            (None, [InlineCurve::Circle(circle)]) => Self::Round(circle.radius().get()),
            (Some(InlineSurface::Cone(cone)), _) => {
                let half_angle = cone.half_angle().get();
                let (sin, cos) = half_angle.portable_sin_cos();
                let along = -cone.radius().get() * cos / sin;
                // A cone that does not narrow has no apex.
                if !along.is_finite() {
                    return Self::Unstated;
                }
                let axis = *cone.frame().axis().as_raw();
                Self::Cone {
                    apex: cone.origin().get().translated(axis, along),
                    half_angle: half_angle.abs(),
                }
            }
            _ => Self::Unstated,
        }
    }
}

impl Element {
    /// The plane, the axis, or the center of the entity that `witness` shows.
    fn witnessed(witness: &Witness) -> Option<Self> {
        let Some(surface) = &witness.surface else {
            return match witness.curves.as_slice() {
                [InlineCurve::Line(line)] => {
                    Some(Self::Line(line.origin().get(), line.direction()))
                }
                _ => None,
            };
        };
        Some(match surface {
            InlineSurface::Plane(plane) => Self::Plane(plane.origin().get(), *plane.frame().axis()),
            InlineSurface::Cylinder(cylinder) => {
                Self::Line(cylinder.origin().get(), *cylinder.frame().axis())
            }
            InlineSurface::Cone(cone) => Self::Line(cone.origin().get(), *cone.frame().axis()),
            InlineSurface::Sphere(sphere) => Self::Point(sphere.center().get()),
            _ => return None,
        })
    }

    fn placed(self, placement: &Transform) -> Option<Self> {
        let point = |point| Some(placement.apply_point(point)?.get());
        let way = |way: UnitVector3| {
            UnitVector3::normalized(placement.apply_vector(*way.as_raw())?.get())
        };
        Some(match self {
            Self::Point(at) => Self::Point(point(at)?),
            Self::Line(at, along) => Self::Line(point(at)?, way(along)?),
            Self::Plane(at, normal) => {
                Self::Plane(point(at)?, placement.apply_unit_normal(normal)?)
            }
            Self::Direction(along) => Self::Direction(way(along)?),
        })
    }

    fn direction(self) -> Option<UnitVector3> {
        match self {
            Self::Point(_) => None,
            Self::Line(_, along) | Self::Plane(_, along) | Self::Direction(along) => Some(along),
        }
    }
}

impl Hold {
    /// What `joint` holds, with the elements that `place` gives for a
    /// connector and its lengths times `scale`. `None` where an element is not
    /// read, no equation states the relation, or it does not hold where the
    /// document places the elements.
    fn of(
        ir: &CadIr,
        joint: &Joint,
        scale: f64,
        place: impl Fn(&JointConnector) -> Option<Vec<Side>>,
    ) -> Option<Self> {
        let length = |length: &Dimension<Length>| {
            let length = ir.dimension_value(length).ok().flatten()?;
            Some(length.get() * scale)
        };
        let picked = matches!(
            joint.kind,
            JointKind::Tangent { .. } | JointKind::Concentric | JointKind::ConcentricLocked
        );
        let one = |connector: &JointConnector| {
            if matches!(connector, JointConnector::Entity(_)) && !picked {
                return None;
            }
            match place(connector)?.as_slice() {
                [only] => Some(*only),
                _ => None,
            }
        };
        let [first, second] = &joint.connectors;
        let mut hold = Self::default();
        if let JointKind::Width { pair, mode } = &joint.kind {
            hold.open = !matches!(mode, None | Some(WidthMode::Centered));
            let pair = [one(&pair[0])?.element, one(&pair[1])?.element];
            hold.between(pair, &place(second)?)?;
            return Some(hold);
        }
        let sides = [one(first)?, one(second)?];
        let [first, second] = sides.map(|side| side.element);
        match &joint.kind {
            JointKind::Coincident { offset } => {
                if let Some(offset) = offset {
                    match length(offset) {
                        Some(offset) => sides[0].measured(sides[1], offset)?,
                        None => hold.open = true,
                    }
                }
                hold.together(first, second, offset.is_none())?;
                hold.seated(sides)?;
            }
            JointKind::Concentric => hold.together(first, second, true)?,
            JointKind::ConcentricLocked => {
                hold.together(first, second, true)?;
                let axis = first.direction()?;
                hold.equations.push(Equation::Angle(axis.derived_basis()));
            }
            JointKind::Insert { offset } => {
                hold.together(first, second, true)?;
                let (Element::Line(from, normal), Element::Line(point, _)) = (first, second) else {
                    return None;
                };
                if let Some(offset) = offset {
                    let apart = point.vector_from(from).dot(*normal.as_raw());
                    match length(offset) {
                        Some(offset) if (apart - offset).abs() > TOUCHING => return None,
                        Some(_) => {}
                        None => hold.open = true,
                    }
                }
                hold.equations.push(Equation::InPlane {
                    point,
                    on: 1,
                    normal,
                });
            }
            JointKind::Distance { distance, limits } => {
                let distance = distance.as_ref().and_then(length);
                hold.open = distance.is_none() || limits.is_some();
                if let (Some(distance), false) = (distance, hold.open) {
                    sides[0].measured(sides[1], distance)?;
                }
                hold.apart(first, second)?;
            }
            JointKind::Tangent { contact } => {
                if !sides[0].touch(sides[1], *contact)? {
                    return None;
                }
                hold.apart(first, second)?;
            }
            JointKind::PointOnAxis { distance } => {
                let distance = distance.as_ref().and_then(length);
                hold.open = distance.is_none();
                if distance.is_some_and(|far| (gap(first, second) - far.abs()).abs() > TOUCHING) {
                    return None;
                }
                hold.apart(first, second)?;
            }
            JointKind::Angle { angle, limits } => {
                let ways = [first.direction()?, second.direction()?];
                let angle = angle.as_ref();
                let angle = angle.and_then(|angle| ir.dimension_value(angle).ok().flatten());
                let (Some(angle), None) = (angle, limits) else {
                    hold.open = true;
                    return Some(hold);
                };
                turned(ways, angle.get())?;
                if hold.parallel(ways).is_none() {
                    hold.equations.push(Equation::Angle(ways));
                }
            }
            JointKind::Parallel => hold.along(first, second)?,
            JointKind::Perpendicular => {
                let ways = [first.direction()?, second.direction()?];
                match (first, second) {
                    (Element::Plane(..), Element::Line(..))
                    | (Element::Line(..), Element::Plane(..)) => hold.parallel(ways)?,
                    _ => hold.square(ways)?,
                }
            }
            _ => return None,
        }
        Some(hold)
    }

    /// Holds two directions parallel, where they are.
    fn parallel(&mut self, [first, second]: [UnitVector3; 2]) -> Option<()> {
        if !are_parallel([first, second]) {
            return None;
        }
        let across = first.derived_basis();
        self.equations
            .extend(across.map(|across| Equation::Angle([across, second])));
        Some(())
    }

    /// Holds two directions perpendicular, where they are.
    fn square(&mut self, ways: [UnitVector3; 2]) -> Option<()> {
        if ways[0].as_raw().dot(*ways[1].as_raw()).abs() > PARALLEL {
            return None;
        }
        self.equations.push(Equation::Angle(ways));
        Some(())
    }

    /// Holds two elements parallel: a line runs along a plane.
    fn along(&mut self, first: Element, second: Element) -> Option<()> {
        let ways = [first.direction()?, second.direction()?];
        match (first, second) {
            (Element::Plane(..), Element::Line(..)) | (Element::Line(..), Element::Plane(..)) => {
                self.square(ways)
            }
            _ => self.parallel(ways),
        }
    }

    /// Holds two elements parallel at their distance. A distance that is not
    /// stated is free.
    fn apart(&mut self, first: Element, second: Element) -> Option<()> {
        use Element::{Direction, Line, Plane, Point};
        let equation = match (first, second) {
            (Direction(_), _) | (_, Direction(_)) => return None,
            (Plane(_, normal), Plane(point, _) | Line(point, _) | Point(point)) => {
                Equation::InPlane {
                    point,
                    on: 1,
                    normal,
                }
            }
            (Line(point, _) | Point(point), Plane(_, normal)) => Equation::InPlane {
                point,
                on: 0,
                normal,
            },
            _ if !self.open && gap(first, second) < TOUCHING => {
                return self.together(first, second, true);
            }
            (Line(from, along), Line(point, _) | Point(point)) => Equation::Distance {
                from,
                point,
                on: 1,
                along: Some(along),
            },
            (Point(point), Line(from, along)) => Equation::Distance {
                from,
                point,
                on: 0,
                along: Some(along),
            },
            (Point(from), Point(point)) => Equation::Distance {
                from,
                point,
                on: 1,
                along: None,
            },
        };
        if first.direction().is_some() && second.direction().is_some() {
            self.along(first, second)?;
        }
        if !self.open {
            self.equations.push(equation);
        }
        Some(())
    }

    /// Holds two elements together. No offset is between them where they are
    /// `touching`.
    fn together(&mut self, first: Element, second: Element, touching: bool) -> Option<()> {
        use Element::{Direction, Line, Plane, Point};
        if touching && gap(first, second) > TOUCHING {
            return None;
        }
        let (point, on, normals) = match (first, second) {
            (Direction(_), _) | (_, Direction(_)) => return None,
            (Plane(..), _) | (_, Plane(..)) => return self.apart(first, second),
            (Line(_, along), Line(point, other)) => {
                self.parallel([along, other])?;
                (point, 1, along.derived_basis().to_vec())
            }
            (Line(_, along), Point(point)) => (point, 1, along.derived_basis().to_vec()),
            (Point(point), Line(_, along)) => (point, 0, along.derived_basis().to_vec()),
            (Point(_), Point(point)) => {
                let axes = [
                    UnitVector3::X_AXIS,
                    UnitVector3::Y_AXIS,
                    UnitVector3::Z_AXIS,
                ];
                (point, 1, axes.to_vec())
            }
        };
        self.equations
            .extend(
                normals
                    .into_iter()
                    .map(|normal| Equation::InPlane { point, on, normal }),
            );
        Some(())
    }

    /// Seats a cone in a cone, which stops a slide along their axis. `None`
    /// where the cones are not one, and for a cone on another face.
    fn seated(&mut self, sides: [Side; 2]) -> Option<()> {
        let [(first, half), (second, other)] = match sides.map(|side| side.face) {
            [Face::Cone { apex, half_angle }, Face::Cone {
                apex: second,
                half_angle: other,
            }] => [(apex, half_angle), (second, other)],
            [Face::Cone { .. }, _] | [_, Face::Cone { .. }] => return None,
            _ => return Some(()),
        };
        if first.distance(second) > TOUCHING || (half - other).abs() > PARALLEL {
            return None;
        }
        self.equations.push(Equation::InPlane {
            point: second,
            on: 1,
            normal: sides[0].element.direction()?,
        });
        Some(())
    }

    /// Holds the sides of `tab` in the middle between two planes.
    fn between(&mut self, pair: [Element; 2], tab: &[Side]) -> Option<()> {
        let [Element::Plane(wall, normal), Element::Plane(opposite, other)] = pair else {
            return None;
        };
        if !are_parallel([normal, other]) {
            return None;
        }
        // How far a point is from the first wall.
        let across = |at: Point3| at.vector_from(wall).dot(*normal.as_raw());
        let mut middle = 0.0;
        let mut count = 0.0;
        let mut on_tab = None;
        for side in tab {
            let (Element::Plane(at, _) | Element::Line(at, _)) = side.element else {
                return None;
            };
            self.along(pair[0], side.element)?;
            count += 1.0;
            middle += (across(at) - middle) / count;
            on_tab.get_or_insert(at);
        }
        let on_tab = on_tab?;
        if !self.open {
            if (middle - across(opposite) / 2.0).abs() > TOUCHING {
                return None;
            }
            self.equations.push(Equation::InPlane {
                point: on_tab.translated(*normal.as_raw(), middle - across(on_tab)),
                on: 1,
                normal,
            });
        }
        Some(())
    }
}

fn are_parallel([first, second]: [UnitVector3; 2]) -> bool {
    first.as_raw().cross(*second.as_raw()).norm() <= PARALLEL
}

/// Whether two directions are at `angle`. Sources count the angle in either
/// sense and from either end of a direction.
fn turned([first, second]: [UnitVector3; 2], angle: f64) -> Option<()> {
    let (sin, cos) = angle.portable_sin_cos();
    let across = sin * first.as_raw().dot(*second.as_raw());
    let along = cos * first.as_raw().cross(*second.as_raw()).norm();
    let off = (across - along).abs().min((across + along).abs());
    (off <= PARALLEL).then_some(())
}

/// The distance between two elements, of which parallel ones are apart
/// everywhere.
fn gap(first: Element, second: Element) -> f64 {
    let at = |element| match element {
        Element::Point(at) | Element::Line(at, _) | Element::Plane(at, _) => Some(at),
        Element::Direction(_) => None,
    };
    let (Some(from), Some(to)) = (at(first), at(second)) else {
        return 0.0;
    };
    let way: Vector3 = to.vector_from(from);
    match (first, second) {
        (Element::Plane(_, normal), _) | (_, Element::Plane(_, normal)) => {
            way.dot(*normal.as_raw()).abs()
        }
        (Element::Line(_, along), _) | (_, Element::Line(_, along)) => {
            along.perpendicular_part(way).norm()
        }
        _ => way.norm(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type PairResults = BTreeMap<[usize; 2], (Vec<usize>, Freedom)>;

    struct ReferenceSolved {
        pairs: PairResults,
        moving: BTreeSet<[usize; 2]>,
        parents: Vec<usize>,
    }

    /// Reference fixed-point solver matching the original full-rescan loop,
    /// used to verify exact equivalence with [`MateGraph`].
    fn reference_solve(
        ctx: &DecodeContext<'_>,
        mates: &[Mate<'_>],
        world: usize,
        mut parents: Vec<usize>,
        moving: &[[Option<usize>; 2]],
        assembly: &mut Assembly,
    ) -> ReferenceSolved {
        let node = |part: Option<usize>| part.unwrap_or(world);
        let mut found: BTreeMap<[usize; 2], (usize, Freedom)> = BTreeMap::new();
        let (pairs, moving_set) = loop {
            let moving_set: BTreeSet<[usize; 2]> = moving
                .iter()
                .map(|pair| ordered(pair.map(|part| root(&mut parents, node(part)))))
                .collect();
            let mut pairs: BTreeMap<[usize; 2], Vec<(usize, bool)>> = BTreeMap::new();
            for (index, mate) in mates.iter().enumerate() {
                let [first, second] = mate.parts.map(|part| root(&mut parents, node(part)));
                let pair = ordered([first, second]);
                if first != second && !moving_set.contains(&pair) {
                    pairs.entry(pair).or_default().push((index, first > second));
                }
            }
            let mut rigid = Vec::new();
            for (pair, bucket) in &pairs {
                if found
                    .get(pair)
                    .is_some_and(|(count, _)| *count == bucket.len())
                {
                    continue;
                }
                let equations: Vec<Equation> = bucket
                    .iter()
                    .flat_map(|&(index, exchanged)| {
                        mates[index].equations.iter().copied().map(move |equation| {
                            if exchanged {
                                equation.exchanged()
                            } else {
                                equation
                            }
                        })
                    })
                    .collect();
                let freedom = left(ctx, &equations).unwrap();
                if matches!(freedom, Freedom::Rigid) {
                    rigid.push((*pair, mates[bucket[0].0].parts));
                }
                found.insert(*pair, (bucket.len(), freedom));
            }
            if rigid.is_empty() {
                break (pairs, moving_set);
            }
            for ([first, second], parts) in rigid {
                union_to_least(&mut parents, first, second);
                match parts {
                    [Some(first), Some(second)] => assembly.tied.push([first, second]),
                    [Some(part), None] | [None, Some(part)] => {
                        assembly.grounded.insert(part);
                    }
                    [None, None] => {}
                }
            }
        };
        let out = pairs
            .into_iter()
            .map(|(pair, bucket)| {
                let indices = bucket.into_iter().map(|(index, _)| index).collect();
                let (_, freedom) = found.remove(&pair).unwrap();
                (pair, (indices, freedom))
            })
            .collect();
        ReferenceSolved {
            pairs: out,
            moving: moving_set,
            parents,
        }
    }

    fn plane_equations(normal: UnitVector3, point: Point3) -> Vec<Equation> {
        let across = normal.derived_basis();
        vec![
            Equation::Angle([across[0], normal]),
            Equation::Angle([across[1], normal]),
            Equation::InPlane {
                point,
                on: 1,
                normal,
            },
        ]
    }

    fn assert_same_freedom(actual: &Freedom, expected: &Freedom) {
        match (actual, expected) {
            (Freedom::Rigid, Freedom::Rigid) | (Freedom::Unnamed, Freedom::Unnamed) => {}
            (Freedom::Joint(a), Freedom::Joint(b)) => {
                assert_eq!(a.motion, b.motion);
                assert_eq!(a.limits, b.limits);
                assert_eq!(a.first, b.first);
                assert_eq!(
                    a.frame.to_transform().affine_rows(),
                    b.frame.to_transform().affine_rows()
                );
            }
            _ => panic!("freedom mismatch: actual={actual:?} expected={expected:?}"),
        }
    }

    #[test]
    fn incremental_graph_matches_reference_solver_across_random_assemblies() {
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let axes = [
            UnitVector3::X_AXIS,
            UnitVector3::Y_AXIS,
            UnitVector3::Z_AXIS,
        ];
        let mut seed = 0x517c_c1b7_2722_0a95_u64;
        let mut next = |bound: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            usize::try_from(seed % u64::try_from(bound).unwrap()).unwrap()
        };

        for case in 0..80 {
            let parts = 3 + next(8);
            let world = parts;
            let mate_count = 4 + next(24);
            let moving_count = next(4);
            let ids: Vec<FeatureId> = (0..mate_count)
                .map(|index| {
                    FeatureId::mint(format!("test:design:feature#m-{case}-{index}")).unwrap()
                })
                .collect();
            let pick_part = |value: usize| (value < parts).then_some(value);
            let mut mates = Vec::new();
            for feature in &ids {
                let first = next(parts + 1);
                let second = next(parts + 1);
                if first == second {
                    continue;
                }
                let kind = next(5);
                let equations = match kind {
                    0..=2 => plane_equations(
                        axes[kind],
                        Point3::new(
                            f64::from(u32::try_from(first).unwrap()),
                            f64::from(u32::try_from(second).unwrap()),
                            0.0,
                        ),
                    ),
                    3 => {
                        // Concentric axis along Z.
                        let normal = UnitVector3::Z_AXIS;
                        let basis = normal.derived_basis();
                        let at = Point3::new(10.0, 5.0, 0.0);
                        vec![
                            Equation::Angle([basis[0], normal]),
                            Equation::Angle([basis[1], normal]),
                            Equation::InPlane {
                                point: at,
                                on: 1,
                                normal: basis[0],
                            },
                            Equation::InPlane {
                                point: at,
                                on: 1,
                                normal: basis[1],
                            },
                        ]
                    }
                    _ => Vec::new(), // Open mate with no equations.
                };
                mates.push(Mate {
                    feature,
                    parts: [pick_part(first), pick_part(second)],
                    equations,
                });
            }
            let moving: Vec<[Option<usize>; 2]> = (0..moving_count)
                .map(|_| [pick_part(next(parts + 1)), pick_part(next(parts + 1))])
                .collect();
            let mut initial_assembly = Assembly::default();
            if next(2) == 1 {
                initial_assembly.grounded.insert(next(parts));
            }
            let mut parents: Vec<usize> = (0..=world).collect();
            for &part in &initial_assembly.grounded {
                union_to_least(&mut parents, world, part);
            }

            let mut ref_assembly = Assembly {
                grounded: initial_assembly.grounded.clone(),
                ..Assembly::default()
            };
            let ReferenceSolved {
                pairs: ref_pairs,
                moving: ref_moving,
                parents: mut ref_parents,
            } = reference_solve(
                &ctx,
                &mates,
                world,
                parents.clone(),
                &moving,
                &mut ref_assembly,
            );

            let mut inc_assembly = Assembly {
                grounded: initial_assembly.grounded.clone(),
                ..Assembly::default()
            };
            let mut graph = MateGraph::new(&ctx, &mates, world, parents, &moving).unwrap();
            graph.run(&ctx, &mut inc_assembly).unwrap();
            let (inc_pairs, inc_moving, mut inc_parents, min_node) = graph.finish(&ctx).unwrap();

            assert_eq!(inc_assembly.tied, ref_assembly.tied, "case {case} tied");
            assert_eq!(
                inc_assembly.grounded, ref_assembly.grounded,
                "case {case} grounded"
            );
            assert_eq!(
                inc_pairs.keys().copied().collect::<Vec<_>>(),
                ref_pairs.keys().copied().collect::<Vec<_>>(),
                "case {case} keys"
            );
            for (pair, (inc_mates, inc_freedom)) in &inc_pairs {
                let (ref_mates, ref_freedom) = &ref_pairs[pair];
                assert_eq!(inc_mates, ref_mates, "case {case} pair {pair:?} mates");
                assert_same_freedom(inc_freedom, ref_freedom);
            }
            let expected_moving: BTreeSet<[usize; 2]> = ref_moving
                .into_iter()
                .filter(|pair| pair[0] != pair[1])
                .collect();
            let actual_moving: BTreeSet<[usize; 2]> = inc_moving.into_iter().collect();
            assert_eq!(actual_moving, expected_moving, "case {case} moving");
            for node in 0..=world {
                assert_eq!(
                    min_node[root(&mut inc_parents, node)],
                    root(&mut ref_parents, node),
                    "case {case} group root of {node}"
                );
            }
        }
    }
}
