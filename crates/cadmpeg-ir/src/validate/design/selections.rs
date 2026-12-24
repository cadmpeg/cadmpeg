// SPDX-License-Identifier: Apache-2.0
//! The rules on selections (§5.8, part 10 "Selections").
//!
//! A pick's target is checked in the definition it resolves in; a pick with
//! a context resolves in another definition, whose order the owner's
//! anchor does not reach, so its order is not checked here. A pick whose
//! target definition has no scope in this document is not checked.

use crate::report::check::Ruled;
use std::collections::BTreeSet;
use std::sync::Arc;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;

use crate::design::feature::FeatureOperation;
use crate::design::ids::ConfigurationId;
use crate::design::names::NameKind;
use crate::design::ops::datum::DatumElement;
use crate::design::refs::{EntityRef, Member, Position};
use crate::design::selection::{
    Anchor, DatumPart, DefinitionRef, OccurrencePath, PickContext, PickDomain, PickResolution,
    PickTarget, Picked, SelectionRule, SetSelection, StepRef,
};
use crate::ids::ProductDefinitionId;
use crate::native::view::NativeView;
use crate::report::check::{Check, Finding};
use crate::report::Severity;

use super::configurations::check_configuration_ref;
use super::evaluations::check_resulting_position;
use super::index::{DesignIndex, StateAt};
use super::matching::Matchers;
use super::names::derived_kinds;
use super::ops::sketches::check_region_pick;
use super::records::{DesignRecords, MemberKey, PositionKey};
use super::states::{Extent, States};
use super::walk::{with_limits, PicksView, SelectionView, TermView};
use super::{error, record_finding, warning, Held, Holder};

/// Where a pick sits: its holder, its selection's anchor, and the definition
/// it resolves in without a context.
#[derive(Clone, Copy)]
pub(super) struct Site<'a> {
    pub(super) holder: Holder<'a>,
    pub(super) anchor: &'a Anchor,
    pub(super) owner: Option<&'a ProductDefinitionId>,
}

impl<'a> Site<'a> {
    /// The site of a selection that `record` holds, anchored at `anchor`.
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

/// Checks every selection of the design, and every publication's target.
pub(super) fn check<'a>(
    ctx: &DecodeContext<'_>,
    index: &DesignIndex<'a>,
    matchers: &Matchers<'a>,
    held: &[Held<'a>],
    document: NativeView<'_>,
    findings: &mut Vec<Finding>,
) -> Result<(), CodecError> {
    let moved = index.records.moved_occurrences();
    for record in held {
        for selection in &record.selections {
            let site = Site::of(index, record, selection.at);
            check_anchor(index, site, selection, findings);
            check_rules(selection, site, findings);
            check_selection_resolution(selection, site, findings);
            for pick in selection.picks() {
                check_pick(index, matchers, site, pick, moved, findings);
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
                crate::rule!(
                    "design.alias-pick-outside-selection",
                    "a pick marked Alias sits outside a selection's member list"
                ),
            );
        }
        for pick in with_limits(vec![target]) {
            check_pick(index, matchers, site, pick, moved, findings);
            check_witness_body(ctx, document, publication.id.as_str(), pick, findings)?;
        }
    }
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
                super::error(findings, at, crate::rule!("design.selection-anchored-input-not-definition-sketch", 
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
                    crate::rule!(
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
            container @ crate::design::container::Container::Unordered { members, .. },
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
                super::error(findings, at, crate::rule!("design.selection-member-unordered-container-pinned-state", 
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
            super::error(findings, at, crate::rule!("design.selection-anchored-native-picks-definition-scope", "a selection anchored Native picks in a definition that has a scope in this document"),
            );
        }
    }
}

/// Whether a position names existing members, and `Start` and
/// `After(Container(c))` a container that is ordered or does not state
/// whether it is.
fn position_resolves(index: &DesignIndex<'_>, position: &Position) -> bool {
    match position {
        Position::Start(container) => matches!(
            index.records.containers.get(container.as_str()),
            Some(
                crate::design::container::Container::Ordered { .. }
                    | crate::design::container::Container::Unstated { .. }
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
                crate::design::container::Container::Ordered { .. }
                    | crate::design::container::Container::Unstated { .. }
            )
        ),
    }
}

/// The definition a pick resolves in: its context's, else the owner's.
/// `None` where a path runs through an occurrence the document does not
/// hold.
pub(super) fn resolving_definition<'a>(
    index: &DesignIndex<'a>,
    owner: Option<&'a ProductDefinitionId>,
    pick: &'a Picked,
) -> Option<&'a str> {
    let last = |path: &'a OccurrencePath| -> Option<&'a str> {
        match &path.0.last()?.occurrence {
            StepRef::Occurrence(occurrence) => index.records.prototype(occurrence.as_str()),
            StepRef::Native(_) => None,
        }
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
                record(crate::rule!(
                    "design.all-rule-term-seeds",
                    "an All rule term has seeds"
                ));
            }
            SelectionRule::Affected if seeded => {
                record(crate::rule!(
                    "design.affected-rule-term-seeds",
                    "an Affected rule term has seeds"
                ));
            }
            SelectionRule::All { .. } | SelectionRule::Affected => {}
            _ if !seeded => record(crate::rule!(
                "design.rule-term-other-all-affected-no",
                "a rule term other than All or Affected has no seeds"
            )),
            _ => {}
        }
        if matches!(term.rule, SelectionRule::Affected) {
            if term.propagation.is_some() {
                record(crate::rule!(
                    "design.affected-rule-term-states-propagation",
                    "an Affected rule term states a propagation"
                ));
            }
            if !selection.participants {
                record(crate::rule!(
                    "design.affected-rule-term-outside-assembly-context",
                    "an Affected rule term is outside an assembly context's participants"
                ));
            }
        }
        if let SelectionRule::Region { boundary } = term.rule {
            let curves = boundary.as_slice().iter().any(picks_curve);
            let containing = term
                .seeds
                .iter()
                .any(|seed| matches!(seed.domain, Some(PickDomain::Containing(_))));
            if curves && !containing {
                record(crate::rule!("design.region-term-boundary-picks-curves-no", "a Region term whose boundary picks curves has no seed with a Containing domain"),
                );
            }
        }
    }
    let explicit = |term: &&TermView<'_>| matches!(term.rule, SelectionRule::Explicit);
    if let [only] = terms.as_slice() {
        if explicit(&only) && only.propagation.is_none() && excluded.is_empty() {
            record(crate::rule!("design.rule-selection-only-term-explicit-no", "a rule selection whose only term is Explicit, with no propagation and no exclusions, is Named"),
            );
        }
    }
    let explicit_terms: Vec<&TermView<'_>> = terms.iter().filter(explicit).collect();
    for (position, term) in explicit_terms.iter().enumerate() {
        if explicit_terms[..position]
            .iter()
            .any(|earlier| earlier.propagation == term.propagation)
        {
            record(crate::rule!(
                "design.two-explicit-terms-one-selection-equal",
                "two Explicit terms of one selection have equal propagation"
            ));
        }
    }
}

/// Whether a boundary pick picks a curve rather than a face.
fn picks_curve(pick: &Picked) -> bool {
    match &pick.target {
        PickTarget::SketchEntity(_) | PickTarget::SpatialSketchEntity(_) => true,
        PickTarget::Entity(name) => {
            let kinds = derived_kinds(name);
            kinds.contains(&NameKind::Curve) || kinds.contains(&NameKind::Edge)
        }
        _ => false,
    }
}

/// A pick's witness body is closed over its own references, and the rules of
/// one topology hold on it (part 10, Coincidence).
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

/// The rules on one pick: its target, its context, and its caches.
fn check_pick<'a>(
    index: &DesignIndex<'a>,
    matchers: &Matchers<'a>,
    site: Site<'a>,
    pick: &'a Picked,
    moved: &BTreeSet<&str>,
    findings: &mut Vec<Finding>,
) {
    let at = site.holder.record();
    if !target_exists(index, &pick.target) {
        super::error(
            findings,
            at,
            crate::rule!(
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
                crate::rule!(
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
                    crate::rule!(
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
                    crate::rule!(
                        "design.unresolved-pick-with-resolved",
                        "a pick marked Unresolved also states `resolved` entities"
                    ),
                );
            }
            if unresolved.candidates.as_ref().is_some_and(Vec::is_empty) {
                super::error(
                    findings,
                    at,
                    crate::rule!(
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
                crate::rule!(
                    "design.component-pick-context-names-no-occurrence",
                    "a Component pick's context names no occurrence"
                ),
            );
        }
    }
    if pick.context.is_none() {
        check_anchored(index, matchers, site, pick, findings);
    }
}

/// A pick of a process record with no context, which resolves in its
/// setup's scope (§5.8, part 7).
pub(in crate::validate) struct ProcessPick<'a> {
    pub(in crate::validate) record: &'a str,
    pub(in crate::validate) scope: &'a ProductDefinitionId,
    pub(in crate::validate) anchor: &'a Anchor,
    pub(in crate::validate) pick: &'a Picked,
    pub(in crate::validate) workpieces: Vec<(&'a str, &'a crate::design::selection::SetSelection)>,
}

/// The bodies `selection` names in `scope`, where every anchored state
/// resolves it to one set of bodies. `None` where the selection is unread,
/// anchored `input` or `native`, names anything other than bodies, or the
/// states disagree: the caller then checks nothing about it.
pub(in crate::validate) fn selected_bodies<'a>(
    index: &DesignIndex<'a>,
    matchers: &Matchers<'a>,
    scope: &ProductDefinitionId,
    selection: &SetSelection,
) -> Option<BTreeSet<&'a str>> {
    use crate::design::selection::Picks;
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
                    if pick.context.is_some() {
                        return None;
                    }
                    let ids: Vec<&str> = match &pick.resolved {
                        Some(resolved) => resolved.iter().map(EntityRef::id).collect(),
                        None => match &pick.target {
                            PickTarget::Entity(name) => {
                                let matches = matcher.matched(name);
                                if matches.is_empty() {
                                    return None;
                                }
                                matches.into_iter().collect()
                            }
                            _ => return None,
                        },
                    };
                    for id in ids {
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

/// Whether `id` is a body in `bodies`, or a face, edge, vertex, surface, or
/// curve of one. `None` where the state does not hold `id` as one of those.
fn of_workpiece(
    topology: &super::matching::StateTopology<'_>,
    bodies: &BTreeSet<&str>,
    id: &str,
) -> Option<bool> {
    if topology.bodies.contains_key(id) {
        return Some(bodies.contains(id));
    }
    if topology.faces.contains_key(id) {
        return topology
            .face_body(id)
            .map(|body| bodies.contains(body.id.as_str()));
    }
    if topology.edges.contains_key(id) {
        let owners = topology.edge_bodies(id);
        return (!owners.is_empty()).then(|| owners.iter().any(|body| bodies.contains(body)));
    }
    if topology.vertices.contains_key(id) {
        let owners = topology.vertex_bodies(id);
        return (!owners.is_empty()).then(|| owners.iter().any(|body| bodies.contains(body)));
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
    for pick in picks {
        let site = Site {
            holder: Holder::Record {
                record: pick.record,
                scope: Some(pick.scope),
            },
            anchor: pick.anchor,
            owner: Some(pick.scope),
        };
        check_anchored(index, matchers, site, pick.pick, findings);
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
                let candidates: Vec<&str> = match &pick.pick.resolved {
                    Some(resolved) => resolved.iter().map(EntityRef::id).collect(),
                    None => match &pick.pick.target {
                        PickTarget::Entity(name) => matcher.matched(name).into_iter().collect(),
                        _ => Vec::new(),
                    },
                };
                for id in candidates {
                    if of_workpiece(topology, &bodies, id) == Some(false) {
                        super::error(
                            findings,
                            pick.record,
                            crate::rule!(
                                "design.process-pick-outside-workpiece",
                                "a process pick resolves to {id}, outside its selected workpiece"
                            ),
                        );
                    }
                }
            }
        }
    }
}

/// A pick with no context resolves in each stored state its anchor names.
fn check_anchored<'a>(
    index: &DesignIndex<'a>,
    matchers: &Matchers<'a>,
    site: Site<'_>,
    pick: &Picked,
    findings: &mut Vec<Finding>,
) {
    let states = matchers.states();
    let at = site.holder.record();
    let stored = anchored_states(index, states, site);
    let candidates = match &pick.resolution {
        Some(PickResolution::Unresolved(unresolved)) => unresolved.candidates.as_deref(),
        _ => None,
    };
    if stored.is_empty() && pick.resolved.is_some() && names_unstored_state(index, site) {
        super::error(
            findings,
            at,
            crate::rule!(
                "design.resolved-without-stored-state",
                "a pick states `resolved`, but the document stores no state at its anchor"
            ),
        );
    }
    if stored.is_empty() && candidates.is_some() && names_unstored_state(index, site) {
        super::error(
            findings,
            at,
            crate::rule!(
                "design.candidates-without-stored-state",
                "a pick states `candidates`, but the document stores no state at its anchor"
            ),
        );
    }
    for state in stored {
        check_in_state(states, matchers, &state, site, pick, findings);
    }
}

/// Every `Alias` pick sits directly in a selection member list with another
/// non-alias pick that resolves to the same entities (earlier in an ordered
/// selection). Non-member picks never carry `Alias`.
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
                            crate::rule!(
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
                crate::rule!(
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
                crate::rule!(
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

/// Whether the anchor of a pick with no context names a state of its scope
/// that the document does not store (§5.8): a position with no current
/// state there and no evaluation with content of it, or `Current` in a scope
/// with no current state and no unproduced body. `false` where the anchor
/// is `Native` or names no position the document states.
fn names_unstored_state(index: &DesignIndex<'_>, site: Site<'_>) -> bool {
    let Some(scope) = state_scope(index, site) else {
        return false;
    };
    let position = match site.anchor {
        Anchor::Native(_) => return false,
        Anchor::Current => {
            return index
                .records
                .scopes
                .get(scope)
                .is_some_and(|scope| scope.current.is_empty() && scope.unproduced.is_empty());
        }
        Anchor::Pinned(position) => Some(PositionKey::of(position)),
        Anchor::Input => site
            .holder
            .feature()
            .and_then(|feature| index.entering(feature)),
    };
    position.is_some_and(|position| index.rollback_position(position).is_some())
}

/// A stored state a pick resolves in.
pub(super) enum Stored<'a> {
    /// The extents of current states.
    Extents(Vec<Arc<Extent<'a>>>),
    /// A stored evaluation, by id.
    Evaluation(&'a str),
}

impl<'a> Stored<'a> {
    /// The configuration the state is resolved in: the scope's active
    /// configuration for current states, the evaluation's own for a stored
    /// evaluation.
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

/// The stored states a pick without a context resolves in (§5.8): the
/// current geometry of its scope for `Current`; for a position, the current
/// state there, else each stored evaluation of it, the end of an ordered
/// container being the position at its rollback and the state after a
/// stateless feature being the state before it (§5.4). None where the anchor
/// names no stored state, or is `Native`.
pub(super) fn anchored_states<'a>(
    index: &DesignIndex<'a>,
    states: &States<'a>,
    site: Site<'_>,
) -> Vec<Stored<'a>> {
    let Some(scope) = state_scope(index, site) else {
        return Vec::new();
    };
    let position = match site.anchor {
        Anchor::Current => {
            let extents = states.extents_for_scope(scope);
            return if extents.is_empty() {
                Vec::new()
            } else {
                vec![Stored::Extents(extents)]
            };
        }
        Anchor::Native(_) => return Vec::new(),
        Anchor::Pinned(position) => PositionKey::of(position),
        Anchor::Input => match site
            .holder
            .feature()
            .and_then(|feature| index.entering(feature))
        {
            Some(position) => position,
            None => return Vec::new(),
        },
    };
    let Some(position) = index.rollback_position(position) else {
        return Vec::new();
    };
    if let Some(extent) = states.extent(scope, position) {
        return vec![Stored::Extents(vec![extent])];
    }
    let records = &index.records;
    let active = records
        .scopes
        .get(scope)
        .and_then(|scope| scope.active_configuration.as_ref())
        .map(ConfigurationId::as_str);
    let configurations: Vec<Option<&str>> = match records.scope_configurations.get(scope) {
        Some(configurations) if !configurations.is_empty() => configurations
            .iter()
            .map(|configuration| Some(configuration.id.as_str()))
            .collect(),
        _ => vec![None],
    };
    let mut stored = Vec::new();
    let mut seen_extent = false;
    let mut seen_evaluations = BTreeSet::new();
    for configuration in configurations {
        let Some(effective) = effective_position(index, position, configuration) else {
            continue;
        };
        if configuration == active {
            if let Some(extent) = states.extent(scope, effective).or_else(|| {
                states.extents_for_scope(scope).into_iter().find(|extent| {
                    effective_position(index, PositionKey::of(&extent.state.at), configuration)
                        == Some(effective)
                })
            }) {
                if !seen_extent {
                    seen_extent = true;
                    stored.push(Stored::Extents(vec![extent]));
                }
                continue;
            }
        }
        for &evaluation in records.state_evaluations(scope, effective) {
            let matches = configuration.is_none()
                || records.evaluations.get(evaluation).is_some_and(|record| {
                    record.configuration.as_ref().map(ConfigurationId::as_str) == configuration
                });
            if matches && seen_evaluations.insert(evaluation) {
                stored.push(Stored::Evaluation(evaluation));
            }
        }
    }
    stored
}

/// The position whose state `position` holds in `configuration` (§5.3, §5.4):
/// stepping past stateless features in ordered containers to the state before
/// them, and through ordered-container rollbacks.
fn effective_position<'a, 'p>(
    index: &DesignIndex<'a>,
    mut position: PositionKey<'p>,
    configuration: Option<&str>,
) -> Option<PositionKey<'p>>
where
    'a: 'p,
{
    let records = &index.records;
    for _ in 0..=records.features.len() {
        position = index.rollback_position(position)?;
        let PositionKey::After(MemberKey::Feature(feature)) = position else {
            return Some(position);
        };
        let Some(record) = records.features.get(feature) else {
            return Some(position);
        };
        if super::evaluations::is_stateless(records, record, configuration) != Some(true) {
            return Some(position);
        }
        let Some(entering) = index.entering(feature) else {
            return Some(position);
        };
        position = entering;
    }
    Some(position)
}

/// An `Entity` pick matches an entity of its stored anchored state by the
/// matching rule of §5.7, and its `resolved` entries are records of it. The
/// state `Current` names includes the scope's unproduced bodies (§5.5).
fn check_in_state<'a>(
    states: &States<'a>,
    matchers: &Matchers<'a>,
    state: &Stored<'a>,
    site: Site<'_>,
    pick: &Picked,
    findings: &mut Vec<Finding>,
) {
    let at = site.holder.record();
    let unproduced = match site.anchor {
        Anchor::Current => site.owner.map(ProductDefinitionId::as_str),
        _ => None,
    };
    let holds = |entity: &EntityRef| match state {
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
                crate::rule!(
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
                    crate::rule!(
                        "design.pick-candidate-entity-not-record-anchored",
                        "a pick's candidate entity {} is not a record of its anchored state",
                        entity.id()
                    ),
                );
            }
        }
    }
    let PickTarget::Entity(name) = &pick.target else {
        return;
    };
    let Some(matcher) = matchers.get(state) else {
        return;
    };
    if !matcher.matches_any(name) {
        record_finding(
            findings,
            Check::Design,
            Severity::Warning,
            Some(at),
            crate::rule!("design.entity-pick-name-matches-no-entity", "an Entity pick's name matches no entity of its anchored state, a lost operand (D51)"),
        );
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

/// Whether the record a target names exists.
fn target_exists(index: &DesignIndex<'_>, target: &PickTarget) -> bool {
    use crate::design::selection::NativeOwner;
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
            crate::rule!(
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
        crate::rule!(
            "design.pick-names-feature-does-not-depend",
            "a pick names feature {target}, which does not depend-order before its anchor"
        ),
    );
}

/// Whether `target` is a stateless feature (§5.4), in every configuration
/// of its scope, that `holder`, a member of an unordered container, picks
/// from a selection anchored `Current`: the attachment depend-orders
/// `target` before the member's `Current` selections (§5.3). The pick itself
/// makes `holder` depend on `target`.
fn attached(index: &DesignIndex<'_>, site: Site<'_>, holder: &str, target: &str) -> bool {
    use crate::design::container::Container;
    matches!(site.anchor, Anchor::Current)
        && matches!(
            index.place(MemberKey::Feature(holder)),
            Some((Container::Unordered { .. }, _))
        )
        && stateless_everywhere(index, target)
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

/// A datum part names a part the datum has.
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
            crate::rule!(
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
        crate::design::container::Container::Unordered { .. }
    );
    let definition = resolving_definition(index, site.owner, pick);
    let scope = index.scope_of(MemberKey::Container(container.as_str()));
    let elsewhere = matches!((definition, scope), (Some(definition), Some(scope))
        if definition != scope.as_str()
            && !index.records.may_span(scope.as_str(), definition));
    if !ordered || elsewhere {
        super::error(findings, site.holder.record(), crate::rule!("design.principal-pick-names-container-not-ordered", "a pick names container {}, which is not an ordered container of the scope that spans its definition", container.as_str()),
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
            crate::rule!(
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
            crate::rule!(
                "design.path-states-step-configuration",
                "{what} states a step configuration"
            ),
        );
    }
}

/// An occurrence path resolves step by step from its root definition: each
/// `Occurrence` step names an occurrence placed in the previous step's
/// prototype, or in the root for the first step; every step after a
/// `Native` step is `Native`. A step's `configuration` follows the
/// `ConfigurationRef` rule for that step's prototype.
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
                    crate::rule!(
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
                crate::rule!(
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
                    crate::rule!("design.occurrence-path-step-not-occurrence-previous", 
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

/// Every `TemplateInput` pick names an input of an instance that lists the
/// picking feature as a member: the feature whose definition holds the pick,
/// or that owns the sketch, sketch record, or parameter that holds it.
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
                        crate::rule!(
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
