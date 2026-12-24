// SPDX-License-Identifier: Apache-2.0
//! Decoder admission routes: the named rules whose Error findings refuse a
//! candidate reading.
//!
//! A decoder may test a candidate reading of a part against part 10's rules
//! on model-class records and give the part up where the reading fails them
//! (§3.3). Each route lists those rules by name, so a rule added to the
//! validator later refuses no candidate until a route lists it.

pub(crate) mod incremental;

use std::collections::BTreeSet;

use super::topology::nested::{self, NestRules};
use crate::annotations::Annotations;
use crate::document::{CadIr, Topology};
use crate::native::view::NativeView;
use crate::report::{
    check::{Check, Finding, RuleName, ValidationReport},
    Severity,
};
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;

/// A decoder admission route: the rules whose Error findings refuse a
/// candidate, and whether the route validates annotations.
#[derive(Debug, PartialEq, Eq)]
pub struct Admission {
    rules: &'static [RuleName],
    annotations: bool,
}

impl Admission {
    /// A route that admits a candidate unless it breaks one of `rules`, and
    /// validates annotations where `annotations` holds.
    #[must_use]
    pub const fn new(rules: &'static [RuleName], annotations: bool) -> Self {
        Self { rules, annotations }
    }

    /// Whether `finding` counts toward this route: its rule is listed, and
    /// it is no finding of the design or process layer, which gives up no
    /// content (§3.3) though it reports a listed rule inside a stored state.
    #[must_use]
    pub fn admits(&self, finding: &Finding) -> bool {
        !matches!(finding.check, Check::Design | Check::Process)
            && self.rules.contains(&finding.rule)
    }

    /// Whether this route lists a rule of `family`, the part of a rule name
    /// before its first `.`.
    pub(crate) fn lists_family(&self, family: &str) -> bool {
        self.rules.iter().any(|rule| {
            rule.as_str()
                .split_once('.')
                .is_some_and(|(listed, _)| listed == family)
        })
    }

    /// The rules of this route.
    #[must_use]
    pub const fn rules(&self) -> &'static [RuleName] {
        self.rules
    }

    /// Whether this route validates annotations.
    #[must_use]
    pub const fn annotations(&self) -> bool {
        self.annotations
    }
}

/// The rules of ids and references, native links, topology, carriers,
/// parameter domains, and geometric consistency on model-class records,
/// with `$extra` after them.
macro_rules! draft_core_rules {
    ($($extra:literal),* $(,)?) => {
        &[
            crate::rule_name!("annotations_native.native-record-link-does-not-resolve"),
            crate::rule_name!("annotations_native.native-record-link-must-identity-string"),
            crate::rule_name!("annotations_native.native-record-links-must-array-identities"),
            crate::rule_name!("carriers_parameterization.coedge-pcurve-range-outside-carrier-domain"),
            crate::rule_name!("carriers_parameterization.coedge-use-curve-names-no-curve"),
            crate::rule_name!("carriers_parameterization.coedge-use-curve-range-outside-carrier"),
            crate::rule_name!("carriers_parameterization.edge-parameter-range-outside-canonical-carrier"),
            crate::rule_name!("carriers_parameterization.edge-parameter-range-outside-local-domain"),
            crate::rule_name!("carriers_parameterization.orphan-carrier"),
            crate::rule_name!("drawings.anchor-not-an-item"),
            crate::rule_name!("drawings.asset-unresolved"),
            crate::rule_name!("drawings.clip-item-kind"),
            crate::rule_name!("drawings.curve-invalid"),
            crate::rule_name!("drawings.derivation-names-no-view"),
            crate::rule_name!("drawings.group-item-kind"),
            crate::rule_name!("drawings.key-both-native-options-source-settings"),
            crate::rule_name!("drawings.listing-or-derivation-cycle"),
            crate::rule_name!("drawings.native-ref-unresolved"),
            crate::rule_name!("drawings.set-names-no-sheet"),
            crate::rule_name!("drawings.sheet-item-kind"),
            crate::rule_name!("drawings.shows-view-element"),
            crate::rule_name!("drawings.size-of-sheet-and-template"),
            crate::rule_name!("drawings.template-field-name-repeats"),
            crate::rule_name!("drawings.template-geometry-invalid"),
            crate::rule_name!("drawings.template-names-no-template"),
            crate::rule_name!("drawings.template-text-names-no-field"),
            crate::rule_name!("drawings.view-axes-parallel"),
            crate::rule_name!("eval.model-carrier-evaluations-reached-local-work"),
            crate::rule_name!("evaluation_cycles.malformed-curve-surface-reference-cycle"),
            crate::rule_name!("geometry_consistency.charted-tolerant-intersection-does-not-evaluate"),
            crate::rule_name!("geometry_consistency.charted-tolerant-intersection-misses-endpoint-witnesses"),
            crate::rule_name!("geometry_consistency.coedge-use-curve-endpoints-miss-traversal"),
            crate::rule_name!("geometry_consistency.edge-curve-endpoints-miss-edge-vertex"),
            crate::rule_name!("geometry_consistency.edge-no-vertex-lies-open-carrier"),
            crate::rule_name!("geometry_consistency.edge-runs-against-curve-start-vertex"),
            crate::rule_name!("geometry_consistency.pcurve-mapped-through-face-surface-misses"),
            crate::rule_name!("geometry_consistency.procedural-support-side-misses-endpoint-distance"),
            crate::rule_name!("geometry_consistency.surface-curve-states-fit-tolerance-and-cache-first-tail"),
            crate::rule_name!("geometry_consistency.surface-offset-solved-curve-misses-base"),
            crate::rule_name!("identity_order.entity-id-does-not-match-format"),
            crate::rule_name!("identity_order.entity-id-not-globally-unique"),
            crate::rule_name!("physics.collider-primitive-invalid"),
            crate::rule_name!("physics.references-missing"),
            crate::rule_name!("point_clouds.held-external-product-definition"),
            crate::rule_name!("point_clouds.references-missing-product-definition"),
            crate::rule_name!("presentation.unresolved-presentation-layer-parent"),
            crate::rule_name!("products.definition-generated-itself"),
            crate::rule_name!("products.definition-generated-no-factory-no-row"),
            crate::rule_name!("products.external-definition-holds-bodies-occurrences-scope"),
            crate::rule_name!("products.invalid-product-body-reference"),
            crate::rule_name!("products.occurrence-owning-definition"),
            crate::rule_name!("products.occurrence-places-root-definition"),
            crate::rule_name!("products.occurrence-prototype-and-owner"),
            crate::rule_name!("products.placement-linear-part-singular"),
            crate::rule_name!("products.product-definition-places-itself"),
            crate::rule_name!("products.representation-applies-substitution-instances-no-member"),
            crate::rule_name!("products.representation-members-one-instance"),
            crate::rule_name!("products.representation-names-no-body-definition"),
            crate::rule_name!("products.representation-names-no-feature-definition-scope"),
            crate::rule_name!("products.representation-names-no-occurrence-definition"),
            crate::rule_name!("products.representation-no-representation"),
            crate::rule_name!("products.representation-replaces-member-member-own-path"),
            crate::rule_name!("products.representation-replaces-member-no-occurrence"),
            crate::rule_name!("products.representation-replaces-member-unsuppressed-occurrence"),
            crate::rule_name!("products.representations-definition-name"),
            crate::rule_name!("referential_integrity.entity-schema-cannot-state-typed-references"),
            crate::rule_name!("referential_integrity.unresolved-typed-reference"),
            crate::rule_name!("topology.cage-must-belong-exactly-one"),
            crate::rule_name!("topology.catmull-clark-cage-edges-state-different"),
            crate::rule_name!("topology.catmull-clark-face-side-holds-more"),
            crate::rule_name!("topology.composite-curve-graph-contains-cycle"),
            crate::rule_name!("topology.edge-no-vertex-must-carrier-curve"),
            crate::rule_name!("topology.face-lists-loop-more-once"),
            crate::rule_name!("topology.free-vertex-also-referenced-edge"),
            crate::rule_name!("topology.free-vertex-must-belong-exactly-one"),
            crate::rule_name!("topology.lists-parent-another-record"),
            crate::rule_name!("topology.not-listed"),
            crate::rule_name!("topology.radial-ring-crosses-edges"),
            crate::rule_name!("topology.radial-ring-does-not-close"),
            crate::rule_name!("topology.references-missing"),
            crate::rule_name!("topology.region-mark-names-shell-twice-one"),
            crate::rule_name!("topology.shell-faces-disconnected-through-shared-edges"),
            crate::rule_name!("topology.shell-lists-member-more-once"),
            crate::rule_name!("topology.two-member-radial-ring-equal-coedge"),
            crate::rule_name!("topology.wire-body-contains-faces"),
            crate::rule_name!("topology.wire-edge-also-referenced-coedge"),
            crate::rule_name!("topology.wire-edge-must-belong-exactly-one"),
            $(crate::rule_name!($extra)),*
        ]
    };
}

/// The model-class rules a decoder may test a candidate against (§3.3).
/// `arena_order` rules are not in it: a candidate is judged before
/// [`CadIr::finalize`](crate::CadIr::finalize) orders its arenas.
pub const DRAFT_CORE: &Admission = &Admission::new(DRAFT_CORE_RULES, false);

const DRAFT_CORE_RULES: &[RuleName] = draft_core_rules!();

/// Rhino draft candidates: [`DRAFT_CORE`] and the rules on annotations.
pub const RHINO_DRAFT: &Admission = &Admission::new(RHINO_DRAFT_RULES, true);

const RHINO_DRAFT_RULES: &[RuleName] = draft_core_rules!(
    "annotations_native.entity-could-not-serialized-validate-exactness",
    "annotations_native.exactness-field-path-does-not-resolve",
    "annotations_native.exactness-key-does-not-resolve-entity",
    "annotations_native.provenance-key-does-not-resolve-entity",
);

/// Rhino instance expansion: [`DRAFT_CORE`]. Mid-expansion candidates are
/// not finalized.
pub const RHINO_INSTANCE: &Admission = DRAFT_CORE;

/// CATIA topology admission after
/// [`Model::finalize`](crate::document::Model::finalize); pending native
/// identities are supplied through
/// [`admit_with_additional_native_identities`].
pub const CATIA_ADMISSION: &Admission = DRAFT_CORE;

/// Whether `topology` names only its own records and breaks no rule of
/// [`DRAFT_CORE`] among the identity, order, reference, and typed reference
/// checks and the rules of coedge pairing, shell connectivity, wire topology,
/// and edge ends.
pub fn admit_closed_topology(
    ctx: &DecodeContext<'_>,
    topology: Topology,
) -> Result<bool, CodecError> {
    let findings = nested::check(
        ctx,
        NativeView::new(&CadIr::empty(), None),
        topology,
        Some(&BTreeSet::new()),
        NestRules::Admission,
    )?;
    Ok(!findings
        .iter()
        .any(|finding| finding.severity == Severity::Error && DRAFT_CORE.admits(finding)))
}

/// Drop the findings whose rule `allowed` does not list.
fn filter_rules(mut report: ValidationReport, allowed: &Admission) -> ValidationReport {
    report.findings.retain(|finding| allowed.admits(finding));
    report
}

/// Validate under the caller's live session, then retain findings in `allowed`.
pub fn admit(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    allowed: &Admission,
) -> Result<ValidationReport, CodecError> {
    let index = crate::index::ModelIndex::build(ir);
    Ok(filter_rules(
        super::validate_model_with_index(ctx, ir, &index, super::Scope::Route(allowed))?,
        allowed,
    ))
}

/// Admit with borrowed annotations under the caller's live session.
pub fn admit_with_annotations(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    annotations: &Annotations,
    allowed: &Admission,
) -> Result<ValidationReport, CodecError> {
    Ok(filter_rules(
        super::validate_model_with_annotations(ctx, ir, annotations, super::Scope::Route(allowed))?,
        allowed,
    ))
}

/// Whether `allowed` admits `ir` under the caller's live session, treating
/// staged native identities as resolvable in scoped indexes. Validation
/// stops after the first pass that reports an Error finding `allowed` admits.
pub fn admits_with_additional_native_identities<'a>(
    ctx: &DecodeContext<'_>,
    ir: &'a CadIr,
    additional: impl IntoIterator<Item = &'a str>,
    allowed: &Admission,
) -> Result<bool, CodecError> {
    let index = crate::index::ModelIndex::with_additional_native_identities(ir, additional);
    let report = super::validate_model_with_index(ctx, ir, &index, super::Scope::Verdict(allowed))?;
    Ok(filter_rules(report, allowed).is_ok())
}

/// Admit source records through a borrowed replacement of one native unknown arena.
/// Resource refusals remain outside source-product validation failures.
pub fn admit_with_native_unknowns(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    (format, records): (&str, &[crate::unknown::UnknownRecord]),
    annotations: Option<&Annotations>,
    allowed: &Admission,
) -> Result<Result<ValidationReport, crate::native::NativeConvertError>, CodecError> {
    let positions = match native_unknown_order(records) {
        Ok(positions) => positions,
        Err(error) => return Ok(Err(error)),
    };
    let index = crate::index::ModelIndex::with_native_unknowns(ir, format, records, &positions);
    let mut report =
        super::validate_model_with_index(ctx, ir, &index, super::Scope::Route(allowed))?;
    if let Some(annotations) = annotations {
        super::validate_annotations(
            ctx,
            &index,
            annotations,
            std::iter::empty(),
            &mut report.findings,
        )?;
    }
    Ok(Ok(filter_rules(report, allowed)))
}

/// Validate a sparse replacement against the combined document with one model index.
pub(crate) fn admit_annotation_delta(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    (format, records): (&str, &[crate::unknown::UnknownRecord]),
    annotations: &crate::annotations::SparseAnnotationTransaction<'_>,
    allowed: &Admission,
) -> Result<Result<ValidationReport, crate::native::NativeConvertError>, CodecError> {
    let positions = match native_unknown_order(records) {
        Ok(positions) => positions,
        Err(error) => return Ok(Err(error)),
    };
    let index = crate::index::ModelIndex::with_native_unknowns(ir, format, records, &positions);
    let mut report =
        super::validate_model_with_index(ctx, ir, &index, super::Scope::Route(allowed))?;
    let mut old = Vec::new();
    super::validate_annotations(
        ctx,
        &index,
        annotations.base(),
        std::iter::empty(),
        &mut old,
    )?;
    for finding in old {
        if let Some(id) = &finding.entity {
            if annotations.selected(id) {
                continue;
            }
        }
        report.findings.push(finding);
    }
    super::validate_annotations(
        ctx,
        &index,
        annotations.annotations(),
        std::iter::empty(),
        &mut report.findings,
    )?;
    Ok(Ok(filter_rules(report, allowed)))
}

/// Positions of `records` in identity order, or the first grammar or
/// duplicate-identity refusal.
fn native_unknown_order(
    records: &[crate::unknown::UnknownRecord],
) -> Result<Vec<usize>, crate::native::NativeConvertError> {
    native_unknown_grammar(records)?;
    let mut order: Vec<usize> = (0..records.len()).collect();
    order.sort_unstable_by(|left, right| {
        records[*left]
            .id()
            .as_str()
            .cmp(records[*right].id().as_str())
    });
    for pair in order.windows(2) {
        let first = records[pair[0]].id().as_str();
        if first == records[pair[1]].id().as_str() {
            return Err(crate::native::NativeConvertError::InvalidCollection(
                format!("duplicate native unknown record {first}"),
            ));
        }
    }
    Ok(order)
}

fn native_unknown_grammar(
    records: &[crate::unknown::UnknownRecord],
) -> Result<(), crate::native::NativeConvertError> {
    for record in records {
        for (position, link) in record.links().iter().enumerate() {
            if !crate::ids::is_valid_identity(link) {
                return Err(crate::native::NativeConvertError::InvalidCollection(
                    format!(
                        "native unknown {} link {position}: identity is invalid: {link:?}",
                        record.id()
                    ),
                ));
            }
        }
    }
    Ok(())
}

/// Cached source identity admission. Link edits do not change identity order.
#[derive(Debug)]
pub(crate) struct NativeUnknownAdmission {
    dirty: std::collections::BTreeSet<usize>,
}

impl NativeUnknownAdmission {
    pub(crate) fn build(
        records: &[crate::unknown::UnknownRecord],
    ) -> Result<Self, crate::native::NativeConvertError> {
        native_unknown_order(records)?;
        Ok(Self {
            dirty: std::collections::BTreeSet::new(),
        })
    }

    pub(crate) fn dirty(&mut self, position: usize) {
        self.dirty.insert(position);
    }

    pub(crate) fn check(
        &mut self,
        records: &[crate::unknown::UnknownRecord],
    ) -> Result<Result<(), crate::native::NativeConvertError>, CodecError> {
        for &position in &self.dirty {
            let record = records
                .get(position)
                .ok_or_else(|| CodecError::malformed("changed source record is absent"))?;
            if let Err(error) = native_unknown_grammar(std::slice::from_ref(record)) {
                return Ok(Err(error));
            }
        }
        self.dirty.clear();
        Ok(Ok(()))
    }
}

#[cfg(test)]
mod native_unknown_tests;

#[cfg(test)]
mod tests {
    use super::{admit, Admission, CATIA_ADMISSION, DRAFT_CORE, RHINO_DRAFT, RHINO_INSTANCE};
    use crate::report::check::{Check, Finding, RuleName, ValidationReport};
    use crate::report::Severity;
    use crate::test_support::admissibility::{
        accepted_empty, rejected_missing_point, rejected_missing_region,
    };

    #[test]
    fn draft_core_agrees_with_full_on_freeze_fixtures() {
        let accepted = accepted_empty();
        assert!(super::super::validate_neutral(&accepted)
            .expect("validate the neutral model")
            .is_ok());
        assert!(admit(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            &accepted,
            DRAFT_CORE
        )
        .expect("admit the model")
        .is_ok());

        let missing_point = rejected_missing_point("test:model").expect("valid identity");
        assert!(!super::super::validate_neutral(&missing_point)
            .expect("validate the neutral model")
            .is_ok());
        assert!(!admit(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            &missing_point,
            DRAFT_CORE
        )
        .expect("admit the model")
        .is_ok());

        let missing_region = rejected_missing_region("test:model").expect("valid identity");
        assert!(!super::super::validate_neutral(&missing_region)
            .expect("validate the neutral model")
            .is_ok());
        assert!(!admit(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            &missing_region,
            DRAFT_CORE
        )
        .expect("admit the model")
        .is_ok());
    }

    /// The yes-or-no admission agrees with the route's report.
    #[test]
    fn a_verdict_agrees_with_the_routes_report() {
        let fixtures = [
            accepted_empty(),
            rejected_missing_point("test:model").expect("valid identity"),
            rejected_missing_region("test:model").expect("valid identity"),
        ];
        for ir in &fixtures {
            for allowed in [DRAFT_CORE, RHINO_DRAFT] {
                let ctx = cadmpeg_core::decode::test_support::service_decode_context();
                let report = admit(&ctx, ir, allowed).expect("admit the model");
                let verdict = super::admits_with_additional_native_identities(
                    &ctx,
                    ir,
                    std::iter::empty(),
                    allowed,
                )
                .expect("judge the model");
                assert_eq!(verdict, report.is_ok());
            }
        }
    }

    #[test]
    fn a_route_ignores_findings_of_rules_it_does_not_list() {
        const IDENTITY_ONLY: &[RuleName] = &[crate::rule_name!("test.identity-only")];
        let ir = rejected_missing_point("test:model").expect("valid identity");
        let identity_only = Admission::new(IDENTITY_ONLY, false);
        let filtered = admit(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            &ir,
            &identity_only,
        )
        .expect("admit the model");
        assert!(filtered.is_ok(), "{filtered:?}");
    }

    /// A rule added later to a check family of a route refuses no candidate:
    /// the route lists rules, not families.
    #[test]
    fn a_new_rule_of_a_listed_family_refuses_no_candidate() {
        let finding = Finding {
            check: Check::ShellTopology,
            rule: crate::rule_name!("test.added-later"),
            severity: Severity::Error,
            message: "a rule added after the route was written".into(),
            entity: None,
            related: Vec::new(),
        };
        for allowed in [DRAFT_CORE, RHINO_DRAFT, RHINO_INSTANCE, CATIA_ADMISSION] {
            let report = ValidationReport {
                coverage: crate::report::check::ValidationCoverage::default(),
                entity_counts: std::collections::BTreeMap::new(),
                findings: vec![finding.clone()],
            };
            assert!(super::filter_rules(report, allowed).is_ok());
        }
    }

    /// A design-layer finding refuses no candidate, though it reports a
    /// listed rule inside a stored state.
    #[test]
    fn a_design_finding_of_a_listed_rule_refuses_no_candidate() {
        let listed = DRAFT_CORE
            .rules()
            .first()
            .cloned()
            .expect("the core route lists a rule");
        for check in [Check::Design, Check::Process] {
            let finding = Finding {
                check,
                rule: listed.clone(),
                severity: Severity::Error,
                message: "resolved state: a listed rule inside a stored state".into(),
                entity: None,
                related: Vec::new(),
            };
            assert!(!DRAFT_CORE.admits(&finding));
        }
    }

    /// The routes list model-class rules of the validator only: no design or
    /// process rule (§3.3) and no codec's own rule.
    #[test]
    fn routes_list_only_model_class_validator_rules() {
        for allowed in [DRAFT_CORE, RHINO_DRAFT, RHINO_INSTANCE, CATIA_ADMISSION] {
            for rule in allowed.rules() {
                let name = rule.as_str();
                assert!(
                    !name.contains('/')
                        && !name.starts_with("design.")
                        && !name.starts_with("process.")
                        && !name.starts_with("test."),
                    "{name}"
                );
            }
        }
        assert_eq!(RHINO_INSTANCE, DRAFT_CORE);
        assert_eq!(CATIA_ADMISSION, DRAFT_CORE);
        assert_eq!(
            &RHINO_DRAFT.rules()[..DRAFT_CORE.rules().len()],
            DRAFT_CORE.rules()
        );
        assert!(RHINO_DRAFT.annotations() && !DRAFT_CORE.annotations());
        let mut names: Vec<&str> = RHINO_DRAFT.rules().iter().map(RuleName::as_str).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(
            names.len(),
            RHINO_DRAFT.rules().len(),
            "a route lists a rule once"
        );

        let accepted = accepted_empty();
        let rejected = rejected_missing_point("test:model").expect("valid identity");
        for allowed in [DRAFT_CORE, RHINO_DRAFT, RHINO_INSTANCE, CATIA_ADMISSION] {
            assert!(admit(
                &cadmpeg_core::decode::test_support::service_decode_context(),
                &accepted,
                allowed
            )
            .expect("admit the model")
            .is_ok());
            assert!(!admit(
                &cadmpeg_core::decode::test_support::service_decode_context(),
                &rejected,
                allowed
            )
            .expect("admit the model")
            .is_ok());
        }
    }

    #[test]
    fn admission_routes_preserve_live_depth_refusal() {
        use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, ResourceDimension};
        use cadmpeg_core::CodecError;
        let ir = crate::CadIr::empty();
        let annotations = crate::annotations::Annotations::default();
        for route in 0..3 {
            let arena = DecodeArena::new();
            let mut policy = DecodePolicy::service();
            policy.limits.max_recursion_depth = 0;
            let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
            let result = match route {
                0 => admit(&ctx, &ir, DRAFT_CORE),
                1 => super::admit_with_annotations(&ctx, &ir, &annotations, RHINO_DRAFT),
                _ => super::admits_with_additional_native_identities(
                    &ctx,
                    &ir,
                    std::iter::empty(),
                    DRAFT_CORE,
                )
                .map(|_| panic!("a refused session admits nothing")),
            };
            let Err(CodecError::ResourceLimit(limit)) = result else {
                panic!("live session must refuse admission");
            };
            assert_eq!(limit.dimension, ResourceDimension::RecursionDepth);
            assert!(
                matches!(ctx.finish_session(), Err(CodecError::ResourceLimit(sticky)) if sticky == limit)
            );
        }
    }
}
