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
use cadmpeg_ir::products::{Occurrence, ProductDefinition, Storage};
use cadmpeg_ir::transform::Transform;

/// The deepest occurrence path the structure states.
const MAXIMUM_DEPTH: usize = 1024;

/// One TRANSFORM placement: `scale · rotation · p + translation`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Placement {
    /// Row-major linear part before the scale.
    pub(super) rotation: [f64; 9],
    /// Translation in document length units.
    pub(super) translation: [f64; 3],
    /// Uniform scale.
    pub(super) scale: f64,
}

impl Placement {
    /// The exact bit pattern that keys shared ASSEMBLY records.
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

/// The part one INSTANCE places.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum PartTarget {
    /// A model body.
    Body(BodyId),
    /// The ASSEMBLY at this index of [`PartStructure::assemblies`].
    Assembly(usize),
}

/// One INSTANCE record.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct InstancePart {
    /// The placed part.
    pub(super) part: PartTarget,
    /// The TRANSFORM placement; `None` states the identity by a null pointer.
    pub(super) placement: Option<Placement>,
}

/// One ASSEMBLY record and its INSTANCE chain in order.
#[derive(Debug, Clone, PartialEq, Default)]
pub(super) struct AssemblyPart {
    /// INSTANCEs of the `sub_instance` chain.
    pub(super) instances: Vec<InstancePart>,
}

/// Why an occurrence states no INSTANCE or ASSEMBLY.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OccurrenceOmission {
    /// The prototype names no product definition of the model.
    DefinitionMissing,
    /// The parent occurrence states no record or does not reach a root.
    ParentNotWritten,
    /// The occurrence path exceeds the deepest stated path.
    DepthLimit,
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
#[derive(Debug, Clone, Copy, PartialEq)]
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
    /// ASSEMBLY records in stream order. Every assembly an INSTANCE places
    /// precedes the assembly that holds the INSTANCE.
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

/// The prototype identity that keys shared ASSEMBLY records.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum PrototypeKey {
    /// A product definition of the model.
    Definition(ProductDefinitionId),
    /// An external document path or identity and the object in it.
    Document(String, Option<String>),
    /// A reference that names no document: one prototype per occurrence.
    Occurrence(OccurrenceId),
}

/// The key of one shared ASSEMBLY: its prototype and its INSTANCE chain.
type AssemblyKey = (PrototypeKey, Vec<(PartTarget, Option<[u64; 13]>)>);

/// The traversal state of one structure.
struct Planner<'a> {
    definitions: BTreeMap<&'a ProductDefinitionId, &'a ProductDefinition>,
    occurrences: BTreeMap<&'a OccurrenceId, &'a Occurrence>,
    bodies: BTreeSet<&'a BodyId>,
    shared: BTreeMap<AssemblyKey, usize>,
    visited: BTreeSet<&'a OccurrenceId>,
    /// The INSTANCE each stated child occurrence places, shared by every
    /// placement of its owning definition.
    stated: BTreeMap<&'a OccurrenceId, Option<InstancePart>>,
    /// The child occurrences whose INSTANCE is being stated.
    open: BTreeSet<&'a OccurrenceId>,
    /// Occurrences whose ASSEMBLY leads its chain with the definition bodies.
    held: Vec<(OccurrenceId, Vec<BodyId>)>,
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
        shared: BTreeMap::new(),
        visited: BTreeSet::new(),
        stated: BTreeMap::new(),
        open: BTreeSet::new(),
        held: Vec::new(),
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
        self.out.omitted.push(OmittedOccurrence {
            occurrence: occurrence.id.clone(),
            cause,
        });
    }

    fn assume(&mut self, occurrence: &Occurrence, cause: OccurrenceAssumption) {
        self.out.assumed.push(AssumedOccurrence {
            occurrence: occurrence.id.clone(),
            cause,
        });
    }

    /// Charges each held-body occurrence one of whose BODYs another INSTANCE
    /// places too.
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

    /// The INSTANCEs of one ASSEMBLY: the held bodies by a null TRANSFORM,
    /// then the child INSTANCEs, a child BODY at the identity by an identity
    /// TRANSFORM.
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

    /// The prototype key and written bodies of one occurrence, or the
    /// omission. An external or unresolved prototype has no bodies.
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

    /// The INSTANCEs of one occurrence's children, in ordinal order.
    fn child_instances(&mut self, occurrence: &'a Occurrence, depth: usize) -> Vec<InstancePart> {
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
            if let Some(instance) = self.child(child, depth + 1) {
                instances.push(instance);
            }
        }
        instances
    }

    /// The INSTANCE of one child occurrence, or `None` when it states none.
    /// A child occurrence states one INSTANCE for every placement of the
    /// definition that owns it.
    fn child(&mut self, occurrence: &'a Occurrence, depth: usize) -> Option<InstancePart> {
        if let Some(stated) = self.stated.get(&occurrence.id) {
            return stated.clone();
        }
        self.visited.insert(&occurrence.id);
        if depth > MAXIMUM_DEPTH || !self.open.insert(&occurrence.id) {
            self.omit(occurrence, OccurrenceOmission::DepthLimit);
            self.stated.insert(&occurrence.id, None);
            return None;
        }
        let instance = self.child_instance(occurrence, depth);
        self.open.remove(&occurrence.id);
        self.stated.insert(&occurrence.id, instance.clone());
        instance
    }

    /// The INSTANCE of one child occurrence the traversal enters.
    fn child_instance(&mut self, occurrence: &'a Occurrence, depth: usize) -> Option<InstancePart> {
        let (prototype, bodies) = match self.definition(occurrence) {
            Ok(found) => found,
            Err(cause) => {
                self.omit(occurrence, cause);
                return None;
            }
        };
        let instances = self.child_instances(occurrence, depth);
        let part = self.part(occurrence, prototype, bodies, instances)?;
        let placement = self.placement(occurrence);
        Some(InstancePart { part, placement })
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

    /// The index of the shared ASSEMBLY of one prototype and chain.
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

    /// States one root occurrence and its subtree.
    fn root(&mut self, occurrence: &'a Occurrence) {
        self.visited.insert(&occurrence.id);
        let (prototype, bodies) = match self.definition(occurrence) {
            Ok(found) => found,
            Err(cause) => {
                self.omit(occurrence, cause);
                return;
            }
        };
        let instances = self.child_instances(occurrence, 0);
        let mut placement = self.placement(occurrence);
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

    /// The TRANSFORM placement of one occurrence, or `None` for the identity.
    fn placement(&mut self, occurrence: &Occurrence) -> Option<Placement> {
        let rows = occurrence.transform.as_ref().map_or_else(
            || Transform::identity().affine_rows(),
            |transform| transform.affine_rows(),
        );
        let linear: [f64; 9] = std::array::from_fn(|index| rows[index / 3][index % 3]);
        let translation = [rows[0][3], rows[1][3], rows[2][3]];
        if linear == IDENTITY_LINEAR && translation == [0.0; 3] {
            return None;
        }
        let (rotation, uniform) = match rigid_factor(linear) {
            Some(found) => found,
            None => {
                self.assume(occurrence, OccurrenceAssumption::PlacementNotRigid);
                (linear, 1.0)
            }
        };
        Some(Placement {
            rotation,
            translation,
            scale: uniform,
        })
    }
}

/// The row-major identity linear part.
const IDENTITY_LINEAR: [f64; 9] = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];

/// The identity placement stated by a TRANSFORM record.
const IDENTITY_PLACEMENT: Placement = Placement {
    rotation: IDENTITY_LINEAR,
    translation: [0.0; 3],
    scale: 1.0,
};

/// The proper rotation and positive uniform scale whose product is `linear`.
fn rigid_factor(linear: [f64; 9]) -> Option<([f64; 9], f64)> {
    let rigid = |matrix: [f64; 9]| {
        Transform::affine(std::array::from_fn(|row| {
            [
                matrix[row * 3],
                matrix[row * 3 + 1],
                matrix[row * 3 + 2],
                0.0,
            ]
        }))
        .is_some_and(|transform| transform.is_proper_rigid())
    };
    if rigid(linear) {
        return Some((linear, 1.0));
    }
    let row = |index: usize| {
        [
            linear[index * 3],
            linear[index * 3 + 1],
            linear[index * 3 + 2],
        ]
    };
    let [first, second, third] = [row(0), row(1), row(2)];
    let determinant = first[0] * (second[1] * third[2] - second[2] * third[1])
        - first[1] * (second[0] * third[2] - second[2] * third[0])
        + first[2] * (second[0] * third[1] - second[1] * third[0]);
    if !(determinant.is_finite() && determinant > 0.0) {
        return None;
    }
    let scale = determinant.cbrt();
    let rotation = linear.map(|value| value / scale);
    rigid(rotation).then_some((rotation, scale))
}

#[cfg(test)]
mod tests;
