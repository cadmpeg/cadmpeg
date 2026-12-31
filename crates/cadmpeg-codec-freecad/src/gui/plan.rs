// SPDX-License-Identifier: Apache-2.0
//! The appearances and bindings that a GUI transfer adds to the model.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{HashMap, HashSet};

use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::{Appearance, AppearanceBinding, AppearanceTarget};
use cadmpeg_ir::design::configuration::AppearancePrecedence;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{AppearanceBindingId, AppearanceId, IdentityKey};
use cadmpeg_ir::topology::Color;

#[derive(Default)]
pub(super) struct AppearancePlan {
    pub(super) body_updates: Vec<BodyUpdate>,
    pub(super) appearances: Vec<Appearance>,
    pub(super) bindings: Vec<AppearanceBinding>,
    pub(super) remove_appearances: HashSet<AppearanceId>,
}

pub(super) struct BodyUpdate {
    id: cadmpeg_ir::ids::BodyId,
    visible: Assignment<Option<bool>>,
    color: Option<Color>,
}

pub(super) fn push_body_update(
    plan: &mut AppearancePlan,
    id: &cadmpeg_ir::ids::BodyId,
    visible: Assignment<Option<bool>>,
    color: Result<Option<Color>, CodecError>,
) -> Result<(), CodecError> {
    let id = id.clone();
    let color = color?;
    plan.body_updates.push(BodyUpdate { id, visible, color });
    Ok(())
}

pub(super) enum Assignment<T> {
    Keep,
    Set(T),
}

impl AppearancePlan {
    pub(super) fn bind(
        &mut self,
        id: AppearanceBindingId,
        target: AppearanceTarget,
        appearance: &AppearanceId,
        object_id: &str,
    ) {
        self.bindings.push(AppearanceBinding {
            source_entity_id: Some(object_id.to_owned()),
            ..AppearanceBinding::new(id, target, appearance.clone())
        });
    }

    pub(super) fn bind_outer(
        &mut self,
        id: AppearanceBindingId,
        target: AppearanceTarget,
        appearance: &AppearanceId,
        object_id: &str,
    ) {
        self.bindings.push(AppearanceBinding {
            precedence: Some(AppearancePrecedence::Outer),
            source_entity_id: Some(object_id.to_owned()),
            ..AppearanceBinding::new(id, target, appearance.clone())
        });
    }

    pub(super) fn apply(self, ir: &mut CadIr) {
        if !self.body_updates.is_empty() {
            let mut bodies = ir
                .geometry
                .bodies
                .iter_mut()
                .rev()
                .map(|body| (body.id.clone(), body))
                .collect::<HashMap<_, _>>();
            for update in self.body_updates {
                let Some(body) = bodies.get_mut(&update.id) else {
                    continue;
                };
                if let Assignment::Set(visible) = update.visible {
                    body.visible = visible;
                }
                body.color = update.color;
            }
        }
        ir.model
            .appearance_bindings
            .retain(|binding| !self.remove_appearances.contains(&binding.appearance));
        ir.model
            .appearances
            .retain(|appearance| !self.remove_appearances.contains(&appearance.id));
        ir.model.appearances.extend(self.appearances);
        ir.model.appearance_bindings.extend(self.bindings);
    }
}

pub(super) struct Retired {
    bindings_of: HashMap<AppearanceId, usize>,
    ids: HashSet<AppearanceId>,
    bindings: usize,
}

impl Retired {
    pub(super) fn of(plan: &AppearancePlan) -> Self {
        let mut bindings_of = HashMap::<AppearanceId, usize>::new();
        for binding in &plan.bindings {
            if let Some(count) = bindings_of.get_mut(&binding.appearance) {
                if let Some(next) = count.checked_add(1) {
                    *count = next;
                }
            } else {
                bindings_of.insert(binding.appearance.clone(), 1);
            }
        }
        Self {
            bindings_of,
            ids: HashSet::new(),
            bindings: 0,
        }
    }

    pub(super) fn retire(&mut self, id: AppearanceId) {
        let bindings = self.bindings_of.get(&id).copied().unwrap_or(0);
        if self.ids.insert(id) {
            if let Some(next) = self.bindings.checked_add(bindings) {
                self.bindings = next;
            }
        }
    }

    pub(super) fn live_bindings(&self, plan: &AppearancePlan) -> usize {
        if plan.bindings.len() >= self.bindings {
            plan.bindings.len().abs_diff(self.bindings)
        } else {
            0
        }
    }

    pub(super) fn apply(self, plan: &mut AppearancePlan) {
        if !self.ids.is_empty() {
            plan.bindings
                .retain(|binding| !self.ids.contains(&binding.appearance));
            plan.appearances
                .retain(|appearance| !self.ids.contains(&appearance.id));
        }
        plan.remove_appearances.extend(self.ids);
    }
}

const OBJECT_PREFIX: &str = "fcstd:appearance:object#";
const EDGE_PREFIX: &str = "fcstd:appearance:edge#";
const VERTEX_PREFIX: &str = "fcstd:appearance:vertex#";
const FACE_PREFIX: &str = "fcstd:appearance:face#";
const SHAPE_MATERIAL_PREFIX: &str = "fcstd:appearance:shape-material#";
const TIP_MATERIAL_PREFIX: &str = "fcstd:appearance:tip-material#";
const FACE_LIST_PREFIXES: [&str; 3] = [SHAPE_MATERIAL_PREFIX, FACE_PREFIX, TIP_MATERIAL_PREFIX];

pub(super) fn provider_identity_key(name: &str) -> IdentityKey {
    IdentityKey::encode_segment(name)
}

fn minted(prefix: &str, provider: &IdentityKey) -> Result<AppearanceId, CodecError> {
    AppearanceId::mint(format!("{prefix}{provider}")).map_err(CodecError::malformed)
}

fn minted_indexed(
    prefix: &str,
    provider: &IdentityKey,
    number: usize,
) -> Result<AppearanceId, CodecError> {
    AppearanceId::mint(format!("{prefix}{provider}:{number}")).map_err(CodecError::malformed)
}

pub(super) fn object_appearance_id(provider: &IdentityKey) -> Result<AppearanceId, CodecError> {
    minted(OBJECT_PREFIX, provider)
}

pub(super) fn edge_appearance_id(provider: &IdentityKey) -> Result<AppearanceId, CodecError> {
    minted(EDGE_PREFIX, provider)
}

pub(super) fn vertex_appearance_id(provider: &IdentityKey) -> Result<AppearanceId, CodecError> {
    minted(VERTEX_PREFIX, provider)
}

pub(super) fn topology_appearance_id(
    kind: super::subelements::Subelement,
    provider: &IdentityKey,
    index: usize,
) -> Result<AppearanceId, CodecError> {
    let prefix = match kind {
        super::subelements::Subelement::Face => FACE_PREFIX,
        super::subelements::Subelement::Edge => EDGE_PREFIX,
        super::subelements::Subelement::Vertex => VERTEX_PREFIX,
    };
    let ordinal = index
        .checked_add(1)
        .ok_or_else(|| CodecError::Malformed("GUI appearance index overflows".into()))?;
    minted_indexed(prefix, provider, ordinal)
}

pub(super) fn shape_material_appearance_id(
    provider: &IdentityKey,
    index: usize,
) -> Result<AppearanceId, CodecError> {
    let ordinal = index
        .checked_add(1)
        .ok_or_else(|| CodecError::Malformed("GUI shape material index overflows".into()))?;
    minted_indexed(SHAPE_MATERIAL_PREFIX, provider, ordinal)
}

pub(super) fn tip_material_appearance_id(
    provider: &IdentityKey,
    index: usize,
) -> Result<AppearanceId, CodecError> {
    let ordinal = index
        .checked_add(1)
        .ok_or_else(|| CodecError::Malformed("GUI tip material index overflows".into()))?;
    minted_indexed(TIP_MATERIAL_PREFIX, provider, ordinal)
}

pub(super) fn shape_appearance_provider(id: &AppearanceId) -> Option<&str> {
    let id = id.as_str();
    id.strip_prefix(OBJECT_PREFIX).or_else(|| {
        FACE_LIST_PREFIXES
            .iter()
            .find_map(|list| id.strip_prefix(list))?
            .rsplit_once(':')
            .map(|(provider, _)| provider)
    })
}

pub(super) fn binding_id(text: std::fmt::Arguments<'_>) -> Result<AppearanceBindingId, CodecError> {
    AppearanceBindingId::mint(text.to_string()).map_err(CodecError::malformed)
}

#[derive(Clone, Copy)]
pub(super) struct PlanStart {
    pub(super) appearances: usize,
    pub(super) bindings: usize,
}
