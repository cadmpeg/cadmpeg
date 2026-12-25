// SPDX-License-Identifier: Apache-2.0
//! The ASSEMBLY and INSTANCE structure of the model's occurrences.
//!
//! [`part_structure`] states the occurrence tree as the part records that
//! `crate::xt::transfer::assembly` reads back. Each root occurrence of a
//! definition without bodies states one unreferenced ASSEMBLY. Each child
//! occurrence states one INSTANCE in the ASSEMBLY of its parent: a definition
//! with exactly one body and no child occurrences is placed as that BODY, and
//! every other definition, an empty one included, is placed as an ASSEMBLY.
//! Child occurrences that place equal subtrees share one ASSEMBLY. A
//! definition with bodies and child occurrences, or with more than one body,
//! states an ASSEMBLY whose first INSTANCEs place its bodies by a null
//! TRANSFORM; the reader reads such leading INSTANCEs back as bodies of the
//! part when no other INSTANCE places their BODYs. A root occurrence with the
//! identity placement states an unreferenced ASSEMBLY whose first INSTANCEs
//! place its bodies by a null TRANSFORM. An INSTANCE that places a child
//! one-body part at the identity states an identity TRANSFORM, so that the
//! reader keeps it as a child occurrence. A root occurrence with a placement
//! other than the identity states an unreferenced ASSEMBLY with one INSTANCE
//! that places its definition by that placement. An identity root occurrence
//! without bodies whose one child INSTANCE states a TRANSFORM or places a BODY
//! states the same form with an identity TRANSFORM, so that the reader reads
//! back the root occurrence and its child. An occurrence whose prototype is
//! an external or unresolved reference states the empty part, so that its
//! placement and child occurrences read back; occurrences of one external
//! document share one ASSEMBLY.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{BodyId, OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::products::{
    decisive_path, Absence, InstanceState, Occurrence, Presence, ProductDefinition, Storage,
};
use cadmpeg_ir::transform::Transform;

const EPS_SCALED_ROTATION: f64 = 1.0e-9;
const MAXIMUM_DEPTH: usize = 1024;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Placement {
    pub(super) rotation: [f64; 9],
    pub(super) translation: [f64; 3],
    pub(super) scale: f64,
}

impl Placement {
    fn bits(&self) -> [u64; 13] {
        let mut bits = [0; 13];
        for (slot, value) in bits.iter_mut().zip(
            self.rotation
                .iter()
                .chain(&self.translation)
                .chain(std::iter::once(&self.scale)),
        ) {
            *slot = value.to_bits();
        }
        bits
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum PartTarget {
    /// A model body.
    Body(BodyId),
    /// The ASSEMBLY at this index of [`PartStructure::assemblies`].
    Assembly(usize),
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct InstancePart {
    pub(super) part: PartTarget,
    pub(super) placement: Option<Placement>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub(super) struct AssemblyPart {
    pub(super) instances: Vec<InstancePart>,
}

/// Why an occurrence states no INSTANCE or ASSEMBLY.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum OccurrenceOmission {
    /// The prototype names no product definition of the model.
    DefinitionMissing,
    /// The parent occurrence states no record or does not reach a root.
    ParentNotWritten,
    /// The occurrence path exceeds the deepest stated path.
    DepthLimit,
    /// The occurrence is out of the current product.
    Absent(Absence),
}

/// One occurrence the structure does not state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OmittedOccurrence {
    /// The occurrence identity.
    pub occurrence: OccurrenceId,
    /// Why it states no record.
    pub cause: OccurrenceOmission,
}

/// A value an occurrence record states under an assumption.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum OccurrenceAssumption {
    /// The definition has this many bodies, and another INSTANCE places one
    /// of them too; an ASSEMBLY places each body by the identity, and each
    /// body reads back as a child occurrence.
    BodiesInstanced(usize),
    /// The placement linear part is not a uniformly scaled rotation; the
    /// TRANSFORM states it as the rotation with scale one.
    PlacementNotRigid,
    /// The prototype is an external or unresolved reference; the occurrence
    /// places an empty part, and the reference is not written.
    PrototypeNotLocal,
}

/// One occurrence the structure states under an assumption.
#[derive(Debug, Clone, PartialEq)]
pub struct AssumedOccurrence {
    /// The occurrence identity.
    pub occurrence: OccurrenceId,
    /// The assumption.
    pub cause: OccurrenceAssumption,
}

/// The ASSEMBLY, INSTANCE, and TRANSFORM records of the model's occurrences.
#[derive(Debug, Clone, Default)]
pub struct PartStructure {
    pub(super) assemblies: Vec<AssemblyPart>,
    /// Occurrences the structure does not state.
    pub omitted: Vec<OmittedOccurrence>,
    /// Occurrences the structure states under an assumption.
    pub assumed: Vec<AssumedOccurrence>,
}

impl PartStructure {
    /// Whether the structure states no record.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.assemblies.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum PrototypeKey {
    /// A product definition of the model.
    Definition(ProductDefinitionId),
    /// An external document path or identity and the object in it.
    Document(String, Option<String>),
    /// A reference that names no document: one prototype per occurrence.
    Occurrence(OccurrenceId),
}

type AssemblyKey = (PrototypeKey, Vec<(PartTarget, Option<[u64; 13]>)>);

struct Planner<'a> {
    definitions: BTreeMap<&'a ProductDefinitionId, &'a ProductDefinition>,
    occurrences: BTreeMap<&'a OccurrenceId, &'a Occurrence>,
    bodies: BTreeSet<&'a BodyId>,
    presence: Presence<'a>,
    shared: BTreeMap<AssemblyKey, usize>,
    visited: BTreeSet<&'a OccurrenceId>,
    /// The INSTANCE each stated child occurrence places, shared by every
    /// placement of its owning definition.
    stated: BTreeMap<&'a OccurrenceId, Option<InstancePart>>,
    /// The child occurrences whose INSTANCE is being stated.
    open: BTreeSet<&'a OccurrenceId>,
    /// Occurrences whose ASSEMBLY leads its chain with the definition bodies.
    held: Vec<(OccurrenceId, Vec<BodyId>)>,
    /// The entries of `out`, each stated once for every path to its occurrence.
    omitted: BTreeSet<(OccurrenceId, OccurrenceOmission)>,
    assumed: BTreeSet<(OccurrenceId, OccurrenceAssumption)>,
    out: PartStructure,
}

/// States the model's occurrence tree as part records.
#[must_use]
pub fn part_structure(ir: &CadIr) -> PartStructure {
    let model = &ir.model;
    let mut planner = Planner {
        definitions: model
            .product_definitions
            .iter()
            .map(|definition| (&definition.id, definition))
            .collect(),
        occurrences: model
            .occurrences
            .iter()
            .map(|occurrence| (&occurrence.id, occurrence))
            .collect(),
        bodies: ir.geometry.bodies.iter().map(|body| &body.id).collect(),
        presence: Presence::new(ir),
        shared: BTreeMap::new(),
        visited: BTreeSet::new(),
        stated: BTreeMap::new(),
        open: BTreeSet::new(),
        held: Vec::new(),
        omitted: BTreeSet::new(),
        assumed: BTreeSet::new(),
        out: PartStructure::default(),
    };
    let roots: Vec<&Occurrence> = model
        .product_definitions
        .iter()
        .filter(|definition| definition.is_root())
        .flat_map(|definition| &definition.occurrences)
        .filter_map(|id| planner.occurrences.get(id).copied())
        .collect();
    for root in roots {
        planner.root(root);
    }
    for occurrence in &model.occurrences {
        if !planner.visited.contains(&occurrence.id) {
            planner.omit(occurrence, OccurrenceOmission::ParentNotWritten);
        }
    }
    planner.charge_shared_bodies();
    planner.out
}

impl<'a> Planner<'a> {
    fn omit(&mut self, occurrence: &Occurrence, cause: OccurrenceOmission) {
        if self.omitted.insert((occurrence.id.clone(), cause)) {
            self.out.omitted.push(OmittedOccurrence {
                occurrence: occurrence.id.clone(),
                cause,
            });
        }
    }

    fn assume(&mut self, occurrence: &Occurrence, cause: OccurrenceAssumption) {
        if self.assumed.insert((occurrence.id.clone(), cause)) {
            self.out.assumed.push(AssumedOccurrence {
                occurrence: occurrence.id.clone(),
                cause,
            });
        }
    }

    fn charge_shared_bodies(&mut self) {
        let mut uses: BTreeMap<&BodyId, usize> = BTreeMap::new();
        for instance in self.out.assemblies.iter().flat_map(|row| &row.instances) {
            if let PartTarget::Body(body) = &instance.part {
                *uses.entry(body).or_default() += 1;
            }
        }
        let mut shared = Vec::new();
        for (occurrence, bodies) in &self.held {
            if bodies
                .iter()
                .any(|body| uses.get(body).copied().unwrap_or(0) > 1)
            {
                shared.push(AssumedOccurrence {
                    occurrence: occurrence.clone(),
                    cause: OccurrenceAssumption::BodiesInstanced(bodies.len()),
                });
            }
        }
        self.out.assumed.extend(shared);
    }

    fn held_chain(
        &mut self,
        occurrence: &Occurrence,
        bodies: Vec<BodyId>,
        instances: Vec<InstancePart>,
    ) -> Vec<InstancePart> {
        if !bodies.is_empty() {
            self.held.push((occurrence.id.clone(), bodies.clone()));
        }
        bodies
            .into_iter()
            .map(|body| InstancePart {
                part: PartTarget::Body(body),
                placement: None,
            })
            .chain(instances.into_iter().map(|instance| match instance {
                InstancePart {
                    part: PartTarget::Body(body),
                    placement: None,
                } => InstancePart {
                    part: PartTarget::Body(body),
                    placement: Some(IDENTITY_PLACEMENT),
                },
                other => other,
            }))
            .collect()
    }

    fn definition(
        &mut self,
        occurrence: &Occurrence,
    ) -> Result<(PrototypeKey, Vec<BodyId>), OccurrenceOmission> {
        let definition = self
            .definitions
            .get(&occurrence.prototype)
            .copied()
            .ok_or(OccurrenceOmission::DefinitionMissing)?;
        let Storage::External(document) = &definition.storage else {
            let bodies = definition
                .bodies
                .iter()
                .filter(|body| self.bodies.contains(body))
                .cloned()
                .collect();
            return Ok((PrototypeKey::Definition(definition.id.clone()), bodies));
        };
        let object = document
            .object
            .as_ref()
            .map(|object| object.as_str().to_owned());
        let key = match (&document.path, &document.document_id) {
            (Some(path), _) => PrototypeKey::Document(format!("path {}", path.as_str()), object),
            (None, Some(document_id)) => {
                PrototypeKey::Document(format!("document {}", document_id.as_str()), object)
            }
            (None, None) => PrototypeKey::Occurrence(occurrence.id.clone()),
        };
        self.assume(occurrence, OccurrenceAssumption::PrototypeNotLocal);
        Ok((key, Vec::new()))
    }

    /// The INSTANCEs of the children of the last occurrence of `path`, in
    /// ordinal order.
    fn child_instances(&mut self, path: &mut Vec<&'a Occurrence>) -> Vec<InstancePart> {
        let Some(occurrence) = path.last() else {
            return Vec::new();
        };
        let children: Vec<&'a Occurrence> = self
            .definitions
            .get(&occurrence.prototype)
            .map(|definition| definition.occurrences.as_slice())
            .unwrap_or_default()
            .iter()
            .filter_map(|id| self.occurrences.get(id).copied())
            .collect();
        let mut instances = Vec::new();
        for child in children {
            path.push(child);
            instances.extend(self.child(child, path));
            path.pop();
        }
        instances
    }

    /// The INSTANCE of the child `occurrence` at `path`, or `None` when it
    /// states none. A child occurrence states one INSTANCE for every placement
    /// of the definition that owns it, except where an occurrence above
    /// overrides the instance or one below it.
    fn child(
        &mut self,
        occurrence: &'a Occurrence,
        path: &mut Vec<&'a Occurrence>,
    ) -> Option<InstancePart> {
        let shared = decisive_path(path).len() == 1;
        if let Some(stated) = self.stated.get(&occurrence.id).filter(|_| shared) {
            return stated.clone();
        }
        self.visited.insert(&occurrence.id);
        let instance = if path.len() > MAXIMUM_DEPTH + 1 || !self.open.insert(&occurrence.id) {
            self.omit(occurrence, OccurrenceOmission::DepthLimit);
            None
        } else {
            let instance = self.child_instance(occurrence, path);
            self.open.remove(&occurrence.id);
            instance
        };
        if shared {
            self.stated.insert(&occurrence.id, instance.clone());
        }
        instance
    }

    /// The INSTANCE of one child occurrence the traversal enters.
    fn child_instance(
        &mut self,
        occurrence: &'a Occurrence,
        path: &mut Vec<&'a Occurrence>,
    ) -> Option<InstancePart> {
        let (prototype, bodies) = self.placed(occurrence, path)?;
        let instances = self.child_instances(path);
        let part = self.part(occurrence, prototype, bodies, instances)?;
        let placement = self.placement(occurrence, path);
        Some(InstancePart { part, placement })
    }

    /// The prototype and the bodies of the last occurrence of `path`, or
    /// `None` when it states no record.
    fn placed(
        &mut self,
        occurrence: &Occurrence,
        path: &[&Occurrence],
    ) -> Option<(PrototypeKey, Vec<BodyId>)> {
        let placed = match self.presence.absence(path) {
            Some(absence) => Err(OccurrenceOmission::Absent(absence)),
            None => self.definition(occurrence),
        };
        placed.map_err(|cause| self.omit(occurrence, cause)).ok()
    }

    /// The part one prototype with its bodies and child INSTANCEs states.
    fn part(
        &mut self,
        occurrence: &Occurrence,
        prototype: PrototypeKey,
        bodies: Vec<BodyId>,
        instances: Vec<InstancePart>,
    ) -> Option<PartTarget> {
        if let ([_], true) = (bodies.as_slice(), instances.is_empty()) {
            return bodies.into_iter().next().map(PartTarget::Body);
        }
        let chain = self.held_chain(occurrence, bodies, instances);
        Some(PartTarget::Assembly(self.shared_assembly(prototype, chain)))
    }

    fn shared_assembly(&mut self, prototype: PrototypeKey, chain: Vec<InstancePart>) -> usize {
        let key = (
            prototype,
            chain
                .iter()
                .map(|instance| {
                    (
                        instance.part.clone(),
                        instance.placement.as_ref().map(Placement::bits),
                    )
                })
                .collect(),
        );
        if let Some(index) = self.shared.get(&key) {
            return *index;
        }
        let index = self.push_assembly(chain);
        self.shared.insert(key, index);
        index
    }

    fn push_assembly(&mut self, instances: Vec<InstancePart>) -> usize {
        self.out.assemblies.push(AssemblyPart { instances });
        self.out.assemblies.len() - 1
    }

    fn root(&mut self, occurrence: &'a Occurrence) {
        self.visited.insert(&occurrence.id);
        let mut path = vec![occurrence];
        let Some((prototype, bodies)) = self.placed(occurrence, &path) else {
            return;
        };
        let instances = self.child_instances(&mut path);
        let mut placement = self.placement(occurrence, &path);
        if placement.is_none() {
            let wrapped = match instances.as_slice() {
                [only] => {
                    bodies.is_empty()
                        && (only.placement.is_some() || matches!(only.part, PartTarget::Body(_)))
                }
                _ => false,
            };
            if !wrapped {
                let chain = self.held_chain(occurrence, bodies, instances);
                self.push_assembly(chain);
                return;
            }
            placement = Some(IDENTITY_PLACEMENT);
        }
        let Some(part) = self.part(occurrence, prototype, bodies, instances) else {
            return;
        };
        self.push_assembly(vec![InstancePart { part, placement }]);
    }

    /// The TRANSFORM placement of the last occurrence of `path`, or `None` for
    /// the identity.
    fn placement(&mut self, occurrence: &Occurrence, path: &[&Occurrence]) -> Option<Placement> {
        let transform = InstanceState::of(path)
            .transform
            .filter(|transform| *transform != Transform::identity())?;
        let (rotation, scale) = match transform.scaled_rigid(EPS_SCALED_ROTATION) {
            Some((rigid, scale)) => (linear(&rigid), scale.get()),
            None => {
                self.assume(occurrence, OccurrenceAssumption::PlacementNotRigid);
                (linear(&transform), 1.0)
            }
        };
        let translation = transform.translation().get();
        Some(Placement {
            rotation,
            translation: [translation.x, translation.y, translation.z],
            scale,
        })
    }
}

const IDENTITY_PLACEMENT: Placement = Placement {
    rotation: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
    translation: [0.0; 3],
    scale: 1.0,
};

/// The row-major linear part of a transform.
fn linear(transform: &Transform) -> [f64; 9] {
    let rows = transform.affine_rows();
    std::array::from_fn(|index| rows[index / 3][index % 3])
}

#[cfg(test)]
mod tests;
