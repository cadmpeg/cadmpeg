// SPDX-License-Identifier: Apache-2.0
//! The CADIR v11 design layer of a part (part 5 of the CADIR v11
//! specification), projected from the native Keywords feature history.
//!
//! The part is one design scope over its root definition, which owns the
//! bodies of the current geometry. The feature tree is one ordered timeline
//! whose current state, at its rollback position (`docs/formats/sldprt.md`
//! §3.4), holds those bodies; the scope holds the part's parameters and
//! configurations, and an evaluation of each other configuration's stored
//! state. The name tables of those states come from the persistent ids of
//! their faces and bodies. Each sketch that no feature of the timeline
//! restates is the operation of a feature of one unordered `Group`, a root of
//! the scope after the timeline (§5.2). A part whose history holds no feature,
//! or that has no history the decoder reads, states a scope only where it
//! holds a sketch: that `Group` is its one root, its bodies are unproduced,
//! and no configuration has a stated state.

mod base_flange;
mod break_corner;
mod configurations;
mod convert;
mod driven;
mod edge_flange;
mod equations;
mod imported;
mod last_built;
mod mirrored;
mod names;
mod native_values;
mod operation;
mod ops;
mod order;
pub(crate) mod parameters;
pub(crate) mod profile_check;
mod read;
mod sheet_metal;
mod sheet_native;
mod sketch;
#[cfg(test)]
pub(crate) use sketch::solid_extrude_leaves_unprofiled_helpers;
pub(crate) mod states;
mod swept;
#[cfg(test)]
pub(crate) mod tests;
mod tree;
mod typed;
mod units;

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use cadmpeg_core::decode::{DecodeContext, DecodeDepth, Product};
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::Annotations;
use cadmpeg_ir::design::container::{Container, OrderedKind, Rollback, UnorderedKind};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::evaluation::{CurrentState, EvaluationStatus};
use cadmpeg_ir::design::feature::{Feature, FeatureOperation, StoredOrigin};
use cadmpeg_ir::design::ids::{
    ConfigurationId, ContainerId, FeatureId, SketchConstraintId, SketchEntityId, SketchId,
};
use cadmpeg_ir::design::names::NameTable;
use cadmpeg_ir::design::refs::{Member, Position};
use cadmpeg_ir::design::scope::DesignScope;
use cadmpeg_ir::design::units::{Quantity, UnitSymbol, UnitSystem, ValueKind};
use cadmpeg_ir::document::{CadIr, Design};
use cadmpeg_ir::ids::{BodyId, ProductDefinitionId};
use cadmpeg_ir::products::{ExternalDocument, ProductDefinition, ProductDefinitionKind};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::{AnnotationBuilder, Exactness};

use crate::container::ContainerScan;
use crate::design_read::configurations::{of_record, Configuration};
use crate::design_read::DesignRead;
use crate::history::configuration::configuration_lane_assignments;
use crate::loss::{NamedCount, SldprtLossCode};
use crate::records::{FeatureHistory, FeatureInputLane};
use crate::resolved_features::assembly::ConfigurationMaps;
use crate::resolved_features::datums::Datums;
use crate::resolved_features::walked_patterns::WalkedPatterns;
use crate::rollback::{Reading, StoredMarks, Unread};
use crate::sole::sole;
use cadmpeg_parasolid::xt::emitted::replay_solves::ReplaySolves;

pub(crate) use equations::{managers as equation_managers, Managers as EquationManagers};
pub(crate) use names::{faces_of, Persistent};
pub(crate) use parameters::{bare_display_number, displayed_length, DisplayedLength};
pub(crate) use units::{length_places, length_unit};

/// What the decoder reads of a part's operations from more than their
/// history records and lanes.
#[derive(Clone, Copy)]
pub(crate) struct Witnessed<'a> {
    /// The seed lists of the patterns of each lane.
    pub(crate) patterns: &'a WalkedPatterns,
    /// Walked sketch plane pointers and `moFaceRef_c` face references per lane.
    pub(crate) exact_profiles: &'a crate::resolved_features::profiles::ExactProfiles,
}

/// What a part's design is projected from.
pub(crate) struct Part<'a> {
    pub(crate) read: &'a DesignRead,
    pub(crate) histories: &'a [FeatureHistory],
    /// The histories whose features also hold the parameters the decoder
    /// reads from `ResolvedFeatures` scalars, PMI dimensions, and Move Face
    /// translations; their ordinals give the parameters their ids.
    pub(crate) parameter_histories: &'a [FeatureHistory],
    pub(crate) configuration_samples: &'a crate::history::configuration::ConfigurationSamples,
    /// The `ResolvedFeatures` lanes whose scalars type the parameters.
    pub(crate) lanes: &'a [FeatureInputLane],
    /// The padding of the class records that the part's streams hold.
    pub(crate) form_padding: Option<usize>,
    pub(crate) witnessed: Witnessed<'a>,
    pub(crate) datums: &'a Datums,
    /// The datums of each configuration that its own lane holds.
    pub(crate) configuration_datums: &'a [(ConfigurationId, Datums)],
    /// The `Config-N` class map each lane continues, by lane id.
    pub(crate) configuration_maps: &'a ConfigurationMaps,
    pub(crate) sheet_allowances: &'a [(String, [u8; 5])],
    /// The bodies of the current geometry: those of the active
    /// configuration.
    pub(crate) bodies: Vec<BodyId>,
    /// The persistent ids of every decoded face and body.
    pub(crate) persistent: Persistent<'a>,
    /// The source id of the last feature that modified each body.
    pub(crate) body_modifiers: &'a [(String, u32)],
    /// The part's length unit.
    pub(crate) length: Option<UnitSymbol>,
    /// The equation managers of the configuration streams.
    pub(crate) equations: EquationManagers,
    /// The number of decimal places at which the part shows lengths: the
    /// largest its configurations state.
    pub(crate) length_places: Option<u32>,
    /// What the stored marks state of the rollback position.
    pub(crate) rollback: Reading,
    /// The sketch entities read from a curve record of state `0`: curves
    /// outside their sketch's profile.
    pub(crate) outside_profile: &'a HashSet<SketchEntityId>,
    /// The native ids of the configurations whose partition was given up.
    pub(crate) given_up_configurations: &'a BTreeSet<String>,
    /// The container whose partitions store the states between features,
    /// where the decode reads the partitions.
    pub(crate) scan: Option<&'a ContainerScan<'a>>,
    /// The mark records of each partition site.
    pub(crate) marks: &'a StoredMarks<'a>,
    /// The solves that the decode of the current state left, which the
    /// replay of the saved states continues.
    pub(crate) solves: &'a ReplaySolves,
}

/// What [`project`] stated.
#[derive(Default)]
pub(crate) struct Projection {
    /// The number of records added.
    pub(crate) added: usize,
    pub(crate) design: Design,
    pub(crate) root: Option<ProductDefinition>,
    /// The assemblies that picks of other documents run through.
    pub(crate) external: Vec<ProductDefinition>,
    /// The geometry records that the evaluations of the configurations that
    /// are not active hold and no current body reaches, by id, with the
    /// configuration whose state holds each. They are no part of the current
    /// geometry (§5.5).
    pub(crate) retired: BTreeMap<String, ConfigurationId>,
    /// The annotations of the records of the deltas of the states between
    /// features.
    pub(crate) annotations: Annotations,
    /// Decoded relations represented by a shared point, not a relation record.
    pub(crate) shared_point_relations: Vec<cadmpeg_ir::design::ids::SketchConstraintId>,
}

/// The loss for helper records that [`sketch::leave_out`] removes with the
/// value they state. A helper point record of [`sketch::LeftOut::folded`] or
/// [`sketch::LeftOut::restated`] is no such loss: a curve or a point of the
/// sketch states its place. So is a point of [`sketch::LeftOut::built`]: the
/// source states no record for it.
fn sketch_helper_left_out_note(left: &sketch::LeftOut) -> Option<LossNote> {
    let lost = left
        .records
        .iter()
        .filter(|id| !left.folded.contains(id))
        .filter(|id| !left.restated.contains(id))
        .filter(|id| !left.built.contains(id))
        .collect::<Vec<_>>();
    if lost.is_empty() {
        return None;
    }
    let (record, stated, them) = if lost.len() == 1 {
        ("record leaves", "it states", "it")
    } else {
        ("records leave", "they state", "them")
    };
    let (relation, names, leave) = if left.relations.len() == 1 {
        ("relation", "names", "leaves")
    } else {
        ("relations", "name", "leave")
    };
    Some(SldprtLossCode::DesignSketchHelperLeftOut.note(format!(
        "{} helper {record} the design with the value {stated}: a point record whose place no \
         point and no curve of its sketch states, whether it is of point type 2, 6, 8 or 19, of \
         selector 0 and point type 0, or of a selector that has bit 0 set; a line, arc or circle \
         record of selector 1, 5, 8 or 13; a text record; or a curve handle whose slot holds no \
         curve record. No profile loop, feature or name \
         and no relation with a value names {them}, and no relation without a value names \
         {them} together with an entity that stays. The {} {relation} without a value that \
         {names} only records that left {leave} with {them}: {}",
        lost.len(),
        left.relations.len(),
        typed::listed(lost.iter().map(|id| id.as_str().to_owned())),
    )))
}

/// The one feature of `features` that the record `native_ref` names.
fn sole_feature_of_record<'a>(
    features: &'a mut [Feature],
    native_ref: &str,
) -> Option<&'a mut Feature> {
    sole(features.iter_mut().filter(|feature| {
        feature
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str)
            == Some(native_ref)
    }))
}

/// Restate a native `operation` as a stored one of `origin` that keeps its
/// native values. `false` for another operation.
fn keep_stored(operation: &mut FeatureOperation, origin: impl FnOnce() -> StoredOrigin) -> bool {
    let FeatureOperation::Native {
        native_options,
        source_settings,
        ..
    } = operation
    else {
        return false;
    };
    *operation = FeatureOperation::Stored {
        bodies: None,
        tessellations: Vec::new(),
        origin: origin(),
        native_options: std::mem::take(native_options),
        source_settings: std::mem::take(source_settings),
    };
    true
}

/// The loss for helper point records that stay points of the sketch
/// ([`sketch::LeftOut::stated`]): the stored list holds no point for them.
fn sketch_helper_point_stated_note(stated: &[SketchEntityId]) -> Option<LossNote> {
    typed::counted_note(
        SldprtLossCode::DesignSketchHelperPointStated,
        stated,
        format_args!(
            "helper point records stay points of their sketch, which holds no separate sketch \
             point for them: a relation with a value or another part of the design names them, a \
             relation without a value names them together with an entity that stays, or a \
             feature that picks their sketch as a whole keeps their point type"
        ),
        |id| id.as_str().to_owned(),
    )
}

/// The loss for helper curves that stay curves of the sketch: the entity list
/// holds no curve for them. `held` says which of them the design still states.
fn sketch_helper_curve_stated_note(
    entities: &[crate::design_read::sketches::SketchEntity],
    held: impl Fn(&SketchEntityId) -> bool,
) -> Option<LossNote> {
    let mut stated = entities
        .iter()
        .filter(|entity| entity.helper.is_some() && held(entity.id()))
        .filter(|entity| {
            matches!(
                entity.geometry.definition(),
                crate::design_read::sketches::SketchGeometryDefinition::Line { .. }
                    | crate::design_read::sketches::SketchGeometryDefinition::Arc { .. }
                    | crate::design_read::sketches::SketchGeometryDefinition::Circle { .. }
            )
        })
        .map(|entity| entity.id().as_str())
        .collect::<Vec<_>>();
    if stated.is_empty() {
        return None;
    }
    stated.sort_unstable();
    Some(SldprtLossCode::DesignSketchHelperCurveStated.note(format!(
        "{} helper curves stay curves of their sketch, which holds no separate sketch curve for \
         them: a line, arc or circle record of selector 1, 5, 8 or 13 that a relation names, or \
         that a feature which takes open curves picks with its sketch as a whole: {}",
        stated.len(),
        typed::listed(stated.into_iter().map(str::to_owned)),
    )))
}

/// Build the design of a part document and its root definition. Each configuration that is
/// not active has its stored state as an evaluation of its own. A rollback
/// reading that does not fix the position, a configuration whose state cannot
/// be stated, a sketch, extrude or revolve that cannot be typed, a parameter
/// whose literal is a rounded display, and a dimension whose bare-number text
/// has no value add their reasons to `losses`. A part whose timeline is empty
/// states its sketches and its configurations in a scope whose bodies are
/// unproduced (§5.5); a part that states no scope has its equation-manager
/// lines go to `losses`. Interim: a body the geometry of such a part holds
/// outside the active configuration's bodies is one more unproduced body of
/// its scope, and a loss names it. With a timeline, a body outside the current
/// state whose configuration evaluation is unresolved is also unproduced,
/// with a loss. A feature node under a tree node that is
/// no timeline member states no design feature, and a loss names it, unless
/// it owns a sketch that no timeline member restates: it is then a member of
/// the sketches' `Group`. A reference-dimension parameter that no dimension
/// binds is a `Driven` parameter of its owner where that owner is a design
/// feature.
pub(crate) fn project(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    part: Part<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<Projection, CodecError> {
    let Part {
        read,
        histories,
        parameter_histories,
        configuration_samples,
        lanes,
        form_padding,
        witnessed,
        datums,
        configuration_datums,
        configuration_maps,
        sheet_allowances,
        mut bodies,
        persistent,
        body_modifiers,
        length,
        equations: managers,
        length_places,
        rollback,
        outside_profile,
        given_up_configurations,
        scan,
        marks,
        solves,
    } = part;
    for sketch in &read.sketches {
        if sketch.resolved_placement().is_none() {
            losses.push(SldprtLossCode::SketchPlacementUnread.note(format!(
                "sketch {} has no decoded placement frame",
                sketch.id
            )));
        }
    }
    let active = equations::active_slot(histories, ir.source.as_ref());
    let mut timeline = tree::timeline(histories)?;
    if !timeline.unplaced_folders.is_empty() {
        let folders = timeline
            .unplaced_folders
            .iter()
            .map(|(id, name)| {
                if name.is_empty() {
                    id.clone()
                } else {
                    format!("{name} ({id})")
                }
            })
            .collect::<Vec<_>>();
        losses.push(SldprtLossCode::DesignFolderDropped.note(format!(
            "{} feature folders hold no timeline member and are kept only in native history: {}",
            folders.len(),
            folders.join(", ")
        )));
    }
    timeline.grouped =
        sketch::owners_outside(&sketch::records::Records::of(read), &timeline.features);
    timeline
        .skipped
        .retain(|(_, feature)| !timeline.grouped.contains(feature));
    let mut skipped = NamedCount::default();
    for (_, feature) in &timeline.skipped {
        skipped.push(feature.as_str());
    }
    if !skipped.is_empty() {
        losses.push(SldprtLossCode::DesignFeatureOutsideTimeline.note(format!(
            "{} feature nodes under a feature-tree node that is no timeline member (an \
             annotations, body or equations folder, or another node with no design meaning) \
             state no design feature: {skipped}",
            skipped.count()
        )));
    }
    for feature in timeline
        .features
        .iter()
        .filter(|feature| sheet_metal::is_flat(feature))
    {
        losses.push(SldprtLossCode::DesignFlatPatternFixedUnread.note(format!(
            "feature {}: the flat-pattern fixed face is not resolved.",
            feature.id
        )));
    }
    for folder in &timeline.folders {
        if sheet_metal::folder_has_flat(&timeline, folder) {
            losses.push(SldprtLossCode::DesignFlatPatternFolderSplit.note(
                "A display folder spans the folded and flat timelines; its grouping is not stated.",
            ));
        }
    }
    let listed = !timeline.features.is_empty();
    let global_parameters = parameter_histories
        .iter()
        .flat_map(|history| &history.features)
        .any(|feature| {
            timeline.equation_records.contains(&feature.id) && !feature.parameters.is_empty()
        });
    let definition = root_definition();
    let mut configurations =
        configurations::configurations(histories, ir.source.as_ref(), &definition, losses)?;
    let mut suppression = configurations::suppression::Suppression::read(
        histories,
        lanes,
        &read.configurations,
        &read.flag_fields,
    );
    suppression.base(&configurations, &mut timeline.features);
    let sources = scan
        .filter(|_| listed && ctx.wants(Product::StoredStates))
        .map(|scan| states::between::Sources {
            scan,
            histories,
            lanes,
            marks,
            solves,
        });
    let joins = sources
        .as_ref()
        .map(|sources| states::between::joins(sources, &timeline.features));
    let base_flanges = crate::resolved_features::base_flanges::read(histories, lanes);
    let edge_flanges = crate::resolved_features::edge_flanges::read(histories, lanes);
    let conversions = crate::resolved_features::conversions::read(ctx, histories, lanes)?;
    if !listed
        && !global_parameters
        && read.sketches.is_empty()
        && read.spatial_sketches.is_empty()
        && configurations.records.is_empty()
    {
        losses.extend(equations::without_design(&managers, active));
        return Ok(Projection::default());
    }
    let tree = timeline.clone();
    let orders = || joins.iter().flat_map(states::between::Joins::orders);
    let mut folders_dropped = order::regeneration_order(&mut timeline, &[], orders());
    let mut entries = parameters::Entries::new(histories, parameter_histories, &timeline)?;
    losses.extend(entries.outside(&read.parameters));
    let mut decoded = parameters::Decoded::new(&read.parameters, lanes, configuration_maps);
    decoded.hold_companion_dimensions(histories, lanes);
    decoded.repeat_dimensions(histories);
    let mut readings = parameters::Readings::new(
        decoded,
        length,
        length_places,
        equations::stored_values(&managers, active, &timeline.features, |feature, name| {
            entries.owned(feature, name).cloned()
        }),
    );
    entries.shown = parameters::repeats::shown_records(histories, &edge_flanges);
    let templates = crate::resolved_features::template_dimensions::read(histories, lanes);
    readings.exact = sheet_metal::exact_lengths(histories, &templates, &timeline, &entries);
    entries.mark_configuration_only(
        configurations.active.as_ref(),
        configuration_samples,
        &readings.decoded,
        lanes,
    );
    entries.hold(&readings);
    let sheet_metal_rules = sheet_metal::rules(
        histories,
        &timeline,
        &entries,
        &definition,
        sheet_allowances,
        losses,
    );
    let part_version = scan.and_then(crate::container::part_version);
    let body_thicknesses =
        crate::resolved_features::template_dimensions::body_thicknesses(histories, lanes);
    let overridden = sheet_metal::overridden_templates(histories, &templates, &body_thicknesses);
    let restated = sheet_metal::restatements(histories, |record| {
        let Some(owner) = timeline.features_by_record.get(record) else {
            return Vec::new();
        };
        entries
            .names_of(owner)
            .into_iter()
            .map(|name| {
                let value = entries
                    .owned(owner, name)
                    .and_then(|parameter| entries.held(parameter))
                    .and_then(|held| held.1);
                (name.to_owned(), value)
            })
            .collect()
    });
    let mut datums_by_id = HashMap::new();
    for (id, own) in configuration_datums {
        datums_by_id.entry(id).or_insert(own);
    }
    let mut configured = Vec::new();
    for (configuration, lane) in
        configuration_lane_assignments(read.configurations.iter().map(Configuration::slot), lanes)
    {
        let id = &read.configurations[configuration].id;
        let Some(&own) = datums_by_id.get(id) else {
            continue;
        };
        let lane = &lanes[lane..=lane];
        configured.push((
            id.clone(),
            read::Read::new(
                histories,
                lane,
                own,
                datums,
                read::selections::Hops::read(
                    lane,
                    histories,
                    witnessed.exact_profiles,
                    scan,
                    persistent,
                    active,
                    &mut Vec::new(),
                ),
                read::objects::Objects::read(
                    ctx,
                    read.configuration_nodes
                        .get(id)
                        .map_or(&read.nodes[..], Vec::as_slice),
                    histories,
                    lane,
                    form_padding,
                    witnessed,
                    part_version,
                )?,
                ir.tolerances.angular.get(),
            ),
        ));
    }
    let mut objects = read::objects::Objects::read(
        ctx,
        &read.nodes,
        histories,
        lanes,
        form_padding,
        witnessed,
        part_version,
    )?;
    let current = configurations.active.as_ref();
    if let Some((_, read)) = configured.iter_mut().find(|(id, _)| current == Some(id)) {
        read.objects.inherit(&objects);
        objects.restate(&read.objects);
    }
    for (_, read) in &mut configured {
        read.objects.inherit(&objects);
    }
    if let [(id, _)] = &configured[..] {
        if configurations
            .active
            .as_ref()
            .is_some_and(|active| active != id)
        {
            losses.push(
                SldprtLossCode::DesignConfigurationDefinitionUnstated.note(format!(
                    "The features state what the lane of {} states, since no lane of the active \
                     configuration is read.",
                    id.as_str()
                )),
            );
        }
        configured.clear();
    }
    let operands = read::Read::new(
        histories,
        lanes,
        datums,
        datums,
        read::selections::Hops::read(
            lanes,
            histories,
            witnessed.exact_profiles,
            scan,
            persistent,
            active,
            losses,
        ),
        objects,
        ir.tolerances.angular.get(),
    );
    let stored = last_built::Bodies {
        histories,
        lanes,
        current: &bodies,
        modifiers: body_modifiers,
    };
    let built = match position(&timeline, rollback.clone(), stored) {
        Ok((built, None)) => Some(built),
        Ok((_, Some(_))) | Err(_) => None,
    };
    let scope = typed::Scope {
        ctx,
        built,
        definition: &definition,
        outside_profile,
        geometry: &ir.geometry,
        linear: ir.tolerances.linear.get(),
        configured: &configured,
        active: configurations.active.as_ref(),
        sheet: sheet_metal::Inputs {
            base_flanges: &base_flanges,
            edge_flanges: &edge_flanges,
            rules: &sheet_metal_rules,
            conversions: &conversions,
            overridden: &overridden,
            restated: &restated,
        },
    };
    let state = |timeline: &mut tree::Timeline| {
        let tessellations = &ir.model.tessellations;
        typed::project(
            tessellations,
            read,
            &operands,
            timeline,
            &entries,
            &scope,
            persistent,
        )
    };
    let mut typed = state(&mut timeline)?;
    let mut ordered = tree;
    let dropped = order::regeneration_order(&mut ordered, &typed.named, orders());
    let placed = timeline.features.iter().map(|feature| &feature.id);
    if !placed.eq(ordered.features.iter().map(|feature| &feature.id)) {
        timeline = ordered;
        folders_dropped = dropped;
        typed = state(&mut timeline)?;
    }
    let removed = timeline
        .features
        .iter()
        .enumerate()
        .filter(|(_, feature)| typed.sketches.block_instances.contains_key(&feature.id))
        .map(|(index, _)| index)
        .collect::<Vec<_>>();
    let mut folders = Vec::new();
    for mut folder in std::mem::take(&mut timeline.folders) {
        let kept = timeline
            .features
            .iter()
            .enumerate()
            .filter(|(index, _)| {
                u32::try_from(*index)
                    .is_ok_and(|index| index >= folder.first && index <= folder.last)
                    && !removed.contains(index)
            })
            .map(|(index, _)| index - removed.iter().filter(|removed| **removed < index).count())
            .collect::<Vec<_>>();
        let (Some(first), Some(last)) = (kept.first(), kept.last()) else {
            continue;
        };
        let (Ok(first), Ok(last)) = (u32::try_from(*first), u32::try_from(*last)) else {
            continue;
        };
        folder.first = first;
        folder.last = last;
        folders.push(folder);
    }
    timeline.folders = folders;
    let instances = &typed.sketches.block_instances;
    let restated = |feature: &FeatureId| instances.contains_key(feature);
    leave_timeline(
        restated,
        &mut timeline.features,
        &mut typed.configured,
        &mut typed.active,
        &mut typed.inferred,
    );
    losses.extend(entries.release(restated));
    let joins = sources
        .as_ref()
        .map(|sources| states::between::joins(sources, &timeline.features));
    losses.extend(folders_dropped);
    losses.extend(typed.loss);
    let state_construction = typed.state_construction;
    losses.extend(typed.dimension_circles);
    let sketch_notes = typed.sketch_notes;
    losses.extend(typed.operations);
    losses.extend(
        read.nodes
            .iter()
            .filter_map(|node| typed.sketches.instance_loss(node)),
    );
    let mut sketches = typed.sketches;
    let names = typed.names;
    let mut inferred = typed.inferred;
    let mut group = group(std::mem::take(&mut sketches.outside));
    if let Some((_, members)) = &mut group {
        suppression.base(&configurations, members);
    }
    if !listed && !global_parameters && group.is_none() && configurations.records.is_empty() {
        losses.extend(equations::without_design(&managers, active));
        return Ok(Projection::default());
    }
    readings.bound = typed.bound;
    readings.conic_ratio = typed.conic_ratio;
    for length in edge_flange::bend_lengths(&edge_flanges, &timeline, &entries) {
        readings
            .bound
            .entry(length)
            .or_insert(ValueKind::Quantity(Quantity::LENGTH));
    }
    readings.measured = typed.measured;
    readings.driven = typed.references;
    let linking = equations::Linking {
        managers: &managers,
        scope: &definition,
        active,
        features: &timeline.features,
        length_unit: length,
        tolerances: &ir.tolerances,
    };
    let (mut parameters, mut notes, mut bare) = entries.parameters(&definition, &readings);
    let entered = parameters.len();
    parameters.extend(std::mem::take(&mut sketches.driven));
    readings.confirmed = equations::results(&parameters, &readings.manager, &linking);
    if !readings.confirmed.is_empty() {
        let driven = parameters.split_off(entered);
        (parameters, notes, bare) = entries.parameters(&definition, &readings);
        parameters.extend(driven);
    }
    losses.extend(notes);
    losses.extend(equations::bare_references(
        &mut parameters,
        &bare,
        &timeline.features,
        length,
        &ir.tolerances,
    ));
    losses.extend(equations::link(&mut parameters, &linking));
    let flanges = edge_flange::project(
        &mut timeline.features,
        &edge_flange::Brep {
            surfaces: &ir.geometry.surfaces,
            faces: &ir.geometry.faces,
            loops: &ir.geometry.loops,
            coedges: &ir.geometry.coedges,
            edges: &ir.geometry.edges,
            vertices: &ir.geometry.vertices,
            points: &ir.geometry.points,
        },
        &edge_flange::Inputs {
            edge_flanges: &edge_flanges,
            rules: &sheet_metal_rules,
            templates: &templates,
            parameters: &parameters,
            histories,
            entries: &entries,
            entities: &sketches.entities,
            stated: read,
        },
    );
    losses.extend(edge_flange::note(&flanges.unprojected));
    losses.extend(edge_flange::child_list_note(
        &edge_flanges,
        &timeline.features,
    ));
    losses.extend(flanges.notes);

    let design_features = timeline
        .features
        .iter()
        .chain(group.iter().flat_map(|(_, members)| members))
        .map(|feature| &feature.id)
        .collect::<HashSet<_>>();
    losses.extend(parameters::references_unbound(
        &read.parameters,
        &mut parameters,
        &design_features,
        &definition,
    ));
    let parameter_losses = configurations::values::project(
        &mut configurations,
        &read.values,
        configuration_samples,
        &mut parameters,
        length,
    );
    losses.extend(parameter_losses);
    losses.extend(entries.uncached_equations(&parameters, &readings, &read.values));
    losses.extend(configurations::definitions::project(
        &mut configurations,
        &mut timeline.features,
        &typed.configured,
        &typed.active,
        &operands.objects,
        read,
        &parameters,
    ));
    suppression.project(&mut configurations, &timeline.features);
    if let Some((_, members)) = &group {
        suppression.project(&mut configurations, members);
    }
    losses.extend(suppression.notes());
    let (mut containers, current, unproduced, table, states, between) = if listed {
        let id = container_id(cadmpeg_ir::identity_key!("timeline"));
        let members = sheet_metal::folded_members(&timeline);
        let (mut rollback, mut at) = match position(
            &timeline,
            rollback,
            last_built::Bodies {
                histories,
                lanes,
                current: &bodies,
                modifiers: body_modifiers,
            },
        ) {
            Ok((built, None)) => {
                let (rollback, at) =
                    built_through(&id, &members, sheet_metal::folded_count(&timeline, built));
                (Some(rollback), at)
            }
            Ok((_, Some(unread))) | Err(unread) => {
                losses.push(SldprtLossCode::HistoryRollbackUnread.note(format!(
                    "The rollback position of the feature tree is not read ({unread}); the \
                     timeline's rollback is not stated."
                )));
                (None, Position::After(Member::Container(id.clone())))
            }
        };
        if let Position::After(Member::Feature(feature)) = &at {
            if joins.as_ref().is_some_and(|joined| joined.earlier(feature)) {
                rollback = None;
                at = Position::After(Member::Container(id.clone()));
            }
        }
        let stale = configurations
            .records
            .iter()
            .find(|configuration| Some(&configuration.id) == configurations.active.as_ref())
            .and_then(|configuration| configuration.native_ref.as_ref())
            .and_then(|id| of_record(&read.configurations, id.as_str()))
            .is_some_and(|native| native.needs_update(ir.source.as_ref()));
        let current = (!bodies.is_empty())
            .then(|| current_state(at.clone(), bodies.clone(), stale))
            .into_iter()
            .collect();
        let table = names.entries(&ir.geometry, &bodies, |_| true);
        let (states, between) = if ctx.wants(Product::StoredStates) {
            let mut resolver = CadIr::empty();
            resolver.design.features.clone_from(&timeline.features);
            resolver
                .design
                .configurations
                .clone_from(&configurations.records);
            resolver.design.parameters.clone_from(&parameters);
            let scope = states::Scope {
                resolver: &resolver,
                definition: &definition,
                timeline: &id,
                features: &timeline.features,
                configurations: &configurations.records,
                active: configurations.active.as_ref(),
                stored: &read.configurations,
                current: &bodies,
                given_up: given_up_configurations,
            };
            let mut states = states::configuration_states(ctx, ir, &scope, &names, losses)?;
            let caps = states::between::Caps {
                sketches: &sketches.records,
                entities: &sketches.entities,
                generators: names.generators(),
                producers: timeline
                    .features
                    .iter()
                    .filter_map(|feature| {
                        let native = feature.native_ref.as_ref()?.as_str();
                        let record = histories
                            .iter()
                            .flat_map(|history| &history.features)
                            .find(|record| record.id == native)?;
                        Some((feature.id.clone(), record.source_value()?))
                    })
                    .collect(),
            };
            let mut between = match (&sources, joins) {
                (Some(sources), Some(joins)) => states::between::states(
                    ctx,
                    ir,
                    &scope,
                    states::between::Latest {
                        joins,
                        at: &at,
                        names: &table,
                        evaluations: &mut states.evaluations,
                        caps: Some(&caps),
                        corner_breaks: &typed.corner_breaks.operations,
                    },
                    &names,
                    sources,
                    losses,
                )?,
                _ => states::between::Between::default(),
            };
            losses.extend(states::modifiers_unstated(
                &names,
                body_modifiers,
                (&ir.geometry, &bodies, &table),
                &states.evaluations,
            ));
            for resolved in between.resolved.drain(..) {
                let feature = timeline
                    .features
                    .iter_mut()
                    .find(|feature| feature.id == resolved.feature);
                if let Some(feature) = feature {
                    feature.definition.operation = resolved.operation;
                }
            }
            for regions in between.regions.drain(..) {
                let feature = timeline
                    .features
                    .iter_mut()
                    .find(|feature| feature.id == regions.feature);
                if let Some(cadmpeg_ir::design::feature::FeatureOperation::Extrude(extrude)) =
                    feature.map(|feature| &mut feature.definition.operation)
                {
                    extrude.profile = regions.picks;
                }
            }
            let makers = {
                let order = timeline
                    .features
                    .iter()
                    .enumerate()
                    .map(|(at, feature)| (&feature.id, at))
                    .collect::<HashMap<_, _>>();
                names
                    .makers(&ir.geometry.faces)
                    .into_iter()
                    .filter_map(|(face, maker)| Some((face, *order.get(maker)?)))
                    .collect::<HashMap<_, _>>()
            };
            losses.extend(states::between::apply_plane_starts(
                &mut timeline.features,
                &between.hole_start_carriers,
                &states::between::current_faces(names.identities(), &makers, &ir.geometry),
                &sketches.records,
                &sketches.entities,
            ));
            if !stale {
                states::between::apply_radius_laws(
                    &mut timeline.features,
                    &makers,
                    &ir.geometry,
                    &mut between.annotations,
                )?;
            }
            losses.extend(states::between::blend_edge_geometry_losses(
                &timeline.features,
                &between.blend_unavailable,
            ));
            let mut unread = typed.unread.clone();
            let settled = states::booleans::settle(
                &mut timeline.features,
                &states::booleans::Settled {
                    evaluations: states
                        .evaluations
                        .iter()
                        .chain(&between.evaluations)
                        .collect(),
                    configuration: configurations.active.as_ref(),
                    current: (&at, &bodies),
                },
                &mut unread,
                |feature| {
                    let native = feature
                        .native_ref
                        .as_ref()
                        .map(cadmpeg_ir::ids::Identity::as_str);
                    histories
                        .iter()
                        .flat_map(|history| &history.features)
                        .find(|record| Some(record.id.as_str()) == native)
                        .is_some_and(ops::adds_material)
                },
            );
            if !settled.is_empty() {
                let noted = ops::operand_note(&typed.unread);
                losses.retain(|loss| Some(loss) != noted.as_ref());
                losses.extend(ops::operand_note(&unread));
                inferred.extend(
                    settled
                        .into_iter()
                        .map(|feature| (feature, ops::BOOLEAN_FIELD)),
                );
            }
            (states, between)
        } else {
            (
                states::States {
                    retired: states::retired_records(
                        ctx,
                        ir,
                        &read.configurations,
                        histories,
                        &bodies,
                    )?,
                    ..Default::default()
                },
                states::between::Between::default(),
            )
        };
        let container = Container::Ordered {
            name: None,
            id,
            kind: OrderedKind::Timeline,
            members,
            folders: sheet_metal::folded_folders(&timeline),
            rollback,
            placement: None,
        };
        let unproduced = configurations::unassigned_bodies(
            &ir.geometry.bodies,
            &bodies,
            &states.retired,
            losses,
        );
        (vec![container], current, unproduced, table, states, between)
    } else {
        if let Some(note) = configurations::unplaced(&ir.geometry.bodies, &bodies) {
            losses.push(note);
            bodies = ir
                .geometry
                .bodies
                .iter()
                .map(|body| body.id.clone())
                .collect();
        }
        for configuration in &configurations.records {
            if Some(&configuration.id) != configurations.active.as_ref() {
                losses.push(SldprtLossCode::ConfigStateUnstated.note(format!(
                    "configuration {}: the part has no ordered design timeline to place its state.",
                    configuration.id
                )));
            }
        }
        (
            Vec::new(),
            Vec::new(),
            bodies.iter().cloned().collect(),
            BTreeMap::new(),
            states::States::default(),
            states::between::Between::default(),
        )
    };
    losses.extend(typed::extrude_profiles_differ(
        &typed.extrude_profiles_differ,
        &timeline.features,
    ));
    if let Some(flat) = sheet_metal::flat_timeline(&timeline) {
        containers.push(flat);
    }
    let flat_sketches = sheet_metal::flat_sketches(histories, &timeline.features_by_record);
    let mut features = timeline.features;
    if let Some((group, members)) = group {
        containers.push(group);
        features.extend(members);
    }
    for restated in &mut sketches.spatial {
        sheet_metal::mark_flat_sketches(
            &flat_sketches,
            &mut [],
            &mut [],
            std::slice::from_mut(&mut restated.sketch),
        );
    }
    sheet_metal::mark_flat_sketches(
        &flat_sketches,
        &mut features,
        &mut sketches.records,
        &mut [],
    );
    let stated_instances = sketches
        .entities
        .iter()
        .filter(|entity| matches!(&entity.definition, cadmpeg_ir::design::ops::sketch::EntityDefinition::Defined { form, .. } if matches!(form.as_ref(), cadmpeg_ir::design::ops::sketch::EntityForm::BlockInstance(_))))
        .filter_map(|entity| entity.native_ref.as_ref().map(cadmpeg_ir::ids::Identity::as_str))
        .collect();
    let insertions = sketches
        .entities
        .iter()
        .flat_map(|entity| &entity.roles)
        .filter(|role| {
            matches!(
                role.role,
                cadmpeg_ir::design::ops::sketch::DefiningRole::Insertion
            )
        })
        .map(|role| &role.of)
        .collect::<HashSet<_>>();
    let complete_instances = sketches.entities.iter().filter(|entity| {
        insertions.contains(&entity.id)
            && matches!(&entity.definition, cadmpeg_ir::design::ops::sketch::EntityDefinition::Defined { form, .. }
                if matches!(form.as_ref(), cadmpeg_ir::design::ops::sketch::EntityForm::BlockInstance(block) if block.angle.is_some() && block.scale.is_some()))
    }).filter_map(|entity| entity.native_ref.as_ref().map(cadmpeg_ir::ids::Identity::as_str)).collect();
    imported::project(&mut features, histories, losses);
    mirrored::project(&mut features, histories, losses);
    let mut corners_unproven = typed.corner_breaks.missing;
    for feature in typed.corner_breaks.operations.into_keys() {
        let reason = between
            .corners_unproven
            .get(&feature)
            .copied()
            .unwrap_or("the states of its active configuration are not read");
        corners_unproven.insert(feature, reason);
    }
    sheet_native::project(&mut features, histories, &corners_unproven, losses);
    native_values::project(
        &mut features,
        &parameters,
        histories,
        parameter_histories,
        &entries,
        &native_values::Stated {
            instances: stated_instances,
            complete_instances,
            rules: &sheet_metal_rules,
        },
        losses,
    );
    let roots = containers
        .iter()
        .map(|container| container.id().clone())
        .collect::<Vec<_>>();
    let spatial = sketches
        .spatial
        .iter()
        .map(|restated| 1 + restated.entities.len() + restated.constraints.len())
        .sum::<usize>();
    let added = 2
        + containers.len()
        + features.len()
        + sketches.records.len()
        + sketches.entities.len()
        + sketches.constraints.len()
        + spatial
        + parameters.len()
        + sheet_metal_rules.len()
        + configurations.records.len()
        + table.len()
        + states.evaluations.len()
        + states.records
        + between.evaluations.len()
        + between.records;
    let mut design = Design::default();
    let root = root(definition.clone(), length, bodies);
    design.scopes.push(DesignScope {
        definition,
        roots,
        active_configuration: configurations.active,
        active_arrangements: BTreeSet::new(),
        occurrences: BTreeMap::new(),
        current,
        unproduced,
        unstated: None,
    });
    design.containers.extend(containers);
    design.features.extend(features);
    design.sketches.extend(sketches.records);
    design.sketch_entities.extend(sketches.entities);
    design.sketch_constraints.extend(sketches.constraints);
    for restated in sketches.spatial {
        design.spatial_sketches.push(restated.sketch);
        design.spatial_sketch_entities.extend(restated.entities);
        design
            .spatial_sketch_constraints
            .extend(restated.constraints);
    }
    design.sheet_metal_rules.extend(sheet_metal_rules);
    design.parameters.extend(parameters);
    design.configurations.extend(configurations.records);
    design.evaluations.extend(states.evaluations);
    design.evaluations.extend(between.evaluations);
    design.names = NameTable::from(table);
    let selector_zero_sketches = design
        .sketch_entities
        .iter()
        .filter(|entity| sketches.helpers.selector_zero.contains(&entity.id))
        .map(|entity| (entity.id.clone(), entity.sketch.clone()))
        .collect::<HashMap<SketchEntityId, SketchId>>();
    let left_out = sketch::leave_out(&mut design, &sketches.helpers);
    let lost_sketches = left_out
        .records
        .iter()
        .filter_map(|id| selector_zero_sketches.get(id).cloned())
        .collect::<HashSet<_>>();
    let named_holes =
        sketch::name_hole_positions(&mut design, &sketches.helper_points, &lost_sketches);
    if !named_holes.unread.is_empty() {
        losses.push(SldprtLossCode::DesignOperandUnread.note(format!(
            "operands of features that the decoder does not read: the positions of a hole \
             whose position sketch holds no point but helper points: {}",
            typed::listed(named_holes.unread.iter().map(|id| id.as_str().to_owned())),
        )));
    }
    for feature in &named_holes.assumed {
        losses.push(sketch::selector_zero_position_note(feature));
    }
    if let Some(note) = sketch_helper_left_out_note(&left_out) {
        losses.push(note);
    }
    if let Some(note) = sketch_helper_point_stated_note(&left_out.stated) {
        losses.push(note);
    }
    if let Some(note) = sketch_helper_curve_stated_note(&read.sketch_entities, |id| {
        design.sketch_entities.iter().any(|entity| entity.id == *id)
    }) {
        losses.push(note);
    }
    let gone = left_out
        .records
        .iter()
        .map(SketchEntityId::as_str)
        .chain(left_out.relations.iter().map(SketchConstraintId::as_str))
        .chain(
            sketches
                .repeated
                .iter()
                .flat_map(|repeat| [repeat.dropped.as_str()]),
        )
        .chain(
            sketches
                .repeated
                .iter()
                .flat_map(|repeat| repeat.tied.iter().map(SketchConstraintId::as_str)),
        )
        .chain(
            sketches
                .built_lines
                .iter()
                .flat_map(|built| [built.dropped.as_str()]),
        )
        .chain(
            sketches
                .built_lines
                .iter()
                .flat_map(|built| built.moved.iter().map(SketchConstraintId::as_str)),
        )
        .collect::<HashSet<_>>();
    losses.retain(|note| !(note_names_entity(note) && typed::names_any(&note.message, &gone)));
    losses.extend(typed::state_construction(
        &state_construction
            .into_iter()
            .filter(|entity| !gone.contains(entity.as_str()))
            .collect::<Vec<_>>(),
    ));
    losses.extend(sketch_notes.finish(&gone));
    let mut annotations = AnnotationBuilder::resume(between.annotations);
    for (feature, path) in &inferred {
        annotations.field_exactness(feature, *path, Exactness::Inferred)?;
    }
    Ok(Projection {
        added,
        design,
        root: Some(root),
        external: typed.external,
        retired: states.retired,
        shared_point_relations: sketches.single_point,
        annotations: annotations.build(),
    })
}

/// Drop the features that `gone` names from the timeline's `features` and from each list built
/// from them before they left it: the features each configuration's lane states, those the active
/// configuration's lane states, and the fields read as inferred. Each lane list stays aligned with
/// `features` by position, which `configurations::definitions::project` indexes by.
fn leave_timeline(
    gone: impl Fn(&FeatureId) -> bool,
    features: &mut Vec<Feature>,
    configured: &mut [configurations::definitions::Stated],
    active: &mut Vec<Feature>,
    inferred: &mut Vec<(FeatureId, &'static str)>,
) {
    let stays = |feature: &Feature| !gone(&feature.id);
    features.retain(stays);
    for lane in configured {
        lane.features.retain(stays);
    }
    active.retain(stays);
    inferred.retain(|(feature, _)| !gone(feature));
}

/// The unordered `Group` whose members are `features`, the owners of the
/// sketches outside the timeline, with those features; none where there are
/// none.
fn group(features: Vec<Feature>) -> Option<(Container, Vec<Feature>)> {
    if features.is_empty() {
        return None;
    }
    let container = Container::Unordered {
        name: None,
        id: container_id(cadmpeg_ir::identity_key!("sketches")),
        kind: UnorderedKind::Group,
        members: features
            .iter()
            .map(|feature| Member::Feature(feature.id.clone()))
            .collect(),
    };
    Some((container, features))
}

/// The current root projection and its unresolved body ownership losses.
#[derive(Default)]
pub(crate) struct CurrentModel {
    pub(crate) retired: BTreeMap<String, ConfigurationId>,
    pub(crate) losses: Vec<LossNote>,
}

/// States the part root and identifies its inactive geometry without replay.
/// A part states its root where its history holds a feature or it holds a
/// sketch, as [`project`] does.
pub(crate) fn state_current_model(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    read: &DesignRead,
    native: &crate::native::SldprtNative,
    scan: &ContainerScan<'_>,
    has_sketch: bool,
    mut bodies: Vec<BodyId>,
) -> Result<CurrentModel, CodecError> {
    let length = length_unit(scan);
    let histories = &native.feature_histories;
    let listed = tree::has_members(histories);
    let mut timeline = tree::Timeline::default();
    for history in histories {
        let roles = crate::history::classify::HistoryRoles::new(&history.features);
        for feature in &history.features {
            if roles.role(feature) == Some(crate::classification::TreeNodeRole::Equations) {
                timeline.equation_records.insert(feature.id.clone());
            }
        }
    }
    let retired = if listed {
        let Ok(retired) = ctx.run_part(|| {
            states::retired_records(ctx, ir, &read.configurations, histories, &bodies)
        })?
        else {
            return Ok(CurrentModel::default());
        };
        retired
    } else if !has_sketch
        && configurations::native_with_active(histories, ir.source.as_ref()).is_none()
        && !histories.iter().flat_map(|h| &h.features).any(|feature| {
            timeline.equation_records.contains(&feature.id) && !feature.parameters.is_empty()
        })
    {
        return Ok(CurrentModel::default());
    } else {
        BTreeMap::new()
    };
    let mut losses = Vec::new();
    let unassigned =
        configurations::unassigned_bodies(&ir.geometry.bodies, &bodies, &retired, &mut losses);
    bodies.extend(unassigned);
    if ctx.depth() == DecodeDepth::Design {
        let definition = root_definition();
        let mut configurations = configurations::configurations(
            histories,
            ir.source.as_ref(),
            &definition,
            &mut losses,
        )?;
        configurations
            .records
            .retain(|record| Some(&record.id) == configurations.active.as_ref());
        let mut parameters = Vec::new();
        if !timeline.equation_records.is_empty() {
            let entries = parameters::Entries::new(histories, histories, &timeline)?;
            let readings = parameters::Readings::new(
                parameters::Decoded::new(
                    &read.parameters,
                    &native.feature_input_lanes,
                    &ConfigurationMaps::new(),
                ),
                length,
                length_places(scan),
                std::collections::HashMap::new(),
            );
            let (globals, notes, bare) = entries.parameters(&definition, &readings);
            parameters = globals;
            losses.extend(notes);
            losses.extend(equations::bare_references(
                &mut parameters,
                &bare,
                &[],
                length,
                &ir.tolerances,
            ));
        }
        // A manager can be the only source of a named global.
        // discarded-value: link also diagnoses missing feature dimensions, which this demand leaves out.
        let _ = equations::link(
            &mut parameters,
            &equations::Linking {
                managers: &equations::managers(scan),
                scope: &definition,
                active: equations::active_slot(histories, ir.source.as_ref()),
                features: &[],
                length_unit: length,
                tolerances: &ir.tolerances,
            },
        );
        if !parameters.is_empty() || !configurations.records.is_empty() {
            ctx.charge_entities(
                cadmpeg_core::decode::u64_from_index(
                    1 + configurations.records.len() + parameters.len(),
                ),
                "state SolidWorks active design",
            )?;
            ir.design.parameters = parameters;
            ir.design.configurations = configurations.records;
            ir.design.scopes.push(DesignScope {
                definition,
                roots: Vec::new(),
                active_configuration: configurations.active,
                active_arrangements: BTreeSet::new(),
                occurrences: BTreeMap::new(),
                current: Vec::new(),
                unproduced: bodies.iter().cloned().collect(),
                unstated: None,
            });
        }
    }
    ctx.charge_entities(1, "root product definition")?;
    ir.model
        .product_definitions
        .push(root(root_definition(), length, bodies));
    Ok(CurrentModel { retired, losses })
}

/// The root definition `definition`: a part in `length` units that holds
/// `bodies`.
fn root(
    definition: ProductDefinitionId,
    length: Option<UnitSymbol>,
    bodies: Vec<BodyId>,
) -> ProductDefinition {
    let mut root = ProductDefinition::root(definition, ExternalDocument::default());
    root.kind = Some(ProductDefinitionKind::Part);
    root.units = length.map(|length| UnitSystem {
        length,
        angle: None,
        mass: None,
        time: None,
    });
    root.bodies = bodies;
    root
}

/// The number of leading timeline features built: what the marks state or,
/// where they leave the position unread and name no later feature, all of them
/// where a current body states that the last one is built.
fn position(
    timeline: &tree::Timeline,
    reading: Reading,
    bodies: last_built::Bodies<'_>,
) -> Result<(usize, Option<Unread>), Unread> {
    let later = reading.names_a_later_feature();
    match stated(&timeline.features, reading) {
        Ok((_, Some(_))) | Err(_)
            if !later && last_built::builds_the_last_feature(timeline, bodies) =>
        {
            Ok((timeline.features.len(), None))
        }
        stated => stated,
    }
}

/// The number of leading timeline features the stored marks state built:
/// through the feature at the current mark where a later feature is unbuilt
/// and unsuppressed, else all of them. A feature between the feature at the
/// current mark and the first such feature that holds no mark record leaves
/// the position unread: the count is then a lower bound, returned with that
/// reason, and the timeline states no rollback.
fn stated(features: &[Feature], reading: Reading) -> Result<(usize, Option<Unread>), Unread> {
    let (holder, later, recorded) = match reading {
        Reading::End { last, recorded } => (last, Vec::new(), recorded),
        Reading::RolledBack {
            after,
            later,
            recorded,
        } => (after, later, recorded),
        Reading::Unread(unread) => return Err(unread),
    };
    let index = |name: String| {
        let found = {
            let mut named = features
                .iter()
                .enumerate()
                .filter(|(_, feature)| feature.name.as_deref() == Some(name.as_str()));
            match (named.next(), named.next()) {
                (Some((index, _)), None) => Some(index),
                _ => None,
            }
        };
        found.ok_or(Unread::FeatureUnresolved { name })
    };
    let at = index(holder)?;
    let mut bar = features.len();
    for name in later {
        let position = index(name.clone())?;
        if position <= at {
            return Err(Unread::FeatureOutOfOrder { name });
        }
        if !matches!(
            features[position].suppressed,
            Some(Dimension::Literal(true))
        ) {
            bar = bar.min(position);
        }
    }
    let built = if bar < features.len() {
        at + 1
    } else {
        features.len()
    };
    let unrecorded = features[at + 1..bar]
        .iter()
        .find(|feature| {
            feature
                .name
                .as_ref()
                .is_none_or(|name| !recorded.contains(name))
        })
        .map(|feature| Unread::UnrecordedFeature {
            name: feature
                .name
                .clone()
                .unwrap_or_else(|| feature.id.to_string()),
        });
    Ok((built, unrecorded))
}

/// The rollback of a timeline `id` whose first `built` members are built, and
/// the position of its current state.
fn built_through(id: &ContainerId, members: &[Member], built: usize) -> (Rollback, Position) {
    let at = built
        .checked_sub(1)
        .and_then(|last| members.get(last))
        .cloned()
        .map_or_else(|| Position::Start(id.clone()), Position::After);
    let rollback = members
        .get(built)
        .cloned()
        .map_or(Rollback::End, Rollback::Before);
    (rollback, at)
}

/// The root definition: the part file itself, which no occurrence places.
fn root_definition() -> ProductDefinitionId {
    ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("sldprt", "model", "product-definition"),
        cadmpeg_ir::identity_key!("root"),
    )
}

fn container_id(key: impl Into<cadmpeg_ir::ids::IdentityKey>) -> ContainerId {
    ContainerId::from(cadmpeg_ir::ids::Identity::compose(
        &cadmpeg_ir::identity_namespace!("sldprt", "model", "container"),
        key,
    ))
}

fn current_state(at: Position, bodies: Vec<BodyId>, stale: bool) -> CurrentState {
    CurrentState {
        at,
        bodies,
        poses: BTreeMap::new(),
        status: if stale {
            EvaluationStatus::Stale
        } else {
            EvaluationStatus::Current
        },
        native_ref: None,
    }
}

/// Whether `note` is one an earlier stage charges for one sketch entity by
/// name, which goes with the entity when the entity leaves the design.
fn note_names_entity(note: &LossNote) -> bool {
    [
        SldprtLossCode::SketchHandleUnresolved,
        SldprtLossCode::SketchLineDegenerate,
    ]
    .iter()
    .any(|code| note.code == code.kind())
}
