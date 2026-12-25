// SPDX-License-Identifier: Apache-2.0
//! The appearances and bindings that a GUI transfer adds to the model.

use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::{Appearance, AppearanceBinding, AppearanceTarget};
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
    /// Adds the binding `id` of `appearance` to `target`, as `object_id` states it.
    pub(super) fn bind(
        &mut self,
        id: AppearanceBindingId,
        target: AppearanceTarget,
        appearance: &AppearanceId,
        object_id: &str,
    ) {
        self.bindings.push(AppearanceBinding {
            id,
            target: target.into(),
            appearance: appearance.clone(),
            precedence: None,
            source_entity_id: Some(object_id.to_owned()),
            visible: None,
            channels: BTreeMap::new(),
            native_ref: None,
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

/// Object appearances that single-material shape appearances replace. Retiring
/// an appearance takes its definition and every binding of it out of the plan,
/// as if they were removed at that point; [`Retired::live_bindings`] counts the
/// plan's bindings that way, and [`Retired::apply`] removes them all in one pass.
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
                *count += 1;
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
            self.bindings += bindings;
        }
    }

    pub(super) fn live_bindings(&self, plan: &AppearancePlan) -> usize {
        plan.bindings.len() - self.bindings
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

/// The admitted native provider identity is the source of every neutral
/// appearance key. The persisted display name remains separate so names such
/// as `A B`, `#`, and the empty string remain legal source values.
pub(super) fn provider_identity_key(name: &str) -> IdentityKey {
    IdentityKey::encode_segment(name)
}

pub(super) fn object_appearance_id(provider: &IdentityKey) -> Result<AppearanceId, CodecError> {
    AppearanceId::mint(format!("fcstd:appearance:object#{provider}")).map_err(CodecError::malformed)
}

pub(super) fn edge_appearance_id(provider: &IdentityKey) -> Result<AppearanceId, CodecError> {
    AppearanceId::mint(format!("fcstd:appearance:edge#{provider}")).map_err(CodecError::malformed)
}

pub(super) fn vertex_appearance_id(provider: &IdentityKey) -> Result<AppearanceId, CodecError> {
    AppearanceId::mint(format!("fcstd:appearance:vertex#{provider}")).map_err(CodecError::malformed)
}

pub(super) fn shape_material_appearance_id(
    provider: &IdentityKey,
    index: usize,
) -> Result<AppearanceId, CodecError> {
    AppearanceId::mint(format!(
        "fcstd:appearance:shape-material#{provider}:{}",
        index + 1
    ))
    .map_err(CodecError::malformed)
}

/// The appearance of material `index` of a Tip on the faces of the Body
/// `provider`.
pub(super) fn tip_material_appearance_id(
    provider: &IdentityKey,
    index: usize,
) -> Result<AppearanceId, CodecError> {
    AppearanceId::mint(format!(
        "fcstd:appearance:tip-material#{provider}:{}",
        index + 1
    ))
    .map_err(CodecError::malformed)
}

pub(super) fn binding_id(text: std::fmt::Arguments<'_>) -> Result<AppearanceBindingId, CodecError> {
    AppearanceBindingId::mint(text.to_string()).map_err(CodecError::malformed)
}

/// The lengths of a plan's appearances and bindings where a provider's
/// transfer starts.
#[derive(Clone, Copy)]
pub(super) struct PlanStart {
    pub(super) appearances: usize,
    pub(super) bindings: usize,
}
