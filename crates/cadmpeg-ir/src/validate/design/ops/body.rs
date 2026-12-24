// SPDX-License-Identifier: Apache-2.0
//! Patterns, template instances, and body operations (§6.5).

use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::text::NonBlankString;

use super::picks::{self, Class};
use super::{assembly, error, Site};
use crate::design::container::Container;
use crate::design::dimension::Dimension;
use crate::design::feature::{Feature, FeatureOperation, OperationFamily};
use crate::design::ids::{FeatureId, ParameterId};
use crate::design::names::{InstanceIndex, NativeName};
use crate::design::ops::body::{
    Combine, DeleteFaces, Flex, Graft, InstanceChange, Kept, MoveFaces, Pattern, PatternInstances,
    PatternSeeds, ReplaceFaces, ReverseBodies, Split, SplitMethod, SplitMode, SplitTool,
    TemplateInstance, TransformBodies, TransformMode, TransformStep, Transformation,
};
use crate::design::ops::shared::{
    CircularLayout, CompositeStage, InstanceOrientation, JointKind, LinearLayout, PatternLayout,
    PatternRun, RunSides, ScaleLayout, Spacing, UpToFill,
};
use crate::design::options::{BooleanOp, ProjectionDirection};
use crate::design::refs::EntityRef;
use crate::design::selection::{OrderedSelection, PickContext, PickDomain, PickTarget, Picked};
use crate::report::check::Finding;

use super::super::records::{DesignRecords, MemberKey};

/// Which spacings a run admits: `Fit` in a circular angular run, a path
/// run, and a circular sketch pattern; `UpTo` in a linear run.
#[derive(Clone, Copy)]
pub(super) struct RunKind {
    pub(super) fit: bool,
    pub(super) up_to: bool,
}

/// A spacing's counts are at least 1, a `List` is nonempty, and
/// `Fit` and `UpTo` occur only where the run admits them.
pub(super) fn check_spacing<Q>(
    site: Site<'_, '_>,
    field: &str,
    spacing: &Spacing<Q>,
    kind: RunKind,
    findings: &mut Vec<Finding>,
) {
    if let Some(count) = spacing_count(spacing) {
        site.bound(findings, |values| {
            (values.get(count)? == 0)
                .then(|| format!("{field} has a count of 0; a count is at least 1"))
        });
    }
    match spacing {
        Spacing::List(values) if values.is_empty() => error(
            findings,
            site.entity,
            crate::rule!("design.empty-list", "{field} is an empty List"),
        ),
        Spacing::Fit { .. } if !kind.fit => error(
            findings,
            site.entity,
            crate::rule!("design.fit-occurs-only-circular-angular-run", "{field} is Fit, which occurs only in a circular angular run, a path run, or a circular sketch pattern"),
        ),
        Spacing::UpTo { .. } if !kind.up_to => error(
            findings,
            site.entity,
            crate::rule!("design.upto-occurs-only-linearrun", "{field} is UpTo, which occurs only in a LinearRun"),
        ),
        _ => {}
    }
}

/// The count a spacing states.
fn spacing_count<Q>(spacing: &Spacing<Q>) -> Option<&Dimension<u32>> {
    match spacing {
        Spacing::Pitch { count, .. } | Spacing::Span { count, .. } | Spacing::Fit { count } => {
            count.as_ref()
        }
        Spacing::UpTo {
            fill: Some(UpToFill::Count(count)),
            ..
        } => Some(count),
        _ => None,
    }
}

/// The literal count a spacing states.
fn literal_count<Q>(spacing: &Spacing<Q>) -> Option<u32> {
    match spacing_count(spacing)? {
        Dimension::Literal(count) => Some(*count),
        _ => None,
    }
}

/// Whether a dimension of a seed feature's definition binds a parameter.
type Binds<'a> = &'a dyn Fn(&str) -> bool;

/// The parameters a seed feature's definition binds by a dimension: the ids
/// its definition holds, and the ids the records of the sketches it owns or
/// names hold.
fn seed_bindings<'a>(index: &DesignRecords<'a>, seeds: &[&'a Feature]) -> BTreeSet<String> {
    let mut held = BTreeSet::new();
    for seed in seeds {
        let definition = super::wire_strings(&seed.definition);
        let mut sketches: BTreeSet<&str> = index
            .owned_sketches(seed.id.as_str())
            .iter()
            .map(|sketch| sketch.id.as_str())
            .collect();
        for name in &definition {
            if index.sketches.contains_key(name.as_str()) {
                sketches.insert(name.as_str());
            }
        }
        for sketch in sketches {
            for constraint in index.sketch_constraints(sketch) {
                held.extend(super::wire_strings(&constraint.relation));
            }
            for entity in index.sketch_entities_of(sketch) {
                held.extend(super::wire_strings(&entity.definition));
            }
        }
        held.extend(definition);
    }
    held
}

/// The seed features a `Features` seed selection picks by their results.
fn seed_features<'a>(index: &DesignRecords<'a>, seeds: &PatternSeeds) -> Option<Vec<&'a Feature>> {
    let PatternSeeds::Features { features, .. } = seeds else {
        return None;
    };
    picks::named(features)?
        .iter()
        .map(|pick| match &pick.target {
            PickTarget::FeatureResult(feature) => index.features.get(feature.as_str()).copied(),
            _ => None,
        })
        .collect()
}

pub(super) fn check_pattern(
    index: &DesignRecords<'_>,
    site: Site<'_, '_>,
    pattern: &Pattern,
    findings: &mut Vec<Finding>,
) {
    match &pattern.seeds {
        PatternSeeds::Features { features, .. } => {
            let allowed = |class| class == Class::FeatureResult;
            if let Some(class) = picks::refused(features, allowed) {
                error(
                    findings,
                    site.entity,
                    crate::rule!(
                        "design.features-seed-picks-picks-feature-results",
                        "a Features seed picks {class}; it picks feature results"
                    ),
                );
            }
        }
        PatternSeeds::Faces(faces) => {
            if let Some(class) = picks::refused(faces, picks::is_face) {
                error(
                    findings,
                    site.entity,
                    crate::rule!(
                        "design.faces-seed-picks-not-face",
                        "a Faces seed picks {class}, not a face"
                    ),
                );
            }
        }
        PatternSeeds::Bodies { bodies, .. } => {
            if let Some(class) = picks::refused(bodies, picks::is_body) {
                error(
                    findings,
                    site.entity,
                    crate::rule!(
                        "design.bodies-seed-picks-not-body",
                        "a Bodies seed picks {class}, not a body"
                    ),
                );
            }
        }
    }
    let seeds = seed_features(index, &pattern.seeds);
    let seeds = seeds.as_deref();
    let bindings = OnceCell::new();
    let binds = |parameter: &str| {
        bindings
            .get_or_init(|| seed_bindings(index, seeds.unwrap_or_default()))
            .contains(parameter)
    };
    let bound: Option<Binds<'_>> = seeds.is_some().then_some(&binds);
    check_layout(index, site, &pattern.layout, false, bound, findings);
    match &pattern.instances {
        PatternInstances::Implicit(overrides) => {
            if matches!(pattern.layout, PatternLayout::Mirror(_)) && !overrides.is_empty() {
                error(
                    findings,
                    site.entity,
                    crate::rule!(
                        "design.mirror-layout-states-instance-overrides",
                        "a Mirror layout states instance overrides"
                    ),
                );
            }
            let indices: Vec<&InstanceIndex> = overrides.iter().map(|o| &o.index).collect();
            check_indices(index, site, &pattern.layout, &indices, findings);
            for instance in overrides {
                if let InstanceChange::Varied { parameters } = &instance.change {
                    if parameters.is_empty() {
                        error(
                            findings,
                            site.entity,
                            crate::rule!(
                                "design.instance-override-varied-parameters-empty",
                                "an instance override's Varied.parameters is empty"
                            ),
                        );
                    }
                    for parameter in parameters.keys() {
                        if bound.is_some_and(|bound| !bound(parameter.as_str())) {
                            error(
                                findings,
                                site.entity,
                                crate::rule!(
                                    "design.varied-names-no-seed-definition-binds",
                                    "Varied names {}, which no seed definition binds",
                                    parameter.as_str()
                                ),
                            );
                        }
                    }
                }
            }
        }
        PatternInstances::Members(members) => {
            let indices: Vec<&InstanceIndex> = members.iter().map(|m| &m.index).collect();
            check_indices(index, site, &pattern.layout, &indices, findings);
            let seeds = seeds.unwrap_or_default();
            let per_member = match &pattern.seeds {
                PatternSeeds::Features { features, .. } => picks::count(features),
                _ => None,
            };
            for member in members {
                if per_member.is_some_and(|count| member.features.len() != count) {
                    error(
                        findings,
                        site.entity,
                        crate::rule!("design.pattern-member-lists-features-lists-one", "a pattern member lists {} features; it lists one per seed feature pick", member.features.len()),
                    );
                }
            }
            let listed: Vec<&str> = members
                .iter()
                .flat_map(|member| &member.features)
                .map(FeatureId::as_str)
                .collect();
            if listed
                .iter()
                .any(|feature| seeds.iter().any(|seed| seed.id.as_str() == *feature))
            {
                error(
                    findings,
                    site.entity,
                    crate::rule!(
                        "design.pattern-member-one-pattern-seeds",
                        "a pattern member is one of the pattern's seeds"
                    ),
                );
            }
            check_generated_members(index, site, "pattern member", &listed, findings);
            check_member_containers(index, site, &listed, findings);
        }
    }
}

/// A pattern's member features belong to the pattern's container. Where that
/// container is ordered, the members' contiguity after the pattern decides it.
fn check_member_containers(
    index: &DesignRecords<'_>,
    site: Site<'_, '_>,
    listed: &[&str],
    findings: &mut Vec<Finding>,
) {
    let Some(container) = index.parents.get(&MemberKey::Feature(site.feature)) else {
        return;
    };
    if matches!(
        index.containers.get(container),
        Some(Container::Ordered { .. } | Container::Unstated { .. })
    ) {
        return;
    }
    for &feature in listed {
        if index.features.contains_key(feature)
            && index.parents.get(&MemberKey::Feature(feature)) != Some(container)
        {
            error(
                findings,
                site.entity,
                crate::rule!(
                    "design.pattern-member-outside-pattern-container",
                    "pattern member {feature} is no member of the pattern's container"
                ),
            );
        }
    }
}

/// Each feature that a pattern's `Members` or a template instance's `members`
/// lists belongs to one generator.
pub(super) fn check_generators(index: &DesignRecords<'_>, findings: &mut Vec<Finding>) {
    let mut generators: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for (_, generator, definition) in index.ir.design.feature_definitions() {
        let members: Vec<&str> = match &definition.operation {
            FeatureOperation::Pattern(pattern) => match &pattern.instances {
                PatternInstances::Members(members) => members
                    .iter()
                    .flat_map(|member| &member.features)
                    .map(FeatureId::as_str)
                    .collect(),
                PatternInstances::Implicit(_) => Vec::new(),
            },
            FeatureOperation::TemplateInstance(instance) => {
                instance.members.iter().map(FeatureId::as_str).collect()
            }
            _ => Vec::new(),
        };
        for member in members {
            generators.entry(member).or_default().insert(generator);
        }
    }
    for (member, generators) in generators {
        if generators.len() > 1 {
            let names: Vec<&str> = generators.into_iter().collect();
            error(
                findings,
                member,
                crate::rule!(
                    "design.member-listed-several-generators",
                    "feature is a member of several generators: {}",
                    names.join(", ")
                ),
            );
        }
    }
}

/// Generated members exist, are not driven, and follow the generating
/// feature contiguously in its container.
fn check_generated_members(
    index: &DesignRecords<'_>,
    site: Site<'_, '_>,
    what: &str,
    listed: &[&str],
    findings: &mut Vec<Finding>,
) {
    for &feature in listed {
        match index.features.get(feature) {
            None => error(
                findings,
                site.entity,
                crate::rule!(
                    "design.no-feature-design",
                    "{what} {feature} is no feature of the design"
                ),
            ),
            Some(record) if record.driven_by.is_some() => error(
                findings,
                site.entity,
                crate::rule!("design.driven", "{what} {feature} has driven_by"),
            ),
            Some(_) => {}
        }
    }
    let Some(container) = index.parents.get(&MemberKey::Feature(site.feature)) else {
        return;
    };
    let Some(Container::Ordered { members, .. }) = index.containers.get(container) else {
        return;
    };
    let keys: Vec<MemberKey<'_>> = members.iter().map(MemberKey::of).collect();
    let Some(at) = keys
        .iter()
        .position(|key| *key == MemberKey::Feature(site.feature))
    else {
        return;
    };
    let wanted: BTreeSet<&str> = listed.iter().copied().collect();
    let following: BTreeSet<&str> = keys
        .iter()
        .skip(at + 1)
        .take(wanted.len())
        .filter_map(|key| match key {
            MemberKey::Feature(id) => Some(*id),
            MemberKey::Container(_) => None,
        })
        .collect();
    if following != wanted {
        error(
            findings,
            site.entity,
            crate::rule!(
                "design.do-not-follow-feature-contiguously-container",
                "the {what}s do not follow the feature contiguously in its container"
            ),
        );
    }
}

/// The coordinates an index of the layout holds, where the layout decides
/// them (§6.5): a `Composite` the sum of its stages', a `Follow` its
/// followed pattern's. `follow` is whether a `Follow` is resolved; a
/// followed pattern's own `Follow` is not, since no pattern follows a
/// follower.
fn coordinates(index: &DesignRecords<'_>, layout: &PatternLayout, follow: bool) -> Option<usize> {
    match layout {
        PatternLayout::Linear(linear) => Some(1 + usize::from(linear.second.is_some())),
        PatternLayout::Circular(circular) => Some(1 + usize::from(circular.radial.is_some())),
        PatternLayout::Path { .. }
        | PatternLayout::Chain(_)
        | PatternLayout::Points { .. }
        | PatternLayout::Table(_)
        | PatternLayout::Mirror(_)
        | PatternLayout::Scale(_) => Some(1),
        PatternLayout::Dimensions(runs) => Some(runs.len()),
        PatternLayout::Composite(stages) => stages
            .iter()
            .map(|stage| match stage {
                CompositeStage::Linear(linear) => Some(1 + usize::from(linear.second.is_some())),
                CompositeStage::Circular(circular) => {
                    Some(1 + usize::from(circular.radial.is_some()))
                }
                CompositeStage::Mirror(_) | CompositeStage::Scale(_) => Some(1),
                CompositeStage::Native(_) => None,
            })
            .sum(),
        PatternLayout::Follow(followed) if follow => {
            coordinates(index, followed_layout(index, followed)?, false)
        }
        PatternLayout::Follow(_) | PatternLayout::Native(_) => None,
    }
}

/// The layout of the pattern a `Follow` picks, where it picks one feature
/// of this definition that states a pattern operation.
fn followed_layout<'a>(
    index: &DesignRecords<'a>,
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
    match &index.features.get(target.as_str())?.definition.operation {
        FeatureOperation::Pattern(pattern) => Some(&pattern.layout),
        FeatureOperation::ComponentPattern(pattern) => Some(&pattern.layout),
        _ => None,
    }
}

pub(super) fn check_indices(
    index: &DesignRecords<'_>,
    site: Site<'_, '_>,
    layout: &PatternLayout,
    indices: &[&InstanceIndex],
    findings: &mut Vec<Finding>,
) {
    let seed_only = matches!(
        layout,
        PatternLayout::Linear(LinearLayout {
            seed_only: Some(Dimension::Literal(true)),
            ..
        })
    );
    let expected = coordinates(index, layout, true);
    let mut seen = BTreeSet::new();
    for index in indices {
        if !seen.insert(&index.0) {
            error(
                findings,
                site.entity,
                crate::rule!(
                    "design.instance-index-repeats",
                    "instance index {:?} repeats",
                    index.0
                ),
            );
        }
        if index.0.iter().all(|&coordinate| coordinate == 0) {
            error(
                findings,
                site.entity,
                crate::rule!(
                    "design.instance-index-all-zeros-seed",
                    "instance index {:?} is all zeros, the seed's",
                    index.0
                ),
            );
        }
        if expected.is_some_and(|expected| index.0.len() != expected) {
            error(
                findings,
                site.entity,
                crate::rule!(
                    "design.instance-index-other-one-coordinate-per",
                    "instance index {:?} has other than one coordinate per run",
                    index.0
                ),
            );
        }
        let runs = super::super::names::index_in_runs(layout, index);
        if runs.is_some_and(|(in_range, _)| !in_range) {
            error(
                findings,
                site.entity,
                crate::rule!(
                    "design.instance-index-lies-outside-run-coordinate",
                    "instance index {:?} lies outside a run's coordinate range",
                    index.0
                ),
            );
        }
        let staged = runs.is_none_or(|(_, seed_only)| seed_only);
        if (seed_only && !index.0.contains(&0)) || !staged {
            error(
                findings,
                site.entity,
                crate::rule!(
                    "design.instance-index-no-zero-coordinate-under",
                    "instance index {:?} has no zero coordinate under seed_only",
                    index.0
                ),
            );
        }
    }
}

pub(super) fn check_layout(
    index: &DesignRecords<'_>,
    site: Site<'_, '_>,
    layout: &PatternLayout,
    component: bool,
    bound: Option<Binds<'_>>,
    findings: &mut Vec<Finding>,
) {
    match layout {
        PatternLayout::Linear(linear) => check_linear(site, linear, bound, findings),
        PatternLayout::Circular(circular) => check_circular(site, circular, bound, findings),
        PatternLayout::Path {
            path,
            run,
            orientation,
        } => {
            super::options::check_path(site, "PatternLayout::Path.path", path, findings);
            check_run(site, "a path run", run, ANGULAR_RUN, true, bound, findings);
            check_orientation(site, orientation.as_ref(), true, findings);
        }
        PatternLayout::Dimensions(runs) => {
            if runs.is_empty() {
                error(
                    findings,
                    site.entity,
                    crate::rule!(
                        "design.patternlayout-dimensions-empty",
                        "PatternLayout::Dimensions is empty"
                    ),
                );
            }
            for run in runs {
                if run.increments.is_empty() {
                    error(
                        findings,
                        site.entity,
                        crate::rule!(
                            "design.dimensions-run-no-increment",
                            "a Dimensions run has no increment"
                        ),
                    );
                }
                site.bound(findings, |values| {
                    (values.get(run.count.as_ref()?)? == 0)
                        .then(|| "a Dimensions run has a count of 0".to_owned())
                });
                check_increments(site, &run.increments, bound, findings);
            }
        }
        PatternLayout::Table(table) => {
            let distinct: BTreeSet<&str> =
                table.parameters.iter().map(ParameterId::as_str).collect();
            if table.parameters.is_empty() || distinct.len() != table.parameters.len() {
                error(
                    findings,
                    site.entity,
                    crate::rule!(
                        "design.table-parameters-empty-repeat",
                        "a Table's parameters are empty or repeat"
                    ),
                );
            }
            let mut rows = BTreeSet::new();
            for row in &table.rows {
                if row.values.len() != table.parameters.len() {
                    error(
                        findings,
                        site.entity,
                        crate::rule!(
                            "design.table-row-holds-values-parameters",
                            "a Table row holds {} values for {} parameters",
                            row.values.len(),
                            table.parameters.len()
                        ),
                    );
                }
                if !rows.insert(row.instance) {
                    error(
                        findings,
                        site.entity,
                        crate::rule!(
                            "design.table-row-instance-repeats",
                            "Table row instance {} repeats",
                            row.instance
                        ),
                    );
                }
            }
        }
        PatternLayout::Composite(stages) => {
            if stages.len() < 2 {
                error(
                    findings,
                    site.entity,
                    crate::rule!(
                        "design.composite-layout-fewer-two-stages",
                        "a Composite layout has fewer than two stages"
                    ),
                );
            }
            let mut made: Option<u64> = Some(1);
            for (at, stage) in stages.iter().enumerate() {
                if let CompositeStage::Scale(ScaleLayout {
                    count: Some(Dimension::Literal(count)),
                    ..
                }) = stage
                {
                    if at > 0
                        && made.is_some_and(|made| *count == 0 || made % u64::from(*count) != 0)
                    {
                        error(
                            findings,
                            site.entity,
                            crate::rule!("design.scale-stage-count-does-not-divide", "a Scale stage's count does not divide the instances the stages before it make"),
                        );
                    }
                }
                made = made.zip(instances(stage)).map(|(made, stage)| made * stage);
                match stage {
                    CompositeStage::Linear(linear) => check_linear(site, linear, bound, findings),
                    CompositeStage::Circular(circular) => {
                        check_circular(site, circular, bound, findings);
                    }
                    CompositeStage::Scale(scale) => check_scale(site, scale, findings),
                    CompositeStage::Mirror(_) | CompositeStage::Native(_) => {}
                }
            }
        }
        PatternLayout::Scale(scale) => check_scale(site, scale, findings),
        PatternLayout::Follow(followed) => check_follow(index, site, followed, findings),
        PatternLayout::Chain(chain) => {
            if !component {
                error(
                    findings,
                    site.entity,
                    crate::rule!(
                        "design.patternlayout-chain-occurs-only-componentpattern",
                        "PatternLayout::Chain occurs only in a ComponentPattern"
                    ),
                );
            }
            super::options::check_path(site, "ChainLayout.path", &chain.path, findings);
            if let crate::design::ops::shared::ChainLinks::Connected(links) = &chain.links {
                for link in links {
                    if link.pins[0] == link.pins[1] {
                        error(
                            findings,
                            site.entity,
                            crate::rule!(
                                "design.chain-link-two-pins-one-axis",
                                "a chain link's two pins are one axis"
                            ),
                        );
                    }
                }
            }
        }
        PatternLayout::Points { .. } | PatternLayout::Mirror(_) | PatternLayout::Native(_) => {}
    }
}

const LINEAR_RUN: RunKind = RunKind {
    fit: false,
    up_to: true,
};

const ANGULAR_RUN: RunKind = RunKind {
    fit: true,
    up_to: false,
};

const RADIAL_RUN: RunKind = RunKind {
    fit: false,
    up_to: false,
};

fn check_linear(
    site: Site<'_, '_>,
    layout: &LinearLayout,
    bound: Option<Binds<'_>>,
    findings: &mut Vec<Finding>,
) {
    if layout.seed_only.is_some() && layout.second.is_none() {
        error(
            findings,
            site.entity,
            crate::rule!(
                "design.patternlayout-linear-seed-only-occurs-without",
                "PatternLayout::Linear.seed_only occurs without second"
            ),
        );
    }
    for run in std::iter::once(&layout.first).chain(&layout.second) {
        check_run(
            site,
            "a linear run",
            &run.run,
            LINEAR_RUN,
            false,
            bound,
            findings,
        );
    }
}

fn check_circular(
    site: Site<'_, '_>,
    layout: &CircularLayout,
    bound: Option<Binds<'_>>,
    findings: &mut Vec<Finding>,
) {
    check_run(
        site,
        "a circular run",
        &layout.angular,
        ANGULAR_RUN,
        false,
        bound,
        findings,
    );
    if let Some(radial) = &layout.radial {
        check_run(
            site,
            "a radial run",
            radial,
            RADIAL_RUN,
            false,
            bound,
            findings,
        );
    }
    check_orientation(site, layout.orientation.as_ref(), false, findings);
}

fn check_scale(site: Site<'_, '_>, layout: &ScaleLayout, findings: &mut Vec<Finding>) {
    site.bound(findings, |values| {
        (values.get(layout.count.as_ref()?)? < 2)
            .then(|| "a Scale layout's count is below 2".to_owned())
    });
}

/// The instances a stage makes, where its counts are literal.
fn instances(stage: &CompositeStage) -> Option<u64> {
    let run = |spacing: &Spacing<_>| literal_count(spacing).map(u64::from);
    match stage {
        CompositeStage::Linear(LinearLayout { first, second, .. }) => {
            let first = literal_count(&first.run.spacing).map(u64::from)?;
            match second {
                Some(second) => Some(first * literal_count(&second.run.spacing).map(u64::from)?),
                None => Some(first),
            }
        }
        CompositeStage::Circular(CircularLayout {
            angular, radial, ..
        }) => {
            let angular = run(&angular.spacing)?;
            match radial {
                Some(radial) => Some(angular * literal_count(&radial.spacing).map(u64::from)?),
                None => Some(angular),
            }
        }
        CompositeStage::Scale(ScaleLayout {
            count: Some(Dimension::Literal(count)),
            ..
        }) => Some(u64::from(*count)),
        CompositeStage::Scale(_) | CompositeStage::Mirror(_) | CompositeStage::Native(_) => None,
    }
}

fn check_run<Q>(
    site: Site<'_, '_>,
    field: &str,
    run: &PatternRun<Q>,
    kind: RunKind,
    path: bool,
    bound: Option<Binds<'_>>,
    findings: &mut Vec<Finding>,
) {
    check_spacing(site, field, &run.spacing, kind, findings);
    if matches!(run.sides, Some(RunSides::Against)) && !path {
        error(
            findings,
            site.entity,
            crate::rule!(
                "design.runsides-against-occurs-occurs-only-path",
                "RunSides::Against occurs in {field}; it occurs only in a Path layout's run"
            ),
        );
    }
    if let Some(RunSides::Reverse(spacing)) = &run.sides {
        check_spacing(site, field, spacing, kind, findings);
    }
    if let (Some(seed), Some(count)) = (&run.seed, spacing_count(&run.spacing)) {
        site.bound(findings, |values| {
            let (seed, count) = (values.get(seed)?, values.get(count)?);
            (seed >= count).then(|| format!("{field}'s seed {seed} is not below its count {count}"))
        });
    }
    check_increments(site, &run.increments, bound, findings);
}

fn check_increments(
    site: Site<'_, '_>,
    increments: &[crate::design::ops::shared::Increment],
    bound: Option<Binds<'_>>,
    findings: &mut Vec<Finding>,
) {
    let mut seen = BTreeSet::new();
    for increment in increments {
        let parameter = increment.parameter.as_str();
        if !seen.insert(parameter) {
            error(
                findings,
                site.entity,
                crate::rule!(
                    "design.increment-parameter-appears-twice-one-run",
                    "increment parameter {parameter} appears twice in one run"
                ),
            );
        }
        if bound.is_some_and(|bound| !bound(parameter)) {
            error(
                findings,
                site.entity,
                crate::rule!("design.increment-parameter-bound-no-dimension-seed", "increment parameter {parameter} is bound by no dimension of a seed feature's definition"),
            );
        }
    }
}

fn check_orientation(
    site: Site<'_, '_>,
    orientation: Option<&InstanceOrientation>,
    path: bool,
    findings: &mut Vec<Finding>,
) {
    if let Some(InstanceOrientation::Rolled { reference_axis, .. }) = orientation {
        if !path {
            error(
                findings,
                site.entity,
                crate::rule!(
                    "design.instanceorientation-rolled-occurs-only-path-layout",
                    "InstanceOrientation::Rolled occurs only in a Path layout"
                ),
            );
        }
        if *reference_axis == crate::design::construction::FrameAxis::X {
            error(
                findings,
                site.entity,
                crate::rule!(
                    "design.instanceorientation-rolled-reference-axis-x-y",
                    "InstanceOrientation::Rolled's reference_axis is X; it is Y or Z"
                ),
            );
        }
    }
}

/// `Follow` holds one pick of a pattern, which is neither the pattern
/// itself nor one that follows it.
fn check_follow(
    index: &DesignRecords<'_>,
    site: Site<'_, '_>,
    followed: &OrderedSelection,
    findings: &mut Vec<Finding>,
) {
    let Some(picks) = picks::named(followed) else {
        return;
    };
    if picks.len() != 1 {
        error(
            findings,
            site.entity,
            crate::rule!(
                "design.patternlayout-follow-holds-picks-holds-one",
                "PatternLayout::Follow holds {} picks; it holds one",
                picks.len()
            ),
        );
        return;
    }
    let pick = &picks[0];
    let PickTarget::Feature(target) = &pick.target else {
        if !matches!(pick.target, PickTarget::Native { .. }) {
            error(
                findings,
                site.entity,
                crate::rule!(
                    "design.patternlayout-follow-picks-other-pattern-feature",
                    "PatternLayout::Follow picks other than a pattern feature"
                ),
            );
        }
        return;
    };
    if pick.context.is_some() {
        return;
    }
    let mut at = target.as_str();
    for _ in 0..=index.features.len() {
        if at == site.feature {
            error(
                findings,
                site.entity,
                crate::rule!(
                    "design.patternlayout-follow-reaches-pattern-itself",
                    "PatternLayout::Follow reaches the pattern itself"
                ),
            );
            return;
        }
        let layout = match index.features.get(at).map(|f| &f.definition.operation) {
            Some(FeatureOperation::Pattern(pattern)) => &pattern.layout,
            Some(FeatureOperation::ComponentPattern(pattern)) => &pattern.layout,
            Some(
                FeatureOperation::Unresolved {
                    family: OperationFamily::Pattern | OperationFamily::ComponentPattern,
                    ..
                }
                | FeatureOperation::Native { .. },
            ) => return,
            _ => {
                if at == target.as_str() {
                    error(
                        findings,
                        site.entity,
                        crate::rule!(
                            "design.patternlayout-follow-picks-no-pattern",
                            "PatternLayout::Follow picks {at}, which is no pattern"
                        ),
                    );
                }
                return;
            }
        };
        let PatternLayout::Follow(next) = layout else {
            return;
        };
        let Some([next]) = picks::named(next) else {
            return;
        };
        let PickTarget::Feature(next) = &next.target else {
            return;
        };
        at = next.as_str();
    }
}

pub(super) fn check_template_instance(
    index: &DesignRecords<'_>,
    site: Site<'_, '_>,
    instance: &TemplateInstance,
    findings: &mut Vec<Finding>,
) {
    let repeated = |roles: Vec<&str>| {
        let distinct: BTreeSet<&str> = roles.iter().copied().collect();
        distinct.len() != roles.len()
    };
    if repeated(
        instance
            .inputs
            .iter()
            .filter_map(|input| input.role.as_ref().map(NonBlankString::as_str))
            .collect(),
    ) || repeated(
        instance
            .parameters
            .iter()
            .filter_map(|parameter| parameter.role.as_ref().map(NonBlankString::as_str))
            .collect(),
    ) {
        error(
            findings,
            site.entity,
            crate::rule!(
                "design.templateinstance-repeats-role-within-inputs-parameters",
                "a TemplateInstance repeats a role within its inputs or its parameters"
            ),
        );
    }
    for parameter in &instance.parameters {
        let scope = index
            .parameters
            .get(parameter.parameter.as_str())
            .map(|p| p.scope.as_str());
        if scope.is_none() || (site.scope.is_some() && scope != site.scope) {
            error(
                findings,
                site.entity,
                crate::rule!(
                    "design.template-parameter-no-parameter-instance-scope",
                    "template parameter {} is no parameter of the instance's scope",
                    parameter.parameter.as_str()
                ),
            );
        }
    }
    let listed: Vec<&str> = instance.members.iter().map(FeatureId::as_str).collect();
    check_generated_members(index, site, "template member", &listed, findings);
}

/// Part 10 (§6.5): "`target` is `None` only with `Join`, `Intersect`, or
/// `Compound`, or where the definition states `assembly`". Where it states
/// `assembly`, `target` is `None` (§6.7), which `check_assembly_feature`
/// checks.
pub(super) fn check_combine(site: Site<'_, '_>, combine: &Combine, findings: &mut Vec<Finding>) {
    if matches!(combine.op, Some(BooleanOp::Sew)) {
        error(
            findings,
            site.entity,
            crate::rule!(
                "design.combine-op-sew-join-cut-intersect",
                "Combine.op is Sew; it is Join, Cut, Intersect, Assemble, Compound, or Native"
            ),
        );
    }
    if picks::is_empty(&combine.tools) {
        error(
            findings,
            site.entity,
            crate::rule!("design.combine-tools-empty", "Combine.tools is empty"),
        );
    }
    if let Some(target) = &combine.target {
        if picks::share_pick(target, &combine.tools) {
            error(
                findings,
                site.entity,
                crate::rule!(
                    "design.pick-both-combine-target-combine-tools",
                    "a pick is in both Combine.target and Combine.tools"
                ),
            );
        }
        if matches!(combine.op, Some(BooleanOp::Compound)) {
            error(
                findings,
                site.entity,
                crate::rule!(
                    "design.compound-combine-states-target",
                    "a Compound combine states a target"
                ),
            );
        }
    } else if !site.assembly
        && matches!(
            combine.op,
            Some(BooleanOp::Cut | BooleanOp::Assemble | BooleanOp::Sew)
        )
    {
        error(
            findings,
            site.entity,
            crate::rule!(
                "design.combine-target-none-op-other-join",
                "Combine.target is None with an op other than Join, Intersect, or Compound"
            ),
        );
    }
}

pub(super) fn check_split(site: Site<'_, '_>, split: &Split, findings: &mut Vec<Finding>) {
    match &split.mode {
        SplitMode::ByTools {
            targets,
            tools,
            method,
            kept,
        } => {
            let allowed = |class| picks::is_body(class) || picks::is_face(class);
            match targets {
                Some(targets) => {
                    if let Some(class) = picks::refused(targets, allowed) {
                        error(
                            findings,
                            site.entity,
                            crate::rule!(
                                "design.bytools-targets-picks-picks-bodies-faces",
                                "ByTools.targets picks {class}; it picks bodies or faces"
                            ),
                        );
                    }
                }
                None if !site.assembly => error(
                    findings,
                    site.entity,
                    crate::rule!(
                        "design.bytools-targets-none-definition-states-no",
                        "ByTools.targets is None in a definition that states no assembly"
                    ),
                ),
                None => {}
            }
            let curves = match tools {
                SplitTool::Geometry {
                    tools: geometry, ..
                } => {
                    if let Some([alone]) = picks::named(geometry) {
                        if matches!(picks::class(alone), Class::Datum | Class::Principal(_)) {
                            error(
                                findings,
                                site.entity,
                                crate::rule!("design.splittool-geometry-picks-one-datum-principal", "SplitTool::Geometry picks one datum or principal entity alone, which is SplitTool::Plane"),
                            );
                        }
                    }
                    picks::classes(geometry)
                }
                SplitTool::Plane(_) => Vec::new(),
                SplitTool::Silhouette(_) => {
                    if method.is_some() {
                        error(
                            findings,
                            site.entity,
                            crate::rule!(
                                "design.silhouette-split-states-method",
                                "a Silhouette split states a method"
                            ),
                        );
                    }
                    if matches!(kept, Some(Kept::Side { .. } | Kept::Pieces { .. })) {
                        error(
                            findings,
                            site.entity,
                            crate::rule!(
                                "design.silhouette-split-keeps-side-pieces-keeps",
                                "a Silhouette split keeps a side or pieces; it keeps All or Native"
                            ),
                        );
                    }
                    Vec::new()
                }
            };
            let curve = |class: &Class| {
                matches!(
                    class,
                    Class::Name(
                        crate::design::names::NameKind::Curve
                            | crate::design::names::NameKind::Edge
                    ) | Class::SketchEntity
                        | Class::SpatialSketchEntity
                        | Class::Sketch
                        | Class::Unknown
                )
            };
            let sketched = |class: &Class| {
                matches!(class, Class::SketchEntity | Class::Sketch | Class::Unknown)
            };
            if let Some(SplitMethod::Project(direction)) = method {
                if !curves.iter().any(curve) {
                    error(
                        findings,
                        site.entity,
                        crate::rule!(
                            "design.splitmethod-project-occurs-where-no-tool",
                            "SplitMethod::Project occurs where no tool is a curve"
                        ),
                    );
                }
                if matches!(**direction, ProjectionDirection::SketchNormal)
                    && !curves.iter().any(sketched)
                {
                    error(
                        findings,
                        site.entity,
                        crate::rule!(
                            "design.sketchnormal-occurs-where-no-tool-curve",
                            "SketchNormal occurs where no tool curve belongs to a sketch"
                        ),
                    );
                }
            }
            if let Some(kept) = kept {
                check_kept(site, kept, findings);
            }
        }
        SplitMode::Mutual { elements, kept } => {
            let count = picks::count(elements);
            if count.is_some_and(|count| count < 2) {
                error(
                    findings,
                    site.entity,
                    crate::rule!(
                        "design.splitmode-mutual-elements-holds-fewer-two",
                        "SplitMode::Mutual.elements holds fewer than two picks"
                    ),
                );
            }
            match kept {
                Some(Kept::Side { side }) => {
                    if count.is_some_and(|count| side.len() != count) {
                        error(
                            findings,
                            site.entity,
                            crate::rule!(
                                "design.kept-side-holds-entries-elements",
                                "Kept::Side holds {} entries for {} elements",
                                side.len(),
                                count.unwrap_or_default()
                            ),
                        );
                    }
                }
                Some(kept) => check_kept(site, kept, findings),
                None => {}
            }
        }
    }
}

/// The entity that a piece pick divides, by one of the statements that name it.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum DividedEntity<'a> {
    /// The target, with the source's name where the target is `Native`.
    Target {
        target: &'a PickTarget,
        context: Option<&'a PickContext>,
        native: Option<&'a NativeName>,
    },
    /// The entities that the pick resolves to.
    Resolved {
        entities: &'a [EntityRef],
        context: Option<&'a PickContext>,
    },
}

impl<'a> DividedEntity<'a> {
    fn of(pick: &'a Picked) -> [Option<Self>; 2] {
        let context = pick.context.as_ref();
        let native = match pick.target {
            PickTarget::Native { .. } => pick.native.as_ref().map(Some),
            _ => Some(None),
        };
        let target = native.map(|native| Self::Target {
            target: &pick.target,
            context,
            native,
        });
        let resolved = pick
            .resolved
            .as_deref()
            .filter(|entities| !entities.is_empty())
            .map(|entities| Self::Resolved { entities, context });
        [target, resolved]
    }
}

fn check_kept<S>(site: Site<'_, '_>, kept: &Kept<S>, findings: &mut Vec<Finding>) {
    let Kept::Pieces { keep, remove } = kept else {
        return;
    };
    if keep.is_none() && remove.is_none() {
        error(
            findings,
            site.entity,
            crate::rule!(
                "design.kept-pieces-states-neither-keep-nor",
                "Kept::Pieces states neither keep nor remove"
            ),
        );
    }
    for list in [keep, remove].into_iter().flatten() {
        let Some(picks) = picks::named(list) else {
            continue;
        };
        let mut counts = BTreeMap::new();
        let mut broken = false;
        for pick in picks {
            let Some(PickDomain::Fragment(fragment)) = &pick.domain else {
                continue;
            };
            broken |= fragment.index >= fragment.count;
            for entity in DividedEntity::of(pick).into_iter().flatten() {
                broken |= *counts.entry(entity).or_insert(fragment.count) != fragment.count;
            }
        }
        if broken {
            error(
                findings,
                site.entity,
                crate::rule!("design.piece-picks-one-list-do-not", "piece picks of one entity in one list do not share one fragment count, or an index is not below it"),
            );
        }
    }
}

pub(super) fn check_reverse_bodies(
    site: Site<'_, '_>,
    reverse: &ReverseBodies,
    findings: &mut Vec<Finding>,
) {
    if let Some(class) = picks::refused(&reverse.bodies, picks::is_body) {
        error(
            findings,
            site.entity,
            crate::rule!(
                "design.reversebodies-bodies-picks-picks-bodies",
                "ReverseBodies.bodies picks {class}; it picks bodies"
            ),
        );
    }
}

pub(super) fn check_transform_bodies(
    site: Site<'_, '_>,
    transform: &TransformBodies,
    findings: &mut Vec<Finding>,
) {
    let allowed = |class| picks::is_body(class) || class == Class::Component;
    if let Some(class) = picks::refused(&transform.bodies, allowed) {
        error(
            findings,
            site.entity,
            crate::rule!(
                "design.transformbodies-bodies-picks-picks-bodies-components",
                "TransformBodies.bodies picks {class}; it picks bodies or components"
            ),
        );
    }
    check_transformation(site, &transform.transformation, findings);
    if let Some(TransformMode::Copy { count, divisions }) = &transform.mode {
        site.bound(findings, |values| {
            (values.get(count.as_ref()?)? == 0)
                .then(|| "Copy.count is 0; it is at least 1".to_owned())
        });
        if let Some(divisions) = divisions {
            site.bound(findings, |values| {
                (values.get(divisions)? == 0)
                    .then(|| "Copy.divisions is 0; it is at least 1".to_owned())
            });
        }
        let divided = match divisions {
            Some(Dimension::Literal(divisions)) => *divisions > 1,
            Some(_) => true,
            None => false,
        };
        let linear = transform.transformation.steps.iter().all(|step| {
            matches!(
                step,
                TransformStep::Translate { .. }
                    | TransformStep::Components { .. }
                    | TransformStep::PointToPoint { .. }
                    | TransformStep::Rotate { .. }
            )
        });
        if divided && !linear && matches!(divisions, Some(Dimension::Literal(_))) {
            error(
                findings,
                site.entity,
                crate::rule!("design.divisions-above-1-occur-where-step", "divisions above 1 occur where a step is other than Translate, Components, PointToPoint, or Rotate"),
            );
        }
    }
}

fn check_transformation(
    site: Site<'_, '_>,
    transformation: &Transformation,
    findings: &mut Vec<Finding>,
) {
    if transformation.steps.is_empty() {
        error(
            findings,
            site.entity,
            crate::rule!(
                "design.transformation-steps-empty",
                "Transformation.steps is empty"
            ),
        );
    }
    for step in &transformation.steps {
        let TransformStep::Constrained { mates } = step else {
            continue;
        };
        if mates.is_empty() {
            error(
                findings,
                site.entity,
                crate::rule!(
                    "design.constrained-step-no-mate",
                    "a Constrained step has no mate"
                ),
            );
        }
        for mate in mates {
            if !matches!(
                mate.kind,
                JointKind::Coincident { .. }
                    | JointKind::Parallel
                    | JointKind::Perpendicular
                    | JointKind::Tangent { .. }
                    | JointKind::Concentric
                    | JointKind::Distance { .. }
                    | JointKind::Angle { .. }
            ) {
                error(
                    findings,
                    site.entity,
                    crate::rule!("design.constrained-step-mate-kind-other-coincident", "a Constrained step's mate is of a kind other than Coincident, Parallel, Perpendicular, Tangent, Concentric, Distance, or Angle"),
                );
            }
            assembly::check_connectors(site, &mate.connectors, &mate.kind, findings);
        }
    }
}

pub(super) fn check_flex(site: Site<'_, '_>, flex: &Flex, findings: &mut Vec<Finding>) {
    if let Some(class) = picks::refused(&flex.bodies, picks::is_body) {
        error(
            findings,
            site.entity,
            crate::rule!(
                "design.flex-bodies-picks-not-body",
                "Flex.bodies picks {class}, not a body"
            ),
        );
    }
}

fn check_faces(
    site: Site<'_, '_>,
    field: &str,
    faces: &crate::design::selection::SetSelection,
    findings: &mut Vec<Finding>,
) {
    if let Some(class) = picks::refused(faces, picks::is_face) {
        error(
            findings,
            site.entity,
            crate::rule!("design.picks-not-face", "{field} picks {class}, not a face"),
        );
    }
}

pub(super) fn check_move_faces(site: Site<'_, '_>, faces: &MoveFaces, findings: &mut Vec<Finding>) {
    check_faces(site, "MoveFaces.faces", &faces.faces, findings);
    check_transformation(site, &faces.transformation, findings);
}

pub(super) fn check_delete_faces(
    site: Site<'_, '_>,
    faces: &DeleteFaces,
    findings: &mut Vec<Finding>,
) {
    check_faces(site, "DeleteFaces.faces", &faces.faces, findings);
}

pub(super) fn check_replace_faces(
    site: Site<'_, '_>,
    faces: &ReplaceFaces,
    findings: &mut Vec<Finding>,
) {
    check_faces(site, "ReplaceFaces.faces", &faces.faces, findings);
    if picks::is_empty(&faces.replacement) {
        error(
            findings,
            site.entity,
            crate::rule!(
                "design.replacefaces-replacement-empty",
                "ReplaceFaces.replacement is empty"
            ),
        );
    }
    if picks::share_pick(&faces.faces, &faces.replacement) {
        error(
            findings,
            site.entity,
            crate::rule!(
                "design.replacefaces-replacement-shares-pick-faces",
                "ReplaceFaces.replacement shares a pick with faces"
            ),
        );
    }
}

pub(super) fn check_graft(site: Site<'_, '_>, graft: &Graft, findings: &mut Vec<Finding>) {
    if picks::count(&graft.body).is_some_and(|count| count != 1)
        || picks::refused(&graft.body, picks::is_body).is_some()
    {
        error(
            findings,
            site.entity,
            crate::rule!(
                "design.graft-body-picks-other-one-solid",
                "Graft.body picks other than one solid body"
            ),
        );
    }
    let allowed = |class| picks::is_body(class) || picks::is_face(class);
    if let Some(class) = picks::refused(&graft.sheet, allowed) {
        error(
            findings,
            site.entity,
            crate::rule!(
                "design.graft-sheet-picks-picks-sheet-bodies",
                "Graft.sheet picks {class}; it picks sheet bodies or faces"
            ),
        );
    }
}
