// SPDX-License-Identifier: Apache-2.0
//! Enumerating every placed instance of a document's bodies from its root
//! product definitions.
//!
//! An instance is a path of occurrences from a root definition. Its
//! placement is `T(o₁) ∘ … ∘ T(oₙ)`. `T(oⱼ)` is the transform of `oⱼ`, the
//! identity where it states none, replaced by the transform a nested
//! override of an occurrence above it states for the path from that
//! occurrence to `oⱼ`; where two occurrences above it state one, the outer
//! one holds (`docs/cadir-v11.md` §8.1). Suppression resolves the same way,
//! and a suppressed instance, or one of a definition whose `active` is
//! `Some(false)`, places nothing. Neither does an occurrence whose creating
//! feature is after the rollback of its history (§6.7). An instance shows
//! the bodies of its prototype, or the bodies that a definition above it
//! lists for its path in `instance_bodies`, the outermost such definition
//! first. A root definition's bodies, and a body that no definition lists,
//! are placed once at the identity.

use std::collections::BTreeSet;

use cadmpeg_ir::design::selection::{OccurrencePath, StepRef};
use cadmpeg_ir::ids::{BodyId, OccurrenceId};
use cadmpeg_ir::products::{NestedOverride, Occurrence, ProductDefinition, Storage};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;

use crate::reason::UnavailableReason;
use crate::{fast_map_with_capacity, FastMap};

/// Largest number of instances one document's enumeration produces.
// resource-cap: MAX_COMPARE_INSTANCES = N
const MAX_COMPARE_INSTANCES: usize = 1 << 20;

/// One placed instance of a body in the document.
pub(crate) struct PlacedInstance<'ir> {
    /// The placed body ID.
    pub(crate) body: &'ir BodyId,
    /// Occurrence IDs from the root to the prototype, empty for a root-owned
    /// or unlisted body.
    pub(crate) chain: Vec<&'ir OccurrenceId>,
    /// The composed occurrence placement `T(o₁) ∘ … ∘ T(oₙ)`, identity when
    /// `chain` is empty.
    pub(crate) placement: Transform,
}

/// Why instance enumeration could not complete.
#[derive(Debug, Clone)]
pub(crate) struct EnumerationFailure {
    pub(crate) reason: UnavailableReason,
    pub(crate) entity: Option<String>,
    pub(crate) message: &'static str,
}

/// Enumerate every placed body instance of `ir` in root-assembly source
/// order, or return why enumeration failed.
pub(crate) fn enumerate_instances<'ir>(
    ir: &'ir CadIr,
) -> Result<Vec<PlacedInstance<'ir>>, EnumerationFailure> {
    let model = &ir.model;
    let mut definitions: FastMap<&'ir str, &'ir ProductDefinition> =
        fast_map_with_capacity(model.product_definitions.len());
    for definition in model
        .product_definitions
        .iter()
        .filter(|definition| !matches!(definition.storage, Storage::External(_)))
    {
        definitions.insert(definition.id.as_str(), definition);
    }
    let mut occurrences: FastMap<&'ir str, &'ir Occurrence> =
        fast_map_with_capacity(model.occurrences.len());
    let absent = ir.rolled_back_occurrences();
    for occurrence in &model.occurrences {
        if absent.contains(&occurrence.id) {
            continue;
        }
        occurrences.insert(occurrence.id.as_str(), occurrence);
    }
    let bodies: FastMap<&'ir str, &'ir BodyId> = ir
        .geometry
        .bodies
        .iter()
        .map(|body| (body.id.as_str(), &body.id))
        .collect();
    let mut placed: Vec<PlacedInstance<'ir>> = Vec::new();
    let mut place = |body: &str,
                     chain: Vec<&'ir OccurrenceId>,
                     placement: Transform,
                     cause_entity: Option<&str>|
     -> Result<(), EnumerationFailure> {
        // A body the geometry does not hold places nothing.
        let Some(&key) = bodies.get(body) else {
            return Ok(());
        };
        if placed.len() >= MAX_COMPARE_INSTANCES {
            return Err(EnumerationFailure {
                reason: UnavailableReason::EvaluationWorkExhausted,
                entity: cause_entity
                    .map(str::to_owned)
                    .or_else(|| Some(key.as_str().to_owned())),
                message: "the assembly exceeds the maximum number of placed instances",
            });
        }
        placed.push(PlacedInstance {
            body: key,
            chain,
            placement,
        });
        Ok(())
    };
    let listed: BTreeSet<&str> = model
        .product_definitions
        .iter()
        .flat_map(|definition| {
            definition.bodies.iter().chain(
                definition
                    .instance_bodies
                    .iter()
                    .flat_map(|instance| &instance.bodies),
            )
        })
        .map(BodyId::as_str)
        .collect();
    for body in &ir.geometry.bodies {
        if !listed.contains(body.id.as_str()) {
            place(body.id.as_str(), Vec::new(), Transform::identity(), None)?;
        }
    }
    for root in model
        .product_definitions
        .iter()
        .filter(|definition| definition.is_root())
    {
        for body in &root.bodies {
            place(body.as_str(), Vec::new(), Transform::identity(), None)?;
        }
        // Each entry: the path of occurrences from `root`, and the composed
        // placement above the last one. Push children in reverse order so
        // `pop()` visits occurrences in source order.
        let mut pending: Vec<(Vec<&Occurrence>, Transform)> = owned(root, &occurrences)
            .into_iter()
            .rev()
            .map(|occurrence| (vec![occurrence], Transform::identity()))
            .collect();
        while let Some((path, above)) = pending.pop() {
            let last = path[path.len() - 1];
            if path[..path.len() - 1]
                .iter()
                .any(|earlier| earlier.id == last.id)
            {
                return Err(EnumerationFailure {
                    reason: UnavailableReason::PlacementOccurrenceChainBroken,
                    entity: Some(last.id.as_str().to_owned()),
                    message: "the occurrence chain cycles",
                });
            }
            if suppressed(&path) {
                continue;
            }
            let placement = above
                .compose(transform(&path))
                .map_err(|_| EnumerationFailure {
                    reason: UnavailableReason::PlacementNonFinite,
                    entity: Some(last.id.as_str().to_owned()),
                    message: "the occurrence chain does not compose to a finite placement",
                })?;
            let Some(prototype) = definitions.get(last.prototype.as_str()) else {
                continue;
            };
            if prototype.active == Some(false) {
                continue;
            }
            let chain: Vec<&OccurrenceId> = path.iter().map(|entry| &entry.id).collect();
            let shown = shown_bodies(root, &path, &definitions).unwrap_or(&prototype.bodies);
            for body in shown {
                place(
                    body.as_str(),
                    chain.clone(),
                    placement,
                    Some(last.id.as_str()),
                )?;
            }
            for child in owned(prototype, &occurrences).into_iter().rev() {
                let mut child_path = path.clone();
                child_path.push(child);
                pending.push((child_path, placement));
            }
        }
    }
    Ok(placed)
}

/// The occurrences `definition` owns, in its order.
fn owned<'ir>(
    definition: &'ir ProductDefinition,
    occurrences: &FastMap<&str, &'ir Occurrence>,
) -> Vec<&'ir Occurrence> {
    definition
        .occurrences
        .iter()
        .filter_map(|id| occurrences.get(id.as_str()).copied())
        .collect()
}

/// Whether `path` names the occurrences `members`, in order.
fn names(path: &OccurrencePath, members: &[&Occurrence]) -> bool {
    path.0.len() == members.len()
        && path.0.iter().zip(members).all(|(step, member)| {
            matches!(&step.occurrence, StepRef::Occurrence(id) if id == &member.id)
        })
}

/// What the outermost override above the last occurrence of `path` that
/// names it states in `stated`.
fn overridden<T>(path: &[&Occurrence], stated: impl Fn(&NestedOverride) -> Option<T>) -> Option<T> {
    let last = path.len() - 1;
    (0..last).find_map(|above| {
        path[above]
            .overrides
            .iter()
            .find(|entry| names(&entry.path, &path[above + 1..]))
            .and_then(&stated)
    })
}

/// The transform of the last occurrence of `path`, resolved through the
/// nested overrides of the occurrences above it.
fn transform(path: &[&Occurrence]) -> Transform {
    overridden(path, |entry| entry.transform)
        .or(path[path.len() - 1].transform)
        .unwrap_or_default()
}

/// Whether the last occurrence of `path` is suppressed, resolved through
/// the nested overrides of the occurrences above it.
fn suppressed(path: &[&Occurrence]) -> bool {
    overridden(path, |entry| entry.suppressed)
        .or(path[path.len() - 1].suppressed)
        .unwrap_or(false)
}

/// The bodies that `root` or a prototype above the last occurrence of
/// `path` lists for that instance, the outermost first.
fn shown_bodies<'ir>(
    root: &'ir ProductDefinition,
    path: &[&'ir Occurrence],
    definitions: &FastMap<&str, &'ir ProductDefinition>,
) -> Option<&'ir Vec<cadmpeg_ir::ids::BodyId>> {
    let owners = std::iter::once(Some(root)).chain(
        path[..path.len() - 1]
            .iter()
            .map(|occurrence| definitions.get(occurrence.prototype.as_str()).copied()),
    );
    owners.enumerate().find_map(|(depth, owner)| {
        owner?
            .instance_bodies
            .iter()
            .find(|instance| names(&instance.occurrence, &path[depth..]))
            .map(|instance| &instance.bodies)
    })
}

#[cfg(test)]
mod tests;
