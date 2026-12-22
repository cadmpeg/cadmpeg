// SPDX-License-Identifier: Apache-2.0
//! Appearance records that state only what a test reads.

use cadmpeg_ir::appearance::{Appearance, AppearanceBinding, AppearanceTarget};
use cadmpeg_ir::ids::AppearanceId;
use cadmpeg_ir::topology::Color;

/// An appearance with no asset, schema, property or texture.
pub(crate) fn bare_appearance(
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
pub(crate) fn bare_binding(
    id: &str,
    target: AppearanceTarget,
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
