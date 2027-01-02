// SPDX-License-Identifier: Apache-2.0
//! The rules on selections (§5.8, part 10 "Selections").
//!
//! A pick's target is checked in the definition it resolves in; a pick with
//! a context resolves in another definition, whose order the owner's
//! anchor does not reach, so its order is not checked here. A pick whose
//! target definition has no scope in this document is not checked.

use cadmpeg_ir::report::check::Ruled;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::parallelism::Schedule;
use cadmpeg_core::CodecError;

use cadmpeg_ir::design::anchored::AnchoredStates;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::ConfigurationId;
use cadmpeg_ir::design::names::TopoName;
use cadmpeg_ir::design::ops::datum::DatumElement;
use cadmpeg_ir::design::refs::{EntityRef, Member, Position};
use cadmpeg_ir::design::selection::{
    Anchor, DatumPart, DefinitionRef, OccurrencePath, PickContext, PickDomain, PickResolution,
    PickTarget, Picked, SelectionRule, SetSelection, StepRef,
};
use cadmpeg_ir::document::native_view::NativeView;
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::report::check::{Check, Finding};
use cadmpeg_ir::report::Severity;

use super::configurations::check_configuration_ref;
use super::evaluations::check_resulting_position;
use super::index::{DesignIndex, StateAt};
use super::matching::{Matcher, Matchers, StateKey};
use super::ops::sketches::check_region_pick;
use super::states::{Extent, States};
use super::walk::{with_limits, PicksView, SelectionView, TermView};
use super::{error, warning, Held, Holder};
use crate::validate::record_finding;
use cadmpeg_ir::queries::design::{DesignRecords, MemberKey, PositionKey};

#[derive(Clone, Copy)]
pub(super) struct Site<'a> {
    pub(super) holder: Holder<'a>,
    pub(super) anchor: &'a Anchor,
    pub(super) owner: Option<&'a ProductDefinitionId>,
}

impl<'a> Site<'a> {
    pub(super) fn of(index: &DesignIndex<'a>, record: &Held<'a>, anchor: &'a Anchor) -> Self {
        let owner = match record.holder {
            Holder::Definition(_) | Holder::Owned { .. } => record
                .holder
                .feature()
                .and_then(|feature| index.owner_definition(feature)),
            Holder::Record { scope, .. } => scope,
        };
        Self {
            holder: record.holder,
            anchor,
            owner,
        }
    }
}

pub(super) fn check<'a>(
    ctx: &DecodeContext<'_>,
    index: &DesignIndex<'a>,
    matchers: &Matchers<'a>,
    held: &[Held<'a>],
    document: NativeView<'_>,
    findings: &mut Vec<Finding>,
) -> Result<(), CodecError> {
    let moved = index.records.moved_occurrences();
    let mut names = NamedPicks::default();
    for record in held {
        for selection in &record.selections {
            let site = Site::of(index, record, selection.at);
            check_anchor(index, site, selection, findings);
            check_rules(selection, site, findings);
            check_selection_resolution(selection, site, findings);
            for pick in selection.picks() {
                check_pick(index, matchers, site, pick, moved, &mut names, findings);
                check_witness_body(ctx, document, site.holder.record(), pick, findings)?;
            }
        }
    }
    for publication in &index.records.ir.design.publications {
        let Some(target) = &publication.target else {
            continue;
        };
        let site = Site {
            holder: Holder::Record {
                record: publication.id.as_str(),
                scope: Some(&publication.scope),
            },
            anchor: &Anchor::Current,
            owner: Some(&publication.scope),
        };
        if matches!(&target.resolution, Some(PickResolution::Alias)) {
            super::error(
                findings,
                publication.id.as_str(),
                cadmpeg_ir::rule!(
                    "design.alias-pick-outside-selection",
                    "a pick marked Alias sits outside a selection's member list"
                ),
            );
        }
        for pick in with_limits(vec![target]) {
            check_pick(index, matchers, site, pick, moved, &mut names, findings);
            check_witness_body(ctx, document, publication.id.as_str(), pick, findings)?;
        }
    }
    names.check(matchers, findings);
    for evaluation in &index.records.ir.design.evaluations {
        for path in evaluation
            .content
            .iter()
            .flat_map(|content| content.delta.instance_bodies.keys())
        {
            let at = evaluation.id.as_str();
            check_unconfigured(path, at, "an instance-body path", findings);
            check_path(
                &index.records,
                Some(evaluation.scope.as_str()),
                path,
                moved,
                at,
                findings,
            );
        }
    }
    Ok(())
}

/// The anchors a holder admits (§5.8 Anchors).
fn check_anchor<'a>(
    index: &DesignIndex<'a>,
    site: Site<'a>,
    selection: &SelectionView<'a>,
    findings: &mut Vec<Finding>,
) {
    let at = site.holder.record();
    let feature = site.holder.feature();
    match selection.at {
        Anchor::Input => {
            let ordered =
                feature.is_some_and(|feature| index.in_ordered(MemberKey::Feature(feature)));
            if !ordered {
                super::error(findings, at, cadmpeg_ir::rule!("design.selection-anchored-input-not-definition-sketch", 
                        "a selection anchored Input is not in the definition, a sketch, or a parameter of a feature of an ordered container"
                    ),
                );
            }
        }
        Anchor::Pinned(position) => {
            if position_resolves(index, position) {
                check_resulting_position(&index.records, PositionKey::of(position), at, findings);
            } else {
                super::error(
                    findings,
                    at,
                    cadmpeg_ir::rule!(
                        "design.selection-pinned-position-does-not-resolve",
                        "a selection is pinned to a position that does not resolve"
                    ),
                );
            }
        }
        Anchor::Current | Anchor::Native(_) => {}
    }
    if let Some(feature) = feature {
        if let Some((
            container @ cadmpeg_ir::design::container::Container::Unordered { members, .. },
            _,
        )) = index.place(MemberKey::Feature(feature))
        {
            let admitted = match selection.at {
                Anchor::Input | Anchor::Current | Anchor::Native(_) => true,
                Anchor::Pinned(Position::After(Member::Feature(other))) => {
                    other.as_str() != feature && members.contains(&Member::Feature(other.clone()))
                }
                Anchor::Pinned(_) => false,
            };
            if !admitted {
                super::error(findings, at, cadmpeg_ir::rule!("design.selection-member-unordered-container-pinned-state", 
                        "a selection of a member of unordered container {} is pinned to a state other than another member's result",
                        container.id().as_str()
                    ),
                );
            }
        }
    }
    if let Anchor::Native(_) = selection.at {
        let scoped = selection.picks().into_iter().any(|pick| {
            resolving_definition(index, site.owner, pick)
                .is_some_and(|definition| index.records.scopes.contains_key(definition))
        });
        if scoped {
            super::error(findings, at, cadmpeg_ir::rule!("design.selection-anchored-native-picks-definition-scope", "a selection anchored Native picks in a definition that has a scope in this document"),
            );
        }
    }
}

fn position_resolves(index: &DesignIndex<'_>, position: &Position) -> bool {
    match position {
        Position::Start(container) => matches!(
            index.records.containers.get(container.as_str()),
            Some(
                cadmpeg_ir::design::container::Container::Ordered { .. }
                    | cadmpeg_ir::design::container::Container::Unstated { .. }
            )
        ),
        Position::After(Member::Feature(feature)) => {
            index.place(MemberKey::Feature(feature.as_str())).is_some()
                || (index
                    .records
                    .member_exists(MemberKey::Feature(feature.as_str()))
                    && index.records.members_unstated())
        }
        Position::After(Member::Container(container)) => matches!(
            index.records.containers.get(container.as_str()),
            Some(
                cadmpeg_ir::design::container::Container::Ordered { .. }
                    | cadmpeg_ir::design::container::Container::Unstated { .. }
            )
        ),
    }
}

pub(super) fn resolving_definition<'a>(
    index: &DesignIndex<'a>,
    owner: Option<&'a ProductDefinitionId>,
    pick: &'a Picked,
) -> Option<&'a str> {
    let last = |path: &'a OccurrencePath| -> Option<&'a str> {
        crate::validate::products::definitions::last_prototype(&index.records, path)
    };
    match &pick.context {
        None => owner.map(ProductDefinitionId::as_str),
        Some(PickContext::Occurrence(path)) => last(path),
        Some(PickContext::Definition(DefinitionRef { definition, .. })) => {
            Some(definition.as_str())
        }
        Some(PickContext::InContext {
            assembly, target, ..
        }) => match target {
            Some(target) if !target.0.is_empty() => last(target),
            _ => Some(assembly.definition.as_str()),
        },
    }
}

/// The rules on rule terms (§5.8 Rules, One spelling).
fn check_rules(selection: &SelectionView<'_>, site: Site<'_>, findings: &mut Vec<Finding>) {
    let PicksView::Rule {
        terms, excluded, ..
    } = &selection.picks
    else {
        return;
    };
    let at = site.holder.record();
    let mut record = |message: Ruled<'_>| super::error(findings, at, message);
    for term in terms.iter().chain(excluded) {
        let seeded = !term.seeds.is_empty();
        match term.rule {
            SelectionRule::All { .. } if seeded => {
                record(cadmpeg_ir::rule!(
                    "design.all-rule-term-seeds",
                    "an All rule term has seeds"
                ));
            }
            SelectionRule::Affected if seeded => {
                record(cadmpeg_ir::rule!(
                    "design.affected-rule-term-seeds",
                    "an Affected rule term has seeds"
                ));
            }
            SelectionRule::All { .. } | SelectionRule::Affected => {}
            _ if !seeded => record(cadmpeg_ir::rule!(
                "design.rule-term-other-all-affected-no",
                "a rule term other than All or Affected has no seeds"
            )),
            _ => {}
        }
        if matches!(term.rule, SelectionRule::Affected) {
            if term.propagation.is_some() {
                record(cadmpeg_ir::rule!(
                    "design.affected-rule-term-states-propagation",
                    "an Affected rule term states a propagation"
                ));
            }
            if !selection.participants {
                record(cadmpeg_ir::rule!(
                    "design.affected-rule-term-outside-assembly-context",
                    "an Affected rule term is outside an assembly context's participants"
                ));
            }
        }
        if let SelectionRule::Region { boundary } = term.rule {
            let curves = boundary
                .as_slice()
                .iter()
                .any(|pick| pick.target.picks_curve(true));
            let containing = term
                .seeds
                .iter()
                .any(|seed| matches!(seed.domain, Some(PickDomain::Containing(_))));
            if curves && !containing {
                record(cadmpeg_ir::rule!("design.region-term-boundary-picks-curves-no", "a Region term whose boundary picks curves has no seed with a Containing domain"),
                );
            }
        }
    }
    let explicit = |term: &&TermView<'_>| matches!(term.rule, SelectionRule::Explicit);
    if let [only] = terms.as_slice() {
        if explicit(&only) && only.propagation.is_none() && excluded.is_empty() {
            record(cadmpeg_ir::rule!("design.rule-selection-only-term-explicit-no", "a rule selection whose only term is Explicit, with no propagation and no exclusions, is Named"),
            );
        }
    }
    let explicit_terms: Vec<&TermView<'_>> = terms.iter().filter(explicit).collect();
    for (position, term) in explicit_terms.iter().enumerate() {
        if explicit_terms[..position]
            .iter()
            .any(|earlier| earlier.propagation == term.propagation)
        {
            record(cadmpeg_ir::rule!(
                "design.two-explicit-terms-one-selection-equal",
                "two Explicit terms of one selection have equal propagation"
            ));
        }
    }
}

fn check_witness_body(
    ctx: &DecodeContext<'_>,
    document: NativeView<'_>,
    at: &str,
    pick: &Picked,
    findings: &mut Vec<Finding>,
) -> Result<(), CodecError> {
    let Some(body) = pick
        .witness
        .as_ref()
        .and_then(|witness| witness.body.as_deref())
    else {
        return Ok(());
    };
    let file_keys = crate::validate::products::decode_set::file_keys(document.ir);
    let nested = crate::validate::topology::nested::check(
        ctx,
        document,
        body.clone(),
        Some(&file_keys),
        crate::validate::topology::nested::NestRules::All { caches: true },
    )?;
    for finding in nested {
        findings.push(crate::validate::nested_finding(
            finding,
            Check::Design,
            at,
            "witness body",
        ));
    }
    Ok(())
}

fn check_pick<'a>(
    index: &DesignIndex<'a>,
    matchers: &Matchers<'a>,
    site: Site<'a>,
    pick: &'a Picked,
    moved: &BTreeSet<&str>,
    names: &mut NamedPicks<'a, 'a>,
    findings: &mut Vec<Finding>,
) {
    let at = site.holder.record();
    if !target_exists(index, &pick.target) {
        super::error(
            findings,
            at,
            cadmpeg_ir::rule!(
                "design.pick-names-does-not-exist",
                "a pick names a {} that does not exist",
                target_kind(&pick.target)
            ),
        );
    } else if pick.context.is_none() {
        check_target_order(index, site, pick, findings);
    }
    if let PickTarget::Native { .. } = pick.target {
        if pick.native.is_none() && pick.witness.is_none() {
            super::error(
                findings,
                at,
                cadmpeg_ir::rule!(
                    "design.native-pick-carries-neither-native-name",
                    "a Native pick carries neither a native name nor a witness"
                ),
            );
        }
    }
    check_region_pick(&index.records, &pick.target, findings);
    check_datum_part(index, pick, at, findings);
    check_container_target(index, site, pick, findings);
    match &pick.resolution {
        Some(PickResolution::Alias) => {
            if pick.resolved.as_ref().is_none_or(Vec::is_empty) {
                super::error(
                    findings,
                    at,
                    cadmpeg_ir::rule!(
                        "design.alias-pick-without-resolved",
                        "a pick marked Alias does not state `resolved` entities"
                    ),
                );
            }
        }
        Some(PickResolution::Unresolved(unresolved)) => {
            if pick.resolved.is_some() {
                super::error(
                    findings,
                    at,
                    cadmpeg_ir::rule!(
                        "design.unresolved-pick-with-resolved",
                        "a pick marked Unresolved also states `resolved` entities"
                    ),
                );
            }
            if unresolved.candidates.as_ref().is_some_and(Vec::is_empty) {
                super::error(
                    findings,
                    at,
                    cadmpeg_ir::rule!(
                        "design.unresolved-pick-empty-candidates",
                        "an Unresolved pick states an empty `candidates` list"
                    ),
                );
            }
        }
        None => {}
    }
    match &pick.context {
        Some(PickContext::Occurrence(path)) => check_path(
            &index.records,
            site.owner.map(ProductDefinitionId::as_str),
            path,
            moved,
            at,
            findings,
        ),
        Some(PickContext::Definition(definition)) => {
            check_definition(index, definition, at, findings);
        }
        Some(PickContext::InContext {
            assembly,
            own,
            target,
        }) => {
            check_definition(index, assembly, at, findings);
            for path in own.iter().chain(target) {
                check_path(
                    &index.records,
                    Some(assembly.definition.as_str()),
                    path,
                    moved,
                    at,
                    findings,
                );
            }
        }
        None => {}
    }
    if let PickTarget::Component = pick.target {
        let named = match &pick.context {
            Some(PickContext::Occurrence(path)) => !path.0.is_empty(),
            Some(PickContext::InContext {
                target: Some(path), ..
            }) => !path.0.is_empty(),
            _ => false,
        };
        if !named {
            super::error(
                findings,
                at,
                cadmpeg_ir::rule!(
                    "design.component-pick-context-names-no-occurrence",
                    "a Component pick's context names no occurrence"
                ),
            );
        }
    }
    if pick.context.is_none() {
        check_anchored(index, matchers, site, pick, names, findings);
    }
}

/// A pick of a process record with no context, which resolves in its
/// setup's scope (§5.8, part 7).
pub(in crate::validate) struct ProcessPick<'a> {
    pub(in crate::validate) record: &'a str,
    pub(in crate::validate) scope: &'a ProductDefinitionId,
    pub(in crate::validate) anchor: &'a Anchor,
    pub(in crate::validate) pick: &'a Picked,
    pub(in crate::validate) workpieces:
        Vec<(&'a str, &'a cadmpeg_ir::design::selection::SetSelection)>,
}

pub(in crate::validate) fn selected_bodies<'a>(
    index: &DesignIndex<'a>,
    matchers: &Matchers<'a>,
    scope: &ProductDefinitionId,
    selection: &SetSelection,
) -> Option<BTreeSet<&'a str>> {
    use cadmpeg_ir::design::selection::Picks;
    if matches!(selection.at, Anchor::Input | Anchor::Native(_)) {
        return None;
    }
    let selected = match &selection.picks {
        Picks::Named(picks) => picks.as_slice(),
        Picks::Rule {
            resolved: Some(picks),
            ..
        } => picks.as_slice(),
        _ => return None,
    };
    let site = Site {
        holder: Holder::Record {
            record: "",
            scope: Some(scope),
        },
        anchor: &selection.at,
        owner: Some(scope),
    };
    let mut found = None;
    for state in anchored_states(index, matchers.states(), site) {
        let matcher = matchers.get(&state)?;
        let topology = matcher.topology()?;
        let candidate =
            selected
                .iter()
                .try_fold(BTreeSet::new(), |mut bodies: BTreeSet<&'a str>, pick| {
                    for id in matcher.picked(pick)? {
                        let (key, _) = topology.bodies.get_key_value(id)?;
                        bodies.insert(*key);
                    }
                    Some(bodies)
                })?;
        if found.as_ref().is_some_and(|bodies| *bodies != candidate) {
            return None;
        }
        found = Some(candidate);
    }
    found
}

fn of_workpiece(
    topology: &super::matching::StateTopology<'_>,
    bodies: &BTreeSet<&str>,
    id: &str,
) -> Option<bool> {
    if let Some(owners) = topology.entity_bodies(id) {
        return Some(owners.iter().any(|body| bodies.contains(body)));
    }
    if topology.bodies.contains_key(id)
        || topology.faces.contains_key(id)
        || topology.edges.contains_key(id)
        || topology.vertices.contains_key(id)
    {
        return None;
    }
    if topology.surfaces.contains_key(id) {
        return Some(topology.faces.values().any(|face| {
            face.surface.as_str() == id
                && topology
                    .face_body(face.id.as_str())
                    .is_some_and(|body| bodies.contains(body.id.as_str()))
        }));
    }
    if topology.curves.contains_key(id) {
        return Some(topology.edges.values().any(|edge| {
            edge.curve().is_some_and(|curve| curve.as_str() == id)
                && topology
                    .edge_bodies(edge.id.as_str())
                    .iter()
                    .any(|body| bodies.contains(body))
        }));
    }
    None
}

/// Each process pick resolves in its anchored state by the matching rule
/// of §5.7, as a design pick does: a `Current` pick in the current geometry
/// of its setup's scope (§5.8).
pub(in crate::validate) fn check_process_picks<'a>(
    index: &DesignIndex<'a>,
    matchers: &Matchers<'a>,
    picks: &[ProcessPick<'_>],
    findings: &mut Vec<Finding>,
) {
    let mut names = NamedPicks::default();
    for pick in picks {
        let site = Site {
            holder: Holder::Record {
                record: pick.record,
                scope: Some(pick.scope),
            },
            anchor: pick.anchor,
            owner: Some(pick.scope),
        };
        check_anchored(index, matchers, site, pick.pick, &mut names, findings);
        for &(scope, workpiece) in &pick.workpieces {
            if scope != pick.scope.as_str()
                || matches!(pick.anchor, Anchor::Input | Anchor::Native(_))
            {
                continue;
            }
            let Some(bodies) = selected_bodies(index, matchers, pick.scope, workpiece) else {
                continue;
            };
            for state in anchored_states(index, matchers.states(), site) {
                let Some(matcher) = matchers.get(&state) else {
                    continue;
                };
                let Some(topology) = matcher.topology() else {
                    continue;
                };
                if !bodies.iter().all(|id| topology.bodies.contains_key(id)) {
                    continue;
                }
                for id in matcher.picked(pick.pick).unwrap_or_default() {
                    if of_workpiece(&topology, &bodies, id) == Some(false) {
                        super::error(
                            findings,
                            pick.record,
                            cadmpeg_ir::rule!(
                                "design.process-pick-outside-workpiece",
                                "a process pick resolves to {id}, outside its selected workpiece"
                            ),
                        );
                    }
                }
            }
        }
    }
    names.check(matchers, findings);
}

/// The `Entity` picks to match, by the state that they resolve in.
#[derive(Default)]
struct NamedPicks<'p, 'a> {
    states: Vec<StatePicks<'p, 'a>>,
    at: BTreeMap<StateKey<'a>, usize>,
    count: usize,
}

struct StatePicks<'p, 'a> {
    state: Stored<'a>,
    picks: Vec<NamedPick<'p>>,
}

struct NamedPick<'p> {
    /// The record that holds the pick.
    record: &'p str,
    name: &'p TopoName,
    /// The count of findings that come before the pick's.
    after: usize,
    /// The count of picks that come before it.
    order: usize,
}

impl<'p, 'a> NamedPicks<'p, 'a> {
    fn add(&mut self, state: Stored<'a>, record: &'p str, name: &'p TopoName, after: usize) {
        let pick = NamedPick {
            record,
            name,
            after,
            order: self.count,
        };
        self.count += 1;
        let at = *self
            .at
            .entry(StateKey::of(&state))
            .or_insert(self.states.len());
        match self.states.get_mut(at) {
            Some(held) => held.picks.push(pick),
            None => self.states.push(StatePicks {
                state,
                picks: vec![pick],
            }),
        }
    }

    /// Matches all the picks of a state together, which builds its name index
    /// and its topology once, and records each finding at its pick.
    fn check(self, matchers: &Matchers<'a>, findings: &mut Vec<Finding>) {
        let states = matchers.shared_states();
        let mut lost: Vec<NamedPick<'p>> = Schedule::at_once(cadmpeg_core::parallelism())
            .when(self.states.len() > 1)
            .map_owned(self.states, |held| {
                let Some(matcher) = Matcher::alone(&states, &held.state) else {
                    return Vec::new();
                };
                let mut lost = held.picks;
                lost.retain(|pick| !matcher.matches_any(pick.name));
                lost
            })
            .into_iter()
            .flatten()
            .collect();
        if lost.is_empty() {
            return;
        }
        lost.sort_by_key(|pick| pick.order);
        let mut lost = lost.into_iter().peekable();
        for (at, finding) in std::mem::take(findings).into_iter().enumerate() {
            while let Some(pick) = lost.next_if(|pick| pick.after <= at) {
                pick.report(findings);
            }
            findings.push(finding);
        }
        for pick in lost {
            pick.report(findings);
        }
    }
}

impl NamedPick<'_> {
    fn report(&self, findings: &mut Vec<Finding>) {
        record_finding(
            findings,
            Check::Design,
            Severity::Warning,
            Some(self.record),
            cadmpeg_ir::rule!("design.entity-pick-name-matches-no-entity", "an Entity pick's name matches no entity of its anchored state, a lost operand (D51)"),
        );
    }
}

fn check_anchored<'p, 'a>(
    index: &DesignIndex<'a>,
    matchers: &Matchers<'a>,
    site: Site<'p>,
    pick: &'p Picked,
    names: &mut NamedPicks<'p, 'a>,
    findings: &mut Vec<Finding>,
) {
    let states = matchers.states();
    let at = site.holder.record();
    let stored = anchored_states(index, states, site);
    let candidates = match &pick.resolution {
        Some(PickResolution::Unresolved(unresolved)) => unresolved.candidates.as_deref(),
        _ => None,
    };
    let names_unstored = stored.is_empty()
        && (pick.resolved.is_some() || candidates.is_some())
        && SiteStates::new(index, states, site)
            .is_some_and(|held| held.names_unstored(site.anchor));
    if names_unstored && pick.resolved.is_some() {
        super::error(
            findings,
            at,
            cadmpeg_ir::rule!(
                "design.resolved-without-stored-state",
                "a pick states `resolved`, but the document stores no state at its anchor"
            ),
        );
    }
    if names_unstored && candidates.is_some() {
        super::error(
            findings,
            at,
            cadmpeg_ir::rule!(
                "design.candidates-without-stored-state",
                "a pick states `candidates`, but the document stores no state at its anchor"
            ),
        );
    }
    for state in stored {
        check_in_state(states, state, site, pick, names, findings);
    }
}

fn check_selection_resolution<'a>(
    selection: &SelectionView<'a>,
    site: Site<'a>,
    findings: &mut Vec<Finding>,
) {
    let at = site.holder.record();
    match &selection.picks {
        PicksView::Unread => {}
        PicksView::Named(picks) => {
            check_member_aliases(picks, selection.ordered, at, findings);
            for pick in *picks {
                check_no_nested_aliases(pick, at, findings);
            }
        }
        PicksView::Rule {
            terms,
            excluded,
            resolved,
        } => {
            for term in terms.iter().chain(excluded) {
                check_member_aliases(term.seeds, selection.ordered, at, findings);
                for pick in term.seeds {
                    check_no_nested_aliases(pick, at, findings);
                }
                for pick in super::walk::rule_picks(term.rule) {
                    if matches!(&pick.resolution, Some(PickResolution::Alias)) {
                        super::error(
                            findings,
                            at,
                            cadmpeg_ir::rule!(
                                "design.alias-pick-outside-selection",
                                "a pick marked Alias sits outside a selection's member list"
                            ),
                        );
                    }
                    check_no_nested_aliases(pick, at, findings);
                }
            }
            if let Some(resolved) = resolved {
                check_member_aliases(resolved, selection.ordered, at, findings);
                for pick in *resolved {
                    check_no_nested_aliases(pick, at, findings);
                }
            }
        }
    }
}

fn check_member_aliases(picks: &[Picked], ordered: bool, at: &str, findings: &mut Vec<Finding>) {
    for (index, pick) in picks.iter().enumerate() {
        if !matches!(&pick.resolution, Some(PickResolution::Alias)) {
            continue;
        }
        let Some(resolved) = pick.resolved.as_ref().filter(|ids| !ids.is_empty()) else {
            continue;
        };
        let has_canonical = picks.iter().enumerate().any(|(other_index, other)| {
            let valid_position = if ordered {
                other_index < index
            } else {
                other_index != index
            };
            valid_position
                && !matches!(&other.resolution, Some(PickResolution::Alias))
                && other.resolved.as_ref() == Some(resolved)
        });
        if !has_canonical {
            super::error(
                findings,
                at,
                cadmpeg_ir::rule!(
                    "design.alias-pick-without-target",
                    "a pick marked Alias has no matching canonical pick in its selection"
                ),
            );
        }
    }
}

fn check_no_nested_aliases(pick: &Picked, at: &str, findings: &mut Vec<Finding>) {
    let mut stack = Vec::new();
    if let Some(PickDomain::Limits { start, end }) = &pick.domain {
        stack.extend(start.as_deref());
        stack.extend(end.as_deref());
    }
    while let Some(nested) = stack.pop() {
        if matches!(&nested.resolution, Some(PickResolution::Alias)) {
            super::error(
                findings,
                at,
                cadmpeg_ir::rule!(
                    "design.alias-pick-outside-selection",
                    "a pick marked Alias sits outside a selection's member list"
                ),
            );
        }
        if let Some(PickDomain::Limits { start, end }) = &nested.domain {
            stack.extend(start.as_deref());
            stack.extend(end.as_deref());
        }
    }
}

/// The definition whose scope holds the states a pick of `site` resolves in:
/// the site's owner where that definition has a scope of its own, else the one
/// scope that spans it, which a component definition with no scope of its own
/// has (§5.1).
fn state_scope<'a>(index: &DesignIndex<'a>, site: Site<'_>) -> Option<&'a str> {
    index.records.state_scope(site.owner?.as_str())
}

pub(super) enum Stored<'a> {
    Extents(Vec<Arc<Extent<'a>>>),
    Evaluation(&'a str),
}

impl<'a> Stored<'a> {
    pub(super) fn configuration(&self, records: &DesignRecords<'a>) -> Option<&'a str> {
        let configuration = match self {
            Self::Extents(extents) => extents.first().and_then(|extent| {
                records
                    .scopes
                    .get(extent.scope)?
                    .active_configuration
                    .as_ref()
            }),
            Self::Evaluation(evaluation) => {
                records.evaluations.get(*evaluation)?.configuration.as_ref()
            }
        };
        configuration.map(ConfigurationId::as_str)
    }
}

struct SiteStates<'x, 'a> {
    index: &'x DesignIndex<'a>,
    states: &'x States<'a>,
    site: Site<'x>,
    scope: &'a str,
}

impl<'x, 'a> SiteStates<'x, 'a> {
    fn new(index: &'x DesignIndex<'a>, states: &'x States<'a>, site: Site<'x>) -> Option<Self> {
        Some(Self {
            index,
            states,
            site,
            scope: state_scope(index, site)?,
        })
    }
}

impl<'x, 'a: 'x> AnchoredStates<'x> for SiteStates<'x, 'a> {
    type Position = PositionKey<'x>;
    type Configuration = Option<&'a str>;
    type State = Stored<'a>;

    fn entering(&self) -> Option<PositionKey<'x>> {
        self.index.entering(self.site.holder.feature()?)
    }

    fn rollback_position(&self, position: PositionKey<'x>) -> Option<PositionKey<'x>> {
        match self.index.canonical_position(position) {
            Some(canonical) => self.index.rollback_position(canonical),
            None => Some(position),
        }
    }

    fn before_stateless(
        &self,
        position: &PositionKey<'x>,
        configuration: Option<&'a str>,
    ) -> Option<PositionKey<'x>> {
        let canonical = self.index.canonical_position(*position)?;
        self.index.before_stateless(canonical, configuration)
    }

    fn effective_position(
        &self,
        position: PositionKey<'x>,
        configuration: Option<&'a str>,
    ) -> Option<PositionKey<'x>> {
        match self.index.canonical_position(position) {
            Some(canonical) => self.index.effective_position(canonical, configuration),
            None => Some(position),
        }
    }

    fn configurations(&self) -> impl Iterator<Item = Option<&'a str>> {
        let stated = self
            .index
            .records
            .scope_configurations
            .get(self.scope)
            .map_or(&[][..], Vec::as_slice);
        let base = stated.is_empty().then_some(None);
        stated
            .iter()
            .map(|configuration| Some(configuration.id.as_str()))
            .chain(base)
    }

    fn is_active(&self, configuration: Option<&'a str>) -> bool {
        let active = self
            .index
            .records
            .scopes
            .get(self.scope)
            .and_then(|scope| scope.active_configuration.as_ref());
        active.map(ConfigurationId::as_str) == configuration
    }

    /// The unproduced bodies of a scope are current geometry (§5.5).
    fn has_current_geometry(&self) -> bool {
        self.index
            .records
            .scopes
            .get(self.scope)
            .is_none_or(|scope| !scope.current.is_empty() || !scope.unproduced.is_empty())
    }

    fn current_geometry(&self) -> Option<Stored<'a>> {
        let extents = self.states.extents_for_scope(self.scope);
        (!extents.is_empty()).then_some(Stored::Extents(extents))
    }

    fn current_at(&self, position: &PositionKey<'x>) -> Option<Stored<'a>> {
        let extent = self.states.extent(self.scope, *position)?;
        Some(Stored::Extents(vec![extent]))
    }

    fn current_states(&self) -> impl Iterator<Item = (PositionKey<'x>, Stored<'a>)> {
        self.states
            .extents_for_scope(self.scope)
            .into_iter()
            .map(|extent| {
                (
                    PositionKey::of(&extent.state.at),
                    Stored::Extents(vec![extent]),
                )
            })
    }

    fn evaluations(
        &self,
        position: &PositionKey<'x>,
        configuration: Option<&'a str>,
    ) -> impl Iterator<Item = Stored<'a>> {
        let records = &self.index.records;
        records
            .state_evaluations(self.scope, *position)
            .iter()
            .filter(move |id| {
                configuration.is_none()
                    || records.evaluations.get(**id).is_some_and(|record| {
                        record.configuration.as_ref().map(ConfigurationId::as_str) == configuration
                    })
            })
            .map(|id| Stored::Evaluation(id))
    }
}

/// The stored states a pick without a context resolves in (§5.8). None where
/// the anchor names no stored state, or is `Native`.
pub(super) fn anchored_states<'a>(
    index: &DesignIndex<'a>,
    states: &States<'a>,
    site: Site<'_>,
) -> Vec<Stored<'a>> {
    SiteStates::new(index, states, site).map_or_else(Vec::new, |held| held.anchored(site.anchor))
}

/// An `Entity` pick matches an entity of its stored anchored state by the
/// matching rule of §5.7, and its `resolved` entries are records of it. The
/// state `Current` names includes the scope's unproduced bodies (§5.5).
fn check_in_state<'p, 'a>(
    states: &States<'a>,
    state: Stored<'a>,
    site: Site<'p>,
    pick: &'p Picked,
    names: &mut NamedPicks<'p, 'a>,
    findings: &mut Vec<Finding>,
) {
    let at = site.holder.record();
    let unproduced = match site.anchor {
        Anchor::Current => site.owner.map(ProductDefinitionId::as_str),
        _ => None,
    };
    let holds = |entity: &EntityRef| match &state {
        Stored::Extents(extents) => {
            (states.geometry_holds(entity)
                && extents
                    .iter()
                    .any(|extent| extent.records.contains(entity.id())))
                || unproduced.is_some_and(|scope| states.unproduced_holds(scope, entity))
        }
        Stored::Evaluation(evaluation) => states.holds(evaluation, entity) == Some(true),
    };
    for entity in pick.resolved.iter().flatten() {
        if !holds(entity) {
            super::error(
                findings,
                at,
                cadmpeg_ir::rule!(
                    "design.pick-resolved-entity-not-record-anchored",
                    "a pick's resolved entity {} is not a record of its anchored state",
                    entity.id()
                ),
            );
        }
    }
    if let Some(PickResolution::Unresolved(unresolved)) = &pick.resolution {
        for entity in unresolved.candidates.iter().flatten() {
            if !holds(entity) {
                super::error(
                    findings,
                    at,
                    cadmpeg_ir::rule!(
                        "design.pick-candidate-entity-not-record-anchored",
                        "a pick's candidate entity {} is not a record of its anchored state",
                        entity.id()
                    ),
                );
            }
        }
    }
    if let PickTarget::Entity(name) = &pick.target {
        names.add(state, at, name, findings.len());
    }
}

fn target_kind(target: &PickTarget) -> &'static str {
    match target {
        PickTarget::Entity(_) => "entity",
        PickTarget::Native { .. } => "native owner",
        PickTarget::Sketch(_) => "sketch",
        PickTarget::SketchEntity(_) => "sketch entity",
        PickTarget::SpatialSketchEntity(_) => "spatial sketch entity",
        PickTarget::SketchRegion { .. } | PickTarget::SketchLoopRegion { .. } => "region's sketch",
        PickTarget::SketchFrame { .. } => "frame's sketch",
        PickTarget::Datum { .. } => "datum feature",
        PickTarget::Principal { .. } => "principal container",
        PickTarget::Feature(_) => "feature",
        PickTarget::FeatureResult(_) => "result's feature",
        PickTarget::ContainerResult(_) => "result's container",
        PickTarget::TemplateInput { .. } => "template instance",
        PickTarget::Component => "component",
        PickTarget::Publication(_) => "publication",
    }
}

fn target_exists(index: &DesignIndex<'_>, target: &PickTarget) -> bool {
    use cadmpeg_ir::design::selection::NativeOwner;
    match target {
        PickTarget::Sketch(sketch)
        | PickTarget::SketchRegion { sketch, .. }
        | PickTarget::SketchLoopRegion { sketch, .. }
        | PickTarget::SketchFrame { sketch, .. } => {
            index.records.sketches.contains_key(sketch.as_str())
        }
        PickTarget::SketchEntity(entity) => index.sketch_entities.contains_key(entity.as_str()),
        PickTarget::SpatialSketchEntity(entity) => {
            index.spatial_sketch_entities.contains_key(entity.as_str())
        }
        PickTarget::Datum { feature, .. }
        | PickTarget::Feature(feature)
        | PickTarget::FeatureResult(feature)
        | PickTarget::TemplateInput {
            instance: feature, ..
        } => index.records.features.contains_key(feature.as_str()),
        PickTarget::Publication(publication) => index.publications.contains(publication.as_str()),
        PickTarget::Native { within } => match within {
            None => true,
            Some(NativeOwner::Sketch(sketch)) => {
                index.records.sketches.contains_key(sketch.as_str())
            }
            Some(NativeOwner::SpatialSketch(sketch)) => {
                index.records.spatial_sketches.contains_key(sketch.as_str())
            }
            Some(NativeOwner::Feature(feature)) => {
                index.records.features.contains_key(feature.as_str())
            }
            Some(NativeOwner::Container(container)) => {
                index.records.containers.contains_key(container.as_str())
            }
        },
        PickTarget::ContainerResult(container) => {
            index.records.containers.contains_key(container.as_str())
        }
        PickTarget::Principal { container, .. } => container
            .as_ref()
            .is_none_or(|container| index.records.containers.contains_key(container.as_str())),
        PickTarget::Entity(_) | PickTarget::Component => true,
    }
}

/// A dependency cycle of features is one Warning (§5.2).
pub(super) fn check_dependency_cycles(index: &DesignIndex<'_>, findings: &mut Vec<Finding>) {
    for cycle in index.dependency_cycles() {
        warning(
            findings,
            cycle[0],
            cadmpeg_ir::rule!(
                "design.features-depend-each-other-cycle",
                "the features {} depend on each other in a cycle",
                cycle.join(", ")
            ),
        );
    }
}

/// A target's feature depend-orders at or before the anchor (§5.3), unless
/// the pick is a back-edge of a dependency cycle, which has its own Warning.
fn check_target_order<'a>(
    index: &DesignIndex<'a>,
    site: Site<'a>,
    pick: &'a Picked,
    findings: &mut Vec<Finding>,
) {
    let Some(target) = index.target_feature(&pick.target) else {
        return;
    };
    let holder = site.holder.feature();
    let features = match site.anchor {
        Anchor::Input => match holder {
            Some(feature) => index.state_features(StateAt::Entering(feature)),
            None => None,
        },
        Anchor::Pinned(position) => index.state_features(StateAt::Position(position)),
        Anchor::Current => site
            .owner
            .and_then(|owner| index.current_features(owner.as_str())),
        Anchor::Native(_) => None,
    };
    let Some(features) = features else {
        return;
    };
    if features.contains(target) || index.names_own_sketch(site.holder, &pick.target) {
        return;
    }
    let at = site.holder.record();
    if holder.is_some_and(|holder| {
        index.depends_on(target, holder) || attached(index, site, holder, target)
    }) {
        return;
    }
    error(
        findings,
        at,
        cadmpeg_ir::rule!(
            "design.pick-names-feature-does-not-depend",
            "a pick names feature {target}, which does not depend-order before its anchor"
        ),
    );
}

/// Whether `target` is a joint, or a stateless feature (§5.4) in every
/// configuration of its scope, that `holder`, a member of an unordered
/// container, picks from a selection anchored `Current`: the attachment depend-orders
/// `target` before the member's `Current` selections (§5.3). The pick itself
/// makes `holder` depend on `target`.
fn attached(index: &DesignIndex<'_>, site: Site<'_>, holder: &str, target: &str) -> bool {
    use cadmpeg_ir::design::container::Container;
    matches!(site.anchor, Anchor::Current)
        && matches!(
            index.place(MemberKey::Feature(holder)),
            Some((Container::Unordered { .. }, _))
        )
        && (matches!(index.operation(target), Some(FeatureOperation::Joint(_)))
            || stateless_everywhere(index, target))
}

/// Whether `feature` is stateless (§5.4) in every configuration of its
/// scope.
fn stateless_everywhere(index: &DesignIndex<'_>, feature: &str) -> bool {
    let records = &index.records;
    let Some(record) = records.features.get(feature) else {
        return false;
    };
    match records
        .scope_of(MemberKey::Feature(feature))
        .and_then(|scope| records.scope_configurations.get(scope))
    {
        Some(configurations) => configurations.iter().all(|configuration| {
            super::evaluations::is_stateless(records, record, Some(configuration.id.as_str()))
                == Some(true)
        }),
        None => super::evaluations::is_stateless(records, record, None) == Some(true),
    }
}

fn check_datum_part(index: &DesignIndex<'_>, pick: &Picked, at: &str, findings: &mut Vec<Finding>) {
    let PickTarget::Datum {
        feature,
        part: Some(part),
    } = &pick.target
    else {
        return;
    };
    let admitted = match index.operation(feature.as_str()) {
        None | Some(FeatureOperation::Unresolved { .. } | FeatureOperation::Native { .. }) => true,
        Some(FeatureOperation::Datum(datum)) => match (part, &datum.element) {
            (DatumPart::Principal(_), DatumElement::Frame(_)) => true,
            (DatumPart::Point(point), DatumElement::Points(points)) => {
                usize::try_from(*point).is_ok_and(|point| point < points.len())
            }
            _ => false,
        },
        Some(_) => false,
    };
    if !admitted {
        super::error(
            findings,
            at,
            cadmpeg_ir::rule!(
                "design.pick-names-part-datum-feature-does",
                "a pick names a part that datum feature {} does not have",
                feature.as_str()
            ),
        );
    }
}

/// `Principal.container` and `ContainerResult` name an ordered container of
/// the scope that spans the definition the pick resolves in (§5.1, §5.2).
fn check_container_target<'a>(
    index: &DesignIndex<'a>,
    site: Site<'a>,
    pick: &'a Picked,
    findings: &mut Vec<Finding>,
) {
    let (PickTarget::Principal {
        container: Some(container),
        ..
    }
    | PickTarget::ContainerResult(container)) = &pick.target
    else {
        return;
    };
    let Some(record) = index.records.containers.get(container.as_str()) else {
        return;
    };
    let ordered = !matches!(
        record,
        cadmpeg_ir::design::container::Container::Unordered { .. }
    );
    let definition = resolving_definition(index, site.owner, pick);
    let scope = index.scope_of(MemberKey::Container(container.as_str()));
    let elsewhere = matches!((definition, scope), (Some(definition), Some(scope))
        if definition != scope.as_str()
            && !index.records.may_span(scope.as_str(), definition));
    if !ordered || elsewhere {
        super::error(findings, site.holder.record(), cadmpeg_ir::rule!("design.principal-pick-names-container-not-ordered", "a pick names container {}, which is not an ordered container of the scope that spans its definition", container.as_str()),
        );
    }
}

fn check_definition(
    index: &DesignIndex<'_>,
    definition: &DefinitionRef,
    at: &str,
    findings: &mut Vec<Finding>,
) {
    if let Some(configuration) = &definition.configuration {
        check_configuration_ref(
            &index.records,
            configuration,
            Some(definition.definition.as_str()),
            at,
            findings,
        );
    }
    if !index
        .records
        .definitions
        .contains_key(definition.definition.as_str())
    {
        super::error(
            findings,
            at,
            cadmpeg_ir::rule!(
                "design.pick-context-names-definition-does-not",
                "a pick context names definition {}, which does not exist",
                definition.definition.as_str()
            ),
        );
    }
}

/// A path that states no step configuration: a nested override's, an
/// instance-body entry's, a representation member's, or an instance
/// target's (§5.8).
pub(in crate::validate) fn check_unconfigured(
    path: &OccurrencePath,
    at: &str,
    what: &str,
    findings: &mut Vec<Finding>,
) {
    if path.0.iter().any(|step| step.configuration.is_some()) {
        super::error(
            findings,
            at,
            cadmpeg_ir::rule!(
                "design.path-states-step-configuration",
                "{what} states a step configuration"
            ),
        );
    }
}

pub(in crate::validate) fn check_path(
    records: &DesignRecords<'_>,
    root: Option<&str>,
    path: &OccurrencePath,
    moved: &BTreeSet<&str>,
    at: &str,
    findings: &mut Vec<Finding>,
) {
    let mut native = false;
    let mut previous = root;
    for step in &path.0 {
        let occurrence = match &step.occurrence {
            StepRef::Native(_) => {
                native = true;
                previous = None;
                continue;
            }
            StepRef::Occurrence(_) if native => {
                super::error(
                    findings,
                    at,
                    cadmpeg_ir::rule!(
                        "design.occurrence-path-names-occurrence-after-native",
                        "an occurrence path names an occurrence after a Native step"
                    ),
                );
                return;
            }
            StepRef::Occurrence(occurrence) => occurrence,
        };
        let Some(placed) = records.occurrences.get(occurrence.as_str()) else {
            super::error(
                findings,
                at,
                cadmpeg_ir::rule!(
                    "design.occurrence-path-names-occurrence-does-not",
                    "an occurrence path names occurrence {}, which does not exist",
                    occurrence.as_str()
                ),
            );
            return;
        };
        if let (Some(expected), false) = (previous, moved.contains(occurrence.as_str())) {
            let placed_in = records.occurrence_owner(occurrence.as_str());
            if placed_in.is_some_and(|placed_in| placed_in != expected) {
                super::error(
                    findings,
                    at,
                    cadmpeg_ir::rule!("design.occurrence-path-step-not-occurrence-previous", 
                    "occurrence path step {} is not an occurrence of the previous step's prototype",
                    occurrence.as_str()
                ),
                );
                return;
            }
        }
        if let Some(configuration) = &step.configuration {
            check_configuration_ref(
                records,
                configuration,
                Some(placed.prototype.as_str()),
                at,
                findings,
            );
        }
        previous = Some(placed.prototype.as_str());
    }
}

pub(super) fn check_template_inputs(
    index: &DesignRecords<'_>,
    held: &[Held<'_>],
    findings: &mut Vec<Finding>,
) {
    for record in held {
        let Some(picking) = record.holder.feature() else {
            continue;
        };
        for selection in &record.selections {
            for pick in selection.picks() {
                let PickTarget::TemplateInput { instance, input } = &pick.target else {
                    continue;
                };
                let valid = match index
                    .features
                    .get(instance.as_str())
                    .map(|feature| &feature.definition.operation)
                {
                    Some(FeatureOperation::TemplateInstance(template)) => {
                        template
                            .members
                            .iter()
                            .any(|member| member.as_str() == picking)
                            && usize::try_from(*input)
                                .is_ok_and(|input| input < template.inputs.len())
                    }
                    _ => false,
                };
                if !valid {
                    record_finding(
                        findings,
                        Check::Design,
                        Severity::Error,
                        Some(record.holder.record()),
                        cadmpeg_ir::rule!(
                            "design.templateinput-picks-input-no-input-instance",
                            "TemplateInput picks input {input} of {}, which is no input of an instance that lists this feature",
                            instance.as_str()
                        ),
                    );
                }
            }
        }
    }
}
