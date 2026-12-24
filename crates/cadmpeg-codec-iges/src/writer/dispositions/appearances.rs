//! What the semantic writer does with each appearance and appearance binding
//! (cadir-v11.md §3.4 and the Appearances paragraph of §8): a record is
//! written when the written file states it, and every other record is charged
//! by id with its reason.
//!
//! A written Directory entry states the red, green, and blue of the colour of
//! the body or the face that its entity carries, and no opacity, and the blank
//! status of the body. A binding of the whole of a body, a face, or a
//! definition is written when every entity that carries it, or a body of the
//! definition, states the red, green, and blue of its appearance; its source
//! identity, object type, and channels are the source's names for the target
//! that the written entity restates. An appearance is written when a written
//! entity that carries a target of one of its bindings states its red, green,
//! and blue, it states only an opaque colour and a name, and a written Type
//! 314 states its name.
//!
//! An appearance that loses several facts is charged once with every reason.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::appearance::{Appearance, AppearanceBinding, AppearanceTarget};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::CadIr;

use super::Presented;
use crate::loss::IgesLossCode;
use crate::writer::Synthesis;

const BINDING_PATH: &str =
    "that bind through an occurrence path or in one state, which IGES does not state";
const BINDING_UNRESOLVED: &str =
    "whose target is no record of the document, which the semantic writer does not apply";
pub(super) const BINDING_TARGET: &str =
    "that bind a record other than a body, a face, or a definition, whose colour the semantic \
     writer does not write";
const BINDING_UNWRITTEN: &str = "whose body or face no written entity carries";
const BINDING_FIELDS: &str = "that state a precedence or a visibility that IGES does not state";
const BINDING_NO_COLOR: &str = "whose appearance states no colour";
pub(super) const BINDING_COLOR: &str =
    "whose body or face a written Directory entry states with a colour \
                             other than that of the appearance";
pub(super) const APPEARANCE_UNUSED: &str =
    "whose colour no written body or face that one of their bindings names states";
const APPEARANCE_CONTENT: &str = "that state an identity, a category, a schema, properties, or \
                                  textures that IGES does not state";
const APPEARANCE_OPACITY: &str =
    "whose colour states an opacity, which a Directory colour does not state";
const APPEARANCE_NAME: &str = "whose name no written colour definition states";

/// The schema of the appearances the IGES decoder states.
const IGES_SCHEMA: &str = "IGES color";

/// The appearances and the appearance bindings the written file does not
/// state, each with its reasons, by id.
#[derive(Default)]
pub(in crate::writer) struct AppearanceDrops {
    pub(in crate::writer) appearances: BTreeMap<String, String>,
    pub(in crate::writer) bindings: BTreeMap<String, String>,
}

impl AppearanceDrops {
    pub(in crate::writer) fn of(ir: &CadIr, synthesis: &Synthesis) -> Self {
        let appearances = ir
            .model
            .appearances
            .iter()
            .map(|appearance| (appearance.id.as_str(), appearance))
            .collect::<BTreeMap<_, _>>();
        let mut bodies = BTreeMap::<_, Vec<_>>::new();
        let mut faces = BTreeMap::<_, Vec<_>>::new();
        for presented in synthesis.presented.values() {
            if let Some(body) = &presented.body {
                bodies
                    .entry(synthesis.source_body(body))
                    .or_default()
                    .push(presented);
            }
            if let Some(face) = &presented.face {
                faces.entry(face).or_default().push(presented);
            }
        }
        let definitions = ir
            .model
            .product_definitions
            .iter()
            .map(|definition| {
                let carrying = definition.bodies.iter().filter_map(|body| bodies.get(body));
                (&definition.id, carrying.flatten().copied().collect())
            })
            .collect::<BTreeMap<_, Vec<_>>>();
        let mut stated = BTreeSet::new();
        let mut drops = Self::default();
        for binding in &ir.model.appearance_bindings {
            let appearance = appearances.get(binding.appearance.as_str()).copied();
            let carrying = match &binding.target.entity {
                AppearanceTarget::Body(id) => Some(bodies.get(id).map_or(&[][..], Vec::as_slice)),
                AppearanceTarget::Face(id) => Some(faces.get(id).map_or(&[][..], Vec::as_slice)),
                AppearanceTarget::Definition(id) => {
                    Some(definitions.get(id).map_or(&[][..], Vec::as_slice))
                }
                _ => None,
            };
            let color = appearance
                .and_then(|a| a.base_color)
                .and_then(super::opaque);
            if holds_everywhere(binding)
                && color.is_some()
                && carrying.is_some_and(|items| items.iter().any(|p| p.color == color))
            {
                stated.insert(binding.appearance.as_str());
            }
            if let Some(reason) = binding_drop(binding, appearance, carrying) {
                drops
                    .bindings
                    .insert(binding.id.as_str().to_owned(), reason.to_owned());
            }
        }
        let named = synthesis
            .entities
            .iter()
            .filter(|entity| entity.type_code == 314)
            .flat_map(|entity| entity.restates.iter().map(String::as_str))
            .collect::<BTreeSet<_>>();
        for appearance in &ir.model.appearances {
            let id = appearance.id.as_str();
            let reasons = if stated.contains(id) {
                [
                    (states_more_than_a_colour(appearance), APPEARANCE_CONTENT),
                    (
                        appearance.base_color.is_some_and(|color| color.a() != 1.0),
                        APPEARANCE_OPACITY,
                    ),
                    (
                        appearance.name.is_some() && !named.contains(id),
                        APPEARANCE_NAME,
                    ),
                ]
                .into_iter()
                .filter_map(|(lost, reason)| lost.then_some(reason))
                .collect::<Vec<_>>()
            } else {
                vec![APPEARANCE_UNUSED]
            };
            if !reasons.is_empty() {
                drops
                    .appearances
                    .insert(id.to_owned(), reasons.join(", and "));
            }
        }
        drops
    }

    /// One loss for each arena and reason, naming every record it charges.
    pub(in crate::writer) fn losses(&self) -> Vec<LossNote> {
        let mut losses = Vec::new();
        for (arena, drops) in [
            ("appearances", &self.appearances),
            ("appearance_bindings", &self.bindings),
        ] {
            let mut by_reason = BTreeMap::<&str, Vec<&str>>::new();
            for (id, reason) in drops {
                by_reason.entry(reason.as_str()).or_default().push(id);
            }
            for (reason, ids) in by_reason {
                losses.push(IgesLossCode::WriterAppearanceNotRepresented.note(format!(
                    "the IGES write does not state {} {arena} record(s) {reason}: {}",
                    ids.len(),
                    ids.join(", ")
                )));
            }
        }
        losses
    }
}

/// Whether `binding` names no instance and no state.
fn holds_everywhere(binding: &AppearanceBinding) -> bool {
    binding.target.path.is_none() && binding.target.state.is_none()
}

/// Why the written file does not state `binding`, or `None` when it does.
fn binding_drop(
    binding: &AppearanceBinding,
    appearance: Option<&Appearance>,
    carrying: Option<&[&Presented]>,
) -> Option<&'static str> {
    if !holds_everywhere(binding) {
        return Some(BINDING_PATH);
    }
    if binding.target.entity == AppearanceTarget::Unresolved {
        return Some(BINDING_UNRESOLVED);
    }
    let Some(carrying) = carrying else {
        return Some(BINDING_TARGET);
    };
    if carrying.is_empty() {
        return Some(BINDING_UNWRITTEN);
    }
    let on_a_body = matches!(binding.target.entity, AppearanceTarget::Body(_));
    if binding.precedence.is_some() || (binding.visible.is_some() && !on_a_body) {
        return Some(BINDING_FIELDS);
    }
    let Some(color) = appearance.and_then(|appearance| appearance.base_color) else {
        return Some(BINDING_NO_COLOR);
    };
    if carrying
        .iter()
        .any(|presented| presented.color != super::opaque(color))
    {
        return Some(BINDING_COLOR);
    }
    None
}

/// Whether `appearance` states more than a colour and a name.
fn states_more_than_a_colour(appearance: &Appearance) -> bool {
    appearance.asset_guid.is_some()
        || appearance.library_id.is_some()
        || appearance.visual_guid.is_some()
        || appearance.physical_token.is_some()
        || appearance.category.is_some()
        || !appearance.properties.is_empty()
        || !appearance.textures.is_empty()
        || appearance
            .schema
            .as_deref()
            .is_some_and(|schema| schema != IGES_SCHEMA)
}
