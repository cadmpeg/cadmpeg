// SPDX-License-Identifier: Apache-2.0
//! Current-model identities of persistent surface-body wrappers.

use std::collections::{HashMap, HashSet};

use cadmpeg_asm::brep::records::BodyNativeKey;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::ids::BodyId;
use serde::{Deserialize, Serialize};

use super::node::{Node, Nodes};
use super::operation::Operations;
use super::result::FeatureResult;
use super::{base, FeatureInventory, PmDcFeatureProperty, PmDcKernelEntityLink};
use crate::design::scope::{named_role, BrepSegmentRole};
use crate::design::DesignInventory;
use crate::kernel::ActiveCarrierState;
use crate::native::ActiveCarrierRecord;
use crate::rse::{RseInventory, SegmentDescriptor, SegmentKind, SegmentMeta, SegmentMetaState};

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

/// The one B-rep segment of the current carrier, when no other segment has its
/// segment identifier.
pub(super) fn target_segment<'a, 'b>(
    document: &'b RseInventory<'a>,
    carrier: &cadmpeg_ir::ids::IdentityKey,
) -> Option<(&'b SegmentDescriptor<'a>, &'b SegmentMeta<'a>)> {
    let mut targets = document.segments.iter().filter(|segment| {
        segment.kind == SegmentKind::PmBRep && segment.pair.token.key() == carrier
    });
    let target = targets.next().filter(|_| targets.next().is_none())?;
    let SegmentMetaState::Parsed(meta) = &target.meta else {
        return None;
    };
    let holders = document.segments.iter().filter(|segment| {
        matches!(&segment.meta, SegmentMetaState::Parsed(other)
            if other.segment_id == meta.segment_id)
    });
    (holders.count() == 1).then_some((target, meta.as_ref()))
}

/// Whether the one document model root of the segment `token` names `target`.
pub(super) fn names_target(
    design: &DesignInventory,
    token: &str,
    target: &SegmentMeta<'_>,
) -> bool {
    let mut roots = design.model_roots.iter().filter(|root| {
        root.identity.segment_token.as_str() == token
            && crate::design::scope::root_role(root, &design.brep_segments)
                == Some(crate::design::scope::BrepSegmentRole::Document)
    });
    roots
        .next()
        .is_some_and(|root| root.brep_segment == target.display_name)
        && roots.next().is_none()
}

pub(crate) fn scoped<'a, 'b>(
    ctx: &DecodeContext<'_>,
    document: &'b RseInventory<'a>,
    design: &DesignInventory,
) -> Result<Option<Scoped<'a, 'b>>, CodecError> {
    let ActiveCarrierState::Selected(carrier) = &document.active_carrier else {
        return Ok(None);
    };
    let Some((target, target_meta)) = target_segment(document, &carrier.segment_token) else {
        return Ok(None);
    };
    let mut sources = Vec::new();
    for source in &document.segments {
        let token = source.pair.token.key().as_str();
        if !names_target(design, token, target_meta) {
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
    let links_by_header = base::kernel_links(&inventory.kernel_entity_links);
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
            if let Some(link) =
                base::external_link(source, scope.target, reference, counts, &links_by_header)?
            {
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
        let brep = || {
            self.metadata.iter().filter_map(|meta| {
                let role = match meta.kind.as_str() {
                    "pm_brep" => BrepSegmentRole::Document,
                    "mb_brep" => BrepSegmentRole::FlatPattern,
                    _ => return None,
                };
                Some((meta.display_name.as_str(), role))
            })
        };
        let mut roots = self.roots.iter().filter(|root| {
            root.identity.segment_token == wrapper.identity.segment_token
                && named_role(&root.brep_segment, brep()) == Some(BrepSegmentRole::Document)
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

/// The wrappers that the active nodes before `node` produce.
#[cfg(test)]
pub(crate) fn produced_before(
    nodes: Nodes<'_>,
    results: &[FeatureResult],
    node: &Node,
    records: &ProducerRecords<'_>,
) -> HashSet<String> {
    producer_events(nodes, results, records)
        .into_iter()
        .filter(|(ordinal, _)| node.placed && *ordinal < node.ordinal)
        .map(|(_, wrapper)| wrapper)
        .collect()
}

fn producer_events(
    nodes: Nodes<'_>,
    results: &[FeatureResult],
    records: &ProducerRecords<'_>,
) -> Vec<(u64, String)> {
    let mut ordinals = HashMap::new();
    let mut events = Vec::new();
    for producer in nodes.nodes.iter().filter(|node| node.active()) {
        let ordinal = ordinals.entry(&producer.id).or_insert(producer.ordinal);
        *ordinal = (*ordinal).min(producer.ordinal);
        if producer.native(nodes.operations).is_none() {
            continue;
        }
        let Some(source) = records
            .sources
            .get(&producer.record)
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
            events.push((producer.ordinal, output.id()));
        }
    }
    for result in results {
        if let Some(&ordinal) = ordinals.get(&result.output_of) {
            events.extend(
                result
                    .bodies
                    .iter()
                    .map(|body| (ordinal, body.as_str().to_owned())),
            );
        }
    }
    events.sort_unstable_by_key(|event| event.0);
    events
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

/// Resolves the body operands of the operations, and names the bodies of
/// `geometry`.
pub(crate) fn project(
    geometry: &mut Topology,
    nodes: &[Node],
    results: &[FeatureResult],
    bodies: &HashMap<String, BodyId>,
    inventory: &FeatureInventory,
    operations: &mut Operations,
) {
    let records = ProducerRecords::new(
        &inventory.features,
        &inventory.labels,
        &inventory.properties,
    );
    let mut events = None;
    let mut cursor = 0;
    let mut produced = HashSet::new();
    let empty = HashSet::new();
    for node in nodes {
        let source = records.sources.get(&node.record).copied().flatten();
        let earlier = match operations.get(&node.record) {
            Some(operation) if node.placed && operation.needs_produced_before() => {
                let events = events.get_or_insert_with(|| {
                    producer_events(Nodes { nodes, operations }, results, &records)
                });
                let end = events.partition_point(|(ordinal, _)| *ordinal < node.ordinal);
                if end < cursor {
                    produced.clear();
                    cursor = 0;
                }
                produced.extend(events[cursor..end].iter().map(|(_, id)| id.clone()));
                cursor = end;
                &produced
            }
            Some(_) => &empty,
            None => continue,
        };
        let Some(operation) = operations.get_mut(&node.record) else {
            continue;
        };
        let group = operation
            .is_combine()
            .then(|| source.and_then(|source| tools_group(source, &inventory.properties)))
            .flatten();
        let qualified_target = operation.is_split_body()
            && source.is_some_and(|source| qualified_split_target(source, &inventory.properties));
        if operation.resolves_bodies(geometry.bodies.len()) {
            operation.resolve(bodies, earlier, group.as_deref(), qualified_target);
        }
    }
    name_bodies(geometry, bodies, inventory);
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

/// The bodies of the carrier that their descriptors place outside the part's
/// final solid, as one loss naming the count.
///
/// A kernel-entity link of the carrier segment names one stored body by its
/// ASM body key, and its state byte is the body's kind: 0 marks a body of the
/// final solid and 3 a stored body that is not part of it. Neutral geometry
/// states no role for a body, so a body that its own faces already state as
/// open needs no note; a body the geometry holds as a solid does.
pub(crate) fn bodies_outside_final_solid(
    geometry: &Topology,
    links: &[PmDcKernelEntityLink],
    keys: &[BodyNativeKey],
    carrier: &ActiveCarrierRecord,
) -> Option<cadmpeg_ir::report::loss::LossNote> {
    /// The kind of a stored body that is not part of the final solid.
    const OUTSIDE_FINAL_SOLID: u8 = 3;
    let ActiveCarrierRecord::Selected {
        segment_token,
        record_ordinal,
        ..
    } = carrier
    else {
        return None;
    };
    let source = format!("B{segment_token}:record:{record_ordinal}");
    let solid: HashSet<&BodyId> = geometry
        .bodies
        .iter()
        .filter(|body| body.kind == cadmpeg_ir::topology::BodyKind::Solid)
        .map(|body| &body.id)
        .collect();
    let mut outside: HashSet<&BodyId> = HashSet::new();
    for link in links {
        if link.identity.segment_token.as_str() != segment_token.as_str()
            || link.header_value != 0
            || link.state != OUTSIDE_FINAL_SOLID
            || !link.body.qualified()
            || link.body.record_ordinal() != Some(*record_ordinal)
        {
            continue;
        }
        let entity = u64::from(link.entity_id);
        for key in keys {
            if key.source_brep.as_deref() == Some(source.as_str())
                && key.asm_body_key == Some(entity)
                && solid.contains(&key.body)
            {
                outside.insert(&key.body);
            }
        }
    }
    let count = outside.len();
    (count > 0).then(|| {
        crate::loss::InventorLossCode::TopologyBodyOutsideFinalSolid.note(format!(
            "{count} stored body(ies) state that they are not part of the part's final solid, \
             and the neutral model keeps them as solid bodies of the model."
        ))
    })
}

pub(crate) fn native_losses(
    results: &[FeatureResult],
    operations: &super::operation::Operations,
    bodies: &HashMap<String, BodyId>,
) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    let result_count = results
        .iter()
        .flat_map(|result| &result.bodies)
        .filter(|wrapper| !bodies.contains_key(wrapper.as_str()))
        .count();
    let selection_count = operations
        .values()
        .flat_map(super::operation::Operation::body_operands)
        .filter(|operand| !matches!(operand.decision, super::maps::BodyDecision::Named { .. }))
        .count();
    let owners = cadmpeg_core::decode::unique_index(
        results.iter().map(|result| (&result.output_of, result)),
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
