// SPDX-License-Identifier: Apache-2.0
//! Appearance bindings of the faces whose color the topology states.

use std::collections::{HashMap, HashSet};

use cadmpeg_ir::appearance::{Appearance, AppearanceBinding, AppearanceTarget};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{AppearanceBindingId, AppearanceId};

/// Bind every face that has a color and no binding of its own.
///
/// The shared topology reader resolves color values that stand outside the
/// attribute roster of a face, and sets only the color of the face. One
/// appearance serves all faces of the same color.
pub(crate) fn bind(ir: &mut CadIr) {
    let bound: HashSet<_> = ir
        .model
        .appearance_bindings
        .iter()
        .filter(|binding| binding.target.state.is_none())
        .filter_map(|binding| match &binding.target.entity {
            AppearanceTarget::Face(face) => Some(face.clone()),
            _ => None,
        })
        .collect();
    let mut appearances: HashMap<[u64; 4], AppearanceId> = HashMap::new();
    for (index, face) in ir.geometry.faces.iter().enumerate() {
        let Some(color) = face.color.filter(|_| !bound.contains(&face.id)) else {
            continue;
        };
        let key = [color.r, color.g, color.b, color.a].map(|part| part.get().to_bits());
        let appearance = appearances.entry(key).or_insert_with(|| {
            let id = AppearanceId::compose(
                &cadmpeg_ir::identity_namespace!("sldprt", "appearance", "face-color"),
                index,
            );
            ir.model
                .appearances
                .push(Appearance::of_color(id.clone(), "face-color", color));
            id
        });
        ir.model.appearance_bindings.push(AppearanceBinding::new(
            AppearanceBindingId::compose(
                &cadmpeg_ir::identity_namespace!("sldprt", "appearance", "face-color-binding"),
                index,
            ),
            AppearanceTarget::Face(face.id.clone()),
            appearance.clone(),
        ));
    }
}

#[cfg(test)]
mod tests;
