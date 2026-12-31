// SPDX-License-Identifier: Apache-2.0
//! Mapping of PRC `TextureDefinition` (`712`), `TextureApplication` (`711`),
//! and `TextureTransformation` (`713`) records into neutral CADIR
//! [`TextureRef`] entries.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeSet;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::appearance::{
    decompose_uv_linear, BumpMap, TextureAssetId, TextureMap2d, TextureRef,
};
use cadmpeg_ir::assets::AssetId;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Angle, FiniteReal};

use crate::loss::PrcLossCode;
use crate::model::common::{
    TRANS_HOMOGENEOUS, TRANS_NON_ORTHO, TRANS_NON_UNIFORM_SCALE, TRANS_ROTATE, TRANS_SCALE,
    TRANS_TRANSLATE,
};
use crate::model::globals::{MaterialEntry, TextureDefinition, TextureTransformation};

/// Maximum depth allowed when following chained `biased_next_texture_index`
/// texture applications.
// resource-cap: MAX_TEXTURE_CHAIN_DEPTH = 1
const MAX_TEXTURE_CHAIN_DEPTH: usize = 32;

/// Orthogonality tolerance passed to `decompose_uv_linear`.
const UV_SHEAR_TOLERANCE: f64 = 1.0e-6;

/// Texture mapping attribute bits (ISO 14739-1).
const ATTR_DIFFUSE: u32 = 0x001;
const ATTR_BUMP: u32 = 0x002;
const ATTR_OPACITY: u32 = 0x004;
const ATTR_SPHERICAL_REFLECTION: u32 = 0x008;
const ATTR_CUBICAL_REFLECTION: u32 = 0x010;
const ATTR_REFRACTION: u32 = 0x020;
const ATTR_SPECULAR: u32 = 0x040;
const ATTR_AMBIENT: u32 = 0x080;
const ATTR_EMISSION: u32 = 0x100;

/// Maps `TextureDefinition.mapping_attributes` bitmask into canonical CADIR
/// shader slot names. When the mask is zero, defaults to `"generic_diffuse"`.
fn mapping_slot_names(mask: u32) -> Vec<&'static str> {
    if mask == 0 {
        return vec!["generic_diffuse"];
    }
    let mut out = Vec::new();
    for (bit, name) in [
        (ATTR_DIFFUSE, "generic_diffuse"),
        (ATTR_BUMP, "bump"),
        (ATTR_OPACITY, "opacity"),
        (ATTR_SPHERICAL_REFLECTION, "spherical_reflection"),
        (ATTR_CUBICAL_REFLECTION, "cubical_reflection"),
        (ATTR_REFRACTION, "refraction"),
        (ATTR_SPECULAR, "specular"),
        (ATTR_AMBIENT, "ambient"),
        (ATTR_EMISSION, "emission"),
    ] {
        if (mask & bit) != 0 {
            out.push(name);
        }
    }
    if out.is_empty() {
        out.push("generic_diffuse");
    }
    out
}

/// Composes a PRC `TextureTransformation` (`713`) into a neutral
/// [`TextureMap2d`], applying `invert_s` / `invert_t` flips after the 2D
/// affine transformation.
fn compose_texture_transform(txf: Option<&TextureTransformation>) -> (TextureMap2d, bool, bool) {
    let mut map = TextureMap2d::new();
    let Some(txf) = txf else {
        return (map, false, false);
    };

    // Column-vector affine 2D transform: (u', v') = M * (u, v) + t.
    let mut u_col = [1.0_f64, 0.0_f64];
    let mut v_col = [0.0_f64, 1.0_f64];
    let mut offset = [0.0_f64, 0.0_f64];
    let mut has_homogeneous = false;

    if let Some(t2) = &txf.transform {
        let beh = t2.behavior;
        if (beh & TRANS_TRANSLATE) != 0 {
            if let Some([tx, ty]) = t2.translation {
                if tx.is_finite() && ty.is_finite() {
                    offset = [tx, ty];
                }
            }
        }
        if (beh & TRANS_NON_ORTHO) != 0 {
            if let Some([c0, c1]) = t2.non_ortho {
                if c0.iter().chain(c1.iter()).all(|v| v.is_finite()) {
                    u_col = c0;
                    v_col = c1;
                }
            }
        } else if (beh & TRANS_ROTATE) != 0 {
            if let Some([r0, r1]) = t2.rotation {
                if r0.iter().all(|v| v.is_finite()) {
                    u_col = r0;
                    // When only the X axis is encoded, R(90 deg) supplies Y.
                    v_col =
                        if r1[0].is_finite() && r1[1].is_finite() && (r1[0] != 0.0 || r1[1] != 0.0)
                        {
                            r1
                        } else {
                            [-r0[1], r0[0]]
                        };
                }
            }
        }
        if (beh & TRANS_NON_UNIFORM_SCALE) != 0 {
            if let Some([sx, sy]) = t2.non_uniform_scale {
                if sx.is_finite() && sy.is_finite() {
                    u_col = [u_col[0] * sx, u_col[1] * sx];
                    v_col = [v_col[0] * sy, v_col[1] * sy];
                }
            }
        } else if (beh & TRANS_SCALE) != 0 {
            if let Some(s) = t2.scale {
                if s.is_finite() {
                    u_col = [u_col[0] * s, u_col[1] * s];
                    v_col = [v_col[0] * s, v_col[1] * s];
                }
            }
        }
        if (beh & TRANS_HOMOGENEOUS) != 0 {
            has_homogeneous = true;
        }
    }

    if txf.invert_s {
        u_col[0] = -u_col[0];
        v_col[0] = -v_col[0];
        offset[0] = 1.0 - offset[0];
    }
    if txf.invert_t {
        u_col[1] = -u_col[1];
        v_col[1] = -v_col[1];
        offset[1] = 1.0 - offset[1];
    }

    let ([u_scale, v_scale], rotation, exact) =
        decompose_uv_linear(u_col, v_col, UV_SHEAR_TOLERANCE);
    map.u_offset = FiniteReal::new(offset[0]);
    map.v_offset = FiniteReal::new(offset[1]);
    map.u_scale = FiniteReal::new(u_scale);
    map.v_scale = FiniteReal::new(v_scale);
    map.rotation = Angle::new(rotation);
    (map, !exact, has_homogeneous)
}

fn wrap_mode_to_repeat(mode: i32) -> (Option<bool>, bool) {
    match mode {
        0 => (None, false),
        1 => (Some(true), false),
        2..=4 => (Some(false), false),
        5 => (Some(true), true),
        _ => (None, false),
    }
}

/// Resolves a `TextureApplication` chain starting at 0-based `start_mat_idx`
/// into CADIR [`TextureRef`] values plus summary mapping metadata.
/// Returns the references and the zero-based generic material they belong to.
pub(super) fn build_texture_refs(
    materials: &[MaterialEntry],
    texture_defs: &[TextureDefinition],
    picture_assets: &[Option<AssetId>],
    start_mat_idx: usize,
    losses: &mut Vec<LossNote>,
    label: &str,
) -> (Vec<TextureRef>, Option<usize>) {
    let mut refs = Vec::new();
    let mut base_mat_idx = None;
    let mut visited = BTreeSet::new();
    let mut cur_idx = Some(start_mat_idx);
    let mut depth: usize = 0;

    while let Some(mat_idx) = cur_idx {
        if depth >= MAX_TEXTURE_CHAIN_DEPTH {
            losses.push(PrcLossCode::TextureChainTruncated.note(format!(
                "{label} texture application chain exceeded limit {MAX_TEXTURE_CHAIN_DEPTH}"
            )));
            break;
        }
        if !visited.insert(mat_idx) {
            losses.push(PrcLossCode::TextureChainTruncated.note(format!(
                "{label} texture application chain contains a cycle at material index {mat_idx}"
            )));
            break;
        }
        let Some(MaterialEntry::TextureApp(app)) = materials.get(mat_idx) else {
            break;
        };
        if base_mat_idx.is_none() && app.biased_material_generic_index != 0 {
            if let Some(gm) = app
                .biased_material_generic_index
                .checked_sub(1)
                .and_then(|v| usize::try_from(v).ok())
            {
                if matches!(materials.get(gm), Some(MaterialEntry::Generic(_))) {
                    base_mat_idx = Some(gm);
                } else {
                    losses.push(PrcLossCode::StyleIndexUnresolved.note(format!(
                        "{label} references invalid generic material index {gm}"
                    )));
                }
            }
        }
        let tex_def = app
            .biased_texture_definition_index
            .checked_sub(1)
            .and_then(|v| usize::try_from(v).ok())
            .and_then(|idx| texture_defs.get(idx));
        let Some(tex_def) = tex_def else {
            losses.push(PrcLossCode::StyleIndexUnresolved.note(format!(
                "{label} references missing texture definition index {}",
                app.biased_texture_definition_index
            )));
            cur_idx = next_chain_index(app.biased_next_texture_index);
            depth = depth.checked_add(1).unwrap_or(MAX_TEXTURE_CHAIN_DEPTH);
            continue;
        };
        let asset_id = tex_def
            .biased_picture_index
            .checked_sub(1)
            .and_then(|v| usize::try_from(v).ok())
            .and_then(|idx| picture_assets.get(idx))
            .and_then(Option::as_ref);
        let Some(asset_id) = asset_id else {
            // A broken or missing picture drops only this texture layer while
            // preserving the owning material appearance.
            cur_idx = next_chain_index(app.biased_next_texture_index);
            depth = depth.checked_add(1).unwrap_or(MAX_TEXTURE_CHAIN_DEPTH);
            continue;
        };

        // Mapping type 1 uses the texture coordinates of the tessellation; the
        // others compute them from the surface or a projection.
        let stored = tex_def.mapping_type == 1;
        if !stored {
            losses.push(PrcLossCode::TextureMappingNotApplied.note(format!(
                "{label} computes texture coordinates (mapping type {}, operator {:?})",
                tex_def.mapping_type, tex_def.mapping_operator
            )));
        }
        if tex_def.texture_function > 2 {
            losses.push(PrcLossCode::TextureMappingNotApplied.note(format!(
                "{label} uses texture function {} without neutral blend/decal form",
                tex_def.texture_function
            )));
        }

        let (mut map, has_shear, has_homogeneous) =
            compose_texture_transform(tex_def.texture_transform.as_ref());
        if has_shear || has_homogeneous {
            losses.push(PrcLossCode::TextureTransformApproximated.note(format!(
                "{label} 2D texture transform has shear={has_shear} homogeneous={has_homogeneous}"
            )));
        }
        let (rep_u, mir_u) = wrap_mode_to_repeat(tex_def.wrapping_mode_s);
        let (rep_v, mir_v) = tex_def
            .wrapping_mode_t
            .map_or((None, false), wrap_mode_to_repeat);
        if mir_u || mir_v {
            losses.push(PrcLossCode::TextureMappingNotApplied.note(format!(
                "{label} uses mirrored repeat wrapping; mapped as plain repeat"
            )));
        }
        map.repeat_u = rep_u;
        map.repeat_v = rep_v;
        // The application counts coordinate sets from one; zero names none,
        // and the first set holds.
        let channel = app.biased_uv_coordinates_index.checked_sub(1);
        map.map_channel = channel;
        if stored {
            map.coordinates = NonBlankString::new(format!("uv{}", channel.unwrap_or(0)));
        }

        for slot in mapping_slot_names(tex_def.mapping_attributes) {
            let bump = (slot == "bump").then_some(BumpMap {
                normal_map: None,
                ..BumpMap::new()
            });
            refs.push(TextureRef {
                bump,
                ..TextureRef::new(
                    TextureAssetId::Asset(asset_id.clone()),
                    slot.to_owned(),
                    "prc_texture_definition".to_owned(),
                    map.clone(),
                )
            });
        }

        cur_idx = next_chain_index(app.biased_next_texture_index);
        depth = depth.checked_add(1).unwrap_or(MAX_TEXTURE_CHAIN_DEPTH);
    }

    (refs, base_mat_idx)
}

fn next_chain_index(biased: u32) -> Option<usize> {
    if biased == 0 {
        None
    } else {
        biased.checked_sub(1).and_then(|v| usize::try_from(v).ok())
    }
}
