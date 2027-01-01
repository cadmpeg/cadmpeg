// SPDX-License-Identifier: Apache-2.0
//! Enumerating every placed instance of a document's bodies from its root
//! product definitions.
//!
//! An instance is a path of occurrences from a root definition, in the current
//! state of the document ([`CadIr::current_products`]). Its placement is
//! `T(o₁) ∘ … ∘ T(oₙ)`. Where the document states no `T(oⱼ)`, it states no
//! placement of the instance. A root definition's bodies, and a body that no
//! definition lists, are placed once at the identity.

use std::collections::{BTreeMap, BTreeSet};

use crate::design::scope::DesignScope;
use crate::document::CadIr;
use crate::document::Model;
use crate::ids::{BodyId, OccurrenceId, ProductDefinitionId};
use crate::products::{ProductDefinition, Storage};
use crate::queries::presence::Absence;
use crate::queries::{EditError, Placement, Shows};
use crate::transform::Transform;

/// The most occurrence paths and the most placed bodies that a walk of an
/// assembly visits. A few definitions that each place the next one twice have
/// more paths than any walk can finish.
// resource-cap: MAX_PLACED_INSTANCES = N
pub const MAX_PLACED_INSTANCES: usize = 1 << 20;

/// Where an instance is in the document.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Place<'ir> {
    /// At this placement.
    At(Transform),
    /// The document does not state it.
    Unstated {
        /// The outermost occurrence of the instance without a placement.
        occurrence: &'ir OccurrenceId,
        /// The placement of the instance if each occurrence without one were
        /// at the origin of its owner.
        from_origins: Transform,
    },
}

impl<'ir> Place<'ir> {
    /// The placement, with each occurrence that states none at the origin of
    /// its owner. The document does not state that origin: a caller says that
    /// it takes one.
    #[must_use]
    pub const fn or_from_origins(self) -> Transform {
        match self {
            Self::At(placement)
            | Self::Unstated {
                from_origins: placement,
                ..
            } => placement,
        }
    }

    /// The outermost occurrence without a placement.
    #[must_use]
    pub const fn unstated(self) -> Option<&'ir OccurrenceId> {
        match self {
            Self::At(_) => None,
            Self::Unstated { occurrence, .. } => Some(occurrence),
        }
    }
}

/// One instance of a body.
pub struct PlacedInstance<'ir> {
    /// The shown body.
    pub body: &'ir BodyId,
    /// The occurrences from the root definition to the body.
    pub chain: Vec<&'ir OccurrenceId>,
    /// The place of the instance in the document.
    pub placement: Place<'ir>,
}

/// One instance of a definition: a root definition, or a component.
#[derive(Clone, Copy)]
pub struct PlacedDefinition<'path, 'ir> {
    /// The occurrences from the root definition to the instance; empty for
    /// the root definition.
    pub chain: &'path [&'ir OccurrenceId],
    /// The placed definition.
    pub definition: &'ir ProductDefinitionId,
    /// The place of the instance in the document.
    pub placement: Place<'ir>,
    /// Whether no occurrence of the chain is hidden.
    pub visible: bool,
    /// Whether the source fixes the last occurrence in its owner; `None`
    /// where nothing states it.
    pub grounded: Option<bool>,
    /// Whether the document holds the content of the definition. The content
    /// of a definition of another file is not in it.
    pub held: bool,
}

/// What [`placed_instances`] finds on its way.
#[derive(Clone, Copy)]
pub enum Visited<'path, 'ir> {
    /// An instance of a definition.
    Placed(PlacedDefinition<'path, 'ir>),
    /// An occurrence that is out of the current product, with all that is
    /// inside it.
    Absent {
        /// The occurrences from the root definition to the one that is out.
        chain: &'path [&'ir OccurrenceId],
        /// The reason.
        absence: Absence,
    },
    /// A part of the current state that the document does not state in full:
    /// below `chain`, the values under it show.
    Unresolved {
        /// The occurrences from the root definition to the first instance
        /// that the reason holds for.
        chain: &'path [&'ir OccurrenceId],
        /// The reason.
        error: &'path EditError,
    },
}

/// Why the instances of a document do not resolve.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlacementRefusal {
    /// The document has more instances than the limit.
    TooMany,
    /// An occurrence contains itself.
    Cycle,
    /// The transforms of a chain do not compose to finite values.
    NonFinite,
}

impl PlacementRefusal {
    /// The refusal in words.
    #[must_use]
    pub const fn message(self) -> &'static str {
        match self {
            Self::TooMany => "the assembly exceeds the maximum number of placed instances",
            Self::Cycle => "the occurrence chain cycles",
            Self::NonFinite => "the occurrence chain does not compose to a finite placement",
        }
    }
}

/// A refusal and the record that causes it.
#[derive(Debug, Clone)]
pub struct EnumerationFailure {
    /// The reason.
    pub refusal: PlacementRefusal,
    /// The body or the occurrence.
    pub entity: Option<String>,
}

/// The bodies of a document that the walk has placed.
struct Placed<'ir> {
    held: BTreeMap<&'ir str, &'ir BodyId>,
    instances: Vec<PlacedInstance<'ir>>,
}

impl<'ir> Placed<'ir> {
    fn add(
        &mut self,
        bodies: &[BodyId],
        chain: &[&'ir OccurrenceId],
        placement: Place<'ir>,
    ) -> Result<(), EnumerationFailure> {
        for body in bodies {
            let Some(&body) = self.held.get(body.as_str()) else {
                continue;
            };
            if self.instances.len() >= MAX_PLACED_INSTANCES {
                let last = chain.last().map(|last| last.as_str());
                return Err(EnumerationFailure {
                    refusal: PlacementRefusal::TooMany,
                    entity: Some(last.unwrap_or(body.as_str()).to_owned()),
                });
            }
            self.instances.push(PlacedInstance {
                body,
                chain: chain.to_vec(),
                placement,
            });
        }
        Ok(())
    }
}

/// Every placed instance of a body in the current state of `ir`. `visit` sees
/// what the state leaves unresolved, and then each instance of a definition
/// and each absent occurrence, an outer one before those inside it.
///
/// # Errors
///
/// Refuses a placement that does not resolve.
pub fn placed_instances<'ir>(
    ir: &'ir CadIr,
    visit: &mut dyn FnMut(Visited<'_, 'ir>),
) -> Result<Vec<PlacedInstance<'ir>>, EnumerationFailure> {
    let origin = Place::At(Transform::identity());
    let bodies = &ir.geometry.bodies;
    let mut placed = Placed {
        held: (bodies.iter().map(|body| (body.id.as_str(), &body.id))).collect(),
        instances: Vec::new(),
    };
    let listed: BTreeSet<&BodyId> = ir
        .model
        .product_definitions
        .iter()
        .flat_map(ProductDefinition::listed_bodies)
        .collect();
    for body in bodies.iter().filter(|body| !listed.contains(&body.id)) {
        placed.add(std::slice::from_ref(&body.id), &[], origin)?;
    }
    let products = ir.current_products();
    for (chain, error) in &products.unresolved {
        visit(Visited::Unresolved { chain, error });
    }
    let mut walked = 0_usize;
    let mut chain: Vec<&OccurrenceId> = Vec::new();
    for root in (products.tops.iter())
        .map(|&top| &products.definitions[top])
        .filter(|top| top.stored.is_root())
    {
        chain.clear();
        visit(Visited::Placed(PlacedDefinition {
            chain: &chain,
            definition: &root.stored.id,
            placement: origin,
            visible: true,
            grounded: None,
            held: true,
        }));
        placed.add(root.bodies, &chain, origin)?;
        let children = root.occurrences.iter().rev();
        let mut pending: Vec<_> = children.map(|child| (0, child, origin, true)).collect();
        while let Some((depth, occurrence, above, shown)) = pending.pop() {
            let refused = |refusal| EnumerationFailure {
                refusal,
                entity: Some(occurrence.stored.id.as_str().to_owned()),
            };
            walked += 1;
            if walked > MAX_PLACED_INSTANCES {
                return Err(refused(PlacementRefusal::TooMany));
            }
            chain.truncate(depth);
            chain.push(&occurrence.stored.id);
            let child = match occurrence.shows {
                Shows::Nothing(absence) => {
                    visit(Visited::Absent {
                        chain: &chain,
                        absence,
                    });
                    continue;
                }
                Shows::Cyclic => return Err(refused(PlacementRefusal::Cycle)),
                Shows::Unheld => None,
                Shows::Definition(child) => Some(&products.definitions[child])
                    .filter(|child| !matches!(child.stored.storage, Storage::External(_))),
            };
            let compose = |step| {
                (above.or_from_origins().compose(step))
                    .map_err(|_| refused(PlacementRefusal::NonFinite))
            };
            let placement = match (occurrence.placement, above.unstated()) {
                (Placement::At(step), None) => Place::At(compose(step)?),
                (Placement::At(step), Some(unstated)) => Place::Unstated {
                    occurrence: unstated,
                    from_origins: compose(step)?,
                },
                (Placement::Unstated, unstated) => Place::Unstated {
                    occurrence: unstated.unwrap_or(&occurrence.stored.id),
                    from_origins: above.or_from_origins(),
                },
            };
            let visible = shown && occurrence.visible != Some(false);
            visit(Visited::Placed(PlacedDefinition {
                chain: &chain,
                definition: occurrence.prototype,
                placement,
                visible,
                grounded: occurrence.grounded,
                held: child.is_some(),
            }));
            let Some(child) = child else {
                continue;
            };
            placed.add(child.bodies, &chain, placement)?;
            let children = child.occurrences.iter().rev();
            pending.extend(children.map(|below| (depth + 1, below, placement, visible)));
        }
    }
    Ok(placed.instances)
}

pub(crate) fn placed_definitions(model: &Model) -> BTreeSet<&ProductDefinitionId> {
    model
        .occurrences
        .iter()
        .map(|occurrence| &occurrence.prototype)
        .collect()
}

/// The definitions at the top of `model`: those of its root file, or, in a
/// model without one, each unplaced definition that places others and a
/// definition that is alone in the model.
#[must_use]
pub fn top_definitions(model: &Model) -> Vec<&ProductDefinition> {
    let definitions = &model.product_definitions;
    let roots: Vec<_> = definitions.iter().filter(|top| top.is_root()).collect();
    if !roots.is_empty() {
        return roots;
    }
    unplaced_definitions(model)
        .filter(|top| !top.occurrences.is_empty() || definitions.len() == 1)
        .collect()
}

/// The definitions other than the root that no occurrence of `model`
/// places and that the document stores: each is a top-level definition of
/// its output (§3.4, Encode sets).
pub(crate) fn unplaced_definitions(model: &Model) -> impl Iterator<Item = &ProductDefinition> {
    let placed = placed_definitions(model);
    model.product_definitions.iter().filter(move |definition| {
        !definition.is_root()
            && !matches!(definition.storage, Storage::External(_))
            && !placed.contains(&definition.id)
    })
}

impl CadIr {
    /// The design scope a writer writes as the design of the document: the
    /// one scope, or of several that of a definition that no occurrence
    /// places, a root definition ([`ProductDefinition::is_root`]) before
    /// another, else that of a placed root definition. `None` where every
    /// scope of several is that of a placed component.
    ///
    /// [`ProductDefinition::is_root`]: crate::products::ProductDefinition::is_root
    #[must_use]
    pub fn root_scope(&self) -> Option<&DesignScope> {
        let scopes = match self.design.scopes.as_slice() {
            [] => return None,
            [only] => return Some(only),
            scopes => scopes,
        };
        let placed = placed_definitions(&self.model);
        let roots: BTreeSet<&ProductDefinitionId> = self
            .model
            .product_definitions
            .iter()
            .filter(|definition| definition.is_root())
            .map(|definition| &definition.id)
            .collect();
        scopes
            .iter()
            .map(|scope| {
                let definition = &scope.definition;
                (
                    (placed.contains(definition), !roots.contains(definition)),
                    scope,
                )
            })
            .filter(|(order, _)| *order != (true, true))
            .min_by_key(|(order, _)| *order)
            .map(|(_, scope)| scope)
    }
}
