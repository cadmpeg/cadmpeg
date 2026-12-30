// SPDX-License-Identifier: Apache-2.0
//! The parts of an assembly that move as one body each.
//!
//! A joint, a rigid group, or a grounded state names a component by its path.
//! The outermost named component of a placed body is its part. A body that no
//! named component holds is in the outermost component that holds no named
//! one. The bodies of the root definition are the fixed world of an assembly,
//! and the one part of a document without occurrences.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::shared::{Joint, JointConnector, JointKind};
use cadmpeg_ir::ids::{BodyId, OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::queries::placed::{placed_instances, EnumerationFailure, PlacedInstance};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;

/// The occurrences from the root definition to a component, outermost first.
pub(crate) type Chain = Vec<OccurrenceId>;

/// Components that move as one body.
#[derive(Debug, Clone)]
pub(crate) struct Part {
    /// The component; empty for the root definition.
    pub(crate) chain: Chain,
    /// The place of the component in the document.
    pub(crate) placement: Transform,
    /// The bodies of the part, each at its place in the document.
    pub(crate) bodies: Vec<(BodyId, Transform)>,
}

/// The parts of a document and what it states between them.
#[derive(Debug, Default)]
pub(crate) struct Assembly {
    pub(crate) parts: Vec<Part>,
    /// The parts that the source holds in place.
    pub(crate) grounded: BTreeSet<usize>,
    /// Parts that the source holds together, each with the part it follows.
    pub(crate) tied: Vec<[usize; 2]>,
    /// Components inside a named component that a relation names too.
    pub(crate) nested: BTreeSet<OccurrenceId>,
    /// Named components with more than one placement.
    pub(crate) repeated: BTreeSet<OccurrenceId>,
}

impl Assembly {
    pub(crate) fn of(ir: &CadIr) -> Result<Self, EnumerationFailure> {
        let mut placements = Vec::new();
        let instances = placed_instances(ir, &mut |definition, placement| {
            placements.push((definition, placement));
        })?;
        let chains = chains(ir, &instances);
        let mut relations = Relations::of(ir, &chains);
        let mut assembly = Self {
            repeated: std::mem::take(&mut relations.repeated),
            ..Self::default()
        };
        let named = &relations.named;
        let holds_named = |chain: &[OccurrenceId]| {
            named
                .range::<[OccurrenceId], _>((
                    std::ops::Bound::Excluded(chain),
                    std::ops::Bound::Unbounded,
                ))
                .next()
                .is_some_and(|next| next.starts_with(chain))
        };
        let mut at: BTreeMap<Chain, usize> = BTreeMap::new();
        for instance in &instances {
            let chain: Chain = instance.chain.iter().copied().cloned().collect();
            let depth = (1..=chain.len())
                .find(|depth| named.contains(&chain[..*depth]) || !holds_named(&chain[..*depth]))
                .unwrap_or(chain.len());
            let component = &chain[..depth];
            let index = *at.entry(component.to_vec()).or_insert_with(|| {
                assembly.parts.push(Part {
                    chain: component.to_vec(),
                    placement: chains.placement(component),
                    bodies: Vec::new(),
                });
                assembly.parts.len() - 1
            });
            assembly.parts[index]
                .bodies
                .push((instance.body.clone(), instance.placement));
        }
        for chain in named {
            let outer = (1..chain.len()).any(|depth| named.contains(&chain[..depth]));
            if outer {
                assembly.nested.extend(chain.last().cloned());
            }
        }
        let part = |chain: &Chain| -> Option<usize> {
            (1..=chain.len()).find_map(|depth| at.get(&chain[..depth]).copied())
        };
        let mut held_in: BTreeMap<&[OccurrenceId], usize> = BTreeMap::new();
        for chain in &relations.grounded {
            let Some(index) = part(chain) else { continue };
            if assembly.parts[index].chain.len() != chain.len() {
                continue;
            }
            let above = &chain[..chain.len() - 1];
            if (1..=above.len()).all(|depth| relations.holds(&above[..depth])) {
                assembly.grounded.insert(index);
            } else if let Some(first) = held_in.get(above) {
                assembly.tied.push([*first, index]);
            } else {
                held_in.insert(above, index);
            }
        }
        for group in &relations.groups {
            let mut members = group.iter().filter_map(part);
            let Some(first) = members.next() else {
                continue;
            };
            let rest: BTreeSet<usize> = members.filter(|member| *member != first).collect();
            assembly
                .tied
                .extend(rest.into_iter().map(|member| [first, member]));
        }
        Ok(assembly)
    }

    /// Whether the part of the root definition is the fixed world of an
    /// assembly.
    pub(crate) fn is_world(&self, part: &Part) -> bool {
        part.chain.is_empty() && self.parts.iter().any(|other| !other.chain.is_empty())
    }
}

/// The placed components of a document by their chains.
struct Chains {
    placements: BTreeMap<Chain, Transform>,
    by_occurrence: BTreeMap<OccurrenceId, Vec<Chain>>,
}

impl Chains {
    fn placement(&self, chain: &[OccurrenceId]) -> Transform {
        self.placements.get(chain).copied().unwrap_or_default()
    }
}

fn chains(ir: &CadIr, instances: &[PlacedInstance<'_>]) -> Chains {
    let occurrences: BTreeMap<_, _> = ir
        .model
        .occurrences
        .iter()
        .map(|occurrence| (&occurrence.id, occurrence))
        .collect();
    let mut placements = BTreeMap::new();
    let mut by_occurrence: BTreeMap<OccurrenceId, Vec<Chain>> = BTreeMap::new();
    for instance in instances {
        let path: Vec<_> = instance
            .chain
            .iter()
            .filter_map(|id| occurrences.get(*id).copied())
            .collect();
        let mut placed = Transform::identity();
        for depth in 1..=path.len() {
            let state = cadmpeg_ir::products::InstanceState::of(&path[..depth]);
            let Ok(next) = placed.compose(state.transform.unwrap_or_default()) else {
                break;
            };
            placed = next;
            let chain: Chain = path[..depth].iter().map(|step| step.id.clone()).collect();
            let last = path[depth - 1].id.clone();
            if placements.insert(chain.clone(), placed).is_none() {
                by_occurrence.entry(last).or_default().push(chain);
            }
        }
    }
    Chains {
        placements,
        by_occurrence,
    }
}

/// What the design states between components, by their full chains.
#[derive(Debug, Default)]
struct Relations {
    named: BTreeSet<Chain>,
    grounded: BTreeSet<Chain>,
    /// Components that the source states to be free to move.
    loose: BTreeSet<Chain>,
    groups: Vec<Vec<Chain>>,
    repeated: BTreeSet<OccurrenceId>,
}

impl Relations {
    fn of(ir: &CadIr, chains: &Chains) -> Self {
        let mut relations = Self::default();
        for feature in &ir.design.features {
            if feature.unstated.is_some() || feature.suppressed == Some(Dimension::Literal(true)) {
                continue;
            }
            match &feature.definition.operation {
                FeatureOperation::Joint(joint) => {
                    for path in joint_paths(joint) {
                        let chain = relations.chain(chains, &path);
                        relations.named.extend(chain);
                    }
                }
                FeatureOperation::RigidGroup(group) => {
                    let paths: Vec<Chain> = group
                        .members
                        .iter()
                        .filter_map(|member| {
                            Some(member.occurrence_ids()?.into_iter().cloned().collect())
                        })
                        .collect();
                    let members: Vec<Chain> = paths
                        .iter()
                        .filter_map(|path| relations.chain(chains, path))
                        .collect();
                    relations.named.extend(members.iter().cloned());
                    // The empty path is the definition itself: it holds the
                    // other members in place.
                    if paths.iter().any(Vec::is_empty) {
                        relations.grounded.extend(members);
                    } else {
                        relations.groups.push(members);
                    }
                }
                _ => {}
            }
        }
        for scope in &ir.design.scopes {
            for (occurrence, state) in &scope.occurrences {
                let states = match state.grounded {
                    Some(true) => &mut relations.grounded,
                    Some(false) => &mut relations.loose,
                    None => continue,
                };
                states.extend(
                    chains
                        .by_occurrence
                        .get(occurrence)
                        .into_iter()
                        .flatten()
                        .cloned(),
                );
            }
        }
        relations
    }

    /// Whether the component at `chain` stays in place in the definition that
    /// holds it: it is grounded, or nothing there says how it is held.
    fn holds(&self, chain: &[OccurrenceId]) -> bool {
        let above = &chain[..chain.len() - 1];
        let beside = |other: &Chain| other.len() == chain.len() && other.starts_with(above);
        self.grounded.contains(chain)
            || !(self.named.contains(chain)
                || self.loose.contains(chain)
                || self.grounded.iter().any(beside))
    }

    /// The full chain of the component that `path` reaches from the
    /// definition that owns the relation.
    fn chain(&mut self, chains: &Chains, path: &[OccurrenceId]) -> Option<Chain> {
        let last = path.last()?;
        let mut placed = chains
            .by_occurrence
            .get(last)?
            .iter()
            .filter(|chain| chain.ends_with(path));
        let first = placed.next()?;
        if placed.next().is_some() {
            self.repeated.insert(last.clone());
            return None;
        }
        Some(first.clone())
    }
}

/// The components that the connectors of a joint are on. A coupling acts on
/// other joints and names no component of its own.
fn joint_paths(joint: &Joint) -> Vec<Chain> {
    if matches!(joint.kind, JointKind::Coupling { .. }) {
        return Vec::new();
    }
    joint.connectors.iter().filter_map(connector_path).collect()
}

fn connector_path(connector: &JointConnector) -> Option<Chain> {
    let path = connector.component_path()?;
    Some(path.occurrence_ids()?.into_iter().cloned().collect())
}

/// The definition whose content is the document.
pub(crate) fn root(ir: &CadIr) -> Option<&ProductDefinitionId> {
    ir.model
        .product_definitions
        .iter()
        .find(|definition| definition.is_root())
        .map(|definition| &definition.id)
}
