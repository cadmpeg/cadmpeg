// SPDX-License-Identifier: Apache-2.0
//! Enumerating every placed instance of a document's bodies from its root
//! product definitions.
//!
//! An instance is a path of occurrences from a root definition, in the current
//! state of the document ([`CadIr::current_products`]). Its placement is
//! `T(o₁) ∘ … ∘ T(oₙ)`. `T(oⱼ)` is the identity where the document states
//! none. An instance that is absent is not enumerated. A root definition's bodies,
//! and a body that no definition lists, are placed once at the identity.

use std::collections::{BTreeMap, BTreeSet};

use crate::design::scope::DesignScope;
use crate::document::CadIr;
use crate::document::Model;
use crate::ids::{BodyId, OccurrenceId, ProductDefinitionId};
use crate::products::{Occurrence, ProductDefinition, Storage};
use crate::queries::{Placement, Shows};
use crate::transform::Transform;

/// The most occurrence paths and the most placed bodies that a walk of an
/// assembly visits. A few definitions that each place the next one twice have
/// more paths than any walk can finish.
// resource-cap: MAX_PLACED_INSTANCES = N
pub const MAX_PLACED_INSTANCES: usize = 1 << 20;

/// One instance of a body.
pub struct PlacedInstance<'ir> {
    /// The shown body.
    pub body: &'ir BodyId,
    /// The occurrences from the root definition to the body.
    pub chain: Vec<&'ir OccurrenceId>,
    /// The place of the instance in the document.
    pub placement: Transform,
}

/// One instance of a definition: a root definition, or a component.
#[derive(Clone, Copy)]
pub struct PlacedDefinition<'path, 'ir> {
    /// The occurrences from the root definition to the instance; empty for
    /// the root definition.
    pub chain: &'path [&'ir Occurrence],
    /// The placed definition.
    pub definition: &'ir ProductDefinitionId,
    /// The place of the instance in the document.
    pub placement: Transform,
    /// Whether the document holds the content of the definition. The content
    /// of a definition of another file is not in it.
    pub held: bool,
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

/// The shown bodies and definitions of a document, each at its place.
#[derive(Debug, Clone, Default)]
pub struct Placements {
    /// Every shown instance of a body, in the order of the occurrences.
    pub bodies: Vec<(BodyId, Transform)>,
    /// Every shown instance of a definition, the root definitions first.
    pub definitions: Vec<(ProductDefinitionId, Transform)>,
}

/// The placed bodies and definitions of a document.
///
/// # Errors
///
/// Refuses a placement that does not resolve.
pub fn placements(ir: &CadIr) -> Result<Placements, PlacementRefusal> {
    let mut definitions = Vec::new();
    let bodies = placed_instances(ir, &mut |placed| {
        if placed.held {
            definitions.push((placed.definition.clone(), placed.placement));
        }
    })
    .map_err(|failure| failure.refusal)?
    .into_iter()
    .map(|instance| (instance.body.clone(), instance.placement))
    .collect();
    Ok(Placements {
        bodies,
        definitions,
    })
}

/// Every placed instance of a body. `visit_definition` sees each shown
/// instance of a definition, an outer one before those inside it.
///
/// # Errors
///
/// Refuses a placement that does not resolve.
pub fn placed_instances<'ir>(
    ir: &'ir CadIr,
    visit_definition: &mut dyn FnMut(PlacedDefinition<'_, 'ir>),
) -> Result<Vec<PlacedInstance<'ir>>, EnumerationFailure> {
    let model = &ir.model;
    let bodies: BTreeMap<&'ir str, &'ir BodyId> = ir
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
        let Some(&key) = bodies.get(body) else {
            return Ok(());
        };
        if placed.len() >= MAX_PLACED_INSTANCES {
            return Err(EnumerationFailure {
                refusal: PlacementRefusal::TooMany,
                entity: cause_entity
                    .map(str::to_owned)
                    .or_else(|| Some(key.as_str().to_owned())),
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
        .flat_map(ProductDefinition::listed_bodies)
        .map(BodyId::as_str)
        .collect();
    for body in &ir.geometry.bodies {
        if !listed.contains(body.id.as_str()) {
            place(body.id.as_str(), Vec::new(), Transform::identity(), None)?;
        }
    }
    let mut walked = 0_usize;
    let products = ir.current_products();
    for root in (products.tops.iter())
        .map(|&top| &products.definitions[top])
        .filter(|top| top.record.is_root())
    {
        visit_definition(PlacedDefinition {
            chain: &[],
            definition: &root.record.id,
            placement: Transform::identity(),
            held: true,
        });
        for body in root.bodies {
            place(body.as_str(), Vec::new(), Transform::identity(), None)?;
        }
        let mut pending: Vec<_> = (root.occurrences.iter().rev())
            .map(|held| (Vec::new(), held, Transform::identity()))
            .collect();
        while let Some((mut path, held, above)) = pending.pop() {
            let refused = |refusal| EnumerationFailure {
                refusal,
                entity: Some(held.record.id.as_str().to_owned()),
            };
            walked += 1;
            if walked > MAX_PLACED_INSTANCES {
                return Err(refused(PlacementRefusal::TooMany));
            }
            let child = match held.shows {
                Shows::Nothing(_) => continue,
                Shows::Cyclic => return Err(refused(PlacementRefusal::Cycle)),
                Shows::Unheld => None,
                Shows::Definition(child) => Some(&products.definitions[child])
                    .filter(|child| !matches!(child.record.storage, Storage::External(_))),
            };
            let step = match held.placement {
                Placement::At(step) => step,
                Placement::Unstated => Transform::identity(),
            };
            let placement = above
                .compose(step)
                .map_err(|_| refused(PlacementRefusal::NonFinite))?;
            path.push(held.record);
            visit_definition(PlacedDefinition {
                chain: &path,
                definition: held.prototype,
                placement,
                held: child.is_some(),
            });
            let Some(child) = child else {
                continue;
            };
            let chain: Vec<&OccurrenceId> = path.iter().map(|entry| &entry.id).collect();
            for body in child.bodies {
                place(
                    body.as_str(),
                    chain.clone(),
                    placement,
                    Some(held.record.id.as_str()),
                )?;
            }
            for below in child.occurrences.iter().rev() {
                pending.push((path.clone(), below, placement));
            }
        }
    }
    Ok(placed)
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
