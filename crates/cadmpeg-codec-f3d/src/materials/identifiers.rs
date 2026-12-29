// SPDX-License-Identifier: Apache-2.0
//! Bindings to the identifiers of an appearance without a decoded look.

use std::collections::{BTreeSet, HashSet};

use cadmpeg_ir::appearance::AppearanceTarget;
use cadmpeg_ir::display::DisplayIndex;
use cadmpeg_ir::ids::AppearanceId;
use cadmpeg_ir::CadIr;

/// Removes the binding of each face to one of `placeholders` where the body of
/// the face shows a colour in an instance and the face states none, because the
/// binding would hide that colour.
pub(crate) fn uncover(ir: &mut CadIr, placeholders: &BTreeSet<AppearanceId>) {
    let binds = |appearance: &AppearanceId| placeholders.contains(appearance);
    if !ir.model.appearance_bindings.iter().any(|binding| {
        matches!(binding.target.entity, AppearanceTarget::Face(_)) && binds(&binding.appearance)
    }) {
        return;
    }
    let colored = ir
        .model
        .appearances
        .iter()
        .filter(|appearance| appearance.base_color.is_some())
        .map(|appearance| &appearance.id)
        .collect::<HashSet<_>>();
    let colored_bodies = ir
        .model
        .appearance_bindings
        .iter()
        .filter(|binding| colored.contains(&binding.appearance))
        .filter_map(|binding| match &binding.target.entity {
            AppearanceTarget::Body(body) => Some(body),
            _ => None,
        })
        .collect::<HashSet<_>>();
    let display = DisplayIndex::of(ir);
    let owners = ir.geometry.body_owners();
    let covered = ir
        .geometry
        .faces
        .iter()
        .filter(|face| face.color.is_none())
        .filter(|face| {
            owners
                .of_face(face)
                .is_some_and(|body| colored_bodies.contains(body) || display.color(body).is_some())
        })
        .map(|face| face.id.clone())
        .collect::<HashSet<_>>();
    ir.model.appearance_bindings.retain(|binding| {
        !matches!(&binding.target.entity, AppearanceTarget::Face(face) if covered.contains(face))
            || !placeholders.contains(&binding.appearance)
    });
}

#[cfg(test)]
mod tests;
