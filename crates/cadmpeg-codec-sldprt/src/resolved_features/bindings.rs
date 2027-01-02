//! Pattern, sweep and scalar operand lane binding.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::assembly::is_supplemental_config_lane;
use super::endpoints::{
    alternate_current_indexed_curve_endpoint_indices, compact_indexed_curve_endpoint_indices,
    compact_legacy_curve_endpoint_indices, extended_compact_indexed_curve_endpoint_indices,
    marker_is_selected_construction_line, wide_indexed_curve_endpoint_indices,
};
use super::markers::{
    current_reverse_incidence_endpoint_offsets, linked_profile_point, relation_bindings,
};
use super::operands::resolve_scalar_operand_markers;
use super::relation_records::{feature_intervals, relation_instances, ReadDimension};
use super::relation_table::LaneHandles;
use super::scalars::{FeatureObjectNames, FeatureObjects};
use super::selections::{
    compact_body_selections, compact_edge_selections, compact_surface_selections,
    coordinate_marker_local_links, generated_surface_identities, marker_local_links,
    unique_marker_candidate,
};
use super::typed_relations::{
    legacy_terminal_indexed_profile_line, marker_curve_endpoint_markers_with, marker_referrers,
};
use crate::classification::{native_object_class, NativeClassKind};
use crate::design_read::nodes::Node;
use crate::history::classify::HistoryMetadata;
use crate::records::is_dissected_profile_feature;
use crate::records::{FeatureInputLane, SketchInputEntity, SketchInputKind, SketchInputLink};
use crate::stored::NATIVE_TO_IR;
use cadmpeg_core::decode::index_from_u64;
use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::PositiveLength;
use std::collections::{HashMap, HashSet};

const EPS_BINDINGS_BIND_DETACHED_SPATIAL_RELATION_OBJECTS_E9: f64 = 1e-9;

pub(super) fn history_metadata_ids(histories: &[crate::records::FeatureHistory]) -> HashSet<&str> {
    let mut ids = HashSet::new();
    for history in histories {
        let metadata = HistoryMetadata::new(&history.features);
        for feature in &history.features {
            if metadata.contains(feature) {
                ids.insert(feature.id.as_str());
            }
        }
    }
    ids
}

pub(crate) fn bind_scalar_operands(
    ctx: &DecodeContext<'_>,
    histories: &[crate::records::FeatureHistory],
    lanes: &mut [FeatureInputLane],
    linear: PositiveLength,
    walked: ReadDimension<'_>,
) -> Result<Vec<LossNote>, cadmpeg_core::CodecError> {
    bind_scalar_operands_beside(ctx, histories, lanes, &[], linear, walked)
}

pub(crate) fn bind_scalar_operands_beside(
    ctx: &DecodeContext<'_>,
    histories: &[crate::records::FeatureHistory],
    lanes: &mut [FeatureInputLane],
    beside: &[FeatureInputLane],
    linear: PositiveLength,
    walked: ReadDimension<'_>,
) -> Result<Vec<LossNote>, cadmpeg_core::CodecError> {
    let mut notes = Vec::new();
    let mut represented_sketches = represented_sketch_features(histories, lanes);
    represented_sketches.extend(represented_sketch_features(histories, beside));
    let metadata_ids = history_metadata_ids(histories);
    let features_by_id = crate::records::HistoryFeatures::new(histories);
    for lane in lanes {
        for entity in &mut lane.sketch_entities {
            entity.feature_ref = None;
            entity.links = None;
        }
        let names = FeatureObjectNames::new(&lane.names);
        let mut starts = histories
            .iter()
            .flat_map(|history| &history.features)
            .filter(|feature| !metadata_ids.contains(feature.id.as_str()))
            .filter(|feature| feature.input_class.as_deref() != Some("moSketchBitmap_c"))
            .filter_map(|feature| Some((names.of_sketch(feature)?.offset, feature.id.as_str())))
            .collect::<Vec<_>>();
        starts.sort_unstable_by_key(|left| left.0);
        if histories
            .iter()
            .flat_map(|history| &history.features)
            .any(|feature| {
                feature.input_class.as_deref() == Some("moSketchBitmap_c")
                    && names.of(feature).is_some()
            })
        {
            notes.push(crate::loss::SldprtLossCode::SketchBitmapOwnershipAssumed.note(
                "Sketch geometry after a picture object uses the enclosing feature interval (EV-165).",
            ));
        }
        let owner = |offset| {
            let after = starts.partition_point(|&(start, _)| start <= offset);
            let &(start, id) = starts.get(after.checked_sub(1)?)?;
            (start < offset).then(|| id.to_owned())
        };
        for entity in &mut lane.sketch_entities {
            if let Some(id) = owner(entity.offset()) {
                entity.feature_ref = Some(id);
            }
        }
        for reference in &mut lane.references {
            if let Some(id) = owner(reference.offset) {
                reference.feature_ref = Some(id);
            }
        }
        for scalar in &mut lane.scalars {
            if let Some(id) = owner(scalar.offset) {
                scalar.feature_ref = Some(id);
            }
        }
        bind_detached_legacy_sketch_objects(ctx, histories, &represented_sketches, lane)?;
        for pair in starts.windows(2) {
            let [(_, parent_id), (child_start, child_id)] = pair else {
                continue;
            };
            let (Some(parent), Some(child)) =
                (features_by_id.get(parent_id), features_by_id.get(child_id))
            else {
                continue;
            };
            if native_object_class(parent.input_class.as_deref().unwrap_or_default())
                != NativeClassKind::Extrusion
                && !matches!(parent.xml_tag.as_str(), "Extrusion" | "Cut")
            {
                continue;
            }
            if !is_dissected_profile_feature(child) {
                continue;
            }
            let child_end = starts
                .get(starts.partition_point(|(offset, _)| offset <= child_start))
                .map(|(offset, _)| *offset);
            for scalar in lane.scalars.iter_mut().filter(|scalar| {
                scalar.offset > *child_start
                    && child_end.is_none_or(|end| scalar.offset < end)
                    && scalar.feature_ref.as_deref() == Some(*child_id)
            }) {
                scalar.feature_ref = Some((*parent_id).to_owned());
            }
        }
        notes.extend(finalize_lane_bindings(histories, lane, linear, walked)?);
    }
    Ok(notes)
}

pub(crate) fn finalize_lane_bindings(
    histories: &[crate::records::FeatureHistory],
    lane: &mut FeatureInputLane,
    linear: PositiveLength,
    walked: ReadDimension<'_>,
) -> Result<Vec<LossNote>, cadmpeg_core::CodecError> {
    normalize_indexed_curve_entities(lane);
    let mut marker_ids = HashMap::<String, HashMap<u32, Vec<(String, bool)>>>::new();
    for entity in &lane.sketch_entities {
        if let (Some(feature), Some(local_id)) = (&entity.feature_ref, entity.local_id()) {
            if !marker_ids.contains_key(feature.as_str()) {
                marker_ids.insert(feature.to_owned(), HashMap::new());
            }
            if let Some(by_local) = marker_ids.get_mut(feature.as_str()) {
                let candidates = by_local.entry(local_id).or_default();
                candidates.push((entity.id().to_owned(), entity.coordinates_m.is_some()));
            }
        }
    }
    for entity in &mut lane.sketch_entities {
        let Ok(offset) = usize::try_from(entity.offset()) else {
            continue;
        };
        let local_links =
            if let Some((local_ids, selector)) = marker_local_links(&lane.native_payload, offset) {
                let mut links = Vec::new();
                links.extend(local_ids);
                Some((links, selector))
            } else {
                coordinate_marker_local_links(&lane.native_payload, offset)
            };
        let Some((local_ids, selector)) = local_links else {
            continue;
        };
        let Some(owner) = &entity.feature_ref else {
            continue;
        };
        let mut links = Vec::new();
        for local_id in local_ids {
            let Some(entity_ref) = marker_ids
                .get(owner.as_str())
                .and_then(|by_local| by_local.get(&u32::from(local_id)))
                .and_then(|candidates| unique_marker_candidate(candidates))
            else {
                continue;
            };
            links.push(SketchInputLink {
                local_id,
                entity_ref: entity_ref.to_owned(),
            });
        }
        if let Some(links) = crate::records::SketchInputLinks::new(selector, links) {
            entity.links = Some(links);
        }
    }
    bind_resolved_curve_vertices(lane);
    let mut entities_by_feature = HashMap::<&str, Vec<&SketchInputEntity>>::new();
    for entity in &lane.sketch_entities {
        if let Some(feature) = entity.feature_ref.as_deref() {
            let entities = entities_by_feature.entry(feature).or_default();
            entities.push(entity);
        }
    }
    let handles = LaneHandles::new(&lane.native_payload);
    for scalar in &mut lane.scalars {
        let feature = scalar.feature_ref.as_deref();
        let entities = feature.and_then(|feature| entities_by_feature.get(feature));
        let entities = entities.into_iter().flatten().copied();
        let resolved = resolve_scalar_operand_markers(entities, &scalar.operands, &handles);
        for (operand, resolved) in scalar.operands.iter_mut().zip(resolved) {
            operand.entity_ref = resolved.map(|entity| entity.id().to_owned());
        }
    }
    let mut scalar_owners = HashMap::new();
    for scalar in &lane.scalars {
        scalar_owners.insert(scalar.id.as_str(), scalar.feature_ref.as_deref());
    }
    for binding in &mut lane.relation_bindings {
        binding.feature_ref = scalar_owners
            .get(binding.scalar_ref.as_str())
            .copied()
            .flatten()
            .map(str::to_owned);
    }
    let intervals = feature_intervals(histories, lane);
    lane.relation_bindings = relation_bindings(&lane.id, &lane.classes, &lane.scalars, &intervals)?;
    let relations = relation_instances(histories, lane, linear, walked)?;
    let mut notes = relations.notes;
    lane.relation_instances = relations.instances;
    lane.body_selections = compact_body_selections(histories, lane)?;
    lane.edge_selections = compact_edge_selections(histories, lane, &mut notes)?;
    lane.surface_selections = compact_surface_selections(histories, lane, &mut notes)?;
    lane.generated_surface_identities = generated_surface_identities(lane)?;
    Ok(notes)
}

fn represented_sketch_features(
    histories: &[crate::records::FeatureHistory],
    lanes: &[FeatureInputLane],
) -> HashSet<String> {
    let metadata_ids = history_metadata_ids(histories);
    let features = histories
        .iter()
        .flat_map(|history| &history.features)
        .filter(|feature| !metadata_ids.contains(feature.id.as_str()))
        .collect::<Vec<_>>();
    let mut represented = HashSet::new();
    for lane in lanes {
        if is_supplemental_config_lane(lane) {
            continue;
        }
        let objects = FeatureObjects::among(features.iter().copied(), lane);
        for (start, end, feature) in objects.intervals() {
            if feature.xml_tag != "Sketch" {
                continue;
            }
            let start = u64_from_index(start);
            let end = end.map(u64_from_index);
            if lane.sketch_entities.iter().any(|entity| {
                entity.offset() > start
                    && end.is_none_or(|end| entity.offset() < end)
                    && entity.coordinates_m.is_some()
            }) {
                represented.insert(feature.id.clone());
            }
        }
    }
    represented
}

pub(crate) fn bind_unresolved_detached_sketch_objects(
    ctx: &DecodeContext<'_>,
    nodes: &[Node],
    histories: &[crate::records::FeatureHistory],
    lanes: &mut [FeatureInputLane],
    beside: &[FeatureInputLane],
    linear: PositiveLength,
    walked: ReadDimension<'_>,
) -> Result<Vec<LossNote>, cadmpeg_core::CodecError> {
    let unresolved = nodes
        .iter()
        .filter(|node| node.is_unbound_sketch())
        .map(|node| node.native_ref.as_str())
        .collect::<HashSet<_>>();
    let mut represented = represented_sketch_features(histories, beside);
    for feature in histories
        .iter()
        .flat_map(|history| &history.features)
        .filter(|feature| feature.xml_tag == "Sketch" && !unresolved.contains(feature.id.as_str()))
    {
        represented.insert(feature.id.clone());
    }
    let mut notes = Vec::new();
    for lane in lanes
        .iter_mut()
        .filter(|lane| is_supplemental_config_lane(lane))
    {
        bind_detached_legacy_sketch_objects(ctx, histories, &represented, lane)?;
        notes.extend(rebind_lane(histories, lane, linear, walked)?);
    }
    Ok(notes)
}

/// Give the records of each sketch object of a `Config-N` lane of `configs` to the feature whose
/// profile names the object, in that lane or in the lane of `lanes` of the same configuration. The
/// order of the source identifiers pairs the objects with the features first, and copies of a
/// sketch can stand in another order.
pub(crate) fn bind_shared_sketch_objects(
    histories: &[crate::records::FeatureHistory],
    configs: &mut [FeatureInputLane],
    lanes: &[FeatureInputLane],
    exact: &super::profiles::ExactProfiles,
    linear: PositiveLength,
) -> Result<(), cadmpeg_core::CodecError> {
    for config in configs {
        let mut beside = lanes.iter();
        let beside = beside.find(|lane| lane.configuration == config.configuration);
        let beside = beside.map(|lane| exact.shared_sketch_owners(&lane.id, &config.id));
        let mut owners = exact.shared_sketch_owners(&config.id, &config.id);
        for (sketch, name) in beside.unwrap_or_default() {
            if !owners
                .iter()
                .any(|(own, by)| own.at == sketch.at && *by == name)
            {
                owners.push((sketch, name));
            }
        }
        let records = owners.iter().filter_map(|(sketch, name)| {
            let (record, _) = sketch.records.first()?;
            Some((*record, *name))
        });
        let exchanged = exchange_owners(histories, config, &records.collect::<Vec<_>>());
        if give_named_objects(histories, config, &owners) || exchanged {
            rebind_lane(histories, config, linear, &|lane, at| {
                exact.reads_dimension(lane, at)
            })?;
        }
    }
    Ok(())
}

/// Bind the records of `lane` again after their features changed. The records start from those
/// that the payload holds, because the first binding classified some of them by their features.
pub(crate) fn rebind_lane(
    histories: &[crate::records::FeatureHistory],
    lane: &mut FeatureInputLane,
    linear: PositiveLength,
    walked: ReadDimension<'_>,
) -> Result<Vec<LossNote>, cadmpeg_core::CodecError> {
    let mut entities = super::markers::admit_sketch_input_entities(&lane.native_payload, &lane.id)?;
    if entities.len() == lane.sketch_entities.len() {
        for (entity, held) in entities.iter_mut().zip(&lane.sketch_entities) {
            entity.feature_ref.clone_from(&held.feature_ref);
        }
        lane.sketch_entities = entities;
    }
    finalize_lane_bindings(histories, lane, linear, walked)
}

/// Give the records of each sketch object of `owners` to the one feature that names it, and tell
/// whether a record of `lane` changed its feature.
fn give_named_objects(
    histories: &[crate::records::FeatureHistory],
    lane: &mut FeatureInputLane,
    owners: &[(&crate::carchive::reader::WalkedSketch, &str)],
) -> bool {
    let mut changed = false;
    for (sketch, name) in owners {
        let mut named = owners.iter().filter(|(other, _)| other.at == sketch.at);
        let features = histories.iter().flat_map(|history| &history.features);
        let mut same = features.filter(|feature| &feature.name == name);
        let (Some(_), None, Some(feature), None) =
            (named.next(), named.next(), same.next(), same.next())
        else {
            continue;
        };
        let span = sketch.span();
        let within = |offset: u64| usize::try_from(offset).is_ok_and(|at| span.contains(&at));
        let entities = lane.sketch_entities.iter_mut();
        let entities = entities.map(|entity| (entity.offset(), &mut entity.feature_ref));
        let references = lane.references.iter_mut();
        let references = references.map(|named| (named.offset, &mut named.feature_ref));
        let scalars = lane.scalars.iter_mut();
        let scalars = scalars.map(|scalar| (scalar.offset, &mut scalar.feature_ref));
        for (offset, owner) in entities.chain(references).chain(scalars) {
            if within(offset) && owner.as_ref() != Some(&feature.id) {
                *owner = Some(feature.id.clone());
                changed = true;
            }
        }
    }
    changed
}

/// Whether the records of `lane` changed their features. `owners` holds a record of each object
/// and the name of its feature.
fn exchange_owners(
    histories: &[crate::records::FeatureHistory],
    lane: &mut FeatureInputLane,
    owners: &[(usize, &str)],
) -> bool {
    let features = || histories.iter().flat_map(|history| &history.features);
    let mut named = HashMap::new();
    for &(record, name) in owners {
        let mut markers = lane.sketch_entities.iter();
        let marker = markers.find(|marker| marker.offset() == u64_from_index(record));
        let held = marker.and_then(|marker| marker.feature_ref.clone());
        let mut same = features().filter(|feature| feature.name == name);
        let (Some(held), Some(feature), None) = (held, same.next(), same.next()) else {
            continue;
        };
        if named.insert(held, feature.id.clone()).is_some() {
            return false;
        }
    }
    named.retain(|held, stated| held != stated);
    let stated = named.values().collect::<HashSet<_>>();
    if named.is_empty() || stated != named.keys().collect() {
        return false;
    }
    let entities = lane.sketch_entities.iter_mut();
    let entities = entities.map(|entity| &mut entity.feature_ref);
    let references = lane.references.iter_mut();
    let references = references.map(|reference| &mut reference.feature_ref);
    let scalars = lane.scalars.iter_mut();
    let scalars = scalars.map(|scalar| &mut scalar.feature_ref);
    for owner in entities.chain(references).chain(scalars) {
        if let Some(stated) = owner.as_ref().and_then(|held| named.get(held)) {
            *owner = Some(stated.clone());
        }
    }
    true
}

fn repeats_a_sketch(
    histories: &[crate::records::FeatureHistory],
    feature: &crate::records::Feature,
) -> bool {
    crate::history::bind::sketch_alias_base_name(&feature.name).is_some_and(|base| {
        histories
            .iter()
            .filter(|history| history.id == feature.parent)
            .flat_map(|history| &history.features)
            .filter(|other| {
                other.xml_tag == "Sketch"
                    && other.name == base
                    && crate::history::bind::repeats_sketch_record(feature, other)
            })
            .count()
            == 1
    })
}

pub(super) fn bind_detached_legacy_sketch_objects(
    ctx: &DecodeContext<'_>,
    histories: &[crate::records::FeatureHistory],
    represented: &HashSet<String>,
    lane: &mut FeatureInputLane,
) -> Result<(), cadmpeg_core::CodecError> {
    const OBJECT_GAP: u64 = 4096;

    if !is_supplemental_config_lane(lane) {
        return Ok(());
    }
    let limit = lane
        .classes
        .iter()
        .find(|class| class.name == "moFeatureDimHandle_c")
        .map_or_else(
            || u64_from_index(lane.native_payload.len()),
            |class| class.offset,
        );
    let relation_bindings = bind_detached_spatial_relation_objects(histories, represented, lane);
    let markers = lane
        .sketch_entities
        .iter()
        .filter(|entity| entity.offset() < limit)
        .filter(|entity| {
            relation_bindings
                .iter()
                .all(|(start, end, _)| entity.offset() < *start || entity.offset() >= *end)
        })
        .map(crate::records::SketchInputEntity::offset)
        .collect::<Vec<_>>();
    let runs = |markers: &[u64]| -> Result<Vec<u64>, cadmpeg_core::CodecError> {
        let Some(&first) = markers.first() else {
            return Ok(Vec::new());
        };
        let mut starts = ctx.alloc_filled(1, first, "collect SLDPRT detached sketch starts")?;
        for pair in markers.windows(2) {
            if pair[1]
                .checked_sub(pair[0])
                .is_some_and(|gap| gap >= OBJECT_GAP)
            {
                starts.push(pair[1]);
            }
        }
        Ok(starts)
    };
    let mut starts = runs(&markers)?;

    let mut owners = histories
        .iter()
        .flat_map(|history| &history.features)
        .filter(|feature| feature.xml_tag == "Sketch")
        .filter(|feature| {
            native_object_class(feature.input_class.as_deref().unwrap_or_default())
                != NativeClassKind::OriginProfileFeature
        })
        .filter(|feature| !represented.contains(&feature.id))
        .filter(|feature| {
            relation_bindings
                .iter()
                .all(|(_, _, owner)| owner != &feature.id)
        })
        .filter_map(|feature| Some((feature.source_value()?, feature)))
        .collect::<Vec<_>>();
    owners.sort_unstable_by_key(|(left, _)| *left);
    let drawn = owners
        .iter()
        .filter(|(_, feature)| !repeats_a_sketch(histories, feature))
        .copied()
        .collect::<Vec<_>>();
    let mut limit = limit;
    if starts.len() != owners.len() && starts.len() == drawn.len() {
        owners.clone_from(&drawn);
    }
    if starts.len() != owners.len() {
        let all = lane
            .sketch_entities
            .iter()
            .filter(|entity| {
                relation_bindings
                    .iter()
                    .all(|(start, end, _)| entity.offset() < *start || entity.offset() >= *end)
            })
            .map(crate::records::SketchInputEntity::offset)
            .collect::<Vec<_>>();
        let unlimited = runs(&all)?;
        if unlimited.len() == owners.len() || unlimited.len() == drawn.len() {
            if unlimited.len() != owners.len() {
                owners = drawn;
            }
            starts = unlimited;
            limit = u64_from_index(lane.native_payload.len());
        }
    }
    if starts.len() != owners.len() {
        return Ok(());
    }

    for (index, (&start, (_, owner))) in starts.iter().zip(owners).enumerate() {
        let end = index
            .checked_add(1)
            .and_then(|next| starts.get(next))
            .copied()
            .unwrap_or(limit);
        for entity in lane
            .sketch_entities
            .iter_mut()
            .filter(|entity| entity.offset() >= start && entity.offset() < end)
        {
            entity.feature_ref = Some(owner.id.clone());
        }
        for reference in lane
            .references
            .iter_mut()
            .filter(|reference| reference.offset >= start && reference.offset < end)
        {
            reference.feature_ref = Some(owner.id.clone());
        }
        for scalar in lane
            .scalars
            .iter_mut()
            .filter(|scalar| scalar.offset >= start && scalar.offset < end)
        {
            scalar.feature_ref = Some(owner.id.clone());
        }
    }
    Ok(())
}

pub(super) fn spatial_relation_manager_ranges(lane: &FeatureInputLane) -> Vec<(u64, u64)> {
    let mut ranges = spatial_relation_manager_candidates(lane).collect::<Vec<_>>();
    ranges.sort_unstable_by(Ord::cmp);
    ranges.dedup();
    ranges
}

fn spatial_relation_manager_candidates(
    lane: &FeatureInputLane,
) -> impl Iterator<Item = (u64, u64)> + '_ {
    lane.classes
        .iter()
        .filter(|class| class.name == "sg3DPlaneHandle")
        .filter_map(|plane| {
            let start = lane
                .classes
                .iter()
                .filter(|class| class.name == "moRelMgr_c" && class.offset < plane.offset)
                .max_by_key(|class| class.offset)?
                .offset;
            let end = lane
                .classes
                .iter()
                .filter(|class| class.name == "suObList" && class.offset > plane.offset)
                .min_by_key(|class| class.offset)?
                .offset;
            (start < plane.offset && plane.offset < end).then_some((start, end))
        })
}

fn bind_detached_spatial_relation_objects(
    histories: &[crate::records::FeatureHistory],
    represented: &HashSet<String>,
    lane: &mut FeatureInputLane,
) -> Vec<(u64, u64, String)> {
    let ranges = spatial_relation_manager_ranges(lane);
    if ranges.is_empty() {
        return Vec::new();
    }
    let names = super::scalars::name_values(lane);
    let is_dimension_name = |name: &str| {
        name.strip_prefix('D').is_some_and(|suffix| {
            !suffix.is_empty() && suffix.bytes().all(|byte| byte.is_ascii_digit())
        })
    };
    let mut owners = Vec::new();
    'owner: for feature in histories
        .iter()
        .flat_map(|history| &history.features)
        .filter(|feature| feature.input_class.as_deref() == Some("mo3DProfileFeature_c"))
        .filter(|feature| !represented.contains(&feature.id))
    {
        let mut dimensions = Vec::new();
        for (name, value) in feature
            .parameters
            .iter()
            .filter(|(name, _)| is_dimension_name(name.as_str()))
        {
            let Some(value) = crate::history::literals::parse_dimension_display_length(value)
            else {
                continue 'owner;
            };
            dimensions.push((name.as_str(), value));
        }
        if dimensions.len() >= 3 {
            owners.push((feature, dimensions));
        }
    }
    let mut candidates = Vec::new();
    for &(start, end) in &ranges {
        let scalars = lane
            .scalars
            .iter()
            .filter(|scalar| scalar.offset > start && scalar.offset < end)
            .filter(|scalar| scalar.role != crate::records::FeatureInputScalarRole::Display)
            .filter_map(|scalar| {
                Some((
                    names.get(scalar.name.as_str()).copied()?,
                    scalar.value?.get(),
                ))
            })
            .filter(|(name, _)| is_dimension_name(name))
            .collect::<Vec<_>>();
        for (owner, dimensions) in &owners {
            if !scalars
                .iter()
                .all(|(name, _)| dimensions.iter().any(|(candidate, _)| candidate == name))
                || !dimensions
                    .iter()
                    .all(|(name, _)| scalars.iter().any(|(candidate, _)| candidate == name))
            {
                continue;
            }
            let mut exact = true;
            for (name, expected_mm) in dimensions {
                if !scalars.iter().any(|(candidate, value_m)| {
                    candidate == name
                        && (value_m * NATIVE_TO_IR - expected_mm.get()).abs()
                            <= expected_mm.get().abs().max(1.0)
                                * EPS_BINDINGS_BIND_DETACHED_SPATIAL_RELATION_OBJECTS_E9
                }) {
                    exact = false;
                    break;
                }
            }
            if exact {
                candidates.push((start, end, owner.id.as_str()));
            }
        }
    }
    let mut bound = Vec::new();
    for &(start, end, owner) in &candidates {
        if candidates
            .iter()
            .filter(|(candidate_start, candidate_end, _)| {
                *candidate_start == start && *candidate_end == end
            })
            .count()
            != 1
        {
            continue;
        }
        if candidates
            .iter()
            .filter(|(_, _, candidate_owner)| *candidate_owner == owner)
            .count()
            == 1
        {
            bound.push((start, end, owner.to_owned()));
        }
    }
    for (start, end, owner) in &bound {
        for entity in lane
            .sketch_entities
            .iter_mut()
            .filter(|entity| entity.offset() > *start && entity.offset() < *end)
        {
            entity.feature_ref = Some(owner.to_owned());
        }
        for reference in lane
            .references
            .iter_mut()
            .filter(|reference| reference.offset > *start && reference.offset < *end)
        {
            reference.feature_ref = Some(owner.to_owned());
        }
        for scalar in lane
            .scalars
            .iter_mut()
            .filter(|scalar| scalar.offset > *start && scalar.offset < *end)
        {
            scalar.feature_ref = Some(owner.to_owned());
        }
    }
    bound
}

pub(super) fn normalize_indexed_curve_entities(lane: &mut FeatureInputLane) {
    let terminal_lines = {
        let markers = lane.sketch_entities.iter().collect::<Vec<_>>();
        let mut terminal = HashSet::new();
        for curve in &markers {
            if legacy_terminal_indexed_profile_line(&lane.native_payload, curve, &markers) {
                terminal.insert(curve.id().to_owned());
            }
        }
        terminal
    };
    for marker in &mut lane.sketch_entities {
        if terminal_lines.contains(marker.id()) {
            marker.reclassify(SketchInputKind::LineOrCircle);
        }
    }
    let mut endpoints = HashMap::<String, HashSet<u32>>::new();
    for curve in &lane.sketch_entities {
        let Some(feature) = curve.feature_ref.as_deref() else {
            continue;
        };
        let Some(offset) = index_from_u64(curve.offset()) else {
            continue;
        };
        let Some(indices) = wide_indexed_curve_endpoint_indices(&lane.native_payload, offset)
            .or_else(|| compact_indexed_curve_endpoint_indices(&lane.native_payload, offset))
            .or_else(|| {
                extended_compact_indexed_curve_endpoint_indices(&lane.native_payload, offset)
            })
            .or_else(|| compact_legacy_curve_endpoint_indices(&lane.native_payload, offset))
            .or_else(|| {
                alternate_current_indexed_curve_endpoint_indices(&lane.native_payload, offset)
            })
        else {
            continue;
        };
        if !endpoints.contains_key(feature) {
            endpoints.insert(feature.to_owned(), HashSet::new());
        }
        if let Some(by_index) = endpoints.get_mut(feature) {
            for index in indices {
                by_index.insert(index);
            }
        }
    }
    let linked_endpoint_coordinates = {
        let markers = lane.sketch_entities.iter().collect::<Vec<_>>();
        let mut coordinates = HashMap::new();
        for curve in &lane.sketch_entities {
            let Some(offsets) =
                current_reverse_incidence_endpoint_offsets(&lane.native_payload, curve, &markers)
            else {
                continue;
            };
            for offset in offsets {
                let Ok(native_offset) = usize::try_from(offset) else {
                    continue;
                };
                let Some((point, _)) = linked_profile_point(&lane.native_payload, native_offset)
                else {
                    continue;
                };
                coordinates.insert(offset, point);
            }
        }
        coordinates
    };
    for marker in &mut lane.sketch_entities {
        let Some((feature, index)) = marker.feature_ref.as_deref().zip(marker.object_index())
        else {
            continue;
        };
        if marker.coordinates_m.is_none() {
            marker.coordinates_m = linked_endpoint_coordinates.get(&marker.offset()).copied();
        }
        if (endpoints
            .get(feature)
            .is_some_and(|indices| indices.contains(&index))
            || linked_endpoint_coordinates.contains_key(&marker.offset()))
            && marker.coordinates_m.is_some()
        {
            marker.reclassify(SketchInputKind::Point);
        }
    }
}

fn bind_resolved_curve_vertices(lane: &mut FeatureInputLane) {
    let lists = super::sketch_lists::SketchRecordLists::new(&lane.native_payload);
    let selected_axis_endpoints = {
        let mut markers_by_id = HashMap::new();
        for marker in &lane.sketch_entities {
            markers_by_id.insert(marker.id(), marker);
        }
        let markers = lane.sketch_entities.iter().collect::<Vec<_>>();
        let markers = super::endpoints::coordinate_rosters::CoordinateRosters::new(markers, &lists);
        let referrers = marker_referrers(&markers_by_id);
        let mut selected = HashSet::new();
        for curve in markers.iter().copied().filter(|curve| {
            index_from_u64(curve.offset()).is_some_and(|offset| {
                marker_is_selected_construction_line(&lane.native_payload, offset)
            })
        }) {
            for marker in marker_curve_endpoint_markers_with(
                &lane.native_payload,
                curve,
                &markers_by_id,
                Some(&referrers),
                &markers,
            )
            .into_iter()
            .filter(|marker| marker.coordinates_m.is_some())
            {
                selected.insert(marker.id().to_owned());
            }
        }
        selected
    };
    for marker in &mut lane.sketch_entities {
        if selected_axis_endpoints.contains(marker.id()) {
            marker.reclassify(SketchInputKind::Point);
        }
    }
    loop {
        let mut markers_by_id = HashMap::new();
        for marker in &lane.sketch_entities {
            markers_by_id.insert(marker.id(), marker);
        }
        let markers = lane.sketch_entities.iter().collect::<Vec<_>>();
        let markers = super::endpoints::coordinate_rosters::CoordinateRosters::new(markers, &lists);
        let referrers = marker_referrers(&markers_by_id);
        let mut resolved_curves = HashSet::new();
        let mut resolved_endpoints = HashSet::new();
        for curve in markers.iter().copied().filter(|marker| {
            matches!(
                marker.kind(),
                SketchInputKind::LineOrCircle | SketchInputKind::Arc
            )
        }) {
            let endpoints = marker_curve_endpoint_markers_with(
                &lane.native_payload,
                curve,
                &markers_by_id,
                Some(&referrers),
                &markers,
            );
            if endpoints.len() == 2 {
                resolved_curves.insert(curve.id().to_owned());
            }
            for marker in endpoints
                .into_iter()
                .filter(|marker| marker.coordinates_m.is_some())
            {
                resolved_endpoints.insert(marker.id().to_owned());
            }
        }
        let mut changed = false;
        for marker in &mut lane.sketch_entities {
            if marker.kind() != SketchInputKind::Point
                && resolved_endpoints.contains(marker.id())
                && !resolved_curves.contains(marker.id())
            {
                marker.reclassify(SketchInputKind::Point);
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
}

#[cfg(test)]
mod bindings_tests;
