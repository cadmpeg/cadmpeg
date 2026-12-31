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

use std::collections::{BTreeMap, BTreeSet};

use crate::design::scope::DesignScope;
use crate::document::CadIr;
use crate::document::Model;
use crate::ids::{BodyId, OccurrenceId, ProductDefinitionId};
use crate::products::{
    instance_bodies, selected_listed_content, InstanceState, Occurrence, ProductDefinition, Storage,
};
use crate::queries::presence::Presence;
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
    let mut definitions: BTreeMap<&'ir str, &'ir ProductDefinition> = BTreeMap::new();
    for definition in model
        .product_definitions
        .iter()
        .filter(|definition| !matches!(definition.storage, Storage::External(_)))
    {
        definitions.insert(definition.id.as_str(), definition);
    }
    let mut occurrences: BTreeMap<&'ir str, &'ir Occurrence> = BTreeMap::new();
    let presence = Presence::new(ir);
    for occurrence in &model.occurrences {
        occurrences.insert(occurrence.id.as_str(), occurrence);
    }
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
    for root in model
        .product_definitions
        .iter()
        .filter(|definition| definition.is_root())
    {
        visit_definition(PlacedDefinition {
            chain: &[],
            definition: &root.id,
            placement: Transform::identity(),
            held: true,
        });
        for body in &root.bodies {
            place(body.as_str(), Vec::new(), Transform::identity(), None)?;
        }
        let mut pending: Vec<(Vec<&Occurrence>, Transform)> = owned(root, &occurrences)
            .into_iter()
            .rev()
            .map(|occurrence| (vec![occurrence], Transform::identity()))
            .collect();
        while let Some((path, above)) = pending.pop() {
            let last = path[path.len() - 1];
            walked += 1;
            if walked > MAX_PLACED_INSTANCES {
                return Err(EnumerationFailure {
                    refusal: PlacementRefusal::TooMany,
                    entity: Some(last.id.as_str().to_owned()),
                });
            }
            if path[..path.len() - 1]
                .iter()
                .any(|earlier| earlier.id == last.id)
            {
                return Err(EnumerationFailure {
                    refusal: PlacementRefusal::Cycle,
                    entity: Some(last.id.as_str().to_owned()),
                });
            }
            if presence.absence(&path).is_some() {
                continue;
            }
            let placement = above
                .compose(InstanceState::of(&path).transform.unwrap_or_default())
                .map_err(|_| EnumerationFailure {
                    refusal: PlacementRefusal::NonFinite,
                    entity: Some(last.id.as_str().to_owned()),
                })?;
            let prototype = definitions.get(last.prototype.as_str());
            visit_definition(PlacedDefinition {
                chain: &path,
                definition: &last.prototype,
                placement,
                held: prototype.is_some(),
            });
            let Some(prototype) = prototype else {
                continue;
            };
            let chain: Vec<&OccurrenceId> = path.iter().map(|entry| &entry.id).collect();
            let override_bodies =
                instance_bodies(root, &path, |id| definitions.get(id.as_str()).copied());
            let listed = selected_listed_content(prototype, last);
            let shown = override_bodies.unwrap_or(&prototype.bodies);
            for body in shown {
                if override_bodies.is_none()
                    && listed.is_some_and(|content| !content.bodies.contains(body))
                {
                    continue;
                }
                place(
                    body.as_str(),
                    chain.clone(),
                    placement,
                    Some(last.id.as_str()),
                )?;
            }
            for child in owned(prototype, &occurrences).into_iter().rev() {
                if listed.is_some_and(|content| !content.occurrences.contains(&child.id)) {
                    continue;
                }
                let mut child_path = path.clone();
                child_path.push(child);
                pending.push((child_path, placement));
            }
        }
    }
    Ok(placed)
}

fn owned<'ir>(
    definition: &'ir ProductDefinition,
    occurrences: &BTreeMap<&str, &'ir Occurrence>,
) -> Vec<&'ir Occurrence> {
    definition
        .occurrences
        .iter()
        .filter_map(|id| occurrences.get(id.as_str()).copied())
        .collect()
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::design::nested_override::RepresentationRef;
    use crate::products::{ListedContent, Representation, RepresentationContent};

    fn non_blank(text: &str) -> cadmpeg_core::text::NonBlankString {
        cadmpeg_core::text::NonBlankString::new(text).unwrap()
    }

    #[test]
    fn placed_instances_restricts_bodies_to_listed_representation() {
        let mut ir = crate::examples::unit_cube().unwrap();
        let body_a = ir.geometry.bodies[0].id.clone();
        let mut body_b_val = ir.geometry.bodies[0].clone();
        let body_b = BodyId::mint("test:geometry:body#second").unwrap();
        body_b_val.id = body_b.clone();
        ir.geometry.bodies.push(body_b_val);

        let root_id = ProductDefinitionId::mint("test:model:product#root").unwrap();
        let studio_id = ProductDefinitionId::mint("test:model:product#studio").unwrap();
        let occ_a = OccurrenceId::mint("test:model:occurrence#a").unwrap();
        let occ_b = OccurrenceId::mint("test:model:occurrence#b").unwrap();

        let mut studio = ProductDefinition::new(studio_id.clone(), Storage::Embedded);
        studio.bodies = vec![body_a.clone(), body_b.clone()];
        studio.representations = Some(vec![
            Representation {
                content: Some(RepresentationContent::Listed(ListedContent {
                    bodies: vec![body_a.clone()],
                    ..ListedContent::new()
                })),
                ..Representation::new(non_blank("box"))
            },
            Representation {
                content: Some(RepresentationContent::Listed(ListedContent {
                    bodies: vec![body_b.clone()],
                    ..ListedContent::new()
                })),
                ..Representation::new(non_blank("cylinder"))
            },
        ]);

        let mut root = ProductDefinition::new(
            root_id,
            Storage::File {
                document: crate::provenance::ExternalDocument::default(),
                source: None,
            },
        );
        root.occurrences = vec![occ_a.clone(), occ_b.clone()];

        let mut first = Occurrence::new(occ_a.clone(), studio_id.clone(), None);
        first.representation = Some(RepresentationRef::Named(non_blank("box")));
        let mut second = Occurrence::new(
            occ_b.clone(),
            studio_id,
            Some(Transform::identity().with_translation(
                crate::scalar::FiniteVector3::new([0.04, 0.0, 0.0].into()).unwrap(),
            )),
        );
        second.representation = Some(RepresentationRef::Named(non_blank("cylinder")));

        ir.model.product_definitions = vec![root, studio];
        ir.model.occurrences = vec![first, second];

        let placed = placed_instances(&ir, &mut |_| {}).unwrap();
        let summary: Vec<_> = placed
            .iter()
            .map(|inst| {
                (
                    inst.chain.iter().map(|id| id.as_str()).collect::<Vec<_>>(),
                    inst.body.as_str(),
                )
            })
            .collect();
        assert_eq!(
            summary,
            vec![
                (vec!["test:model:occurrence#a"], body_a.as_str()),
                (vec!["test:model:occurrence#b"], body_b.as_str()),
            ]
        );
    }
}
