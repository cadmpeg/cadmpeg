// SPDX-License-Identifier: Apache-2.0
//! Configuration-lane enrichment and design-state projection.

#[cfg(test)]
mod admission_tests;

#[cfg(test)]
mod lane_tests;

#[cfg(test)]
mod profile_body_tests;

#[cfg(test)]
mod solid_tests;

use crate::design_read::configurations::Configuration;
use crate::design_read::nodes::{self as design_nodes, Node, Plane, PlaneReference, Role};
use crate::design_read::parameters::{Parameter, ParameterValue};
use crate::design_read::{ConfigurationValues, DesignRead};
use crate::records::FeatureHistory;
use cadmpeg_ir::features::datums::DatumPlaneReference;
use cadmpeg_ir::features::extents::LinearTermination;
use cadmpeg_ir::features::parameters::ConfigurationEvaluation;
use cadmpeg_ir::features::selections::FaceSelection;
use cadmpeg_ir::features::{
    ConfigurationId, FeatureDefinition, FeatureId, FeatureOperation, ParameterId,
};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::{Angle, Length};
use std::collections::{BTreeMap, HashMap, HashSet};

use crate::history::bind::bind_unique_sketch_feature;
use crate::history::literals::valid_plane_frame;
use crate::history::parameters::eval::exact_integer_f64;
use crate::history::parameters::{apply_evaluated_parameters, project_parameters};
use crate::history::project::project_features;
use crate::resolved_features::datums::Datums;

const EPS_CONFIGURATION_ALIGN_CONFIGURATION_PARAMETER_KINDS_E9: f64 = 1.0e-9;

type ConfigurationDefinitions<'features> =
    HashMap<&'features FeatureId, &'features FeatureDefinition>;

fn configuration_definitions(
    features: &[cadmpeg_ir::features::Feature],
) -> ConfigurationDefinitions<'_> {
    features
        .iter()
        .map(|feature| (&feature.id, feature.evaluation.definition()))
        .collect()
}

fn apply_configuration_state(
    feature: &mut cadmpeg_ir::features::Feature,
    state: &cadmpeg_ir::features::parameters::ConfigurationFeatureState,
) {
    let state = state.clone();
    let (outputs, suppressed) = match state.evaluation {
        ConfigurationEvaluation::Suppressed {} => (
            cadmpeg_ir::features::selections::DistinctMembers::default(),
            true,
        ),
        ConfigurationEvaluation::Active { outputs } => (outputs, false),
    };
    feature.suppressed = Some(suppressed);
    feature.dependencies = state.dependencies;
    feature.evaluation =
        cadmpeg_ir::features::evaluation::FeatureEvaluation::new(state.definition, outputs);
}

fn copy_configuration_features(
    features: &[cadmpeg_ir::features::Feature],
) -> Vec<cadmpeg_ir::features::Feature> {
    let mut copied = Vec::new();
    for feature in features {
        copied.push(feature.clone());
    }
    copied
}

pub(crate) fn copy_configuration_state_features(
    features: &[cadmpeg_ir::features::Feature],
    states: &BTreeMap<FeatureId, cadmpeg_ir::features::parameters::ConfigurationFeatureState>,
) -> Vec<cadmpeg_ir::features::Feature> {
    let mut copied = Vec::new();
    for feature in features {
        let Some(state) = states.get(&feature.id) else {
            continue;
        };
        let mut feature = feature.clone();
        apply_configuration_state(&mut feature, state);
        copied.push(feature);
    }
    copied
}

fn configuration_feature_state(
    feature: cadmpeg_ir::features::Feature,
) -> (
    FeatureId,
    cadmpeg_ir::features::parameters::ConfigurationFeatureState,
) {
    let (definition, outputs) = feature.evaluation.into_parts();
    let evaluation = if feature.suppressed.unwrap_or(false) {
        ConfigurationEvaluation::Suppressed {}
    } else {
        ConfigurationEvaluation::Active { outputs }
    };
    (
        feature.id,
        cadmpeg_ir::features::parameters::ConfigurationFeatureState {
            evaluation,
            dependencies: feature.dependencies,
            definition,
        },
    )
}

/// Which side of the codec drives the history-enrichment prefix.
///
/// The read (decode) path and the write-side reprojections run the same ordered
/// choreography of native-lane enrichments, with one direction-specific step:
/// the read path applies hole-construction enrichment, and the write and
/// configuration-reprojection paths omit it. Any other divergence between the
/// directions lives in the callers, around the shared calls below, not inside
/// this prefix.
#[derive(Clone, Copy)]
pub(crate) enum HistoryEnrichment {
    /// Decode path: includes `enrich_history_hole_constructions`.
    Read,
    /// Write path and configuration reprojection: omits hole constructions.
    Write,
}

/// Semantic-projection mode of `resolved_features::parameters::enrich_history_parameters`
/// (the historical `true` argument): projects parameters together with their
/// downstream semantic feature inputs.
pub(crate) fn enrich_history_parameters_semantic(
    histories: &mut [FeatureHistory],
    lanes: &[crate::records::FeatureInputLane],
) {
    crate::resolved_features::parameters::enrich_history_parameters(histories, lanes, true);
}

/// Parameter-only mode of `resolved_features::parameters::enrich_history_parameters` (the
/// historical `false` argument): projects parameter values without the semantic
/// feature-input projection.
pub(crate) fn enrich_history_parameters_values_only(
    histories: &mut [FeatureHistory],
    lanes: &[crate::records::FeatureInputLane],
) {
    crate::resolved_features::parameters::enrich_history_parameters(histories, lanes, false);
}

/// The shared native-lane enrichment prefix, declared once for both codec
/// directions. Runs the ordered extrusion-termination, combine, sweep-path,
/// sketch-block, split-line, parameter, reference-plane, reference-point,
/// coordinate-system, PMI, evaluated-parameter, reference-axis, and
/// revolution-input enrichments; the read path additionally applies
/// hole-construction enrichment (selected by `mode`). `supplemental_lanes` are
/// lanes the caller holds apart from `lanes`; only the sketch-block placement
/// reader consults them. Returns the datums, and the loss notes of the
/// enrichments.
pub(crate) fn enrich_history_semantic(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    histories: &mut [FeatureHistory],
    lanes: &[crate::records::FeatureInputLane],
    supplemental_lanes: &[crate::records::FeatureInputLane],
    pmi_dimensions: &[crate::records::PmiDimension],
    mode: HistoryEnrichment,
    length_unit: Option<cadmpeg_ir::design::units::UnitSymbol>,
) -> Result<(Datums, Vec<cadmpeg_ir::report::loss::LossNote>), cadmpeg_core::CodecError> {
    crate::resolved_features::terminations::enrich_history_extrusion_terminations(
        ctx, histories, lanes,
    )?;
    let ambiguous_body_features =
        crate::resolved_features::terminations::enrich_history_combine_selections(
            histories, lanes,
        )?;
    crate::resolved_features::terminations::enrich_history_sweep_profiles(histories, lanes);
    crate::resolved_features::reference_geometry::enrich_history_sketch_block_references(
        histories,
        lanes,
        supplemental_lanes,
    );
    crate::resolved_features::operations::enrich_history_split_lines(histories, lanes);
    crate::resolved_features::direct_edits::enrich_history_move_face_translations(histories, lanes);
    crate::resolved_features::direct_edits::enrich_history_move_body_translations(histories, lanes);
    enrich_history_parameters_semantic(histories, lanes);
    if matches!(mode, HistoryEnrichment::Read) {
        crate::resolved_features::holes::enrich_history_hole_constructions(histories, lanes);
        crate::resolved_features::holes::enrich_history_cosmetic_thread_diameters(histories, lanes);
    } else {
        crate::resolved_features::holes::
            enrich_history_cosmetic_thread_diameters_without_hole_constructions(histories, lanes, |_, _| {});
    }
    let mut datums = Datums::read(ctx, histories, lanes, length_unit)?;
    datums.state_distances(histories);
    crate::pmi::enrich_history_parameters(histories, pmi_dimensions);
    apply_evaluated_parameters(ctx, histories)?;
    datums.place(histories, lanes)?;
    let mut losses = Vec::new();
    if ambiguous_body_features > 0 {
        losses.push(crate::loss::SldprtLossCode::FeatureBodyPathAmbiguous.note(format!(
            "{ambiguous_body_features} feature(s) retain ambiguous compact body-path candidates because a local identifier also spells a complete tagged entry."
        )));
    }
    losses
        .extend(crate::resolved_features::axes::enrich_history_revolution_inputs(histories, lanes));
    Ok((datums, losses))
}

/// The shared compact/generated projection block, declared once for both codec
/// directions. Applies the seven ordered projections that read, write, and
/// configuration reprojection all run against a freshly projected feature list.
/// Direction-specific operation and profile bindings (pattern inputs,
/// sweep/revolution/extrusion operations, spatial sketches, tree-node restore)
/// stay in each caller, around this block.
pub(crate) fn project_compact_and_generated(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    features: &mut [cadmpeg_ir::features::Feature],
    projection: &[FeatureHistory],
    lanes: &[crate::records::FeatureInputLane],
) -> Result<(), cadmpeg_core::CodecError> {
    crate::resolved_features::projections::project_compact_body_selections(features, lanes);
    crate::resolved_features::terminations::project_compact_combine_paths(
        features, projection, lanes,
    )?;
    crate::resolved_features::projections::project_compact_edge_selections(
        features, projection, lanes,
    )?;
    crate::resolved_features::projections::project_compact_surface_selections(
        features, projection, lanes,
    )?;
    crate::resolved_features::projections::project_draft_operands(features, projection, lanes)?;
    crate::resolved_features::terminations::project_sweep_reference_paths(
        features, projection, lanes,
    );
    crate::resolved_features::holes::project_helix_axes(ctx, features, projection, lanes)?;
    crate::resolved_features::component_paths::project_adjacent_extrusion_profiles(
        features, projection, lanes,
    );

    Ok(())
}

/// Floor of the history records the configuration pass may copy and enrich
/// in total. Each configuration charges one unit per history, history content
/// item and feature; configurations left when it runs out keep empty states.
const CONFIGURATION_PROJECTION_WORK: usize = 1 << 26;

/// Work the configuration pass may spend per history record and
/// configuration it walks, above [`CONFIGURATION_PROJECTION_WORK`].
const CONFIGURATION_PROJECTION_WORK_PER_ROW: usize = 64;

/// The configuration pass limit for `configurations` over `histories`.
pub(crate) fn configuration_projection_work_limit(
    configurations: usize,
    histories: &[FeatureHistory],
) -> usize {
    projection_work_limit(
        configuration_history_units(histories).and_then(|units| units.checked_add(configurations)),
    )
}

/// The configuration pass limit over `rows`, where `None` means past `usize`.
fn projection_work_limit(rows: Option<usize>) -> usize {
    rows.and_then(|rows| rows.checked_mul(CONFIGURATION_PROJECTION_WORK_PER_ROW))
        .map_or(CONFIGURATION_PROJECTION_WORK, |work| {
            work.max(CONFIGURATION_PROJECTION_WORK)
        })
}

/// The loss for configurations a pass of `work_limit` left unprojected.
pub(crate) fn configuration_projection_capped_loss(
    unprojected: usize,
    work_limit: usize,
) -> cadmpeg_ir::report::loss::LossNote {
    crate::loss::SldprtLossCode::ConfigProjectionWorkCapped.note(format!(
        "{unprojected} configuration(s) were left without projected parameter values and \
         feature states because the configuration pass exceeded the local work cap \
         CONFIGURATION_PROJECTION_WORK ({work_limit})."
    ))
}

/// History records one configuration pass copies, or `None` past `usize`.
fn configuration_history_units(histories: &[FeatureHistory]) -> Option<usize> {
    histories.iter().try_fold(0_usize, |units, history| {
        units
            .checked_add(1)?
            .checked_add(history.content.len())?
            .checked_add(history.features.len())
    })
}

pub(crate) type ConfigurationSamples = HashMap<ConfigurationId, HashSet<ParameterId>>;

#[derive(Default)]
pub(crate) struct ConfigurationProjection {
    pub(crate) unprojected: usize,
    pub(crate) values: ConfigurationValues,
    pub(crate) observed: ConfigurationSamples,
    /// The datums of each configuration that its own lane holds.
    pub(crate) datums: Vec<(ConfigurationId, Datums)>,
    /// The nodes of each configuration that its own lane enriches.
    pub(crate) nodes: HashMap<ConfigurationId, Vec<Node>>,
    pub(crate) unmatched: crate::loss::NamedCount,
}

/// Reproject configuration-local evaluated parameters and feature operations from native lanes.
///
/// Returns the lane observations and the work left at the projection cap.
pub(crate) fn project_configuration_design_states(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    ir: &mut cadmpeg_ir::CadIr,
    parameters: &[Parameter],
    sources: ConfigurationSources<'_>,
    form_padding: Option<usize>,
) -> Result<ConfigurationProjection, cadmpeg_core::CodecError> {
    let work_limit =
        configuration_projection_work_limit(sources.configurations.len(), sources.histories);
    project_configuration_design_states_within(
        ctx,
        ir,
        parameters,
        sources,
        form_padding,
        work_limit,
    )
}

/// The native records a configuration pass projects from.
#[derive(Clone, Copy)]
pub(crate) struct ConfigurationSources<'a> {
    pub(crate) configurations: &'a [Configuration],
    pub(crate) histories: &'a [FeatureHistory],
    pub(crate) lanes: &'a [crate::records::FeatureInputLane],
    pub(crate) pmi_dimensions: &'a [crate::records::PmiDimension],
    /// The length unit the part states, in which a bare display reads.
    pub(crate) length_unit: Option<cadmpeg_ir::design::units::UnitSymbol>,
    /// The nodes of the histories that every lane enriches.
    pub(crate) nodes: &'a [Node],
}

fn project_configuration_design_states_within(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    ir: &mut cadmpeg_ir::CadIr,
    parameters: &[Parameter],
    sources: ConfigurationSources<'_>,
    form_padding: Option<usize>,
    work_limit: usize,
) -> Result<ConfigurationProjection, cadmpeg_core::CodecError> {
    let ConfigurationSources {
        configurations,
        histories,
        lanes,
        pmi_dimensions,
        length_unit,
        nodes,
    } = sources;
    let mut resolved_base_features = copy_configuration_features(&ir.model.features);
    crate::resolved_features::operations::bind_extrusion_operations(
        &mut resolved_base_features,
        histories,
        lanes,
        form_padding,
    );
    crate::resolved_features::operations::bind_revolution_operations(
        &mut resolved_base_features,
        histories,
        lanes,
        form_padding,
    );
    crate::resolved_features::operations::bind_sweep_operations(
        &mut resolved_base_features,
        histories,
        lanes,
        form_padding,
    );
    for configuration in &mut ir.model.configurations {
        configuration.feature_states.clear();
    }
    let assignments =
        configuration_lane_assignments(configurations.iter().map(Configuration::slot), lanes);
    let work = cadmpeg_core::decode::WorkBudget::new(work_limit);
    let history_units = configuration_history_units(histories);
    let mut identities = HashMap::<&FeatureId, HashMap<&str, &ParameterId>>::new();
    for parameter in parameters {
        let Some(owner) = &parameter.owner else {
            continue;
        };
        identities
            .entry(owner)
            .or_default()
            .entry(&parameter.name)
            .or_insert(&parameter.id);
    }
    let mut result = ConfigurationProjection::default();
    for (position, &(configuration_index, lane_index)) in assignments.iter().enumerate() {
        if !history_units.is_some_and(|units| work.charge_by(units)) {
            result.unprojected = assignments.len() - position;
            break;
        }
        let scoped_lanes = &lanes[lane_index..=lane_index];
        let mut projection = histories.to_vec();
        // Seed PMI types before lane enrichment so dimension semantics reject
        // incompatible native scalar candidates. Reapply afterward to add PMI
        // parameters that the lane does not carry without replacing overrides.
        crate::pmi::enrich_history_parameters_with_nodes(&mut projection, pmi_dimensions, nodes);
        let mut observations = HashMap::<String, std::collections::BTreeSet<String>>::new();
        let mut observe = |feature: &str, name: &str| {
            observations
                .entry(feature.to_owned())
                .or_default()
                .insert(name.to_owned());
        };
        crate::resolved_features::parameters::enrich_parameters(
            &mut projection,
            scoped_lanes,
            true,
            &mut observe,
        );
        crate::resolved_features::holes::
            enrich_history_cosmetic_thread_diameters_without_hole_constructions(&mut projection, scoped_lanes, observe);
        crate::pmi::enrich_history_parameters_with_nodes(&mut projection, pmi_dimensions, nodes);
        let mut parameter_values = BTreeMap::new();
        let mut observed = HashSet::new();
        for feature in projection
            .iter_mut()
            .flat_map(|history| &mut history.features)
        {
            let Some(names) = observations.get(&feature.id) else {
                continue;
            };
            let owner = crate::history::project::neutral_feature_id(&feature.id)?;
            for name in names {
                if let Some(properties) = feature.dimension_properties.get_mut(name.as_str()) {
                    properties.remove("Value");
                }
                if let Some(id) = identities
                    .get(&owner)
                    .and_then(|roster| roster.get(name.as_str()))
                {
                    observed.insert((*id).clone());
                } else {
                    result.unmatched.push(&format!("{owner}/{name}"));
                }
            }
        }
        for parameter in project_parameters(ctx, &projection)? {
            let Some(value) = parameter.value else {
                continue;
            };
            let Some(id) = parameter
                .owner
                .as_ref()
                .and_then(|owner| identities.get(owner))
                .and_then(|roster| roster.get(parameter.name.as_str()))
            else {
                continue;
            };
            parameter_values.insert((*id).clone(), value);
        }
        let configuration = configurations[configuration_index].id.clone();
        result
            .values
            .insert(configuration.clone(), parameter_values);
        result.observed.insert(configuration, observed);

        let mut projection = histories.to_vec();
        let (datums, _) = enrich_history_semantic(
            ctx,
            &mut projection,
            scoped_lanes,
            &[],
            pmi_dimensions,
            HistoryEnrichment::Write,
            length_unit,
        )?;
        let mut configuration_nodes = design_nodes::read(&projection, &datums, scoped_lanes)?;
        inherit_plane_references(&mut configuration_nodes, nodes);
        result.nodes.insert(
            configurations[configuration_index].id.clone(),
            configuration_nodes,
        );
        project_feature_states(
            ctx,
            &mut ir.model,
            configuration_index,
            (&projection, &datums),
            (histories, scoped_lanes),
            &resolved_base_features,
            form_padding,
        )?;
        let id = configurations[configuration_index].id.clone();
        result.datums.push((id, datums));
    }

    Ok(result)
}

/// Reproject the feature states of one configuration of `model` from its
/// history and datums, as its lane enriches them, and from the histories and
/// its lane.
fn project_feature_states(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    model: &mut cadmpeg_ir::document::Model,
    configuration_index: usize,
    (projection, datums): (&[FeatureHistory], &Datums),
    (histories, scoped_lanes): (&[FeatureHistory], &[crate::records::FeatureInputLane]),
    resolved_base_features: &[cadmpeg_ir::features::Feature],
    form_padding: Option<usize>,
) -> Result<(), cadmpeg_core::CodecError> {
    let mut features = project_features(projection, datums)?;
    crate::resolved_features::bindings::bind_pattern_inputs(
        &mut features,
        projection,
        scoped_lanes,
    )?;
    project_compact_and_generated(ctx, &mut features, projection, scoped_lanes)?;
    crate::resolved_features::operations::bind_extrusion_operations(
        &mut features,
        histories,
        scoped_lanes,
        form_padding,
    );
    crate::resolved_features::operations::bind_revolution_operations(
        &mut features,
        histories,
        scoped_lanes,
        form_padding,
    );
    crate::resolved_features::operations::bind_sweep_operations(
        &mut features,
        histories,
        scoped_lanes,
        form_padding,
    );
    crate::resolved_features::operations::inherit_configuration_operations(
        &mut features,
        resolved_base_features,
        histories,
        scoped_lanes,
        form_padding,
    );
    inherit_configuration_reference_plane_semantics(ctx, &mut features, resolved_base_features)?;
    crate::resolved_features::bindings::bind_sweep_profile_inputs(&mut features);
    restore_configuration_tree_node_definitions(&mut features, &model.features);
    let native_features = crate::records::HistoryFeatures::new(histories);
    let base_definitions = configuration_definitions(&model.features);
    let base_features = model
        .features
        .iter()
        .map(|feature| (&feature.id, feature))
        .collect::<HashMap<_, _>>();
    let mut feature_states = BTreeMap::new();
    for mut feature in features {
        if let Some(base_definition) = base_definitions.get(&feature.id).copied() {
            if matches!(
                feature.evaluation.definition(),
                FeatureDefinition::Operation(FeatureOperation::Hole { .. })
            ) {
                // A scoped lane may author positions without repeating
                // shared hole construction. Copy missing construction
                // fields while preserving authored local placements.
                let inherit_placements =
                    !crate::resolved_features::holes::hole_position_carrier_present(
                        &feature,
                        &native_features,
                        scoped_lanes,
                    );
                let mut result = Ok(());
                feature.evaluation.edit(|definition, _| {
                    result = inherit_configuration_hole_semantics(
                        definition,
                        base_definition,
                        inherit_placements,
                    );
                });
                result?;
                if let Some(base) = base_features.get(&feature.id) {
                    inherit_hole_construction_dependencies(
                        &mut feature,
                        base,
                        &base_features,
                        &native_features,
                    );
                }
            }
        }
        let (id, state) = configuration_feature_state(feature);
        feature_states.insert(id, state);
    }
    let configuration = &mut model.configurations[configuration_index];
    configuration.feature_states = feature_states;
    Ok(())
}

/// Project edge operands carried only by supplemental config-object lanes into
/// the matching configuration-local feature snapshots.
pub(crate) fn project_configuration_supplemental_edge_selections(
    ir: &mut cadmpeg_ir::CadIr,
    lanes: &[crate::records::FeatureInputLane],
) -> Result<(), cadmpeg_core::CodecError> {
    let slots = ConfigurationSlots::new(crate::arenas::configurations::slots(
        &ir.model.configurations,
    ));
    let feature_ids_by_native =
        crate::resolved_features::projections::compact_edge_feature_ids(&ir.model.features);
    let mut features_by_native = HashMap::<&str, Vec<usize>>::new();
    for (index, feature) in ir.model.features.iter().enumerate() {
        if let Some(native_ref) = feature.native_ref.as_deref() {
            features_by_native
                .entry(native_ref)
                .or_default()
                .push(index);
        }
    }
    for lane in lanes
        .iter()
        .filter(|lane| crate::resolved_features::assembly::is_supplemental_config_lane(lane))
    {
        let Some(slot_index) = lane
            .configuration
            .as_deref()
            .and_then(|value| value.parse::<u32>().ok())
        else {
            continue;
        };
        let Some(configuration_index) = slots.index_for_slot(slot_index) else {
            continue;
        };
        let mut selected = lane
            .edge_selections
            .iter()
            .filter_map(|selection| features_by_native.get(selection.feature_ref.as_str()))
            .flatten()
            .copied()
            .collect::<Vec<_>>();
        selected.sort_unstable();
        selected.dedup();
        let states = &ir.model.configurations[configuration_index].feature_states;
        let mut features = Vec::with_capacity(selected.len());
        for index in selected {
            let mut feature = ir.model.features[index].clone();
            if let Some(state) = states.get(&feature.id) {
                apply_configuration_state(&mut feature, state);
            }
            features.push(feature);
        }
        crate::resolved_features::projections::project_compact_edge_selections_with_ids(
            &mut features,
            &feature_ids_by_native,
            &[],
            std::slice::from_ref(lane),
        )?;
        let states = &mut ir.model.configurations[configuration_index].feature_states;
        for feature in features {
            let Some(state) = states.get_mut(&feature.id) else {
                continue;
            };
            state.dependencies = feature.dependencies;
            state.definition = feature.evaluation.into_parts().0;
        }
    }

    Ok(())
}

/// Resolve topology operands and produced bodies in configuration-local
/// feature snapshots.
///
/// A configuration's states name the bodies of its own partition that the
/// partition's producer and body-modifier attributes assign to each feature,
/// as the document features do over every decoded body. A configuration
/// whose body membership is unresolved gains no produced body.
pub(crate) fn bind_configuration_topology_selections(
    ir: &mut cadmpeg_ir::CadIr,
    histories: &[FeatureHistory],
    lanes: &[crate::records::FeatureInputLane],
    face_identities: &[(cadmpeg_ir::ids::FaceId, crate::brep::PersistentFaceIdentity)],
    outputs: crate::history::bind::FeatureOutputSources<'_>,
) -> Result<(), cadmpeg_core::CodecError> {
    let assignments = configuration_lane_assignments(
        crate::arenas::configurations::slots(&ir.model.configurations),
        lanes,
    );
    for (configuration_index, lane_index) in assignments {
        let held = ir.model.configurations[configuration_index]
            .bodies
            .as_ref()
            .map(|bodies| bodies.iter().cloned().collect::<HashSet<_>>());
        let scoped_lanes = &lanes[lane_index..=lane_index];
        let states = &ir.model.configurations[configuration_index].feature_states;
        let mut features = copy_configuration_state_features(&ir.model.features, states);
        if let Some(held) = held {
            crate::history::bind::derive_feature_outputs(
                &mut features,
                histories,
                outputs,
                &ir.geometry.faces,
                &ir.geometry.shells,
                &ir.geometry.regions,
                |body| held.contains(body),
            )?;
            let topology_selection_inputs = crate::history::selections::TopologySelectionInputs {
                bodies: &ir.geometry.bodies,
                faces: &ir.geometry.faces,
                surfaces: &ir.geometry.surfaces,
                edges: &ir.geometry.edges,
                curves: &ir.geometry.curves,
                lanes: scoped_lanes,
                face_identities,
            };
            crate::history::selections::bind_topology_selections(
                &mut features,
                histories,
                &topology_selection_inputs,
            )?;
        }
        // A legacy offset-plane alias carries a complete support frame. That
        // frame can bind a unique planar face even when the configuration has
        // no independently established body membership.
        crate::resolved_features::projections::project_unbound_offset_plane_faces(
            &mut features,
            &ir.geometry.faces,
            &ir.geometry.surfaces,
        );
        let states = &mut ir.model.configurations[configuration_index].feature_states;
        for feature in features {
            let Some(state) = states.get_mut(&feature.id) else {
                continue;
            };
            *state = configuration_feature_state(feature).1;
        }
    }

    Ok(())
}

pub(super) fn restore_configuration_tree_node_definitions(
    features: &mut [cadmpeg_ir::features::Feature],
    base_features: &[cadmpeg_ir::features::Feature],
) {
    let base = configuration_definitions(base_features);
    for feature in features {
        if !matches!(
            feature.evaluation.definition(),
            FeatureDefinition::Operation(FeatureOperation::Native { .. })
        ) {
            continue;
        }
        let Some(FeatureDefinition::Operation(FeatureOperation::TreeNode { role, .. })) =
            base.get(&feature.id).copied()
        else {
            continue;
        };
        feature
            .evaluation
            .set_definition(FeatureDefinition::Operation(FeatureOperation::TreeNode {
                role: *role,
                children: cadmpeg_ir::features::tree::TreeChildren::default(),
            }));
    }
}

/// The frame of the plane that `reference` names among the nodes `base`, with
/// the frames of `known`, where it keeps those of the offset planes it passes.
fn plane_reference_frame<'a>(
    mut reference: &'a PlaneReference,
    base: &HashMap<&FeatureId, &'a Node>,
    known: &mut HashMap<&'a FeatureId, Option<ConfigurationPlaneFrame>>,
) -> Option<ConfigurationPlaneFrame> {
    let mut offsets = Vec::new();
    let mut frame = loop {
        let frame = match reference {
            PlaneReference::Face => break None,
            PlaneReference::Support(frame) => (
                frame.origin().get(),
                frame.normal().get(),
                frame.u_axis().get(),
            ),
            PlaneReference::Feature(id) => {
                if let Some(frame) = known.get(id) {
                    break *frame;
                }
                match base.get(id).map(|node| &node.role) {
                    Some(Role::Plane(Plane::Principal(plane))) => {
                        crate::resolved_features::compact_reference_planes::principal_sketch_frame(
                            *plane,
                        )
                    }
                    Some(Role::Plane(Plane::Placed { frame, .. })) => (
                        frame.origin().get(),
                        frame.normal().get(),
                        frame.u_axis().get(),
                    ),
                    Some(Role::Plane(Plane::Offset {
                        reference: next,
                        distance,
                        ..
                    })) => {
                        known.insert(id, None);
                        offsets.push((id, distance.get()));
                        let Some(next) = next else { break None };
                        reference = next;
                        continue;
                    }
                    _ => break None,
                }
            }
        };
        break Some(frame).filter(|(_, normal, u_axis)| valid_plane_frame(*normal, *u_axis));
    };
    for (id, distance) in offsets.into_iter().rev() {
        frame = frame.map(|(origin, normal, u_axis)| {
            let length = normal.norm();
            let origin = Point3::new(
                origin.x + normal.x * distance / length,
                origin.y + normal.y * distance / length,
                origin.z + normal.z * distance / length,
            );
            (origin, normal, u_axis)
        });
        known.insert(id, frame);
    }
    frame
}

/// Give each offset plane of a configuration the reference that the plane of
/// `base` names, where its own lane states none or states the frame of that
/// reference.
pub(crate) fn inherit_plane_references(nodes: &mut [Node], base: &[Node]) {
    let base = base
        .iter()
        .map(|node| (&node.id, node))
        .collect::<HashMap<_, _>>();
    let mut known = HashMap::new();
    for node in nodes {
        let Role::Plane(Plane::Offset { reference, .. }) = &mut node.role else {
            continue;
        };
        let state = match reference {
            None => None,
            Some(PlaneReference::Support(frame))
                if valid_plane_frame(frame.normal().get(), frame.u_axis().get()) =>
            {
                Some((
                    frame.origin().get(),
                    frame.normal().get(),
                    frame.u_axis().get(),
                ))
            }
            Some(_) => continue,
        };
        let Some(Role::Plane(Plane::Offset {
            reference: Some(shared),
            ..
        })) = base.get(&node.id).map(|node| &node.role)
        else {
            continue;
        };
        if plane_reference_frame(shared, &base, &mut known).is_some_and(|shared| {
            state.is_none_or(|state| configuration_plane_frame_matches(state, shared))
        }) {
            *reference = Some(shared.clone());
        }
    }
}

/// Bind the spatial sketches of `nodes` that the configuration of `lane`
/// shares with the part.
fn bind_shared_spatial_sketches(
    nodes: &mut [Node],
    read: &DesignRead,
    lane: &crate::records::FeatureInputLane,
) {
    let shared = read
        .spatial_sketches
        .iter()
        .filter(|sketch| {
            sketch.configuration.is_none()
                || sketch.native_ref.as_deref() == Some(lane.id.as_str())
                || lane.configuration.as_deref().is_some_and(|configuration| {
                    sketch.configuration.as_deref() == Some(configuration)
                })
        })
        .map(|sketch| &sketch.id)
        .collect::<HashSet<_>>();
    let base = read
        .nodes
        .iter()
        .filter_map(|node| Some((&node.id, node.spatial_sketch()?)))
        .collect::<HashMap<_, _>>();
    for node in nodes {
        let sketch = match &node.role {
            Role::SpatialSketch(None) => {
                let id = node.id.as_str();
                let text = match id.split_once(":model:feature#") {
                    Some((prefix, suffix)) => format!("{prefix}:model:spatial-sketch#{suffix}"),
                    None => id.to_owned(),
                };
                cadmpeg_ir::sketches::SpatialSketchId::mint(text).ok()
            }
            Role::Sketch(None) => base.get(&node.id).map(|sketch| (*sketch).clone()),
            _ => None,
        };
        if let Some(sketch) = sketch.filter(|sketch| shared.contains(sketch)) {
            node.role = Role::SpatialSketch(Some(sketch));
        }
    }
}

/// What the configuration sketch pass reads beside the lanes.
pub(crate) struct ConfigurationSketchSources<'a> {
    pub(crate) read: &'a mut DesignRead,
    pub(crate) histories: &'a [FeatureHistory],
    pub(crate) exact: &'a crate::resolved_features::profiles::ExactProfiles,
}

/// Apply sketch ownership projection to configuration-local feature snapshots,
/// and return its losses and the relation point decisions of its passes.
#[cfg(test)]
pub(crate) fn project_configuration_sketch_states(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    ir: &mut cadmpeg_ir::CadIr,
    sources: ConfigurationSketchSources<'_>,
    lanes: &[crate::records::FeatureInputLane],
    annotations: &mut cadmpeg_ir::Annotations,
    plane_bindings: &mut crate::resolved_features::compact_reference_planes::PlaneBindings,
) -> Result<
    (
        Vec<cadmpeg_ir::report::loss::LossNote>,
        crate::resolved_features::relation_geometry::RelationPointNotes,
    ),
    cadmpeg_core::CodecError,
> {
    sources.read.nodes = crate::test_support::design_read::nodes(&ir.model.features);
    sources.read.configurations = crate::test_support::design_read::configurations(&ir.model);
    sources.read.configuration_nodes =
        crate::test_support::design_read::configuration_nodes(&ir.model);
    project_configuration_sketch_states_with_cache(
        ctx,
        ir,
        sources,
        crate::resolved_features::lane_cache::CachedLanes {
            lanes,
            context: crate::resolved_features::lane_cache::CachedLaneContext::default(),
        },
        annotations,
        plane_bindings,
    )
}

pub(crate) fn project_configuration_sketch_states_with_cache(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    ir: &mut cadmpeg_ir::CadIr,
    sources: ConfigurationSketchSources<'_>,
    input_lanes: crate::resolved_features::lane_cache::CachedLanes<'_, '_, '_>,
    annotations: &mut cadmpeg_ir::Annotations,
    plane_bindings: &mut crate::resolved_features::compact_reference_planes::PlaneBindings,
) -> Result<
    (
        Vec<cadmpeg_ir::report::loss::LossNote>,
        crate::resolved_features::relation_geometry::RelationPointNotes,
    ),
    cadmpeg_core::CodecError,
> {
    let ConfigurationSketchSources {
        read,
        histories,
        exact,
    } = sources;
    let lanes = input_lanes.lanes;
    let cache = input_lanes.context.cache;
    let mut losses = Vec::new();
    let mut relation_points =
        crate::resolved_features::relation_geometry::RelationPointNotes::default();
    let solid = crate::resolved_features::stream_readings::SolidEdges::new(
        &ir.geometry.edges,
        &ir.geometry.vertices,
        &ir.geometry.points,
        &ir.geometry.curves,
    );
    let assignments =
        configuration_lane_assignments(read.configurations.iter().map(Configuration::slot), lanes);
    for &(configuration_index, lane_index) in &assignments {
        let held_handles = crate::resolved_features::profiles::HeldMarkerGeometry::after_finalized(
            &read.sketch_entities,
        );
        let bodies = read.configurations[configuration_index].bodies.as_deref();
        let surfaces = configuration_surface_carriers(ir, bodies);
        let configuration_solid = configuration_solid(ir, bodies);
        let scoped_lanes = &lanes[lane_index..=lane_index];
        let states = &ir.model.configurations[configuration_index].feature_states;
        let mut features = copy_configuration_state_features(&ir.model.features, states);
        inherit_configuration_reference_plane_semantics(ctx, &mut features, &ir.model.features)?;
        let configuration_id = read.configurations[configuration_index].id.clone();
        let mut nodes = read
            .configuration_nodes
            .remove(&configuration_id)
            .unwrap_or_default();
        bind_shared_spatial_sketches(&mut nodes, read, &scoped_lanes[0]);
        let values = read.values.get(&configuration_id);
        let parameters = read
            .parameters
            .iter()
            .map(|parameter| {
                let value = values.and_then(|values| values.get(&parameter.id));
                Parameter {
                    value: value.or(parameter.value.as_ref()).cloned(),
                    ..parameter.clone()
                }
            })
            .collect::<Vec<_>>();
        crate::resolved_features::profiles::bind_sketch_profiles(
            &mut nodes,
            crate::resolved_features::profiles::SketchArenas {
                sketches: &mut read.sketches,
                sketch_entities: &mut read.sketch_entities,
                sketch_constraints: &mut read.sketch_constraints,
                annotations,
            },
            &parameters,
            histories,
            scoped_lanes,
            exact,
        );
        let shared_plane_frames = HashMap::from([(
            std::ptr::from_ref(&scoped_lanes[0]).addr(),
            crate::resolved_features::curves::lane_sketch_plane_frames(
                &nodes,
                histories,
                &scoped_lanes[0],
            ),
        )]);
        let cached_context = crate::resolved_features::lane_cache::CachedLaneContext {
            cache,
            plane_frames: Some(&shared_plane_frames),
        };
        let scoped_cached_lanes = crate::resolved_features::lane_cache::CachedLanes {
            lanes: scoped_lanes,
            context: cached_context,
        };
        plane_bindings.extend(
            crate::resolved_features::profiles::project_compact_sketch_profiles_with_cache(
                ctx,
                &mut nodes,
                &mut read.sketches,
                &mut read.sketch_entities,
                histories,
                scoped_cached_lanes,
                &mut losses,
            )?,
        );
        let mut held_handles = held_handles;
        plane_bindings.extend(
            crate::resolved_features::profiles::project_marker_backed_sketches_with_cache(
                cached_context,
                ctx,
                &mut nodes,
                &mut read.sketches,
                crate::resolved_features::profiles::MarkerSketchEntities {
                    projected: &mut read.sketch_entities,
                    held: &mut held_handles,
                },
                crate::resolved_features::profiles::MarkerSources {
                    histories,
                    lanes: scoped_lanes,
                    solid: &solid,
                },
                &mut losses,
            )?,
        );
        crate::resolved_features::profiles::project_sketch_block_profiles(
            &mut nodes,
            &mut read.sketches,
            &mut read.sketch_entities,
            histories,
            scoped_lanes,
        );
        let bindings = bind_unique_sketch_feature(&mut nodes, &read.sketches, histories);
        crate::resolved_features::component_paths::project_dissected_sketches(
            &mut nodes, histories,
        );
        crate::arenas::nodes::bind(&mut features, &nodes);
        crate::history::bind::bind_sketch_consumers(&mut features, &bindings);
        crate::resolved_features::component_paths::bind_dissected_consumers(
            &mut features,
            &nodes,
            &read.sketches,
        );
        crate::resolved_features::axes::bind_profile_revolution_axes(
            &mut features,
            &nodes,
            histories,
            scoped_lanes,
            &read.sketches,
            &surfaces,
        );
        crate::resolved_features::bindings::bind_pattern_inputs(
            &mut features,
            histories,
            scoped_lanes,
        )?;
        crate::resolved_features::component_paths::project_adjacent_extrusion_profiles(
            &mut features,
            histories,
            scoped_lanes,
        );
        crate::resolved_features::bindings::bind_sweep_profile_inputs(&mut features);
        crate::resolved_features::dimensions::project_dimensioned_sketch_geometry(
            &mut read.sketch_entities,
            &read.sketches,
            &surfaces,
            &nodes,
            &parameters,
            scoped_lanes,
        )?;
        crate::resolved_features::dimensions::project_marker_dimensioned_circles(
            &mut read.sketch_entities,
            &mut read.sketches,
            &nodes,
            &parameters,
            scoped_lanes,
        )?;
        relation_points.extend(
            crate::resolved_features::relation_geometry::project_relation_point_geometry(
                &mut read.sketch_entities,
                &read.sketches,
                &nodes,
                scoped_lanes,
                &configuration_solid,
            ),
        );
        crate::resolved_features::dimensions::project_relation_point_dimensioned_circles(
            &mut read.sketch_entities,
            &nodes,
            &parameters,
            scoped_lanes,
        )?;
        crate::resolved_features::relation_geometry::project_relation_solved_line_geometry(
            &mut read.sketch_entities,
            &read.sketches,
            &nodes,
            &parameters,
            scoped_lanes,
        )?;
        crate::resolved_features::relation_geometry::project_relation_solved_point_geometry(
            ctx,
            &mut read.sketch_entities,
            &read.sketches,
            &nodes,
            &parameters,
            scoped_lanes,
        )?;
        crate::resolved_features::profiles::finalize_unread_marker_entities(
            &mut read.sketch_entities,
            held_handles,
            &mut losses,
        );
        crate::resolved_features::holes::project_profiled_hole_constructions(
            ctx,
            &mut features,
            &read.sketch_entities,
            histories,
            scoped_lanes,
        )?;
        crate::resolved_features::holes::project_hole_position_sketches(
            &mut features,
            &nodes,
            &read.sketches,
            &read.sketch_entities,
            histories,
            scoped_lanes,
        );
        crate::resolved_features::holes::project_spatial_hole_position_sketches(
            &mut features,
            &read.spatial_sketches,
            &read.spatial_sketch_entities,
            &surfaces,
            histories,
            scoped_lanes,
        );
        crate::resolved_features::holes::project_topological_hole_constructions(
            &mut features,
            &crate::resolved_features::holes::HoleTopology {
                surfaces: &surfaces,
                faces: &ir.geometry.faces,
                loops: &ir.geometry.loops,
                coedges: &ir.geometry.coedges,
                edges: &ir.geometry.edges,
                vertices: &ir.geometry.vertices,
                points: &ir.geometry.points,
            },
        )?;
        crate::resolved_features::holes::project_hole_axes_with_cache(
            ctx,
            &mut features,
            &nodes,
            &read.sketch_entities,
            &crate::resolved_features::holes::HoleTopology {
                surfaces: &surfaces,
                faces: &ir.geometry.faces,
                loops: &ir.geometry.loops,
                coedges: &ir.geometry.coedges,
                edges: &ir.geometry.edges,
                vertices: &ir.geometry.vertices,
                points: &ir.geometry.points,
            },
            histories,
            scoped_cached_lanes,
        )?;
        crate::resolved_features::relation_geometry::project_relation_bindings_with_cache(
            ctx,
            &mut read.sketch_constraints,
            &read.sketches,
            &nodes,
            &read.sketch_entities,
            &parameters,
            scoped_cached_lanes,
        )?;
        let sweeps = crate::resolved_features::sweeps::sweeps(
            &nodes,
            histories,
            scoped_lanes,
            crate::resolved_features::sweeps::Geometry {
                sketches: &read.sketches,
                entities: &mut read.sketch_entities,
                spatial_entities: &mut read.spatial_sketch_entities,
            },
            &mut losses,
        );
        crate::resolved_features::sweeps::bind(&mut features, sweeps);
        crate::history::bind::bind_bound_sketch_profiles(&mut features, &read.sketches);
        for feature in features {
            let Some(state) = ir.model.configurations[configuration_index]
                .feature_states
                .get_mut(&feature.id)
            else {
                continue;
            };
            *state = configuration_feature_state(feature).1;
        }
        read.configuration_nodes.insert(configuration_id, nodes);
    }
    let base = configuration_definitions(&ir.model.features);
    for (configuration_index, configuration) in ir.model.configurations.iter_mut().enumerate() {
        // A valid configuration lane owns its unresolved slots. The
        // document definition is a fallback only for an unscoped snapshot.
        if assignments
            .iter()
            .any(|(assigned, _)| *assigned == configuration_index)
        {
            continue;
        }
        for (feature_id, state) in &mut configuration.feature_states {
            if let Some(base_definition) = base.get(feature_id).copied() {
                inherit_configuration_shared_semantics(&mut state.definition, base_definition)?;
                if let FeatureDefinition::Operation(FeatureOperation::DatumOffsetPlane {
                    reference: Some(DatumPlaneReference::Feature { feature: reference }),
                    ..
                }) = &state.definition
                {
                    state.dependencies.insert(reference.clone());
                }
            }
        }
    }

    Ok((losses, relation_points))
}

fn inherit_configuration_shared_semantics(
    definition: &mut FeatureDefinition,
    base_definition: &FeatureDefinition,
) -> Result<(), cadmpeg_core::CodecError> {
    if let (
        FeatureDefinition::Operation(FeatureOperation::DatumOffsetPlane { reference, .. }),
        FeatureDefinition::Operation(FeatureOperation::DatumOffsetPlane {
            reference: base_reference,
            ..
        }),
    ) = (&mut *definition, base_definition)
    {
        if reference.is_none() {
            *reference = base_reference
                .as_ref()
                .map(copy_configuration_plane_reference);
        } else if let (
            Some(cadmpeg_ir::features::datums::DatumPlaneReference::Face { face }),
            Some(cadmpeg_ir::features::datums::DatumPlaneReference::Face { face: base_face }),
        ) = (reference, base_reference)
        {
            let incomplete = match face {
                cadmpeg_ir::features::selections::FaceSelection::Faces(faces)
                | cadmpeg_ir::features::selections::FaceSelection::Resolved { faces, .. } => {
                    faces.is_empty()
                }
                cadmpeg_ir::features::selections::FaceSelection::Historical { .. } => false,
                cadmpeg_ir::features::selections::FaceSelection::Generated { .. } => false,
                cadmpeg_ir::features::selections::FaceSelection::HistoricalPartial { .. } => true,
                cadmpeg_ir::features::selections::FaceSelection::Unresolved
                | cadmpeg_ir::features::selections::FaceSelection::Native(_) => true,
            };
            if incomplete {
                face.clone_from(base_face);
            }
        }
        return Ok(());
    }
    inherit_configuration_hole_semantics(definition, base_definition, true)?;

    Ok(())
}

/// Add to a configuration hole state the dependencies of the document hole on
/// the sketches its construction's `DissectableChildren` names, which the
/// state inherits with the construction.
fn inherit_hole_construction_dependencies(
    feature: &mut cadmpeg_ir::features::Feature,
    base: &cadmpeg_ir::features::Feature,
    base_features: &HashMap<&FeatureId, &cadmpeg_ir::features::Feature>,
    native_features: &crate::records::HistoryFeatures<'_>,
) {
    let Some(children) = base.source_properties.get("DissectableChildren") else {
        return;
    };
    let children = children
        .split(',')
        .map(str::trim)
        .filter(|child| !child.is_empty())
        .collect::<Vec<_>>();
    for dependency in &base.dependencies {
        let Some(record) = base_features
            .get(dependency)
            .and_then(|feature| feature.native_ref.as_deref())
            .and_then(|native_ref| native_features.get(native_ref))
        else {
            continue;
        };
        if children.iter().any(|child| {
            *child == record.id
                || child
                    .parse::<u32>()
                    .is_ok_and(|source| record.source_value() == Some(source))
        }) {
            feature.dependencies.insert(dependency.clone());
        }
    }
}

fn inherit_configuration_hole_semantics(
    definition: &mut FeatureDefinition,
    base_definition: &FeatureDefinition,
    inherit_placements: bool,
) -> Result<(), cadmpeg_core::CodecError> {
    let FeatureDefinition::Operation(FeatureOperation::Hole {
        profile,
        profile_filter,
        face,
        direction: _,
        placements,
        shape,
        extent,
        bottom,
        taper_angle,
        allow_multi_profile_faces,
    }) = definition
    else {
        return Ok(());
    };
    let mut construction = shape.construction().clone();
    let mut exit_kind = *shape.exit_kind();
    let mut diameter = shape.diameter();
    let FeatureDefinition::Operation(FeatureOperation::Hole {
        profile: base_profile,
        profile_filter: base_profile_filter,
        face: base_face,
        direction: _,
        placements: base_placements,
        shape: base_shape,
        extent: base_extent,
        bottom: base_bottom,
        taper_angle: base_taper_angle,
        allow_multi_profile_faces: base_allow_multi_profile_faces,
    }) = base_definition
    else {
        return Ok(());
    };
    let base_construction = base_shape.construction();
    let base_exit_kind = base_shape.exit_kind();
    let base_diameter = &base_shape.diameter();
    let missing_construction = diameter.is_none() && extent.is_none();
    let missing_face = face
        .as_ref()
        .is_none_or(|face| !complete_configuration_face_selection(face));
    if missing_face {
        face.clone_from(base_face);
    }
    if profile.is_none() {
        profile.clone_from(base_profile);
    }
    if profile_filter.is_none() {
        profile_filter.clone_from(base_profile_filter);
    }
    if inherit_placements && placements.is_none() {
        if let Some(base_placements) = base_placements {
            *placements = Some(base_placements.clone());
        }
    }
    match (&mut construction, base_construction) {
        (
            cadmpeg_ir::features::holes::HoleConstruction::Form {
                kind,
                specification,
            },
            cadmpeg_ir::features::holes::HoleConstruction::Form {
                kind: base_kind,
                specification: base_specification,
            },
        ) => {
            if missing_construction || kind.is_unresolved() {
                kind.clone_from(base_kind);
            }
            if specification.is_none() {
                specification.clone_from(base_specification);
            }
        }
        (construction, base_construction)
            if missing_construction
                || matches!(
                    &*construction,
                    cadmpeg_ir::features::holes::HoleConstruction::Form { kind, .. }
                        if kind.is_unresolved()
                ) =>
        {
            construction.clone_from(base_construction);
        }
        _ => {}
    }
    if exit_kind.is_none_or(|kind| kind.is_unresolved()) {
        exit_kind.clone_from(base_exit_kind);
    }
    if diameter.is_none() {
        diameter.clone_from(base_diameter);
    }
    if extent
        .as_ref()
        .is_none_or(|extent| matches!(extent, LinearTermination::Unresolved {}))
    {
        extent.clone_from(base_extent);
    }
    if bottom.is_none() {
        bottom.clone_from(base_bottom);
    }
    if taper_angle.is_none() {
        taper_angle.clone_from(base_taper_angle);
    }
    if allow_multi_profile_faces.is_none() {
        allow_multi_profile_faces.clone_from(base_allow_multi_profile_faces);
    }
    *shape = cadmpeg_ir::features::holes::HoleShape::new(construction, exit_kind, diameter)
        .map_err(cadmpeg_core::CodecError::malformed)?;
    Ok(())
}

type ConfigurationPlaneFrame = (Point3, Vector3, Vector3);

const CONFIGURATION_PLANE_FRAME_TOLERANCE: f64 = 1.0e-8;

fn complete_configuration_face_selection(selection: &FaceSelection) -> bool {
    match selection {
        FaceSelection::Faces(faces) | FaceSelection::Resolved { faces, .. } => !faces.is_empty(),
        FaceSelection::Historical { .. } => true,
        FaceSelection::Generated { .. } => true,
        FaceSelection::HistoricalPartial { .. } => false,
        FaceSelection::Unresolved | FaceSelection::Native(_) => false,
    }
}

fn configuration_plane_frame_matches(
    left: ConfigurationPlaneFrame,
    right: ConfigurationPlaneFrame,
) -> bool {
    let same = |left: f64, right: f64| {
        (left - right).abs()
            <= CONFIGURATION_PLANE_FRAME_TOLERANCE * left.abs().max(right.abs()).max(1.0)
    };
    [
        (left.0.x, right.0.x),
        (left.0.y, right.0.y),
        (left.0.z, right.0.z),
        (left.1.x, right.1.x),
        (left.1.y, right.1.y),
        (left.1.z, right.1.z),
        (left.2.x, right.2.x),
        (left.2.y, right.2.y),
        (left.2.z, right.2.z),
    ]
    .into_iter()
    .all(|(left, right)| same(left, right))
}

fn configuration_reference_plane_frame<'features>(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    reference: &'features DatumPlaneReference,
    features: &ConfigurationDefinitions<'features>,
    visiting: &mut HashSet<&'features FeatureId>,
) -> Result<Option<ConfigurationPlaneFrame>, cadmpeg_core::CodecError> {
    match reference {
        DatumPlaneReference::Feature {
            feature: feature_id,
        } => {
            const OPERATION: &str = "resolve SLDPRT configuration datum frame";
            let _depth = ctx.enter_nested(OPERATION)?;
            if visiting.contains(feature_id) {
                return Ok(None);
            }
            visiting.insert(feature_id);
            let Some(definition) = features.get(feature_id).copied() else {
                visiting.remove(feature_id);
                return Ok(None);
            };
            let frame = match definition {
                FeatureDefinition::Operation(FeatureOperation::DatumPrincipalPlane { plane }) => {
                    Some(
                        crate::resolved_features::compact_reference_planes::principal_sketch_frame(
                            *plane,
                        ),
                    )
                }
                FeatureDefinition::Operation(FeatureOperation::DatumPlane { frame }) => {
                    valid_plane_frame(frame.normal().get(), frame.u_axis().get()).then_some((
                        frame.origin().get(),
                        frame.normal().get(),
                        frame.u_axis().get(),
                    ))
                }
                FeatureDefinition::Operation(FeatureOperation::DatumOffsetPlane {
                    reference: Some(reference),
                    distance,
                }) => configuration_reference_plane_frame(ctx, reference, features, visiting)?
                    .and_then(|(origin, normal, u_axis)| {
                        let normal_length = normal.norm();
                        (normal_length.is_finite() && normal_length > f64::EPSILON).then_some((
                            Point3::new(
                                origin.x + normal.x * distance.get() / normal_length,
                                origin.y + normal.y * distance.get() / normal_length,
                                origin.z + normal.z * distance.get() / normal_length,
                            ),
                            normal,
                            u_axis,
                        ))
                    }),
                _ => None,
            };
            visiting.remove(feature_id);
            Ok(frame)
        }
        DatumPlaneReference::ResolvedPlane { frame } => {
            Ok(
                valid_plane_frame(frame.normal().get(), frame.u_axis().get()).then_some((
                    frame.origin().get(),
                    frame.normal().get(),
                    frame.u_axis().get(),
                )),
            )
        }
        DatumPlaneReference::Face { .. } => Ok(None),
    }
}

fn copy_configuration_plane_reference(reference: &DatumPlaneReference) -> DatumPlaneReference {
    match reference {
        DatumPlaneReference::Feature { feature } => DatumPlaneReference::Feature {
            feature: feature.clone(),
        },
        DatumPlaneReference::Face { face } => DatumPlaneReference::Face { face: face.clone() },
        DatumPlaneReference::ResolvedPlane { frame } => {
            DatumPlaneReference::ResolvedPlane { frame: *frame }
        }
    }
}

fn inherit_configuration_reference_plane_definition(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    id: &FeatureId,
    definition: &mut FeatureDefinition,
    dependencies: &mut cadmpeg_ir::features::selections::DistinctMembers<FeatureId>,
    base: &ConfigurationDefinitions<'_>,
) -> Result<(), cadmpeg_core::CodecError> {
    let Some(FeatureDefinition::Operation(FeatureOperation::DatumOffsetPlane {
        reference: Some(base_reference),
        ..
    })) = base.get(id).copied()
    else {
        return Ok(());
    };
    let state_frame = match &*definition {
        FeatureDefinition::Operation(FeatureOperation::DatumOffsetPlane {
            reference: None,
            ..
        }) => None,
        FeatureDefinition::Operation(FeatureOperation::DatumOffsetPlane {
            reference: Some(DatumPlaneReference::ResolvedPlane { frame }),
            ..
        }) if valid_plane_frame(frame.normal().get(), frame.u_axis().get()) => Some((
            frame.origin().get(),
            frame.normal().get(),
            frame.u_axis().get(),
        )),
        _ => return Ok(()),
    };
    let Some(base_frame) =
        configuration_reference_plane_frame(ctx, base_reference, base, &mut HashSet::new())?
    else {
        return Ok(());
    };
    if state_frame.is_some_and(|frame| !configuration_plane_frame_matches(frame, base_frame)) {
        return Ok(());
    }
    let replacement = copy_configuration_plane_reference(base_reference);
    if let DatumPlaneReference::Feature { feature } = &replacement {
        dependencies.insert(feature.clone());
    }
    if let FeatureDefinition::Operation(FeatureOperation::DatumOffsetPlane { reference, .. }) =
        definition
    {
        *reference = Some(replacement);
    }
    Ok(())
}

/// Reuse a document datum reference for an omitted or matching resolved frame.
fn inherit_configuration_reference_plane_semantics(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    features: &mut [cadmpeg_ir::features::Feature],
    base_features: &[cadmpeg_ir::features::Feature],
) -> Result<(), cadmpeg_core::CodecError> {
    let base = configuration_definitions(base_features);
    for feature in features {
        let mut result = Ok(());
        feature.evaluation.edit(|definition, _| {
            result = inherit_configuration_reference_plane_definition(
                ctx,
                &feature.id,
                definition,
                &mut feature.dependencies,
                &base,
            );
        });
        result?;
    }
    Ok(())
}

/// Apply document datum references directly to each matching configuration state.
pub(crate) fn inherit_configuration_reference_plane_states(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    ir: &mut cadmpeg_ir::CadIr,
) -> Result<(), cadmpeg_core::CodecError> {
    let base = configuration_definitions(&ir.model.features);
    for configuration in &mut ir.model.configurations {
        for feature in &ir.model.features {
            let Some(state) = configuration.feature_states.get_mut(&feature.id) else {
                continue;
            };
            inherit_configuration_reference_plane_definition(
                ctx,
                &feature.id,
                &mut state.definition,
                &mut state.dependencies,
                &base,
            )?;
        }
    }
    Ok(())
}

/// The vertices and edges of `bodies`, or of every body without them.
fn configuration_solid(
    ir: &cadmpeg_ir::CadIr,
    bodies: Option<&[cadmpeg_ir::ids::BodyId]>,
) -> crate::resolved_features::stream_readings::SolidEdges {
    let geometry = &ir.geometry;
    let Some(body_ids) = bodies else {
        return crate::resolved_features::stream_readings::SolidEdges::new(
            &geometry.edges,
            &geometry.vertices,
            &geometry.points,
            &geometry.curves,
        );
    };
    let bodies = body_ids.iter().collect::<HashSet<_>>();
    let shells = geometry
        .regions
        .iter()
        .filter(|region| bodies.contains(&region.body))
        .flat_map(cadmpeg_ir::topology::Region::stated_shells)
        .collect::<HashSet<_>>();
    let faces = geometry
        .faces
        .iter()
        .filter(|face| shells.contains(&face.shell))
        .map(|face| &face.id)
        .collect::<HashSet<_>>();
    let loops = geometry
        .loops
        .iter()
        .filter(|face_loop| faces.contains(&face_loop.face))
        .map(|face_loop| &face_loop.id)
        .collect::<HashSet<_>>();
    let edge_ids = geometry
        .coedges
        .iter()
        .filter(|coedge| loops.contains(&coedge.owner_loop))
        .map(|coedge| &coedge.edge)
        .collect::<HashSet<_>>();
    let edges = geometry
        .edges
        .iter()
        .filter(|edge| edge_ids.contains(&edge.id))
        .cloned()
        .collect::<Vec<_>>();
    let vertex_ids = edges
        .iter()
        .filter_map(|edge| edge.ends.as_ref())
        .flat_map(|ends| [&ends.start, &ends.end])
        .collect::<HashSet<_>>();
    let vertices = geometry
        .vertices
        .iter()
        .filter(|vertex| vertex_ids.contains(&vertex.id))
        .cloned()
        .collect::<Vec<_>>();
    crate::resolved_features::stream_readings::SolidEdges::new(
        &edges,
        &vertices,
        &geometry.points,
        &geometry.curves,
    )
}

fn configuration_surface_carriers(
    ir: &cadmpeg_ir::CadIr,
    bodies: Option<&[cadmpeg_ir::ids::BodyId]>,
) -> Vec<cadmpeg_ir::geometry::Surface> {
    let Some(body_ids) = bodies else {
        // Unresolved membership uses every neutral surface carrier.
        let mut surfaces = Vec::new();
        for surface in &ir.geometry.surfaces {
            surfaces.push(surface.clone());
        }
        return surfaces;
    };
    let mut bodies = HashSet::new();
    for id in body_ids {
        bodies.insert(id);
    }
    let mut shells = HashSet::new();
    for region in &ir.geometry.regions {
        if bodies.contains(&region.body) {
            for id in region.stated_shells() {
                shells.insert(id);
            }
        }
    }
    let mut surface_ids = HashSet::new();
    for face in &ir.geometry.faces {
        if shells.contains(&face.shell) {
            surface_ids.insert(&face.surface);
        }
    }
    let mut surfaces = Vec::new();
    for surface in &ir.geometry.surfaces {
        if surface_ids.contains(&surface.id) {
            surfaces.push(surface.clone());
        }
    }
    surfaces
}

/// Relative tolerance of two stored numbers that state one value.
const EPS_CONFIGURATION_DISPLAYED_NUMBER: f64 = 1.0e-9;

/// Keep each configuration's value of a parameter whose bare Keywords number
/// became a length in step with it (`docs/formats/sldprt.md`). A configuration
/// states such a value as a real or integer in the unit the parameter was
/// displayed in. The value is the parameter's length where it is the displayed
/// number, and that number converted to millimetres otherwise.
pub(crate) fn convert_refined_configuration_values(
    read: &mut DesignRead,
    refined: &[crate::pmi::RefinedLength],
) {
    for refined in refined {
        let Some(ParameterValue::Length(length)) = read
            .parameters
            .iter()
            .find(|parameter| parameter.id == refined.parameter)
            .and_then(|parameter| parameter.value.as_ref())
        else {
            continue;
        };
        let length = *length;
        for values in read.values.values_mut() {
            let Some(value) = values.get_mut(&refined.parameter) else {
                continue;
            };
            let number = match &*value {
                ParameterValue::Real(real) => real.get(),
                ParameterValue::Integer(integer) => match exact_integer_f64(*integer) {
                    Some(number) => number,
                    None => continue,
                },
                _ => continue,
            };
            let shown = refined.displayed.number;
            let converted = if (number - shown).abs()
                <= EPS_CONFIGURATION_DISPLAYED_NUMBER * number.abs().max(shown.abs())
            {
                Some(length)
            } else {
                Length::new(number * refined.displayed.mm_per_unit)
            };
            if let Some(converted) = converted {
                *value = ParameterValue::Length(converted);
            }
        }
    }
}

/// Give configuration-local numeric overrides the kind established by their
/// neutral parameter definition and discard incompatible native candidates.
pub(crate) fn align_configuration_parameter_kinds(read: &mut DesignRead) {
    let mut parameter_kinds = HashMap::new();
    for parameter in &read.parameters {
        if let Some(value) = &parameter.value {
            parameter_kinds.insert(&parameter.id, value);
        }
    }
    for (parameter, value) in read.values.values_mut().flatten() {
        let Some(canonical) = parameter_kinds.get(parameter) else {
            continue;
        };
        // The canonical parameter definition declares the kind of each
        // override, and so the quantity family of an untyped real override.
        let aligned = match (&**canonical, &*value) {
            (ParameterValue::Length(_), ParameterValue::Integer(integer)) => {
                exact_integer_f64(*integer)
                    .and_then(Length::new)
                    .map(ParameterValue::Length)
            }
            (ParameterValue::Length(_), ParameterValue::Real(real)) => {
                Some(ParameterValue::Length(Length::from_assigned_real(*real)))
            }
            (ParameterValue::Angle(_), ParameterValue::Integer(integer)) => {
                exact_integer_f64(*integer)
                    .and_then(Angle::new)
                    .map(ParameterValue::Angle)
            }
            (ParameterValue::Angle(_), ParameterValue::Real(real)) => {
                Some(ParameterValue::Angle(Angle::from_assigned_real(*real)))
            }
            (ParameterValue::Real(_), ParameterValue::Integer(integer)) => {
                exact_integer_f64(*integer)
                    .and_then(cadmpeg_ir::scalar::FiniteReal::new)
                    .map(ParameterValue::Real)
            }
            (ParameterValue::Integer(_), ParameterValue::Real(real)) => {
                let real = real.get();
                cadmpeg_core::convert::truncate_f64_to_i64(real).and_then(|integer| {
                    (exact_integer_f64(integer) == Some(real))
                        .then_some(ParameterValue::Integer(integer))
                })
            }
            // Configuration lanes can provisionally classify an untyped scalar
            // as a length. The canonical integer wins only when the values agree.
            (ParameterValue::Integer(expected), ParameterValue::Length(candidate)) => {
                let candidate = candidate.get();

                exact_integer_f64(*expected)
                    .filter(|expected_value| {
                        (candidate - expected_value).abs()
                            <= EPS_CONFIGURATION_ALIGN_CONFIGURATION_PARAMETER_KINDS_E9
                                * candidate.abs().max(expected_value.abs()).max(1.0)
                    })
                    .map(|_| ParameterValue::Integer(*expected))
            }
            _ => None,
        };
        if let Some(aligned) = aligned {
            *value = aligned;
        }
    }
    for values in read.values.values_mut() {
        values.retain(|parameter, value| {
            let Some(canonical) = parameter_kinds.get(parameter) else {
                return true;
            };
            std::mem::discriminant(&**canonical) == std::mem::discriminant(value)
        });
    }
}

/// The first configuration and whether another follows, for one slot key.
#[derive(Clone, Copy)]
struct SlotMatch {
    first: usize,
    unique: bool,
}

/// Configuration positions keyed by an explicit `id` property, and by ordinal
/// for configurations without one.
struct ConfigurationSlots {
    explicit: HashMap<u32, SlotMatch>,
    ordinal: HashMap<u32, SlotMatch>,
}

impl ConfigurationSlots {
    fn new<'a>(slots: impl IntoIterator<Item = (Option<&'a str>, u32)>) -> Self {
        fn note(matches: &mut HashMap<u32, SlotMatch>, key: u32, index: usize) {
            matches
                .entry(key)
                .and_modify(|found| found.unique = false)
                .or_insert(SlotMatch {
                    first: index,
                    unique: true,
                });
        }
        let mut explicit = HashMap::new();
        let mut ordinal = HashMap::new();
        for (index, (id, position)) in slots.into_iter().enumerate() {
            match id.and_then(|value| value.parse::<u32>().ok()) {
                Some(id) => note(&mut explicit, id, index),
                None => note(&mut ordinal, position, index),
            }
        }
        Self { explicit, ordinal }
    }

    /// A slot names the one configuration whose `id` is the slot, or else the
    /// one configuration without an `id` at that ordinal.
    fn index_for_slot(&self, slot_index: u32) -> Option<usize> {
        let found = self
            .explicit
            .get(&slot_index)
            .or_else(|| self.ordinal.get(&slot_index))?;
        found.unique.then_some(found.first)
    }
}

/// The configuration and the lane of each slot that names one of each, as
/// positions in `slots`, the `id` property and the ordinal of each
/// configuration, and in `lanes`.
pub(crate) fn configuration_lane_assignments<'a>(
    slots: impl IntoIterator<Item = (Option<&'a str>, u32)>,
    lanes: &[crate::records::FeatureInputLane],
) -> Vec<(usize, usize)> {
    let mut lanes_by_configuration = BTreeMap::<u32, Vec<usize>>::new();
    for (lane_index, lane) in lanes
        .iter()
        .enumerate()
        .filter(|(_, lane)| configuration_state_lane(lane))
    {
        let Some(slot_index) = lane
            .configuration
            .as_deref()
            .and_then(|value| value.parse::<u32>().ok())
        else {
            continue;
        };
        let indices = lanes_by_configuration.entry(slot_index).or_default();
        indices.push(lane_index);
    }
    let slots = ConfigurationSlots::new(slots);
    let mut result = Vec::new();
    for (slot_index, lane_indices) in lanes_by_configuration {
        let [lane_index] = lane_indices.as_slice() else {
            continue;
        };
        if let Some(configuration_index) = slots.index_for_slot(slot_index) {
            result.push((configuration_index, *lane_index));
        }
    }
    result
}

#[cfg(test)]
fn configuration_index_for_slot(
    configurations: &[cadmpeg_ir::features::parameters::DesignConfiguration],
    slot_index: u32,
) -> Option<usize> {
    let mut explicit = configurations
        .iter()
        .enumerate()
        .filter(|(_, configuration)| {
            configuration
                .properties
                .get("id")
                .and_then(|value| value.parse::<u32>().ok())
                == Some(slot_index)
        })
        .map(|(index, _)| index);
    if let Some(index) = explicit.next() {
        return explicit.next().is_none().then_some(index);
    }
    let mut fallback = configurations
        .iter()
        .enumerate()
        .filter(|(_, configuration)| {
            configuration
                .properties
                .get("id")
                .and_then(|value| value.parse::<u32>().ok())
                .is_none()
                && configuration.ordinal == slot_index
        })
        .map(|(index, _)| index);
    let index = fallback.next()?;
    fallback.next().is_none().then_some(index)
}

pub(crate) fn unresolved_configuration_lanes(
    configurations: &[Configuration],
    lanes: &[crate::records::FeatureInputLane],
) -> usize {
    let assigned_lanes =
        configuration_lane_assignments(configurations.iter().map(Configuration::slot), lanes);
    let mut occurrences = HashMap::<&str, usize>::new();
    for lane in lanes
        .iter()
        .filter(|lane| configuration_state_lane(lane))
        .filter_map(|lane| lane.configuration.as_deref())
    {
        *occurrences.entry(lane).or_default() += 1;
    }
    let mut count = 0;
    for (lane_index, lane) in lanes
        .iter()
        .enumerate()
        .filter(|(_, lane)| configuration_state_lane(lane))
    {
        if lane.configuration.as_deref().is_some_and(|slot| {
            occurrences.get(slot).copied() != Some(1)
                || !assigned_lanes
                    .iter()
                    .any(|(_, assigned)| *assigned == lane_index)
        }) {
            count += 1;
        }
    }
    count
}

fn configuration_state_lane(lane: &crate::records::FeatureInputLane) -> bool {
    !crate::resolved_features::assembly::is_supplemental_config_lane(lane)
}
