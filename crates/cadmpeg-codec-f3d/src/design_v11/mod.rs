// SPDX-License-Identifier: Apache-2.0
//! The CADIR v11 design layer of a Fusion design (part 5 of the CADIR v11
//! specification), projected from the decoder's timeline records and its v10
//! records.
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
//! it (§6.1). A sketch whose owner has no item of a listing timeline is the
//! operation of a member of one unordered `Group` of its document's scope, a
//! root after the timelines; a document whose streams list no item and hold
//! such a sketch, or a construction plane, axis, or point, has a scope whose
//! roots are that group, with its sketches and construction features as
//! members, and whose bodies are unproduced (§5.2, §5.5). A document with
//! neither has no scope.
//!
//! A scope spans its definition and the embedded component definitions below
//! it; where it spans several, each feature names the component the decoder
//! lists it under. The scope holds the parameters (§5.12) and configurations
//! (§5.11) of its document, and its current state, at the rollback marker of
//! its first timeline, holds the bodies of the definitions it spans. The user
//! parameters and configuration rows of a referenced design without a scope
//! of its own belong to no scope here, and a loss names each of them.

pub(crate) mod configurations;
mod datum;
pub(crate) mod joint;
mod operation;
pub(crate) mod parameters;
mod pattern;
mod sheet_metal;
mod sketch;
mod split;
mod states;
#[cfg(test)]
mod tests;
mod thread;
mod timeline;

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_core::decode::{DecodeContext, DecodeDepth};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::container::{Container, Rollback};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::evaluation::{CurrentState, EvaluationStatus};
use cadmpeg_ir::design::feature::Feature;
use cadmpeg_ir::design::ids::ContainerId;
use cadmpeg_ir::design::ops::sketch::{RadialMeasure, SketchRelation};
use cadmpeg_ir::design::refs::{Member, Position};
use cadmpeg_ir::design::scope::DesignScope;
use cadmpeg_ir::features::FeatureId;
use cadmpeg_ir::ids::{BodyId, ProductDefinitionId};
use cadmpeg_ir::products::{ProductDefinition, Storage};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::UnknownRecord;
use cadmpeg_ir::{CadIr, SourceFidelity};

use crate::container::ContainerScan;
use crate::loss::F3dLossCode;
use crate::records::entity_header::{DesignFeatureTimeline, SegmentType};
use crate::records::feature::scope::DesignScopeTailFlags;

/// The native arena that holds the timeline records.
const TIMELINES: &str = "design_feature_timelines";
/// The native arena that holds the `MetaStream` type tables.
const TYPES: &str = "design_types";
/// The native arena that holds the parameter scopes.
const SCOPES: &str = "design_parameter_scopes";
/// The native arena that holds the ASM histories.
const HISTORIES: &str = "asm_histories";

/// The tail flags of one parameter scope.
#[derive(serde::Deserialize)]
struct ScopeTail {
    id: String,
    record_index: u32,
    tail_flags: Option<DesignScopeTailFlags>,
}

/// The sources of the stored states of a single Fusion document.
pub(crate) struct StoredStates<'a> {
    /// The archive of the document.
    pub(crate) scan: &'a ContainerScan<'a>,
    /// The ASM history of each parameter scope that binds one, by scope id.
    pub(crate) scope_histories: &'a HashMap<String, String>,
    /// The owner that the component-ownership rule gives each history-only
    /// body-map pair, by pair id.
    pub(crate) history_owners: &'a HashMap<String, crate::design::components::HistoryPairOwner>,
    /// The retained source records of the document.
    pub(crate) fidelity: &'a SourceFidelity,
}

/// Project the design of a decoded Fusion document into `ir.design`, beside
/// its v10 records, and push what it leaves unstated to `losses`. The root
/// definition is already stated. The stored states of the root scope's
/// timeline are read from `sources`. Returns the native records that the
/// evaluations reference and the document does not hold.
pub(crate) fn project(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    depth: DecodeDepth,
    joint_roots: &joint::RootOperands,
    sources: Option<&StoredStates<'_>>,
    losses: &mut Vec<LossNote>,
) -> Result<Vec<UnknownRecord>, CodecError> {
    if depth < DecodeDepth::Design {
        return Ok(Vec::new());
    }
    let Some(namespace) = ir.native.namespace("f3d") else {
        return Ok(Vec::new());
    };
    let timelines = namespace.arena_as_for_decode::<DesignFeatureTimeline>(ctx, TIMELINES)?;
    if ir.model.sketches.is_empty()
        && ir.model.spatial_sketches.is_empty()
        && timelines
            .iter()
            .all(|timeline| timeline.frame().items().is_empty())
        && !ir
            .model
            .features
            .iter()
            .any(|feature| sketch::construction(feature.evaluation.definition().operation()))
    {
        return Ok(Vec::new());
    }
    let types = namespace.arena_as_for_decode::<SegmentType>(ctx, TYPES)?;
    let stored_histories = namespace
        .arenas()
        .iter()
        .any(|(name, records)| name.as_str() == HISTORIES && !records.is_empty());
    let scope_tails = namespace.arena_as_for_decode::<ScopeTail>(ctx, SCOPES)?;
    let tail_flags: timeline::TailFlags<'_> = scope_tails
        .iter()
        .filter_map(|scope| {
            Some((
                (
                    crate::ids::native_stream(&scope.id)?,
                    u64::from(scope.record_index),
                ),
                scope.tail_flags?,
            ))
        })
        .collect();
    let current = ir
        .geometry
        .bodies
        .iter()
        .map(|body| body.id.as_str())
        .collect::<BTreeSet<_>>();
    let scope_records = namespace
        .arena_as_for_decode::<crate::records::feature::scope::DesignParameterScope>(
            ctx,
            "design_parameter_scopes",
        )?;
    let joint_records = if ir.model.assembly_joints.is_empty() {
        None
    } else {
        Some(JointRecords {
            motions: namespace.arena_as_for_decode(ctx, "design_joint_motions")?,
            carriers: namespace.arena_as_for_decode(ctx, "design_component_occurrences")?,
            references: namespace.arena_as_for_decode(ctx, "xref_references")?,
        })
    };
    let documents = timeline::project(
        ctx,
        &ir.model.features,
        &timelines,
        &types,
        &timeline::ScopeInputs {
            records: &scope_records,
            tail_flags: &tail_flags,
        },
        &current,
        losses,
    )?;
    let tails: states::Tails<'_> = scope_records
        .iter()
        .filter_map(|scope| {
            let key = (
                crate::ids::native_stream(&scope.id)?,
                u64::from(scope.record_index),
            );
            Some((
                key,
                states::Tail {
                    state: scope.history_state_id(),
                    previous: scope.previous_history_state_id(),
                    flags: tail_flags.get(&key).copied(),
                    history: sources
                        .and_then(|sources| sources.scope_histories.get(&scope.id))
                        .map(String::as_str),
                },
            ))
        })
        .collect();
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
    for (prefix, owners) in sketch::outside(&ir.model, &restated, &listing, losses)? {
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
        sketch::hold(ctx, &prefix, owners, into)?;
    }
    definitions.extend(
        scopes
            .iter()
            .map(|(prefix, (definition, _))| (prefix.clone(), definition.clone())),
    );
    let mut scoped_parameters;
    let scoped_configurations;
    {
        let features = scopes
            .values()
            .flat_map(|(_, projected)| &projected.features)
            .map(|feature| feature.id.as_str())
            .collect::<BTreeSet<_>>();
        let places = match ir.native.namespace("f3d") {
            Some(namespace) => parameters::owner_places(ctx, namespace)?,
            None => HashMap::new(),
        };
        scoped_parameters = parameters::project(
            &ir.model.parameters,
            &places,
            &definitions,
            &hosted_prefixes,
            &features,
            losses,
        );
        scoped_configurations = configurations::project(
            &ir.model.configurations,
            &definitions,
            &hosted_prefixes,
            &features,
            &scoped_parameters,
            losses,
        );
    }
    let curves = namespace
        .arena_as_for_decode::<crate::records::sketch_geometry::SketchCurveIdentity>(
            ctx,
            "sketch_curve_identities",
        )?;
    let points = namespace.arena_as_for_decode::<crate::records::sketch_geometry::SketchPoint>(
        ctx,
        "sketch_points",
    )?;
    let incidence = sketch::Incidence::from_records(&curves, &points);
    let mut spans = span(&ir.model.product_definitions, &placers, &scopes);
    restrict_group_spans(ir, &scopes, &mut spans, losses);
    let mut sketches = sketch::Sketches::default();
    let owners = ir
        .model
        .features
        .iter()
        .filter_map(|feature| Some((&feature.id, feature.product_definition.as_ref()?)))
        .collect::<HashMap<_, _>>();
    let joints = joint_records.as_ref().map(|records| {
        records
            .inputs(&ir.model, &scope_records)
            .with_roots(joint_roots)
    });
    let mut restated = Vec::new();
    let mut root = None;
    let mut unwalked = Vec::new();
    for (prefix, (definition, mut projected)) in scopes {
        let Span {
            definitions: spanned,
            bodies,
        } = spans.remove(&prefix).unwrap_or_default();
        if spanned.len() > 1 {
            let mut withheld = BTreeMap::<&ProductDefinitionId, usize>::new();
            for feature in &mut projected.features {
                let owner = owners
                    .get(&feature.id)
                    .copied()
                    .filter(|owner| spanned.contains(*owner));
                feature.component = owner.and_then(|owner| member_component(feature, owner));
                if let (Some(owner), None) = (owner, &feature.component) {
                    *withheld.entry(owner).or_default() += 1;
                }
            }
            for (owner, count) in withheld {
                losses.push(F3dLossCode::HistoryMemberComponentUnstated.note(format!(
                    "{count} features of the document {prefix:?} name no component: their owner {owner} stands in an archive member whose scope the checker reads as spanning the files its occurrences place"
                )));
            }
        }
        if let Some(joints) = &joints {
            restated.extend(joint::project(
                &mut projected.features,
                &definition,
                joints,
                losses,
            ));
        }
        let bodiless = bodies.is_empty();
        let (current, unproduced) = match projected.containers.first() {
            Some(Container::Ordered {
                id,
                members,
                rollback,
                ..
            }) => {
                let at = rollback_position(id, members, rollback.as_ref());
                if prefix.is_empty() && !bodiless {
                    root = Some(states::Scope {
                        definition: definition.clone(),
                        at: at.clone(),
                        bodies: bodies.clone(),
                        members: members.clone(),
                        items: std::mem::take(&mut projected.items),
                    });
                }
                let current = (!bodiless)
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
            Some(Container::Unordered { .. }) => (Vec::new(), bodies),
            None => continue,
        };
        let unordered = projected
            .containers
            .iter()
            .filter_map(|container| match container {
                Container::Unordered { members, .. } => Some(members),
                Container::Ordered { .. } => None,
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
        sketch::project(
            &sketch::Scope {
                ctx,
                model: &ir.model,
                incidence: &incidence,
                linear: ir.tolerances.linear.get(),
                definition: &definition,
                unordered: &unordered,
                parameters: &in_scope,
            },
            &mut projected.features,
            &mut sketches,
            losses,
        )?;
        ctx.charge_entities(1, "project F3D v11 design scope")?;
        ir.design.scopes.push(DesignScope {
            active_configuration: scoped_configurations.active.get(&definition).cloned(),
            definition: definition.clone(),
            roots: projected
                .containers
                .iter()
                .map(|container| container.id().clone())
                .collect(),
            active_arrangements: BTreeSet::new(),
            occurrences: BTreeMap::new(),
            current,
            unproduced,
        });
        let first_container = ir.design.containers.len();
        ir.design.containers.extend(projected.containers);
        ir.design.features.extend(projected.features);
        if stored_histories {
            unwalked.push((
                definition,
                prefix,
                bodiless,
                first_container..ir.design.containers.len(),
            ));
        }
    }
    joint::record(&mut ir.model, restated);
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
    let diameter_parameters = ir
        .design
        .sketch_constraints
        .iter()
        .filter_map(|constraint| match &constraint.relation {
            SketchRelation::Radial {
                measure: RadialMeasure::Diameter,
                value: Dimension::Parameter(parameter) | Dimension::Negated(parameter),
                ..
            } => Some(parameter),
            _ => None,
        })
        .collect::<BTreeSet<_>>();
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
    sheet_metal::project(ctx, ir, &definitions, losses)?;
    thread::project(ctx, ir, losses)?;
    for (definition, prefix, bodiless, range) in unwalked {
        unread_scope(
            ir,
            &definition,
            &prefix,
            bodiless,
            &ir.design.containers[range],
            losses,
        );
    }
    match (root, sources) {
        (Some(root), Some(sources)) => {
            return states::project(ctx, ir, sources, &root, &tails, losses);
        }
        (Some(root), None) if stored_histories => {
            losses.push(F3dLossCode::HistoryStatesUnread.note(format!(
                "scope {}: the states after its timeline items are not stated: the ASM histories of an archive member are not read.",
                root.definition
            )));
        }
        _ => {}
    }
    Ok(Vec::new())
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

/// The native records a joint feature reads beside its scope record.
struct JointRecords {
    motions: Vec<crate::records::feature::joint_motion::DesignJointMotion>,
    carriers: Vec<crate::records::feature::assembly_features::DesignComponentOccurrence>,
    references: Vec<crate::records::xref::XrefReference>,
}

impl JointRecords {
    fn inputs<'a>(
        &'a self,
        model: &'a cadmpeg_ir::document::Model,
        scopes: &'a [crate::records::feature::scope::DesignParameterScope],
    ) -> joint::Inputs<'a> {
        let joined = model
            .assembly_joints
            .iter()
            .filter_map(|joint| joint.native_ref.as_deref())
            .collect::<BTreeSet<_>>();
        let sources = scopes
            .iter()
            .filter(|scope| joined.contains(scope.id.as_str()))
            .filter_map(|scope| {
                let stream = crate::ids::native_stream(&scope.id)?;
                let group = crate::design::assembly::rigid_as_built_scope(scope);
                let motions =
                    crate::design::assembly::scope_joint_motions(scope, stream, &self.motions);
                Some((
                    scope.id.as_str(),
                    joint::Source {
                        as_built: !group
                            && scope.kind()
                                == crate::records::feature::scope::DesignFeatureKind::AsBuilt,
                        group,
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
            &model.features,
            &model.assembly_joints,
            sources,
            joint::Places::new(
                &model.product_definitions,
                &model.occurrences,
                crate::design::assembly::operand_keys::OperandKeys::new(
                    &self.carriers,
                    &self.references,
                    scopes,
                ),
            ),
        )
    }
}

/// The component a feature names: `owner`, for a feature of the root
/// document. The span above counts the definitions each document hosts, which
/// does not match the span of an archive member's own scope: naming the owner
/// of a member's feature, even one that stands in the member's own document,
/// makes the checker read the scope as spanning the files its occurrences
/// place. A member's feature names no component.
fn member_component(feature: &Feature, owner: &ProductDefinitionId) -> Option<ProductDefinitionId> {
    let stream = feature
        .native_ref
        .as_deref()
        .and_then(crate::ids::native_stream)?;
    timeline::document_prefix(stream)
        .is_empty()
        .then(|| owner.clone())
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

/// What each scope spans, keyed by document prefix: its own definition and
/// every `Embedded` definition without a scope that its document stores, or
/// the nearest scope that holds the records of that document (§5.1). A
/// definition stored as a file of its own, or held outside the document, is
/// spanned by no scope here.
fn span<T>(
    definitions: &[ProductDefinition],
    placers: &Placers,
    scopes: &BTreeMap<String, (ProductDefinitionId, T)>,
) -> BTreeMap<String, Span> {
    let mut out = BTreeMap::<String, Span>::new();
    for definition in definitions {
        let own = scopes
            .iter()
            .find(|(_, (scoped, _))| scoped == &definition.id)
            .map(|(prefix, _)| prefix.clone());
        let prefix = match &definition.storage {
            _ if own.is_some() => own,
            Storage::Embedded => {
                placers.nearest(timeline::document_prefix(definition.id.as_str()), scopes)
            }
            Storage::File { .. } | Storage::External(_) => None,
        };
        if let Some(prefix) = prefix {
            let span = out.entry(prefix).or_default();
            span.definitions.insert(definition.id.clone());
            span.bodies.extend(definition.bodies.iter().cloned());
        }
    }
    out
}

fn restrict_group_spans(
    ir: &CadIr,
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
        })
        .collect();
    let owners = ir
        .model
        .features
        .iter()
        .filter_map(|feature| Some((&feature.id, feature.product_definition.as_ref()?)))
        .collect::<HashMap<_, _>>();
    for (prefix, (_, projected)) in scopes {
        let spanned = spans.get(prefix).map(|span| &span.definitions);
        probe
            .design
            .containers
            .extend(projected.containers.iter().cloned());
        for feature in &projected.features {
            let mut feature = feature.clone();
            if let Some(spanned) = spanned.filter(|spanned| spanned.len() > 1) {
                let owner = owners
                    .get(&feature.id)
                    .copied()
                    .filter(|owner| spanned.contains(*owner));
                feature.component = owner.and_then(|owner| member_component(&feature, owner));
            }
            probe.design.features.push(feature);
        }
    }
    for (prefix, (definition, projected)) in scopes {
        if !grouped(projected) {
            continue;
        }
        let actual = probe.spanned_definitions(definition);
        let Some(assigned) = spans.get_mut(prefix) else {
            continue;
        };
        let previous = assigned.definitions.clone();
        assigned.bodies.clear();
        for record in &ir.model.product_definitions {
            if previous.contains(&record.id) && actual.contains(record.id.as_str()) {
                assigned.bodies.extend(record.bodies.iter().cloned());
            } else if !record.bodies.is_empty() && previous.contains(&record.id) {
                losses.push(F3dLossCode::DesignScopeBodyUnspanned.note(format!(
                    "definition {} retains its bodies in the model: sketch group scope {definition} does not span it", record.id
                )));
            }
        }
    }
}
