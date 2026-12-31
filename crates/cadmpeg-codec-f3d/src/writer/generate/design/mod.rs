// SPDX-License-Identifier: Apache-2.0
//! The forms of a design scope (cadir-v11.md §3.4, Features without their
//! state). The geometry-true form writes the scope's parameters, and one
//! stored-geometry feature of the current bodies where the writer cannot
//! write every feature with its state. The history-true form writes the run
//! of features before the first feature it cannot write with its state,
//! then the timeline marker, then the later features rolled back without
//! their states; where the run holds no feature the writer writes with its
//! state, the marker stands before the first stateful feature and the
//! design holds no body.
//!
//! It runs where no native Design record is written and the document holds a
//! design scope for its root definition. It charges a loss for every design
//! scope, container, feature and parameter it does not write, for the root
//! scope's configuration, arrangements and occurrence states, for every
//! current state's `Stale` or `Failed` status and poses, and for every stored
//! evaluation. A failure here is a [`super::reduce::Stage::NeutralDesign`]
//! failure. A failure that names its records ([`Culprit`]) drops those
//! records and each record that needs them: a rolled-back item, a sketch, a
//! construction plane with the sketches on it, or a sketch dimension alone;
//! for the records or the history state of the item of a feature written
//! with its state, the history-true form ends the run at that feature,
//! where the items before it keep their states and result bodies
//! ([`held_state`]), and the geometry-true form writes the Base Feature; a
//! dropped sketch also ends the history-true run at the first item on it;
//! for the records of a [`Part`] that name no one record, that part. The
//! other fallbacks, in [`Part`] order, write the sketches without their
//! dimensions, the geometry item in the Base Feature, the design without its
//! construction planes and the sketches on them, the design without its
//! `Sketch` items, then no design ([`dropped_records`]).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

mod base_feature;
pub(super) mod configurations;
pub(super) mod expression;
mod extrude;
pub(super) mod frames;
pub(super) mod history;
mod item;
pub(in crate::writer) mod parameters;
mod revolve;
mod roster;
pub(super) mod shapes;
mod sketch;
#[cfg(test)]
mod tests;
mod types;

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_core::decode::ResourceLimits;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::{
    ArenaDisposition, DesignArenaDispositions, ListedExportLoss, MissingStateForm,
};
use cadmpeg_ir::design::container::{Container, Rollback, UnorderedKind};
use cadmpeg_ir::design::evaluation::{CurrentState, Evaluation, EvaluationStatus};
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ids::EvaluationId;
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::design::ids::{SketchConstraintId, SketchId};
use cadmpeg_ir::design::names::TopoName;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::design::parameter::ParameterOwner;
use cadmpeg_ir::design::refs::{Evaluated, Member, Position};
use cadmpeg_ir::design::scope::DesignScope;
use cadmpeg_ir::design::selection::StepRef;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::products::first_listing;
use cadmpeg_ir::queries::state_view::{ResolvedState, StateResolutionError};
use cadmpeg_ir::queries::timeline::Timelines;
use cadmpeg_ir::report::export::LoweringReport;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_lower::freeze::{Effect, FreezeCut, Step, Timeline};
use cadmpeg_lower::lowering::lowering_report;

use super::presentation::GeneratedDesignRegistry;
use super::records::ParameterRecords;
use super::reduce::named_loss;
use crate::loss::F3dLossCode;
use base_feature::BaseFeaturePlan;
use cadmpeg_f3d_native::native::F3dNative;
use frames::DesignRecords;
use item::{Decision, Item, Run};
use parameters::ParameterPlan;
use sketch::SketchPlan;

pub(super) const MIN_LINEAR_TOLERANCE: f64 = 1e-5;
use crate::design::parameters::DESIGN_LENGTH_TO_MILLIMETRE as MM_PER_CM;

#[cfg(test)]
thread_local! {
    static FAIL_NEXT_PLAN: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
thread_local! {
    static FAIL_ENDED_PLANS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
thread_local! {
    static FAIL_NEXT_SKETCHES: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
fn requested_sketch_failure() -> Option<cadmpeg_core::CodecError> {
    FAIL_NEXT_SKETCHES
        .with(|fail| fail.replace(false))
        .then(|| {
            cadmpeg_core::CodecError::NotImplemented("a test failure of the sketch records".into())
        })
}

#[cfg(test)]
thread_local! {
    static FAIL_NEXT_PLANES: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
fn requested_plane_failure() -> Option<cadmpeg_core::CodecError> {
    FAIL_NEXT_PLANES.with(|fail| fail.replace(false)).then(|| {
        cadmpeg_core::CodecError::NotImplemented("a test failure of the plane records".into())
    })
}

#[cfg(test)]
thread_local! {
    static FAIL_NEXT_DIMENSIONS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
fn requested_dimension_failure() -> Option<cadmpeg_core::CodecError> {
    FAIL_NEXT_DIMENSIONS
        .with(|fail| fail.replace(false))
        .then(|| {
            cadmpeg_core::CodecError::NotImplemented(
                "a test failure of the dimension records".into(),
            )
        })
}

#[cfg(test)]
thread_local! {
    static HIDE_NEXT_RESULT_BODY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
thread_local! {
    static FAIL_RECORDS: std::cell::RefCell<BTreeSet<String>> =
        const { std::cell::RefCell::new(BTreeSet::new()) };
}

#[cfg(test)]
fn hide_requested_body<'a>(written: Vec<&'a BodyId>, items: &[Item<'_>]) -> Vec<&'a BodyId> {
    let Some(hidden) = items.last().and_then(Item::body) else {
        return written;
    };
    if !HIDE_NEXT_RESULT_BODY.with(|hide| hide.replace(false)) {
        return written;
    }
    written.into_iter().filter(|body| *body != hidden).collect()
}

#[cfg(test)]
fn requested_record_failure(id: &impl std::fmt::Display) -> Option<cadmpeg_core::CodecError> {
    let id = id.to_string();
    FAIL_RECORDS
        .with(|fail| fail.borrow().contains(&id))
        .then(|| {
            cadmpeg_core::CodecError::NotImplemented(format!(
                "a test failure of the records of {id}"
            ))
        })
}

#[cfg(test)]
pub(super) fn requested_test_failure() -> Option<cadmpeg_core::CodecError> {
    FAIL_NEXT_PLAN.with(|fail| {
        let left = fail.get().checked_sub(1)?;
        fail.set(left);
        Some(cadmpeg_core::CodecError::NotImplemented(
            "a test failure of the design module".into(),
        ))
    })
}

pub(super) const DROPPED: DesignArenaDispositions = DesignArenaDispositions {
    scopes: ArenaDisposition::Dropped,
    containers: ArenaDisposition::Dropped,
    features: ArenaDisposition::Dropped,
    parameters: ArenaDisposition::Dropped,
    evaluations: ArenaDisposition::Dropped,
    ..DesignArenaDispositions::uniform(ArenaDisposition::Omitted)
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Part {
    Dimensions,
    Item,
    Planes,
    Sketches,
}

impl Part {
    const ORDER: [Self; 4] = [Self::Dimensions, Self::Item, Self::Planes, Self::Sketches];
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Culprit {
    Item { feature: FeatureId, rolled: bool },
    Sketch(SketchId),
    Plane(Vec<SketchId>),
    Dimension(SketchConstraintId),
    Part(Part),
    History(Option<FeatureId>),
}

#[derive(Debug)]
pub(super) struct RecordFailure {
    pub(super) error: CodecError,
    pub(super) culprit: Option<Culprit>,
}

impl RecordFailure {
    pub(super) fn or_named(self, culprit: impl FnOnce() -> Culprit) -> Self {
        Self {
            culprit: self.culprit.or_else(|| Some(culprit())),
            ..self
        }
    }
}

impl From<CodecError> for RecordFailure {
    fn from(error: CodecError) -> Self {
        Self {
            error,
            culprit: None,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub(super) struct Fallback {
    dropped: Vec<(Part, String)>,
    fault: Option<ItemFault>,
    ends: BTreeMap<FeatureId, String>,
    rolled: BTreeMap<FeatureId, String>,
    sketches: BTreeMap<SketchId, String>,
    dimensions: BTreeMap<SketchConstraintId, String>,
}

#[derive(Clone, Debug)]
enum ItemFault {
    History(Option<FeatureId>),
    Records(FeatureId),
}

impl Fallback {
    fn reason(&self, part: Part) -> Option<&str> {
        self.dropped
            .iter()
            .find(|(dropped, _)| *dropped == part)
            .map(|(_, reason)| reason.as_str())
    }

    pub(super) fn drops_items(&self) -> bool {
        self.reason(Part::Item).is_some()
    }

    fn item_failure(&self) -> Option<(String, Option<&FeatureId>)> {
        let reason = self.reason(Part::Item)?;
        Some(match &self.fault {
            Some(ItemFault::History(cause)) => (history_reason(reason), cause.as_ref()),
            Some(ItemFault::Records(feature)) => (records_reason(reason), Some(feature)),
            None => (records_reason(reason), None),
        })
    }

    fn drops_rolled_items(&self) -> bool {
        self.reason(Part::Item).is_some() && self.fault.is_none()
    }

    fn rolled_failure(&self, feature: &FeatureId) -> Option<String> {
        self.rolled
            .get(feature)
            .map(|reason| records_reason(reason))
    }

    pub(super) fn drop_records(
        &mut self,
        target: &CadIr,
        missing_states: MissingStateForm,
        limits: &ResourceLimits,
        culprit: &Culprit,
        reason: &str,
    ) -> Result<bool, CodecError> {
        Ok(match culprit {
            Culprit::Item {
                feature,
                rolled: true,
            } => newly(&mut self.rolled, feature, reason.to_owned()),
            Culprit::Sketch(sketch) => {
                let dropped = newly(
                    &mut self.sketches,
                    sketch,
                    format!("is dropped because the writer cannot write its records ({reason})"),
                );
                if let Some(item) = dropped.then(|| first_item_on(target, sketch)).flatten() {
                    self.end_run(
                        target,
                        missing_states,
                        item,
                        item::SKETCH_NOT_WRITTEN.to_owned(),
                    );
                }
                dropped
            }
            Culprit::Plane(sketches) => {
                let mut dropped = false;
                for sketch in sketches {
                    dropped |= newly(
                        &mut self.sketches,
                        sketch,
                        format!("is dropped because the writer cannot write the records of its construction plane ({reason})"),
                    );
                }
                dropped
            }
            Culprit::Dimension(constraint) => {
                newly(&mut self.dimensions, constraint, reason.to_owned())
            }
            Culprit::Part(part) => self.drop_part(target, missing_states, limits, *part, reason)?,
            Culprit::Item {
                feature,
                rolled: false,
            } => {
                self.end_run(target, missing_states, feature, records_reason(reason))
                    || self.drop_items(
                        target,
                        missing_states,
                        limits,
                        ItemFault::Records(feature.clone()),
                        reason,
                    )?
            }
            Culprit::History(Some(feature)) => {
                self.end_run(target, missing_states, feature, history_reason(reason))
                    || self.drop_items(
                        target,
                        missing_states,
                        limits,
                        ItemFault::History(Some(feature.clone())),
                        reason,
                    )?
            }
            Culprit::History(None) => self.drop_items(
                target,
                missing_states,
                limits,
                ItemFault::History(None),
                reason,
            )?,
        })
    }

    /// End the run of the history-true form at `feature` for `reason`, where
    /// the feature stands before the run's end: the features before it keep
    /// their states, and the features from it on follow the timeline marker
    /// (cadir-v11.md §3.4, Features without their state). Returns whether
    /// the run's end moved.
    fn end_run(
        &mut self,
        target: &CadIr,
        missing_states: MissingStateForm,
        feature: &FeatureId,
        reason: String,
    ) -> bool {
        if missing_states != MissingStateForm::HistoryTrue {
            return false;
        }
        let Some(scope) = target.root_scope() else {
            return false;
        };
        let features = scope_features(target, scope);
        let Some(at) = features.iter().position(|candidate| *candidate == feature) else {
            return false;
        };
        let end =
            run_end(target, scope, &features, &self.ends).map_or(features.len(), |(end, _)| end);
        at < end && newly(&mut self.ends, feature, reason)
    }

    fn drop_items(
        &mut self,
        target: &CadIr,
        missing_states: MissingStateForm,
        limits: &ResourceLimits,
        fault: ItemFault,
        reason: &str,
    ) -> Result<bool, CodecError> {
        let dropped = self.drop_part(target, missing_states, limits, Part::Item, reason)?;
        if dropped {
            self.fault = Some(fault);
        }
        Ok(dropped)
    }

    pub(super) fn drop_next(
        &mut self,
        target: &CadIr,
        missing_states: MissingStateForm,
        limits: &ResourceLimits,
        reason: &str,
    ) -> Result<bool, CodecError> {
        let Some(design) = self.planned(target, missing_states, limits)? else {
            return Ok(false);
        };
        for part in Part::ORDER {
            if self.reason(part).is_none() && part_written(&design, part) {
                self.dropped.push((part, reason.to_owned()));
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn planned<'a>(
        &self,
        target: &'a CadIr,
        missing_states: MissingStateForm,
        limits: &ResourceLimits,
    ) -> Result<Option<NeutralDesign<'a>>, CodecError> {
        match plan(target, missing_states, limits, self) {
            Ok(design) => Ok(design),
            Err(error @ CodecError::ResourceLimit(_)) => Err(error),
            Err(_) => Ok(None),
        }
    }

    fn drop_part(
        &mut self,
        target: &CadIr,
        missing_states: MissingStateForm,
        limits: &ResourceLimits,
        part: Part,
        reason: &str,
    ) -> Result<bool, CodecError> {
        if self.reason(part).is_some() {
            return Ok(false);
        }
        let writes = self
            .planned(target, missing_states, limits)?
            .is_some_and(|design| part_written(&design, part));
        if writes {
            self.dropped.push((part, reason.to_owned()));
        }
        Ok(writes)
    }
}

fn part_written(design: &NeutralDesign<'_>, part: Part) -> bool {
    match part {
        Part::Dimensions => design.writes_dimensions(),
        Part::Item => !design.item.items().is_empty() || !design.rolled.is_empty(),
        Part::Planes => !design.sketches.planes.is_empty(),
        Part::Sketches => design.writes_sketches(),
    }
}

pub(super) struct NeutralDesign<'a> {
    parameters: ParameterPlan,
    sketches: SketchPlan<'a>,
    item: Decision<'a>,
    rolled: Vec<Item<'a>>,
    marker: usize,
    base_feature: BaseFeaturePlan<'a>,
    /// Whether the design is the history-true form whose state at the
    /// timeline marker holds no body: it writes no `Base Feature` and no
    /// B-rep stream (f3d.md §3.1, "Records of a design whose timeline holds
    /// no body").
    body_less: bool,
    rolls_back: bool,
    restates: bool,
    timeline: Vec<(&'a Feature, Option<Vec<NonBlankString>>)>,
    freeze: Option<FreezeCut>,
    losses: Vec<LossNote>,
}

pub(super) fn plan<'a>(
    target: &'a CadIr,
    missing_states: MissingStateForm,
    limits: &ResourceLimits,
    fallback: &Fallback,
) -> Result<Option<NeutralDesign<'a>>, CodecError> {
    plan_with_expressions(target, missing_states, limits, fallback, &BTreeMap::new())
}

pub(super) fn plan_with_expressions<'a>(
    target: &'a CadIr,
    missing_states: MissingStateForm,
    limits: &ResourceLimits,
    fallback: &Fallback,
    expressions: &BTreeMap<String, String>,
) -> Result<Option<NeutralDesign<'a>>, CodecError> {
    #[cfg(test)]
    if FAIL_ENDED_PLANS.with(std::cell::Cell::get) && !fallback.ends.is_empty() {
        return Err(CodecError::NotImplemented(
            "a test failure of the design plan".into(),
        ));
    }
    let Some(scope) = target.root_scope() else {
        return Ok(None);
    };
    if let Some(problem) = Timelines::new(&target.design).of(scope).problems.first() {
        return Err(CodecError::malformed(problem));
    }
    let mut parameters = parameters::plan(target, &scope.definition, expressions);
    let features = scope_features(target, scope);
    let mut sketches = sketch_plan(
        target,
        &features,
        fallback.reason(Part::Planes),
        &fallback.sketches,
        scope.active_configuration.as_ref(),
    );
    let mut ordinal = 1;
    if let Some(reason) = fallback.reason(Part::Sketches) {
        sketches.drop_items(reason);
    } else {
        let every = fallback
            .reason(Part::Dimensions)
            .map(|reason| format!("the writer failed with the sketch's dimensions ({reason})"));
        sketches.drop_dimensions(|constraint| {
            every.clone().or_else(|| {
                fallback
                    .dimensions
                    .get(constraint)
                    .map(|reason| records_reason(reason))
            })
        });
        ordinal = sketches.claim_parameters(
            &mut parameters,
            sketch::dimensions::Tolerances {
                linear: target.tolerances.linear.get().max(MIN_LINEAR_TOLERANCE) / MM_PER_CM,
                angular: target.tolerances.angular.get(),
            },
        );
        revolve::add_missing_axes(&mut sketches, target, &features);
    }
    let mut rolled = features.len();
    let mut body_less = None;
    let mut cause = None;
    let item = if target.geometry.bodies.is_empty() {
        Decision::None
    } else {
        let marker = match missing_states {
            MissingStateForm::GeometryTrue => None,
            MissingStateForm::HistoryTrue => run_end(target, scope, &features, &fallback.ends),
        };
        let marker = marker.map(|(end, reason)| {
            cause = reason.map(|reason| (features[end], reason));
            end
        });
        let first_stateful = match missing_states {
            MissingStateForm::GeometryTrue => None,
            MissingStateForm::HistoryTrue => features.iter().position(|feature| {
                !is_stateless_in(target, feature, scope.active_configuration.as_ref())
            }),
        };
        let mut decide = |run: Run<'a, '_>| {
            item::plan(
                target,
                scope,
                run,
                &sketches,
                &mut parameters,
                fallback.item_failure(),
                ordinal,
            )
        };
        let whole = Run {
            features: &features,
            ends: false,
        };
        let run = match marker {
            Some(end) => decide(Run {
                features: &features[..end],
                ends: true,
            }),
            None => decide(whole),
        };
        match (run, first_stateful) {
            (run @ Decision::Items(_), _) => {
                rolled = marker.unwrap_or(features.len());
                run
            }
            (run, Some(first)) => {
                rolled = marker.map_or(first, |end| end.min(first));
                body_less = Some(run);
                Decision::None
            }
            (run, None) => run,
        }
    };
    let (rolled_items, mut rolled_reasons) = rolled_back_items(
        target,
        scope,
        &features,
        (rolled..features.len()).filter(|&at| fallback.rolled_failure(features[at]).is_none()),
        &sketches,
        &mut parameters,
        if fallback.drops_rolled_items() {
            Err(ITEM_DROPPED)
        } else {
            item.items()
                .iter()
                .try_fold(ordinal, |next, item| item.next_ordinal(next))
                .ok_or(ORDINALS_EXCEEDED)
        },
    );
    rolled_reasons.extend(
        features[rolled..]
            .iter()
            .filter_map(|feature| Some((*feature, fallback.rolled_failure(feature)?))),
    );
    let rolled_back = features[rolled..].iter().copied().collect::<BTreeSet<_>>();
    let marker = sketches
        .items
        .iter()
        .position(|planned| rolled_back.contains(planned.owner))
        .unwrap_or(sketches.items.len());
    let writes_rolled =
        |feature: &FeatureId| rolled_items.iter().any(|item| item.feature() == feature);
    let written_marker = features.get(rolled).copied().map(|before| Marker {
        before,
        first_item: writes_rolled(before)
            || sketches.items.get(marker).is_some_and(|planned| {
                planned.owner == before
                    && !sketches.planes.iter().any(|plane| plane.first == marker)
            }),
    });
    let unstated = |feature: &FeatureId| {
        body_less
            .as_ref()
            .and_then(|run| run.reason(feature))
            .or_else(|| match &cause {
                Some((before, reason)) if *before == feature => Some(reason.clone()),
                _ => None,
            })
    };
    let written = parameters.written().collect::<BTreeSet<_>>();
    let mut owned = BTreeMap::<&FeatureId, Vec<String>>::new();
    for parameter in &target.design.parameters {
        if let Some(ParameterOwner::Feature(feature)) = &parameter.owner {
            if written.contains(&parameter.id) {
                owned
                    .entry(feature)
                    .or_default()
                    .push(parameter.id.to_string());
            }
        }
    }
    let joints = target
        .design
        .features
        .iter()
        .filter(|feature| {
            matches!(
                feature.definition.operation,
                FeatureOperation::Joint(_) | FeatureOperation::RigidGroup(_)
            )
        })
        .map(|feature| &feature.id)
        .collect::<BTreeSet<_>>();
    let records = target
        .design
        .features
        .iter()
        .map(|record| (&record.id, record))
        .collect::<BTreeMap<_, _>>();
    let names = item_names(&sketches, item.items(), &rolled_items)?;
    let unwritten = features
        .iter()
        .filter(|feature| !names.contains_key(*feature))
        .map(|feature| {
            let mut notes = Vec::new();
            let rolled_reason = rolled_reasons.get(*feature);
            if rolled_back.contains(*feature) {
                notes.push(match rolled_reason {
                    Some(reason) => format!(
                        "it follows the timeline marker, and the writer writes no rolled-back item for it: {reason}"
                    ),
                    None => "it follows the timeline marker".to_owned(),
                });
            }
            if let Some(reason) = unstated(feature).filter(|reason| rolled_reason != Some(reason)) {
                notes.push(format!("the writer writes it without its state: {reason}"));
            }
            if joints.contains(*feature) {
                notes.push("the writer writes no joint or rigid group".to_owned());
            }
            if let Some(reason) = records
                .get(*feature)
                .and_then(|record| sketches.why_unwritten(record))
            {
                notes.push(format!("its sketch {reason}"));
            }
            if let Some(reason) = item.reason(feature) {
                notes.push(format!("the Base Feature holds it: {reason}"));
            }
            if let Some(parameters) = owned.get(*feature) {
                notes.push(format!(
                    "its parameters are written as user parameters: {}",
                    parameters.join(" ")
                ));
            }
            if notes.is_empty() {
                feature.to_string()
            } else {
                format!("{feature} ({})", notes.join("; "))
            }
        });
    let reason = if !item.items().is_empty() || body_less.is_some() {
        "stores no timeline item for these features of the design"
    } else {
        "stores the current bodies as one Base Feature and no timeline item for these features of the design"
    };
    let mut losses = ListedExportLoss::EvaluationMissing
        .note("F3D", reason, unwritten)
        .into_iter()
        .collect::<Vec<_>>();
    losses.extend(ListedExportLoss::EvaluationMissing.note(
        "F3D",
        "writes these features after the timeline marker, rolled back with their definitions and without their states",
        features[rolled..]
            .iter()
            .filter(|feature| names.contains_key(*feature))
            .map(|feature| match unstated(feature) {
                Some(reason) => {
                    format!("{feature} (the writer writes it without its state: {reason})")
                }
                None => feature.to_string(),
            }),
    ));
    losses.extend(
        ListedExportLoss::FeatureLowered.note(
            "F3D",
            "writes a solid for the form of the result that these features do not state",
            item.items()
                .iter()
                .chain(&rolled_items)
                .filter_map(|item| match item {
                    Item::Extrude(extrude) if extrude.assumed_solid => {
                        Some(extrude.feature.to_string())
                    }
                    _ => None,
                }),
        ),
    );
    losses.extend(named_loss(
        F3dLossCode::WriterDesignRecordOmitted,
        "native option",
        "the F3D item has no carrier for these options",
        item.items()
            .iter()
            .chain(&rolled_items)
            .filter_map(|item| records.get(item.feature()))
            .flat_map(|record| match &record.definition.operation {
                FeatureOperation::Revolve(revolve) => revolve
                    .native_options
                    .keys()
                    .map(|name| format!("{} {name}", record.id))
                    .collect(),
                _ => Vec::new(),
            }),
    ));
    losses.extend(named_loss(
        F3dLossCode::WriterDesignRecordOmitted,
        "direction or axis input",
        "the document does not state the role of the input, so the item is built from the resolved value",
        item.items()
            .iter()
            .chain(&rolled_items)
            .filter_map(|item| records.get(item.feature()))
            .flat_map(|record| item::unwritten_inputs(record)),
    ));
    losses.extend(ListedExportLoss::ValueUnwritable.note(
        "F3D",
        "has no record for the Boolean tolerance and the removal of splitter boundaries of these \
         features",
        item.items()
            .iter()
            .chain(&rolled_items)
            .filter_map(|item| records.get(item.feature()))
            .filter(|record| record.treats_its_result())
            .map(|record| record.id.as_str()),
    ));
    losses.extend(unwritten_records(
        target,
        scope,
        written_marker,
        !target.geometry.bodies.is_empty() || body_less.is_some(),
    ));
    let preceding = sketches
        .items
        .len()
        .checked_add(sketches.planes.len())
        .ok_or_else(|| CodecError::NotImplemented("persistent identity overflow".into()))?;
    let mut base_feature = base_feature::plan(target, preceding)?;
    if body_less.is_some() {
        base_feature = base_feature.without_bodies();
    }
    let restated = if base_feature.has_item() {
        restated(target, scope, item.items(), &sketches, limits, &mut losses)?
    } else {
        BTreeSet::new()
    };
    losses.extend(states(target, &restated));
    let timeline = features
        .iter()
        .filter_map(|id| Some((*records.get(id)?, names.get(id).cloned())))
        .collect::<Vec<_>>();
    let freeze = if base_feature.has_item() && item.items().is_empty() {
        let end = stated_rollback(target, scope, &features).unwrap_or(features.len());
        held_by_base_feature(target, scope, &features[..end], &names, &item)
    } else {
        None
    };
    Ok(Some(NeutralDesign {
        parameters,
        sketches,
        item,
        rolled: rolled_items,
        marker,
        base_feature,
        body_less: body_less.is_some(),
        rolls_back: written_marker.is_some(),
        restates: !restated.is_empty(),
        timeline,
        freeze,
        losses,
    }))
}

fn item_names<'a>(
    sketches: &SketchPlan<'a>,
    items: &[Item<'a>],
    rolled: &[Item<'a>],
) -> Result<BTreeMap<&'a FeatureId, Vec<NonBlankString>>, CodecError> {
    let geometry = || items.iter().chain(rolled);
    let mut names = BTreeMap::<&'a FeatureId, Vec<NonBlankString>>::new();
    for (number, planned) in (1_usize..).zip(&sketches.items) {
        if planned.kept && !geometry().any(|item| item.feature() == planned.owner) {
            continue;
        }
        let name = planned.name.map_or_else(
            || format!("{}{}", roster::sketches::FAMILY, number),
            str::to_owned,
        );
        names
            .entry(planned.owner)
            .or_default()
            .extend(NonBlankString::new(name));
    }
    let mut counts = BTreeMap::<&'static str, usize>::new();
    for item in geometry() {
        let family = item.family();
        let count: &mut usize = counts.entry(family).or_default();
        let next = count.checked_add(1).ok_or_else(|| {
            CodecError::NotImplemented("timeline item family count overflow".into())
        })?;
        *count = next;
        names
            .entry(item.feature())
            .or_default()
            .extend(NonBlankString::new(format!("{family}{next}")));
    }
    Ok(names)
}

/// The freeze that the Base Feature writes: Fusion builds no feature on its
/// stored bodies here, so it stands behind the whole timeline.
fn held_by_base_feature(
    target: &CadIr,
    scope: &DesignScope,
    features: &[&FeatureId],
    names: &BTreeMap<&FeatureId, Vec<NonBlankString>>,
    decision: &Decision<'_>,
) -> Option<FreezeCut> {
    let steps = features
        .iter()
        .map(|&feature| Step {
            feature,
            effect: if names.contains_key(feature) {
                Effect::Stated
            } else {
                Effect::of(target, feature, None)
            },
        })
        .collect::<Vec<_>>();
    let cause = match decision {
        Decision::BaseFeature { cause, .. } => *cause,
        Decision::None | Decision::Items(_) => None,
    };
    let refused = steps.iter().position(|step| match cause {
        Some(cause) => step.feature == cause,
        None => step.effect == Effect::Builds && item::carries(target, step.feature, true).is_err(),
    });
    let boundary = Timeline::new(target, &scope.definition, None, steps).at_end(refused)?;
    Some(
        boundary.written_as(
            NonBlankString::new(base_feature::ITEM_NAME)
                .into_iter()
                .collect(),
        ),
    )
}

fn rolled_back_items<'a>(
    target: &'a CadIr,
    scope: &'a DesignScope,
    features: &[&'a FeatureId],
    positions: impl Iterator<Item = usize>,
    sketches: &SketchPlan<'a>,
    parameters: &mut ParameterPlan,
    ordinal: Result<u32, &'static str>,
) -> (Vec<Item<'a>>, BTreeMap<&'a FeatureId, String>) {
    let mut items = Vec::new();
    let mut reasons = BTreeMap::new();
    let mut ordinal = ordinal;
    for position in positions {
        let feature = &features[position];
        if is_stateless_in(target, feature, scope.active_configuration.as_ref()) {
            continue;
        }
        let planned = ordinal.and_then(|next| {
            item::rolled_back(
                target, scope, features, position, sketches, parameters, next,
            )
        });
        match planned {
            Ok(planned) => {
                ordinal =
                    ordinal.and_then(|next| planned.next_ordinal(next).ok_or(ORDINALS_EXCEEDED));
                items.push(planned);
            }
            Err(reason) => {
                reasons.insert(*feature, reason.to_owned());
            }
        }
    }
    (items, reasons)
}

fn newly<K: Ord + Clone>(map: &mut BTreeMap<K, String>, key: &K, value: String) -> bool {
    match map.entry(key.clone()) {
        std::collections::btree_map::Entry::Vacant(entry) => {
            entry.insert(value);
            true
        }
        std::collections::btree_map::Entry::Occupied(_) => false,
    }
}

fn records_reason(reason: &str) -> String {
    format!("the writer cannot write its records ({reason})")
}

fn history_reason(reason: &str) -> String {
    format!("the writer cannot write its history state ({reason})")
}

fn first_item_on<'a>(target: &'a CadIr, sketch: &SketchId) -> Option<&'a FeatureId> {
    let scope = target.root_scope()?;
    scope_features(target, scope).into_iter().find(|feature| {
        !is_stateless_in(target, feature, scope.active_configuration.as_ref())
            && item::profile_sketch(target, feature) == Some(sketch)
    })
}

const ORDINALS_EXCEEDED: &str = "its parameters exceed the source ordinals";
const ITEM_DROPPED: &str = "the writer cannot write the records of its item";

#[derive(Clone, Copy)]
struct Marker<'a> {
    before: &'a FeatureId,
    first_item: bool,
}

/// The position in `features` of the first feature the history-true form
/// rolls back: the first feature that can change a state and that the
/// writer cannot write with its state as a geometry item of the run
/// ([`item::carries`]), or that an earlier attempt `ends` the run at, which
/// the form leaves without its state (cadir-v11.md §3.4, Features without
/// their state), with the reason the writer cannot, or the feature the
/// timeline's stated rollback stands before (§5.2) with no reason,
/// whichever comes first. `None` where the run is the whole timeline.
fn run_end(
    target: &CadIr,
    scope: &DesignScope,
    features: &[&FeatureId],
    ends: &BTreeMap<FeatureId, String>,
) -> Option<(usize, Option<String>)> {
    let second = features
        .iter()
        .enumerate()
        .filter(|(_, feature)| {
            !is_stateless_in(target, feature, scope.active_configuration.as_ref())
        })
        .enumerate()
        .find_map(|(earlier, (at, feature))| {
            let reason = match ends.get(*feature) {
                Some(reason) => reason.clone(),
                None => item::carries(target, feature, earlier == 0)
                    .err()?
                    .to_owned(),
            };
            Some((at, Some(reason)))
        });
    let rollback = stated_rollback(target, scope, features).map(|at| (at, None));
    match (second, rollback) {
        (Some(second), Some(rollback)) if rollback.0 <= second.0 => Some(rollback),
        (Some(end), _) | (None, Some(end)) => Some(end),
        (None, None) => None,
    }
}

/// The position in `features`, the features of `scope` in timeline order, of
/// the feature that the timeline's stated rollback stands before (§5.2).
fn stated_rollback(target: &CadIr, scope: &DesignScope, features: &[&FeatureId]) -> Option<usize> {
    let Some(Container::Ordered {
        rollback: Some(Rollback::Before(Member::Feature(before))),
        ..
    }) = written_timeline(target, scope)
    else {
        return None;
    };
    features.iter().position(|feature| *feature == before)
}

/// The document the history-true form writes in place of `target`, where
/// the root scope's one current state stands after the timeline marker and
/// an evaluation holds the state at the marker (cadir-v11.md §3.4, Features
/// without their state; §5.4): `target` with that state as its current
/// state, and the loss of the records of the current state the document then
/// does not hold. `None` where the form writes `target` itself. The state
/// resolves under the caller's `limits`.
///
/// # Errors
///
/// Returns [`CodecError::ResourceLimit`], scoped to the session, where the
/// evaluation's base chain exceeds `limits` (§2.5).
pub(in crate::writer::generate) fn state_at_marker(
    token: NativeToken,
    target: &CadIr,
    limits: &ResourceLimits,
) -> Result<(Option<CadIr>, Option<LossNote>), CodecError> {
    if target.native.own(token).is_some() {
        return Ok((None, None));
    }
    let Some(scope) = target.root_scope() else {
        return Ok((None, None));
    };
    let features = scope_features(target, scope);
    let Some((end, _)) = run_end(target, scope, &features, &BTreeMap::new()) else {
        return Ok((None, None));
    };
    let run = &features[..end];
    let [current] = scope.current.as_slice() else {
        return Ok((None, None));
    };
    if !current.poses.is_empty() || !item::after_the_run(&current.at, run) {
        return Ok((None, None));
    }
    let Some(last) = run.iter().rposition(|feature| {
        !is_stateless_in(target, feature, scope.active_configuration.as_ref())
    }) else {
        return Ok((None, None));
    };
    let positions = run[last..]
        .iter()
        .map(|feature| Position::After(Member::Feature((*feature).clone())))
        .collect::<Vec<_>>();
    let (evaluation, state) = match target
        .usable_state_or_error(
            &scope.definition,
            scope.active_configuration.as_ref(),
            &positions,
            limits,
        )
        .map_err(CodecError::ResourceLimit)?
    {
        cadmpeg_ir::queries::state_view::UsableState::Found(evaluation, state) => {
            (evaluation, *state)
        }
        cadmpeg_ir::queries::state_view::UsableState::Failed(evaluation, error) => {
            return Ok((
                None,
                Some(F3dLossCode::WriterDesignRecordOmitted.note(format!(
                    "the stored state in evaluation {} at the timeline marker could not be resolved: {error}",
                    evaluation.id
                ))),
            ));
        }
        cadmpeg_ir::queries::state_view::UsableState::Absent => return Ok((None, None)),
    };
    let Evaluated::State(at) = &evaluation.of else {
        return Ok((None, None));
    };
    if state.records().bodies.is_empty()
        || !state.poses().is_empty()
        || !state.instance_bodies().is_empty()
    {
        return Ok((None, None));
    }
    let mut staged = target.clone();
    let bodies = state
        .records()
        .bodies
        .iter()
        .map(|body| body.id.clone())
        .collect();
    let poses = state.poses().clone();
    staged.geometry = cadmpeg_ir::brep::Topology::default();
    staged.design.names = cadmpeg_ir::design::names::NameTable::default();
    for definition in &mut staged.model.product_definitions {
        definition.bodies.clear();
        definition.instance_bodies.clear();
    }
    staged.install_state(&scope.definition, state);
    let Some(root) = staged
        .design
        .scopes
        .iter_mut()
        .find(|candidate| candidate.definition == scope.definition)
    else {
        return Ok((None, None));
    };
    root.current = vec![CurrentState {
        bodies,
        poses,
        ..CurrentState::new(at.clone(), EvaluationStatus::Current)
    }];
    staged
        .design
        .evaluations
        .retain(|other| other.id != evaluation.id);
    staged.finalize();
    let unwritten = super::reduce::geometry_records_outside(&target.geometry, &staged.geometry);
    let loss = (!unwritten.is_empty()).then(|| {
        F3dLossCode::WriterGeometryOmitted.note(format!(
            "the history-true design holds the state at its timeline marker, which evaluation {} holds, in place of the current state {}, so these records of the current state were not written: {}",
            evaluation.id,
            position(&current.at),
            unwritten.join("; ")
        ))
    });
    Ok((Some(staged), loss))
}

pub(super) struct HeldState {
    pub(super) state: CurrentState,
    pub(super) before: FeatureId,
}

/// The state the history-true form holds at its timeline marker where
/// `fallback` ends the run at a feature that `earlier` does not: the state
/// after the geometry items before that feature in the attempt `earlier`
/// plans, with the result bodies of those items, as
/// [`NeutralDesign::history_states`] commits it (f3d.md §3.1, "History
/// states"; cadir-v11.md §3.4, Features without their state). `None` where
/// that attempt writes no item before the feature.
pub(super) fn held_state(
    target: &CadIr,
    scope: &DesignScope,
    missing_states: MissingStateForm,
    limits: &ResourceLimits,
    earlier: &Fallback,
    fallback: &Fallback,
) -> Result<Option<HeldState>, CodecError> {
    let Some(before) = fallback
        .ends
        .keys()
        .find(|feature| !earlier.ends.contains_key(*feature))
    else {
        return Ok(None);
    };
    let [current] = scope.current.as_slice() else {
        return Ok(None);
    };
    let features = scope_features(target, scope);
    let Some(pos) = features.iter().position(|feature| *feature == before) else {
        return Ok(None);
    };
    let run = &features[..pos];
    let design = match plan(target, missing_states, limits, earlier) {
        Ok(Some(design)) => design,
        Ok(None) => return Ok(None),
        Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
        Err(_) => return Ok(None),
    };
    let kept = design
        .item
        .items()
        .iter()
        .filter(|item| run.contains(&item.feature()))
        .collect::<Vec<_>>();
    let Some(after) = kept.last().map(|item| item.feature()) else {
        return Ok(None);
    };
    Ok(Some(HeldState {
        state: CurrentState {
            bodies: kept
                .iter()
                .filter_map(|item| item.body().cloned())
                .collect(),
            poses: current.poses.clone(),
            ..CurrentState::new(
                Position::After(Member::Feature(after.clone())),
                current.status,
            )
        },
        before: before.clone(),
    }))
}

impl NeutralDesign<'_> {
    pub(super) fn has_bodies(&self) -> bool {
        self.base_feature.has_item()
    }

    pub(super) fn rolls_back(&self) -> bool {
        self.rolls_back
    }

    pub(super) fn writes_timeline(&self) -> bool {
        self.has_bodies() || self.body_less
    }

    pub(super) fn stamp(&mut self, native: &mut F3dNative) -> Result<(), CodecError> {
        let items = self.item.items();
        if items.is_empty() {
            let losses = self.base_feature.stamp(native)?;
            self.losses.extend(losses);
        }
        for item in items {
            match item {
                Item::Extrude(plan) => extrude::stamp(plan, &self.sketches.items, native)?,
                Item::Revolve(plan) => revolve::stamp(plan, native)?,
            }
        }
        Ok(())
    }

    /// The position in the design's body order of the result body of each
    /// state after the root state, in state order: one state that holds
    /// every body for a `Base Feature`, and the body of each geometry item
    /// (f3d.md §3.1, "History states").
    pub(super) fn history_states(&self, target: &CadIr) -> Result<Vec<usize>, MissingResult> {
        let written = self
            .base_feature
            .roster_bodies(target)
            .into_iter()
            .map(|body| body.id)
            .collect::<Vec<_>>();
        #[cfg(test)]
        let written = hide_requested_body(written, self.item.items());
        state_bodies(
            self.item
                .items()
                .iter()
                .filter_map(|item| Some((item.feature(), item.body()?))),
            &written,
        )
    }

    pub(super) fn records(
        &mut self,
        registry: &mut GeneratedDesignRegistry,
    ) -> Result<(ParameterRecords, DesignRecords), CodecError> {
        let (parameters, records, losses) = self.base_feature.encode(&self.parameters, registry)?;
        self.losses.extend(losses);
        Ok((parameters, records))
    }

    /// The members of the design folder of a design that writes a timeline:
    /// the Design, ACT and Browser segments, the history stream `smbh` and the
    /// snapshot stream `smb` of `streams`, and the members their records name
    /// (f3d.md §3.1, "Records of a Base Feature design"). A design with no
    /// body has no `streams` (f3d.md §3.1, "Records of a design whose
    /// timeline holds no body").
    pub(super) fn archive(
        &mut self,
        target: &CadIr,
        configuration_source: &configurations::Source,
        rebased: Option<&crate::design_v11::configurations::rebase::Rebased>,
        streams: Option<(&[u8], &[u8])>,
    ) -> Result<(roster::Members, configurations::Configurations), RecordFailure> {
        let scope = target
            .root_scope()
            .ok_or_else(|| CodecError::Malformed("the design has no root scope".into()))?;
        let seed = match streams {
            Some((smbh, _)) => smbh.to_vec(),
            None => scope_features(target, scope)
                .into_iter()
                .flat_map(|feature| feature.as_str().bytes())
                .collect(),
        };
        let bodies = self.base_feature.roster_bodies(target);
        let items = self.item.items();
        let roster = roster::Roster::new(
            &bodies,
            self.parameters.written_count(),
            &self.sketches,
            items,
            &self.rolled,
        )?;
        let timeline_value = roster::ContextValue::of(
            self.parameters.names(),
            &self.sketches.items,
            &self.sketches.planes,
            items,
            &self.rolled,
        );
        let mut ctx = roster::Context {
            marker: self.marker,
            table: roster::type_table(&roster, bodies.iter().any(|body| body.sheet))?,
            roster,
            values: roster::values::Values::new(target, &scope.definition, &seed)?,
            bodies,
            sketches: &self.sketches.items,
            planes: &self.sketches.planes,
            timeline_value,
            configuration_names: None,
        };
        let mut records = DesignRecords::default();
        BaseFeaturePlan::roster_records(&ctx, &self.parameters, &mut records)?;
        let mut configurations = configurations::write(
            target,
            (configuration_source, rebased),
            &mut ctx,
            &self.parameters,
            &mut records,
            &mut self.losses,
        )?;
        let (mut members, losses) = roster::archive(&ctx, records, streams)?;
        members.retain(|(name, _)| {
            !configurations
                .members
                .iter()
                .any(|(configured, _)| name == configured)
        });
        members.append(&mut configurations.members);
        self.losses.extend(losses);
        Ok((members, configurations))
    }

    pub(super) fn restates_evaluations(&self) -> bool {
        self.restates
    }

    pub(super) fn writes_features(&self) -> bool {
        self.writes_sketches() || !self.item.items().is_empty() || !self.rolled.is_empty()
    }

    pub(super) fn writes_sketches(&self) -> bool {
        !self.sketches.items.is_empty()
    }

    fn writes_dimensions(&self) -> bool {
        self.sketches
            .items
            .iter()
            .any(|item| !item.dimensions.is_empty())
    }

    pub(super) fn restated_parameters(&self) -> BTreeSet<ParameterId> {
        self.parameters.restated()
    }

    pub(super) fn lowering(&self, target: &CadIr) -> Result<LoweringReport, CodecError> {
        lowering_report(target, self.timeline.iter().cloned(), self.freeze.clone())
    }

    pub(super) fn into_losses(self) -> Vec<LossNote> {
        let mut losses = self.losses;
        losses.extend(self.parameters.into_losses());
        losses.extend(self.sketches.into_losses());
        losses
    }
}

fn sketch_plan<'a>(
    target: &'a CadIr,
    features: &[&'a FeatureId],
    planes: Option<&str>,
    dropped: &BTreeMap<SketchId, String>,
    configuration: Option<&cadmpeg_ir::design::ids::ConfigurationId>,
) -> SketchPlan<'a> {
    if target.geometry.bodies.is_empty() {
        SketchPlan::default()
    } else {
        sketch::plan(target, features, planes, dropped, configuration)
    }
}

pub(super) fn written_sketch_records<'a>(
    target: &'a CadIr,
    fallback: &Fallback,
) -> BTreeSet<&'a str> {
    if fallback.reason(Part::Sketches).is_some() {
        return BTreeSet::new();
    }
    let Some(scope) = target.root_scope() else {
        return BTreeSet::new();
    };
    let features = scope_features(target, scope);
    let plan = sketch_plan(
        target,
        &features,
        fallback.reason(Part::Planes),
        &fallback.sketches,
        scope.active_configuration.as_ref(),
    );
    plan.items
        .iter()
        .filter(|item| {
            target
                .design
                .sketch_entities
                .iter()
                .filter(|entity| {
                    &entity.sketch == item.sketch
                        && !matches!(
                            entity.definition.solved_curve(),
                            Some(PlanarCurve::Point(_))
                        )
                })
                .all(|entity| item.entities.contains_key(&entity.id))
        })
        .filter_map(|item| {
            target
                .design
                .sketches
                .iter()
                .find(|sketch| &sketch.id == item.sketch)?
                .native_ref
                .as_ref()
        })
        .map(cadmpeg_ir::ids::Identity::as_str)
        .collect()
}

pub(super) fn states_timeline(target: &CadIr) -> bool {
    target.root_scope().is_some_and(|scope| {
        target.design.containers.iter().any(|container| {
            matches!(container, Container::Ordered { .. }) && scope.roots.contains(container.id())
        })
    })
}

pub(super) fn dropped_records(target: &CadIr, reason: &str) -> Vec<LossNote> {
    let design = &target.design;
    let unwritten = format!("the F3D writer writes no design ({reason})");
    let mut losses = states(target, &BTreeSet::new());
    losses.extend(ListedExportLoss::EvaluationMissing.note(
        "F3D",
        &format!("stores no design for these features ({reason})"),
        design.features.iter().map(|feature| feature.id.to_string()),
    ));
    losses.extend(named_loss(
        F3dLossCode::WriterParameterOmitted,
        "parameter",
        &unwritten,
        design
            .parameters
            .iter()
            .map(|parameter| parameter.id.to_string()),
    ));
    losses.extend(named_loss(
        F3dLossCode::WriterDesignRecordOmitted,
        "design scope",
        &unwritten,
        design
            .scopes
            .iter()
            .map(|scope| scope.definition.to_string()),
    ));
    losses.extend(named_loss(
        F3dLossCode::WriterDesignRecordOmitted,
        "design container",
        &unwritten,
        design
            .containers
            .iter()
            .map(|container| container.id().to_string()),
    ));
    losses
}

fn states(target: &CadIr, restated: &BTreeSet<&EvaluationId>) -> Vec<LossNote> {
    let mut stale = Vec::new();
    let mut poses = Vec::new();
    let mut evaluations = Vec::new();
    for scope in &target.design.scopes {
        let definition = &scope.definition;
        for state in &scope.current {
            let at = position(&state.at);
            if state.status != EvaluationStatus::Current {
                let status = state.status.as_str();
                stale.push(format!("{definition} current state {at} ({status})"));
            }
            poses.extend(state.poses.keys().map(|path| {
                let steps = path
                    .0
                    .iter()
                    .map(|step| match &step.occurrence {
                        StepRef::Occurrence(id) => id.to_string(),
                        StepRef::Native(name) => format!("{:?}", name.value),
                    })
                    .collect::<Vec<_>>()
                    .join("/");
                format!("{definition} pose of `{steps}` in the current state {at}")
            }));
        }
    }
    for evaluation in &target.design.evaluations {
        let of = match &evaluation.of {
            Evaluated::State(at) => format!("state {}", position(at)),
            Evaluated::Tool(feature) => format!("tool body of {feature}"),
        };
        let configuration = evaluation
            .configuration
            .as_ref()
            .map_or_else(String::new, |id| format!(" in configuration {id}"));
        let entry = format!(
            "{}: {} {of}{configuration}",
            evaluation.id, evaluation.scope
        );
        match evaluation.status {
            EvaluationStatus::Current if restated.contains(&evaluation.id) => {}
            EvaluationStatus::Current => evaluations.push(entry),
            status => stale.push(format!("{entry} ({})", status.as_str())),
        }
    }
    let mut losses = Vec::new();
    losses.extend(ListedExportLoss::EvaluationStale.note(
        "F3D",
        "stores no stale or failure mark: it writes these current states as current bodies and writes no evaluation",
        stale,
    ));
    losses.extend(named_loss(
        F3dLossCode::WriterDesignRecordOmitted,
        "current state value",
        "the F3D writer writes no occurrence pose of a current state",
        poses,
    ));
    losses.extend(named_loss(
        F3dLossCode::WriterDesignRecordOmitted,
        "evaluation",
        "the F3D writer writes no history state with the records of these states",
        evaluations,
    ));
    losses
}

fn restated<'a>(
    target: &'a CadIr,
    scope: &DesignScope,
    items: &[Item<'_>],
    sketches: &SketchPlan<'_>,
    limits: &ResourceLimits,
    losses: &mut Vec<LossNote>,
) -> Result<BTreeSet<&'a EvaluationId>, CodecError> {
    let mut bodies = BTreeSet::new();
    let mut written = BTreeMap::new();
    for item in items {
        bodies.extend(item.body());
        written.insert(item.feature(), (item, bodies.clone()));
    }
    let written_state = |evaluation: &Evaluation| {
        if evaluation.scope != scope.definition
            || evaluation.configuration.is_some()
            || evaluation.status != EvaluationStatus::Current
        {
            return None;
        }
        written.get(evaluation.of.state()?.feature()?)
    };
    let definitions = &target.model.product_definitions;
    let body_owners: HashMap<_, _> = first_listing(definitions, |definition| &definition.bodies);
    let placements = cadmpeg_ir::products::Placements::new(definitions, &[]);
    let mut restated = BTreeMap::new();
    let mut limit_error = None;
    let mut read = |index: usize, state: Result<ResolvedState, StateResolutionError>| {
        let evaluation = &target.design.evaluations[index];
        let Some((_, bodies)) = written_state(evaluation) else {
            return;
        };
        let state = match state {
            Ok(state) => state,
            Err(error) => {
                if let Some(limit) = error.resource_limit() {
                    limit_error.get_or_insert(limit);
                }
                return;
            }
        };
        let mut losses = Vec::new();
        if !state.poses().is_empty()
            || !state
                .records()
                .bodies
                .iter()
                .map(|body| &body.id)
                .eq(bodies.iter().copied())
            || !super::reduce::geometry_records_outside(state.records(), &target.geometry)
                .is_empty()
        {
            return;
        }

        let id = &evaluation.id;
        let unwritten_names = state.names().iter().filter(|(entity, entry)| {
            if entry
                .native
                .as_ref()
                .is_some_and(|name| name.codec.as_str() == "f3d")
            {
                return true;
            }
            let Some(name @ TopoName::Generated { feature, .. }) = &entry.name else {
                return true;
            };
            !written
                .get(feature)
                .is_some_and(|(item, _)| item.writes_name(entity, name, sketches))
        });
        losses.extend(named_loss(
            F3dLossCode::WriterDesignRecordOmitted,
            "evaluation name",
            "the insertion history cannot stamp their names",
            unwritten_names.map(|(entity, _)| format!("{} in evaluation {id}", entity.id())),
        ));
        let different_owners = state.owners().iter().filter(|(body, owner)| {
            let current = body_owners
                .get(body)
                .map_or(&scope.definition, |definition| &definition.id);
            *owner != current
        });
        losses.extend(named_loss(
            F3dLossCode::WriterDesignRecordOmitted,
            "evaluation body owner",
            "the insertion history uses the current body owners",
            different_owners
                .map(|(body, owner)| format!("{body} owned by {owner} in evaluation {id}")),
        ));
        let different_members = state.members().iter().filter(|(occurrence, owner)| {
            let current = placements
                .owner(occurrence)
                .map_or(&scope.definition, |definition| &definition.id);
            *owner != current
        });
        losses.extend(named_loss(
            F3dLossCode::WriterDesignRecordOmitted,
            "evaluation occurrence membership",
            "the insertion history has no occurrence membership changes",
            different_members.map(|(occurrence, owner)| {
                format!("{occurrence} owned by {owner} in evaluation {id}")
            }),
        ));
        losses.extend(named_loss(
            F3dLossCode::WriterDesignRecordOmitted,
            "evaluation instance-body assignment",
            "the generated Design holds no occurrence state",
            state
                .instance_bodies()
                .keys()
                .map(|path| format!("{path:?} in evaluation {id}")),
        ));
        restated.insert(index, (id, losses));
    };
    target.evaluation_resolver().resolve_each(
        limits,
        |evaluation| written_state(evaluation).is_some(),
        &mut read,
    );
    if let Some(limit) = limit_error {
        return Err(CodecError::ResourceLimit(limit));
    }
    Ok(restated
        .into_values()
        .map(|(id, charged)| {
            losses.extend(charged);
            id
        })
        .collect())
}

pub(in crate::writer) fn position(at: &Position) -> String {
    match at {
        Position::Start(container) => format!("at the start of {container}"),
        Position::After(member) => format!("after {}", member_id(member)),
    }
}

fn unwritten_records(
    target: &CadIr,
    root: &DesignScope,
    marker: Option<Marker<'_>>,
    writes_configurations: bool,
) -> Vec<LossNote> {
    let others = move || {
        target
            .design
            .scopes
            .iter()
            .filter(move |scope| !std::ptr::eq(*scope, root))
    };
    let charged = scope_features(target, root)
        .into_iter()
        .collect::<BTreeSet<_>>();
    let mut placed = BTreeMap::new();
    let timelines = Timelines::new(&target.design);
    for scope in others() {
        for at in timelines.of(scope).features {
            placed.entry(at.feature).or_insert(&scope.definition);
        }
    }
    let mut losses = Vec::new();
    losses.extend(named_loss(
        F3dLossCode::WriterDesignRecordOmitted,
        "design scope",
        &format!(
            "the F3D writer writes the design of the root definition {} alone",
            root.definition
        ),
        others().map(|scope| scope.definition.to_string()),
    ));
    let definition = &root.definition;
    let configuration = root
        .active_configuration
        .iter()
        .filter(|_| !writes_configurations)
        .map(|id| format!("{definition} active configuration {id}"));
    let arrangements = root
        .active_arrangements
        .iter()
        .map(|id| format!("{definition} active arrangement {id}"));
    let occurrences = root
        .occurrences
        .keys()
        .map(|id| format!("{definition} design state of occurrence {id}"));
    losses.extend(named_loss(
        F3dLossCode::WriterDesignRecordOmitted,
        "design scope value",
        "the selected F3D Design form has no carrier for these scope values",
        configuration.chain(arrangements).chain(occurrences),
    ));
    losses.extend(ListedExportLoss::EvaluationMissing.note(
        "F3D",
        &format!(
            "writes the design of the root definition {} alone, and no timeline item for these features",
            root.definition
        ),
        target
            .design
            .features
            .iter()
            .map(|feature| &feature.id)
            .filter(|feature| !charged.contains(feature))
            .map(|feature| match placed.get(feature) {
                Some(definition) => format!("{feature} (design scope of {definition})"),
                None => format!("{feature} (in no design scope)"),
            }),
    ));
    losses.extend(named_loss(
        F3dLossCode::WriterParameterOmitted,
        "parameter",
        &format!(
            "the F3D writer writes the parameters of the root definition {} alone",
            root.definition
        ),
        target
            .design
            .parameters
            .iter()
            .filter(|parameter| parameter.scope != root.definition)
            .map(|parameter| format!("{} (definition {})", parameter.id, parameter.scope)),
    ));
    let timeline = written_timeline(target, root);
    losses.extend(named_loss(
        F3dLossCode::WriterDesignRecordOmitted,
        "design container",
        "the F3D design writes one timeline and no other container",
        target
            .design
            .containers
            .iter()
            .filter(|container| timeline.is_none_or(|timeline| !std::ptr::eq(*container, timeline)))
            .map(|container| container.id().to_string()),
    ));
    if let Some(Container::Ordered {
        id,
        folders,
        rollback,
        placement,
        ..
    }) = timeline
    {
        let mut values = folders
            .iter()
            .map(|folder| match &folder.name {
                Some(name) => format!(
                    "{id} folder `{name}` (members {}..={})",
                    folder.first, folder.last
                ),
                None => format!("{id} folder (members {}..={})", folder.first, folder.last),
            })
            .collect::<Vec<_>>();
        match (rollback, marker) {
            (
                Some(Rollback::Before(Member::Feature(before))),
                Some(Marker {
                    before: marker,
                    first_item: true,
                }),
            ) if before == marker => {}
            (Some(Rollback::Before(member)), _) => {
                values.push(format!("{id} rollback (before {})", member_id(member)));
            }
            (None, None) => losses.push(F3dLossCode::WriterRollbackAssumed.note(format!(
                "{id}: the document does not state the timeline's rollback; it is written built \
                 through its end, with the current geometry as the state after its last feature"
            ))),
            (None, Some(Marker { before, .. })) => {
                losses.push(F3dLossCode::WriterRollbackAssumed.note(format!(
                    "{id}: the document does not state the timeline's rollback; the timeline \
                     marker is written after the features before {before}, the first feature \
                     the history-true form rolls back"
                )));
            }
            (Some(Rollback::End), _) => {}
        }
        if placement.is_some() {
            values.push(format!("{id} placement"));
        }
        losses.extend(named_loss(
            F3dLossCode::WriterDesignRecordOmitted,
            "timeline value",
            "the F3D timeline holds its written items in one run, so no folder, rollback or placement of the source timeline has its members",
            values,
        ));
    }
    losses
}

/// The container the written Fusion timeline stands for: the root scope's
/// one root that is ordered, where every other root is a group, whose
/// members have no place in a timeline (cadir-v11.md §5.2).
fn written_timeline<'a>(target: &'a CadIr, root: &DesignScope) -> Option<&'a Container> {
    let mut timeline = None;
    for id in &root.roots {
        match target
            .design
            .containers
            .iter()
            .find(|root| root.id() == id)?
        {
            container @ Container::Ordered { .. } if timeline.is_none() => {
                timeline = Some(container);
            }
            Container::Unordered {
                kind: UnorderedKind::Group,
                ..
            } => {}
            _ => return None,
        }
    }
    timeline
}

fn member_id(member: &Member) -> &str {
    match member {
        Member::Feature(feature) => feature.as_str(),
        Member::Container(container) => container.as_str(),
    }
}

fn is_stateless_in(
    target: &CadIr,
    feature: &FeatureId,
    configuration: Option<&cadmpeg_ir::design::ids::ConfigurationId>,
) -> bool {
    target.is_stateless(feature, configuration).unwrap_or(false)
}

/// Every feature of the scope's containers, in container order. Beside the
/// written timeline the stateless members of a group come first: they have
/// no place in the timeline (cadir-v11.md §5.2), so no feature of it stands
/// before them and its marker does not roll them back. They also come first
/// in a scope without an ordered container, whose members have no order.
fn scope_features<'a>(target: &'a CadIr, scope: &'a DesignScope) -> Vec<&'a FeatureId> {
    let placed = Timelines::new(&target.design).of(scope);
    let mut features = placed
        .features
        .iter()
        .map(|at| at.feature)
        .collect::<Vec<_>>();
    let timeline = written_timeline(target, scope);
    let ordered = placed
        .containers
        .iter()
        .any(|held| matches!(held.container, Container::Ordered { .. }));
    if timeline.is_some() || !ordered {
        let listed = timeline
            .into_iter()
            .flat_map(|timeline| placed.under(timeline.id()))
            .map(|at| at.feature)
            .collect::<BTreeSet<_>>();
        features.sort_by_cached_key(|feature| {
            listed.contains(feature)
                || !is_stateless_in(target, feature, scope.active_configuration.as_ref())
        });
    }
    features
}

#[derive(Debug)]
pub(super) struct MissingResult {
    pub(super) feature: FeatureId,
    pub(super) error: CodecError,
}

fn state_bodies<'a>(
    results: impl IntoIterator<Item = (&'a FeatureId, &'a BodyId)>,
    written: &[&BodyId],
) -> Result<Vec<usize>, MissingResult> {
    results
        .into_iter()
        .map(|(feature, body)| {
            written
                .iter()
                .position(|&at| at == body)
                .ok_or_else(|| MissingResult {
                    feature: feature.clone(),
                    error: CodecError::NotImplemented(format!(
                        "the history state of {feature} holds its result body {body}, which the B-rep stream does not write"
                    )),
                })
        })
        .collect()
}
