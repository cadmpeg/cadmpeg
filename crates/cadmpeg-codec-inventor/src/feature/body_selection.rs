// SPDX-License-Identifier: Apache-2.0
//! Current-model identities of persistent surface-body wrappers.

use std::collections::{HashMap, HashSet};

use cadmpeg_asm::brep::records::BodyNativeKey;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::{Model, Topology};
use cadmpeg_ir::features::patterns::PatternSeed;
use cadmpeg_ir::features::selections::{BodySelection, DistinctMembers};
use cadmpeg_ir::features::{
    CombineOperands, FeatureDefinition, FeatureOperation, TrimBodyOperands,
};
use cadmpeg_ir::ids::BodyId;
use serde::{Deserialize, Serialize};

use super::{base, FeatureInventory, PmDcFeatureProperty, PmDcKernelEntityLink};
use crate::design::DesignInventory;
use crate::kernel::ActiveCarrierState;
use crate::native::ActiveCarrierRecord;
use crate::rse::{RseInventory, SegmentDescriptor, SegmentKind, SegmentMetaState};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct WrapperLink {
    pub(crate) id: String,
    pub(crate) wrapper: String,
    pub(crate) link: String,
    pub(crate) reference: crate::pmdc::PmDcReference,
}

/// The current-carrier segment and the document-scoped segments that hold
/// resolvable external body references.
pub(crate) struct Scoped<'a, 'b> {
    pub(crate) target: &'b SegmentDescriptor<'a>,
    pub(crate) sources: Vec<(&'b SegmentDescriptor<'a>, Vec<u32>)>,
}

pub(crate) fn scoped<'a, 'b>(
    ctx: &DecodeContext<'_>,
    document: &'b RseInventory<'a>,
    design: &DesignInventory,
) -> Result<Option<Scoped<'a, 'b>>, CodecError> {
    let ActiveCarrierState::Selected(carrier) = &document.active_carrier else {
        return Ok(None);
    };
    let mut targets = document.segments.iter().filter(|segment| {
        segment.kind == SegmentKind::PmBRep && segment.pair.token.key() == &carrier.segment_token
    });
    let Some(target) = targets.next() else {
        return Ok(None);
    };
    let SegmentMetaState::Parsed(target_meta) = &target.meta else {
        return Ok(None);
    };
    if targets.next().is_some()
        || document
            .segments
            .iter()
            .filter(|segment| {
                matches!(&segment.meta, SegmentMetaState::Parsed(meta)
                if meta.segment_id == target_meta.segment_id)
            })
            .count()
            != 1
    {
        return Ok(None);
    }
    let mut sources = Vec::new();
    for source in &document.segments {
        let token = source.pair.token.key().as_str();
        let mut roots = design.model_roots.iter().filter(|root| {
            root.identity.segment_token.as_str() == token
                && crate::design::scope::root_role(root, &design.brep_segments)
                    == Some(crate::design::scope::BrepSegmentRole::Document)
        });
        let Some(root) = roots.next() else { continue };
        if roots.next().is_some() || root.brep_segment != target_meta.display_name {
            continue;
        }
        let SegmentMetaState::Parsed(meta) = &source.meta else {
            continue;
        };
        let Some(counts) =
            base::reference_counts(ctx, &meta.tables.references[1], &meta.tables.references[2])?
        else {
            continue;
        };
        sources.push((source, counts));
    }
    Ok(Some(Scoped { target, sources }))
}

pub(crate) fn links(
    ctx: &DecodeContext<'_>,
    document: &RseInventory<'_>,
    inventory: &FeatureInventory,
    design: &DesignInventory,
) -> Result<Vec<WrapperLink>, CodecError> {
    let mut joined = Vec::new();
    let Some(scope) = scoped(ctx, document, design)? else {
        return Ok(joined);
    };
    for (source, counts) in &scope.sources {
        let token = source.pair.token.key().as_str();
        for wrapper in inventory
            .properties
            .iter()
            .filter(|wrapper| wrapper.identity.segment_token.as_str() == token)
        {
            let Some(reference) = base::surface_reference(wrapper) else {
                continue;
            };
            if reference.index() == 0 || reference.qualified() {
                continue;
            }
            if let Some(link) = base::external_link(
                source,
                scope.target,
                reference,
                counts,
                &inventory.kernel_entity_links,
            )? {
                joined.push(WrapperLink {
                    id: format!(
                        "inventor:pmdc:body-wrapper-link#{}-{}",
                        wrapper.identity.segment_token, wrapper.identity.record_ordinal
                    ),
                    wrapper: wrapper.id(),
                    link: link.id(),
                    reference,
                });
            }
        }
    }
    Ok(joined)
}

pub(crate) struct Scope<'a> {
    pub(crate) metadata: &'a [crate::native::SegmentMetaRecord],
    pub(crate) roots: &'a [crate::design::scope::PmDcModelRoot],
}

impl Scope<'_> {
    pub(crate) fn admits(&self, wrapper: &PmDcFeatureProperty, carrier_token: &str) -> bool {
        let mut targets = self
            .metadata
            .iter()
            .filter(|meta| meta.token == carrier_token && meta.kind == "pm_brep");
        let Some(target) = targets.next() else {
            return false;
        };
        if targets.next().is_some()
            || self
                .metadata
                .iter()
                .filter(|meta| meta.segment_id == target.segment_id)
                .count()
                != 1
            || self
                .metadata
                .iter()
                .filter(|meta| {
                    matches!(meta.kind.as_str(), "pm_brep" | "mb_brep")
                        && meta.display_name == target.display_name
                })
                .count()
                != 1
        {
            return false;
        }
        let mut roots = self.roots.iter().filter(|root| {
            root.identity.segment_token == wrapper.identity.segment_token
                && self
                    .metadata
                    .iter()
                    .any(|meta| meta.kind == "pm_brep" && meta.display_name == root.brep_segment)
        });
        roots
            .next()
            .is_some_and(|root| root.brep_segment == target.display_name)
            && roots.next().is_none()
    }
}

pub(crate) fn body_map(
    properties: &[PmDcFeatureProperty],
    links: &[PmDcKernelEntityLink],
    joins: &[WrapperLink],
    carrier: &ActiveCarrierRecord,
    keys: &[BodyNativeKey],
    geometry: &Topology,
    scope: &Scope<'_>,
) -> HashMap<String, BodyId> {
    let mut bodies = HashMap::new();
    let ActiveCarrierRecord::Selected {
        segment_token,
        record_ordinal,
        selected_key,
        ..
    } = carrier
    else {
        return bodies;
    };
    let properties = cadmpeg_core::decode::unique_index(
        properties.iter().map(|wrapper| (wrapper.id(), wrapper)),
    );
    let link_ids = cadmpeg_core::decode::unique_index(links.iter().map(|link| (link.id(), link)));
    let join_ids =
        cadmpeg_core::decode::unique_index(joins.iter().map(|join| (join.wrapper.as_str(), join)));
    let model_bodies =
        cadmpeg_core::decode::unique_index(geometry.bodies.iter().map(|body| (&body.id, body)));
    for join in joins {
        let Some(wrapper) = properties.get(&join.wrapper).and_then(Option::as_ref) else {
            continue;
        };
        let Some(link) = link_ids.get(&join.link).and_then(Option::as_ref) else {
            continue;
        };
        if base::surface_reference(wrapper) != Some(join.reference)
            || wrapper.identity.type_id.as_str()
                != crate::pmdc::type_id_string(super::SURFACE_BODY_TYPE)
            || link.identity.type_id.as_str()
                != crate::pmdc::type_id_string(super::KERNEL_ENTITY_LINK_TYPE)
            || !scope.admits(wrapper, segment_token)
            || join_ids
                .get(join.wrapper.as_str())
                .is_none_or(Option::is_none)
            || !base::unique_link_header(link, links)
            || crate::pmdc::PmDcReference::from_packed(*selected_key) != link.body
        {
            continue;
        }
        let Some(key) = base::current_body(wrapper, link, segment_token, *record_ordinal, keys)
        else {
            continue;
        };
        if model_bodies.get(&key.body).is_some_and(Option::is_some) {
            bodies.insert(join.wrapper.clone(), key.body.clone());
        }
    }
    bodies
}

fn selection(selection: &mut BodySelection, bodies: &HashMap<String, BodyId>, group: Option<&str>) {
    let (wrappers, native) = match selection {
        BodySelection::Native(native) => (vec![native.clone()], native.clone()),
        BodySelection::NativeSet(members) => {
            let Some(group) = group else { return };
            (
                members.iter().map(|id| id.as_str().to_owned()).collect(),
                group.to_owned(),
            )
        }
        BodySelection::Local { bodies, native } => (
            bodies.iter().map(|id| id.as_str().to_owned()).collect(),
            native.as_str().to_owned(),
        ),
        _ => return,
    };
    let Some(resolved) = wrappers
        .iter()
        .map(|id| bodies.get(id).cloned())
        .collect::<Option<Vec<_>>>()
    else {
        return;
    };
    let Ok(resolved) = resolved.try_into() else {
        return;
    };
    *selection = BodySelection::Resolved {
        bodies: resolved,
        native,
    };
}

pub(crate) fn definition(
    definition: &mut FeatureDefinition,
    bodies: &HashMap<String, BodyId>,
    tools_group: Option<&str>,
) {
    match definition {
        FeatureDefinition::Operation(FeatureOperation::Combine { operands, .. }) => {
            let (mut target, mut tools) = operands.clone().into_parts();
            selection(&mut target, bodies, None);
            selection(&mut tools, bodies, tools_group);
            if let Ok(resolved) = CombineOperands::new(target, tools) {
                *operands = resolved;
            }
        }
        FeatureDefinition::Operation(FeatureOperation::TrimBodies { operands, .. }) => {
            let mut targets = operands.targets().clone();
            let mut tools = operands.tools().clone();
            selection(&mut targets, bodies, None);
            selection(&mut tools, bodies, tools_group);
            if let Ok(resolved) = TrimBodyOperands::new(targets, tools) {
                *operands = resolved;
            }
        }
        FeatureDefinition::Operation(FeatureOperation::MirrorShape { source, .. }) => {
            selection(source, bodies, None);
        }
        FeatureDefinition::Operation(FeatureOperation::Pattern { seeds, .. }) => {
            for seed in seeds {
                if let PatternSeed::Bodies(source) = seed {
                    selection(source, bodies, None);
                }
            }
        }
        FeatureDefinition::Operation(
            FeatureOperation::MoveBody {
                bodies: selected, ..
            }
            | FeatureOperation::SplitBody {
                targets: selected, ..
            }
            | FeatureOperation::TrimBodiesAtPlane {
                targets: selected, ..
            },
        ) => {
            selection(selected, bodies, None);
        }
        _ => {}
    }
}

pub(crate) fn matches(
    mut expected: FeatureDefinition,
    actual: &FeatureDefinition,
    bodies: &HashMap<String, BodyId>,
    tools_group: Option<&str>,
) -> bool {
    definition(&mut expected, bodies, tools_group);
    &expected == actual
}

pub(crate) fn combine_matches(
    mut expected: FeatureDefinition,
    actual: &FeatureDefinition,
    bodies: &HashMap<String, BodyId>,
    tools_group: Option<&str>,
    earlier: &HashSet<String>,
) -> bool {
    definition(&mut expected, bodies, tools_group);
    combine_local(&mut expected, earlier, tools_group);
    &expected == actual
}

pub(crate) fn split_matches(
    mut expected: FeatureDefinition,
    actual: &FeatureDefinition,
    bodies: &HashMap<String, BodyId>,
    earlier: &HashSet<String>,
    qualified_target: bool,
) -> bool {
    definition(&mut expected, bodies, None);
    split_local(&mut expected, earlier, qualified_target);
    &expected == actual
}

pub(crate) struct ProducerRecords<'a> {
    sources: HashMap<String, Option<&'a super::PmDcFeature>>,
    labels: HashMap<(&'a str, Option<u32>), Option<&'a super::PmDcFeatureLabel>>,
    properties: HashMap<(&'a str, u32), Option<&'a PmDcFeatureProperty>>,
}

impl<'a> ProducerRecords<'a> {
    pub(crate) fn new(
        features: &'a [super::PmDcFeature],
        labels: &'a [super::PmDcFeatureLabel],
        properties: &'a [PmDcFeatureProperty],
    ) -> Self {
        Self {
            sources: cadmpeg_core::decode::unique_index(
                features.iter().map(|source| (source.id(), source)),
            ),
            labels: cadmpeg_core::decode::unique_index(labels.iter().map(|label| {
                (
                    (
                        label.identity.segment_token.as_str(),
                        label.header.owner.record_ordinal(),
                    ),
                    label,
                )
            })),
            properties: cadmpeg_core::decode::unique_index(properties.iter().map(|property| {
                (
                    (
                        property.identity.segment_token.as_str(),
                        property.identity.record_ordinal,
                    ),
                    property,
                )
            })),
        }
    }
}

pub(crate) fn produced_before(
    features: &[cadmpeg_ir::features::Feature],
    results: &[cadmpeg_ir::features::evaluation::FeatureResultTopology],
    feature: &cadmpeg_ir::features::Feature,
    records: &ProducerRecords<'_>,
) -> HashSet<String> {
    if feature.suppressed.is_none() {
        return HashSet::new();
    }
    let producers = features
        .iter()
        .filter(|other| other.ordinal < feature.ordinal && other.suppressed == Some(false))
        .collect::<Vec<_>>();
    let ids = producers
        .iter()
        .map(|other| &other.id)
        .collect::<HashSet<_>>();
    let mut wrappers = results
        .iter()
        .filter(|result| ids.contains(&result.output_of))
        .flat_map(cadmpeg_ir::features::evaluation::FeatureResultTopology::bodies)
        .map(|wrapper| wrapper.as_str().to_owned())
        .collect::<HashSet<_>>();
    for producer in producers {
        if !matches!(
            producer.evaluation.definition(),
            FeatureDefinition::Operation(FeatureOperation::Native { .. })
        ) {
            continue;
        }
        let Some(source) = producer
            .native_ref
            .as_deref()
            .and_then(|id| records.sources.get(id))
            .and_then(Option::as_ref)
        else {
            continue;
        };
        let token = source.identity.segment_token.as_str();
        let Some(label) = records
            .labels
            .get(&(token, Some(source.identity.record_ordinal)))
            .and_then(Option::as_ref)
        else {
            continue;
        };
        if !super::FeatureFamily::Base
            .class_ids()
            .contains(&label.class_id())
        {
            continue;
        }
        if let Some((_, output)) = base::wrappers(source, label.class_id(), |ordinal| {
            records
                .properties
                .get(&(token, ordinal))
                .and_then(Option::as_ref)
                .copied()
        }) {
            wrappers.insert(output.id());
        }
    }
    wrappers
}

fn combine_local(
    definition: &mut FeatureDefinition,
    earlier: &HashSet<String>,
    tools_group: Option<&str>,
) {
    let FeatureDefinition::Operation(FeatureOperation::Combine { operands, .. }) = definition
    else {
        return;
    };
    let local = |selection: &mut BodySelection, group: Option<&str>| {
        let (wrappers, native) = match selection {
            BodySelection::Native(wrapper) => (vec![wrapper.clone()], wrapper.clone()),
            BodySelection::NativeSet(members) => {
                let Some(group) = group else { return };
                (
                    members.iter().map(|id| id.as_str().to_owned()).collect(),
                    group.to_owned(),
                )
            }
            _ => return,
        };
        if wrappers.iter().all(|wrapper| earlier.contains(wrapper)) {
            if let Ok(local) = BodySelection::local(wrappers, native) {
                *selection = local;
            }
        }
    };
    let (mut target, mut tools) = operands.clone().into_parts();
    local(&mut target, None);
    local(&mut tools, tools_group);
    if let Ok(retained) = CombineOperands::new(target, tools) {
        *operands = retained;
    }
}

pub(crate) fn qualified_split_target(
    source: &super::PmDcFeature,
    properties: &[PmDcFeatureProperty],
) -> bool {
    let resolve = |reference: crate::pmdc::PmDcReference| {
        let ordinal = reference.record_ordinal()?;
        let mut matches = properties.iter().filter(|property| {
            property.identity.segment_token == source.identity.segment_token
                && property.identity.record_ordinal == ordinal
        });
        let property = matches.next()?;
        matches.next().is_none().then_some(property)
    };
    let Some(reference) = source.properties.references().get(7) else {
        return false;
    };
    if !reference.qualified() {
        return false;
    }
    let Some(selection) = resolve(*reference) else {
        return false;
    };
    let super::PmDcFeaturePropertyKind::References {
        family: super::PmDcFeatureReferenceFamily::BodySelection,
        items,
    } = &selection.kind
    else {
        return false;
    };
    let [wrapper] = items.references() else {
        return false;
    };
    wrapper.qualified()
        && resolve(*wrapper).is_some_and(|property| {
            property.identity.type_id
                == crate::record_identity::RecordTypeId::from_bytes(super::SURFACE_BODY_TYPE)
                && matches!(property.kind, super::PmDcFeaturePropertyKind::SurfaceBody { body }
                    if body.index() != 0 && !body.qualified())
        })
}

fn split_local(
    definition: &mut FeatureDefinition,
    earlier: &HashSet<String>,
    qualified_target: bool,
) {
    let targets = match definition {
        FeatureDefinition::Operation(FeatureOperation::TrimBodiesAtPlane { targets, .. }) => {
            targets
        }
        FeatureDefinition::Operation(FeatureOperation::SplitBody { targets, .. })
            if qualified_target =>
        {
            targets
        }
        FeatureDefinition::Operation(FeatureOperation::TrimBodies { operands, .. }) => {
            let mut targets = operands.targets().clone();
            local_split_selection(&mut targets, earlier);
            if let Ok(retained) = TrimBodyOperands::new(targets, operands.tools().clone()) {
                *operands = retained;
            }
            return;
        }
        _ => return,
    };
    local_split_selection(targets, earlier);
}

fn local_split_selection(targets: &mut BodySelection, earlier: &HashSet<String>) {
    let BodySelection::Native(wrapper) = targets else {
        return;
    };
    if earlier.contains(wrapper.as_str()) {
        if let Ok(local) = BodySelection::local(vec![wrapper.clone()], wrapper.clone()) {
            *targets = local;
        }
    }
}

pub(crate) fn tools_group(
    source: &super::PmDcFeature,
    properties: &[PmDcFeatureProperty],
) -> Option<String> {
    let ordinal = source.properties.references().get(1)?.record_ordinal()?;
    let mut matches = properties.iter().filter(|property| {
        property.identity.segment_token == source.identity.segment_token
            && property.identity.record_ordinal == ordinal
    });
    let property = matches.next()?;
    matches.next().is_none().then(|| property.id())
}

pub(crate) fn outputs(
    feature: &cadmpeg_ir::features::FeatureId,
    results: &[cadmpeg_ir::features::evaluation::FeatureResultTopology],
    bodies: &HashMap<String, BodyId>,
) -> Option<cadmpeg_ir::features::selections::DistinctMembers<BodyId>> {
    let mut matches = results.iter().filter(|result| &result.output_of == feature);
    let result = matches.next()?;
    if matches.next().is_some() {
        return None;
    }
    Some(
        result
            .bodies()
            .iter()
            .filter_map(|wrapper| bodies.get(wrapper.as_str()).cloned())
            .collect(),
    )
}

pub(crate) fn outputs_match(
    feature: &cadmpeg_ir::features::Feature,
    results: &[cadmpeg_ir::features::evaluation::FeatureResultTopology],
    bodies: &HashMap<String, BodyId>,
) -> bool {
    match outputs(&feature.id, results, bodies) {
        Some(expected) => feature.evaluation.outputs().as_slice() == &*expected,
        None => {
            feature.evaluation.outputs().is_empty()
                && !results.iter().any(|result| result.output_of == feature.id)
        }
    }
}

fn form_wrappers(
    form: &super::maps::BodyForm,
    group: Option<&str>,
) -> Option<(Vec<String>, String)> {
    match form {
        super::maps::BodyForm::One(native) => Some((vec![native.clone()], native.clone())),
        super::maps::BodyForm::Set { names } => Some((names.clone(), group?.to_owned())),
        super::maps::BodyForm::Local { native, names } => Some((names.clone(), native.clone())),
    }
}

fn named_decision(
    operand: &super::maps::BodyOperand,
    bodies: &HashMap<String, BodyId>,
    group: Option<&str>,
) -> Option<super::maps::BodyDecision> {
    let (wrappers, native) = form_wrappers(&operand.form, group)?;
    let resolved = wrappers
        .iter()
        .map(|id| bodies.get(id).cloned())
        .collect::<Option<Vec<_>>>()?;
    let members = DistinctMembers::<BodyId>::try_from(resolved).ok()?;
    Some(super::maps::BodyDecision::Named {
        native,
        bodies: members.as_slice().to_vec(),
    })
}

fn local_decision(
    operand: &super::maps::BodyOperand,
    earlier: &HashSet<String>,
    group: Option<&str>,
) -> Option<super::maps::BodyDecision> {
    if matches!(operand.form, super::maps::BodyForm::Local { .. }) {
        return None;
    }
    let (wrappers, native) = form_wrappers(&operand.form, group)?;
    if !wrappers.iter().all(|wrapper| earlier.contains(wrapper)) {
        return None;
    }
    BodySelection::local(wrappers.clone(), native.clone()).ok()?;
    Some(super::maps::BodyDecision::Local {
        native,
        names: wrappers,
    })
}

fn still_unresolved(decision: &super::maps::BodyDecision) -> bool {
    matches!(
        decision,
        super::maps::BodyDecision::Unread { .. } | super::maps::BodyDecision::Set { .. }
    )
}

fn decided(
    operand: &super::maps::BodyOperand,
    decision: super::maps::BodyDecision,
) -> super::maps::BodyOperand {
    super::maps::BodyOperand {
        form: operand.form.clone(),
        decision,
    }
}

fn install_pair(
    definition: &mut FeatureDefinition,
    first: &super::maps::BodyDecision,
    second: &super::maps::BodyDecision,
    kind: PairKind,
) -> bool {
    let (Some(first), Some(second)) = (arena_selection(first), arena_selection(second)) else {
        return false;
    };
    match (kind, definition) {
        (
            PairKind::Combine,
            FeatureDefinition::Operation(FeatureOperation::Combine { operands, .. }),
        ) => {
            let Ok(resolved) = CombineOperands::new(first, second) else {
                return false;
            };
            *operands = resolved;
            true
        }
        (
            PairKind::Trim,
            FeatureDefinition::Operation(FeatureOperation::TrimBodies { operands, .. }),
        ) => {
            let Ok(resolved) = TrimBodyOperands::new(first, second) else {
                return false;
            };
            *operands = resolved;
            true
        }
        _ => false,
    }
}

fn arena_selection(decision: &super::maps::BodyDecision) -> Option<BodySelection> {
    super::maps::BodyOperand {
        form: match decision {
            super::maps::BodyDecision::Unread { native } => {
                super::maps::BodyForm::One(native.clone())
            }
            super::maps::BodyDecision::Named { native, .. } => {
                super::maps::BodyForm::One(native.clone())
            }
            super::maps::BodyDecision::Set { names } => super::maps::BodyForm::Set {
                names: names.clone(),
            },
            super::maps::BodyDecision::Local { native, names } => super::maps::BodyForm::Local {
                native: native.clone(),
                names: names.clone(),
            },
        },
        decision: decision.clone(),
    }
    .arena()
}

#[derive(Clone, Copy)]
enum PairKind {
    Combine,
    Trim,
}

fn phase_named(
    operand: &super::maps::BodyOperand,
    bodies: &HashMap<String, BodyId>,
    group: Option<&str>,
) -> super::maps::BodyDecision {
    named_decision(operand, bodies, group).unwrap_or_else(|| operand.decision.clone())
}

fn local_upgrade(
    operand: &super::maps::BodyOperand,
    earlier: &HashSet<String>,
    group: Option<&str>,
) -> super::maps::BodyDecision {
    local_decision(operand, earlier, group).unwrap_or_else(|| operand.decision.clone())
}

/// Resolves noted operands the way [`definition`], [`combine_local`], and
/// [`split_local`] resolve the arena, and writes the arena from that decision.
/// `None` leaves both copies unchanged.
fn apply_notes(
    definition: &mut FeatureDefinition,
    operands: &[super::maps::BodyOperand],
    bodies: &HashMap<String, BodyId>,
    earlier: &HashSet<String>,
    group: Option<&str>,
    qualified_target: bool,
) -> Option<Vec<super::maps::BodyOperand>> {
    let single_local = match definition {
        FeatureDefinition::Operation(FeatureOperation::TrimBodiesAtPlane { .. }) => true,
        FeatureDefinition::Operation(FeatureOperation::SplitBody { .. }) => qualified_target,
        _ => false,
    };
    match definition {
        FeatureDefinition::Operation(FeatureOperation::Combine { .. }) => {
            let [target, tools] = operands else {
                return None;
            };
            let target_named = phase_named(target, bodies, None);
            let tools_named = phase_named(tools, bodies, group);
            if install_pair(definition, &target_named, &tools_named, PairKind::Combine) {
                let target_local = if still_unresolved(&target_named) {
                    local_upgrade(target, earlier, None)
                } else {
                    target_named.clone()
                };
                let tools_local = if still_unresolved(&tools_named) {
                    local_upgrade(tools, earlier, group)
                } else {
                    tools_named.clone()
                };
                if (still_unresolved(&target_named) || still_unresolved(&tools_named))
                    && install_pair(definition, &target_local, &tools_local, PairKind::Combine)
                {
                    return Some(vec![
                        decided(target, target_local),
                        decided(tools, tools_local),
                    ]);
                }
                return Some(vec![
                    decided(target, target_named),
                    decided(tools, tools_named),
                ]);
            }
            let target_local = local_upgrade(target, earlier, None);
            let tools_local = local_upgrade(tools, earlier, group);
            if install_pair(definition, &target_local, &tools_local, PairKind::Combine) {
                return Some(vec![
                    decided(target, target_local),
                    decided(tools, tools_local),
                ]);
            }
            Some(operands.to_vec())
        }
        FeatureDefinition::Operation(FeatureOperation::TrimBodies { .. }) => {
            let [target, tools] = operands else {
                return None;
            };
            let target_named = phase_named(target, bodies, None);
            let tools_named = phase_named(tools, bodies, None);
            if install_pair(definition, &target_named, &tools_named, PairKind::Trim) {
                let target_local = if still_unresolved(&target_named) {
                    local_upgrade(target, earlier, None)
                } else {
                    target_named.clone()
                };
                if still_unresolved(&target_named)
                    && install_pair(definition, &target_local, &tools_named, PairKind::Trim)
                {
                    return Some(vec![
                        decided(target, target_local),
                        decided(tools, tools_named),
                    ]);
                }
                return Some(vec![
                    decided(target, target_named),
                    decided(tools, tools_named),
                ]);
            }
            let target_local = local_upgrade(target, earlier, None);
            if install_pair(definition, &target_local, &tools.decision, PairKind::Trim) {
                return Some(vec![
                    decided(target, target_local),
                    decided(tools, tools.decision.clone()),
                ]);
            }
            Some(operands.to_vec())
        }
        FeatureDefinition::Operation(
            FeatureOperation::SplitBody { targets, .. }
            | FeatureOperation::TrimBodiesAtPlane { targets, .. }
            | FeatureOperation::MoveBody {
                bodies: targets, ..
            },
        ) => {
            let [operand] = operands else {
                return None;
            };
            let named = phase_named(operand, bodies, None);
            if !still_unresolved(&named) {
                let selection = arena_selection(&named)?;
                *targets = selection;
                return Some(vec![decided(operand, named)]);
            }
            let decision = if single_local {
                local_upgrade(operand, earlier, None)
            } else {
                operand.decision.clone()
            };
            if let Some(selection) = arena_selection(&decision) {
                *targets = selection;
            }
            Some(vec![decided(operand, decision)])
        }
        FeatureDefinition::Operation(FeatureOperation::Pattern { seeds, .. }) => {
            let [operand] = operands else {
                return None;
            };
            let decision = phase_named(operand, bodies, None);
            let selection = arena_selection(&decision)?;
            let mut wrote = false;
            for seed in seeds.iter_mut() {
                if let PatternSeed::Bodies(bodies) = seed {
                    *bodies = selection.clone();
                    wrote = true;
                }
            }
            wrote.then(|| vec![decided(operand, decision)])
        }
        _ => None,
    }
}

pub(crate) fn project(
    ir: &mut cadmpeg_ir::CadIr,
    bodies: &HashMap<String, BodyId>,
    inventory: &FeatureInventory,
    notes: &mut std::collections::BTreeMap<String, Vec<super::maps::BodyOperand>>,
) {
    let records = ProducerRecords::new(
        &inventory.features,
        &inventory.labels,
        &inventory.properties,
    );
    let features = ir.model.features.clone();
    for feature in &mut ir.model.features {
        let group = matches!(
            feature.evaluation.definition(),
            FeatureDefinition::Operation(FeatureOperation::Combine { .. })
        )
        .then(|| {
            feature
                .native_ref
                .as_deref()
                .and_then(|native| records.sources.get(native))
                .and_then(Option::as_ref)
                .and_then(|source| tools_group(source, &inventory.properties))
        })
        .flatten();
        let earlier = if matches!(
            feature.evaluation.definition(),
            FeatureDefinition::Operation(
                FeatureOperation::Combine { .. }
                    | FeatureOperation::TrimBodies { .. }
                    | FeatureOperation::TrimBodiesAtPlane { .. }
                    | FeatureOperation::SplitBody { .. }
            )
        ) {
            produced_before(
                &features,
                &ir.model.feature_result_topologies,
                feature,
                &records,
            )
        } else {
            HashSet::new()
        };
        let qualified_target = matches!(
            feature.evaluation.definition(),
            FeatureDefinition::Operation(FeatureOperation::SplitBody { .. })
        ) && feature
            .native_ref
            .as_deref()
            .and_then(|native| records.sources.get(native))
            .and_then(Option::as_ref)
            .is_some_and(|source| qualified_split_target(source, &inventory.properties));
        let noted = feature
            .native_ref
            .as_deref()
            .and_then(|id| notes.get(id))
            .cloned();
        let applied = if let Some(operands) = noted {
            let mut updated = None;
            feature.evaluation.edit(|value, _| {
                updated = apply_notes(
                    value,
                    &operands,
                    bodies,
                    &earlier,
                    group.as_deref(),
                    qualified_target,
                );
            });
            if let Some(updated) = updated {
                if let Some(id) = feature.native_ref.clone() {
                    notes.insert(id, updated);
                }
                true
            } else {
                false
            }
        } else {
            false
        };
        if !applied {
            feature.evaluation.edit(|value, _| {
                definition(value, bodies, group.as_deref());
                combine_local(value, &earlier, group.as_deref());
                split_local(value, &earlier, qualified_target);
            });
        }
        if let Some(outputs) = outputs(&feature.id, &ir.model.feature_result_topologies, bodies) {
            feature.evaluation.set_outputs(outputs);
        }
    }
    name_bodies(&mut ir.geometry, bodies, inventory);
}

/// Names the bodies of each decoded history state as [`name_bodies`] names the
/// current bodies.
pub(crate) fn name_states(
    states: &mut std::collections::BTreeMap<u32, super::history_bodies::StateRecords>,
    bodies: &HashMap<String, BodyId>,
    inventory: &FeatureInventory,
) {
    for state in states.values_mut() {
        name_bodies(&mut state.geometry, bodies, inventory);
    }
}

/// Names each current body from the feature label that the body's wrapper
/// owns. A body keeps no name unless exactly one uniquely identified
/// surface-body wrapper joins it, exactly one label in the wrapper's
/// segment names the wrapper as its owner, and the stored name is faithful and
/// non-blank.
pub(crate) fn name_bodies(
    geometry: &mut Topology,
    bodies: &HashMap<String, BodyId>,
    inventory: &FeatureInventory,
) {
    let properties = cadmpeg_core::decode::unique_index(
        inventory
            .properties
            .iter()
            .map(|property| (property.id(), property)),
    );
    let surface_body = crate::pmdc::type_id_string(super::SURFACE_BODY_TYPE);
    // Only uniquely identified surface-body wrappers count; other join keys,
    // such as composite member links, name no wrapper.
    let mut wrappers_of: HashMap<&BodyId, Vec<&super::PmDcFeatureProperty>> = HashMap::new();
    for (key, body) in bodies {
        if let Some(Some(property)) = properties.get(key.as_str()) {
            if property.identity.type_id.as_str() == surface_body {
                wrappers_of.entry(body).or_default().push(property);
            }
        }
    }
    let mut labels: HashMap<(&str, u32), Vec<&super::PmDcFeatureLabel>> = HashMap::new();
    for label in &inventory.labels {
        if let Some(owner) = label.header.owner.record_ordinal() {
            labels
                .entry((label.identity.segment_token.as_str(), owner))
                .or_default()
                .push(label);
        }
    }
    for body in &mut geometry.bodies {
        if body.name.is_some() {
            continue;
        }
        let Some([property]) = wrappers_of.get(&body.id).map(Vec::as_slice) else {
            continue;
        };
        let key = (
            property.identity.segment_token.as_str(),
            property.identity.record_ordinal,
        );
        let Some([label]) = labels.get(&key).map(Vec::as_slice) else {
            continue;
        };
        if label.name_replaced() {
            continue;
        }
        body.name = label.name().map(str::to_owned);
    }
}

pub(crate) fn native_losses(
    model: &Model,
    bodies: &HashMap<String, BodyId>,
) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    let result_count = model
        .feature_result_topologies
        .iter()
        .flat_map(cadmpeg_ir::features::evaluation::FeatureResultTopology::bodies)
        .filter(|wrapper| !bodies.contains_key(wrapper.as_str()))
        .count();
    let selection_count = model
        .features
        .iter()
        .map(|feature| {
            let native = |selection: &BodySelection| {
                usize::from(!matches!(selection, BodySelection::Resolved { .. }))
            };
            match feature.evaluation.definition() {
                FeatureDefinition::Operation(FeatureOperation::Combine { operands, .. }) => {
                    let (target, tools) = operands.clone().into_parts();
                    native(&target) + native(&tools)
                }
                FeatureDefinition::Operation(FeatureOperation::TrimBodies { operands, .. }) => {
                    native(operands.targets()) + native(operands.tools())
                }
                FeatureDefinition::Operation(
                    FeatureOperation::MoveBody { bodies, .. }
                    | FeatureOperation::SplitBody {
                        targets: bodies, ..
                    }
                    | FeatureOperation::TrimBodiesAtPlane {
                        targets: bodies, ..
                    },
                ) => native(bodies),
                FeatureDefinition::Operation(FeatureOperation::MirrorShape { source, .. }) => {
                    native(source)
                }
                FeatureDefinition::Operation(FeatureOperation::SewBodies { bodies, .. }) => {
                    native(bodies)
                }
                FeatureDefinition::Operation(FeatureOperation::Pattern { seeds, .. }) => seeds
                    .iter()
                    .map(|seed| match seed {
                        PatternSeed::Bodies(source) => native(source),
                        _ => 0,
                    })
                    .sum(),
                _ => 0,
            }
        })
        .sum::<usize>();
    let owners = cadmpeg_core::decode::unique_index(
        model
            .feature_result_topologies
            .iter()
            .map(|result| (&result.output_of, result)),
    );
    let ambiguous_results = owners.values().filter(|owner| owner.is_none()).count();
    let count = result_count + selection_count + ambiguous_results;
    if count == 0 {
        Vec::new()
    } else {
        vec![crate::loss::InventorLossCode::FeatureBodySelectionNative.note(format!(
            "Retained {count} feature result body wrapper(s) or selection(s) without a complete distinct current-model body join."
        ))]
    }
}

#[cfg(test)]
pub(crate) mod tests;
