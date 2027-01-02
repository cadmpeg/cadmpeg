// SPDX-License-Identifier: Apache-2.0
//! ISO 23952 `<Color>` and `<Transparency>` extraction and deduplicated CADIR
//! `Appearance` + `AppearanceBinding` lowering.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::appearance::{Appearance, AppearanceBinding, AppearanceTarget};
use cadmpeg_ir::design::configuration::AppearancePrecedence;
use cadmpeg_ir::ids::{AppearanceId, OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::products::ProductDefinition;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::topology::Color;
use cadmpeg_ir::CadIr;
use roxmltree::Node;

use crate::brep_lower::QifTopologyMap;
use crate::ids;
use crate::xml_util::{parse_finite_f64, trimmed_text, MAX_PRODUCT_NODES};

const APPEARANCE_SCHEMA: &str = "qif.color";

/// Target kind carrying an appearance inside a QIF document.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum QifAppearanceKind {
    Body,
    Face,
    FaceMesh,
    SurfaceMesh,
    Part,
    Assembly,
    Component,
}

/// Raw parsed color and optional transparency for one QIF element.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct QifAppearanceSpec {
    pub(crate) kind: QifAppearanceKind,
    pub(crate) qif_id: u64,
    pub(crate) rgb: Option<[f64; 3]>,
    pub(crate) transparency: Option<f64>,
}

/// Collected element appearances extracted while parsing a QIF document.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct QifAppearanceInventory {
    pub(crate) entries: Vec<QifAppearanceSpec>,
    /// The `<Color>` and `<Transparency>` values that do not read.
    pub(crate) unread: usize,
}

impl QifAppearanceInventory {
    pub(crate) fn record_from_node(
        &mut self,
        node: Node<'_, '_>,
        kind: QifAppearanceKind,
        qif_id: u64,
        capped: &mut bool,
    ) {
        if let Some(spec) = parse_color_and_transparency(node, kind, qif_id, &mut self.unread) {
            if self.entries.len() >= MAX_PRODUCT_NODES {
                *capped = true;
                return;
            }
            self.entries.push(spec);
        }
    }
}

/// Context of lowered CADIR entities that may validly receive appearance bindings.
pub(crate) struct AppearanceLowerCtx<'a> {
    pub(crate) topo_map: &'a QifTopologyMap,
    pub(crate) emitted_surface_meshes: &'a BTreeSet<u64>,
    pub(crate) emitted_face_meshes: &'a BTreeSet<u64>,
    pub(crate) defs_by_id: &'a BTreeMap<ProductDefinitionId, ProductDefinition>,
    pub(crate) emitted_occurrences: &'a BTreeSet<OccurrenceId>,
}

/// Extracts `<Color>` and optional `<Transparency>` from a QIF element.
pub(crate) fn parse_color_and_transparency(
    node: Node<'_, '_>,
    kind: QifAppearanceKind,
    qif_id: u64,
    unread: &mut usize,
) -> Option<QifAppearanceSpec> {
    let mut rgb = None;
    let mut transparency = None;
    for child in node.children().filter(Node::is_element) {
        match child.tag_name().name() {
            "Color" => match parse_qif_color(child) {
                Some(parsed) => rgb = Some(parsed),
                None => *unread = unread.checked_add(1).unwrap_or(*unread),
            },
            "Transparency" => match trimmed_text(child)
                .and_then(|s| parse_finite_f64(&s))
                .filter(|&v| (0.0..=1.0).contains(&v))
            {
                Some(t) => transparency = Some(t),
                None => *unread = unread.checked_add(1).unwrap_or(*unread),
            },
            _ => {}
        }
    }
    if rgb.is_none() && transparency.is_none() {
        return None;
    }
    Some(QifAppearanceSpec {
        kind,
        qif_id,
        rgb,
        transparency,
    })
}

/// Parses QIF `<Color>` as 3 integer (`0..=255`) or float (`0.0..=1.0`) channels.
fn parse_qif_color(node: Node<'_, '_>) -> Option<[f64; 3]> {
    let text = trimmed_text(node)?;
    let tokens: Vec<&str> = text.split_ascii_whitespace().collect();
    if tokens.len() != 3 {
        return None;
    }
    let looks_float = tokens
        .iter()
        .any(|t| t.contains('.') || t.contains('e') || t.contains('E'));
    if looks_float {
        let r = parse_unit_float(tokens[0])?;
        let g = parse_unit_float(tokens[1])?;
        let b = parse_unit_float(tokens[2])?;
        Some([r, g, b])
    } else {
        let r = parse_byte_channel(tokens[0])?;
        let g = parse_byte_channel(tokens[1])?;
        let b = parse_byte_channel(tokens[2])?;
        Some([
            f64::from(r) / 255.0,
            f64::from(g) / 255.0,
            f64::from(b) / 255.0,
        ])
    }
}

fn parse_unit_float(token: &str) -> Option<f64> {
    let value = parse_finite_f64(token)?;
    (0.0..=1.0).contains(&value).then_some(value)
}

fn parse_byte_channel(token: &str) -> Option<u8> {
    token.trim().parse::<u8>().ok()
}

type AppearanceKey = (u64, u64, u64, u64, Option<u64>);

const UNIT_NOISE_EPS: f64 = 1e-6;

/// Lowers collected QIF appearances into deduplicated CADIR `Appearance` and
/// `AppearanceBinding` records obeying `cadmpeg-check` precedence invariants.
pub(crate) fn lower_appearances(
    inventory: &QifAppearanceInventory,
    ctx: &AppearanceLowerCtx<'_>,
    ir: &mut CadIr,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) {
    if inventory.entries.is_empty() {
        return;
    }

    let mut appearance_ids: BTreeMap<AppearanceKey, AppearanceId> = BTreeMap::new();
    let mut bound_targets: BTreeSet<AppearanceTarget> = BTreeSet::new();
    let mut next_appearance_index: u64 = 1;
    let mut next_binding_index: u64 = 1;

    for spec in &inventory.entries {
        let Some((target, precedence)) = resolve_target_and_precedence(spec, ctx) else {
            continue;
        };
        if !bound_targets.insert(target.clone()) {
            continue;
        }
        let [r, g, b] = spec.rgb.unwrap_or([1.0, 1.0, 1.0]);
        let alpha = match spec.transparency {
            Some(t) => {
                let raw_alpha = 1.0 - t;
                if !raw_alpha.is_finite()
                    || raw_alpha < -UNIT_NOISE_EPS
                    || raw_alpha > 1.0 + UNIT_NOISE_EPS
                {
                    losses.push(crate::loss::QifLossCode::AppearanceUnreadable.note(format!(
                        "appearance id={} states out-of-range transparency {t}; clamped to 0..=1",
                        spec.qif_id
                    )));
                }
                raw_alpha.clamp(0.0, 1.0)
            }
            None => 1.0,
        };
        let Some(color) = Color::new(r, g, b, alpha) else {
            losses.push(crate::loss::QifLossCode::AppearanceUnreadable.note(format!(
                "appearance id={} states invalid colour [{r}, {g}, {b}] with alpha {alpha}; appearance dropped",
                spec.qif_id
            )));
            continue;
        };
        let key: AppearanceKey = (
            color.r.get().to_bits(),
            color.g.get().to_bits(),
            color.b.get().to_bits(),
            color.a.get().to_bits(),
            spec.transparency.map(f64::to_bits),
        );
        let appearance_id = if let Some(existing) = appearance_ids.get(&key) {
            existing.clone()
        } else {
            let app_id = ids::appearance(next_appearance_index);
            if let Some(next) = next_appearance_index.checked_add(1) {
                next_appearance_index = next;
            }
            let mut appearance = Appearance::of_color(app_id.clone(), APPEARANCE_SCHEMA, color);
            if let Some(t) = spec.transparency.and_then(FiniteReal::new) {
                appearance
                    .properties
                    .insert(cadmpeg_core::nonblank_const!("transparency"), t);
            }
            ir.model.appearances.push(appearance);
            appearance_ids.insert(key, app_id.clone());
            app_id
        };

        let binding_id = ids::appearance_binding(next_binding_index);
        if let Some(next) = next_binding_index.checked_add(1) {
            next_binding_index = next;
        }
        let mut binding = AppearanceBinding::new(binding_id, target, appearance_id);
        binding.precedence = precedence;
        binding.source_entity_id = Some(spec.qif_id.to_string());
        ir.model.appearance_bindings.push(binding);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamped_and_dropped_colours_are_reported_while_rounding_noise_is_silent() {
        let mut ir = CadIr::empty();
        let def_id = ids::part(1);
        let mut defs = BTreeMap::new();
        defs.insert(
            def_id.clone(),
            ProductDefinition::root(
                def_id.clone(),
                cadmpeg_ir::products::ExternalDocument::default(),
            ),
        );
        let emitted_occurrences = BTreeSet::new();
        let topo_map = QifTopologyMap::default();
        let meshes = BTreeSet::new();
        let ctx = AppearanceLowerCtx {
            topo_map: &topo_map,
            emitted_surface_meshes: &meshes,
            emitted_face_meshes: &meshes,
            defs_by_id: &defs,
            emitted_occurrences: &emitted_occurrences,
        };
        let inv = QifAppearanceInventory {
            entries: vec![QifAppearanceSpec {
                kind: QifAppearanceKind::Part,
                qif_id: 1,
                rgb: Some([0.5, 0.5, 0.5]),
                transparency: Some(1.0 + 1e-7),
            }],
            unread: 0,
        };
        let mut losses = Vec::new();
        lower_appearances(&inv, &ctx, &mut ir, &mut losses);
        assert!(
            losses.is_empty(),
            "rounding noise should be silent: {losses:?}"
        );

        let mut ir2 = CadIr::empty();
        let inv2 = QifAppearanceInventory {
            entries: vec![QifAppearanceSpec {
                kind: QifAppearanceKind::Part,
                qif_id: 1,
                rgb: Some([0.5, 0.5, 0.5]),
                transparency: Some(1.5),
            }],
            unread: 0,
        };
        let mut losses2 = Vec::new();
        lower_appearances(&inv2, &ctx, &mut ir2, &mut losses2);
        assert!(losses2
            .iter()
            .any(|l| crate::loss::QifLossCode::AppearanceUnreadable.matches(l)));

        let mut ir3 = CadIr::empty();
        let inv3 = QifAppearanceInventory {
            entries: vec![QifAppearanceSpec {
                kind: QifAppearanceKind::Part,
                qif_id: 1,
                rgb: Some([f64::NAN, 0.0, 0.0]),
                transparency: None,
            }],
            unread: 0,
        };
        let mut losses3 = Vec::new();
        lower_appearances(&inv3, &ctx, &mut ir3, &mut losses3);
        assert!(losses3
            .iter()
            .any(|l| crate::loss::QifLossCode::AppearanceUnreadable.matches(l)));
    }

    #[test]
    fn absent_and_valid_colours_stay_silent() {
        let mut ir = CadIr::empty();
        let def_id = ids::part(1);
        let mut defs = BTreeMap::new();
        defs.insert(
            def_id.clone(),
            ProductDefinition::root(
                def_id.clone(),
                cadmpeg_ir::products::ExternalDocument::default(),
            ),
        );
        let emitted_occurrences = BTreeSet::new();
        let topo_map = QifTopologyMap::default();
        let meshes = BTreeSet::new();
        let ctx = AppearanceLowerCtx {
            topo_map: &topo_map,
            emitted_surface_meshes: &meshes,
            emitted_face_meshes: &meshes,
            defs_by_id: &defs,
            emitted_occurrences: &emitted_occurrences,
        };
        let inv = QifAppearanceInventory {
            entries: vec![QifAppearanceSpec {
                kind: QifAppearanceKind::Part,
                qif_id: 1,
                rgb: None,
                transparency: None,
            }],
            unread: 0,
        };
        let mut losses = Vec::new();
        lower_appearances(&inv, &ctx, &mut ir, &mut losses);
        assert!(losses.is_empty(), "{losses:?}");
    }
}

fn resolve_target_and_precedence(
    spec: &QifAppearanceSpec,
    ctx: &AppearanceLowerCtx<'_>,
) -> Option<(AppearanceTarget, Option<AppearancePrecedence>)> {
    match spec.kind {
        QifAppearanceKind::Face => {
            let face_id = ctx.topo_map.faces.get(&spec.qif_id)?;
            Some((AppearanceTarget::Face(face_id.clone()), None))
        }
        QifAppearanceKind::Body => {
            let body_id = ctx.topo_map.bodies.get(&spec.qif_id)?;
            Some((AppearanceTarget::Body(body_id.clone()), None))
        }
        QifAppearanceKind::SurfaceMesh => {
            ctx.emitted_surface_meshes.contains(&spec.qif_id).then(|| {
                (
                    AppearanceTarget::Tessellation(ids::surface_mesh(spec.qif_id)),
                    None,
                )
            })
        }
        QifAppearanceKind::FaceMesh => ctx.emitted_face_meshes.contains(&spec.qif_id).then(|| {
            (
                AppearanceTarget::Tessellation(ids::face_mesh(spec.qif_id)),
                None,
            )
        }),
        QifAppearanceKind::Part => {
            let def_id = ids::part(spec.qif_id);
            let def = ctx.defs_by_id.get(&def_id)?;
            let precedence = (!def.occurrences.is_empty()).then_some(AppearancePrecedence::Outer);
            Some((AppearanceTarget::Definition(def_id), precedence))
        }
        QifAppearanceKind::Assembly => {
            let def_id = ids::assembly(spec.qif_id);
            let def = ctx.defs_by_id.get(&def_id)?;
            let precedence = (!def.occurrences.is_empty()).then_some(AppearancePrecedence::Outer);
            Some((AppearanceTarget::Definition(def_id), precedence))
        }
        QifAppearanceKind::Component => {
            let occ_id = ids::component_occurrence(spec.qif_id);
            ctx.emitted_occurrences.contains(&occ_id).then_some((
                AppearanceTarget::Occurrence(occ_id),
                Some(AppearancePrecedence::Outer),
            ))
        }
    }
}
