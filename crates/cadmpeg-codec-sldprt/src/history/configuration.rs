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
use cadmpeg_ir::design::ids::{ConfigurationId, FeatureId, ParameterId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::{Angle, Length};
use std::collections::{BTreeMap, HashMap, HashSet};

use crate::history::bind::bind_unique_sketch_feature;
use crate::history::literals::valid_plane_frame;
use crate::history::parameters::eval::exact_integer_f64;
use crate::history::parameters::{apply_evaluated_parameters, project_parameters};
use crate::resolved_features::datums::Datums;

const EPS_CONFIGURATION_ALIGN_CONFIGURATION_PARAMETER_KINDS_E9: f64 = 1.0e-9;

/// Which side of the codec drives the history-enrichment prefix.
///
/// The read (decode) path and the write-side reprojections run the same ordered
/// choreography of native-lane enrichments, with one direction-specific step:
/// the read path applies hole-construction enrichment, and the write and
/// configuration-reprojection paths omit it. Any other divergence between the
/// directions lives in the callers, around the shared calls below, not inside
/// this prefix.
#[derive(Clone, Copy)]
pub(crate) enum HistoryEnrichment<'a> {
    /// Decode path: includes `enrich_history_hole_constructions`, and reads
    /// the start objects by the start class tags of the lane walks.
    Read(&'a crate::resolved_features::extrusion_start::WalkedStartTags),
    /// Configuration reprojection: omits hole constructions, and reads the
    /// start objects by the same walked start class tags as the decode path.
    Write(&'a crate::resolved_features::extrusion_start::WalkedStartTags),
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
    mode: HistoryEnrichment<'_>,
    part: PartStatement,
) -> Result<(Datums, Vec<cadmpeg_ir::report::loss::LossNote>), cadmpeg_core::CodecError> {
    let (HistoryEnrichment::Read(walked) | HistoryEnrichment::Write(walked)) = mode;
    crate::resolved_features::terminations::enrich_history_extrusion_terminations(
        ctx, histories, lanes, walked,
    )?;
    let ambiguous_body_features =
        crate::resolved_features::terminations::enrich_history_combine_selections(
            histories, lanes,
        )?;
    let sweep_section_notes =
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
    if matches!(mode, HistoryEnrichment::Read(_)) {
        crate::resolved_features::holes::enrich_history_hole_constructions(histories, lanes);
        crate::resolved_features::holes::enrich_history_cosmetic_thread_diameters(histories, lanes);
    } else {
        crate::resolved_features::holes::
            enrich_history_cosmetic_thread_diameters_without_hole_constructions(histories, lanes, |_, _| {});
    }
    let mut datums = Datums::read(ctx, histories, lanes, part.length_unit)?;
    datums.state_distances(histories);
    crate::pmi::enrich_history_parameters(histories, pmi_dimensions);
    apply_evaluated_parameters(ctx, histories)?;
    datums.place(histories, lanes)?;
    let mut losses = sweep_section_notes;
    if ambiguous_body_features > 0 {
        losses.push(crate::loss::SldprtLossCode::FeatureBodyPathAmbiguous.note(format!(
            "{ambiguous_body_features} feature(s) retain ambiguous compact body-path candidates because a local identifier also spells a complete tagged entry."
        )));
    }
    losses.extend(
        crate::resolved_features::axes::enrich_history_revolution_inputs(
            histories,
            lanes,
            part.version,
        ),
    );
    Ok((datums, losses))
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
        "{unprojected} configuration(s) were left without lane parameter values and datum \
         readings because the configuration pass exceeded the local work cap \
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

/// Read configuration-local parameter values and datums from native lanes.
///
/// Returns the lane observations and the work left at the projection cap.
pub(crate) fn project_configuration_design_states(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    parameters: &[Parameter],
    sources: ConfigurationSources<'_>,
) -> Result<ConfigurationProjection, cadmpeg_core::CodecError> {
    let work_limit =
        configuration_projection_work_limit(sources.configurations.len(), sources.histories);
    project_configuration_design_states_within(ctx, parameters, sources, work_limit)
}

/// What a part states of itself that the history enrichments read.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct PartStatement {
    /// The length unit the part states, in which a bare display reads.
    pub(crate) length_unit: Option<cadmpeg_ir::design::units::UnitSymbol>,
    /// The version of the part (`sldprt.md` §8.2).
    pub(crate) version: Option<u32>,
}

/// The native records a configuration pass projects from.
#[derive(Clone, Copy)]
pub(crate) struct ConfigurationSources<'a> {
    pub(crate) configurations: &'a [Configuration],
    pub(crate) histories: &'a [FeatureHistory],
    pub(crate) lanes: &'a [crate::records::FeatureInputLane],
    pub(crate) pmi_dimensions: &'a [crate::records::PmiDimension],
    pub(crate) part: PartStatement,
    /// The nodes of the histories that every lane enriches.
    pub(crate) nodes: &'a [Node],
    /// The start class tags the lane walks read.
    pub(crate) walked_starts: &'a crate::resolved_features::extrusion_start::WalkedStartTags,
}

fn project_configuration_design_states_within(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    parameters: &[Parameter],
    sources: ConfigurationSources<'_>,
    work_limit: usize,
) -> Result<ConfigurationProjection, cadmpeg_core::CodecError> {
    let ConfigurationSources {
        configurations,
        histories,
        lanes,
        pmi_dimensions,
        part,
        nodes,
        walked_starts,
    } = sources;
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
            HistoryEnrichment::Write(walked_starts),
            part,
        )?;
        let mut configuration_nodes = design_nodes::read(&projection, &datums, scoped_lanes)?;
        inherit_plane_references(&mut configuration_nodes, nodes);
        result.nodes.insert(
            configurations[configuration_index].id.clone(),
            configuration_nodes,
        );
        let id = configurations[configuration_index].id.clone();
        result.datums.push((id, datums));
    }

    Ok(result)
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
                cadmpeg_ir::design::ids::SpatialSketchId::mint(text).ok()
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
            exact: Some(exact),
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
                crate::resolved_features::profiles::CompactSketchEntities {
                    projected: &mut read.sketch_entities,
                    texts: &mut read.sketch_texts,
                },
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
                    texts: &mut read.sketch_texts,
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
        bind_unique_sketch_feature(&mut nodes, &read.sketches, histories);
        crate::resolved_features::component_paths::project_dissected_sketches(
            &mut nodes, histories,
        );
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
        crate::resolved_features::relation_geometry::project_relation_bindings_with_cache(
            ctx,
            &mut read.sketch_constraints,
            &read.sketches,
            &nodes,
            &read.sketch_entities,
            &parameters,
            scoped_cached_lanes,
        )?;
        let sweep_paths = crate::resolved_features::sweeps::sweeps(
            &nodes,
            histories,
            scoped_lanes,
            crate::resolved_features::sweeps::Geometry {
                sketches: &read.sketches,
                entities: &mut read.sketch_entities,
                spatial_entities: &mut read.spatial_sketch_entities,
            },
            &mut losses,
            &|lane| exact.known_tags(lane),
        );
        read.configuration_sweep_paths
            .insert(configuration_id.clone(), sweep_paths);
        read.configuration_nodes.insert(configuration_id, nodes);
    }

    Ok((losses, relation_points))
}

type ConfigurationPlaneFrame = (Point3, Vector3, Vector3);

const CONFIGURATION_PLANE_FRAME_TOLERANCE: f64 = 1.0e-8;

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
