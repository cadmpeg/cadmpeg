// SPDX-License-Identifier: Apache-2.0
//! Appearance records that state only what a test reads.

use cadmpeg_ir::appearance::{Appearance, AppearanceBinding, AppearanceTarget};
use cadmpeg_ir::design::selection::{OccurrencePath, PathStep, StepRef};
use cadmpeg_ir::display::DisplayIndex;
use cadmpeg_ir::ids::{AppearanceId, Identity, OccurrenceId};
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::topology::Color;
use cadmpeg_ir::CadIr;

/// An appearance with no asset, schema, property or texture.
#[must_use]
pub fn bare_appearance(
    id: AppearanceId,
    name: Option<&str>,
    base_color: Option<Color>,
) -> Appearance {
    Appearance {
        id,
        name: name.map(str::to_owned),
        asset_guid: None,
        library_id: None,
        visual_guid: None,
        physical_token: None,
        schema: None,
        category: None,
        base_color,
        properties: std::collections::BTreeMap::new(),
        textures: Vec::new(),
    }
}

/// A binding of `appearance` to `target` that states nothing else.
#[track_caller]
#[must_use]
pub fn bare_binding(
    id: &str,
    target: impl Into<InstanceTarget<AppearanceTarget>>,
    appearance: AppearanceId,
) -> AppearanceBinding {
    AppearanceBinding {
        id: id.try_into().expect("valid identity"),
        target: target.into(),
        appearance,
        precedence: None,
        source_entity_id: None,
        visible: None,
        channels: std::collections::BTreeMap::new(),
        native_ref: None,
    }
}

/// `entity` in one placed instance of its definition.
#[must_use]
pub fn in_one_instance(entity: AppearanceTarget) -> InstanceTarget<AppearanceTarget> {
    let occurrence = OccurrenceId::mint("test:model:occurrence#one").expect("valid identity");
    InstanceTarget {
        path: Some(OccurrencePath(vec![PathStep {
            occurrence: StepRef::Occurrence(occurrence),
            configuration: None,
        }])),
        ..entity.into()
    }
}

/// Appends the bare appearance `test:model:appearance#<name>` of `color` and
/// its binding `test:model:appearance-binding#<name>` to `target`, and returns
/// the binding.
pub fn bind_color<'a>(
    ir: &'a mut CadIr,
    target: impl Into<InstanceTarget<AppearanceTarget>>,
    name: &str,
    color: Option<Color>,
) -> &'a mut AppearanceBinding {
    let appearance =
        AppearanceId::mint(format!("test:model:appearance#{name}")).expect("valid identity");
    ir.model
        .appearances
        .push(bare_appearance(appearance.clone(), Some(name), color));
    let bindings = &mut ir.model.appearance_bindings;
    bindings.push(bare_binding(
        &format!("test:model:appearance-binding#{name}"),
        target,
        appearance,
    ));
    bindings.last_mut().expect("the binding pushed above")
}

/// The colour that the body or the face `id` of `ir` shows, whether the record
/// or a binding states it.
#[must_use]
pub fn shown_color(ir: &CadIr, id: &impl AsRef<Identity>) -> Option<Color> {
    DisplayIndex::of(ir).color(id)
}

/// The colour that the record or a binding states on the face `id` itself.
#[must_use]
pub fn stated_color(ir: &CadIr, id: &impl AsRef<Identity>) -> Option<Color> {
    DisplayIndex::of(ir).stated(id)?.color
}
