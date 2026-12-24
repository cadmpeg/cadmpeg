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
pub(crate) mod configurations;
mod datum;
mod draft;
mod emboss;
pub(crate) mod exactness;
mod extrude;
mod gaps;
mod grounded;
mod hole;
mod image;
mod input_faces;
pub(crate) mod joint;
mod loft;
mod mesh;
mod move_faces;
mod native_values;
mod operation;
pub(crate) mod parameters;
mod patch;
pub(crate) mod pattern;
mod pattern_layouts;
mod place;
mod primitive;
mod read;
pub(crate) mod records;
mod revolve;
mod rib;
mod selections;
mod sheet_metal;
mod sketch;
pub(crate) mod state_picks;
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

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use cadmpeg_core::decode::{DecodeContext, DecodeDepth, Product};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::container::{Container, Rollback};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::evaluation::{CurrentState, EvaluationStatus};
use cadmpeg_ir::design::feature::OperationFamily;
use cadmpeg_ir::design::ids::ContainerId;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ops::sketch::{RadialMeasure, SketchRelation};
use cadmpeg_ir::design::refs::{Member, Position};
use cadmpeg_ir::design::scope::DesignScope;
use cadmpeg_ir::design::selection::UnresolvedPickReason;
use cadmpeg_ir::ids::{BodyId, ProductDefinitionId};
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::products::{ProductDefinition, Storage};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::UnknownRecord;
use cadmpeg_ir::{CadIr, SourceFidelity};

use self::records::Records;
use crate::design::features;
use crate::loss::F3dLossCode;
use crate::records::entity_header::DesignFeatureTimeline;
use crate::records::feature::derived_base::{derived_base_result_scopes, timeline_items};
use crate::records::feature::owner::DesignScopeOwner;
use crate::records::feature::scope::DesignParameterScope;
use crate::records::feature::scope_joint::ScopeJoint;
use crate::records::topology::construction::DesignUnresolvedMemberReason;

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

/// What the decode of a single Fusion document keeps for its design.
pub(crate) struct Sources<'a> {
    /// The stored records of the document.
    pub(crate) records: &'a mut Records,
    /// The sketches of the document.
    pub(crate) sketches: &'a mut crate::design::sketches::Sketches,
    /// Parameters already read while decoding this document.
    pub(crate) parameters: &'a mut Vec<crate::design::parameters::Parameter>,
    pub(crate) body_tails:
        Result<Vec<crate::design::decode::body_reference_tails::TailBodyNodes>, CodecError>,
}

/// What the walk of the stored states of the root document reads.
pub(crate) struct Walk<'a> {
    pub(crate) histories: states::HistorySource<'a>,
    /// The ASM history of each parameter scope that binds one, by scope id.
    pub(crate) scope_histories: &'a HashMap<String, String>,
    /// The owner that the component-ownership rule gives each history-only
    /// body-map pair, by pair id.
    pub(crate) history_owners: &'a HashMap<String, crate::design::components::HistoryPairOwner>,
    /// The retained source records of the document.
    pub(crate) fidelity: &'a SourceFidelity,
}

/// What the projection reads beside the native records of the document.
#[derive(Default)]
pub(crate) struct Reads<'a> {
    /// The joints of the scopes, which the native records do not hold.
    pub(crate) scope_joints: &'a [ScopeJoint],
    /// What the decode of a single document keeps, which the projection
    /// reads in place of the native records.
    pub(crate) document: Option<Sources<'a>>,
    /// What the walk of the stored states of the root document reads.
    pub(crate) walk: Option<&'a Walk<'a>>,
    /// Scope histories of archive members, with archive-qualified identities.
    pub(crate) member_scope_histories: Option<&'a HashMap<String, String>>,
    /// Indexed body slots of the root document when projecting a merged archive
    /// whose native `asm_histories` arena omits per-state transitions.
    pub(crate) root_body_slots: Option<&'a records::BodySlotIndex>,
    /// Decoded whole-body reference tails of the root document when projecting
    /// a merged archive.
    pub(crate) root_body_tails: &'a [crate::design::decode::body_reference_tails::TailBodyNodes],
    /// Whether the projection keeps the stored state of each scope of a
    /// placed member for the caller to walk.
    pub(crate) retain_member_scopes: bool,
    /// Optional hook to compact unlinked source-backed native arenas before
    /// state projection runs, pruning dropped record IDs directly from
    /// [`Reads::pre_compact_annotations`] when provided.
    pub(crate) pre_compact:
        Option<fn(NativeToken, &mut CadIr, Option<&mut cadmpeg_ir::annotations::Annotations>)>,
    /// Annotations detached from `SourceFidelity` during projection so
    /// [`Reads::pre_compact`] can prune dropped provenance entries before state
    /// projection runs.
    pub(crate) pre_compact_annotations: Option<&'a mut cadmpeg_ir::annotations::Annotations>,
}

/// What the projection states beside the design.
#[derive(Default)]
pub(crate) struct Projected {
    pub(crate) line_endpoints: usize,
    /// The native records that the evaluations reference and the document does
    /// not hold.
    pub(crate) carried: Vec<UnknownRecord>,
    pub(crate) marks: Vec<exactness::Mark>,
    pub(crate) member_scopes: Vec<(String, states::Scope)>,
    pub(crate) bound_move_faces: BTreeSet<FeatureId>,
    /// Whether the source holds stored states that the walk skipped because
    /// the decode's demand does not read them.
    pub(crate) states_omitted: bool,
    pub(crate) modeling_history_omitted: bool,
    /// The features that lack a complete definition for an unread or
    /// unstated operand or a missing operation.
    pub(crate) incomplete: BTreeSet<FeatureId>,
    /// The features whose operation states operand fields in native terms
    /// alone and that no pick resolution has cleared yet.
    pub(crate) native_incomplete: BTreeSet<FeatureId>,
    /// Merged `Records` retained for archive-member stored-state projection so
    /// the caller does not reload the merged namespace a second time.
    pub(crate) loaded_records: Option<records::Records>,
}

/// Restate `feature.definition-incomplete` in `losses` once pick resolution
/// has stated every native operand field of the features in `cleared`, and
/// remove them from `native_incomplete`. A feature in `incomplete` stays
/// incomplete.
pub(crate) use body::restate_split_tool_faces;
pub(crate) use sketch::restate_derivation_sources as restate_sketch_derivation_sources;
pub(crate) use stored::consumed::Restated;
pub(crate) fn restate_incomplete(
    records: &Records,
    design: &cadmpeg_ir::document::Design,
    (incomplete, native_incomplete): (&BTreeSet<FeatureId>, &mut BTreeSet<FeatureId>),
    cleared: &BTreeSet<FeatureId>,
    losses: &mut Vec<LossNote>,
) {
    native_incomplete.retain(|feature| !cleared.contains(feature));
    let remaining = native_incomplete.union(incomplete).cloned().collect();
    gaps::restate_definition_incomplete(records, design, &remaining, losses);
}

/// Project the design of a decoded Fusion document into `ir.design`, and push
/// what it leaves unstated to `losses`. The root
/// definition is already stated. The stored states of the root scope's
/// timeline are read from `reads`. `linear_tolerances` holds the linear
/// tolerance of each archive member by its identity prefix, in millimetres.
pub(crate) fn project(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    ir: &mut CadIr,
    depth: DecodeDepth,
    linear_tolerances: &HashMap<String, f64>,
    reads: Reads<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<Projected, CodecError> {
    project_with_states(ctx, token, ir, depth, linear_tolerances, reads, losses)
}

pub(crate) fn project_with_states(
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
        root_body_slots,
        root_body_tails,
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
            if let Some(slots) = root_body_slots {
                loaded.body_slots.merge_mapped(slots, str::to_owned);
            }
            merged_records.insert(loaded)
        }
        (None, None) => return Ok(Projected::default()),
    };
    let history = ctx.depth() < DecodeDepth::Design || ctx.wants(Product::ModelingHistory);
    let timelines = &records.design_feature_timelines;
    let scope_records = records.design_parameter_scopes.as_slice();
    let ordinals = features::ordinals(scope_records, timelines);
    // The decode of each document raises the losses of this read.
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
        // The decode of each document raises the losses of this read.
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
            scope.kind() == crate::records::feature::scope::DesignFeatureKind::Sketch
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
            gaps::report(records, &stored, &ir.design, &incomplete, losses);
        }
        losses.extend(joint::unbound(scope_joints, &ir.design.features));
        return Ok(Projected {
            modeling_history_omitted,
            ..Projected::default()
        });
    }
    // Archive composition has qualified the native identities and reads its
    // merged records. A single document reuses its earlier parameter read.
    let merged_parameters;
    let stated = match src_parameters.as_deref() {
        Some(parameters) => parameters,
        None => {
            merged_parameters = crate::design::parameters::read(
                &crate::design::parameters::Inputs {
                    parameters: &records.design_parameters,
                    owners: &records.design_parameter_owners,
                    scopes: scope_records,
                    ordinals,
                    annotation_frames: &records.design_dimension_annotation_frames,
                    presentation_frames: &records.design_dimension_presentation_frames,
                },
                &mut Vec::new(),
            )?;
            &merged_parameters
        }
    };
    let configuration_rows = configurations::rows(records, stated, &stored, losses)?;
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
            gaps::report(records, &stored, &ir.design, &incomplete, losses);
        }
        losses.extend(joint::unbound(scope_joints, &ir.design.features));
        return Ok(Projected {
            modeling_history_omitted,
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
    let documents = timeline::project(
        ctx,
        &stored,
        scope_records,
        timelines,
        &records.design_types,
        &records.design_timeline_groups,
        losses,
    )?;
    let tails = state_tails(
        records,
        walk.map(|walk| walk.scope_histories),
        member_scope_histories,
    );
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
            let owner = owning_definition(&ir.model.product_definitions, feature.scope)?;
            Some((feature.id.clone(), owner))
        })
        .collect::<HashMap<_, _>>();
    let unstated = unstated_components(
        scope_records,
        &records.design_body_bindings,
        &ir.model.product_definitions,
    );
    // Joint projection needs the component assignments before parameter
    // selection. Report placement losses after parameters and configuration
    // cells, in the document's original diagnostic order.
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
                definition,
                roots: projected.roots(),
                active_arrangements: BTreeSet::new(),
                occurrences: BTreeMap::new(),
                current: Vec::new(),
                unproduced: spans.remove(&prefix).unwrap_or_default().bodies,
                unstated: None,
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
    let sketch_records = sketch::Records::new(sketches, stated);
    let mut sketches = sketch::Sketches::default();
    let placed = stored
        .iter()
        .filter_map(|feature| Some((&feature.id, feature.sketch.as_ref()?)))
        .collect::<sketch::Placed<'_>>();
    let component_places = joint::Places::new(
        &ir.model.product_definitions,
        &ir.model.occurrences,
        crate::design::assembly::operand_keys::OperandKeys::new(&[], &[], &[]),
    );
    let mut index = read::Index::new(
        records,
        &ir.model.assets,
        walk.map(|walk| walk.scope_histories),
        (
            &ir.geometry.bodies,
            &ir.geometry.subds,
            &ir.geometry.procedural_surfaces,
        ),
        &ir.design.features,
    );
    // A merged native namespace has no single archive that supplies `records`.
    if let Some(body_tails) = src_body_tails {
        index.body_tails = body_tails?;
    } else if !root_body_tails.is_empty() {
        index.body_tails = root_body_tails.to_vec();
    }
    let body_tails = index.body_tails.clone();
    let inserted = merged_document.then(|| combine_tools::Inserted {
        references: &records.xref_references,
        visibilities: &records.body_visibilities,
        definitions: &ir.model.product_definitions,
        occurrences: &ir.model.occurrences,
        current: scopes
            .iter()
            .filter(|(_, (_, projected))| !projected.containers.is_empty())
            .filter_map(|(prefix, (definition, _))| {
                Some((definition.clone(), spans.get(prefix)?.bodies.clone()))
            })
            .collect(),
    });
    let mut root = None;
    let mut member_scopes = Vec::new();
    let mut unwalked = Vec::new();
    let mut projected_features = Vec::new();
    let mut bound_move_faces = BTreeSet::new();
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
            records,
            &component_places,
            &spanned,
        );
        let bodiless = bodies.is_empty();
        let (current, unproduced) = match projected.containers.first() {
            Some(Container::Ordered {
                id,
                members,
                rollback,
                ..
            }) => {
                let at = rollback_position(id, members, rollback.as_ref());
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
                        at,
                        bodies: bodies.into_iter().collect(),
                        poses: BTreeMap::new(),
                        status: EvaluationStatus::Current,
                        native_ref: None,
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
        let body_projected = body::project(
            ctx,
            &mut projected.features,
            &read,
            body::Inputs {
                parameters: &in_scope,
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
        sketches.append(scope_sketches);
        ctx.charge_entities(1, "project F3D v11 design scope")?;
        ir.design.scopes.push(DesignScope {
            active_configuration: scoped_configurations.active.get(&definition).cloned(),
            definition: definition.clone(),
            roots: projected.roots(),
            active_arrangements: BTreeSet::new(),
            occurrences: BTreeMap::new(),
            current,
            unproduced,
            unstated: None,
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
    place::names(
        &mut projected_features,
        &ir.model.occurrences,
        &ir.model.product_definitions,
        records,
        losses,
    );
    ir.design.features.extend(projected_features);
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
    ir.design.sheet_metal_rules = sheet_metal::rules(ctx, records, &definitions, losses)?;
    thread::unowned(&ir.design.features, scope_records, losses);
    native_values::project(&mut ir.design.features, &ir.design.parameters, losses);
    let reported = incomplete
        .union(&native_incomplete)
        .cloned()
        .collect::<BTreeSet<_>>();
    gaps::report(records, &stored, &ir.design, &reported, losses);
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
    match (root, walk) {
        (Some(_), _) if !ctx.wants(Product::StoredStates) => {
            states_omitted = records.stored_histories;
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
            let tails = state_tails(records, Some(walk.scope_histories), member_scope_histories);
            let projection =
                states::project(ctx, token, ir, (records, walk), &root, &tails, losses)?;
            (carried, projected_ends) = (projection.carried, projection.projected_ends);
            marks.extend(projection.marks);
            let mut cleared = state_picks::resolve_with_head_consumed(
                ir,
                records,
                &root.definition,
                &state_picks::Inputs {
                    scope_histories: walk.scope_histories,
                    body_tails: &body_tails,
                    bound_move_faces: &bound_move_faces,
                },
                &projection.head_consumed,
                &mut marks,
                losses,
            )?;
            projection
                .restated
                .note(losses, &mut incomplete, &mut cleared);
            restate_incomplete(
                records,
                &ir.design,
                (&incomplete, &mut native_incomplete),
                &cleared,
                losses,
            );
            body::restate_split_tool_faces(&ir.design, losses);
            sketch::restate_derivation_sources(&ir.design, losses);
            extrude::resolve_symmetric_measures(
                ir,
                records,
                Some(&root.definition),
                &mut marks,
                losses,
            );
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
        mark_incomplete_scopes(ir, losses);
    }
    Ok(Projected {
        line_endpoints: projected_ends,
        carried,
        marks,
        member_scopes,
        bound_move_faces,
        states_omitted,
        modeling_history_omitted,
        incomplete,
        native_incomplete,
        loaded_records: retain_member_scopes.then_some(merged_records).flatten(),
    })
}

/// Releases `Records` arenas that neither `states::project`,
/// `state_picks::resolve`, `restate_incomplete`, nor
/// `extrude::resolve_symmetric_measures` read.
fn drop_pre_state_records(records: &mut Records) {
    records.design_new_components = Vec::new();
    records.design_timeline_groups = Vec::new();
    records.design_types = Vec::new();
    records.design_parameter_owners = Vec::new();
    records.design_parameters = Vec::new();
    records.design_dimension_annotation_frames = Vec::new();
    records.design_dimension_presentation_frames = Vec::new();
    records.design_face_source_groups = Vec::new();
    records.design_profile_curve_selections = Vec::new();
    records.design_fillet_radius_groups = Vec::new();
    records.design_placement_constructions = Vec::new();
    records.design_sketch_placements = Vec::new();
    records.sketch_curve_identities = Vec::new();
    records.sketch_points = Vec::new();
    records.sketch_texts = Vec::new();
    records.sketch_surfaces = Vec::new();
    records.sketch_relations = Vec::new();
    records.design_parameter_companions = Vec::new();
    records.design_dimension_locus_groups = Vec::new();
    records.design_dimension_recipe_records = Vec::new();
    records.design_sheet_metal_settings = Vec::new();
    records.design_joint_motions = Vec::new();
    records.design_canvas_images = Vec::new();
    records.design_decal_images = Vec::new();
    records.design_mesh_features = Vec::new();
    records.design_inline_meshes = Vec::new();
    records.design_component_naming_spaces = Vec::new();
    records.xref_references = Vec::new();
    records.body_visibilities = Vec::new();
    records.design_dimension_locus_pairs =
        crate::records::dimension_locus_arenas::DesignDimensionLocusPairs::default();
    records.design_dimension_null_locus_pairs =
        crate::records::dimension_locus_arenas::DesignDimensionNullLocusPairs::default();
    records.design_configurations = Vec::new();
}

/// Marks scopes whose final span contains bodies with no projected state.
pub(crate) fn mark_incomplete_scopes(ir: &mut CadIr, losses: &mut Vec<LossNote>) {
    let spans = ir.spanned_definitions_of_scopes();
    for scope in &mut ir.design.scopes {
        let Some(span) = spans.get(scope.definition.as_str()) else {
            continue;
        };
        let listed = scope
            .current
            .iter()
            .flat_map(|state| &state.bodies)
            .chain(&scope.unproduced)
            .collect::<BTreeSet<_>>();
        let missing = ir
            .model
            .product_definitions
            .iter()
            .filter(|definition| span.contains(definition.id.as_str()))
            .filter(|definition| {
                definition.id == scope.definition || matches!(definition.storage, Storage::Embedded)
            })
            .flat_map(|definition| {
                definition.bodies.iter().chain(
                    definition
                        .instance_bodies
                        .iter()
                        .flat_map(|entry| &entry.bodies),
                )
            })
            .filter(|body| !listed.contains(body))
            .map(BodyId::as_str)
            .collect::<BTreeSet<_>>();
        if !missing.is_empty() && scope.unstated.is_none() {
            scope.unstated = Some(cadmpeg_ir::topology::Unstated::Members);
            losses.push(F3dLossCode::HistoryStatesUnread.note(format!(
                "scope {}: the stored states do not establish production of bodies {}.",
                scope.definition,
                missing.into_iter().collect::<Vec<_>>().join(", ")
            )));
        }
    }
}

/// The stored history tail of each design scope record, keyed by its stream
/// and record index, with the ASM history bound to the scope in `histories`.
/// The first scope of a derive operation of several scopes takes the state
/// after the last of them (§3.1).
/// Precomputed lookup tables for building per-member [`states::Tails`] without
/// repeating `derived_base_result_scopes` or quadratic thread-scope scans.
pub(crate) struct StateTailsIndex<'a> {
    timelines: &'a [DesignFeatureTimeline],
    listed: HashSet<(&'a str, u64)>,
    derived: HashMap<(&'a str, u32), &'a DesignParameterScope>,
    thread_results: HashMap<(&'a str, u32), &'a DesignParameterScope>,
    entries: Vec<(&'a str, u32, &'a DesignParameterScope)>,
}

impl<'a> StateTailsIndex<'a> {
    pub(crate) fn new(records: &'a Records) -> Self {
        let derived = derived_base_result_scopes(
            &records.design_parameter_scopes,
            &records.design_feature_timelines,
        );
        let mut entries = Vec::with_capacity(records.design_parameter_scopes.len());
        let mut threads_by_hole: HashMap<(&'a str, u32), Option<&'a DesignParameterScope>> =
            HashMap::new();
        for scope in &records.design_parameter_scopes {
            if let Some(stream) = crate::ids::native_stream(&scope.id) {
                entries.push((stream, scope.record_index, scope));
                if let Some(hole_ref) = scope
                    .thread_construction()
                    .and_then(|stored| stored.form.hole_reference())
                {
                    let key = (stream, hole_ref.value.get());
                    threads_by_hole
                        .entry(key)
                        .and_modify(|slot| *slot = None)
                        .or_insert(Some(scope));
                }
            }
        }
        let mut thread_results = HashMap::new();
        for &(stream, record_index, scope) in &entries {
            if scope.kind() != crate::records::feature::scope::DesignFeatureKind::Hole {
                continue;
            }
            let Some(Some(thread)) = threads_by_hole.get(&(stream, record_index)) else {
                continue;
            };
            if scope.history_state_id().is_some()
                && thread.previous_history_state_id() == scope.history_state_id()
                && thread.history_state_id().is_some()
                && !scope.output_bodies.is_empty()
                && thread.output_bodies == scope.output_bodies
            {
                thread_results.insert((stream, record_index), *thread);
            }
        }
        Self {
            timelines: &records.design_feature_timelines,
            listed: timeline_items(&records.design_feature_timelines),
            derived,
            thread_results,
            entries,
        }
    }

    pub(crate) fn tails(&self, histories: &'a HashMap<String, String>) -> states::Tails<'a> {
        let mut out = states::Tails::with_capacity(self.entries.len());
        for &(stream, record_index, scope) in &self.entries {
            let key = (stream, u64::from(record_index));
            let result = self
                .thread_results
                .get(&(stream, record_index))
                .copied()
                .filter(|result| {
                    histories.contains_key(&scope.id)
                        && histories.get(&scope.id) == histories.get(&result.id)
                })
                .or_else(|| {
                    self.derived
                        .get(&(stream, record_index))
                        .copied()
                        .filter(|result| {
                            match (histories.get(&scope.id), histories.get(&result.id)) {
                                (Some(first), Some(last)) => first == last,
                                _ => true,
                            }
                        })
                })
                .unwrap_or(scope);
            out.insert(
                key,
                states::Tail {
                    state: result.history_state_id(),
                    previous: scope.previous_history_state_id(),
                    flags: scope.tail_flags,
                    history: histories.get(&scope.id).map(String::as_str),
                    linked: &scope.linked_scopes,
                    item: None,
                },
            );
        }
        add_item_tails(&mut out, self.timelines, &self.listed);
        out
    }
}

/// Add the history states of the timeline items without a parameter scope. An
/// item with no state id takes the tail of the one scope that it owns and
/// that stores a state id. It has no tail where it owns several, a scope that
/// the decoder does not read, or one that the record of another item
/// associates or the linked-scope table joins to an item, or where its record
/// sets the no-result flag.
fn add_item_tails<'a>(
    tails: &mut states::Tails<'a>,
    timelines: &'a [DesignFeatureTimeline],
    listed: &HashSet<(&str, u64)>,
) {
    let mut associations = HashMap::<(&str, u64), usize>::new();
    for timeline in timelines {
        let Some(stream) = crate::ids::native_stream(timeline.id()) else {
            continue;
        };
        let associated = timeline.item_tails().iter().filter_map(|item| {
            let history = item.history.as_ref()?;
            Some(
                history
                    .associated_scopes
                    .iter()
                    .map(move |scope| (stream, *scope)),
            )
        });
        for scope in associated.flatten() {
            *associations.entry(scope).or_default() += 1;
        }
    }
    let linked = tails
        .iter()
        .flat_map(|((stream, _), tail)| {
            tail.linked
                .iter()
                .map(move |scope| (*stream, u64::from(*scope)))
        })
        .collect::<HashSet<_>>();
    for timeline in timelines {
        let Some(stream) = crate::ids::native_stream(timeline.id()) else {
            continue;
        };
        for item in timeline.item_tails() {
            let Some(history) = &item.history else {
                continue;
            };
            let own = states::Tail {
                state: history.state.map(i64::from),
                previous: history.previous_state.map(i64::from),
                flags: Some(item.flags),
                history: None,
                linked: &[],
                item: Some(states::ItemTail { associated: false }),
            };
            let owned = history
                .associated_scopes
                .iter()
                .map(|record| (stream, *record))
                .filter(|key| own.state.is_none() && !listed.contains(key))
                .map(|key| {
                    tails
                        .get(&key)
                        .filter(|tail| {
                            tail.state.is_none()
                                || associations.get(&key) == Some(&1)
                                    && !linked.contains(&key)
                                    && !item.flags.no_result
                        })
                        .copied()
                })
                .collect::<Option<Vec<_>>>();
            let Some(owned) = owned else {
                continue;
            };
            let mut stated = owned.into_iter().filter(|tail| tail.state.is_some());
            let tail = match (stated.next(), stated.next()) {
                (None, _) => own,
                (Some(owned), None) => states::Tail {
                    item: Some(states::ItemTail { associated: true }),
                    ..owned
                },
                (Some(_), Some(_)) => continue,
            };
            tails.entry((stream, item.record_index)).or_insert(tail);
        }
    }
}

pub(crate) fn state_tails<'a>(
    records: &'a Records,
    histories: Option<&'a HashMap<String, String>>,
    member_histories: Option<&'a HashMap<String, String>>,
) -> states::Tails<'a> {
    let derived = derived_base_result_scopes(
        &records.design_parameter_scopes,
        &records.design_feature_timelines,
    );
    let mut out = records
        .design_parameter_scopes
        .iter()
        .filter_map(|scope| {
            let key = (
                crate::ids::native_stream(&scope.id)?,
                u64::from(scope.record_index),
            );
            let result = thread::result_scope(scope, &records.design_parameter_scopes)
                .filter(|result| {
                    histories.is_some_and(|histories| {
                        histories.contains_key(&scope.id)
                            && histories.get(&scope.id) == histories.get(&result.id)
                    })
                })
                .or_else(|| {
                    derived
                        .get(&(key.0, scope.record_index))
                        .copied()
                        .filter(|result| {
                            histories.is_none_or(|histories| {
                                match (histories.get(&scope.id), histories.get(&result.id)) {
                                    (Some(first), Some(last)) => first == last,
                                    _ => true,
                                }
                            })
                        })
                })
                .unwrap_or(scope);
            Some((
                key,
                states::Tail {
                    state: result.history_state_id(),
                    previous: scope.previous_history_state_id(),
                    flags: scope.tail_flags,
                    history: member_histories
                        .and_then(|histories| histories.get(&scope.id))
                        .or_else(|| histories.and_then(|histories| histories.get(&scope.id)))
                        .map(String::as_str),
                    linked: &scope.linked_scopes,
                    item: None,
                },
            ))
        })
        .collect();
    add_item_tails(
        &mut out,
        &records.design_feature_timelines,
        &timeline_items(&records.design_feature_timelines),
    );
    out
}

/// Reports built state-changing features outside the stored-state walk.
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
        let Container::Ordered {
            members, rollback, ..
        } = container
        else {
            continue;
        };
        let built = built_prefix(members, rollback.as_ref()).unwrap_or(members);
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
            later.into_iter().collect::<Vec<_>>().join(", ")
        )));
    }
}

fn built_prefix<'a>(members: &'a [Member], rollback: Option<&Rollback>) -> Option<&'a [Member]> {
    match rollback? {
        Rollback::End => Some(members),
        Rollback::Before(marker) => {
            let built = members
                .iter()
                .position(|member| member == marker)
                .unwrap_or(members.len());
            Some(&members[..built])
        }
    }
}

/// The stored records that the joint features read.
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
            let stream = crate::ids::native_stream(&scope.id)?;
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
                    owner: owning_definition(&model.product_definitions, scope).and_then(|owner| {
                        model
                            .product_definitions
                            .iter()
                            .map(|definition| &definition.id)
                            .find(|definition| **definition == owner)
                    }),
                    as_built: !group
                        && scope.kind()
                            == crate::records::feature::scope::DesignFeatureKind::AsBuilt,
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
            crate::design::assembly::operand_keys::OperandKeys::new(
                &records.design_component_occurrences,
                &records.xref_references,
                scopes,
            ),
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

/// Most rounds `settle_components` runs: naming a component other than the
/// scope's own definition makes the scope span several, and that changes what
/// it spans.
const SETTLE_ROUNDS: usize = 4;

fn member_component(
    feature: &cadmpeg_ir::design::feature::Feature,
    owner: &ProductDefinitionId,
) -> Option<ProductDefinitionId> {
    let stream = feature
        .native_ref
        .as_ref()
        .map(cadmpeg_ir::ids::Identity::as_str)
        .and_then(crate::ids::native_stream)?;
    crate::ids::document_prefix(stream)
        .is_empty()
        .then(|| owner.clone())
}

/// The scopes whose features leave the component unstated: Base Feature,
/// `CutPaste` and Component Insert scopes, except a Base Feature whose stored
/// bodies the definition that owns the scope holds (§5.1), which the body
/// membership of that definition states.
fn unstated_components<'a>(
    scopes: &'a [crate::records::feature::scope::DesignParameterScope],
    bindings: &[crate::records::bodies::DesignBodyBinding],
    definitions: &[ProductDefinition],
) -> BTreeSet<&'a str> {
    scopes
        .iter()
        .filter(|scope| {
            matches!(
                scope.kind_name(),
                "Base Feature" | "CutPaste" | "Component Insert"
            )
        })
        .filter(|scope| {
            !owning_definition(definitions, scope).is_some_and(|owner| {
                bound_base_bodies(scope, bindings)
                    .is_some_and(|bodies| held_by(&bodies, &owner, definitions))
            })
        })
        .map(|scope| scope.id.as_str())
        .collect()
}

/// The bodies that the body entities of a Base Feature scope bind, where the
/// scope names at least one entity and every entity binds one body.
fn bound_base_bodies(
    scope: &crate::records::feature::scope::DesignParameterScope,
    bindings: &[crate::records::bodies::DesignBodyBinding],
) -> Option<Vec<BodyId>> {
    let crate::records::feature::scope::DesignScopePayload::BaseFeature(Some(stored)) =
        scope.payload()
    else {
        return None;
    };
    let stream = crate::ids::native_stream(&scope.id)?;
    let bodies = stored
        .body_entity_suffixes()
        .map(|suffix| {
            let mut bound = bindings
                .iter()
                .filter(|binding| {
                    binding.entity_suffix == suffix
                        && crate::ids::native_stream(binding.id()) == Some(stream)
                })
                .map(|binding| binding.body.as_ref());
            let first = bound.next()??;
            bound.all(|body| body == Some(first)).then(|| first.clone())
        })
        .collect::<Option<Vec<_>>>()?;
    (!bodies.is_empty()).then_some(bodies)
}

/// Whether the definition `owner` holds every one of `bodies`.
fn held_by(
    bodies: &[BodyId],
    owner: &ProductDefinitionId,
    definitions: &[ProductDefinition],
) -> bool {
    !bodies.is_empty()
        && definitions
            .iter()
            .find(|definition| &definition.id == owner)
            .is_some_and(|definition| bodies.iter().all(|body| definition.bodies.contains(body)))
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
            definition: definition.clone(),
            roots: projected.roots(),
            active_configuration: None,
            active_arrangements: BTreeSet::new(),
            occurrences: BTreeMap::new(),
            current: Vec::new(),
            unproduced: BTreeSet::new(),
            unstated: None,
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
                features.join(", ")
            )));
        }
    }
}

/// The position of the rollback marker of the timeline `id`: after its last
/// built member, or at its start when it builds none; `After(Container(id))`
/// where the rollback is unstated.
fn rollback_position(
    id: &ContainerId,
    members: &[Member],
    rollback: Option<&Rollback>,
) -> Position {
    let Some(built) = built_prefix(members, rollback) else {
        return Position::After(Member::Container(id.clone()));
    };
    built
        .last()
        .cloned()
        .map_or_else(|| Position::Start(id.clone()), Position::After)
}

/// The document prefix of the archive member that places each archive
/// member, keyed by the member's document prefix; empty for a member that the
/// root document places.
struct Placers(BTreeMap<String, String>);

impl Placers {
    fn new(definitions: &[ProductDefinition]) -> Self {
        Self(
            definitions
                .iter()
                .filter_map(|definition| {
                    let id = definition.id.as_str();
                    let key = crate::ids::member_definition_key(id)?;
                    let placer = crate::ids::member_key(id)
                        .map_or_else(String::new, |key| format!("{key}@"));
                    Some((format!("{key}@"), placer))
                })
                .collect(),
        )
    }

    /// The nearest document with a scope that holds the records of the
    /// document at `prefix`: that document, else the nearest member that
    /// places it, else the root document.
    fn nearest<T>(&self, prefix: &str, scopes: &BTreeMap<String, T>) -> Option<String> {
        std::iter::successors(Some(prefix), |at| {
            (!at.is_empty()).then(|| self.0.get(*at).map_or("", String::as_str))
        })
        .take(self.0.len() + 2)
        .find(|at| scopes.contains_key(*at))
        .map(str::to_owned)
    }
}

/// The scope that holds the timelines of the document at `prefix`, which has
/// no definition of its own: the scope of the nearest member that places it,
/// else the root scope.
fn host<T>(scopes: &BTreeMap<String, T>, placers: &Placers, prefix: &str) -> String {
    placers.nearest(prefix, scopes).unwrap_or_default()
}

/// The definition of `definitions` that the feature of `scope` belongs to. The
/// definition of a document holds what its root component holds where the two
/// are one definition.
fn owning_definition(
    definitions: &[ProductDefinition],
    scope: &DesignParameterScope,
) -> Option<ProductDefinitionId> {
    let prefix = crate::ids::document_prefix(crate::ids::native_stream(&scope.id)?);
    match scope.product_owner.as_ref()? {
        DesignScopeOwner::Component(id) => definitions
            .iter()
            .any(|definition| definition.id == *id)
            .then(|| id.clone())
            .or_else(|| scope_definition(definitions, prefix)),
        DesignScopeOwner::Document if prefix.is_empty() => None,
        DesignScopeOwner::Document => scope_definition(definitions, prefix),
    }
}

/// State the parameters of a design that holds no body and no history, each
/// in a design scope of its document's own definition.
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
        .filter_map(|parameter| crate::ids::native_stream(&parameter.record))
        .map(crate::ids::document_prefix)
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
        .extend(scoped.into_iter().map(|definition| DesignScope {
            active_configuration: None,
            definition,
            roots: Vec::new(),
            active_arrangements: BTreeSet::new(),
            occurrences: BTreeMap::new(),
            current: Vec::new(),
            unproduced: BTreeSet::new(),
            unstated: None,
        }));
    ir.design.parameters.extend(projected);
    Ok(())
}

/// The definition whose design the document at `prefix` holds: the root
/// definition for the root document, and the definition that stands for a
/// referenced design otherwise.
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
        .find(|definition| crate::ids::member_definition_key(definition.id.as_str()) == Some(key))
        .map(|definition| definition.id.clone())
}

/// The file's root definition: the root component where its record stands for
/// the root, else the definition the decoder states in its stead.
fn root_definition(definitions: &[ProductDefinition]) -> ProductDefinitionId {
    definitions
        .iter()
        .find(|definition| definition.is_root())
        .map_or_else(crate::tree::file_root_id, |definition| {
            definition.id.clone()
        })
}

/// The definitions a scope spans and the bodies of its current state.
#[derive(Default)]
struct Span {
    definitions: BTreeSet<ProductDefinitionId>,
    bodies: BTreeSet<BodyId>,
}

/// The settled validator spans, keyed by document prefix, and their bodies.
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
                    .flat_map(|definition| {
                        definition.bodies.iter().chain(
                            definition
                                .instance_bodies
                                .iter()
                                .flat_map(|entry| &entry.bodies),
                        )
                    })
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
            definition: definition.clone(),
            roots: projected
                .containers
                .iter()
                .map(|container| container.id().clone())
                .collect(),
            active_configuration: None,
            active_arrangements: BTreeSet::new(),
            occurrences: BTreeMap::new(),
            current: Vec::new(),
            unproduced: BTreeSet::new(),
            unstated: None,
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
        for record in &ir.model.product_definitions {
            let own = scopes
                .iter()
                .find(|(_, (scoped, _))| scoped == &record.id)
                .map(|(prefix, _)| prefix.clone());
            let candidate = match &record.storage {
                _ if own.is_some() => own,
                Storage::Embedded => {
                    placers.nearest(crate::ids::document_prefix(record.id.as_str()), scopes)
                }
                Storage::File { .. } | Storage::External(_) => None,
            };
            if candidate.as_ref() == Some(prefix) {
                previous.insert(record.id.clone());
            }
        }
        assigned.bodies.clear();
        for record in &ir.model.product_definitions {
            if previous.contains(&record.id) && actual.contains(record.id.as_str()) {
                assigned.bodies.extend(
                    record
                        .bodies
                        .iter()
                        .chain(
                            record
                                .instance_bodies
                                .iter()
                                .flat_map(|entry| &entry.bodies),
                        )
                        .cloned(),
                );
            } else if (!record.bodies.is_empty()
                || record
                    .instance_bodies
                    .iter()
                    .any(|entry| !entry.bodies.is_empty()))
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

/// The definitions each scope holds by storage: its own definition and the
/// `Embedded` definitions of every document it is the nearest scope of. A
/// grouped scope can hold a definition it does not reach.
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
            Storage::Embedded => {
                placers.nearest(crate::ids::document_prefix(definition.id.as_str()), scopes)
            }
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
