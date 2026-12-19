// SPDX-License-Identifier: Apache-2.0
//! Direct edge operands in the stored input revision namespace.

use std::collections::{HashMap, HashSet};

use cadmpeg_asm::{nurbs::toks::SubtypeTable, sab::Record};
use cadmpeg_core::{
    decode::{unique_index, DecodeContext, View},
    CodecError,
};
use cadmpeg_ir::ids::HistoricalEdgeId;

use super::{geometry::EdgeGeometry, PmDcFeaturePropertyKind};
use crate::feature::history_views::ResultStates;
use crate::feature::node::Node;
use crate::feature::operation::operands::{EdgeRead, InputEdge};
use crate::feature::operation::{Operation, Operations};
use crate::pmdc::{state_content_header, u32_list_with_context, Cursor, PmDcReference};

mod state;

/// The largest generator array that a direct edge selector stores.
// resource-cap: MAX_SELECTOR_GENERATORS = 1
const MAX_SELECTOR_GENERATORS: usize = 4;

#[derive(Clone, Debug)]
pub(in crate::feature) struct StoredSelector {
    pub(in crate::feature) source: u32,
    pub(in crate::feature) generators: Vec<u32>,
    pub(super) secondary: Vec<u32>,
    pub(super) key: u32,
    body: PmDcReference,
    body_source: u32,
    item: PmDcReference,
    context: PmDcReference,
}

pub(in crate::feature) fn parse(
    ctx: &DecodeContext<'_>,
    payload: View<'_>,
    version: u8,
) -> Result<Option<StoredSelector>, CodecError> {
    let mut cursor = Cursor::new(payload);
    let header = state_content_header(&mut cursor, version)?;
    if cursor.i32("edge selector state")? != -1
        || cursor.u8("edge selector enabled")? != 1
        || cursor.u8("edge selector form")? != 5
    {
        return Ok(None);
    }
    let body = cursor.reference("edge selector body")?;
    let body_source = cursor.u32("edge selector topology")?;
    if (super::selector_has_qualifier(version) && cursor.u32("edge selector qualifier")? != 0)
        || cursor.u32("edge selector naming form")? != body_source
    {
        return Ok(None);
    }
    let generators = u32_list_with_context(ctx, &mut cursor, 8, "edge selector generators")?;
    let secondary = u32_list_with_context(ctx, &mut cursor, 8, "edge selector secondary names")?;
    let mut distinct = HashSet::new();
    if !(1..=MAX_SELECTOR_GENERATORS).contains(&generators.values().len())
        || generators.values().contains(&0)
        || generators.values().iter().collect::<HashSet<_>>().len() != generators.values().len()
        || secondary.values().contains(&0)
        || !generators
            .values()
            .iter()
            .chain(secondary.values())
            .all(|value| distinct.insert(*value))
        || cursor.u8("edge selector suffix form")? != 0
    {
        return Ok(None);
    }
    let item = cursor.reference("edge selector item")?;
    let context = cursor.reference("edge selector context")?;
    let key = cursor.u32("edge selector key")?;
    cursor.finish("edge selector")?;
    let mut names = ctx.alloc_filled(
        generators.values().len(),
        0,
        "retain Inventor edge selector generators",
    )?;
    names.copy_from_slice(generators.values());
    let mut secondary_names = ctx.alloc_filled(
        secondary.values().len(),
        0,
        "retain Inventor edge selector secondary names",
    )?;
    secondary_names.copy_from_slice(secondary.values());
    Ok(Some(StoredSelector {
        source: header.source_index,
        generators: names,
        secondary: secondary_names,
        key,
        body,
        body_source,
        item,
        context,
    }))
}

/// Whether every secondary name of the selector is a feature source index of its segment.
pub(super) fn secondary_names_known(selector: &StoredSelector, features: &HashSet<u32>) -> bool {
    selector
        .secondary
        .iter()
        .all(|name| features.contains(name))
}

pub(in crate::feature) fn source(payload: View<'_>, version: u8) -> Result<u32, CodecError> {
    Ok(state_content_header(&mut Cursor::new(payload), version)?.source_index)
}

pub(in crate::feature) fn links(
    selector: &StoredSelector,
    type_at: impl Fn(u32) -> Option<[u8; 16]>,
    body_source_at: impl Fn(u32) -> Option<u32>,
) -> bool {
    let target = |reference: PmDcReference, expected| {
        reference.qualified() && reference.record_ordinal().and_then(&type_at) == Some(expected)
    };
    target(selector.body, crate::pmdc::inventor_id(0x9087_4d47))
        && selector.body.record_ordinal().and_then(&body_source_at) == Some(selector.body_source)
        && target(selector.item, super::super::EDGE_ITEM_TYPE)
        && target(
            selector.context,
            [
                0x42, 0x20, 0xe9, 0xcc, 0xd1, 0x11, 0xc5, 0x71, 0, 8, 0xa7, 0xba, 0x32, 0xa3, 0xdc,
                9,
            ],
        )
}

#[derive(Clone, Debug)]
pub(in crate::feature) struct SelectedEdge {
    /// The matched owner with the lowest record index.
    pub(in crate::feature) owner: i64,
    /// Number of matched owners, all with the same geometry.
    pub(in crate::feature) owners: usize,
    /// Length of the generator array of the selector.
    pub(in crate::feature) generators: usize,
    pub(in crate::feature) secondary: usize,
    pub(in crate::feature) item: u32,
    pub(in crate::feature) geometry: EdgeGeometry,
    /// Entity indexes of the two faces that use the owner, when the edge has
    /// exactly one matched owner and its coedge ring holds two distinct faces.
    pub(in crate::feature) faces: Option<[i64; 2]>,
    /// A matched owner carries a matching attribute whose qualifier is not
    /// zero.
    pub(in crate::feature) qualifier_assumed: bool,
    /// Whether the geometry samples the fitted spline approximation of a
    /// procedural carrier.
    pub(in crate::feature) fitted: bool,
}

pub(crate) const fn supported_schema(schema: u32) -> bool {
    matches!(schema, 38 | 40 | 41 | 42 | 43 | 44)
}

pub(in crate::feature) fn selected(
    ctx: &DecodeContext<'_>,
    records: &[Record],
    selectors: &[StoredSelector],
    schema: u32,
) -> Result<HashMap<u32, SelectedEdge>, CodecError> {
    if !supported_schema(schema) {
        return Ok(HashMap::new());
    }
    let by_index = unique_index(
        records
            .iter()
            .filter_map(|record| Some((i64::try_from(record.index).ok()?, record))),
    );
    let by_index = by_index
        .into_iter()
        .filter_map(|(index, record)| Some((index, record?)))
        .collect::<HashMap<_, _>>();
    let subtypes = SubtypeTable::from_records(records);
    let mut matches: HashMap<(u32, u32), HashMap<i64, bool>> = HashMap::new();
    for record in records {
        if let Some((source, key, owner, qualifier)) = super::matched_qualified(record, schema) {
            if by_index
                .get(&owner)
                .is_some_and(|record| super::is_edge(record))
            {
                matches
                    .entry((source, key))
                    .or_default()
                    .entry(owner)
                    .and_modify(|assumed| *assumed |= qualifier != 0)
                    .or_insert(qualifier != 0);
            }
        }
    }
    let selectors = unique_index(selectors.iter().map(|selector| (selector.source, selector)));
    let mut edges = Vec::new();
    for selector in selectors.values() {
        let Some(selector) = selector.as_ref() else {
            continue;
        };
        let Some(owners) = matches.get(&(selector.source, selector.key)) else {
            continue;
        };
        let Some(owner) = owners.keys().min().copied() else {
            continue;
        };
        // The lowest-index owner supplies the baseline and the emitted
        // geometry, whatever the order in which the owners were matched.
        let mut ordered = owners.keys().copied().collect::<Vec<_>>();
        ordered.sort_unstable();
        let mut geometry = None::<super::geometry::EdgeGeometry>;
        let mut fitted = false;
        let mut agree = true;
        for candidate in &ordered {
            let Some(edge) = by_index.get(candidate) else {
                agree = false;
                break;
            };
            let Some((found, approximation)) =
                super::geometry::revision(ctx, edge, &by_index, &subtypes)?
            else {
                agree = false;
                break;
            };
            fitted |= approximation;
            match &geometry {
                Some(first) if !first.same_as(&found) => {
                    agree = false;
                    break;
                }
                Some(_) => {}
                None => geometry = Some(found),
            }
        }
        let Some(geometry) = geometry.filter(|_| agree) else {
            continue;
        };
        let Some(item) = selector.item.record_ordinal() else {
            continue;
        };
        edges.push((
            selector.source,
            SelectedEdge {
                owner,
                owners: owners.len(),
                generators: selector.generators.len(),
                secondary: selector.secondary.len(),
                item,
                geometry,
                faces: if owners.len() == 1 {
                    super::adjacency::faces(owner, &by_index)
                } else {
                    None
                },
                qualifier_assumed: owners.values().any(|assumed| *assumed),
                fitted,
            },
        ));
    }
    Ok(unique_index(edges)
        .into_iter()
        .filter_map(|(source, edge)| Some((source, edge?)))
        .collect())
}

/// An edge treatment whose edges join the stored input revisions.
#[derive(Clone, Copy)]
enum Treatment {
    Fillet,
    Chamfer,
}

fn controls<'a>(
    treatment: Treatment,
    source: &crate::feature::PmDcFeature,
    corner: bool,
    property: impl Fn(PmDcReference) -> Option<&'a crate::feature::PmDcFeatureProperty>,
) -> bool {
    match treatment {
        Treatment::Fillet => {
            crate::feature::fillet::explicit_selection_controls(source, corner, property)
        }
        Treatment::Chamfer => {
            crate::feature::chamfer::explicit_selection_controls(source, property)
        }
    }
}

pub(in crate::feature) fn edge_id(
    token: &str,
    source: u32,
) -> Result<HistoricalEdgeId, CodecError> {
    HistoricalEdgeId::mint(format!("inventor:input-edge#{token}-{source}"))
        .map_err(CodecError::malformed)
}

pub(crate) fn selection_sources<'a>(
    collection: &crate::feature::PmDcFeatureProperty,
    property: impl Fn(PmDcReference) -> Option<&'a crate::feature::PmDcFeatureProperty>,
) -> Option<Vec<(u32, u32)>> {
    sources(collection, property, false)
}

/// The selector source indexes of the listed items of an edge collection.
/// An item that stores an empty index-reference list selects no edge and
/// contributes no source.
pub(crate) fn listed_sources<'a>(
    collection: &crate::feature::PmDcFeatureProperty,
    property: impl Fn(PmDcReference) -> Option<&'a crate::feature::PmDcFeatureProperty>,
) -> Option<Vec<(u32, u32)>> {
    sources(collection, property, true)
}

fn sources<'a>(
    collection: &crate::feature::PmDcFeatureProperty,
    property: impl Fn(PmDcReference) -> Option<&'a crate::feature::PmDcFeatureProperty>,
    skip_empty: bool,
) -> Option<Vec<(u32, u32)>> {
    let PmDcFeaturePropertyKind::References {
        family: crate::feature::PmDcFeatureReferenceFamily::EdgeCollection,
        items,
    } = &collection.kind
    else {
        return None;
    };
    if items.references().is_empty() {
        return None;
    }
    let mut sources = Vec::new();
    for reference in items.references() {
        let item = property(*reference)?;
        let PmDcFeaturePropertyKind::EdgeItem {
            index_references,
            index_reference_value,
            value: 0,
        } = &item.kind
        else {
            return None;
        };
        if index_references.values().is_empty() {
            if skip_empty {
                continue;
            }
            return None;
        }
        if *index_reference_value != -1 {
            return None;
        }
        for source in index_references.values() {
            if sources.iter().any(|(_, previous)| previous == source) {
                return None;
            }
            sources.push((item.identity.record_ordinal, *source));
        }
    }
    (!sources.is_empty()).then_some(sources)
}

pub(crate) fn project(
    ctx: &DecodeContext<'_>,
    nodes: &[Node],
    operations: &mut Operations,
    inventory: &crate::feature::FeatureInventory,
    states: Option<&dyn ResultStates>,
) -> Result<(), CodecError> {
    join_input_states(ctx, nodes, operations, inventory, states)?;
    if inventory.edge_inputs.historical.is_empty()
        && inventory.edge_inputs.input_state.borrow().is_empty()
    {
        return Ok(());
    }
    let sources = unique_index(
        inventory
            .features
            .iter()
            .map(|source| (source.id(), source)),
    );
    let properties = unique_index(
        inventory
            .properties
            .iter()
            .map(|property| (property.id(), property)),
    );
    let by_ordinal = unique_index(inventory.properties.iter().map(|property| {
        (
            (
                property.identity.segment_token.as_str(),
                property.identity.record_ordinal,
            ),
            property,
        )
    }));
    let input_state = inventory.edge_inputs.input_state.borrow();
    for node in nodes {
        let (Some(Some(source)), Some(operation)) = (
            sources.get(&node.record).copied(),
            operations.get_mut(&node.record),
        ) else {
            continue;
        };
        let treatment = match operation {
            Operation::Fillet { .. } => Treatment::Fillet,
            Operation::Chamfer { .. } => Treatment::Chamfer,
            _ => continue,
        };
        let token = source.identity.segment_token.as_str();
        let mut labels = inventory.labels.iter().filter(|label| {
            label.identity.segment_token.as_str() == token
                && label.header.owner.record_ordinal() == Some(source.identity.record_ordinal)
        });
        let Some(label) = labels.next() else {
            continue;
        };
        if labels.next().is_some() {
            continue;
        }
        let corner = label.class_id() == crate::feature::CORNER_ROUND_CLASS_ID;
        if !controls(treatment, source, corner, |r| {
            by_ordinal
                .get(&(token, r.record_ordinal()?))?
                .as_ref()
                .copied()
        }) {
            continue;
        }
        let mut owners = HashSet::new();
        let mut revision_sources = HashMap::new();
        let mut projected = Vec::new();
        for operand in operation.edges_mut() {
            let EdgeRead::Native(native) = operand else {
                continue;
            };
            let Some(Some(collection)) = properties.get(native.as_str()) else {
                continue;
            };
            let Some(selected) = listed_sources(collection, |r| {
                by_ordinal
                    .get(&(token, r.record_ordinal()?))?
                    .as_ref()
                    .copied()
            }) else {
                continue;
            };
            let samples = selected
                .iter()
                .map(|(item, source)| {
                    let key = (token.to_owned(), *source);
                    let (edge, from_state) = match input_state.get(&key) {
                        Some(edge) => (edge, true),
                        None => (inventory.edge_inputs.historical.get(&key)?, false),
                    };
                    (edge.item == *item).then_some((*source, edge, from_state))
                })
                .collect::<Option<Vec<_>>>();
            let Some(samples) = samples else {
                continue;
            };
            // The owner indexes of the two joins live in different entity
            // namespaces, so owners compare only within one join; across joins
            // the witness geometry decides whether two picks name one edge.
            let mut group_owners = HashSet::new();
            if samples.iter().any(|(source, edge, from_state)| {
                !group_owners.insert((*from_state, edge.owner))
                    || revision_sources
                        .get(&(*from_state, edge.owner))
                        .is_some_and(|previous| previous != source)
                    || projected.iter().any(|(state, geometry, previous)| {
                        *state != *from_state
                            && *previous != *source
                            && edge.geometry.same_as(geometry)
                    })
                    || samples.iter().any(|(_, other, other_state)| {
                        *other_state != *from_state && edge.geometry.same_as(&other.geometry)
                    })
            }) {
                continue;
            }
            let mut edges = Vec::new();
            for (selected_source, edge, from_state) in samples {
                revision_sources.insert((from_state, edge.owner), selected_source);
                projected.push((from_state, edge.geometry.clone(), selected_source));
                let id = edge_id(token, selected_source)?;
                owners.insert(id.clone());
                edges.push(InputEdge {
                    id,
                    selector: selected_source,
                    sample: edge.geometry.clone(),
                });
            }
            *operand = EdgeRead::Historical {
                edges,
                native: std::mem::take(native),
            };
        }
        if owners.is_empty() {
            continue;
        }
        ctx.charge_entities(
            1 + cadmpeg_core::decode::u64_from_index(owners.len()),
            "project Inventor historical treatment edges",
        )?;
    }
    Ok(())
}

/// Join the selectors of the edge treatments of `nodes` to the edges of the
/// state before each treatment, and keep the result in the inventory.
fn join_input_states(
    ctx: &DecodeContext<'_>,
    nodes: &[Node],
    operations: &Operations,
    inventory: &crate::feature::FeatureInventory,
    states: Option<&dyn ResultStates>,
) -> Result<(), CodecError> {
    let Some(join) = inventory.edge_inputs.state_join.as_ref() else {
        return Ok(());
    };
    let Some(closed) = states.and_then(|states| states.chain()) else {
        return Ok(());
    };
    let sources = unique_index(
        inventory
            .features
            .iter()
            .map(|source| (source.id(), source)),
    );
    let properties = unique_index(
        inventory
            .properties
            .iter()
            .map(|property| (property.id(), property)),
    );
    let by_ordinal = unique_index(inventory.properties.iter().map(|property| {
        (
            (
                property.identity.segment_token.as_str(),
                property.identity.record_ordinal,
            ),
            property,
        )
    }));
    let mut wanted = Vec::new();
    for node in nodes {
        let Some(operation) = operations.get(&node.record) else {
            continue;
        };
        if !matches!(
            operation,
            Operation::Fillet { .. } | Operation::Chamfer { .. }
        ) {
            continue;
        }
        let Some(Some(feature)) = sources.get(&node.record).copied() else {
            continue;
        };
        if feature.identity.segment_token.as_str() != join.token {
            continue;
        }
        let token = feature.identity.segment_token.as_str();
        let mut selectors = Vec::new();
        for operand in operation.edges() {
            let EdgeRead::Native(native) = operand else {
                continue;
            };
            let Some(Some(collection)) = properties.get(native.as_str()) else {
                continue;
            };
            let Some(selected) = listed_sources(collection, |reference| {
                by_ordinal
                    .get(&(token, reference.record_ordinal()?))?
                    .as_ref()
                    .copied()
            }) else {
                continue;
            };
            selectors.extend(selected.into_iter().map(|(_, source)| source));
        }
        if !selectors.is_empty() {
            wanted.push((feature.header.source_index, selectors));
        }
    }
    let edges = state::selected(
        ctx,
        closed,
        join.schema,
        &inventory.edge_inputs.selectors,
        &wanted,
    )?;
    if edges.is_empty() {
        return Ok(());
    }
    let mut input_state = inventory.edge_inputs.input_state.borrow_mut();
    for (source, edge) in edges {
        input_state.insert((join.token.clone(), source), edge);
    }
    Ok(())
}

/// The input-state edges of a part and the record-wide edges of the pairs that
/// the input-state join did not resolve.
struct Joins {
    state: HashMap<(String, u32), SelectedEdge>,
    record: HashMap<(String, u32), SelectedEdge>,
}

impl Joins {
    fn of(inventory: &crate::feature::FeatureInventory) -> Self {
        let input_state = inventory.edge_inputs.input_state.borrow();
        let state = input_state
            .iter()
            .map(|(key, edge)| (key.clone(), edge.clone()))
            .collect::<HashMap<_, _>>();
        let record = inventory
            .edge_inputs
            .historical
            .iter()
            .filter(|(key, _)| !state.contains_key(*key))
            .map(|(key, edge)| (key.clone(), edge.clone()))
            .collect::<HashMap<_, _>>();
        Self { state, record }
    }

    /// The ids of the input edges that `assumed` holds of, from the
    /// input-state join when `from_state` is `Some(true)`, from the
    /// record-wide join when it is `Some(false)`, and from both otherwise.
    fn ids(
        &self,
        from_state: Option<bool>,
        assumed: impl Fn(&SelectedEdge) -> bool,
    ) -> HashSet<HistoricalEdgeId> {
        let state = self.state.iter().filter(|(_, edge)| assumed(edge));
        let record = self.record.iter().filter(|(_, edge)| assumed(edge));
        let edges = match from_state {
            Some(true) => state.collect::<Vec<_>>(),
            Some(false) => record.collect(),
            None => state.chain(record).collect(),
        };
        edges
            .into_iter()
            .filter_map(|((token, source), _)| edge_id(token, *source).ok())
            .collect()
    }
}

/// The number of features that name one of `ids` as an input edge.
fn features_selecting(operations: &Operations, ids: &HashSet<HistoricalEdgeId>) -> usize {
    operations
        .values()
        .filter(|operation| {
            operation
                .edges()
                .into_iter()
                .flat_map(EdgeRead::input_edges)
                .any(|edge| ids.contains(&edge.id))
        })
        .count()
}

pub(super) fn input_state_losses(
    inventory: &crate::feature::FeatureInventory,
    operations: &Operations,
) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    let ids = Joins::of(inventory).ids(Some(false), |_| true);
    let count = operations
        .values()
        .filter(|operation| {
            matches!(
                operation,
                Operation::Fillet { .. } | Operation::Chamfer { .. }
            ) && operation
                .edges()
                .into_iter()
                .flat_map(EdgeRead::input_edges)
                .any(|edge| ids.contains(&edge.id))
        })
        .count();
    if count == 0 {
        Vec::new()
    } else {
        vec![crate::loss::InventorLossCode::FeatureEdgeInputStateAssumed.note(format!(
            "{count} feature(s) use matched edge revisions that no history state confirms as input edges; the selection assumes that each revision belongs to the body before the selecting feature."
        ))]
    }
}

/// One note counting the features that select a named edge that the state
/// before the feature holds in several pieces.
pub(super) fn pieces_losses(
    inventory: &crate::feature::FeatureInventory,
    operations: &Operations,
) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    let count = features_selecting(
        operations,
        &Joins::of(inventory).ids(Some(true), |edge| edge.owners > 1),
    );
    if count == 0 {
        Vec::new()
    } else {
        vec![crate::loss::InventorLossCode::FeatureEdgeInputStatePieces.note(format!(
            "{count} feature(s) select a named edge that the state before the feature holds in several pieces; the selection witnesses the piece with the lowest entity index and the other pieces of the named edge are not listed."
        ))]
    }
}

/// One note counting the features that use a selected input
/// edge with several matched owners of identical geometry.
pub(super) fn ambiguous_owner_losses(
    inventory: &crate::feature::FeatureInventory,
    operations: &Operations,
) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    let count = features_selecting(
        operations,
        &Joins::of(inventory).ids(Some(false), |edge| edge.owners > 1),
    );
    if count == 0 {
        Vec::new()
    } else {
        vec![crate::loss::InventorLossCode::FeatureEdgeOwnerIdenticalGeometry.note(format!("{count} feature(s) select an input edge with several matched owner edges that agree at the start, end, interval midpoint, and midpoint tangent; agreement at these samples is taken as the same edge, the stored body state of the edge is not proven, and the owner with the lowest record index is used."))]
    }
}

/// Longest generator array whose selector has no assumption about the extra
/// generators.
const PLAIN_SELECTOR_GENERATORS: usize = 2;

/// One note counting the features that select an edge through a
/// selector with more than two generators.
pub(super) fn generator_losses(
    inventory: &crate::feature::FeatureInventory,
    operations: &Operations,
) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    let count = features_selecting(
        operations,
        &Joins::of(inventory).ids(None, |edge| edge.generators > PLAIN_SELECTOR_GENERATORS),
    );
    if count == 0 {
        Vec::new()
    } else {
        vec![crate::loss::InventorLossCode::FeatureEdgeSelectorGeneratorsAssumed.note(format!("{count} feature(s) select an input edge through a selector with three or four generators; the selection assumes that the extra generators do not change the matched edge."))]
    }
}

/// One note counting the features that select an input edge whose geometry
/// samples the fitted spline approximation of a procedural carrier.
pub(super) fn fitted_losses(
    inventory: &crate::feature::FeatureInventory,
    operations: &Operations,
) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    let count = features_selecting(
        operations,
        &Joins::of(inventory).ids(None, |edge| edge.fitted),
    );
    if count == 0 {
        Vec::new()
    } else {
        vec![crate::loss::InventorLossCode::FeatureEdgeSampleFitted.note(format!("{count} feature(s) select an input edge on a procedural carrier; the interior point and tangent of its witness come from the stored spline approximation, which is within the stored fit tolerance of the carrier."))]
    }
}

pub(super) fn secondary_losses(
    inventory: &crate::feature::FeatureInventory,
    operations: &Operations,
) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    let count = features_selecting(
        operations,
        &Joins::of(inventory).ids(None, |edge| edge.secondary > 0),
    );
    if count == 0 {
        Vec::new()
    } else {
        vec![crate::loss::InventorLossCode::FeatureEdgeSelectorSecondaryAssumed.note(format!("{count} feature(s) select an input edge through a selector with secondary names; the selection assumes that these names do not change the source-index and key join to the matched edge."))]
    }
}

/// One note counting the features that select an input edge through a
/// matching attribute whose qualifier is not zero.
pub(super) fn qualifier_losses(
    inventory: &crate::feature::FeatureInventory,
    operations: &Operations,
) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    match features_selecting(
        operations,
        &Joins::of(inventory).ids(None, |edge| edge.qualifier_assumed),
    ) {
        0 => Vec::new(),
        count => vec![crate::loss::InventorLossCode::FeatureEdgeMatchQualifierAssumed.note(format!("{count} feature(s) select an input edge through a matching attribute whose last integer is not zero; the selection assumes that the qualifier does not change the matched edge."))],
    }
}

pub(super) fn native_losses(operations: &Operations) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    let count = operations
        .values()
        .filter(|operation| {
            matches!(
                operation,
                Operation::Fillet { .. } | Operation::Chamfer { .. }
            ) && operation
                .edges()
                .into_iter()
                .any(|edges| matches!(edges, EdgeRead::Native(_)))
        })
        .count();
    if count == 0 {
        Vec::new()
    } else {
        vec![crate::loss::InventorLossCode::FeatureEdgeSelectionNative.note(format!("Retained {count} edge-treatment feature(s) with unresolved input-edge revision joins or construction controls."))]
    }
}

#[cfg(test)]
pub(crate) mod tests;
