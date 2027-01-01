// SPDX-License-Identifier: Apache-2.0
//! The parts of an assembly that move as one body each.
//!
//! A joint, a rigid group, a grounded state, or a rigid body of the source
//! names a component. Each named component is a part, but a grounded one that
//! holds no other is in the part of the component that holds it, which stays in
//! place with it. Geometry is in the part
//! of the innermost named component that holds it. Geometry that no named
//! component holds is in the outermost component that holds no named one. The
//! geometry of the root definition is the fixed world of an assembly, and the
//! one part of a document without occurrences. A body that the source states
//! to be rigid by itself is a part of its own.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ops::shared::{Joint, JointConnector, JointKind, JointMotion};
use cadmpeg_ir::design::selection::OccurrencePath;
use cadmpeg_ir::ids::{BodyId, OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::physics::PhysicsTarget;
use cadmpeg_ir::queries::joint_sides::{Attached, JointSides};
use cadmpeg_ir::queries::placed::{placed_instances, EnumerationFailure, Visited};
use cadmpeg_ir::tessellation::Meshed;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;

/// The occurrences from the root definition to a component, outermost first.
pub(crate) type Chain = Vec<OccurrenceId>;

/// A placed instance of a component; an empty chain is the root definition.
#[derive(Debug, Clone)]
pub(crate) struct Component {
    pub(crate) chain: Chain,
    pub(crate) definition: ProductDefinitionId,
    /// The place of the component in the document.
    pub(crate) placement: Transform,
    /// Whether the component has geometry of its own that the document holds
    /// as no body: that of a file that is not read, or a mesh.
    pub(crate) unmeasured: bool,
    /// Whether neither the component nor one that holds it is hidden.
    pub(crate) shown: bool,
    /// Whether the source fixes the component in the one that holds it.
    grounded: Option<bool>,
}

/// A placed instance of a body.
#[derive(Debug, Clone)]
pub(crate) struct PlacedBody {
    pub(crate) body: BodyId,
    /// The component that holds the body.
    pub(crate) chain: Chain,
    pub(crate) placement: Transform,
}

/// Geometry that moves as one body.
#[derive(Debug, Clone)]
pub(crate) struct Part {
    /// What moves; `None` for the fixed world and for a component that holds
    /// other parts alone.
    pub(crate) target: Option<PhysicsTarget>,
    /// The component; empty for the root definition.
    pub(crate) chain: Chain,
    /// The place in the document of the coordinates of `target`.
    pub(crate) placement: Transform,
    /// The components of the part, itself first.
    pub(crate) components: Vec<Chain>,
    pub(crate) bodies: Vec<PlacedBody>,
}

/// The parts of a document and what it states between them.
#[derive(Debug, Default)]
pub(crate) struct Assembly {
    pub(crate) components: BTreeMap<Chain, Component>,
    pub(crate) parts: Vec<Part>,
    /// The parts that the source holds in place.
    pub(crate) grounded: BTreeSet<usize>,
    /// Parts that the source holds together, each with the part it follows.
    pub(crate) tied: Vec<[usize; 2]>,
    /// Components that state no placement and stand at the origin of their
    /// owner.
    pub(crate) at_origin: BTreeSet<OccurrenceId>,
    /// Components that the current state holds out of the product.
    pub(crate) absent: BTreeSet<OccurrenceId>,
    /// Why the current state does not resolve in full.
    pub(crate) unresolved: Vec<String>,
    /// Named components with more than one placement.
    pub(crate) repeated: BTreeSet<OccurrenceId>,
    /// Joints of a component that state no motion between two frames.
    pub(crate) mates: Vec<FeatureId>,
    /// Placed definitions with a mesh that is no body.
    pub(crate) meshed: BTreeSet<ProductDefinitionId>,
}

impl Assembly {
    pub(crate) fn of(ir: &CadIr) -> Result<Self, EnumerationFailure> {
        let meshed = meshed(ir);
        let mut assembly = Self::default();
        let mut order = Vec::new();
        let instances = placed_instances(ir, &mut |visited| {
            let placed = match visited {
                Visited::Placed(placed) => placed,
                Visited::Absent { chain, .. } => {
                    let last = chain.last().map(|last| (*last).clone());
                    assembly.absent.extend(last);
                    return;
                }
                Visited::Unresolved { error, .. } => {
                    assembly.unresolved.push(error.to_string());
                    return;
                }
            };
            let chain: Chain = placed.chain.iter().copied().cloned().collect();
            let unstated = placed.placement.unstated();
            assembly.at_origin.extend(unstated.cloned());
            if meshed.contains(placed.definition) {
                assembly.meshed.insert(placed.definition.clone());
            }
            order.push(chain.clone());
            assembly.components.insert(
                chain.clone(),
                Component {
                    chain,
                    definition: placed.definition.clone(),
                    placement: placed.placement.or_from_origins(),
                    unmeasured: !placed.held || meshed.contains(placed.definition),
                    shown: placed.visible,
                    grounded: placed.grounded,
                },
            );
        })?;
        let mut relations = Relations::of(ir, &assembly.components);
        assembly.repeated = std::mem::take(&mut relations.repeated);
        assembly.mates = std::mem::take(&mut relations.mates);
        let mut at: BTreeMap<Chain, usize> = BTreeMap::new();
        for chain in order {
            let depth = relations.part(&chain);
            if depth == chain.len() {
                let component = &assembly.components[&chain];
                at.insert(chain.clone(), assembly.parts.len());
                assembly.parts.push(Part {
                    target: Some(component.target()),
                    placement: component.placement,
                    components: vec![chain.clone()],
                    bodies: Vec::new(),
                    chain,
                });
            } else if let Some(&part) = at.get(&chain[..depth]) {
                assembly.parts[part].components.push(chain);
            }
        }
        let rigid: BTreeSet<&BodyId> = ir
            .model
            .rigid_bodies
            .iter()
            .filter_map(|record| match &record.target.entity {
                PhysicsTarget::Body { body } => Some(body),
                _ => None,
            })
            .collect();
        let mut alone = BTreeSet::new();
        for instance in instances {
            let chain: Chain = instance.chain.into_iter().cloned().collect();
            let part = at.get(&chain[..relations.part(&chain)]).copied();
            let body = PlacedBody {
                body: instance.body.clone(),
                chain,
                placement: instance.placement.or_from_origins(),
            };
            match part.filter(|_| !rigid.contains(instance.body)) {
                Some(part) => assembly.parts[part].bodies.push(body),
                None if alone.insert(instance.body) => assembly.parts.push(Part {
                    target: Some(PhysicsTarget::Body {
                        body: instance.body.clone(),
                    }),
                    chain: body.chain.clone(),
                    placement: body.placement,
                    components: Vec::new(),
                    bodies: vec![body],
                }),
                None => {}
            }
        }
        let placed = assembly.components.keys().any(|chain| !chain.is_empty());
        for part in &mut assembly.parts {
            let empty = part.bodies.is_empty()
                && !part
                    .components
                    .iter()
                    .any(|chain| assembly.components[chain].unmeasured);
            let world = part.chain.is_empty() && !part.components.is_empty() && placed;
            if world || (empty && !relations.names(&part.chain)) {
                part.target = None;
            }
        }
        at.retain(|_, part| assembly.parts[*part].target.is_some());
        assembly.hold(&relations, &at);
        Ok(assembly)
    }

    /// Holds the grounded components and the rigid groups.
    fn hold(&mut self, relations: &Relations, at: &BTreeMap<Chain, usize>) {
        let owners = relations.owners.iter();
        let mut still: BTreeSet<&[OccurrenceId]> = owners
            .filter(|chain| relations.holds(chain))
            .chain(&relations.grounded)
            .map(Vec::as_slice)
            .collect();
        // What holds a grounded component is still too.
        let above: Vec<_> = still
            .iter()
            .flat_map(|chain| {
                (1..chain.len())
                    .rev()
                    .map(|depth| &chain[..depth])
                    .take_while(|outer| relations.holds(outer))
            })
            .collect();
        still.extend(above);
        let mut held_in: BTreeMap<&[OccurrenceId], usize> = BTreeMap::new();
        for chain in still {
            let Some(&part) = at.get(chain) else { continue };
            let above = chain.split_last().map_or(&[][..], |(_, rest)| rest);
            let moving = (1..=above.len())
                .rev()
                .map(|depth| &above[..depth])
                .find(|outer| !relations.holds(outer));
            match moving.map(|outer| (outer, at.get(outer))) {
                None => {
                    self.grounded.insert(part);
                }
                Some((_, Some(&outer))) => self.tied.push([outer, part]),
                Some((outer, None)) => match held_in.get(outer) {
                    Some(first) => self.tied.push([*first, part]),
                    None => {
                        held_in.insert(outer, part);
                    }
                },
            }
        }
        for group in &relations.groups {
            let mut members = group
                .iter()
                .filter_map(|chain| at.get(&chain[..relations.part(chain)]).copied());
            let Some(first) = members.next() else {
                continue;
            };
            let rest: BTreeSet<usize> = members.filter(|member| *member != first).collect();
            self.tied
                .extend(rest.into_iter().map(|member| [first, member]));
        }
    }
}

impl Component {
    /// The occurrence that places the component; `None` for the root
    /// definition.
    pub(crate) fn occurrence(&self) -> Option<&OccurrenceId> {
        self.chain.last()
    }

    fn target(&self) -> PhysicsTarget {
        match self.chain.last() {
            Some(occurrence) => PhysicsTarget::Occurrence {
                occurrence: occurrence.clone(),
            },
            None => PhysicsTarget::Definition {
                definition: self.definition.clone(),
            },
        }
    }
}

/// The definitions with a mesh that is their geometry, or that is all they
/// show.
fn meshed(ir: &CadIr) -> BTreeSet<ProductDefinitionId> {
    let bodies: BTreeSet<&ProductDefinitionId> = ir
        .model
        .product_definitions
        .iter()
        .filter(|definition| !definition.bodies.is_empty())
        .map(|definition| &definition.id)
        .collect();
    ir.model
        .tessellations
        .iter()
        .filter_map(|mesh| match &mesh.of {
            Meshed::Definition { definition, .. } => Some(definition),
            Meshed::Display { definition } => (!bodies.contains(definition)).then_some(definition),
            _ => None,
        })
        .cloned()
        .collect()
}

/// The first of `chains` that is inside the component at `outer`.
pub(crate) fn next_inside<'a>(
    outer: &[OccurrenceId],
    chains: &'a BTreeSet<Chain>,
) -> Option<&'a Chain> {
    let after = (std::ops::Bound::Excluded(outer), std::ops::Bound::Unbounded);
    let next = chains.range::<[OccurrenceId], _>(after).next()?;
    next.starts_with(outer).then_some(next)
}

/// What the design states between components, by their full chains.
#[derive(Debug, Default)]
struct Relations {
    /// The components that a joint, a rigid group, or a rigid body names.
    named: BTreeSet<Chain>,
    /// The components whose definition a relation inside them names.
    owners: BTreeSet<Chain>,
    grounded: BTreeSet<Chain>,
    /// The grounded components that hold a named one.
    holders: BTreeSet<Chain>,
    /// Components that the source states to be free to move.
    loose: BTreeSet<Chain>,
    groups: Vec<Vec<Chain>>,
    repeated: BTreeSet<OccurrenceId>,
    mates: Vec<FeatureId>,
}

/// Whether `joint` holds the origins of two frames at a distance, as a joint of
/// USD does. Another distance is a mate.
pub(crate) fn ranges(joint: &Joint) -> bool {
    let mut frames = joint.connectors.iter().map(JointConnector::component_frame);
    matches!(joint.kind, JointKind::Distance { .. }) && frames.all(|frame| frame.is_some())
}

impl Relations {
    fn of(ir: &CadIr, components: &BTreeMap<Chain, Component>) -> Self {
        let mut chains: BTreeMap<&OccurrenceId, Vec<&Chain>> = BTreeMap::new();
        for chain in components.keys() {
            if let Some(last) = chain.last() {
                chains.entry(last).or_default().push(chain);
            }
        }
        let sole = |id: &OccurrenceId| match chains.get(id).map(Vec::as_slice) {
            Some([only]) => Some((*only).clone()),
            _ => None,
        };
        let sides = JointSides::new(ir);
        let mut relations = Self::default();
        for body in &ir.model.rigid_bodies {
            match &body.target.entity {
                PhysicsTarget::Occurrence { occurrence } => {
                    relations.named.extend(sole(occurrence));
                }
                PhysicsTarget::Definition { definition } => relations.named.extend(
                    components
                        .values()
                        .filter(|component| component.definition == *definition)
                        .filter_map(|component| sole(component.chain.last()?)),
                ),
                PhysicsTarget::Body { .. } => {}
            }
        }
        for feature in &ir.design.features {
            if feature.unstated.is_some() || feature.suppressed == Some(Dimension::Literal(true)) {
                continue;
            }
            let owner = sides.owner(feature);
            // The component that `path` reaches; `None` in the result is the
            // definition that owns the relation.
            let mut attach = |path: Option<&OccurrencePath>| {
                let itself = path.is_none_or(|path| path.0.is_empty());
                match sides.attached(owner, path) {
                    Attached::World => Some(None),
                    Attached::Component(id) if itself => {
                        relations.owners.insert(sole(id)?);
                        Some(None)
                    }
                    Attached::Component(id) => {
                        let chain = sole(id)?;
                        relations.named.insert(chain.clone());
                        Some(Some(chain))
                    }
                    Attached::Repeated(id) => {
                        relations.repeated.insert(id.clone());
                        None
                    }
                    Attached::Absent => None,
                }
            };
            match &feature.definition.operation {
                // A coupling acts on other joints and names no component of
                // its own.
                FeatureOperation::Joint(joint)
                    if !matches!(joint.kind, JointKind::Coupling { .. }) =>
                {
                    let framed = joint
                        .connectors
                        .each_ref()
                        .map(|connector| connector.component_frame().is_some());
                    let attached = [0, 1].map(|side| {
                        let path = joint.connectors[side].component_path();
                        (path.is_some() || framed[side])
                            .then(|| attach(path))
                            .flatten()
                    });
                    // A rigid joint needs no frame: it fixes the components
                    // where they are.
                    let rigid = matches!(
                        &joint.kind,
                        JointKind::Motion {
                            motion: JointMotion::Rigid,
                            ..
                        }
                    );
                    let moves = matches!(&joint.kind, JointKind::Motion { .. });
                    match (attached, framed) {
                        ([Some(first), Some(second)], [false, _] | [_, false]) if rigid => {
                            relations.group([first, second]);
                        }
                        (_, [true, true]) if moves || ranges(joint) => {}
                        _ => relations.mates.push(feature.id.clone()),
                    }
                }
                FeatureOperation::RigidGroup(group) => {
                    let members: Vec<_> = group
                        .members
                        .iter()
                        .filter_map(|member| attach(Some(member)))
                        .collect();
                    relations.group(members);
                }
                _ => {}
            }
        }
        for component in components.values() {
            let states = match component.grounded {
                Some(true) => &mut relations.grounded,
                Some(false) => &mut relations.loose,
                None => continue,
            };
            states.insert(component.chain.clone());
        }
        let grounded = relations.grounded.iter();
        relations.holders = grounded
            .filter(|chain| relations.holds_named(chain))
            .cloned()
            .collect();
        relations
    }

    /// Holds `members` together. `None` is the definition itself: it holds
    /// the others in place.
    fn group(&mut self, members: impl IntoIterator<Item = Option<Chain>>) {
        let members: Vec<_> = members.into_iter().collect();
        if members.contains(&None) {
            self.grounded.extend(members.into_iter().flatten());
        } else {
            self.groups.push(members.into_iter().flatten().collect());
        }
    }

    fn names(&self, chain: &[OccurrenceId]) -> bool {
        self.named.contains(chain) || self.owners.contains(chain)
    }

    /// Whether a named component is inside the component at `outer`.
    fn holds_named(&self, outer: &[OccurrenceId]) -> bool {
        [&self.named, &self.owners]
            .into_iter()
            .any(|names| next_inside(outer, names).is_some())
    }

    /// The number of steps of `chain` to the component whose part holds it.
    fn part(&self, chain: &[OccurrenceId]) -> usize {
        let named = |depth: &usize| {
            let outer = &chain[..*depth];
            self.names(outer) || self.holders.contains(outer)
        };
        (1..=chain.len())
            .rev()
            .find(named)
            .or_else(|| (1..=chain.len()).find(|depth| !self.holds_named(&chain[..*depth])))
            .unwrap_or(chain.len())
    }

    /// Whether the component at `chain` stays in place in the definition that
    /// holds it: it is grounded, or nothing there says how it is held.
    fn holds(&self, chain: &[OccurrenceId]) -> bool {
        let above = chain.split_last().map_or(&[][..], |(_, rest)| rest);
        let beside = |other: &Chain| other.len() == chain.len() && other.starts_with(above);
        self.grounded.contains(chain)
            || !(self.named.contains(chain)
                || self.loose.contains(chain)
                || self.grounded.iter().any(beside))
    }
}
