// SPDX-License-Identifier: Apache-2.0
//! The rules on names (§5.7, part 10 "Names").
//!
//! Name tables are checked in their resolved states: `Design.names` against
//! the current geometry, and each stored evaluation's entries against that
//! evaluation's state. The rules on what an `Instance` name or a hole role
//! names apply to every name, those of picks included.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::evaluation::Evaluation;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::{GenerationRole, InstanceIndex, NameEntry, NameKind, TopoName};
use cadmpeg_ir::design::ops::body::{PatternInstances, TransformMode};
use cadmpeg_ir::design::ops::shared::{
    CircularLayout, CompositeStage, DimensionTable, LinearLayout, PatternLayout, PatternRun,
    RunSides, ScaleLayout, Spacing, UpToFill,
};
use cadmpeg_ir::design::ops::sketch::{SketchPatternLayout, SketchSpace};
use cadmpeg_ir::design::options::SymmetricMeasure;
use cadmpeg_ir::design::refs::{EntityRef, Evaluated};
use cadmpeg_ir::design::selection::{OrderedSelection, PickTarget, Picks};
use cadmpeg_ir::queries::states::Arena;
use cadmpeg_ir::report::check::Finding;

use super::index::{DesignIndex, StateAt};
use super::ops::picks;
use super::states::States;
use super::walk::with_limits;
use super::Held;
use cadmpeg_ir::queries::design::DesignRecords;

pub(super) fn check<'a>(
    ctx: &DecodeContext<'_>,
    index: &DesignIndex<'a>,
    states: &States<'a>,
    held: &[Held<'a>],
    findings: &mut Vec<Finding>,
) -> Result<(), CodecError> {
    let _depth = ctx.enter_nested("IR design name validation")?;
    let ir = index.records.ir;
    let extent_features: Vec<_> = states
        .extents
        .iter()
        .map(|extent| index.state_features(StateAt::Position(&extent.state.at)))
        .collect();
    let instance_features: Vec<HashSet<&str>> = states
        .instances
        .iter()
        .map(|instance| {
            index
                .path_prototypes(instance.path)
                .into_iter()
                .flat_map(|definition| index.scope_features(definition))
                .collect()
        })
        .collect();
    let mut holders: HashMap<&str, Vec<usize>> = HashMap::new();
    for (at, instance) in states.instances.iter().enumerate() {
        for &record in &instance.records {
            holders.entry(record).or_default().push(at);
        }
    }
    for (entity, entry) in ir.design.names.entries() {
        let holds = states.geometry_holds(entity);
        check_entry(
            entity,
            entry,
            holds,
            "the current geometry",
            entity.id(),
            findings,
        );
        let placed = holders.get(entity.id()).map_or(&[][..], Vec::as_slice);
        for (extent, features) in states.extents.iter().zip(&extent_features) {
            if extent.records.contains(entity.id()) {
                if let Some(features) = features {
                    let depends = |feature: &str| {
                        features.contains(feature)
                            || placed
                                .iter()
                                .any(|&at| instance_features[at].contains(feature))
                    };
                    check_order(entry, depends, entity.id(), findings);
                }
            }
        }
    }
    for evaluation in &ir.design.evaluations {
        let Some(content) = &evaluation.content else {
            continue;
        };
        let features = evaluation_features(index, states, evaluation);
        for (entity, entry) in &content.delta.names {
            let Some(entry) = entry else {
                continue;
            };
            let id = evaluation.id.as_str();
            if let Some(holds) = states.holds(id, entity) {
                check_entry(entity, entry, holds, "its resolved state", id, findings);
            }
            if let Some(features) = &features {
                check_order(entry, |feature| features.contains(feature), id, findings);
            }
        }
    }
    for (name, at) in every_name(ir, held) {
        for inner in name.nested() {
            check_instance(index, inner, at, findings);
            check_hole_role(index, inner, at, findings);
        }
    }
    Ok(())
}

fn every_name<'a>(
    ir: &'a cadmpeg_ir::document::CadIr,
    held: &'a [Held<'a>],
) -> Vec<(&'a TopoName, &'a str)> {
    let mut found = Vec::new();
    for (entity, entry) in ir.design.names.entries() {
        found.extend(entry.name.iter().map(|name| (name, entity.id())));
    }
    for evaluation in &ir.design.evaluations {
        for entry in evaluation
            .content
            .iter()
            .flat_map(|content| content.delta.names.values())
            .flatten()
        {
            found.extend(entry.name.iter().map(|name| (name, evaluation.id.as_str())));
        }
    }
    for publication in &ir.design.publications {
        for pick in with_limits(publication.target.iter().collect()) {
            if let PickTarget::Entity(name) = &pick.target {
                found.push((name, publication.id.as_str()));
            }
        }
    }
    for record in held {
        for selection in &record.selections {
            for pick in selection.picks() {
                if let PickTarget::Entity(name) = &pick.target {
                    found.push((name, record.holder.record()));
                }
            }
        }
    }
    found
}

fn evaluation_features<'a>(
    index: &DesignIndex<'a>,
    states: &States<'a>,
    evaluation: &'a Evaluation,
) -> Option<HashSet<&'a str>> {
    let mut features = match &evaluation.of {
        Evaluated::State(position) => (*index.state_features(StateAt::Position(position))?).clone(),
        Evaluated::Tool(feature) => index.tool_features(feature.as_str())?,
    };
    for path in states.instance_paths(evaluation.id.as_str()) {
        for definition in index.path_prototypes(path) {
            features.extend(index.scope_features(definition));
        }
    }
    Some(features)
}

fn check_entry(
    entity: &EntityRef,
    entry: &NameEntry,
    holds: bool,
    state: &str,
    at: &str,
    findings: &mut Vec<Finding>,
) {
    if !holds {
        super::error(
            findings,
            at,
            cadmpeg_ir::rule!(
                "design.name-entry-names-entity-does-not",
                "name entry for {} names an entity that {state} does not hold",
                entity.id()
            ),
        );
    }
    if entry.name.is_none() && entry.native.is_none() {
        super::error(
            findings,
            at,
            cadmpeg_ir::rule!(
                "design.name-entry-holds-neither-name-nor",
                "name entry for {} holds neither a name nor a native name",
                entity.id()
            ),
        );
    }
    let Some(name) = &entry.name else {
        return;
    };
    let kinds = name.kinds();
    if kinds.len() > 1 {
        super::error(
            findings,
            at,
            cadmpeg_ir::rule!(
                "design.name-merges-entities-different-kinds",
                "name of {} merges entities of different kinds",
                entity.id()
            ),
        );
    } else if let Some(kind) = kinds.first() {
        if Arena::of_entity(entity).0.name_kind() != Some(*kind) {
            super::error(
                findings,
                at,
                cadmpeg_ir::rule!(
                    "design.name-derives-kind-not-entity-kind",
                    "name of {} derives kind {kind:?}, which is not the entity's kind",
                    entity.id()
                ),
            );
        }
    }
}

fn check_order(
    entry: &NameEntry,
    depends: impl Fn(&str) -> bool,
    at: &str,
    findings: &mut Vec<Finding>,
) {
    let Some(name) = &entry.name else {
        return;
    };
    for feature in name.features() {
        if !depends(feature.as_str()) {
            super::error(
                findings,
                at,
                cadmpeg_ir::rule!(
                    "design.name-mentions-feature-named-state-does",
                    "name mentions feature {}, which the named state does not depend on",
                    feature.as_str()
                ),
            );
        }
    }
}

/// An `Instance` name names a pattern with implicit instances by a valid
/// index, a copying `TransformBodies` by `[k]` within its count, or an
/// `Extract` by `[1]`. A name of a feature the document does not hold is not
/// checked: a pick by it stays when that feature is removed, and no longer
/// resolves (§4, D51), and a table name that mentions it breaks the order
/// rule.
fn check_instance(index: &DesignIndex<'_>, name: &TopoName, at: &str, findings: &mut Vec<Finding>) {
    let TopoName::Instance {
        feature, instance, ..
    } = name
    else {
        return;
    };
    let valid = match index.operation(feature.as_str()) {
        None => None,
        Some(FeatureOperation::Unresolved { .. } | FeatureOperation::Native { .. }) => None,
        Some(FeatureOperation::Pattern(pattern)) => match &pattern.instances {
            PatternInstances::Implicit(_) => {
                valid_pattern_index(&index.records, &pattern.layout, instance)
            }
            PatternInstances::Members(_) => Some(false),
        },
        Some(FeatureOperation::TransformBodies(transform)) => match &transform.mode {
            Some(TransformMode::Copy { count, .. }) => Some(match instance.0.as_slice() {
                [k] => {
                    *k >= 1
                        && count
                            .as_ref()
                            .and_then(Dimension::literal)
                            .is_none_or(|count| i64::from(*k) <= i64::from(count))
                }
                _ => false,
            }),
            _ => Some(false),
        },
        Some(FeatureOperation::Extract(_)) => Some(instance.0 == [1]),
        Some(_) => Some(false),
    };
    if valid == Some(false) {
        super::error(
            findings,
            at,
            cadmpeg_ir::rule!(
                "design.instance-name-feature-names-no-implicit",
                "instance name {:?} of feature {} names no implicit copy of that feature",
                instance.0,
                feature.as_str()
            ),
        );
    }
}

/// Whether `instance` is an instance index of an implicit pattern of
/// `layout` (§6.5, part 10 "Design"). `None` where the layout's instance set
/// is not stated here.
fn valid_pattern_index(
    records: &DesignRecords<'_>,
    layout: &PatternLayout,
    instance: &InstanceIndex,
) -> Option<bool> {
    let expected = layout_coordinates(records, layout)?;
    let mut valid = true;
    check_pattern_index(Some(&expected), instance, |_| valid = false);
    Some(valid)
}

#[derive(Clone, Copy)]
pub(super) enum IndexFault {
    AllZeros,
    Count,
    Range,
    SeedOnly,
}

pub(super) fn check_pattern_index(
    expected: Option<&LayoutCoordinates<'_>>,
    instance: &InstanceIndex,
    mut on_fault: impl FnMut(IndexFault),
) {
    if instance.0.iter().all(|&coordinate| coordinate == 0) {
        on_fault(IndexFault::AllZeros);
    }
    let Some(expected) = expected else {
        return;
    };
    if !expected.counts(instance) {
        on_fault(IndexFault::Count);
        return;
    }
    if !expected.in_range(instance) {
        on_fault(IndexFault::Range);
    }
    if !expected.seed_only(instance) {
        on_fault(IndexFault::SeedOnly);
    }
}

pub(super) struct LayoutCoordinates<'a> {
    coordinates: Vec<Coordinate<'a>>,
    seed_only: Vec<usize>,
}

impl LayoutCoordinates<'_> {
    pub(super) fn counts(&self, instance: &InstanceIndex) -> bool {
        instance.0.len() == self.coordinates.len()
    }

    pub(super) fn in_range(&self, instance: &InstanceIndex) -> bool {
        instance
            .0
            .iter()
            .zip(&self.coordinates)
            .all(|(value, coordinate)| coordinate.admits(i64::from(*value)))
    }

    pub(super) fn seed_only(&self, instance: &InstanceIndex) -> bool {
        self.seed_only.iter().all(|&first| {
            instance
                .0
                .iter()
                .skip(first)
                .take(2)
                .any(|value| *value == 0)
        })
    }
}

enum Coordinate<'a> {
    Range(Option<i64>, Option<i64>),
    Row(&'a DimensionTable),
}

impl Coordinate<'_> {
    const ANY: Self = Self::Range(None, None);

    const fn between(low: i64, high: i64) -> Self {
        Self::Range(Some(low), Some(high))
    }

    fn admits(&self, value: i64) -> bool {
        match self {
            Self::Range(low, high) => {
                low.is_none_or(|low| low <= value) && high.is_none_or(|high| value <= high)
            }
            Self::Row(table) => table
                .rows
                .iter()
                .any(|row| i64::from(row.instance) == value),
        }
    }
}

impl LayoutCoordinates<'_> {
    fn linear(&mut self, layout: &LinearLayout) {
        if layout.second.is_some() && matches!(layout.seed_only, Some(Dimension::Literal(true))) {
            self.seed_only.push(self.coordinates.len());
        }
        self.coordinates.push(run_coordinate(&layout.first.run));
        self.coordinates.extend(
            layout
                .second
                .iter()
                .map(|second| run_coordinate(&second.run)),
        );
    }

    fn circular(&mut self, layout: &CircularLayout) {
        self.coordinates.push(run_coordinate(&layout.angular));
        self.coordinates
            .extend(layout.radial.iter().map(run_coordinate));
    }

    fn mirror(&mut self) {
        self.coordinates.push(Coordinate::between(0, 1));
    }

    fn scale(&mut self, layout: &ScaleLayout) {
        let last = layout
            .count
            .as_ref()
            .and_then(Dimension::literal)
            .and_then(|count| i64::from(count).checked_sub(1_i64));
        self.coordinates.push(Coordinate::Range(Some(0), last));
    }
}

pub(super) fn layout_coordinates<'l, 'a: 'l>(
    records: &DesignRecords<'a>,
    layout: &'l PatternLayout,
) -> Option<LayoutCoordinates<'l>> {
    let mut found = LayoutCoordinates {
        coordinates: Vec::new(),
        seed_only: Vec::new(),
    };
    let layout = match layout {
        PatternLayout::Follow(followed) => followed_layout(records, followed)?,
        layout => layout,
    };
    match layout {
        PatternLayout::Linear(linear) => found.linear(linear),
        PatternLayout::Circular(circular) => found.circular(circular),
        PatternLayout::Path { run, .. } => found.coordinates.push(run_coordinate(run)),
        PatternLayout::Points { points, .. } => {
            let last = match &points.picks {
                Picks::Named(picks) => i64::try_from(picks.as_slice().len()).ok(),
                _ => None,
            };
            found.coordinates.push(Coordinate::Range(Some(1), last));
        }
        PatternLayout::Dimensions(runs) => {
            found.coordinates.extend(runs.iter().map(|run| {
                run.count
                    .as_ref()
                    .and_then(Dimension::literal)
                    .and_then(|count| i64::from(count).checked_sub(1_i64))
                    .map_or(Coordinate::ANY, |last| Coordinate::between(0, last))
            }));
        }
        PatternLayout::Table(table) => found.coordinates.push(Coordinate::Row(table)),
        PatternLayout::Mirror(_) => found.mirror(),
        PatternLayout::Scale(scale) => found.scale(scale),
        PatternLayout::Chain(_) => found.coordinates.push(Coordinate::ANY),
        PatternLayout::Composite(stages) => {
            for stage in stages {
                match stage {
                    CompositeStage::Linear(linear) => found.linear(linear),
                    CompositeStage::Circular(circular) => found.circular(circular),
                    CompositeStage::Mirror(_) => found.mirror(),
                    CompositeStage::Scale(scale) => found.scale(scale),
                    CompositeStage::Native(_) => return None,
                }
            }
        }
        PatternLayout::Follow(_) | PatternLayout::Native(_) => return None,
    }
    Some(found)
}

fn followed_layout<'a>(
    records: &DesignRecords<'a>,
    followed: &OrderedSelection,
) -> Option<&'a PatternLayout> {
    let [pick] = picks::named(followed)? else {
        return None;
    };
    let PickTarget::Feature(target) = &pick.target else {
        return None;
    };
    if pick.context.is_some() {
        return None;
    }
    match &records.features.get(target.as_str())?.definition.operation {
        FeatureOperation::Pattern(pattern) => Some(&pattern.layout),
        FeatureOperation::ComponentPattern(pattern) => Some(&pattern.layout),
        _ => None,
    }
}

/// The coordinate range of a run whose count, and seed where `sides` reads
/// it, are literal (§6.5, Coordinate range). A run whose `sides` is not
/// stated reaches at most `last` and has no lower bound: an unread side may
/// be a `Reverse` arm whose count the run does not state.
fn run_coordinate<'a, Q>(run: &PatternRun<Q>) -> Coordinate<'a> {
    let seed = match &run.seed {
        None => Some(0),
        Some(seed) => seed.literal().map(i64::from),
    };
    sided_coordinate(&run.spacing, run.sides.as_ref(), seed)
}

/// The coordinates of an instance index of a sketch pattern's `layout`, whose
/// runs have their seed first. `None` where the layout does not state its runs.
pub(super) fn sketch_layout_coordinates<S: SketchSpace>(
    layout: &SketchPatternLayout<S>,
) -> Option<LayoutCoordinates<'static>> {
    let coordinates = match layout {
        SketchPatternLayout::Linear { directions } => directions
            .iter()
            .map(|axis| sided_coordinate(&axis.spacing, axis.sides.as_ref(), Some(0)))
            .collect(),
        SketchPatternLayout::Circular { spacing, sides, .. } => {
            vec![sided_coordinate(spacing, sides.as_ref(), Some(0))]
        }
        SketchPatternLayout::Native(_) => return None,
    };
    Some(LayoutCoordinates {
        coordinates,
        seed_only: Vec::new(),
    })
}

fn sided_coordinate<'a, Q>(
    spacing: &Spacing<Q>,
    sides: Option<&RunSides<Q>>,
    seed: Option<i64>,
) -> Coordinate<'a> {
    let Some(last) = literal_count(spacing).and_then(|count| i64::from(count).checked_sub(1_i64))
    else {
        return Coordinate::ANY;
    };
    match sides {
        Some(RunSides::One) => seed.map_or(Coordinate::ANY, |seed| {
            let (Some(low), Some(high)) = (seed.checked_neg(), last.checked_sub(seed)) else {
                return Coordinate::ANY;
            };
            Coordinate::between(low, high)
        }),
        Some(RunSides::Against) => seed.map_or(Coordinate::ANY, |seed| {
            let Some(low) = seed.checked_sub(last) else {
                return Coordinate::ANY;
            };
            Coordinate::between(low, seed)
        }),
        Some(RunSides::Symmetric {
            count: Some(SymmetricMeasure::Total),
            ..
        }) => {
            let reverse = last.div_euclid(2);
            let (Some(low), Some(high)) = (reverse.checked_neg(), last.checked_sub(reverse)) else {
                return Coordinate::ANY;
            };
            Coordinate::between(low, high)
        }
        Some(RunSides::Symmetric { .. }) => {
            let Some(low) = last.checked_neg() else {
                return Coordinate::ANY;
            };
            Coordinate::between(low, last)
        }
        Some(RunSides::Reverse(reverse)) => seed.map_or(Coordinate::ANY, |seed| {
            let (Some(neg_seed), Some(high)) = (seed.checked_neg(), last.checked_sub(seed)) else {
                return Coordinate::ANY;
            };
            let low = literal_count(reverse)
                .and_then(|count| 1_i64.checked_sub(i64::from(count)))
                .map(|rev_low| rev_low.min(neg_seed));
            Coordinate::Range(low, Some(high))
        }),
        None => Coordinate::Range(None, Some(last)),
    }
}

pub(super) fn stated_count<Q>(spacing: &Spacing<Q>) -> Option<&Dimension<u32>> {
    match spacing {
        Spacing::Pitch { count, .. } | Spacing::Span { count, .. } | Spacing::Fit { count } => {
            count.as_ref()
        }
        Spacing::UpTo {
            fill: Some(UpToFill::Count(count)),
            ..
        } => Some(count),
        Spacing::List(_)
        | Spacing::PitchSpan { .. }
        | Spacing::UpTo {
            fill: None | Some(UpToFill::Pitch(_)),
            ..
        }
        | Spacing::Native(_) => None,
    }
}

pub(super) fn literal_count<Q>(spacing: &Spacing<Q>) -> Option<u32> {
    match spacing {
        Spacing::List(spacings) => u32::try_from(spacings.len()).ok()?.checked_add(1),
        _ => stated_count(spacing)?.literal(),
    }
}

fn check_hole_role(
    index: &DesignIndex<'_>,
    name: &TopoName,
    at: &str,
    findings: &mut Vec<Finding>,
) {
    let TopoName::Generated {
        kind,
        feature,
        role: Some(GenerationRole::Hole(_)),
        ..
    } = name
    else {
        return;
    };
    let of_hole = match index.operation(feature.as_str()) {
        None => return,
        Some(FeatureOperation::Hole(_) | FeatureOperation::Native { .. }) => true,
        Some(FeatureOperation::Unresolved { family, .. }) => {
            *family == cadmpeg_ir::design::feature::OperationFamily::Hole
        }
        Some(_) => false,
    };
    if *kind != NameKind::Face || !of_hole {
        super::error(
            findings,
            at,
            cadmpeg_ir::rule!(
                "design.hole-role-name-feature-not-hole",
                "hole role on a {kind:?} name of feature {}, which is not a hole's face",
                feature.as_str()
            ),
        );
    }
}

#[cfg(test)]
mod tests;
