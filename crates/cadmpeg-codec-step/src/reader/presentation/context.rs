// SPDX-License-Identifier: Apache-2.0
//! Occurrence-context resolution for `PRESENTATION_STYLE_BY_CONTEXT`.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::AppearanceTarget;
use cadmpeg_ir::design::selection::{OccurrencePath, PathStep, StepRef};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::TessellationId;
use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::tessellation::Meshed;
use cadmpeg_ir::topology::owners::EntityOwners;

use super::super::{named_parameter, RecordExt, ValueExt};
use crate::ids::{self, kind};
use crate::parse::{Exchange, RawRecord, Value};

/// Product-definition, occurrence, and entity-ownership lookups used to
/// resolve occurrence-scoped style contexts against the admitted neutral IR.
pub(super) struct OccurrenceGraph<'a> {
    prototypes: HashMap<&'a OccurrenceId, &'a ProductDefinitionId>,
    owners: HashMap<&'a OccurrenceId, &'a ProductDefinitionId>,
    children: HashMap<&'a ProductDefinitionId, Vec<&'a OccurrenceId>>,
    body_owners: HashMap<&'a str, BTreeSet<&'a ProductDefinitionId>>,
    holders: EntityOwners<'a>,
    mesh_owners: HashMap<&'a TessellationId, BTreeSet<&'a ProductDefinitionId>>,
}

impl<'a> OccurrenceGraph<'a> {
    pub(super) fn of(ir: &'a CadIr) -> Self {
        let mut prototypes = HashMap::with_capacity(ir.model.occurrences.len());
        for occurrence in &ir.model.occurrences {
            prototypes.insert(&occurrence.id, &occurrence.prototype);
        }
        let listed: HashMap<_, _> =
            cadmpeg_ir::products::first_listing(&ir.model.product_definitions, |definition| {
                &definition.occurrences
            });
        let owners = listed
            .into_iter()
            .map(|(occurrence, definition)| (occurrence, &definition.id))
            .collect();
        let mut children: HashMap<&'a ProductDefinitionId, Vec<&'a OccurrenceId>> = HashMap::new();
        let mut body_owners: HashMap<&'a str, BTreeSet<&'a ProductDefinitionId>> = HashMap::new();
        for definition in &ir.model.product_definitions {
            if !definition.occurrences.is_empty() {
                let entry = children.entry(&definition.id).or_default();
                for occurrence in &definition.occurrences {
                    entry.push(occurrence);
                }
            }
            for body in &definition.bodies {
                let owners = body_owners.entry(body.as_str()).or_default();
                owners.insert(&definition.id);
            }
        }

        let mut mesh_owners: HashMap<&'a TessellationId, BTreeSet<&'a ProductDefinitionId>> =
            HashMap::new();
        for mesh in &ir.model.tessellations {
            match &mesh.of {
                Meshed::Definition { definition, .. } | Meshed::Display { definition } => {
                    mesh_owners.entry(&mesh.id).or_default().insert(definition);
                }
                Meshed::Body { body, .. } => {
                    if let Some(defs) = body_owners.get(body.as_str()) {
                        mesh_owners
                            .entry(&mesh.id)
                            .or_default()
                            .extend(defs.iter().copied());
                    }
                }
                Meshed::Presentation { .. } | Meshed::Unresolved => {}
            }
        }

        Self {
            prototypes,
            owners,
            children,
            body_owners,
            holders: EntityOwners::from_topologies(&[&ir.geometry]),
            mesh_owners,
        }
    }

    fn owners_of(&self, bodies: &[&str]) -> BTreeSet<&'a ProductDefinitionId> {
        let owners = bodies.first().and_then(|body| self.body_owners.get(body));
        owners.cloned().unwrap_or_default()
    }

    /// The product definitions that own `target`, or `None` for carriers whose
    /// ownership is not indexed on `ProductDefinition`.
    fn target_owners(
        &self,
        target: &AppearanceTarget,
    ) -> Option<BTreeSet<&'a ProductDefinitionId>> {
        match target {
            AppearanceTarget::Body(body) => Some(self.owners_of(&[body.as_str()])),
            AppearanceTarget::Face(id) => Some(self.owners_of(&self.holders.of_face(id.as_str()))),
            AppearanceTarget::Edge(id) => Some(self.owners_of(&self.holders.of_edge(id.as_str()))),
            AppearanceTarget::Vertex(id) => {
                Some(self.owners_of(&self.holders.of_vertex(id.as_str())))
            }
            AppearanceTarget::Tessellation(mesh) => {
                Some(self.mesh_owners.get(mesh).cloned().unwrap_or_default())
            }
            AppearanceTarget::Surface(_)
            | AppearanceTarget::Curve(_)
            | AppearanceTarget::Point(_) => None,
            _ => Some(BTreeSet::new()),
        }
    }
}

/// The `(styles, style_context)` attributes of a `PRESENTATION_STYLE_BY_CONTEXT`
/// record, supporting both simple and external-mapping complex instances.
pub(super) fn presentation_style_by_context_parts(record: &RawRecord) -> Option<(&Value, &Value)> {
    let partial = record.partial("PRESENTATION_STYLE_BY_CONTEXT")?;
    let context = partial.parameters.last()?;
    let styles = if partial.parameters.len() >= 2 {
        partial.parameters.first()?
    } else {
        record
            .partial("PRESENTATION_STYLE_ASSIGNMENT")?
            .parameters
            .first()?
    };
    Some((styles, context))
}

/// The `style_context` attribute of a `CONTEXT_DEPENDENT_OVER_RIDING_STYLED_ITEM`
/// record, supporting both simple and external-mapping complex instances.
pub(super) fn cdorsi_style_context(record: &RawRecord) -> Option<&Value> {
    let partial = record.partial("CONTEXT_DEPENDENT_OVER_RIDING_STYLED_ITEM")?;
    partial.parameters.last()
}

/// Occurrence chain resolved from a `CONTEXT_DEPENDENT_SHAPE_REPRESENTATION`
/// context, together with STEP records decoded while resolving it.
pub(super) struct ResolvedContext {
    pub(super) steps: Vec<OccurrenceId>,
    pub(super) claimed_records: Vec<u64>,
}

/// Resolves a `CONTEXT_DEPENDENT_OVER_RIDING_STYLED_ITEM.style_context` list to
/// a contiguous root-to-leaf occurrence chain.
///
/// Each element must be either a `CONTEXT_DEPENDENT_SHAPE_REPRESENTATION` or a
/// `REPRESENTATION_RELATIONSHIP` referenced by a unique
/// `CONTEXT_DEPENDENT_SHAPE_REPRESENTATION`. Returns `Ok(None)` for empty lists,
/// duplicate elements, non-reference entries, unsupported `style_context_select`
/// members, ambiguous relationships, or broken parent-child chains.
pub(super) fn resolve_cdorsi_context(
    context_items: &[Value],
    exchange: &Exchange,
    cdsr_by_relationship: &BTreeMap<u64, Option<u64>>,
    graph: &OccurrenceGraph<'_>,
    ctx: &DecodeContext<'_>,
) -> Result<Option<ResolvedContext>, CodecError> {
    if context_items.is_empty() {
        return Ok(None);
    }
    let mut steps = Vec::with_capacity(context_items.len());
    let mut claimed_records = Vec::new();
    let mut seen_contexts = BTreeSet::new();
    let mut expected_owner: Option<&ProductDefinitionId> = None;
    for item in context_items {
        let Some(context_id) = item.reference() else {
            return Ok(None);
        };
        if !seen_contexts.insert(context_id) {
            return Ok(None);
        }
        let cdsr_id = if exchange.records().get(context_id).is_some_and(|record| {
            record
                .partial("CONTEXT_DEPENDENT_SHAPE_REPRESENTATION")
                .is_some()
        }) {
            context_id
        } else if let Some(Some(unique_cdsr)) = cdsr_by_relationship.get(&context_id) {
            *unique_cdsr
        } else {
            return Ok(None);
        };
        let Some(resolved) = resolve_context_occurrence(cdsr_id, exchange, graph, ctx)? else {
            return Ok(None);
        };
        for step in resolved.steps {
            let Some(&prototype) = graph.prototypes.get(&step) else {
                return Ok(None);
            };
            if let Some(expected) = expected_owner {
                if graph.owners.get(&step).copied() != Some(expected) {
                    return Ok(None);
                }
            }
            expected_owner = Some(prototype);
            steps.push(step);
        }
        claimed_records.extend(resolved.claimed_records);
    }
    if steps.is_empty() {
        return Ok(None);
    }
    Ok(Some(ResolvedContext {
        steps,
        claimed_records,
    }))
}

/// Resolves a `style_context` record to an admitted occurrence chain when it
/// is a `CONTEXT_DEPENDENT_SHAPE_REPRESENTATION` naming one occurrence or
/// multi-level occurrence usage. Returns `Ok(None)` for every other member of
/// `style_context_select` and for unresolved or non-admitted occurrences.
pub(super) fn resolve_context_occurrence(
    context_id: u64,
    exchange: &Exchange,
    graph: &OccurrenceGraph<'_>,
    ctx: &DecodeContext<'_>,
) -> Result<Option<ResolvedContext>, CodecError> {
    let Some(cdsr) = exchange.records().get(context_id) else {
        return Ok(None);
    };
    if cdsr
        .partial("CONTEXT_DEPENDENT_SHAPE_REPRESENTATION")
        .is_none()
    {
        return Ok(None);
    }
    let Some(pds_id) = named_parameter(cdsr, "CONTEXT_DEPENDENT_SHAPE_REPRESENTATION", 1)
        .and_then(ValueExt::reference)
    else {
        return Ok(None);
    };
    let Some(pds) = exchange.records().get(pds_id) else {
        return Ok(None);
    };
    if pds.partial("PRODUCT_DEFINITION_SHAPE").is_none() {
        return Ok(None);
    }
    let Some(usage_id) = named_parameter(pds, "PRODUCT_DEFINITION_SHAPE", 2)
        .or_else(|| named_parameter(pds, "PROPERTY_DEFINITION", 2))
        .and_then(ValueExt::reference)
    else {
        return Ok(None);
    };

    let mut usage_ids = Vec::new();
    let mut claimed_records = vec![context_id, pds_id];
    let mut active = BTreeSet::new();
    let resolved = match ctx.run_part(|| {
        resolve_usage_chain(
            usage_id,
            exchange,
            &mut active,
            &mut usage_ids,
            &mut claimed_records,
            ctx,
        )
    })? {
        Ok(ok) => ok,
        Err(_) => return Ok(None),
    };
    if !resolved || usage_ids.is_empty() {
        return Ok(None);
    }

    let mut steps = Vec::with_capacity(usage_ids.len());
    let mut expected_owner: Option<&ProductDefinitionId> = None;
    for id in usage_ids {
        let occ_id = OccurrenceId::from(ids::product(kind!("occurrence"), id));
        let Some(&prototype) = graph.prototypes.get(&occ_id) else {
            return Ok(None);
        };
        if let Some(expected) = expected_owner {
            if graph.owners.get(&occ_id).copied() != Some(expected) {
                return Ok(None);
            }
        }
        expected_owner = Some(prototype);
        steps.push(occ_id);
    }

    Ok(Some(ResolvedContext {
        steps,
        claimed_records,
    }))
}

fn resolve_usage_chain(
    usage_id: u64,
    exchange: &Exchange,
    active: &mut BTreeSet<u64>,
    usage_ids: &mut Vec<u64>,
    claimed_records: &mut Vec<u64>,
    ctx: &DecodeContext<'_>,
) -> Result<bool, CodecError> {
    if active.contains(&usage_id) {
        return Ok(false);
    }
    let Some(record) = exchange.records().get(usage_id) else {
        return Ok(false);
    };
    if record.partial("NEXT_ASSEMBLY_USAGE_OCCURRENCE").is_some() {
        usage_ids.push(usage_id);
        return Ok(true);
    }
    if let Some(partial) = record.partial("SPECIFIED_HIGHER_USAGE_OCCURRENCE") {
        let _nested = ctx.enter_nested("step_presentation_context_usage_walk")?;
        let params = partial.parameters.as_slice();
        let Some(upper_id) = params
            .len()
            .checked_sub(2)
            .and_then(|idx| params.get(idx))
            .and_then(ValueExt::reference)
        else {
            return Ok(false);
        };
        let Some(next_id) = params.last().and_then(ValueExt::reference) else {
            return Ok(false);
        };
        if exchange
            .records()
            .get(next_id)
            .is_none_or(|next| next.partial("NEXT_ASSEMBLY_USAGE_OCCURRENCE").is_none())
        {
            return Ok(false);
        }
        active.insert(usage_id);
        let ok = resolve_usage_chain(upper_id, exchange, active, usage_ids, claimed_records, ctx)?;
        active.remove(&usage_id);
        if !ok {
            return Ok(false);
        }
        usage_ids.push(next_id);
        claimed_records.push(usage_id);
        return Ok(true);
    }
    if let Some(partial) = record.partial("MULTI_LEVEL_REFERENCE_DESIGNATOR") {
        let location = if partial.parameters.len() > 6 {
            partial.parameters.get(6)
        } else {
            partial.parameters.first()
        };
        let Some(items) = location.and_then(ValueExt::list) else {
            return Ok(false);
        };
        if items.is_empty() {
            return Ok(false);
        }
        for item in items {
            let Some(step_id) = item.reference() else {
                return Ok(false);
            };
            if exchange
                .records()
                .get(step_id)
                .is_none_or(|step| step.partial("NEXT_ASSEMBLY_USAGE_OCCURRENCE").is_none())
            {
                return Ok(false);
            }
            usage_ids.push(step_id);
        }
        claimed_records.push(usage_id);
        return Ok(true);
    }
    Ok(false)
}

/// Resolves the occurrence paths reaching `target` from `base_steps`.
///
/// When the last step's prototype already owns `target`, `base_steps` is
/// returned directly. When `base_steps` ends at a subassembly above `target`,
/// the walk descends through admitted occurrences to each placed instance whose
/// prototype owns `target`.
pub(super) fn resolve_target_paths(
    base_steps: &[OccurrenceId],
    target: &AppearanceTarget,
    graph: &OccurrenceGraph<'_>,
    ctx: &DecodeContext<'_>,
) -> Result<Vec<OccurrencePath>, CodecError> {
    if matches!(target, AppearanceTarget::Unresolved) {
        return Ok(Vec::new());
    }
    let Some(last_step) = base_steps.last() else {
        return Ok(Vec::new());
    };
    let Some(&last_proto) = graph.prototypes.get(last_step) else {
        return Ok(Vec::new());
    };
    let Some(owners) = graph.target_owners(target) else {
        return Ok(vec![to_occurrence_path(base_steps)]);
    };
    if owners.is_empty() {
        return Ok(Vec::new());
    }
    if owners.contains(last_proto) {
        return Ok(vec![to_occurrence_path(base_steps)]);
    }

    let mut paths = Vec::new();
    let mut prefix = base_steps.to_vec();
    let mut active = BTreeSet::new();
    active.insert(last_proto);
    if ctx
        .run_part(|| {
            descend_to_owners(
                last_proto,
                &owners,
                graph,
                &mut active,
                &mut prefix,
                &mut paths,
                ctx,
            )
        })?
        .is_err()
    {
        return Ok(Vec::new());
    }
    Ok(paths)
}

fn descend_to_owners<'a>(
    definition: &'a ProductDefinitionId,
    owners: &BTreeSet<&'a ProductDefinitionId>,
    graph: &OccurrenceGraph<'a>,
    active: &mut BTreeSet<&'a ProductDefinitionId>,
    prefix: &mut Vec<OccurrenceId>,
    paths: &mut Vec<OccurrencePath>,
    ctx: &DecodeContext<'_>,
) -> Result<(), CodecError> {
    let Some(children) = graph.children.get(definition) else {
        return Ok(());
    };
    let _nested = ctx.enter_nested("step_presentation_context_descent")?;
    for &child_occ in children {
        let Some(&prototype) = graph.prototypes.get(child_occ) else {
            continue;
        };
        if active.contains(prototype) {
            continue;
        }
        prefix.push(child_occ.clone());
        if owners.contains(prototype) {
            ctx.charge_entities(1, "step_presentation_context_descent")?;
            paths.push(to_occurrence_path(prefix));
        } else {
            active.insert(prototype);
            descend_to_owners(prototype, owners, graph, active, prefix, paths, ctx)?;
            active.remove(prototype);
        }
        prefix.pop();
    }
    Ok(())
}

fn to_occurrence_path(steps: &[OccurrenceId]) -> OccurrencePath {
    OccurrencePath(
        steps
            .iter()
            .cloned()
            .map(|occurrence| PathStep::new(StepRef::Occurrence(occurrence)))
            .collect(),
    )
}

/// Whether an override applying at `over` applies everywhere a binding at
/// `base` applies.
pub(super) fn path_covers(over: Option<&OccurrencePath>, base: Option<&OccurrencePath>) -> bool {
    match (over, base) {
        (None, _) => true,
        (Some(_), None) => false,
        (Some(over), Some(base)) => base.0.ends_with(&over.0) || base.0.starts_with(&over.0),
    }
}
