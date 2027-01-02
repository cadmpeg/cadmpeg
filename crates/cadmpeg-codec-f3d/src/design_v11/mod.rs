// SPDX-License-Identifier: Apache-2.0
//! The CADIR v11 design layer of a Fusion design (part 5 of the CADIR v11
//! specification), projected from the decoder's native records and the
//! products and geometry of the model.
//!
//! A Fusion document is one design scope at its root definition, whose
//! timeline holds the features of every component (§5.1). Each timeline record
//! of a Design stream that lists an item is an ordered `Timeline` container,
//! a root of that scope, and each item is one feature of it (§5.2). A design
//! that the document references keeps its own Design streams under an
//! occurrence path and is one scope of its own, at the definition that stands
//! for it; where the decode states no such definition, its timelines are roots
//! of the scope that encloses it. A stream that lists no item states no
//! container.
//!
//! Each planar and spatial sketch is the operation of the feature that owns
//! it (§6.1). A sketch whose owner has no item of a listing timeline
//! takes a place in the history order of the first timeline from the state
//! that its scope tail stores, else the first place with a loss, or is a
//! member of one root unordered `Group` where the document has no timeline; an
//! owner with no stored scope takes the first place; a document whose streams list no item
//! and hold such a sketch, or a construction plane, axis, or point, has a scope whose
//! roots are that group, with its sketches and construction features as
//! members, and whose bodies are unproduced (§5.2, §5.5). A document with
//! neither has no scope.
//!
//! Scope spans use the validator lookup (§5.1) after component settlement;
//! where a scope spans several definitions, each feature names its component.
//! The scope holds the parameters (§5.12) and configurations
//! (§5.11) of its document, and its current state, at the rollback marker of
//! its first timeline, holds the bodies of the definitions it spans. The user
//! parameters and configuration rows of a referenced design without a scope
//! of its own belong to no scope here, and a loss names each of them.

mod bodies;
mod body;
mod boundary_fill;
mod captured_positions;
mod coil;
mod combine_tools;
mod component_mirror;
pub(crate) mod configurations;
mod datum;
mod datum_contexts;
pub(crate) mod derived_bases;
pub(crate) mod derived_context;
mod draft;
mod emboss;
pub(crate) mod exactness;
mod extrude;
pub(crate) mod failed_steps;
mod gaps;
mod grounded;
mod hole;
mod image;
mod input_faces;
pub(crate) mod joint;
mod loft;
pub(crate) mod lost_references;
mod mesh;
mod move_faces;
mod native_values;
mod operation;
mod output_states;
pub(crate) mod parameters;
mod patch;
pub(crate) mod pattern;
mod pattern_layouts;
mod place;
mod primitive;
mod profile_operands;
mod read;
pub(crate) mod records;
mod removed_occurrences;
mod revolve;
mod rib;
mod selections;
mod sheet_metal;
mod sketch;
pub(crate) mod state_picks;
pub(crate) mod state_poses;
pub(crate) mod states;
mod stored;
mod surfaces;
mod sweep;
mod tessellate;
#[cfg(test)]
mod tests;
mod thread;
mod timeline;
mod treatment;

use crate::design::scope_histories::ScopeHistories;
use cadmpeg_f3d_native::history_records::fast_map::{FastMap, FastSet};
use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_core::decode::{DecodeContext, DecodeDepth, Product};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::container::Container;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::evaluation::{CurrentState, EvaluationStatus};
use cadmpeg_ir::design::feature::OperationFamily;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ops::sketch::{RadialMeasure, SketchRelation};
use cadmpeg_ir::design::refs::{Member, Position};
use cadmpeg_ir::design::scope::DesignScope;
use cadmpeg_ir::design::selection::UnresolvedPickReason;
use cadmpeg_ir::ids::{BodyId, ProductDefinitionId};
use cadmpeg_ir::native::unknown::UnknownRecord;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::products::{ProductDefinition, Storage};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::{CadIr, SourceFidelity};

use self::records::Records;
use crate::design::feature_project::linked_items;
use crate::design::features;
use crate::loss::F3dLossCode;
use cadmpeg_f3d_native::records::entity_header::DesignFeatureTimeline;
use cadmpeg_f3d_native::records::feature::derived_base::derived_base_result_scopes;
use cadmpeg_f3d_native::records::feature::owner::DesignScopeOwner;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::feature::scope_joint::ScopeJoint;
use cadmpeg_f3d_native::records::recipes::DesignComponentNamingSpace;
use cadmpeg_f3d_native::records::topology::construction::DesignUnresolvedMemberReason;

fn unresolved_reason(reason: DesignUnresolvedMemberReason) -> UnresolvedPickReason {
    match reason {
        DesignUnresolvedMemberReason::NotFound => UnresolvedPickReason::NotFound,
        DesignUnresolvedMemberReason::ConflictingIdentities => {
            UnresolvedPickReason::ConflictingIdentities
        }
        DesignUnresolvedMemberReason::MultipleCandidates => {
            UnresolvedPickReason::MultipleCandidates
        }
        DesignUnresolvedMemberReason::DifferentEvaluation => {
            UnresolvedPickReason::DifferentEvaluation
        }
    }
}

pub(crate) struct Sources<'a> {
    pub(crate) records: &'a mut Records,
    pub(crate) sketches: &'a mut crate::design::sketches::Sketches,
    pub(crate) parameters: &'a mut Vec<crate::design::parameters::Parameter>,
    pub(crate) body_tails:
        Result<Vec<crate::design::decode::body_reference_tails::TailBodyNodes>, CodecError>,
}

pub(crate) struct Walk<'a> {
    pub(crate) histories: states::HistorySource<'a>,
    pub(crate) scope_histories: &'a ScopeHistories,
    pub(crate) history_owners: &'a HashMap<String, crate::design::components::HistoryPairOwner>,
    pub(crate) fidelity: &'a SourceFidelity,
}

#[derive(Default)]
pub(crate) struct Reads<'a> {
    pub(crate) scope_joints: &'a [ScopeJoint],
    pub(crate) document: Option<Sources<'a>>,
    pub(crate) walk: Option<&'a Walk<'a>>,
    /// The history that each scope of an archive binds, in its root document
    /// and in its members.
    pub(crate) member_scope_histories: Option<&'a ScopeHistories>,
    /// The Design assets of the documents in the container, in lowercase,
    /// where each one is known.
    pub(crate) held_assets: Option<&'a BTreeSet<String>>,
    pub(crate) removed_occurrences:
        Option<&'a crate::design::decode::removed_occurrences::RemovalTargets>,
    pub(crate) history_facts: records::HistoryFacts,
    pub(crate) root_body_tails: &'a [crate::design::decode::body_reference_tails::TailBodyNodes],
    pub(crate) member_body_tails:
        &'a [crate::design::decode::body_reference_tails::TailBodyNodes],
    pub(crate) retain_member_scopes: bool,
    pub(crate) pre_compact:
        Option<fn(NativeToken, &mut CadIr, Option<&mut cadmpeg_ir::annotations::Annotations>)>,
    pub(crate) pre_compact_annotations: Option<&'a mut cadmpeg_ir::annotations::Annotations>,
}

#[derive(Default)]
pub(crate) struct Projected {
    pub(crate) line_endpoints: usize,
    pub(crate) carried: Vec<UnknownRecord>,
    pub(crate) marks: Vec<exactness::Mark>,
    /// The definitions of derive sources whose label is one of several stored
    /// names.
    pub(crate) chosen_names: BTreeSet<cadmpeg_ir::ids::ProductDefinitionId>,
    pub(crate) member_scopes: Vec<(String, states::Scope)>,
    pub(crate) bound_move_faces: BTreeSet<FeatureId>,
    pub(crate) placed_sources: BTreeSet<String>,
    pub(crate) absent_limits: BTreeMap<FeatureId, AbsentLimit>,
    pub(crate) states_omitted: bool,
    pub(crate) modeling_history_omitted: bool,
    /// The root scope whose states were read, with the items that its
    /// operation tables can state the poses of.
    pub(crate) pose_gap: Option<(states::Scope, states::PoseGap)>,
    pub(crate) incomplete: BTreeSet<FeatureId>,
    pub(crate) native_incomplete: BTreeSet<FeatureId>,
    /// The features whose changed bodies the stored states give.
    pub(crate) stated_outputs: StatedOutputs,
    /// The derived base scopes of a decode with modeling history.
    pub(crate) derived_bases: derived_bases::DerivedBases,
    pub(crate) loaded_records: Option<records::Records>,
}

pub(crate) use extrude::absent_limit::{take as take_absent_limits, AbsentLimit};
pub(crate) use output_states::StatedOutputs;
pub(crate) use stored::consumed::{omitted_operands_loss, rewrite_omitted_operands, Restated};

pub(crate) struct RestateState<'a> {
    pub(crate) absent_limits: &'a mut BTreeMap<FeatureId, AbsentLimit>,
    pub(crate) marks: &'a mut Vec<exactness::Mark>,
    pub(crate) incomplete: &'a mut BTreeSet<FeatureId>,
    pub(crate) native_incomplete: &'a mut BTreeSet<FeatureId>,
    pub(crate) cleared: &'a mut BTreeSet<FeatureId>,
}

pub(crate) fn finish_restating(
    records: &records::Records,
    design: &mut cadmpeg_ir::document::Design,
    state: &mut RestateState<'_>,
    restated: Option<&Restated>,
    charge_profiles: bool,
    losses: &mut Vec<LossNote>,
) {
    take_absent_limits(design, state.absent_limits, state.marks, losses);
    if let Some(restated) = restated {
        restated.note(losses, state.incomplete, state.cleared);
    }
    restate_incomplete(
        records,
        design,
        (state.incomplete, state.native_incomplete),
        state.cleared,
        losses,
    );
    body::restate_split_tool_faces(design, losses);
    sketch::restate_derivation_sources(design, losses);
    if charge_profiles {
        crate::design::decode::operands::native_profiles::charge_unheld_profiles(
            &design.features,
            losses,
        );
    }
}

/// Restate `feature.definition-incomplete` in `losses` once pick resolution
/// has stated every native operand field of the features in `cleared`, and
/// remove them from `native_incomplete`. A feature in `incomplete` stays
/// incomplete.
pub(crate) fn restate_incomplete(
    records: &Records,
    design: &cadmpeg_ir::document::Design,
    (incomplete, native_incomplete): (&BTreeSet<FeatureId>, &mut BTreeSet<FeatureId>),
    cleared: &BTreeSet<FeatureId>,
    losses: &mut Vec<LossNote>,
) {
    native_incomplete.retain(|feature| !cleared.contains(feature));
    let kind = F3dLossCode::FeatureDefinitionIncomplete.kind();
    if !losses.iter().any(|note| note.code == kind) {
        return;
    }
    let remaining = native_incomplete.union(incomplete).cloned().collect();
    gaps::restate_definition_incomplete(records, design, &remaining, losses);
}

pub(crate) fn project(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    ir: &mut CadIr,
    depth: DecodeDepth,
    linear_tolerances: &HashMap<String, f64>,
    reads: Reads<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<Projected, CodecError> {
    let Reads {
        scope_joints,
        document,
        walk,
        retain_member_scopes,
        member_scope_histories,
        held_assets,
        removed_occurrences,
        history_facts,
        root_body_tails,
        member_body_tails,
        pre_compact,
        pre_compact_annotations,
    } = reads;
    let (src_records, src_sketches, src_parameters, src_body_tails) = match document {
        Some(sources) => (
            Some(sources.records),
            Some(sources.sketches),
            Some(sources.parameters),
            Some(sources.body_tails),
        ),
        None => (None, None, None, None),
    };
    let merged_document = src_records.is_none();
    let histories = [
        walk.map(|walk| walk.scope_histories),
        member_scope_histories,
    ];
    let mut marks = Vec::new();
    let mut incomplete = BTreeSet::new();
    let mut native_incomplete = BTreeSet::new();
    if depth < DecodeDepth::Design {
        return Ok(Projected::default());
    }
    let mut merged_records: Option<records::Records> = None;
    let records = match (src_records, ir.native.own(token)) {
        (Some(records), _) => records,
        (None, Some(namespace)) => {
            let mut loaded = Records::load(ctx, namespace)?;
            if let Some(targets) = removed_occurrences {
                loaded
                    .removed_occurrences
                    .extend_mapped(targets, str::to_owned)?;
            }
            loaded.attach(history_facts);
            merged_records.insert(loaded)
        }
        (None, None) => return Ok(Projected::default()),
    };
    let history = ctx.depth() < DecodeDepth::Design || ctx.wants(Product::ModelingHistory);
    let derived_bases = if history {
        derived_bases::DerivedBases::new(records)
    } else {
        derived_bases::DerivedBases::default()
    };
    let timelines = &records.design_feature_timelines;
    let scope_records = records.design_parameter_scopes.as_slice();
    let mut ordinals = features::ordinals(scope_records, records.order_records());
    for histories in walk
        .map(|walk| walk.scope_histories)
        .into_iter()
        .chain(member_scope_histories)
    {
        linked_items::release_parts(&mut ordinals, scope_records, |scope| histories.of(scope));
    }
    let linked_features = features::linked_features(scope_records, &ordinals);
    let mut stored = features::read(
        scope_records,
        &ordinals,
        &records.design_sketch_placements,
        &mut Vec::new(),
    );
    joint::motion_suppression(&mut stored, &records.design_joint_motions, losses);
    let merged;
    let sketches = match src_sketches.as_deref() {
        Some(sketches) => sketches,
        None if !history => {
            merged = crate::design::sketches::Sketches::default();
            &merged
        }
        None => {
            merged =
                records.sketches(ctx, &stored, ir.tolerances.linear.get(), linear_tolerances)?;
            &merged
        }
    };
    let mut modeling_history_omitted = !history
        && scope_records.iter().any(|scope| {
            scope.kind() == cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::Sketch
                || operation::family(&scope.kind())
                    == operation::Family::Typed(OperationFamily::Datum)
        });
    let no_history = sketches.planar.is_empty()
        && sketches.spatial.is_empty()
        && timelines
            .iter()
            .all(|timeline| timeline.frame().items().is_empty())
        && !stored.iter().any(sketch::construction);
    if no_history
        && records.design_configurations.is_empty()
        && records.design_parameters.is_empty()
    {
        if history {
            gaps::report(records, &stored, &ir.design, &incomplete, histories, losses);
        }
        losses.extend(joint::unbound(scope_joints, &ir.design.features));
        return Ok(Projected {
            modeling_history_omitted,
            derived_bases,
            ..Projected::default()
        });
    }
    let merged_parameters;
    let stated = match src_parameters.as_deref() {
        Some(parameters) => parameters,
        None => {
            merged_parameters = crate::design::parameters::read(
                &crate::design::parameters::Inputs {
                    parameters: &records.design_parameters,
                    owners: &records.design_parameter_owners,
                    companions: &records.design_parameter_companions,
                    scopes: scope_records,
                    ordinals,
                    annotation_frames: &records.design_dimension_annotation_frames,
                    presentation_frames: &records.design_dimension_presentation_frames,
                },
                &mut Vec::new(),
            );
            &merged_parameters
        }
    };
    let configuration_rows = configurations::rows(records, stated, &stored, losses)?;
    losses.extend(configurations::linked_features_unstated(
        &configuration_rows,
        &linked_features,
    ));
    if no_history {
        if configuration_rows.is_empty() {
            project_parameter_only_scopes(ctx, ir, records, stated, losses)?;
        } else {
            let rows = configuration_rows
                .iter()
                .map(|row| row.id.as_str())
                .collect::<Vec<_>>()
                .join(" ");
            losses.push(
                F3dLossCode::ConfigurationReferencedDesignUnscoped.note(format!(
                    "{} configuration row(s) have no design scope: {rows}",
                    configuration_rows.len()
                )),
            );
        }
        if history {
            gaps::report(records, &stored, &ir.design, &incomplete, histories, losses);
        }
        losses.extend(joint::unbound(scope_joints, &ir.design.features));
        return Ok(Projected {
            modeling_history_omitted,
            derived_bases,
            ..Projected::default()
        });
    }
    if history {
        image::names(
            &mut stored,
            &records.design_canvas_images,
            &records.design_decal_images,
            losses,
        );
    }
    let mut mirrors = component_mirror::Items::new(
        records,
        &ir.model.product_definitions,
        &ir.model.occurrences,
    );
    mirrors.take_positions(
        &mut stored,
        &cadmpeg_f3d_native::records::feature::derived_base::timeline_items(timelines),
    );
    let removal_options = removed_occurrences::options(ir, &records.removed_occurrences);
    let mut documents = timeline::project(
        ctx,
        &stored,
        scope_records,
        timelines,
        timeline::ItemRecords {
            types: &records.design_types,
            removals: Some(&removal_options),
            mirrors: Some(&mirrors),
        },
        &records.design_timeline_groups,
        losses,
    )?;
    if history {
        derived_context::link_items(
            &mut documents,
            &derived_context::index(&records.design_derived_contexts),
            scope_records,
            (&mut marks, &mut incomplete),
            losses,
        );
    }
    let history_of = |id: &str| {
        member_scope_histories
            .and_then(|histories| histories.of(id))
            .or_else(|| walk.and_then(|walk| walk.scope_histories.of(id)))
    };
    let tails_index = StateTailsIndex::new(records);
    losses.extend(tails_index.assumed_results(ctx, history_of));
    let tails = tails_index.tails(history_of);
    let listing = documents.keys().cloned().collect::<BTreeSet<_>>();
    let mut scopes = BTreeMap::new();
    let mut hosted = Vec::new();
    for (prefix, projected) in documents {
        match scope_definition(&ir.model.product_definitions, &prefix) {
            Some(definition) => {
                scopes.insert(prefix, (definition, projected));
            }
            None => hosted.push((prefix, projected)),
        }
    }
    let hosted_prefixes = hosted
        .iter()
        .map(|(prefix, _)| prefix.clone())
        .collect::<BTreeSet<_>>();
    let placers = Placers::new(&ir.model.product_definitions);
    let mut definitions = BTreeMap::new();
    for (prefix, projected) in hosted {
        let enclosing = host(&scopes, &placers, &prefix);
        let (definition, into) = scopes.entry(enclosing).or_insert_with(|| {
            (
                root_definition(&ir.model.product_definitions),
                timeline::Projected::default(),
            )
        });
        definitions.insert(prefix, definition.clone());
        into.containers.extend(projected.containers);
        into.features.extend(projected.features);
        into.items.extend(projected.items);
    }
    let restated = scopes
        .values()
        .flat_map(|(_, projected)| &projected.features)
        .map(|feature| feature.id.clone())
        .collect::<BTreeSet<_>>();
    let listed = sketch::listed(scope_records, &records.design_sketch_placements);
    for (prefix, owners) in sketch::outside(sketches, &stored, &restated, &listing) {
        let enclosing = if scopes.contains_key(&prefix) {
            prefix.clone()
        } else if let Some(definition) = scope_definition(&ir.model.product_definitions, &prefix) {
            scopes.insert(prefix.clone(), (definition, timeline::Projected::default()));
            prefix.clone()
        } else {
            host(&scopes, &placers, &prefix)
        };
        let (_, into) = scopes.entry(enclosing).or_insert_with(|| {
            (
                root_definition(&ir.model.product_definitions),
                timeline::Projected::default(),
            )
        });
        sketch::hold(
            ctx,
            &prefix,
            owners,
            &stored,
            (&tails, &listed),
            into,
            losses,
        )?;
    }
    definitions.extend(
        scopes
            .iter()
            .map(|(prefix, (definition, _))| (prefix.clone(), definition.clone())),
    );
    let owners = stored
        .iter()
        .filter_map(|feature| {
            let owner = owning_definition(
                &ir.model.product_definitions,
                &records.design_component_naming_spaces,
                feature.scope,
            )?;
            Some((feature.id.clone(), owner))
        })
        .chain(mirrors.iter().filter_map(|item| {
            let owner = item.owner(
                &ir.model.product_definitions,
                &records.design_component_naming_spaces,
            )?;
            Some((item.feature(), owner))
        }))
        .collect::<HashMap<_, _>>();
    let unstated = unstated_components(scope_records);
    let mut placement_losses = Vec::new();
    let spanned =
        settle_projected_components(ir, &mut scopes, &owners, &unstated, &mut placement_losses);
    let mut spans = span(&ir.model.product_definitions, &spanned, &scopes);
    restrict_group_spans(
        ir,
        &placers,
        &owners,
        &scopes,
        &mut spans,
        &mut placement_losses,
    );
    let places =
        parameters::owner_places(&records.design_parameter_owners, &records.design_parameters);
    let stated = parameters::with_item_owners(
        stated,
        &places,
        timelines,
        scopes.values().flat_map(|(_, projected)| &projected.items),
    );
    let stated = parameters::with_sketch_owners(
        stated,
        &places,
        &crate::design::parameters::sketch_owners(
            &records.design_parameter_owners,
            &records.design_dimension_annotation_frames,
        ),
        &sketch::owners(
            &records.design_sketch_placements,
            &stored,
            scopes
                .values()
                .flat_map(|(_, projected)| &projected.features),
        ),
    );
    let stated = stated.as_ref();
    let joints = joint_inputs(
        records,
        &ir.model,
        scope_joints,
        stated,
        &places,
        &definitions,
    );
    if !history {
        for (definition, projected) in scopes.values_mut() {
            joint::project(&mut projected.features, definition, &joints, losses);
        }
        losses.extend(joint::unbound(
            scope_joints,
            scopes
                .values()
                .flat_map(|(_, projected)| &projected.features),
        ));
        for (_, projected) in scopes.values_mut() {
            modeling_history_omitted |= projected.retain_assembly();
        }
    }
    let mut scoped_parameters;
    let scoped_configurations;
    {
        let features = scopes
            .values()
            .flat_map(|(_, projected)| &projected.features)
            .map(|feature| feature.id.as_str())
            .collect::<BTreeSet<_>>();
        scoped_parameters = parameters::project(
            stated,
            &places,
            &definitions,
            &hosted_prefixes,
            &features,
            losses,
        );
        if history {
            pattern::type_counts(
                scopes
                    .values()
                    .flat_map(|(_, projected)| &projected.features),
                scope_records,
                &mut scoped_parameters,
                &places,
            );
            pattern::type_sketch_counts(sketches, &mut scoped_parameters, &places);
        }
        scoped_configurations = configurations::project(
            &configuration_rows,
            &definitions,
            &hosted_prefixes,
            &features,
            &scoped_parameters,
            &ir.model.product_definitions,
            losses,
        );
    }
    losses.append(&mut placement_losses);
    if !history {
        let named = scoped_parameters
            .iter()
            .map(|p| &p.scope)
            .chain(scoped_configurations.active.keys())
            .chain(ir.process.setups.iter().map(|setup| &setup.scope))
            .collect::<BTreeSet<_>>();
        for (prefix, (definition, projected)) in scopes {
            if projected.features.is_empty() && !named.contains(&definition) {
                continue;
            }
            ctx.charge_entities(1, "project F3D v11 design scope")?;
            ir.design.scopes.push(DesignScope {
                active_configuration: scoped_configurations.active.get(&definition).cloned(),
                roots: projected.roots(),
                unproduced: spans.remove(&prefix).unwrap_or_default().bodies,
                ..DesignScope::new(definition)
            });
            ir.design.containers.extend(projected.containers);
            ir.design.features.extend(projected.features);
        }
        grounded::state(ir, records, losses);
        let active = scoped_configurations
            .records
            .into_iter()
            .filter(|row| scoped_configurations.active.get(&row.scope) == Some(&row.id))
            .collect::<Vec<_>>();
        ctx.charge_entities(
            cadmpeg_core::decode::u64_from_index(scoped_parameters.len() + active.len()),
            "project F3D v11 parameters and configurations",
        )?;
        ir.design.parameters.extend(scoped_parameters);
        ir.design.configurations.extend(active);
        native_values::project(&mut ir.design.features, &ir.design.parameters, losses);
        return Ok(Projected {
            modeling_history_omitted,
            ..Projected::default()
        });
    }
    let mut incidence =
        sketch::Incidence::from_records(&records.sketch_curve_identities, &records.sketch_points);
    incidence.derive(
        &records.sketch_derivations,
        records
            .sketch_curve_identities
            .iter()
            .map(|curve| (curve.id.as_str(), curve.record_index))
            .chain(
                records
                    .sketch_points
                    .iter()
                    .map(|point| (point.id.as_str(), point.record_index)),
            ),
        losses,
    );
    let sketch_records = sketch::Records::new(sketches, stated, &places, losses);
    let mut sketches = sketch::Sketches::default();
    let placed = stored
        .iter()
        .filter_map(|feature| Some((&feature.id, feature.sketch.as_ref()?)))
        .collect::<sketch::Placed<'_>>();
    let component_places = joint::Places::new(
        &ir.model.product_definitions,
        &ir.model.occurrences,
        &crate::tree::operand_keys::OperandKeys::new(&[], &[], &[]),
    );
    let scope_histories = member_scope_histories.or_else(|| walk.map(|walk| walk.scope_histories));
    let mut index = read::Index::new(
        records,
        &ir.model.assets,
        scope_histories,
        &ir.geometry,
        &ir.design.features,
    );
    let body_tails = match src_body_tails {
        Some(tails) => tails?,
        None => root_body_tails.to_vec(),
    };
    index.mirrors = mirrors.clone();
    index.body_tails = [body_tails.as_slice(), member_body_tails].concat();
    let inserted = merged_document.then(|| combine_tools::Inserted {
        assets: held_assets,
        references: &records.xref_references,
        visibilities: &records.body_visibilities,
        definitions: &ir.model.product_definitions,
        occurrences: &ir.model.occurrences,
        places: &component_places,
        current: scopes
            .iter()
            .filter(|(_, (_, projected))| !projected.containers.is_empty())
            .filter_map(|(prefix, (definition, _))| {
                Some((definition.clone(), spans.get(prefix)?.bodies.clone()))
            })
            .collect(),
    });
    let consumed_bodies = records.design_body_bindings.iter().any(|binding| {
        !binding.consumers.is_empty()
            && cadmpeg_f3d_native::ids::native_stream(binding.id())
                .is_some_and(|stream| cadmpeg_f3d_native::ids::document_prefix(stream).is_empty())
    });
    let operations = features::operations(scope_records, records.order_records());
    let mut root = None;
    let mut member_scopes = Vec::new();
    let mut unwalked = Vec::new();
    let mut projected_features = Vec::new();
    let mut bound_move_faces = BTreeSet::new();
    let mut absent_limits = BTreeMap::new();
    let mut captured = Vec::new();
    let mut stated_sources = sketch::source_picks::StatedSources::default();
    let derivation_sources = sketch::source_picks::SketchSources::new(
        &records.sketch_derivations,
        &records.design_parameter_scopes,
    );
    for (prefix, (definition, mut projected)) in scopes {
        let Span {
            definitions: spanned,
            bodies,
        } = spans.remove(&prefix).unwrap_or_default();
        joint::project(&mut projected.features, &definition, &joints, losses);
        let transfers = place::creations(
            &mut projected.features,
            &projected.containers,
            &projected.items,
            (records, &mirrors),
            &component_places,
            &spanned,
        );
        let bodiless = bodies.is_empty() && !(prefix.is_empty() && consumed_bodies);
        let (current, unproduced) = match projected.containers.first() {
            Some(timeline @ Container::Ordered { id, members, .. }) => {
                let at = timeline
                    .rollback_position()
                    .unwrap_or_else(|| Position::After(Member::Container(id.clone())));
                if !bodiless || (retain_member_scopes && !prefix.is_empty()) {
                    let scope = states::Scope {
                        definition: definition.clone(),
                        at: at.clone(),
                        bodies: bodies.clone(),
                        members: members.clone(),
                        items: std::mem::take(&mut projected.items),
                    };
                    if prefix.is_empty() {
                        root = Some(scope);
                    } else if retain_member_scopes {
                        member_scopes.push((prefix.clone(), scope));
                    }
                }
                let current = (!bodiless || (retain_member_scopes && !prefix.is_empty()))
                    .then(|| CurrentState {
                        bodies: bodies.into_iter().collect(),
                        ..CurrentState::new(at, EvaluationStatus::Current)
                    })
                    .into_iter()
                    .collect();
                (current, BTreeSet::new())
            }
            Some(Container::Unordered { .. } | Container::Unstated { .. }) => (Vec::new(), bodies),
            None => continue,
        };
        let unordered = projected
            .containers
            .iter()
            .filter_map(|container| match container {
                Container::Unordered { members, .. } => Some(members),
                Container::Ordered { .. } | Container::Unstated { .. } => None,
            })
            .flatten()
            .filter_map(|member| match member {
                Member::Feature(feature) => Some(feature.clone()),
                Member::Container(_) => None,
            })
            .collect::<BTreeSet<FeatureId>>();
        let in_scope = scoped_parameters
            .iter()
            .filter(|parameter| parameter.scope == definition)
            .collect::<Vec<_>>();
        let mut scope_sketches = sketch::Sketches::default();
        sketch::project(
            &sketch::Scope {
                ctx,
                placed: &placed,
                records: &sketch_records,
                incidence: &incidence,
                linear: ir.tolerances.linear.get(),
                definition: &definition,
                unordered: &unordered,
                parameters: &in_scope,
            },
            &mut projected.features,
            &mut scope_sketches,
            losses,
        )?;
        let features = projected
            .features
            .iter()
            .map(|feature| feature.id.clone())
            .collect::<BTreeSet<_>>();
        let mut read = read::Read::new(
            &index,
            &scope_sketches,
            &features,
            read::Scope {
                definition: &definition,
                spanned: &spanned,
                definitions: &definitions,
                places: &component_places,
                inserted: inserted.as_ref(),
            },
        );
        read.tolerances = ir.tolerances;
        read.held_assets = held_assets;
        read.order = Some(read::FeatureOrder::new(&projected.containers));
        read.unordered_sketches.extend(
            scope_sketches
                .records
                .iter()
                .filter(|sketch| unordered.contains(&sketch.owner))
                .map(|sketch| sketch.id.clone()),
        );
        read.unordered_profile_entities.extend(
            scope_sketches
                .entities
                .iter()
                .filter(|entity| read.unordered_sketches.contains(&entity.sketch))
                .map(|entity| entity.id.clone()),
        );
        read.member_owners = unstated_member_owners(&projected.features, &owners);
        let components = projected
            .features
            .iter()
            .filter_map(|feature| {
                let component = feature.component.as_ref();
                Some((
                    &feature.id,
                    component.or_else(|| read.member_owners.get(&feature.id))?,
                ))
            })
            .collect::<HashMap<_, _>>();
        let source_picks =
            sketch::source_picks::SourcePicks::new(&derivation_sources, &read, &components);
        read.sketch_components
            .extend(scope_sketches.records.iter().filter_map(|sketch| {
                let component = *components.get(&sketch.owner)?;
                Some((sketch.id.clone(), component.clone()))
            }));
        read.sketch_owner_components = scope_sketches
            .records
            .iter()
            .map(|sketch| &sketch.owner)
            .chain(scope_sketches.spatial.iter().map(|sketch| &sketch.owner))
            .filter_map(|owner| Some((owner.clone(), (*components.get(owner)?).clone())))
            .collect();
        let operation_parameters = in_scope
            .iter()
            .copied()
            .filter(|parameter| {
                let record = parameter.native_ref.as_ref();
                let place = record.and_then(|id| places.get(id.as_str()));
                place.is_none_or(|place| {
                    !operations.contains_key(&(place.list.0.as_str(), place.list.1))
                })
            })
            .collect::<Vec<_>>();
        let body_projected = body::project(
            ctx,
            &mut projected.features,
            &read,
            body::Inputs {
                parameters: &operation_parameters,
                scopes: scope_records,
                places: &places,
                transfers: &transfers,
            },
            losses,
        )?;
        marks.extend(body_projected.marks);
        incomplete.extend(body_projected.incomplete);
        native_incomplete.extend(body_projected.native);
        bound_move_faces.extend(body_projected.bound_move_faces);
        absent_limits.extend(body_projected.absent_limits);
        captured.extend(body_projected.captured);
        source_picks.state(&mut scope_sketches, &mut stated_sources, &mut marks);
        sketches.append(scope_sketches);
        sketches.append(body_projected.sketches);
        ctx.charge_entities(1, "project F3D v11 design scope")?;
        ir.design.scopes.push(DesignScope {
            active_configuration: scoped_configurations.active.get(&definition).cloned(),
            roots: projected.roots(),
            current,
            unproduced,
            ..DesignScope::new(definition.clone())
        });
        let first_container = ir.design.containers.len();
        ir.design.containers.extend(projected.containers);
        projected_features.extend(projected.features);
        if records.stored_histories {
            unwalked.push((
                definition,
                prefix,
                bodiless,
                first_container..ir.design.containers.len(),
            ));
        }
    }
    if !captured.is_empty() {
        let targets = grounded::Targets::new(
            &ir.model.product_definitions,
            &ir.model.occurrences,
            records,
        );
        captured_positions::state(ctx, &captured, &targets, &mut projected_features, losses);
    }
    place::names(
        &mut projected_features,
        &ir.model.occurrences,
        &ir.model.product_definitions,
        records,
        losses,
    );
    ir.design.features.extend(projected_features);
    let chosen_names = derived_context::define(ctx, ir, &records.design_derived_contexts, losses)?;
    losses.extend(joint::unbound(scope_joints, &ir.design.features));
    grounded::state(ir, records, losses);
    ctx.charge_entities(
        u64::try_from(scoped_parameters.len() + scoped_configurations.records.len())
            .map_err(|_| CodecError::malformed("F3D v11 design record count exceeds u64"))?,
        "project F3D v11 parameters and configurations",
    )?;
    ctx.charge_entities(
        u64::try_from(
            sketches.records.len()
                + sketches.entities.len()
                + sketches.constraints.len()
                + sketches.spatial.len()
                + sketches.spatial_entities.len()
                + sketches.spatial_constraints.len()
                + sketches.parameters.len(),
        )
        .map_err(|_| CodecError::malformed("F3D v11 sketch record count exceeds u64"))?,
        "project F3D v11 sketches",
    )?;
    ir.design.sketches.extend(sketches.records);
    ir.design.sketch_entities.extend(sketches.entities);
    ir.design.sketch_constraints.extend(sketches.constraints);
    ir.design.spatial_sketches.extend(sketches.spatial);
    ir.design
        .spatial_sketch_entities
        .extend(sketches.spatial_entities);
    ir.design
        .spatial_sketch_constraints
        .extend(sketches.spatial_constraints);
    losses.extend(stated_sources.losses());
    if stated_sources.has_datum() {
        sketch::restate_derivation_sources(&ir.design, losses);
    }
    let placed_sources = stated_sources.into_placed();
    let diameter = |measure: &RadialMeasure, value: &Dimension<_>| match (measure, value) {
        (
            RadialMeasure::Diameter,
            Dimension::Parameter(parameter) | Dimension::Negated(parameter),
        ) => Some(parameter.clone()),
        _ => None,
    };
    let planar = ir
        .design
        .sketch_constraints
        .iter()
        .filter_map(|constraint| match &constraint.relation {
            SketchRelation::Radial { measure, value, .. } => diameter(measure, value),
            _ => None,
        });
    let spatial = ir
        .design
        .spatial_sketch_constraints
        .iter()
        .filter_map(|constraint| match &constraint.relation {
            SketchRelation::Radial { measure, value, .. } => diameter(measure, value),
            _ => None,
        });
    let diameter_parameters = planar.chain(spatial).collect::<BTreeSet<_>>();
    for parameter in &mut scoped_parameters {
        if diameter_parameters.contains(&parameter.id) {
            parameter.display = None;
        }
    }
    ir.design.parameters.extend(scoped_parameters);
    ir.design.parameters.extend(sketches.parameters);
    ir.design
        .configurations
        .extend(scoped_configurations.records);
    configurations::occurrences::state(
        &mut ir.design,
        &ir.model.occurrences,
        scope_records,
        &records.design_component_occurrences,
        &records.xref_references,
        losses,
    );
    ir.design.sheet_metal_rules = sheet_metal::rules(ctx, records, &definitions, losses)?;
    losses.extend(
        cadmpeg_ir::design::ops::sheet_metal::refuse_k_factors_outside_sheet(
            &mut ir.design.sheet_metal_rules,
            &ir.design.parameters,
        )
        .into_iter()
        .map(|refused| F3dLossCode::SheetMetalRuleControlsNative.note(refused)),
    );
    thread::unowned(&ir.design.features, scope_records, losses);
    native_values::project(&mut ir.design.features, &ir.design.parameters, losses);
    let reported = incomplete
        .union(&native_incomplete)
        .cloned()
        .collect::<BTreeSet<_>>();
    stored.retain(|feature| mirrors.of_step(feature.scope).is_none());
    gaps::report(records, &stored, &ir.design, &reported, histories, losses);
    for (definition, prefix, bodiless, range) in unwalked {
        if retain_member_scopes
            && member_scopes
                .iter()
                .any(|(_, scope)| scope.definition == definition)
        {
            unread_scope(
                ir,
                &definition,
                "",
                false,
                &ir.design.containers[range],
                losses,
            );
            continue;
        }
        unread_scope(
            ir,
            &definition,
            &prefix,
            bodiless,
            &ir.design.containers[range],
            losses,
        );
    }
    let mut carried = Vec::new();
    let mut projected_ends = 0;
    let mut states_omitted = false;
    let mut pose_gap = None;
    let mut stated_outputs = StatedOutputs::default();
    match (root, walk) {
        (Some(root), walk) if !ctx.wants(Product::StoredStates) => {
            states_omitted = records.stored_histories;
            let empty_histories = ScopeHistories::default();
            let empty_consumed = BTreeMap::new();
            let empty_working = BTreeSet::new();
            let mut cleared = state_picks::resolve(
                ir,
                records,
                &state_picks::ScopePickRequest {
                    scope_definition: &root.definition,
                    inputs: state_picks::Inputs {
                        scope_histories: walk
                            .map(|walk| walk.scope_histories)
                            .or(member_scope_histories)
                            .unwrap_or(&empty_histories),
                        body_tails: &body_tails,
                        bound_move_faces: &bound_move_faces,
                    },
                    head_consumed: &empty_consumed,
                    head_working: &empty_working,
                    placed_sources: &placed_sources,
                },
                &ctx.policy().limits,
                &mut marks,
                losses,
            )?;
            finish_restating(
                records,
                &mut ir.design,
                &mut RestateState {
                    absent_limits: &mut absent_limits,
                    marks: &mut marks,
                    incomplete: &mut incomplete,
                    native_incomplete: &mut native_incomplete,
                    cleared: &mut cleared,
                },
                None,
                !retain_member_scopes,
                losses,
            );
            extrude::resolve_symmetric_measures(
                ir,
                records,
                Some(&root.definition),
                &ctx.policy().limits,
                &mut marks,
                losses,
            );
        }
        (Some(root), Some(walk)) => {
            drop(tails);
            if !retain_member_scopes {
                drop_pre_state_records(records);
            }
            if let Some(sketches) = src_sketches {
                *sketches = crate::design::sketches::Sketches::default();
            }
            if let Some(parameters) = src_parameters {
                parameters.clear();
                parameters.shrink_to_fit();
            }
            if let Some(compact) = pre_compact {
                compact(token, ir, pre_compact_annotations);
            }
            let tails = StateTailsIndex::new(records).tails(history_of);
            let projection =
                states::project(ctx, token, ir, (records, walk), &root, &tails, losses)?;
            (carried, projected_ends) = (projection.carried, projection.projected_ends);
            marks.extend(projection.marks);
            stated_outputs = projection.stated_outputs;
            let mut cleared = state_picks::resolve(
                ir,
                records,
                &state_picks::ScopePickRequest {
                    scope_definition: &root.definition,
                    inputs: state_picks::Inputs {
                        scope_histories: walk.scope_histories,
                        body_tails: &body_tails,
                        bound_move_faces: &bound_move_faces,
                    },
                    head_consumed: &projection.head_consumed,
                    head_working: &projection.head_working,
                    placed_sources: &placed_sources,
                },
                &ctx.policy().limits,
                &mut marks,
                losses,
            )?;
            finish_restating(
                records,
                &mut ir.design,
                &mut RestateState {
                    absent_limits: &mut absent_limits,
                    marks: &mut marks,
                    incomplete: &mut incomplete,
                    native_incomplete: &mut native_incomplete,
                    cleared: &mut cleared,
                },
                Some(&projection.restated),
                !retain_member_scopes,
                losses,
            );
            extrude::resolve_symmetric_measures(
                ir,
                records,
                Some(&root.definition),
                &ctx.policy().limits,
                &mut marks,
                losses,
            );
            pose_gap = projection.pose_gap.map(|gap| (root, gap));
        }
        (Some(root), None) if records.stored_histories => {
            losses.push(F3dLossCode::HistoryStatesUnread.note(format!(
                "scope {}: the states after its timeline items are not stated: the ASM histories of the root document are not read.",
                root.definition
            )));
        }
        _ => {}
    }
    if !retain_member_scopes {
        if ctx.wants(Product::StoredStates) {
            lost_references::charge(
                ctx,
                &records.lost_references,
                &bound_move_faces,
                &ir.design.features,
                losses,
            )?;
            failed_steps::charge(&records.failed_steps, &ir.design.features, losses);
        }
        mark_incomplete_scopes(ir, losses);
    }
    Ok(Projected {
        line_endpoints: projected_ends,
        carried,
        marks,
        chosen_names,
        member_scopes,
        bound_move_faces,
        placed_sources,
        absent_limits,
        states_omitted,
        modeling_history_omitted,
        pose_gap,
        incomplete,
        native_incomplete,
        stated_outputs,
        derived_bases,
        loaded_records: merged_records
            .filter(|_| retain_member_scopes)
            .map(Records::without_histories),
    })
}

fn drop_pre_state_records(records: &mut Records) {
    const PARALLEL_DROP_MIN_RECORDS: usize = 4096;

    let workers = cadmpeg_core::parallelism();
    let many_records = [
        records.design_new_components.len(),
        records.design_timeline_groups.len(),
        records.design_types.len(),
        records.design_parameter_owners.len(),
        records.design_parameters.len(),
        records.design_dimension_annotation_frames.len(),
        records.design_dimension_presentation_frames.len(),
        records.design_face_source_groups.len(),
        records.design_profile_curve_selections.len(),
        records.design_fillet_radius_groups.len(),
        records.design_placement_constructions.len(),
        records.design_sketch_placements.len(),
        records.sketch_curve_identities.len(),
        records.sketch_points.len(),
        records.sketch_texts.len(),
        records.sketch_surfaces.len(),
        records.sketch_relations.len(),
        records.design_parameter_companions.len(),
        records.design_dimension_locus_groups.len(),
        records.design_dimension_recipe_records.len(),
        records.design_sheet_metal_settings.len(),
        records.design_joint_motions.len(),
        records.design_canvas_images.len(),
        records.design_decal_images.len(),
        records.design_mesh_features.len(),
        records.design_inline_meshes.len(),
        records.xref_references.len(),
        records.body_visibilities.len(),
        records.design_configurations.len(),
    ]
    .into_iter()
    .try_fold(0_usize, usize::checked_add)
    .is_none_or(|total| total >= PARALLEL_DROP_MIN_RECORDS);

    let v01 = std::mem::take(&mut records.design_new_components);
    let v02 = std::mem::take(&mut records.design_timeline_groups);
    let v03 = std::mem::take(&mut records.design_types);
    let v04 = std::mem::take(&mut records.design_parameter_owners);
    let v05 = std::mem::take(&mut records.design_parameters);
    let v06 = std::mem::take(&mut records.design_dimension_annotation_frames);
    let v07 = std::mem::take(&mut records.design_dimension_presentation_frames);
    let v08 = std::mem::take(&mut records.design_face_source_groups);
    let v09 = std::mem::take(&mut records.design_profile_curve_selections);
    let v10 = std::mem::take(&mut records.design_fillet_radius_groups);
    let v11 = std::mem::take(&mut records.design_placement_constructions);
    let v12 = std::mem::take(&mut records.design_sketch_placements);
    let v13 = std::mem::take(&mut records.sketch_curve_identities);
    let v14 = std::mem::take(&mut records.sketch_points);
    let v15 = std::mem::take(&mut records.sketch_texts);
    let v16 = std::mem::take(&mut records.sketch_surfaces);
    let v17 = std::mem::take(&mut records.sketch_relations);
    let v18 = std::mem::take(&mut records.design_parameter_companions);
    let v19 = std::mem::take(&mut records.design_dimension_locus_groups);
    let v20 = std::mem::take(&mut records.design_dimension_recipe_records);
    let v21 = std::mem::take(&mut records.design_sheet_metal_settings);
    let v22 = std::mem::take(&mut records.design_joint_motions);
    let v23 = std::mem::take(&mut records.design_canvas_images);
    let v24 = std::mem::take(&mut records.design_decal_images);
    let v25 = std::mem::take(&mut records.design_mesh_features);
    let v26 = std::mem::take(&mut records.design_inline_meshes);
    let v27 = std::mem::take(&mut records.xref_references);
    let v28 = std::mem::take(&mut records.body_visibilities);
    let v29 = std::mem::take(&mut records.design_dimension_locus_pairs);
    let v30 = std::mem::take(&mut records.design_dimension_null_locus_pairs);
    let v31 = std::mem::take(&mut records.design_configurations);

    if workers <= 1 || cfg!(target_arch = "wasm32") || !many_records {
        drop((
            v01, v02, v03, v04, v05, v06, v07, v08, v09, v10, v11, v12, v13, v14, v15, v16,
        ));
        drop((
            v17, v18, v19, v20, v21, v22, v23, v24, v25, v26, v27, v28, v29, v30, v31,
        ));
        return;
    }

    let buckets: Vec<Box<dyn FnOnce() + Send>> = vec![
        Box::new(move || drop((v13, v14, v15, v16, v17))),
        Box::new(move || drop((v04, v05, v06, v07, v18, v19, v20, v29, v30))),
        Box::new(move || drop((v08, v09, v10, v11, v12, v03))),
        Box::new(move || {
            drop((v01, v02, v21, v22, v23, v24, v25, v26, v27, v28, v31));
        }),
    ];
    cadmpeg_core::parallelism::Schedule::at_once(workers).map_owned(buckets, |task| task());
}

pub(crate) fn mark_incomplete_scopes(ir: &mut CadIr, losses: &mut Vec<LossNote>) {
    if !ir
        .design
        .scopes
        .iter()
        .any(|scope| scope.unstated.is_none())
    {
        return;
    }
    let unplaced = ir
        .unplaced_bodies_of_scopes()
        .into_iter()
        .zip(&ir.design.scopes)
        .map(|(bodies, scope)| {
            if scope.unstated.is_none() {
                bodies.into_iter().cloned().collect::<Vec<_>>()
            } else {
                Vec::new()
            }
        })
        .collect::<Vec<_>>();
    for (scope, missing) in ir.design.scopes.iter_mut().zip(unplaced) {
        if !missing.is_empty() && scope.unstated.is_none() {
            scope.unstated = Some(cadmpeg_ir::topology::Unstated::Members);
            losses.push(F3dLossCode::HistoryStatesUnread.note(format!(
                "scope {}: the stored states do not establish production of bodies {}.",
                scope.definition,
                states::join(missing.iter().map(BodyId::as_str))
            )));
        }
    }
}

/// What gives the stored history tail of each design scope record. The state of
/// a hole is that of its one adjacent thread of the same bodies, where that
/// thread is no timeline item, and the state
/// of the first scope of a derive operation of several scopes is that of the
/// last of them (§3.1), where both scopes bind one ASM history.
pub(crate) struct StateTailsIndex<'a> {
    derived: HashMap<(&'a str, u32), &'a DesignParameterScope>,
    thread_results: FastMap<(&'a str, u32), &'a DesignParameterScope>,
    entries: Vec<(&'a str, u32, &'a DesignParameterScope)>,
    timelines: &'a [DesignFeatureTimeline],
    contexts: states::Tails<'a>,
    operations: features::Operations<'a>,
}

fn unlinked_derive_tails(
    timelines: &[DesignFeatureTimeline],
) -> impl Iterator<Item = ((&str, u64), states::Tail<'_>)> {
    timelines.iter().flat_map(|timeline| {
        let stream = cadmpeg_f3d_native::ids::native_stream(timeline.id())
            .unwrap_or(cadmpeg_f3d_native::ids::DEFAULT_STREAM);
        timeline.unlinked_derives().map(move |record| {
            (
                (stream, record),
                states::Tail {
                    state: None,
                    previous: None,
                    flags: None,
                    history: None,
                    linked: &[],
                },
            )
        })
    })
}

impl<'a> StateTailsIndex<'a> {
    pub(crate) fn new(records: &'a Records) -> Self {
        let derived =
            derived_base_result_scopes(&records.design_parameter_scopes, records.order_records());
        let mut entries = Vec::with_capacity(records.design_parameter_scopes.len());
        let mut threads_by_hole: HashMap<(&'a str, u32), Option<&'a DesignParameterScope>> =
            HashMap::default();
        for scope in &records.design_parameter_scopes {
            if let Some(stream) = cadmpeg_f3d_native::ids::native_stream(&scope.id) {
                entries.push((stream, scope.record_index, scope));
                if let Some(hole_ref) = scope
                    .thread_construction()
                    .and_then(|stored| stored.form.hole_reference())
                {
                    let key = (stream, hole_ref.value.get());
                    cadmpeg_core::decode::insert_unique(&mut threads_by_hole, key, scope);
                }
            }
        }
        // A thread that is a timeline item has its own state in the walk.
        let items = records
            .design_feature_timelines
            .iter()
            .flat_map(|timeline| {
                let stream = cadmpeg_f3d_native::ids::native_stream(timeline.id())
                    .unwrap_or(cadmpeg_f3d_native::ids::DEFAULT_STREAM);
                let items = timeline.frame().items().iter();
                items.map(move |item| (stream, item.value))
            });
        let items = items.collect::<FastSet<_>>();
        let mut thread_results = FastMap::default();
        for &(stream, record_index, scope) in &entries {
            if scope.kind() != cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::Hole
            {
                continue;
            }
            let Some(Some(thread)) = threads_by_hole.get(&(stream, record_index)) else {
                continue;
            };
            let listed = items.contains(&(stream, u64::from(thread.record_index)));
            if !listed && thread::continues(scope, thread) {
                thread_results.insert((stream, record_index), *thread);
            }
        }
        Self {
            derived,
            thread_results,
            entries,
            contexts: unlinked_derive_tails(&records.design_feature_timelines).collect(),
            timelines: &records.design_feature_timelines,
            operations: features::operations(
                &records.design_parameter_scopes,
                records.order_records(),
            ),
        }
    }

    /// The loss that names holes whose state is that of their thread by an
    /// assumption: no result body of the two is current, and no linked-scope
    /// entry that is read names the thread. A hole without a result has no such
    /// state.
    fn assumed_results<'h>(
        &self,
        ctx: &DecodeContext<'_>,
        history_of: impl Fn(&str) -> Option<&'h str>,
    ) -> Option<LossNote> {
        if !ctx.wants(Product::StoredStates) {
            return None;
        }
        let linked = self.entries.iter().flat_map(|(stream, _, scope)| {
            let records = scope.linked_scopes.iter();
            records.map(move |record| (*stream, *record))
        });
        let linked = linked.collect::<FastSet<_>>();
        let assumed = self.entries.iter().filter_map(|&(stream, record, scope)| {
            let thread = self.thread_results.get(&(stream, record))?;
            let history = history_of(&scope.id)?;
            let is_assumed = scope.output_bodies.is_empty()
                && scope.tail_flags.is_none_or(|flags| !flags.no_result)
                && !linked.contains(&(stream, thread.record_index))
                && history_of(&thread.id) == Some(history);
            is_assumed.then_some(scope.id.as_str())
        });
        let holes = assumed.collect::<crate::loss::named_records::NamedRecords>();
        F3dLossCode::HistoryHoleThreadStateAssumed.note_records_if_any(
                &holes,
                "Hole scope(s) have no current result body, and no linked-scope entry that the decoder reads names their Thread. The state after such a Hole is assumed to be the state after its Thread.",
            )
    }

    pub(crate) fn tails<'h: 'a>(
        &self,
        history_of: impl Fn(&str) -> Option<&'h str>,
    ) -> states::Tails<'a> {
        let mut out = self.contexts.clone();
        out.reserve(self.entries.len());
        for &(stream, record_index, scope) in &self.entries {
            let key = (stream, u64::from(record_index));
            let history = history_of(&scope.id);
            let result = self
                .thread_results
                .get(&(stream, record_index))
                .filter(|result| history.is_some() && history_of(&result.id) == history)
                .or_else(|| {
                    self.derived.get(&(stream, record_index)).filter(|result| {
                        match (history, history_of(&result.id)) {
                            (Some(first), Some(last)) => first == last,
                            _ => true,
                        }
                    })
                })
                .copied()
                .unwrap_or(scope);
            out.insert(
                key,
                states::Tail {
                    state: result.history_state_id(),
                    previous: scope.previous_history_state_id(),
                    flags: scope.tail_flags,
                    history,
                    linked: &scope.linked_scopes,
                },
            );
        }
        for (stream, record_index, item) in &self.entries {
            let Some(operation) = self.operations.get(&(*stream, *record_index)) else {
                continue;
            };
            if let Some(tail) = out.get_mut(&(*stream, u64::from(operation.record_index))) {
                tail.linked = &item.linked_scopes;
            }
        }
        paste_tails(self.timelines, &mut out);
        out
    }
}

fn paste_tails<'a>(timelines: &'a [DesignFeatureTimeline], tails: &mut states::Tails<'a>) {
    for timeline in timelines {
        let Some(stream) = cadmpeg_f3d_native::ids::native_stream(timeline.id()) else {
            continue;
        };
        for paste in timeline.pastes() {
            let item = (stream, paste.record_index);
            let own = tails.get(&item).copied();
            let flags = own
                .and_then(|own| own.flags)
                .or_else(|| timeline.item_tail(paste.record_index).copied());
            if flags.is_some_and(|flags| flags.no_result) {
                continue;
            }
            let stated = tails
                .get(&(stream, paste.scope_record_index))
                .copied()
                .filter(|scope| {
                    scope.state.is_some() && !scope.flags.is_some_and(|flags| flags.no_result)
                });
            let Some(scope) = stated.filter(|_| own.is_none_or(|own| own.state.is_none())) else {
                continue;
            };
            let linked = own.map_or(scope.linked, |own| own.linked);
            tails.insert(item, states::Tail { linked, ..scope });
        }
    }
}

fn unread_scope(
    ir: &CadIr,
    definition: &ProductDefinitionId,
    prefix: &str,
    bodiless: bool,
    containers: &[Container],
    losses: &mut Vec<LossNote>,
) {
    let first_reason = if !prefix.is_empty() {
        Some("its timeline lies in a document other than the root")
    } else if bodiless {
        Some("it has no current body")
    } else {
        None
    };
    let configuration = states::configuration(ir, definition);
    let mut later = BTreeSet::new();
    for (index, container) in containers.iter().enumerate() {
        if index == 0 && first_reason.is_none() {
            continue;
        }
        let Container::Ordered { members, .. } = container else {
            continue;
        };
        let built = container.built().unwrap_or(members);
        let mut features = built.iter().filter_map(|member| {
            let Member::Feature(feature) = member else {
                return None;
            };
            let stateless = configuration.is_ok_and(|configuration| {
                states::eligibility(ir, feature, configuration)
                    .is_ok_and(|(stateless, _)| stateless)
            });
            (!stateless).then_some(feature.as_str())
        });
        if index == 0 {
            if let Some(reason) = first_reason.filter(|_| features.next().is_some()) {
                losses.push(F3dLossCode::HistoryStatesUnread.note(format!(
                    "scope {definition}: the states after its timeline items are not stated: {reason}."
                )));
            }
        } else {
            later.extend(features);
        }
    }
    if !later.is_empty() {
        losses.push(F3dLossCode::HistoryStateUnread.note(format!(
            "scope {definition}: the states after features {} are not stated: they lie in a timeline after the first of the scope.",
            states::join(later)
        )));
    }
}

fn joint_inputs<'a>(
    records: &'a Records,
    model: &'a cadmpeg_ir::document::Model,
    joints: &'a [ScopeJoint],
    stated: &'a [crate::design::parameters::Parameter],
    places: &'a HashMap<String, parameters::OwnerPlace>,
    definitions: &'a BTreeMap<String, ProductDefinitionId>,
) -> joint::Inputs<'a> {
    let scopes = records.design_parameter_scopes.as_slice();
    let joined = joints
        .iter()
        .map(|joint| joint.scope.as_str())
        .collect::<BTreeSet<_>>();
    let sources = scopes
        .iter()
        .filter(|scope| joined.contains(scope.id.as_str()))
        .filter_map(|scope| {
            let stream = cadmpeg_f3d_native::ids::native_stream(&scope.id)?;
            let rigid = crate::design::assembly::rigid_as_built_kind(
                scope,
                crate::design::decode::joint_motion::joint_record_version(
                    scope,
                    &records.design_types,
                ),
            );
            let group = rigid.is_some_and(crate::design::assembly::RigidAsBuilt::is_group);
            let motions = crate::design::assembly::scope_joint_motions(
                scope,
                stream,
                &records.design_joint_motions,
            );
            Some((
                scope.id.as_str(),
                joint::Source {
                    owner: owning_definition(
                        &model.product_definitions,
                        &records.design_component_naming_spaces,
                        scope,
                    )
                    .and_then(|owner| {
                        model
                            .product_definitions
                            .iter()
                            .map(|definition| &definition.id)
                            .find(|definition| **definition == owner)
                    }),
                    as_built: !group
                        && scope.kind()
                            == cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::AsBuilt,
                    group,
                    rigid,
                    additional_members: scope
                        .assembly_alignment()
                        .map_or(&[], |alignment| alignment.additional_members.as_slice()),
                    motion: match motions.as_slice() {
                        [motion] => Some(*motion),
                        _ => None,
                    },
                    ambiguous: motions.len() > 1,
                },
            ))
        })
        .collect();
    joint::Inputs::new(
        joints,
        sources,
        joint::Places::new(
            &model.product_definitions,
            &model.occurrences,
            &crate::tree::operand_keys::OperandKeys::new(
                &records.design_component_occurrences,
                &records.xref_references,
                scopes,
            )
            .among(&model.occurrences),
        ),
    )
    .with_geometric_relationships(joint::GeometricInputs::new(
        scopes,
        &records.xref_references,
        &records.design_component_occurrences,
        model,
        stated,
        places,
        definitions,
    ))
}

const SETTLE_ROUNDS: usize = 4;

fn is_of_member(feature: &cadmpeg_ir::design::feature::Feature) -> bool {
    feature
        .native_ref
        .as_ref()
        .map(cadmpeg_ir::ids::Identity::as_str)
        .and_then(cadmpeg_f3d_native::ids::native_stream)
        .is_some_and(|stream| !cadmpeg_f3d_native::ids::document_prefix(stream).is_empty())
}

/// The model owner of each feature of an archive member that states no component.
fn unstated_member_owners(
    features: &[cadmpeg_ir::design::feature::Feature],
    owners: &HashMap<FeatureId, ProductDefinitionId>,
) -> HashMap<FeatureId, ProductDefinitionId> {
    features
        .iter()
        .filter(|feature| feature.component.is_none() && is_of_member(feature))
        .filter_map(|feature| Some((feature.id.clone(), owners.get(&feature.id)?.clone())))
        .collect()
}

fn member_component(
    feature: &cadmpeg_ir::design::feature::Feature,
    owner: &ProductDefinitionId,
) -> Option<ProductDefinitionId> {
    feature
        .native_ref
        .as_ref()
        .map(cadmpeg_ir::ids::Identity::as_str)
        .and_then(cadmpeg_f3d_native::ids::native_stream)
        .map(|_| owner.clone())
}

/// The scopes whose features leave the component unstated: Component Insert
/// scopes (CADIR §5.1).
fn unstated_components(
    scopes: &[cadmpeg_f3d_native::records::feature::scope::DesignParameterScope],
) -> BTreeSet<&str> {
    scopes
        .iter()
        .filter(|scope| scope.kind_name() == "Component Insert")
        .map(|scope| scope.id.as_str())
        .collect()
}

fn settle_projected_components(
    ir: &mut CadIr,
    scopes: &mut BTreeMap<String, (ProductDefinitionId, timeline::Projected)>,
    owners: &HashMap<FeatureId, ProductDefinitionId>,
    unstated: &BTreeSet<&str>,
    losses: &mut Vec<LossNote>,
) -> BTreeMap<String, BTreeSet<String>> {
    let first_scope = ir.design.scopes.len();
    let mut ranges = Vec::new();
    let mut scoped = Vec::new();
    for (definition, projected) in scopes.values_mut() {
        ranges.push((ir.design.features.len(), ir.design.containers.len()));
        scoped.push((
            definition.clone(),
            projected
                .features
                .iter()
                .map(|feature| feature.id.clone())
                .collect(),
        ));
        ir.design.scopes.push(DesignScope {
            roots: projected.roots(),
            ..DesignScope::new(definition.clone())
        });
        ir.design.features.append(&mut projected.features);
        ir.design.containers.append(&mut projected.containers);
    }
    settle_components(ir, &scoped, owners, unstated, losses);
    let spanned = ir.spanned_definitions_of_scopes();
    for ((_, projected), (features, containers)) in
        scopes.values_mut().rev().zip(ranges.into_iter().rev())
    {
        projected.features = ir.design.features.split_off(features);
        projected.containers = ir.design.containers.split_off(containers);
    }
    ir.design.scopes.truncate(first_scope);
    spanned
}

fn settle_components(
    ir: &mut CadIr,
    scoped: &[(ProductDefinitionId, BTreeSet<FeatureId>)],
    owners: &HashMap<FeatureId, ProductDefinitionId>,
    unstated: &BTreeSet<&str>,
    losses: &mut Vec<LossNote>,
) {
    for feature in &mut ir.design.features {
        if scoped
            .iter()
            .any(|(_, members)| members.contains(&feature.id))
        {
            feature.component = feature
                .component
                .as_ref()
                .and_then(|owner| member_component(feature, owner));
        }
    }
    let mut spans = vec![BTreeSet::<String>::new(); scoped.len()];
    let mut unsettled = Vec::new();
    for _ in 0..SETTLE_ROUNDS {
        let mut now = ir.spanned_definitions_of_scopes();
        unsettled.clear();
        for (index, (definition, members)) in scoped.iter().enumerate() {
            let span = now.remove(definition.as_str()).unwrap_or_default();
            if span == spans[index] {
                continue;
            }
            spans[index] = span;
            unsettled.push(index);
            for feature in ir
                .design
                .features
                .iter_mut()
                .filter(|feature| members.contains(&feature.id))
            {
                feature.component = owners
                    .get(&feature.id)
                    .filter(|owner| {
                        !feature
                            .native_ref
                            .as_ref()
                            .is_some_and(|id| unstated.contains(id.as_str()))
                            && spans[index].len() > 1
                            && spans[index].contains(owner.as_str())
                    })
                    .and_then(|owner| member_component(feature, owner));
            }
        }
        if unsettled.is_empty() {
            break;
        }
    }
    for index in unsettled {
        for feature in ir
            .design
            .features
            .iter_mut()
            .filter(|feature| scoped[index].1.contains(&feature.id))
        {
            feature.component = None;
        }
    }
    withhold_components_of_shared_spans(ir, scoped);
    for (definition, members) in scoped {
        let mut withheld = BTreeMap::<&ProductDefinitionId, Vec<&str>>::new();
        for feature in &ir.design.features {
            if members.contains(&feature.id) && feature.component.is_none() {
                if let Some(owner) = owners.get(&feature.id).filter(|owner| *owner != definition) {
                    withheld.entry(owner).or_default().push(feature.id.as_str());
                }
            }
        }
        for (owner, features) in withheld {
            losses.push(F3dLossCode::HistoryMemberComponentUnstated.note(format!(
                "scope {definition}: features {} retain component None; their model owner is {owner}",
                features.iter().collect::<crate::loss::named_records::NamedRecords>()
            )));
        }
    }
}

/// Leave the components of a member document unstated where stating them makes
/// its scope span a record of another file, or a definition that another scope
/// spans. A scope with several definitions spans the files without a scope that
/// it places (CADIR §5.1). The `File` definition of such a file is a record of
/// the file that places it, but its other records are its own (CADIR §2.2), and
/// a body belongs to one scope.
fn withhold_components_of_shared_spans(
    ir: &mut CadIr,
    scoped: &[(ProductDefinitionId, BTreeSet<FeatureId>)],
) {
    let spans = ir.spanned_definitions_of_scopes();
    let mut spanning = BTreeMap::<&str, usize>::new();
    for definition in spans.values().flatten() {
        *spanning.entry(definition).or_default() += 1;
    }
    for (definition, members) in scoped {
        let Some(key) = cadmpeg_f3d_native::ids::member_definition_key(definition.as_str()) else {
            continue;
        };
        let shared = spans.get(definition.as_str()).is_some_and(|span| {
            span.iter().any(|spanned| {
                spanned != definition.as_str()
                    && (cadmpeg_f3d_native::ids::member_key(spanned) != Some(key)
                        || spanning
                            .get(spanned.as_str())
                            .is_some_and(|scopes| *scopes > 1))
            })
        });
        if !shared {
            continue;
        }
        for feature in &mut ir.design.features {
            if members.contains(&feature.id) {
                feature.component = None;
            }
        }
    }
}

struct Placers(BTreeMap<String, String>);

impl Placers {
    fn new(definitions: &[ProductDefinition]) -> Self {
        Self(
            definitions
                .iter()
                .filter_map(|definition| {
                    let id = definition.id.as_str();
                    let key = cadmpeg_f3d_native::ids::member_definition_key(id)?;
                    let placer = cadmpeg_f3d_native::ids::member_key(id)
                        .map_or_else(String::new, |key| format!("{key}@"));
                    Some((format!("{key}@"), placer))
                })
                .collect(),
        )
    }

    fn nearest<T>(&self, prefix: &str, scopes: &BTreeMap<String, T>) -> Option<String> {
        std::iter::successors(Some(prefix), |at| {
            (!at.is_empty()).then(|| self.0.get(*at).map_or("", String::as_str))
        })
        .take(self.0.len() + 2)
        .find(|at| scopes.contains_key(*at))
        .map(str::to_owned)
    }
}

fn host<T>(scopes: &BTreeMap<String, T>, placers: &Placers, prefix: &str) -> String {
    placers.nearest(prefix, scopes).unwrap_or_default()
}

fn owning_definition(
    definitions: &[ProductDefinition],
    naming_spaces: &[DesignComponentNamingSpace],
    scope: &DesignParameterScope,
) -> Option<ProductDefinitionId> {
    let prefix = cadmpeg_f3d_native::ids::document_prefix(cadmpeg_f3d_native::ids::native_stream(
        &scope.id,
    )?);
    match scope.product_owner.as_ref()? {
        DesignScopeOwner::Component(id) => definitions
            .iter()
            .any(|definition| definition.id == *id)
            .then(|| id.clone())
            .or_else(|| scope_definition(definitions, prefix)),
        DesignScopeOwner::Document
            if prefix.is_empty()
                && !naming_spaces.iter().any(|space| {
                    cadmpeg_f3d_native::ids::native_stream(&space.id)
                        == cadmpeg_f3d_native::ids::native_stream(&scope.id)
                }) =>
        {
            None
        }
        DesignScopeOwner::Document => scope_definition(definitions, prefix),
    }
}

fn project_parameter_only_scopes(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    records: &Records,
    stated: &[crate::design::parameters::Parameter],
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    if ir
        .model
        .product_definitions
        .iter()
        .any(|definition| !definition.bodies.is_empty() || !definition.instance_bodies.is_empty())
    {
        return Ok(());
    }
    let definitions = stated
        .iter()
        .filter_map(|parameter| cadmpeg_f3d_native::ids::native_stream(&parameter.record))
        .map(cadmpeg_f3d_native::ids::document_prefix)
        .filter_map(|prefix| {
            Some((
                prefix.to_owned(),
                scope_definition(&ir.model.product_definitions, prefix)?,
            ))
        })
        .collect::<BTreeMap<_, _>>();
    let places =
        parameters::owner_places(&records.design_parameter_owners, &records.design_parameters);
    let projected = parameters::project(
        stated,
        &places,
        &definitions,
        &BTreeSet::new(),
        &BTreeSet::new(),
        losses,
    );
    let scoped = projected
        .iter()
        .map(|parameter| parameter.scope.clone())
        .collect::<BTreeSet<_>>();
    ctx.charge_entities(
        cadmpeg_core::decode::u64_from_index(scoped.len() + projected.len()),
        "project F3D v11 parameter-only design scopes",
    )?;
    ir.design
        .scopes
        .extend(scoped.into_iter().map(DesignScope::new));
    ir.design.parameters.extend(projected);
    Ok(())
}

fn scope_definition(
    definitions: &[ProductDefinition],
    prefix: &str,
) -> Option<ProductDefinitionId> {
    if prefix.is_empty() {
        return Some(root_definition(definitions));
    }
    let key = prefix.strip_suffix('@')?;
    definitions
        .iter()
        .find(|definition| {
            cadmpeg_f3d_native::ids::member_definition_key(definition.id.as_str()) == Some(key)
        })
        .map(|definition| definition.id.clone())
}

fn root_definition(definitions: &[ProductDefinition]) -> ProductDefinitionId {
    definitions
        .iter()
        .find(|definition| definition.is_root())
        .map_or_else(crate::tree::file_root_id, |definition| {
            definition.id.clone()
        })
}

#[derive(Default)]
struct Span {
    definitions: BTreeSet<ProductDefinitionId>,
    bodies: BTreeSet<BodyId>,
}

fn span<T>(
    definitions: &[ProductDefinition],
    spanned: &BTreeMap<String, BTreeSet<String>>,
    scopes: &BTreeMap<String, (ProductDefinitionId, T)>,
) -> BTreeMap<String, Span> {
    scopes
        .iter()
        .map(|(prefix, (definition, _))| {
            let reached = definitions
                .iter()
                .filter(|candidate| {
                    spanned
                        .get(definition.as_str())
                        .is_some_and(|ids| ids.contains(candidate.id.as_str()))
                })
                .collect::<Vec<_>>();
            let span = Span {
                definitions: reached
                    .iter()
                    .map(|definition| definition.id.clone())
                    .collect(),
                bodies: reached
                    .iter()
                    .flat_map(|definition| definition.listed_bodies())
                    .cloned()
                    .collect(),
            };
            (prefix.clone(), span)
        })
        .collect()
}

fn restrict_group_spans(
    ir: &CadIr,
    placers: &Placers,
    owners: &HashMap<FeatureId, ProductDefinitionId>,
    scopes: &BTreeMap<String, (ProductDefinitionId, timeline::Projected)>,
    spans: &mut BTreeMap<String, Span>,
    losses: &mut Vec<LossNote>,
) {
    let grouped = |projected: &timeline::Projected| {
        matches!(
            projected.containers.first(),
            Some(Container::Unordered { .. })
        )
    };
    if !scopes.values().any(|(_, projected)| grouped(projected)) {
        return;
    }
    let mut probe = CadIr::empty();
    probe
        .model
        .product_definitions
        .clone_from(&ir.model.product_definitions);
    probe.model.occurrences.clone_from(&ir.model.occurrences);
    probe.design.scopes = scopes
        .values()
        .map(|(definition, projected)| DesignScope {
            roots: projected
                .containers
                .iter()
                .map(|container| container.id().clone())
                .collect(),
            ..DesignScope::new(definition.clone())
        })
        .collect();
    for (prefix, (_, projected)) in scopes {
        let spanned = spans.get(prefix).map(|span| &span.definitions);
        probe
            .design
            .containers
            .extend(projected.containers.iter().cloned());
        for feature in &projected.features {
            let mut feature = feature.clone();
            if let Some(spanned) = spanned.filter(|spanned| spanned.len() > 1) {
                let owner = owners.get(&feature.id).filter(|owner| {
                    spanned.contains(*owner) && feature.component.as_ref() == Some(*owner)
                });
                feature.component = owner.and_then(|owner| member_component(&feature, owner));
            }
            probe.design.features.push(feature);
        }
    }
    let held = held_definitions(&ir.model.product_definitions, placers, scopes);
    for (prefix, (definition, projected)) in scopes {
        if !grouped(projected) {
            continue;
        }
        let actual = probe.spanned_definitions(definition);
        let Some(assigned) = spans.get_mut(prefix) else {
            continue;
        };
        let mut previous = assigned.definitions.clone();
        if let Some(held) = held.get(prefix) {
            previous.extend(held.iter().cloned());
        }
        assigned.bodies.clear();
        for record in &ir.model.product_definitions {
            if previous.contains(&record.id) && actual.contains(record.id.as_str()) {
                assigned.bodies.extend(record.listed_bodies().cloned());
            } else if record.listed_bodies().next().is_some()
                && held
                    .get(prefix)
                    .is_some_and(|held| held.contains(&record.id))
            {
                losses.push(F3dLossCode::DesignScopeBodyUnspanned.note(format!(
                    "definition {} retains its bodies in the model: sketch group scope {definition} does not span it", record.id
                )));
            }
        }
    }
}

fn held_definitions<T>(
    definitions: &[ProductDefinition],
    placers: &Placers,
    scopes: &BTreeMap<String, (ProductDefinitionId, T)>,
) -> BTreeMap<String, BTreeSet<ProductDefinitionId>> {
    let mut held = BTreeMap::<String, BTreeSet<ProductDefinitionId>>::new();
    for definition in definitions {
        let own = scopes
            .iter()
            .find(|(_, (scoped, _))| scoped == &definition.id)
            .map(|(prefix, _)| prefix.clone());
        let prefix = match &definition.storage {
            _ if own.is_some() => own,
            Storage::Embedded => placers.nearest(
                cadmpeg_f3d_native::ids::document_prefix(definition.id.as_str()),
                scopes,
            ),
            Storage::File { .. } | Storage::External(_) => None,
        };
        if let Some(prefix) = prefix {
            held.entry(prefix)
                .or_default()
                .insert(definition.id.clone());
        }
    }
    held
}

#[cfg(test)]
mod streaming_cleanup_tests {
    use super::*;

    #[test]
    fn drop_pre_state_records_clears_all_pre_state_fields() {
        let mut records = Records {
            design_types: Vec::with_capacity(1024),
            sketch_curve_identities: Vec::with_capacity(1024),
            design_parameter_owners: Vec::with_capacity(1024),
            design_configurations: Vec::with_capacity(16),
            ..Default::default()
        };
        assert_eq!(records.design_types.capacity(), 1024);
        drop_pre_state_records(&mut records);
        assert_eq!(records.design_types.capacity(), 0);
        assert_eq!(records.sketch_curve_identities.capacity(), 0);
        assert_eq!(records.design_parameter_owners.capacity(), 0);
        assert_eq!(records.design_configurations.capacity(), 0);
    }

    #[test]
    fn mark_incomplete_scopes_ignores_already_unstated_scopes() {
        let mut ir = CadIr::empty();
        let mut scope = DesignScope::new(
            ProductDefinitionId::mint("f3d:model:product-definition#root").unwrap(),
        );
        scope.unstated = Some(cadmpeg_ir::topology::Unstated::Members);
        ir.design.scopes.push(scope);
        let mut losses = Vec::new();
        mark_incomplete_scopes(&mut ir, &mut losses);
        assert!(losses.is_empty());
    }
}
