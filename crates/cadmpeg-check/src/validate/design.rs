// SPDX-License-Identifier: Apache-2.0
//! Part 10 validation of the CADIR v11 design layer.
//!
//! The rules here are decided by reference lookup, counting, and in-IR
//! arithmetic over the design records, the current geometry, and the product
//! definitions. A rule about an operation's operands or names does not fire
//! on an `Unresolved` or `Native` operation.
//!
//! Every selection and construction of the design arenas is reached by a
//! typed walk of the record that holds it. A rule that reads a state checks
//! it only where the document stores it; an `Unread` selection, a `Native`
//! pick, and an operation whose operands are not stated are legal partial
//! statements that no rule about their operands checks.

mod caches;
mod configuration_rules;
pub(in crate::validate) mod configurations;
mod constructions;
mod containers;
mod dimensions;
pub(in crate::validate) mod evaluations;
pub(super) mod expressions;
mod fit;
#[cfg(test)]
pub(crate) mod fixture;
mod folds;
mod frames;
pub(super) mod index;
mod joins;
mod linkage;
pub(super) mod matching;
mod materials;
mod membership;
mod motion;
mod names;
pub(super) mod ops;
mod overrides;
mod parameter_records;
#[cfg(test)]
mod parameter_tests;
mod parameters;
mod picked;
mod programs;
mod references;
pub(super) mod resolved;
mod routes;
pub(super) mod selections;
mod sheet_metal;
mod sheets;
mod sketch_shape;
pub(super) mod states;
mod target_states;
pub(in crate::validate) mod tolerances;
mod walk;
mod welds;

#[cfg(test)]
mod tests;

use std::collections::HashSet;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::check::Ruled;

use cadmpeg_ir::design::configuration::Overrides;
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::names::TopoName;
use cadmpeg_ir::design::refs::Position;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::queries::design::{DesignRecords, MemberKey};
use cadmpeg_ir::report::check::{Check, Finding};

use index::DesignIndex;
use matching::Matchers;
use walk::{BoundDimension, Collect, SelectionView};

use cadmpeg_ir::design::construction::ConstructionView;
use cadmpeg_ir::design::walk::{Reference, Walk};

#[derive(Debug, Clone, Copy)]
enum Holder<'a> {
    Definition(&'a Feature),
    Owned {
        feature: &'a str,
        record: &'a str,
    },
    Record {
        record: &'a str,
        scope: Option<&'a ProductDefinitionId>,
    },
}

impl<'a> Holder<'a> {
    fn record(self) -> &'a str {
        match self {
            Self::Definition(feature) => feature.id.as_str(),
            Self::Owned { record, .. } | Self::Record { record, .. } => record,
        }
    }

    fn feature(self) -> Option<&'a str> {
        match self {
            Self::Definition(feature) => Some(feature.id.as_str()),
            Self::Owned { feature, .. } => Some(feature),
            Self::Record { .. } => None,
        }
    }
}

struct Held<'a> {
    holder: Holder<'a>,
    selections: Vec<SelectionView<'a>>,
    constructions: Vec<ConstructionView<'a>>,
    native_frames: Vec<&'a cadmpeg_ir::design::construction::FrameValue>,
    dimensions: Vec<BoundDimension<'a>>,
    unread: Vec<&'static str>,
    repeated_keys: Vec<&'a str>,
}

pub(super) fn check_design<'a>(
    ctx: &DecodeContext<'_>,
    records: std::sync::Arc<DesignRecords<'a>>,
    ids: &ModelIndex<'_>,
    matchers: &Matchers<'a>,
    findings: &mut Vec<Finding>,
) -> Result<DesignIndex<'a>, CodecError> {
    let ir = records.ir;
    let mut index = DesignIndex::with_records(records);
    if ir.design.is_empty() {
        linkage::check_scope(ir, findings);
        linkage::check_identities(ir, ids, findings);
        tolerances::check_definition_general_tolerances(ir, findings);
        if !ir.process.parameters.is_empty() {
            expressions::check_process_parameters(&index.records, findings);
        }
        return Ok(index);
    }
    let records = &index.records;
    linkage::check_linkage(records, ids, findings);
    containers::check_containers(records, findings);
    evaluations::check_evaluations(records, ctx.policy().limits.max_state_chain_depth, findings)?;
    evaluations::check_current_geometry(records, ids, findings);
    resolved::check_resolved_states(
        ctx,
        records,
        ids,
        matchers.extent_index()?,
        cadmpeg_core::parallelism(),
        findings,
    )?;
    configurations::check_configurations(records, findings);
    ops::check_operations(records, findings);
    overrides::check(records, findings);
    target_states::check(ir, findings);
    parameter_records::check_parameter_records(ctx, records, findings)?;
    programs::check_programs(records, findings);
    expressions::check_expressions(ctx, records, findings)?;
    tolerances::check_tolerances(records, findings);
    configuration_rules::check(records, findings);
    motion::check(records, findings);
    routes::check(records, findings);
    welds::check(records, findings);

    let _depth = ctx.enter_nested("IR design validation")?;
    let (held, dangling) = collect(ctx, ir, &index, ids)?;
    caches::check_caches(ctx, &index.records, ids, &held, findings)?;
    dimensions::check_dimensions(&index.records, &held, findings)?;
    index.add_dependencies(&held);
    sheet_metal::check(&index, findings);
    selections::check_dependency_cycles(&index, findings);
    let states = matchers.states();
    states.check_read()?;
    membership::check(&index, states, findings);
    joins::check(&index, ids, states, findings);
    names::check(ctx, &index, states, &held, findings)?;
    selections::check(ctx, &index, matchers, &held, ids.native_view(), findings)?;
    selections::check_template_inputs(&index.records, &held, findings);
    constructions::check(&index, &held, findings);
    ops::check_unread(&index.records, &held, findings);
    ops::check_native_keys(&held, findings);
    folds::check(&index, matchers, &held, findings);
    picked::check(&index, matchers, findings)?;
    sheets::check(&index, findings);
    materials::check(&index, ids, matchers, findings);
    references::report(dangling, findings);
    Ok(index)
}

/// The features that each state of a design depends on (§5.3), by the order
/// that the rule on the features a name mentions reads (§5.7, Order).
pub struct StateDependencies<'a>(DesignIndex<'a>);

impl<'a> StateDependencies<'a> {
    /// Indexes the design of `ir`. A decoder calls it when the containers and
    /// the operations are final, before it states a name table.
    ///
    /// # Errors
    ///
    /// Returns the refusal of the session where the walk of the design passes
    /// one of its limits.
    pub fn new(ctx: &DecodeContext<'_>, ir: &'a CadIr) -> Result<Self, CodecError> {
        let mut index = DesignIndex::with_records(std::sync::Arc::new(DesignRecords::new(ir)));
        let _depth = ctx.enter_nested("IR design dependency order")?;
        let ids = ModelIndex::new_model_only(ir);
        let (held, _) = collect(ctx, ir, &index, &ids)?;
        index.add_dependencies(&held);
        Ok(Self(index))
    }

    /// The features that the state at `at` depends on.
    #[must_use]
    pub fn features(&self, at: &'a Position) -> StateFeatures<'a> {
        StateFeatures(self.0.state_features(index::StateAt::Position(at)))
    }
}

/// The features that one state depends on, and so the names it may hold.
/// Where the design does not state them, the rule checks no name of the state
/// and every name may stay; [`Default`] is that answer.
#[derive(Debug, Clone, Default)]
pub struct StateFeatures<'a>(Option<std::rc::Rc<HashSet<&'a str>>>);

impl<'a> FromIterator<&'a str> for StateFeatures<'a> {
    /// The state that depends on exactly `features`.
    fn from_iter<I: IntoIterator<Item = &'a str>>(features: I) -> Self {
        Self(Some(std::rc::Rc::new(features.into_iter().collect())))
    }
}

impl<'a> StateFeatures<'a> {
    /// Whether the state depends on `feature`, or does not state what it
    /// depends on.
    #[must_use]
    pub fn holds(&self, feature: &FeatureId) -> bool {
        self.0
            .as_ref()
            .is_none_or(|features| features.contains(feature.as_str()))
    }

    /// Whether the state may hold `name`: it holds every feature that the name
    /// mentions, at any depth.
    #[must_use]
    pub fn may_name(&self, name: &TopoName) -> bool {
        name.features().all(|feature| self.holds(feature))
    }

    /// The features that the design states for the state.
    pub fn stated(&self) -> impl Iterator<Item = &'a str> + '_ {
        self.0.iter().flat_map(|features| features.iter().copied())
    }
}

type Walked<'a> = (Vec<Held<'a>>, Vec<(&'a str, Reference<'a>)>);

struct Gather<'a, 'v, 'idx> {
    ctx: &'v DecodeContext<'v>,
    resolver: references::Resolver<'a, 'v, 'idx>,
    held: Vec<Held<'a>>,
    dangling: Vec<(&'a str, Reference<'a>)>,
}

impl<'a> Gather<'a, '_, '_> {
    fn walk(&mut self, id: &'a str, record: &'a impl Walk) -> Result<Collect<'a>, CodecError> {
        let mut into = Collect::default();
        record.walk(self.ctx, &mut into)?;
        let dangling = self.resolver.dangling(std::mem::take(&mut into.references));
        self.dangling
            .extend(dangling.into_iter().map(|reference| (id, reference)));
        Ok(into)
    }

    fn add(&mut self, holder: Holder<'a>, record: &'a impl Walk) -> Result<(), CodecError> {
        let into = self.walk(holder.record(), record)?;
        if !into.selections.is_empty()
            || !into.constructions.is_empty()
            || !into.native_frames.is_empty()
            || !into.dimensions.is_empty()
            || !into.unread.is_empty()
            || !into.repeated_keys.is_empty()
        {
            self.held.push(Held {
                holder,
                selections: into.selections,
                constructions: into.constructions,
                native_frames: into.native_frames,
                dimensions: into.dimensions,
                unread: into.unread,
                repeated_keys: into.repeated_keys,
            });
        }
        Ok(())
    }
}

fn collect<'a>(
    ctx: &DecodeContext<'_>,
    ir: &'a CadIr,
    index: &DesignIndex<'a>,
    ids: &ModelIndex<'_>,
) -> Result<Walked<'a>, CodecError> {
    let design = &ir.design;
    let mut gather = Gather {
        ctx,
        resolver: references::Resolver::new(&index.records, ids),
        held: Vec::new(),
        dangling: Vec::new(),
    };
    let owned_by_sketch =
        |sketch: &'a str, record: &'a str| match index.records.sketches.get(sketch) {
            Some(sketch) => Holder::Owned {
                feature: sketch.owner.as_str(),
                record,
            },
            None => Holder::Record {
                record,
                scope: None,
            },
        };
    let owned_by_spatial =
        |sketch: &'a str, record: &'a str| match index.records.spatial_sketches.get(sketch) {
            Some(sketch) => Holder::Owned {
                feature: sketch.owner.as_str(),
                record,
            },
            None => Holder::Record {
                record,
                scope: None,
            },
        };
    for feature in &design.features {
        gather.add(Holder::Definition(feature), feature)?;
    }
    for sketch in &design.sketches {
        let holder = Holder::Owned {
            feature: sketch.owner.as_str(),
            record: sketch.id.as_str(),
        };
        gather.add(holder, sketch)?;
    }
    for sketch in &design.spatial_sketches {
        let holder = Holder::Owned {
            feature: sketch.owner.as_str(),
            record: sketch.id.as_str(),
        };
        gather.add(holder, sketch)?;
    }
    for entity in &design.sketch_entities {
        gather.add(
            owned_by_sketch(entity.sketch.as_str(), entity.id.as_str()),
            entity,
        )?;
    }
    for constraint in &design.sketch_constraints {
        gather.add(
            owned_by_sketch(constraint.sketch.as_str(), constraint.id.as_str()),
            constraint,
        )?;
    }
    for entity in &design.spatial_sketch_entities {
        gather.add(
            owned_by_spatial(entity.sketch.as_str(), entity.id.as_str()),
            entity,
        )?;
    }
    for constraint in &design.spatial_sketch_constraints {
        gather.add(
            owned_by_spatial(constraint.sketch.as_str(), constraint.id.as_str()),
            constraint,
        )?;
    }
    for parameter in &design.parameters {
        let holder = match &parameter.owner {
            Some(cadmpeg_ir::design::parameter::ParameterOwner::Feature(feature)) => {
                Holder::Owned {
                    feature: feature.as_str(),
                    record: parameter.id.as_str(),
                }
            }
            _ => Holder::Record {
                record: parameter.id.as_str(),
                scope: Some(&parameter.scope),
            },
        };
        gather.add(holder, parameter)?;
    }
    for program in &design.programs {
        let holder = Holder::Record {
            record: program.id.as_str(),
            scope: Some(&program.scope),
        };
        gather.add(holder, program)?;
    }
    for rule in &design.sheet_metal_rules {
        let holder = Holder::Record {
            record: rule.id.as_str(),
            scope: Some(&rule.scope),
        };
        gather.add(holder, rule)?;
    }
    for record in &design.welds {
        let holder = Holder::Record {
            record: record.id.as_str(),
            scope: Some(&record.scope),
        };
        gather.add(holder, record)?;
    }
    for record in &design.cable_routes {
        let holder = Holder::Record {
            record: record.id.as_str(),
            scope: Some(&record.scope),
        };
        gather.add(holder, record)?;
    }
    for record in &design.motion_studies {
        let holder = Holder::Record {
            record: record.id.as_str(),
            scope: Some(&record.scope),
        };
        gather.add(holder, record)?;
    }
    for record in &design.motion_traces {
        let holder = Holder::Record {
            record: record.id.as_str(),
            scope: Some(&record.scope),
        };
        gather.add(holder, record)?;
    }
    for record in &design.contact_sets {
        let holder = Holder::Record {
            record: record.id.as_str(),
            scope: Some(&record.scope),
        };
        gather.add(holder, record)?;
    }
    for record in &design.configuration_rules {
        let holder = Holder::Record {
            record: record.id.as_str(),
            scope: Some(&record.scope),
        };
        gather.add(holder, record)?;
    }
    for configuration in &design.configurations {
        let holder = Holder::Record {
            record: configuration.id.as_str(),
            scope: Some(&configuration.scope),
        };
        gather.add(holder, configuration)?;
        for (feature, definition) in definitions(&configuration.overrides) {
            let record = configuration.id.as_str();
            gather.add(Holder::Owned { feature, record }, definition)?;
        }
    }
    for arrangement in &design.arrangements {
        let holder = Holder::Record {
            record: arrangement.id.as_str(),
            scope: Some(&arrangement.scope),
        };
        gather.add(holder, arrangement)?;
        for (feature, definition) in definitions(&arrangement.overrides) {
            let record = arrangement.id.as_str();
            gather.add(Holder::Owned { feature, record }, definition)?;
        }
    }
    for container in &design.containers {
        let id = container.id().as_str();
        let holder = Holder::Record {
            record: id,
            scope: index.scope_of(MemberKey::Container(id)),
        };
        gather.add(holder, container)?;
    }
    for scope in &design.scopes {
        let holder = Holder::Record {
            record: scope.definition.as_str(),
            scope: Some(&scope.definition),
        };
        gather.add(holder, scope)?;
    }
    for publication in &design.publications {
        gather.walk(publication.id.as_str(), publication)?;
    }
    Ok((gather.held, gather.dangling))
}

fn definitions(overrides: &Overrides) -> impl Iterator<Item = (&str, &FeatureDefinition)> {
    let states = overrides.features.iter();
    states.filter_map(|(feature, state)| Some((feature.as_str(), state.definition.as_ref()?)))
}

pub(super) fn error(findings: &mut Vec<Finding>, entity: &str, message: Ruled<'_>) {
    crate::validate::record_error(findings, Check::Design, entity, message);
}

/// Records that `entity` names `target`, which is not where the design needs it.
fn missing_record(findings: &mut Vec<Finding>, entity: &str, target: &str, message: Ruled<'_>) {
    crate::validate::record_missing(findings, Check::Design, entity, target, message);
}

fn warning(findings: &mut Vec<Finding>, entity: &str, message: Ruled<'_>) {
    crate::validate::record_warning(findings, Check::Design, entity, message);
}
