// SPDX-License-Identifier: Apache-2.0
//! STEP presentation style and topology color decoding.

use crate::ids::{key_word, kind};
use cadmpeg_core::text::write_separated;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use super::reference::references;
use super::source_entities::{first_entities, impl_from_source_entity, SourceEntity};
use super::{named_parameter, RecordExt, ValueExt};
use crate::reader::instance_is_lost;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::{Appearance, AppearanceBinding, AppearanceTarget};
use cadmpeg_ir::design::configuration::AppearancePrecedence;
use cadmpeg_ir::design::selection::OccurrencePath;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::TessellationId;
use cadmpeg_ir::ids::{
    AppearanceId, BodyId, IdentityKey, LayerId, OccurrenceId, PmiId, ProductDefinitionId,
};
use cadmpeg_ir::presentation::{PresentationItem, PresentationLayer};
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::Fraction;
use cadmpeg_ir::tessellation::Meshed;
use cadmpeg_ir::topology::Color;
use cadmpeg_ir::unknown::part::Cause;

use crate::ids;
use crate::loss::StepLossCode;
use crate::parse::{Exchange, RawRecord, Value};

use super::groups::NonemptyGroup;
use super::topology::TopologyData;
use super::StageOutcome;
use super::{decode_text, string_text};

mod context;

pub(super) fn decode(
    exchange: &Exchange,
    topology: &TopologyData,
    callouts: &BTreeMap<u64, u64>,
    ir: &mut CadIr,
    product_definition_ids_by_source: &BTreeMap<u64, Vec<ProductDefinitionId>>,
    ctx: &DecodeContext<'_>,
) -> Result<StageOutcome<()>, CodecError> {
    let mut typed = HashSet::new();
    let mut losses = Vec::new();
    let face_indices =
        collect_identity_indices(ir.geometry.faces.iter().map(|face| face.id.as_str()));
    let body_indices =
        collect_identity_indices(ir.geometry.bodies.iter().map(|body| body.id.as_str()));
    let entity_ids = EntityIds {
        bodies: &body_indices,
        faces: &face_indices,
        edges: ir
            .geometry
            .edges
            .iter()
            .map(|item| item.id.as_str())
            .collect::<std::collections::BTreeSet<_>>(),
        vertices: ir
            .geometry
            .vertices
            .iter()
            .map(|item| item.id.as_str())
            .collect::<std::collections::BTreeSet<_>>(),
        points: ir
            .geometry
            .points
            .iter()
            .map(|item| item.id.as_str())
            .collect::<std::collections::BTreeSet<_>>(),
        curves: ir
            .geometry
            .curves
            .iter()
            .map(|item| item.id.as_str())
            .collect::<std::collections::BTreeSet<_>>(),
        surfaces: ir
            .geometry
            .surfaces
            .iter()
            .map(|item| item.id.as_str())
            .collect::<std::collections::BTreeSet<_>>(),
        products: product_definition_ids_by_source,
        occurrences: ir
            .model
            .occurrences
            .iter()
            .map(|item| item.id.as_str())
            .collect::<std::collections::BTreeSet<_>>(),
        pmi: ir
            .model
            .pmi
            .iter()
            .map(|item| item.id.as_str())
            .collect::<std::collections::BTreeSet<_>>(),
        tessellations: ir
            .model
            .tessellations
            .iter()
            .map(|item| item.id.as_str().to_owned())
            .collect::<std::collections::BTreeSet<_>>(),
        callouts,
    };
    let mesh_indices = ir
        .model
        .tessellations
        .iter()
        .enumerate()
        .filter(|(_, mesh)| matches!(mesh.of, Meshed::Definition { .. }))
        .map(|(i, mesh)| (mesh.id.clone(), i))
        .collect::<HashMap<_, _>>();
    let body_meshes = ir
        .model
        .tessellations
        .iter()
        .filter_map(|mesh| Some((mesh.id.clone(), mesh.of.body()?.clone())))
        .collect::<HashMap<_, _>>();
    let occurrence_indices_by_id = ir
        .model
        .occurrences
        .iter()
        .enumerate()
        .map(|(index, occurrence)| (occurrence.id.as_str().to_owned(), index))
        .collect::<HashMap<_, _>>();
    let mut cdsr_by_relationship = BTreeMap::<u64, Option<u64>>::new();
    for (&id, record) in exchange.records() {
        if record
            .partial("CONTEXT_DEPENDENT_SHAPE_REPRESENTATION")
            .is_none()
        {
            continue;
        }
        if let Some(rel_id) = named_parameter(record, "CONTEXT_DEPENDENT_SHAPE_REPRESENTATION", 0)
            .and_then(ValueExt::reference)
        {
            cadmpeg_core::decode::insert_unique(&mut cdsr_by_relationship, rel_id, id);
        }
    }
    let mut appearance_ids = BTreeMap::<(u64, u64), AppearanceId>::new();
    let mut hidden_layer_ids = BTreeSet::new();
    let mut hidden_occurrence_indices = BTreeSet::new();
    let mut deferred_invisibility = BTreeMap::<u64, (bool, BTreeSet<u64>, BTreeSet<u64>)>::new();
    let mut hidden_body_meshes = Vec::new();
    for (&id, record) in exchange.records() {
        if record.partial("INVISIBILITY").is_none() {
            continue;
        }
        let Some(items) = named_parameter(record, "INVISIBILITY", 0).and_then(ValueExt::list)
        else {
            exchange.lost().give_up_for(
                id,
                Cause::Unreadable,
                &StepLossCode::DecodeWarning.note(format!("INVISIBILITY #{id} has no item set")),
            );
            continue;
        };
        let mut supported = true;
        let mut style_targets = BTreeSet::new();
        let mut layer_targets = BTreeSet::new();
        for item in items {
            for target in references(item, ctx) {
                let target = target?;
                if exchange
                    .records()
                    .get(target)
                    .is_some_and(|record| record.partial("PRESENTATION_LAYER_ASSIGNMENT").is_some())
                {
                    hidden_layer_ids.insert(target);
                    layer_targets.insert(target);
                    continue;
                }
                if let Some(target_record) = exchange.records().get(target) {
                    if cdorsi_has_no_color_style(target_record, exchange, ctx)? {
                        if let Some(occurrence_idx) = invisible_occurrence_index(
                            target,
                            exchange,
                            &occurrence_indices_by_id,
                            &cdsr_by_relationship,
                        ) {
                            hidden_occurrence_indices.insert(occurrence_idx);
                            typed.insert(target);
                            continue;
                        }
                    }
                }
                if exchange
                    .records()
                    .get(target)
                    .is_some_and(|record| styled_item_parts(record).is_some())
                {
                    style_targets.insert(target);
                    continue;
                }
                if exchange
                    .records()
                    .get(target)
                    .is_some_and(super::drawing::is_supported_invisibility_target)
                    || super::drawing::is_saved_view(target, exchange)
                {
                    continue;
                }
                if exchange
                    .records()
                    .get(target)
                    .is_some_and(super::pmi::is_supported_invisibility_target)
                {
                    continue;
                }
                let mesh_id = TessellationId::from(ids::tessellation(kind!("mesh"), target));
                if let Some(&index) = mesh_indices.get(&mesh_id) {
                    let mesh = &mut ir.model.tessellations[index];
                    if let Meshed::Definition { visible, .. } = &mut mesh.of {
                        *visible = Some(false);
                    }
                    continue;
                }
                if let Some(body) = body_meshes.get(&mesh_id) {
                    hidden_body_meshes.push((id, target, body));
                    continue;
                }
                let (body_ids, target_supported) =
                    invisible_body_ids(target, exchange, topology, &body_indices, ctx)?;
                let mut hidden = false;
                for body_id in body_ids {
                    if let Some(index) = body_indices.get(body_id.as_str()) {
                        ir.geometry.bodies[*index].visible = Some(false);
                        hidden = true;
                    }
                }
                if !target_supported || !hidden {
                    losses.push(StepLossCode::DecodeWarning.note(format!(
                        "INVISIBILITY #{id} targets unsupported item #{target}"
                    )));
                    supported = false;
                }
            }
        }
        if style_targets.is_empty() && layer_targets.is_empty() && supported {
            typed.insert(id);
        } else if !style_targets.is_empty() || !layer_targets.is_empty() {
            deferred_invisibility.insert(id, (supported, style_targets, layer_targets));
        }
    }
    // The mesh of a body has no visibility of its own.
    for (id, target, body) in hidden_body_meshes {
        let body = body_indices.get(body.as_str());
        if body.is_some_and(|index| ir.geometry.bodies[*index].visible == Some(false)) {
            continue;
        }
        losses.push(StepLossCode::DecodeWarning.note(format!(
            "INVISIBILITY #{id} hides mesh #{target} of a body that it does not hide"
        )));
        typed.remove(&id);
        if let Some((supported, _, _)) = deferred_invisibility.get_mut(&id) {
            *supported = false;
        }
    }
    for (&layer_id, layer) in exchange.records() {
        if layer.partial("PRESENTATION_LAYER_ASSIGNMENT").is_none() {
            continue;
        }
        let Some(assigned_items) =
            named_parameter(layer, "PRESENTATION_LAYER_ASSIGNMENT", 2).and_then(ValueExt::list)
        else {
            exchange.lost().give_up_for(
                layer_id,
                Cause::Unreadable,
                &StepLossCode::DecodeWarning.note(format!(
                    "PRESENTATION_LAYER_ASSIGNMENT #{layer_id} has no assigned item set"
                )),
            );
            continue;
        };
        if assigned_items.is_empty() {
            exchange.lost().give_up_for(
                layer_id,
                Cause::Unreadable,
                &StepLossCode::DecodeWarning.note(format!(
                    "PRESENTATION_LAYER_ASSIGNMENT #{layer_id} has an empty assigned item set"
                )),
            );
            continue;
        }
        let name = named_parameter(layer, "PRESENTATION_LAYER_ASSIGNMENT", 0)
            .map_or(Ok(None), |value| {
                string_text(exchange, value, layer_id, "presentation layer name")
            })
            .and_then(|name| {
                name.ok_or_else(|| format!("PRESENTATION_LAYER_ASSIGNMENT #{layer_id} has no name"))
            });
        let name = match name {
            Ok(name) => name,
            Err(why) => {
                exchange.lost().give_up_for(
                    layer_id,
                    Cause::Unreadable,
                    &StepLossCode::DecodeWarning.note(why),
                );
                continue;
            }
        };
        let description = named_parameter(layer, "PRESENTATION_LAYER_ASSIGNMENT", 1)
            .and_then(|value| {
                decode_text(
                    exchange,
                    value,
                    &mut losses,
                    layer_id,
                    "presentation layer description",
                    StepLossCode::MetadataStringInvalid,
                )
            })
            .filter(|value| !value.is_empty());
        let mut items: Vec<InstanceTarget<PresentationItem>> = Vec::new();
        let mut layer_occ_graph = None;
        for id in assigned_items.iter().filter_map(ValueExt::reference) {
            if let Some(record) = exchange.records().get(id) {
                if let Some(context_value) = context::cdorsi_style_context(record) {
                    if let (Some(parts), Some(context_list)) =
                        (styled_item_parts(record), context_value.list())
                    {
                        if let Some(target_id) = parts.target.reference() {
                            let graph = layer_occ_graph
                                .get_or_insert_with(|| context::OccurrenceGraph::of(ir));
                            if let Some(resolved_ctx) = context::resolve_cdorsi_context(
                                context_list,
                                exchange,
                                &cdsr_by_relationship,
                                graph,
                                ctx,
                            )? {
                                let mut raw_items = Vec::new();
                                append_presentation_items(
                                    target_id,
                                    exchange,
                                    topology,
                                    &entity_ids,
                                    &mut raw_items,
                                );
                                let mut resolved_any = false;
                                for entity in raw_items {
                                    if let Some(appearance_target) =
                                        presentation_item_appearance_target(&entity)
                                    {
                                        let paths = context::resolve_target_paths(
                                            &resolved_ctx.steps,
                                            &appearance_target,
                                            graph,
                                            ctx,
                                        )?;
                                        for path in paths {
                                            resolved_any = true;
                                            items.push(InstanceTarget {
                                                entity: entity.clone(),
                                                path: Some(path),
                                                state: None,
                                            });
                                        }
                                    }
                                }
                                if resolved_any {
                                    continue;
                                }
                            }
                        }
                    }
                }
            }
            let mut raw_items = Vec::new();
            append_presentation_items(id, exchange, topology, &entity_ids, &mut raw_items);
            items.extend(raw_items.into_iter().map(InstanceTarget::new));
        }
        ir.model.presentation_layers.push(PresentationLayer {
            description,
            visible: hidden_layer_ids.contains(&layer_id).then_some(false),
            items: items.into_iter().collect(),
            ..PresentationLayer::new(
                LayerId::from(ids::presentation(kind!("layer"), layer_id)),
                name,
            )
        });
        typed.insert(layer_id);
    }
    let mut styles = Vec::new();
    for (&id, record) in exchange.records() {
        if styled_item_parts(record).is_some() {
            let order = style_application_order(id, exchange, ctx)?;
            styles.push((id, order));
        }
    }
    styles.sort_by_key(|&(id, order)| (order, id));
    let mut resolution_order: Vec<usize> = (0..styles.len()).collect();
    // Resolve deeper overrides before the styles they override so a suppressed
    // base is skipped before colour walks or losses run, while emission still
    // follows ascending `(order, id)` order.
    resolution_order.sort_by_key(|&index| {
        let (id, (cyclic, depth)) = styles[index];
        (cyclic, std::cmp::Reverse(depth), id)
    });
    let resolved_styles = {
        let mut resolver = StyleResolver {
            exchange,
            topology,
            entity_ids: &entity_ids,
            cdsr_by_relationship: &cdsr_by_relationship,
            ir,
            occurrence_graph: None,
            style_domains: BTreeMap::new(),
            suppressed_scopes: HashMap::new(),
            ctx,
        };
        let mut resolved: Vec<Option<ResolvedStyle>> = (0..styles.len()).map(|_| None).collect();
        for index in resolution_order {
            let (style_id, _) = styles[index];
            resolved[index] = Some(resolver.resolve_styled_item(style_id)?);
        }
        resolved
    };

    let mut scalar_color_candidates =
        BTreeMap::<AppearanceTarget, NonemptyGroup<(u64, Color)>>::new();
    let mut bindings_by_style: HashMap<u64, Vec<usize>> = HashMap::new();
    for resolved in resolved_styles.into_iter().flatten() {
        let style_id = resolved.style_id;
        for give_up in resolved.give_ups {
            match give_up {
                StyleGiveUp::Unreadable(note) => {
                    exchange
                        .lost()
                        .give_up_for(style_id, Cause::Unreadable, &note);
                }
                StyleGiveUp::UndecodedLoss(note) => {
                    exchange
                        .lost()
                        .give_up_for(style_id, Cause::Undecoded, &note);
                }
                StyleGiveUp::UndecodedMessage(message) => {
                    exchange.lost().give_up(style_id, Cause::Undecoded, message);
                }
            }
        }
        losses.extend(resolved.losses);
        for dropped in resolved.drops {
            exchange.lost().drop_record(
                ids::presentation(kind!("binding"), dropped.key),
                dropped.target_step,
            );
        }
        for color_candidate in resolved.appearances {
            ensure_appearance(
                &mut ir.model.appearances,
                &mut appearance_ids,
                color_candidate,
            );
        }
        for planned in resolved.bindings {
            let color = planned.color.color;
            let appearance_id = ensure_appearance(
                &mut ir.model.appearances,
                &mut appearance_ids,
                planned.color,
            );
            if planned.path.is_none() {
                push_scalar_candidate(
                    &mut scalar_color_candidates,
                    &planned.target,
                    style_id,
                    color,
                )?;
            }
            bindings_by_style
                .entry(style_id)
                .or_default()
                .push(ir.model.appearance_bindings.len());
            let source_entity_id = matches!(planned.target, AppearanceTarget::Unresolved)
                .then(|| format!("#{}", planned.target_step));
            let precedence = match (&planned.target, planned.path.is_some()) {
                (AppearanceTarget::Body(_) | AppearanceTarget::Tessellation(_), true) => {
                    Some(AppearancePrecedence::Nearest)
                }
                _ => None,
            };
            let key = binding_identity_key(
                style_id,
                planned.context_style_id,
                planned.ordinal,
                planned.path_ordinal,
                planned.target_ordinal,
            );
            ir.model.appearance_bindings.push(AppearanceBinding {
                precedence,
                source_entity_id,
                visible: None,
                ..AppearanceBinding::new(
                    ids::presentation(kind!("binding"), key).into(),
                    InstanceTarget {
                        entity: planned.target,
                        path: planned.path,
                        state: None,
                    },
                    appearance_id,
                )
            });
        }
        typed.extend(resolved.claims);
    }
    if !deferred_invisibility.is_empty() {
        let mut styles_by_ancestor: HashMap<u64, Vec<u64>> =
            HashMap::with_capacity(bindings_by_style.len());
        let mut active = Vec::new();
        for &binding_style_id in bindings_by_style.keys() {
            active.clear();
            collect_style_ancestors(
                binding_style_id,
                binding_style_id,
                exchange,
                &mut active,
                &mut styles_by_ancestor,
                ctx,
            )?;
        }
        let layer_indices: HashMap<String, usize> = ir
            .model
            .presentation_layers
            .iter()
            .enumerate()
            .map(|(index, layer)| (layer.id.as_str().to_owned(), index))
            .collect();
        for (invisibility_id, (mut supported, style_targets, layer_targets)) in
            deferred_invisibility
        {
            for style_id in style_targets {
                let matched = if let Some(descendants) = styles_by_ancestor.get(&style_id) {
                    for &descendant in descendants {
                        if let Some(indices) = bindings_by_style.get(&descendant) {
                            for &index in indices {
                                ir.model.appearance_bindings[index].visible = Some(false);
                            }
                        }
                    }
                    true
                } else {
                    false
                };
                if !matched {
                    losses.push(StepLossCode::DecodeWarning.note(format!(
                        "INVISIBILITY #{invisibility_id} targets unsupported item #{style_id}"
                    )));
                    supported = false;
                }
            }
            for layer_id in layer_targets {
                let expected_id = ids::presentation(kind!("layer"), layer_id);
                if let Some(&index) = layer_indices.get(expected_id.as_str()) {
                    ir.model.presentation_layers[index].visible = Some(false);
                } else {
                    losses.push(StepLossCode::DecodeWarning.note(format!(
                        "INVISIBILITY #{invisibility_id} targets unsupported item #{layer_id}"
                    )));
                    supported = false;
                }
            }
            if supported {
                typed.insert(invisibility_id);
            }
        }
    }
    for occurrence_idx in hidden_occurrence_indices {
        ir.model.occurrences[occurrence_idx].visible = Some(false);
    }
    for (target, candidates) in scalar_color_candidates {
        let bound = candidates.first().1;
        let mut color = bound;
        let mut conflict = false;
        for (_, candidate) in candidates.iter().skip(1) {
            if candidate.r() != color.r()
                || candidate.g() != color.g()
                || candidate.b() != color.b()
            {
                conflict = true;
            } else if candidate.a() < color.a() {
                color = *candidate;
            }
        }
        if conflict {
            let message = scalar_conflict_message(&candidates, &target);
            losses.push(StepLossCode::ConflictingScalarColors.note(message));
        } else if color != bound {
            let slot = match &target {
                AppearanceTarget::Face(face) => face_indices
                    .get(face.as_str())
                    .map(|&index| &mut ir.geometry.faces[index].color),
                AppearanceTarget::Body(body) => body_indices
                    .get(body.as_str())
                    .map(|&index| &mut ir.geometry.bodies[index].color),
                _ => None,
            };
            if let Some(slot) = slot {
                *slot = Some(color);
            }
        }
    }
    Ok(StageOutcome {
        value: (),
        claims: typed.into(),
        losses,
        notes: Vec::new(),
    })
}

#[derive(Default)]
struct ScopeSet {
    unscoped: bool,
    paths: BTreeSet<OccurrencePath>,
}

impl ScopeSet {
    fn covers(&self, path: Option<&OccurrencePath>) -> bool {
        if self.unscoped {
            return true;
        }
        let Some(base) = path else {
            return false;
        };
        self.paths
            .iter()
            .any(|over| context::path_covers(Some(over), Some(base)))
    }

    fn insert(&mut self, path: Option<&OccurrencePath>) {
        match path {
            None => self.unscoped = true,
            Some(path) => {
                if !self.unscoped {
                    self.paths.insert(path.clone());
                }
            }
        }
    }
}

#[derive(Default)]
struct SuppressedScopes {
    all: ScopeSet,
    by_target: HashMap<u64, ScopeSet>,
}

impl SuppressedScopes {
    fn is_all_unscoped(&self) -> bool {
        self.all.unscoped
    }

    fn covers_target(&self, target_step: u64, path: Option<&OccurrencePath>) -> bool {
        self.all.covers(path)
            || self
                .by_target
                .get(&target_step)
                .is_some_and(|scope| scope.covers(path))
    }

    fn insert_all(&mut self, path: Option<&OccurrencePath>) {
        self.all.insert(path);
    }

    fn insert_target(&mut self, target_step: u64, path: Option<&OccurrencePath>) {
        if !self.all.unscoped {
            self.by_target.entry(target_step).or_default().insert(path);
        }
    }
}

enum StyleGiveUp {
    Unreadable(LossNote),
    UndecodedLoss(LossNote),
    UndecodedMessage(String),
}

struct PlannedBinding {
    context_style_id: Option<u64>,
    ordinal: usize,
    path_ordinal: usize,
    target_ordinal: usize,
    target_step: u64,
    target: AppearanceTarget,
    path: Option<OccurrencePath>,
    color: ColorCandidate,
}

struct PlannedDrop {
    key: IdentityKey,
    target_step: u64,
}

struct ResolvedStyle {
    style_id: u64,
    appearances: Vec<ColorCandidate>,
    bindings: Vec<PlannedBinding>,
    drops: Vec<PlannedDrop>,
    losses: Vec<LossNote>,
    give_ups: Vec<StyleGiveUp>,
    claims: Vec<u64>,
}

impl ResolvedStyle {
    fn empty(style_id: u64) -> Self {
        Self {
            style_id,
            appearances: Vec::new(),
            bindings: Vec::new(),
            drops: Vec::new(),
            losses: Vec::new(),
            give_ups: Vec::new(),
            claims: Vec::new(),
        }
    }
}

fn ensure_appearance(
    appearances: &mut Vec<Appearance>,
    appearance_ids: &mut BTreeMap<(u64, u64), AppearanceId>,
    candidate: ColorCandidate,
) -> AppearanceId {
    let ColorCandidate {
        id: color_id,
        color,
        name,
        ..
    } = candidate;
    let alpha_bits = cadmpeg_core::convert::f32_from_f64(color.a())
        .map_or_else(|| color.a().to_bits(), |alpha| u64::from(alpha.to_bits()));
    let appearance_key = (color_id, alpha_bits);
    if let Some(appearance_id) = appearance_ids.get(&appearance_key) {
        return appearance_id.clone();
    }
    let key = if color.a() == 1.0 {
        IdentityKey::from(color_id)
    } else {
        IdentityKey::from(color_id)
            .dash(key_word!("alpha"))
            .dash(alpha_bits)
    };
    let id = AppearanceId::from(ids::presentation(kind!("appearance"), key));
    appearances.push(Appearance {
        name,
        ..Appearance::of_color(id.clone(), "step_surface_style", color)
    });
    appearance_ids.insert(appearance_key, id.clone());
    id
}

struct StyleResolver<'a, 'ir, 'ctx> {
    exchange: &'a Exchange,
    topology: &'a TopologyData,
    entity_ids: &'a EntityIds<'ir>,
    cdsr_by_relationship: &'a BTreeMap<u64, Option<u64>>,
    ir: &'ir CadIr,
    occurrence_graph: Option<context::OccurrenceGraph<'ir>>,
    style_domains: BTreeMap<u64, StyleDomain>,
    suppressed_scopes: HashMap<u64, SuppressedScopes>,
    ctx: &'a DecodeContext<'ctx>,
}

impl StyleResolver<'_, '_, '_> {
    fn resolve_styled_item(&mut self, style_id: u64) -> Result<ResolvedStyle, CodecError> {
        let mut resolved = ResolvedStyle::empty(style_id);
        if self
            .suppressed_scopes
            .get(&style_id)
            .is_some_and(SuppressedScopes::is_all_unscoped)
        {
            resolved.claims.push(style_id);
            return Ok(resolved);
        }
        let Some(style) = self.exchange.records().get(style_id) else {
            return Ok(resolved);
        };
        let Some(parts) = styled_item_parts(style) else {
            return Ok(resolved);
        };
        let Some(target_step) = parts.target.reference() else {
            resolved
                .give_ups
                .push(StyleGiveUp::Unreadable(StepLossCode::DecodeWarning.note(
                    format!("STYLED_ITEM #{style_id} has no resolved target"),
                )));
            return Ok(resolved);
        };
        if parts.styles.list().is_some_and(<[Value]>::is_empty) {
            resolved.claims.push(style_id);
            return Ok(resolved);
        }
        let domain = style_domain(
            target_step,
            self.exchange,
            &mut self.style_domains,
            self.ctx,
        )?;
        let mut style_references = Vec::new();
        for reference in parts
            .styles
            .list()
            .into_iter()
            .flatten()
            .flat_map(|value| references(value, self.ctx))
        {
            style_references.push(reference?);
        }
        let mut context_style_ids = BTreeSet::new();
        let mut unscoped_refs = Vec::new();
        for reference in style_references {
            if self
                .exchange
                .records()
                .get(reference)
                .is_some_and(is_presentation_style_by_context)
            {
                context_style_ids.insert(reference);
            } else {
                unscoped_refs.push(reference);
            }
        }
        if let Some(context_value) = context::cdorsi_style_context(style) {
            self.resolve_cdorsi_style(
                style_id,
                parts.styles,
                context_value,
                target_step,
                domain,
                &mut resolved,
            )?;
            return Ok(resolved);
        }
        if context_style_ids.is_empty() {
            self.resolve_unscoped_style(
                style_id,
                parts.styles,
                &unscoped_refs,
                target_step,
                domain,
                &mut resolved,
            )?;
        } else {
            self.resolve_context_styles(
                style_id,
                &context_style_ids,
                unscoped_refs.is_empty(),
                target_step,
                domain,
                &mut resolved,
            )?;
        }
        Ok(resolved)
    }

    fn resolve_unscoped_style(
        &mut self,
        style_id: u64,
        styles_value: &Value,
        style_references: &[u64],
        target_step: u64,
        domain: StyleDomain,
        resolved: &mut ResolvedStyle,
    ) -> Result<(), CodecError> {
        let (color, color_claims) = resolve_style_color(
            style_references,
            domain,
            self.exchange,
            &mut resolved.losses,
            self.ctx,
        )?;
        let candidate = match color {
            Some(ColorResolution::Candidate(candidate)) => candidate,
            Some(ColorResolution::Ambiguous { .. }) => {
                resolved.give_ups.push(StyleGiveUp::UndecodedLoss(
                    StepLossCode::ConflictingScalarColors.note(format!(
                        "STYLED_ITEM #{style_id} has distinct equal-precedence colors; no scalar color is selected and the source style graph remains retained"
                    )),
                ));
                return Ok(());
            }
            None => {
                let mut visited = BTreeSet::new();
                if !contains_null_style(styles_value, self.exchange, &mut visited, self.ctx)? {
                    resolved.give_ups.push(StyleGiveUp::UndecodedLoss(
                        StepLossCode::DecodeWarning.note(format!(
                            "STYLED_ITEM #{style_id} has no resolved surface color"
                        )),
                    ));
                }
                return Ok(());
            }
        };
        resolved.appearances.push(candidate.clone());
        let mut set_claims = HashSet::new();
        let target_steps = expand_style_targets(
            target_step,
            self.exchange,
            &mut set_claims,
            &mut BTreeSet::new(),
            self.ctx,
        )?;
        let mut transferred = false;
        let mut transferred_targets = BTreeSet::new();
        for (ordinal, step) in target_steps.into_iter().enumerate() {
            if self
                .suppressed_scopes
                .get(&style_id)
                .is_some_and(|scope| scope.covers_target(step, None))
            {
                continue;
            }
            let targets = appearance_targets(step, self.exchange, self.topology, self.entity_ids);
            if targets
                .iter()
                .all(|target| matches!(target, AppearanceTarget::Unresolved))
                && instance_is_lost(self.exchange, step)
            {
                resolved.drops.push(PlannedDrop {
                    key: binding_identity_key(style_id, None, ordinal, 0, 0),
                    target_step: step,
                });
                transferred = true;
                transferred_targets.insert(step);
                continue;
            }
            if targets.is_empty() {
                resolved
                    .losses
                    .push(StepLossCode::DecodeWarning.note(format!(
                        "STYLED_ITEM #{style_id} targets unsupported item #{step}"
                    )));
                continue;
            }
            for (target_ordinal, target) in targets.into_iter().enumerate() {
                resolved.bindings.push(PlannedBinding {
                    context_style_id: None,
                    ordinal,
                    path_ordinal: 0,
                    target_ordinal,
                    target_step: step,
                    target,
                    path: None,
                    color: candidate.clone(),
                });
                transferred = true;
                transferred_targets.insert(step);
            }
        }
        resolved.claims.push(style_id);
        resolved.claims.extend(set_claims);
        resolved.claims.extend(color_claims);
        resolved.claims.push(candidate.id);
        if transferred {
            propagate_suppression(
                style_id,
                &transferred_targets,
                None,
                self.exchange,
                &mut self.suppressed_scopes,
                self.ctx,
            )?;
        }
        Ok(())
    }

    fn resolve_cdorsi_style(
        &mut self,
        style_id: u64,
        styles_value: &Value,
        context_value: &Value,
        target_step: u64,
        domain: StyleDomain,
        resolved: &mut ResolvedStyle,
    ) -> Result<(), CodecError> {
        let mut visited = BTreeSet::new();
        if contains_null_style(styles_value, self.exchange, &mut visited, self.ctx)? {
            return Ok(());
        }
        let mut style_references = Vec::new();
        for reference in styles_value
            .list()
            .into_iter()
            .flatten()
            .flat_map(|value| references(value, self.ctx))
        {
            style_references.push(reference?);
        }
        let Some(context_list) = context_value.list() else {
            resolved.give_ups.push(StyleGiveUp::UndecodedMessage(format!(
                "CONTEXT_DEPENDENT_OVER_RIDING_STYLED_ITEM #{style_id} has no style_context list; the source style record remains opaque"
            )));
            return Ok(());
        };
        let graph = self
            .occurrence_graph
            .get_or_insert_with(|| context::OccurrenceGraph::of(self.ir));
        let Some(resolved_ctx) = context::resolve_cdorsi_context(
            context_list,
            self.exchange,
            self.cdsr_by_relationship,
            graph,
            self.ctx,
        )?
        else {
            resolved.give_ups.push(StyleGiveUp::UndecodedMessage(format!(
                "CONTEXT_DEPENDENT_OVER_RIDING_STYLED_ITEM #{style_id} has an unresolved or contradictory style_context; the source style record remains opaque"
            )));
            return Ok(());
        };
        let (color, color_claims) = resolve_style_color(
            &style_references,
            domain,
            self.exchange,
            &mut resolved.losses,
            self.ctx,
        )?;
        let candidate = match color {
            Some(ColorResolution::Candidate(candidate)) => candidate,
            Some(ColorResolution::Ambiguous { .. }) => {
                resolved.give_ups.push(StyleGiveUp::UndecodedLoss(
                    StepLossCode::ConflictingScalarColors.note(format!(
                        "STYLED_ITEM #{style_id} has distinct equal-precedence colors; no scalar color is selected and the source style graph remains retained"
                    )),
                ));
                return Ok(());
            }
            None => {
                resolved.give_ups.push(StyleGiveUp::UndecodedLoss(
                    StepLossCode::DecodeWarning.note(format!(
                        "STYLED_ITEM #{style_id} has no resolved surface color"
                    )),
                ));
                return Ok(());
            }
        };
        let mut set_claims = HashSet::new();
        let target_steps = expand_style_targets(
            target_step,
            self.exchange,
            &mut set_claims,
            &mut BTreeSet::new(),
            self.ctx,
        )?;
        let mut transferred_paths = BTreeSet::new();
        let mut transferred_targets = BTreeSet::new();
        let mut any_supported_target = false;
        let mut any_empty_target = false;
        for (ordinal, step) in target_steps.into_iter().enumerate() {
            let targets = appearance_targets(step, self.exchange, self.topology, self.entity_ids);
            if targets
                .iter()
                .all(|target| matches!(target, AppearanceTarget::Unresolved))
                && instance_is_lost(self.exchange, step)
            {
                resolved.appearances.push(candidate.clone());
                resolved.drops.push(PlannedDrop {
                    key: binding_identity_key(style_id, None, ordinal, 0, 0),
                    target_step: step,
                });
                any_supported_target = true;
                transferred_targets.insert(step);
                continue;
            }
            if targets.is_empty() {
                any_empty_target = true;
                resolved
                    .losses
                    .push(StepLossCode::DecodeWarning.note(format!(
                        "STYLED_ITEM #{style_id} targets unsupported item #{step}"
                    )));
                continue;
            }
            for (target_ordinal, target) in targets.into_iter().enumerate() {
                let paths =
                    context::resolve_target_paths(&resolved_ctx.steps, &target, graph, self.ctx)?;
                if paths.is_empty() {
                    continue;
                }
                any_supported_target = true;
                for (path_ordinal, path) in paths.into_iter().enumerate() {
                    if self
                        .suppressed_scopes
                        .get(&style_id)
                        .is_some_and(|scope| scope.covers_target(step, Some(&path)))
                    {
                        continue;
                    }
                    transferred_paths.insert(path.clone());
                    transferred_targets.insert(step);
                    resolved.bindings.push(PlannedBinding {
                        context_style_id: None,
                        ordinal,
                        path_ordinal,
                        target_ordinal,
                        target_step: step,
                        target: target.clone(),
                        path: Some(path),
                        color: candidate.clone(),
                    });
                }
            }
        }
        if !any_supported_target {
            if !any_empty_target {
                resolved.give_ups.push(StyleGiveUp::UndecodedMessage(format!(
                    "CONTEXT_DEPENDENT_OVER_RIDING_STYLED_ITEM #{style_id} has a style_context that does not own its target item; the source style record remains opaque"
                )));
            }
            return Ok(());
        }
        resolved.claims.push(style_id);
        resolved.claims.extend(set_claims);
        resolved.claims.extend(color_claims);
        resolved.claims.push(candidate.id);
        resolved.claims.extend(resolved_ctx.claimed_records);
        for path in transferred_paths {
            propagate_suppression(
                style_id,
                &transferred_targets,
                Some(&path),
                self.exchange,
                &mut self.suppressed_scopes,
                self.ctx,
            )?;
        }
        Ok(())
    }

    fn resolve_context_styles(
        &mut self,
        style_id: u64,
        context_style_ids: &BTreeSet<u64>,
        only_context_styles: bool,
        target_step: u64,
        domain: StyleDomain,
        resolved: &mut ResolvedStyle,
    ) -> Result<(), CodecError> {
        let graph = self
            .occurrence_graph
            .get_or_insert_with(|| context::OccurrenceGraph::of(self.ir));
        let mut set_claims = HashSet::new();
        let target_steps = expand_style_targets(
            target_step,
            self.exchange,
            &mut set_claims,
            &mut BTreeSet::new(),
            self.ctx,
        )?;
        let expanded_targets: Vec<(usize, u64, Vec<AppearanceTarget>, bool)> = target_steps
            .into_iter()
            .enumerate()
            .map(|(ordinal, step)| {
                let targets =
                    appearance_targets(step, self.exchange, self.topology, self.entity_ids);
                let is_lost = targets
                    .iter()
                    .all(|target| matches!(target, AppearanceTarget::Unresolved))
                    && instance_is_lost(self.exchange, step);
                (ordinal, step, targets, is_lost)
            })
            .collect();

        let mut unsupported_context_ids = BTreeSet::new();
        let mut all_branches_claimed = only_context_styles;
        let mut reported_ambiguous = false;
        let mut reported_no_color = false;
        let mut reported_unsupported_steps = BTreeSet::new();
        let mut branches: Vec<ResolvedContextBranch> = Vec::new();
        let mut empty_branch_claims = Vec::new();

        for &psbc_id in context_style_ids {
            let Some(psbc_record) = self.exchange.records().get(psbc_id) else {
                unsupported_context_ids.insert(psbc_id);
                all_branches_claimed = false;
                continue;
            };
            let Some((psbc_styles, psbc_context)) =
                context::presentation_style_by_context_parts(psbc_record)
            else {
                unsupported_context_ids.insert(psbc_id);
                all_branches_claimed = false;
                continue;
            };
            let Some(context_id) = psbc_context.reference() else {
                unsupported_context_ids.insert(psbc_id);
                all_branches_claimed = false;
                continue;
            };
            let Some(resolved_ctx) =
                context::resolve_context_occurrence(context_id, self.exchange, graph, self.ctx)?
            else {
                unsupported_context_ids.insert(psbc_id);
                all_branches_claimed = false;
                continue;
            };

            let mut branch_drops = Vec::new();
            let mut branch_targets = Vec::new();
            let mut any_supported_target = false;
            let mut any_empty_target = false;
            for (ordinal, step, targets, is_lost) in &expanded_targets {
                if *is_lost {
                    branch_drops.push((*ordinal, *step));
                    any_supported_target = true;
                    continue;
                }
                if targets.is_empty() {
                    any_empty_target = true;
                    if reported_unsupported_steps.insert(*step) {
                        resolved
                            .losses
                            .push(StepLossCode::DecodeWarning.note(format!(
                                "STYLED_ITEM #{style_id} targets unsupported item #{step}"
                            )));
                    }
                    continue;
                }
                for (target_ordinal, target) in targets.iter().enumerate() {
                    let paths = context::resolve_target_paths(
                        &resolved_ctx.steps,
                        target,
                        graph,
                        self.ctx,
                    )?;
                    if !paths.is_empty() {
                        any_supported_target = true;
                        branch_targets.push((
                            *ordinal,
                            *step,
                            target_ordinal,
                            target.clone(),
                            paths,
                        ));
                    }
                }
            }
            if !any_supported_target {
                if !any_empty_target {
                    unsupported_context_ids.insert(psbc_id);
                }
                all_branches_claimed = false;
                continue;
            }
            if psbc_styles.list().is_some_and(<[Value]>::is_empty) {
                empty_branch_claims.push(psbc_id);
                empty_branch_claims.extend(resolved_ctx.claimed_records);
                continue;
            }
            let mut psbc_refs = Vec::new();
            for reference in psbc_styles
                .list()
                .into_iter()
                .flatten()
                .flat_map(|value| references(value, self.ctx))
            {
                psbc_refs.push(reference?);
            }
            let (color, color_claims) = resolve_style_color(
                &psbc_refs,
                domain,
                self.exchange,
                &mut resolved.losses,
                self.ctx,
            )?;
            let candidate = match color {
                Some(ColorResolution::Candidate(candidate)) => candidate,
                Some(ColorResolution::Ambiguous { .. }) => {
                    if !reported_ambiguous {
                        reported_ambiguous = true;
                        resolved.give_ups.push(StyleGiveUp::UndecodedLoss(
                            StepLossCode::ConflictingScalarColors.note(format!(
                                "STYLED_ITEM #{style_id} has distinct equal-precedence colors; no scalar color is selected and the source style graph remains retained"
                            )),
                        ));
                    }
                    all_branches_claimed = false;
                    continue;
                }
                None => {
                    let mut visited = BTreeSet::new();
                    if contains_null_style(psbc_styles, self.exchange, &mut visited, self.ctx)? {
                        empty_branch_claims.push(psbc_id);
                        empty_branch_claims.extend(resolved_ctx.claimed_records);
                    } else {
                        if !reported_no_color {
                            reported_no_color = true;
                            resolved.give_ups.push(StyleGiveUp::UndecodedLoss(
                                StepLossCode::DecodeWarning.note(format!(
                                    "STYLED_ITEM #{style_id} has no resolved surface color"
                                )),
                            ));
                        }
                        all_branches_claimed = false;
                    }
                    continue;
                }
            };
            let mut claims =
                Vec::with_capacity(2 + resolved_ctx.claimed_records.len() + color_claims.len());
            claims.push(psbc_id);
            claims.push(candidate.id);
            claims.extend(resolved_ctx.claimed_records);
            claims.extend(color_claims);
            branches.push(ResolvedContextBranch {
                psbc_id,
                candidate,
                targets: branch_targets,
                drops: branch_drops,
                claims,
            });
        }

        // Check for equal-precedence collisions where two context branches on
        // the same styled item target the exact same `(target, path)`.
        let mut slot_winner: BTreeMap<(usize, usize, OccurrencePath), ContextSlotState> =
            BTreeMap::new();
        for (branch_index, branch) in branches.iter().enumerate() {
            for (ordinal, _, target_ordinal, _, paths) in &branch.targets {
                for (path_ordinal, path) in paths.iter().enumerate() {
                    let key = (*ordinal, *target_ordinal, path.clone());
                    let entry = (branch_index, path_ordinal);
                    match slot_winner.get_mut(&key) {
                        None => {
                            slot_winner.insert(key, ContextSlotState::Single(entry));
                        }
                        Some(ContextSlotState::Single((winner_idx, winner_path_ord))) => {
                            let current = &branches[*winner_idx].candidate;
                            let incoming = &branch.candidate;
                            let same_rgb = current.color.r() == incoming.color.r()
                                && current.color.g() == incoming.color.g()
                                && current.color.b() == incoming.color.b();
                            if !same_rgb {
                                let prev = *winner_idx;
                                slot_winner.insert(
                                    key,
                                    ContextSlotState::Conflict(BTreeSet::from([
                                        prev,
                                        branch_index,
                                    ])),
                                );
                            } else if incoming.color.a() < current.color.a()
                                || (incoming.color.a() == current.color.a()
                                    && (incoming.id < current.id
                                        || (incoming.id == current.id
                                            && branch.psbc_id < branches[*winner_idx].psbc_id)))
                            {
                                *winner_idx = branch_index;
                                *winner_path_ord = path_ordinal;
                            }
                        }
                        Some(ContextSlotState::Conflict(indices)) => {
                            indices.insert(branch_index);
                        }
                    }
                }
            }
        }

        let mut conflicted_branches = BTreeSet::new();
        for state in slot_winner.values() {
            if let ContextSlotState::Conflict(indices) = state {
                conflicted_branches.extend(indices.iter().copied());
            }
        }
        if !conflicted_branches.is_empty() {
            all_branches_claimed = false;
            if !reported_ambiguous {
                resolved.give_ups.push(StyleGiveUp::UndecodedLoss(
                    StepLossCode::ConflictingScalarColors.note(format!(
                        "STYLED_ITEM #{style_id} has distinct equal-precedence colors; no scalar color is selected and the source style graph remains retained"
                    )),
                ));
            }
        }

        let mut transferred_paths = BTreeSet::new();
        let mut any_claimed_branch = !empty_branch_claims.is_empty();
        resolved.claims.extend(empty_branch_claims);

        for (branch_index, branch) in branches.into_iter().enumerate() {
            if conflicted_branches.contains(&branch_index) {
                continue;
            }
            if !branch.drops.is_empty() {
                resolved.appearances.push(branch.candidate.clone());
            }
            for (ordinal, step) in branch.drops {
                resolved.drops.push(PlannedDrop {
                    key: binding_identity_key(style_id, Some(branch.psbc_id), ordinal, 0, 0),
                    target_step: step,
                });
            }
            for (ordinal, step, target_ordinal, target, paths) in branch.targets {
                for (path_ordinal, path) in paths.into_iter().enumerate() {
                    let key = (ordinal, target_ordinal, path.clone());
                    if !matches!(
                        slot_winner.get(&key),
                        Some(ContextSlotState::Single((winner_idx, winner_path_ord)))
                            if *winner_idx == branch_index && *winner_path_ord == path_ordinal
                    ) {
                        continue;
                    }
                    if self
                        .suppressed_scopes
                        .get(&style_id)
                        .is_some_and(|scope| scope.covers_target(step, Some(&path)))
                    {
                        continue;
                    }
                    transferred_paths.insert(path.clone());
                    resolved.bindings.push(PlannedBinding {
                        context_style_id: Some(branch.psbc_id),
                        ordinal,
                        path_ordinal,
                        target_ordinal,
                        target_step: step,
                        target: target.clone(),
                        path: Some(path),
                        color: branch.candidate.clone(),
                    });
                }
            }
            resolved.claims.extend(branch.claims);
            any_claimed_branch = true;
        }

        if any_claimed_branch {
            resolved.claims.extend(set_claims);
        }
        if !unsupported_context_ids.is_empty() {
            let message = context_style_message(style_id, &unsupported_context_ids, self.exchange);
            resolved
                .give_ups
                .push(StyleGiveUp::UndecodedMessage(message));
        } else if all_branches_claimed {
            resolved.claims.push(style_id);
        }
        let context_targets: BTreeSet<u64> = expanded_targets
            .iter()
            .map(|&(_, step, _, _)| step)
            .collect();
        for path in transferred_paths {
            propagate_suppression(
                style_id,
                &context_targets,
                Some(&path),
                self.exchange,
                &mut self.suppressed_scopes,
                self.ctx,
            )?;
        }
        Ok(())
    }
}

struct ResolvedContextBranch {
    psbc_id: u64,
    candidate: ColorCandidate,
    targets: Vec<(usize, u64, usize, AppearanceTarget, Vec<OccurrencePath>)>,
    drops: Vec<(usize, u64)>,
    claims: Vec<u64>,
}

enum ContextSlotState {
    Single((usize, usize)),
    Conflict(BTreeSet<usize>),
}

fn binding_identity_key(
    style_id: u64,
    context_style_id: Option<u64>,
    ordinal: usize,
    path_ordinal: usize,
    target_ordinal: usize,
) -> IdentityKey {
    match context_style_id {
        None if path_ordinal == 0 => IdentityKey::from(style_id)
            .colon(ordinal)
            .dash(target_ordinal),
        None => IdentityKey::from(style_id)
            .colon(path_ordinal)
            .colon(ordinal)
            .dash(target_ordinal),
        Some(context_id) => IdentityKey::from(style_id)
            .colon(context_id)
            .colon(path_ordinal)
            .colon(ordinal)
            .dash(target_ordinal),
    }
}

fn resolve_style_color(
    style_references: &[u64],
    domain: StyleDomain,
    exchange: &Exchange,
    losses: &mut Vec<LossNote>,
    ctx: &DecodeContext<'_>,
) -> Result<(Option<ColorResolution>, Vec<u64>), CodecError> {
    let mut active = BTreeSet::new();
    let mut color_cache = ColorCache::default();
    let mut invalid_surface_sides = BTreeSet::new();
    let color = combine_color_resolutions(style_references.iter().copied().map(|reference| {
        find_color(
            reference,
            exchange,
            domain,
            ColorSearchState {
                active: &mut active,
                cache: &mut color_cache,
                losses,
                invalid_surface_sides: &mut invalid_surface_sides,
            },
            ctx,
        )
    }))?;
    let color = if color.is_none() && matches!(domain, StyleDomain::Curve | StyleDomain::Point) {
        combine_color_resolutions(style_references.iter().copied().map(|reference| {
            find_color(
                reference,
                exchange,
                StyleDomain::Surface,
                ColorSearchState {
                    active: &mut active,
                    cache: &mut color_cache,
                    losses,
                    invalid_surface_sides: &mut invalid_surface_sides,
                },
                ctx,
            )
        }))?
    } else {
        color
    };
    let claims = color_cache
        .keys()
        .map(|&(id, _)| id)
        .filter(|id| !invalid_surface_sides.contains(id))
        .collect();
    Ok((color, claims))
}

fn propagate_suppression(
    origin: u64,
    origin_targets: &BTreeSet<u64>,
    path: Option<&OccurrencePath>,
    exchange: &Exchange,
    suppressed: &mut HashMap<u64, SuppressedScopes>,
    ctx: &DecodeContext<'_>,
) -> Result<(), CodecError> {
    if origin_targets.is_empty() {
        return Ok(());
    }
    let mut visited = BTreeSet::new();
    visited.insert(origin);
    if let Some(ancestor) = exchange.records().get(origin).and_then(overridden_style) {
        propagate_suppression_at(
            ancestor,
            origin_targets,
            path,
            exchange,
            &mut visited,
            suppressed,
            ctx,
        )?;
    }
    Ok(())
}

fn propagate_suppression_at(
    current: u64,
    origin_targets: &BTreeSet<u64>,
    path: Option<&OccurrencePath>,
    exchange: &Exchange,
    visited: &mut BTreeSet<u64>,
    suppressed: &mut HashMap<u64, SuppressedScopes>,
    ctx: &DecodeContext<'_>,
) -> Result<(), CodecError> {
    if !visited.insert(current) {
        return Ok(());
    }
    let _nested = ctx.enter_nested("step_presentation_style_override_walk")?;
    let current_targets = exchange
        .records()
        .get(current)
        .and_then(styled_item_parts)
        .and_then(|parts| parts.target.reference())
        .map(|target| {
            let mut set_claims = HashSet::new();
            expand_style_targets(target, exchange, &mut set_claims, &mut BTreeSet::new(), ctx)
        })
        .transpose()?
        .unwrap_or_default();
    if !current_targets.is_empty()
        && current_targets
            .iter()
            .all(|target| origin_targets.contains(target))
    {
        suppressed.entry(current).or_default().insert_all(path);
    } else {
        for target in current_targets {
            if origin_targets.contains(&target) {
                suppressed
                    .entry(current)
                    .or_default()
                    .insert_target(target, path);
            }
        }
    }
    if let Some(ancestor) = exchange.records().get(current).and_then(overridden_style) {
        propagate_suppression_at(
            ancestor,
            origin_targets,
            path,
            exchange,
            visited,
            suppressed,
            ctx,
        )?;
    }
    Ok(())
}

fn invisible_body_ids(
    id: u64,
    exchange: &Exchange,
    topology: &TopologyData,
    body_indices: &BTreeMap<String, usize>,
    ctx: &DecodeContext<'_>,
) -> Result<(BTreeSet<BodyId>, bool), CodecError> {
    let mut body_ids = BTreeSet::new();
    let mut walked = BTreeMap::new();
    let supported = collect_invisible_body_ids(
        id,
        exchange,
        topology,
        body_indices,
        &mut walked,
        &mut body_ids,
        ctx,
    )?;
    Ok((body_ids, supported))
}

fn collect_invisible_body_ids(
    id: u64,
    exchange: &Exchange,
    topology: &TopologyData,
    body_indices: &BTreeMap<String, usize>,
    walked: &mut BTreeMap<u64, Option<bool>>,
    body_ids: &mut BTreeSet<BodyId>,
    ctx: &DecodeContext<'_>,
) -> Result<bool, CodecError> {
    if let Some(supported) = walked.get(&id) {
        return Ok(supported.unwrap_or(false));
    }
    let _nested = ctx.enter_nested("step_presentation_invisible_body_walk")?;
    walked.insert(id, None);
    let supported =
        collect_record_body_ids(id, exchange, topology, body_indices, walked, body_ids, ctx)?;
    walked.insert(id, Some(supported));
    Ok(supported)
}

fn collect_record_body_ids(
    id: u64,
    exchange: &Exchange,
    topology: &TopologyData,
    body_indices: &BTreeMap<String, usize>,
    walked: &mut BTreeMap<u64, Option<bool>>,
    body_ids: &mut BTreeSet<BodyId>,
    ctx: &DecodeContext<'_>,
) -> Result<bool, CodecError> {
    if let Some(ids) = topology.body_by_root.get(&id) {
        for body in ids {
            if !body_ids.contains(body) {
                let body = body.clone();
                body_ids.insert(body);
            }
        }
        return Ok(!ids.is_empty());
    }
    let fallback = BodyId::from(ids::data(kind!("body"), id));
    if body_indices.contains_key(fallback.as_str()) {
        body_ids.insert(fallback);
        return Ok(true);
    }
    let Some(record) = exchange.records().get(id) else {
        return Ok(false);
    };
    let mut found_reference = false;
    let mut supported = true;
    if record
        .partials
        .iter()
        .any(|partial| partial.name == "STYLED_ITEM")
        || record
            .partials
            .iter()
            .any(|partial| partial.name == "OVER_RIDING_STYLED_ITEM")
    {
        if let Some(reference) =
            styled_item_parts(record).and_then(|parts| parts.target.reference())
        {
            found_reference = true;
            supported &= collect_invisible_body_ids(
                reference,
                exchange,
                topology,
                body_indices,
                walked,
                body_ids,
                ctx,
            )?;
        }
    } else if record
        .partials
        .iter()
        .any(|partial| super::representation::is_representation_name(&partial.name))
    {
        if let Some(references) = super::representation::items(record) {
            for reference in references {
                found_reference = true;
                supported &= collect_invisible_body_ids(
                    reference,
                    exchange,
                    topology,
                    body_indices,
                    walked,
                    body_ids,
                    ctx,
                )?;
            }
        }
    }
    Ok(found_reference && supported)
}

fn expand_style_targets(
    id: u64,
    exchange: &Exchange,
    typed: &mut HashSet<u64>,
    visited: &mut BTreeSet<u64>,
    ctx: &DecodeContext<'_>,
) -> Result<Vec<u64>, CodecError> {
    if visited.contains(&id) {
        return Ok(Vec::new());
    }
    let _nested = ctx.enter_nested("step_presentation_style_target_walk")?;
    visited.insert(id);
    let Some(record) = exchange.records().get(id) else {
        return Ok(vec![id]);
    };
    let Some(set_name) = record.partials.iter().find_map(|partial| {
        matches!(
            partial.name.as_str(),
            "GEOMETRIC_SET" | "GEOMETRIC_CURVE_SET"
        )
        .then_some(partial.name.as_str())
    }) else {
        return Ok(vec![id]);
    };
    typed.insert(id);
    let mut targets = Vec::new();
    for item in named_parameter(record, set_name, 1)
        .and_then(ValueExt::list)
        .into_iter()
        .flatten()
        .filter_map(ValueExt::reference)
    {
        targets.extend(expand_style_targets(item, exchange, typed, visited, ctx)?);
    }
    Ok(targets)
}

impl_from_source_entity!(tuple AppearanceTarget);

impl_from_source_entity!(struct PresentationItem);

fn appearance_targets(
    id: u64,
    exchange: &Exchange,
    topology: &TopologyData,
    entity_ids: &EntityIds<'_>,
) -> std::vec::Vec<cadmpeg_ir::appearance::AppearanceTarget> {
    let mut targets = Vec::new();
    let found = first_entities(
        id,
        topology,
        |entity| entity_ids.contains(entity),
        |entity| targets.push(entity.into()),
    );
    if !found && exchange.records().contains_key(id) {
        targets.push(AppearanceTarget::Unresolved);
    }
    targets
}

fn presentation_item_appearance_target(item: &PresentationItem) -> Option<AppearanceTarget> {
    Some(match item {
        PresentationItem::Body { body } => AppearanceTarget::Body(body.clone()),
        PresentationItem::Face { face } => AppearanceTarget::Face(face.clone()),
        PresentationItem::Edge { edge } => AppearanceTarget::Edge(edge.clone()),
        PresentationItem::Vertex { vertex } => AppearanceTarget::Vertex(vertex.clone()),
        PresentationItem::Point { point } => AppearanceTarget::Point(point.clone()),
        PresentationItem::Curve { curve } => AppearanceTarget::Curve(curve.clone()),
        PresentationItem::Surface { surface } => AppearanceTarget::Surface(surface.clone()),
        PresentationItem::Tessellation { tessellation } => {
            AppearanceTarget::Tessellation(tessellation.clone())
        }
        _ => return None,
    })
}

fn append_presentation_items(
    id: u64,
    exchange: &Exchange,
    topology: &TopologyData,
    entity_ids: &EntityIds<'_>,
    items: &mut Vec<PresentationItem>,
) {
    if first_entities(
        id,
        topology,
        |entity| entity_ids.contains(entity),
        |entity| items.push(entity.into()),
    ) {
        return;
    }
    if let Some(products) = entity_ids.products.get(&id) {
        items.extend(products.iter().map(|product| PresentationItem::Product {
            product: product.clone(),
        }));
        return;
    }
    items.push(structure_item(id, exchange, entity_ids));
}

fn structure_item(id: u64, exchange: &Exchange, entity_ids: &EntityIds<'_>) -> PresentationItem {
    let source = || PresentationItem::Source {
        source_id: super::step_source_id(id),
    };
    let Some(record) = exchange.records().get(id) else {
        return source();
    };
    let occurrence = ids::product(kind!("occurrence"), id);
    if record.partial("NEXT_ASSEMBLY_USAGE_OCCURRENCE").is_some()
        && entity_ids.occurrences.contains(occurrence.as_str())
    {
        return PresentationItem::Occurrence {
            occurrence: OccurrenceId::from(occurrence),
        };
    }
    let callout = entity_ids.callouts.get(&id).copied();
    let annotation = ids::presentation(kind!("pmi"), callout.unwrap_or(id));
    let annotates = record.partials.iter().any(|partial| {
        partial.name == "DATUM"
            || partial.name == "DATUM_SYSTEM"
            || partial.name.starts_with("DIMENSIONAL_")
            || partial.name.ends_with("_TOLERANCE")
            || super::pmi::is_presentation_annotation(&partial.name)
            || super::pmi::is_callout_name(&partial.name)
    });
    if annotates && entity_ids.pmi.contains(annotation.as_str()) {
        return PresentationItem::Pmi {
            annotation: PmiId::from(annotation),
        };
    }
    source()
}

struct EntityIds<'a> {
    bodies: &'a BTreeMap<String, usize>,
    faces: &'a BTreeMap<String, usize>,
    edges: BTreeSet<&'a str>,
    vertices: BTreeSet<&'a str>,
    points: BTreeSet<&'a str>,
    curves: BTreeSet<&'a str>,
    surfaces: BTreeSet<&'a str>,
    products: &'a BTreeMap<u64, Vec<ProductDefinitionId>>,
    occurrences: BTreeSet<&'a str>,
    pmi: BTreeSet<&'a str>,
    callouts: &'a BTreeMap<u64, u64>,
    tessellations: BTreeSet<String>,
}

impl EntityIds<'_> {
    fn contains(&self, entity: &SourceEntity) -> bool {
        match entity {
            SourceEntity::Body(body) => self.bodies.contains_key(body.as_str()),
            SourceEntity::Face(face) => self.faces.contains_key(face.as_str()),
            SourceEntity::Edge(edge) => self.edges.contains(edge.as_str()),
            SourceEntity::Vertex(vertex) => self.vertices.contains(vertex.as_str()),
            SourceEntity::Point(point) => self.points.contains(point.as_str()),
            SourceEntity::Curve(curve) => self.curves.contains(curve.as_str()),
            SourceEntity::Surface(surface) => self.surfaces.contains(surface.as_str()),
            SourceEntity::Mesh(mesh) => self.tessellations.contains(mesh.as_str()),
        }
    }
}

fn push_scalar_candidate(
    candidates: &mut BTreeMap<AppearanceTarget, NonemptyGroup<(u64, Color)>>,
    target: &AppearanceTarget,
    style_id: u64,
    color: Color,
) -> Result<(), CodecError> {
    if !matches!(
        target,
        AppearanceTarget::Face(_) | AppearanceTarget::Body(_)
    ) {
        return Ok(());
    }
    if !candidates.contains_key(target) {
        let key = match target {
            AppearanceTarget::Face(face) => AppearanceTarget::Face(face.clone()),
            AppearanceTarget::Body(body) => AppearanceTarget::Body(body.clone()),
            _ => return Ok(()),
        };

        candidates.insert(key, NonemptyGroup::new((style_id, color)));
        return Ok(());
    }
    let values = candidates
        .get_mut(target)
        .ok_or_else(|| CodecError::malformed("presentation scalar target was not indexed"))?;
    values.push((style_id, color));
    Ok(())
}

fn collect_identity_indices<'a>(
    identities: impl IntoIterator<Item = &'a str>,
) -> std::collections::BTreeMap<std::string::String, usize> {
    let mut result = BTreeMap::new();
    for (index, identity) in identities.into_iter().enumerate() {
        if let Some(existing) = result.get_mut(identity) {
            *existing = index;
            continue;
        }
        let copy = identity.to_owned();
        result.insert(copy, index);
    }
    result
}

fn overridden_style(style: &RawRecord) -> Option<u64> {
    styled_item_parts(style)
        .and_then(|parts| parts.overridden)
        .and_then(ValueExt::reference)
}

struct StyledItemParts<'a> {
    styles: &'a Value,
    target: &'a Value,
    overridden: Option<&'a Value>,
}

fn styled_item_parts(record: &RawRecord) -> Option<StyledItemParts<'_>> {
    if let Some(partial) = record
        .partials
        .iter()
        .find(|partial| partial.name == "CONTEXT_DEPENDENT_OVER_RIDING_STYLED_ITEM")
    {
        let parameters = partial.parameters.as_slice();
        if parameters.len() >= 5 {
            return Some(StyledItemParts {
                styles: &parameters[1],
                target: &parameters[2],
                overridden: Some(&parameters[3]),
            });
        }
    }
    if let Some(partial) = record
        .partials
        .iter()
        .find(|partial| partial.name == "OVER_RIDING_STYLED_ITEM")
    {
        let parameters = partial.parameters.as_slice();
        let overridden = parameters.last()?;
        if parameters.len() >= 3 {
            let target = parameters.get(parameters.len().checked_sub(2)?)?;
            let styles = parameters.get(parameters.len().checked_sub(3)?)?;
            return Some(StyledItemParts {
                styles,
                target,
                overridden: Some(overridden),
            });
        }
        let styled = record
            .partials
            .iter()
            .find(|partial| partial.name == "STYLED_ITEM")?;
        let styled_parameters = styled.parameters.as_slice();
        let target = styled_parameters.last()?;
        let styles = styled_parameters.get(styled_parameters.len().checked_sub(2)?)?;
        return Some(StyledItemParts {
            styles,
            target,
            overridden: Some(overridden),
        });
    }
    let partial = record
        .partials
        .iter()
        .find(|partial| partial.name == "STYLED_ITEM")?;
    let parameters = partial.parameters.as_slice();
    let target = parameters.last()?;
    let styles = parameters.get(parameters.len().checked_sub(2)?)?;
    Some(StyledItemParts {
        styles,
        target,
        overridden: None,
    })
}

fn is_presentation_style_by_context(record: &RawRecord) -> bool {
    record
        .partials
        .iter()
        .any(|partial| partial.name == "PRESENTATION_STYLE_BY_CONTEXT")
}

fn presentation_style_context(record: &RawRecord) -> Option<&Value> {
    record
        .partials
        .iter()
        .find(|partial| partial.name == "PRESENTATION_STYLE_BY_CONTEXT")
        .and_then(|partial| partial.parameters.last())
}

struct ContextStyleDetails<'a> {
    ids: &'a BTreeSet<u64>,
    exchange: &'a Exchange,
}

impl std::fmt::Display for ContextStyleDetails<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for (index, context_style_id) in self.ids.iter().enumerate() {
            if index > 0 {
                formatter.write_str(", ")?;
            }
            let context = self
                .exchange
                .records()
                .get(*context_style_id)
                .and_then(presentation_style_context)
                .and_then(ValueExt::reference);
            match context {
                Some(context) => write!(formatter, "#{context_style_id} in #{context}")?,
                None => write!(formatter, "#{context_style_id} in unresolved")?,
            }
        }
        Ok(())
    }
}

fn context_style_message(
    style_id: u64,
    ids: &BTreeSet<u64>,
    exchange: &Exchange,
) -> std::string::String {
    let details = ContextStyleDetails { ids, exchange };
    format!(
        "STYLED_ITEM #{style_id} has context-dependent style assignments {details}; no presentation context is selected by the neutral model; those source branches remain opaque"
    )
}

struct ScalarStyleIds<'a>(&'a NonemptyGroup<(u64, Color)>);

impl std::fmt::Display for ScalarStyleIds<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write_separated(
            formatter,
            self.0.iter(),
            ", ",
            |formatter, (style_id, _)| write!(formatter, "#{style_id}"),
        )
    }
}

fn scalar_conflict_message(
    candidates: &NonemptyGroup<(u64, Color)>,
    target: &AppearanceTarget,
) -> std::string::String {
    let style_ids = ScalarStyleIds(candidates);
    format!(
        "independent styled items {style_ids} assign conflicting scalar colors to {target:?}; scalar color omitted and appearance bindings retain every assignment"
    )
}

pub(super) fn styled_item_target(record: &RawRecord) -> Option<u64> {
    styled_item_parts(record).and_then(|parts| parts.target.reference())
}

fn style_application_order(
    id: u64,
    exchange: &Exchange,
    ctx: &DecodeContext<'_>,
) -> Result<(bool, Option<u32>), CodecError> {
    let depth = style_depth(id, exchange, &mut BTreeSet::new(), ctx)?;
    Ok((depth.is_none(), depth))
}

fn style_depth(
    id: u64,
    exchange: &Exchange,
    active: &mut BTreeSet<u64>,
    ctx: &DecodeContext<'_>,
) -> Result<Option<u32>, CodecError> {
    if active.contains(&id) {
        return Ok(None);
    }
    let _nested = ctx.enter_nested("step_presentation_style_depth_walk")?;
    active.insert(id);
    let result = if let Some(style) = exchange.records().get(id) {
        if let Some(base) = overridden_style(style) {
            style_depth(base, exchange, active, ctx)?.and_then(|depth| depth.checked_add(1))
        } else {
            Some(0)
        }
    } else {
        None
    };
    active.remove(&id);
    Ok(result)
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum SurfaceSideRank {
    NoUsage,
    Negative,
    Positive,
    Both,
}

#[derive(Clone)]
struct ColorCandidate {
    rank: SurfaceSideRank,
    id: u64,
    color: Color,
    name: Option<String>,
}

#[derive(Clone)]
enum ColorResolution {
    Candidate(ColorCandidate),
    Ambiguous { rank: SurfaceSideRank },
}

type CachedColor = Option<ColorResolution>;

impl ColorResolution {
    fn priority(&self) -> SurfaceSideRank {
        match self {
            Self::Candidate(candidate) => candidate.rank,
            Self::Ambiguous { rank } => *rank,
        }
    }

    fn with_min_rank(self, rank: SurfaceSideRank) -> Self {
        match self {
            Self::Candidate(mut candidate) => {
                candidate.rank = candidate.rank.max(rank);
                Self::Candidate(candidate)
            }
            Self::Ambiguous {
                rank: candidate_rank,
            } => Self::Ambiguous {
                rank: candidate_rank.max(rank),
            },
        }
    }
}

fn combine_color_resolutions(
    resolutions: impl IntoIterator<Item = Result<CachedColor, CodecError>>,
) -> Result<CachedColor, CodecError> {
    let mut best_priority = None;
    let mut best = None;
    let mut ambiguous = false;
    for resolution in resolutions {
        let Some(resolution) = resolution? else {
            continue;
        };
        let priority = resolution.priority();
        let replace = best_priority.is_none_or(|current| priority > current);
        if replace {
            let is_ambiguous = matches!(&resolution, ColorResolution::Ambiguous { .. });
            best_priority = Some(priority);
            best = match resolution {
                ColorResolution::Candidate(candidate) => Some(candidate),
                ColorResolution::Ambiguous { .. } => None,
            };
            ambiguous = is_ambiguous;
            continue;
        }
        if best_priority == Some(priority) {
            match resolution {
                ColorResolution::Candidate(candidate) => {
                    let Some(current) = best.as_mut() else {
                        ambiguous = true;
                        continue;
                    };
                    let same_rgb = current.color.r() == candidate.color.r()
                        && current.color.g() == candidate.color.g()
                        && current.color.b() == candidate.color.b();
                    if !same_rgb {
                        ambiguous = true;
                    } else if candidate.color.a() < current.color.a()
                        || (candidate.color.a() == current.color.a() && candidate.id < current.id)
                    {
                        *current = candidate;
                    }
                }
                ColorResolution::Ambiguous { .. } => ambiguous = true,
            }
        }
    }
    let Some(rank) = best_priority else {
        return Ok(None);
    };
    if ambiguous {
        Ok(Some(ColorResolution::Ambiguous { rank }))
    } else {
        Ok(best.map(ColorResolution::Candidate))
    }
}

#[derive(Default)]
struct ColorCache {
    inline: [Option<((u64, StyleDomain), CachedColor)>; 8],
    overflow: BTreeMap<(u64, StyleDomain), CachedColor>,
}

impl ColorCache {
    fn get(&self, key: &(u64, StyleDomain)) -> Option<&Option<ColorResolution>> {
        for slot in &self.inline {
            let Some((stored, value)) = slot else {
                break;
            };
            if stored == key {
                return Some(value);
            }
        }

        self.overflow.get(key)
    }

    fn insert(&mut self, key: (u64, StyleDomain), value: CachedColor) {
        for slot in &mut self.inline {
            match slot {
                Some((stored, cached)) if *stored == key => {
                    *cached = value;
                    return;
                }
                None => {
                    *slot = Some((key, value));
                    return;
                }
                Some(_) => {}
            }
        }
        self.overflow.insert(key, value);
    }

    fn keys(&self) -> impl Iterator<Item = &(u64, StyleDomain)> {
        self.inline
            .iter()
            .filter_map(|slot| slot.as_ref().map(|(key, _)| key))
            .chain(self.overflow.keys())
    }
}

struct ColorSearchState<'a> {
    active: &'a mut BTreeSet<u64>,
    cache: &'a mut ColorCache,
    losses: &'a mut Vec<LossNote>,
    invalid_surface_sides: &'a mut BTreeSet<u64>,
}

fn find_color(
    id: u64,
    exchange: &Exchange,
    domain: StyleDomain,
    state: ColorSearchState<'_>,
    ctx: &DecodeContext<'_>,
) -> Result<CachedColor, CodecError> {
    let ColorSearchState {
        active,
        cache,
        losses,
        invalid_surface_sides,
    } = state;
    if let Some(result) = cache.get(&(id, domain)) {
        return Ok(result.clone());
    }
    let Some(record) = exchange.records().get(id) else {
        return Ok(None);
    };
    if is_presentation_style_by_context(record) {
        return Ok(None);
    }
    if active.contains(&id) {
        return Ok(None);
    }
    let record_domain = record.partials.iter().find_map(|partial| {
        if partial.name.starts_with("SURFACE_STYLE") {
            Some(StyleDomain::Surface)
        } else if partial.name == "CURVE_STYLE" {
            Some(StyleDomain::Curve)
        } else if partial.name == "POINT_STYLE" {
            Some(StyleDomain::Point)
        } else {
            None
        }
    });
    if record_domain.is_some_and(|candidate| domain != StyleDomain::Any && candidate != domain) {
        return Ok(None);
    }
    let _nested = ctx.enter_nested("step_presentation_color_walk")?;
    active.insert(id);
    let transparency = if domain == StyleDomain::Surface {
        surface_transparency(id, record, exchange, losses, ctx)?
    } else {
        None
    };
    let result = (|| -> Result<CachedColor, CodecError> {
        let side_rank = if domain == StyleDomain::Surface {
            let Some(rank) = surface_side_rank(id, record, losses, invalid_surface_sides) else {
                return Ok(None);
            };
            rank
        } else {
            SurfaceSideRank::NoUsage
        };
        let name = record.simple_name().or_else(|| {
            record.partials.iter().find_map(|partial| {
                matches!(
                    partial.name.as_str(),
                    "COLOUR_RGB" | "DRAUGHTING_PRE_DEFINED_COLOUR"
                )
                .then_some(partial.name.as_str())
            })
        });
        match name {
            Some("COLOUR_RGB") => {
                let Some(rgb) = record
                    .partials
                    .iter()
                    .find(|partial| partial.name == "COLOUR_RGB")
                else {
                    return Ok(None);
                };
                let offset = usize::from(record.partials.len() == 1);
                let Some(r) = rgb.parameters.get(offset).and_then(ValueExt::number) else {
                    return Ok(None);
                };
                let Some(g) = rgb.parameters.get(offset + 1).and_then(ValueExt::number) else {
                    return Ok(None);
                };
                let Some(b) = rgb.parameters.get(offset + 2).and_then(ValueExt::number) else {
                    return Ok(None);
                };
                let name_value = if record.partials.len() == 1 {
                    rgb.parameters.first()
                } else {
                    record
                        .partials
                        .iter()
                        .find(|partial| partial.name == "COLOUR_SPECIFICATION")
                        .and_then(|partial| partial.parameters.first())
                };
                let Some(color) = Color::new(r, g, b, 1.0) else {
                    return Ok(None);
                };
                let name = name_value.and_then(|value| {
                    decode_text(
                        exchange,
                        value,
                        losses,
                        id,
                        "colour name",
                        StepLossCode::AttributeStringInvalid,
                    )
                });
                Ok(Some(ColorResolution::Candidate(ColorCandidate {
                    rank: side_rank,
                    id,
                    color,
                    name,
                })))
            }
            Some("DRAUGHTING_PRE_DEFINED_COLOUR") => {
                let name_value = if record.partials.len() == 1 {
                    record.parameter(0)
                } else {
                    record
                        .partials
                        .iter()
                        .find(|partial| partial.name == "PRE_DEFINED_ITEM")
                        .and_then(|partial| partial.parameters.first())
                };
                let Some(name_value) = name_value else {
                    return Ok(None);
                };
                let Some(name) = decode_text(
                    exchange,
                    name_value,
                    losses,
                    id,
                    "predefined colour name",
                    StepLossCode::AttributeStringInvalid,
                ) else {
                    return Ok(None);
                };
                Ok(predefined(&name).map(|color| {
                    ColorResolution::Candidate(ColorCandidate {
                        rank: side_rank,
                        id,
                        color,
                        name: Some(name),
                    })
                }))
            }
            _ => combine_color_resolutions(
                record
                    .partials
                    .iter()
                    .flat_map(|partial| partial.parameters.iter())
                    .flat_map(|value| references(value, ctx))
                    .map(|reference| {
                        let reference = reference?;
                        find_color(
                            reference,
                            exchange,
                            domain,
                            ColorSearchState {
                                active: &mut *active,
                                cache: &mut *cache,
                                losses: &mut *losses,
                                invalid_surface_sides: &mut *invalid_surface_sides,
                            },
                            ctx,
                        )
                    })
                    .map(|result| {
                        result.map(|candidate| {
                            candidate.map(|candidate| candidate.with_min_rank(side_rank))
                        })
                    }),
            ),
        }
    })();
    active.remove(&id);
    let mut result = result?;
    if let Some(transparency) = transparency {
        match result.as_mut() {
            Some(ColorResolution::Candidate(candidate)) => {
                candidate.color = candidate
                    .color
                    .with_alpha(transparency.get())
                    .map_or(candidate.color, Color::invert_alpha);
            }
            Some(ColorResolution::Ambiguous { .. }) => {}
            None => {}
        }
    }
    cache.insert((id, domain), result.clone());
    Ok(result)
}

struct TransparencyDetails<'a>(&'a [(u64, f64)]);

impl std::fmt::Display for TransparencyDetails<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write_separated(
            formatter,
            self.0,
            ", ",
            |formatter, (property_id, transparency)| {
                write!(formatter, "#{property_id}={transparency}")
            },
        )
    }
}

fn surface_transparency(
    id: u64,
    record: &RawRecord,
    exchange: &Exchange,
    losses: &mut Vec<LossNote>,
    ctx: &DecodeContext<'_>,
) -> Result<Option<Fraction>, CodecError> {
    // `surface_style_element_select` admits a transparency only through a
    // rendering's properties.
    for transparent_id in record
        .partials
        .iter()
        .filter(|partial| partial.name == "SURFACE_SIDE_STYLE")
        .flat_map(|partial| {
            partial
                .parameters
                .iter()
                .flat_map(|value| references(value, ctx))
        })
    {
        let transparent_id = transparent_id?;
        let misplaced = exchange.records().get(transparent_id).is_some_and(|style| {
            style
                .partials
                .iter()
                .any(|partial| partial.name == "SURFACE_STYLE_TRANSPARENT")
        });
        if misplaced {
            losses.push(StepLossCode::SurfaceTransparencyMisplaced.note(format!(
                "SURFACE_SIDE_STYLE #{id} lists SURFACE_STYLE_TRANSPARENT #{transparent_id} outside a rendering; transparency omitted"
            )));
        }
    }
    let mut stated = Vec::new();
    for property_id in record
        .partials
        .iter()
        .filter(|partial| partial.name == "SURFACE_STYLE_RENDERING_WITH_PROPERTIES")
        .flat_map(|partial| {
            partial
                .parameters
                .iter()
                .flat_map(|value| references(value, ctx))
        })
    {
        let property_id = property_id?;
        let Some(property) = exchange.records().get(property_id) else {
            continue;
        };
        let Some(transparency) = property
            .partials
            .iter()
            .find(|partial| partial.name == "SURFACE_STYLE_TRANSPARENT")
            .and_then(|partial| partial.parameters.first())
            .and_then(ValueExt::typed_number)
            .filter(|transparency| transparency.is_finite())
        else {
            continue;
        };
        stated.push((property_id, transparency));
    }
    let (admitted, outside): (Vec<_>, Vec<_>) = stated
        .into_iter()
        .partition(|&(_, transparency)| Fraction::new(transparency).is_some());
    let (selected, reading) = match (admitted.as_slice(), outside.as_slice()) {
        ([], []) => return Ok(None),
        ([(_, transparency)], _) => (*transparency, "the value inside the range is read"),
        ([], [(_, transparency)]) => (
            transparency.clamp(0.0, 1.0),
            "the nearer end of the range is read",
        ),
        ([], several) | (several, _) => {
            let details = TransparencyDetails(several);
            let message = format!(
                "surface style rendering #{id} has conflicting transparency properties ({details}); transparency omitted"
            );
            losses.push(StepLossCode::SurfaceTransparencyConflict.note(message));
            return Ok(None);
        }
    };
    if !outside.is_empty() {
        let details = TransparencyDetails(&outside);
        losses.push(StepLossCode::SurfaceTransparencyOutOfRange.note(format!(
            "surface style rendering #{id} has a transparency outside 0.0..=1.0 ({details}); {reading}"
        )));
    }
    Ok(Fraction::new(selected))
}

fn surface_side_rank(
    id: u64,
    record: &RawRecord,
    losses: &mut Vec<LossNote>,
    invalid_surface_sides: &mut BTreeSet<u64>,
) -> Option<SurfaceSideRank> {
    let Some(partial) = record
        .partials
        .iter()
        .find(|partial| partial.name == "SURFACE_STYLE_USAGE")
    else {
        return Some(SurfaceSideRank::NoUsage);
    };
    let Some(side) = partial.parameters.first().and_then(ValueExt::enumeration) else {
        invalid_surface_sides.insert(id);
        losses.push(StepLossCode::SurfaceSideInvalid.note(format!(
            "SURFACE_STYLE_USAGE #{id} has no valid surface_side; style omitted"
        )));
        return None;
    };
    match side {
        "BOTH" => Some(SurfaceSideRank::Both),
        "POSITIVE" => Some(SurfaceSideRank::Positive),
        "NEGATIVE" => Some(SurfaceSideRank::Negative),
        _ => {
            invalid_surface_sides.insert(id);
            let message = format!(
                "SURFACE_STYLE_USAGE #{id} has invalid surface_side .{side}.; style omitted"
            );
            losses.push(StepLossCode::SurfaceSideInvalid.note(message));
            None
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum StyleDomain {
    Any,
    Surface,
    Curve,
    Point,
}

fn style_domain(
    id: u64,
    exchange: &Exchange,
    domains: &mut BTreeMap<u64, StyleDomain>,
    ctx: &DecodeContext<'_>,
) -> Result<StyleDomain, CodecError> {
    style_domain_at(id, exchange, &mut BTreeSet::new(), domains, ctx)
}

fn style_domain_at(
    id: u64,
    exchange: &Exchange,
    active: &mut BTreeSet<u64>,
    domains: &mut BTreeMap<u64, StyleDomain>,
    ctx: &DecodeContext<'_>,
) -> Result<StyleDomain, CodecError> {
    if let Some(domain) = domains.get(&id) {
        return Ok(*domain);
    }
    if active.contains(&id) {
        return Ok(StyleDomain::Any);
    }
    let _nested = ctx.enter_nested("step_presentation_style_domain_walk")?;
    let domain = record_style_domain(id, exchange, active, domains, ctx)?;
    domains.insert(id, domain);
    Ok(domain)
}

fn record_style_domain(
    id: u64,
    exchange: &Exchange,
    active: &mut BTreeSet<u64>,
    domains: &mut BTreeMap<u64, StyleDomain>,
    ctx: &DecodeContext<'_>,
) -> Result<StyleDomain, CodecError> {
    let Some(record) = exchange.records().get(id) else {
        return Ok(StyleDomain::Any);
    };
    let set_name = record.partials.iter().find_map(|partial| {
        matches!(
            partial.name.as_str(),
            "GEOMETRIC_SET" | "GEOMETRIC_CURVE_SET"
        )
        .then_some(partial.name.as_str())
    });
    if let Some(set_name) = set_name {
        active.insert(id);
        let mut first = None;
        let mut same = true;
        for member in named_parameter(record, set_name, 1)
            .and_then(ValueExt::list)
            .into_iter()
            .flatten()
            .filter_map(ValueExt::reference)
        {
            let domain = style_domain_at(member, exchange, active, domains, ctx)?;
            if first.is_some_and(|first| first != domain) {
                same = false;
            }
            if first.is_none() {
                first = Some(domain);
            }
        }
        active.remove(&id);
        if let Some(first) = first {
            return Ok(if same { first } else { StyleDomain::Any });
        }
    }
    let mut domain = StyleDomain::Any;
    for partial in &record.partials {
        match partial.name.as_str() {
            "POINT"
            | "CARTESIAN_POINT"
            | "CYLINDRICAL_POINT"
            | "SPHERICAL_POINT"
            | "POLAR_POINT"
            | "POINT_ON_CURVE"
            | "POINT_ON_EDGE_CURVE"
            | "POINT_ON_FACE_SURFACE"
            | "POINT_ON_LINE"
            | "POINT_ON_PLANE"
            | "POINT_ON_SURFACE"
            | "POINT_REPLICA"
            | "APLL_POINT"
            | "APLL_POINT_WITH_SURFACE"
            | "IMPLICIT_PLANAR_INTERSECTION_POINT"
            | "IMPLICIT_PLANAR_PROJECTION_POINT"
            | "IMPLICIT_POINT_ON_PLANE"
            | "VERTEX"
            | "VERTEX_POINT"
            | "TESSELLATED_VERTEX"
            | "TESSELLATED_VERTEX_POINT"
            | "TRIANGLE_VERTEX"
            | "VERTEX_SHELL" => return Ok(StyleDomain::Point),
            "ADVANCED_FACE"
            | "FACE"
            | "FACE_SURFACE"
            | "ORIENTED_FACE"
            | "SUBFACE"
            | "COMPLEX_TRIANGULATED_FACE"
            | "CUBIC_BEZIER_TRIANGULATED_FACE"
            | "TESSELLATED_FACE"
            | "TESSELLATED_FACE_SURFACE"
            | "TRIANGULATED_FACE"
            | "SURFACE"
            | "BOUNDED_SURFACE"
            | "B_SPLINE_SURFACE"
            | "B_SPLINE_SURFACE_WITH_KNOTS"
            | "BEZIER_SURFACE"
            | "QUASI_UNIFORM_SURFACE"
            | "RATIONAL_B_SPLINE_SURFACE"
            | "UNIFORM_SURFACE"
            | "LOCALLY_REFINED_SPLINE_SURFACE"
            | "RATIONAL_LOCALLY_REFINED_SPLINE_SURFACE"
            | "CURVE_BOUNDED_SURFACE"
            | "RECTANGULAR_COMPOSITE_SURFACE"
            | "RECTANGULAR_TRIMMED_SURFACE"
            | "ELEMENTARY_SURFACE"
            | "PLANE"
            | "CYLINDER"
            | "CYLINDRICAL_SURFACE"
            | "CONE"
            | "CONICAL_SURFACE"
            | "SPHERE"
            | "SPHERICAL_SURFACE"
            | "TORUS"
            | "DEGENERATE_TORUS"
            | "TOROIDAL_SURFACE"
            | "DEGENERATE_TOROIDAL_SURFACE"
            | "DUPIN_CYCLIDE_SURFACE"
            | "OFFSET_SURFACE"
            | "ORIENTED_SURFACE"
            | "SURFACE_REPLICA"
            | "SWEPT_SURFACE"
            | "SURFACE_OF_LINEAR_EXTRUSION"
            | "SURFACE_OF_REVOLUTION"
            | "SURFACE_CURVE_SWEPT_SURFACE"
            | "FIXED_REFERENCE_SWEPT_SURFACE"
            | "CLOSED_SHELL"
            | "OPEN_SHELL"
            | "OPEN_CLOSED_SHELL"
            | "ORIENTED_CLOSED_SHELL"
            | "ORIENTED_OPEN_SHELL"
            | "SURFACED_OPEN_SHELL"
            | "TESSELLATED_CLOSED_SHELL"
            | "TESSELLATED_OPEN_SHELL"
            | "TESSELLATED_SHELL"
            | "BREP_WITH_VOIDS"
            | "FACETED_BREP"
            | "MANIFOLD_SOLID_BREP"
            | "CSG_SOLID"
            | "CSG_SOLID_2D"
            | "CSG_PRIMITIVE_SOLID_2D"
            | "HALF_SPACE_SOLID"
            | "EXTRUDED_AREA_SOLID"
            | "EXTRUDED_FACE_SOLID"
            | "EXTRUDED_FACE_SOLID_WITH_DRAFT_ANGLE"
            | "EXTRUDED_FACE_SOLID_WITH_TRIM_CONDITIONS"
            | "REVOLVED_AREA_SOLID"
            | "REVOLVED_FACE_SOLID"
            | "REVOLVED_FACE_SOLID_WITH_TRIM_CONDITIONS"
            | "SWEPT_AREA_SOLID"
            | "SWEPT_DISK_SOLID"
            | "SWEPT_FACE_SOLID"
            | "SURFACE_CURVE_SWEPT_AREA_SOLID"
            | "RULED_SURFACE_SWEPT_AREA_SOLID"
            | "THICKENED_FACE_SOLID"
            | "SHELLED_SOLID"
            | "COMPLEX_SHELLED_SOLID"
            | "DOUBLE_OFFSET_SHELLED_SOLID"
            | "SCULPTURED_SOLID"
            | "CYCLIDE_SEGMENT_SOLID"
            | "SOLID_REPLICA"
            | "MODIFIED_SOLID"
            | "MODIFIED_SOLID_WITH_PLACED_CONFIGURATION"
            | "EDGE_BLENDED_SOLID"
            | "TRACK_BLENDED_SOLID"
            | "TRACK_BLENDED_SOLID_WITH_END_CONDITIONS"
            | "SOLID_WITH_ANGLE_BASED_CHAMFER"
            | "SOLID_WITH_CHAMFERED_EDGES"
            | "SOLID_WITH_CIRCULAR_PATTERN"
            | "SOLID_WITH_CIRCULAR_POCKET"
            | "SOLID_WITH_CIRCULAR_PROTRUSION"
            | "SOLID_WITH_CONICAL_BOTTOM_ROUND_HOLE"
            | "SOLID_WITH_CONSTANT_RADIUS_EDGE_BLEND"
            | "SOLID_WITH_DEPRESSION"
            | "SOLID_WITH_DOUBLE_OFFSET_CHAMFER"
            | "SOLID_WITH_GENERAL_POCKET"
            | "SOLID_WITH_GENERAL_PROTRUSION"
            | "SOLID_WITH_GROOVE"
            | "SOLID_WITH_HOLE"
            | "SOLID_WITH_INCOMPLETE_CIRCULAR_PATTERN"
            | "SOLID_WITH_INCOMPLETE_RECTANGULAR_PATTERN"
            | "SOLID_WITH_POCKET"
            | "SOLID_WITH_PROTRUSION"
            | "SOLID_WITH_RECTANGULAR_PATTERN"
            | "SOLID_WITH_RECTANGULAR_POCKET"
            | "SOLID_WITH_RECTANGULAR_PROTRUSION"
            | "SOLID_WITH_SHAPE_ELEMENT_PATTERN"
            | "SOLID_WITH_SINGLE_OFFSET_CHAMFER"
            | "SOLID_WITH_SLOT"
            | "SOLID_WITH_SPHERICAL_BOTTOM_ROUND_HOLE"
            | "SOLID_WITH_STRAIGHT_SLOT"
            | "SOLID_WITH_TEE_SECTION_SLOT"
            | "SOLID_WITH_THROUGH_DEPRESSION"
            | "SOLID_WITH_TRAPEZOIDAL_SECTION_SLOT"
            | "SOLID_WITH_VARIABLE_RADIUS_EDGE_BLEND"
            | "TESSELLATED_SOLID"
            | "RIGHT_ANGULAR_WEDGE"
            | "RIGHT_CIRCULAR_CONE"
            | "RIGHT_CIRCULAR_CYLINDER"
            | "ECCENTRIC_CONE" => domain = StyleDomain::Surface,
            "CURVE"
            | "CURVE_11"
            | "BOUNDED_CURVE"
            | "BOUNDED_CURVE_WITH_LENGTH"
            | "B_SPLINE_CURVE"
            | "B_SPLINE_CURVE_WITH_KNOTS"
            | "BEZIER_CURVE"
            | "QUASI_UNIFORM_CURVE"
            | "RATIONAL_B_SPLINE_CURVE"
            | "UNIFORM_CURVE"
            | "LOCALLY_REFINED_SPLINE_CURVE"
            | "RATIONAL_LOCALLY_REFINED_SPLINE_CURVE"
            | "COMPOSITE_CURVE"
            | "COMPOSITE_CURVE_ON_SURFACE"
            | "BOUNDARY_CURVE"
            | "BOUNDARY_CURVE_OF_B_SPLINE_OR_RECTANGULAR_COMPOSITE_SURFACE"
            | "OUTER_BOUNDARY_CURVE"
            | "BOUNDED_SURFACE_CURVE"
            | "SURFACE_CURVE"
            | "INTERSECTION_CURVE"
            | "SEAM_CURVE"
            | "PROJECTION_CURVE"
            | "PCURVE"
            | "BOUNDED_PCURVE"
            | "DEGENERATE_PCURVE"
            | "EVALUATED_DEGENERATE_PCURVE"
            | "LINE_ON_PLANE_PCURVE"
            | "OFFSET_CURVE_2D"
            | "OFFSET_CURVE_3D"
            | "CURVE_REPLICA"
            | "TRIMMED_CURVE"
            | "EDGE_BOUNDED_CURVE_WITH_LENGTH"
            | "IMPLICIT_INTERSECTION_CURVE"
            | "IMPLICIT_MODEL_INTERSECTION_CURVE"
            | "IMPLICIT_PLANAR_CURVE"
            | "IMPLICIT_PROJECTED_CURVE"
            | "IMPLICIT_SILHOUETTE_CURVE"
            | "LINE"
            | "POLYLINE"
            | "CIRCLE"
            | "ELLIPSE"
            | "HYPERBOLA"
            | "PARABOLA"
            | "EDGE"
            | "EDGE_CURVE"
            | "ORIENTED_EDGE"
            | "SUBEDGE"
            | "CUBIC_BEZIER_TESSELLATED_EDGE"
            | "CUBIC_TESSELLATED_CONNECTING_EDGE"
            | "TESSELLATED_CONNECTING_EDGE"
            | "TESSELLATED_EDGE"
            | "TESSELLATED_EDGE_CURVE"
            | "TRIANGLE_EDGE"
            | "WIRE_SHELL"
                if domain == StyleDomain::Any =>
            {
                domain = StyleDomain::Curve;
            }
            _ => {}
        }
    }
    Ok(domain)
}

fn collect_style_ancestors(
    origin: u64,
    current: u64,
    exchange: &Exchange,
    active: &mut Vec<u64>,
    styles_by_ancestor: &mut HashMap<u64, Vec<u64>>,
    ctx: &DecodeContext<'_>,
) -> Result<(), CodecError> {
    if active.contains(&current) {
        return Ok(());
    }
    styles_by_ancestor.entry(current).or_default().push(origin);
    let Some(base) = exchange.records().get(current).and_then(overridden_style) else {
        return Ok(());
    };
    let _nested = ctx.enter_nested("step_presentation_style_inheritance_walk")?;
    active.push(current);
    collect_style_ancestors(origin, base, exchange, active, styles_by_ancestor, ctx)?;
    active.pop();
    Ok(())
}

fn contains_null_style(
    value: &Value,
    exchange: &Exchange,
    visited: &mut BTreeSet<u64>,
    ctx: &DecodeContext<'_>,
) -> Result<bool, CodecError> {
    let _nested = ctx.enter_nested("step_presentation_null_style_walk")?;
    match value {
        Value::Typed(name, _) if name == "NULL_STYLE" => Ok(true),
        Value::Typed(_, value) => contains_null_style(value, exchange, visited, ctx),
        Value::List(values) => {
            for value in values {
                if contains_null_style(value, exchange, visited, ctx)? {
                    return Ok(true);
                }
            }
            Ok(false)
        }
        Value::Reference(id) if !visited.contains(id) => {
            visited.insert(*id);
            if let Some(record) = exchange.records().get(*id) {
                for value in record
                    .partials
                    .iter()
                    .flat_map(|partial| partial.parameters.iter())
                {
                    if contains_null_style(value, exchange, visited, ctx)? {
                        return Ok(true);
                    }
                }
            }
            Ok(false)
        }
        _ => Ok(false),
    }
}

fn invisible_occurrence_index(
    target: u64,
    exchange: &Exchange,
    occurrence_indices_by_id: &HashMap<String, usize>,
    cdsr_by_relationship: &BTreeMap<u64, Option<u64>>,
) -> Option<usize> {
    let record = exchange.records().get(target)?;
    let partial = record.partial("CONTEXT_DEPENDENT_OVER_RIDING_STYLED_ITEM")?;
    let context_items = partial.parameters.last().and_then(ValueExt::list)?;
    if context_items.len() != 1 {
        return None;
    }
    let context_id = context_items[0].reference()?;
    let cdsr_id = if exchange
        .records()
        .get(context_id)?
        .partial("CONTEXT_DEPENDENT_SHAPE_REPRESENTATION")
        .is_some()
    {
        context_id
    } else {
        (*cdsr_by_relationship.get(&context_id)?)?
    };
    let cdsr_record = exchange.records().get(cdsr_id)?;
    let pds_id = named_parameter(cdsr_record, "CONTEXT_DEPENDENT_SHAPE_REPRESENTATION", 1)
        .and_then(ValueExt::reference)?;
    let pds_record = exchange.records().get(pds_id)?;
    let usage_id =
        named_parameter(pds_record, "PRODUCT_DEFINITION_SHAPE", 2).and_then(ValueExt::reference)?;
    let expected_id = ids::product(kind!("occurrence"), usage_id);
    occurrence_indices_by_id.get(expected_id.as_str()).copied()
}

fn cdorsi_has_no_color_style(
    record: &RawRecord,
    exchange: &Exchange,
    ctx: &DecodeContext<'_>,
) -> Result<bool, CodecError> {
    let styles = if let Some(parts) = styled_item_parts(record) {
        Some(parts.styles)
    } else {
        record
            .partial("CONTEXT_DEPENDENT_OVER_RIDING_STYLED_ITEM")
            .and_then(|partial| (partial.parameters.len() >= 5).then(|| &partial.parameters[1]))
    };
    let Some(styles) = styles else {
        return Ok(false);
    };
    if styles.list().is_some_and(<[Value]>::is_empty) {
        return Ok(true);
    }
    contains_null_style(styles, exchange, &mut BTreeSet::new(), ctx)
}

fn predefined(name: &str) -> Option<Color> {
    let (r, g, b) = if name.eq_ignore_ascii_case("black") {
        (0.0, 0.0, 0.0)
    } else if name.eq_ignore_ascii_case("white") {
        (1.0, 1.0, 1.0)
    } else if name.eq_ignore_ascii_case("red") {
        (1.0, 0.0, 0.0)
    } else if name.eq_ignore_ascii_case("green") {
        (0.0, 1.0, 0.0)
    } else if name.eq_ignore_ascii_case("blue") {
        (0.0, 0.0, 1.0)
    } else if name.eq_ignore_ascii_case("yellow") {
        (1.0, 1.0, 0.0)
    } else if name.eq_ignore_ascii_case("magenta") {
        (1.0, 0.0, 1.0)
    } else if name.eq_ignore_ascii_case("cyan") {
        (0.0, 1.0, 1.0)
    } else {
        return None;
    };
    Color::new(r, g, b, 1.0)
}
#[cfg(test)]
pub(crate) mod tests;
