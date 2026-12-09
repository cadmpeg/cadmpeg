// SPDX-License-Identifier: Apache-2.0
//! Structural and numeric validation for [`CadIr`].
//!
//! Validation checks identity and arena order, references, topology rings,
//! carrier reachability, annotations, native links, parameter
//! domains, payload integrity, tessellation, numeric bounds, and geometric
//! consistency (edge-curve endpoints and pcurve surface images against vertex
//! positions). It does not evaluate interior surface membership or solid
//! closure.

use crate::document::CadIr;
use crate::index::identities::IdentitySet;
use crate::report::{
    check::{Check, Finding, Ruled, ValidationReport},
    Severity,
};
use crate::source_fidelity::SourceFidelity;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_core::CodecError;

/// Narrow admissibility predicates as documented `Check` subsets.
#[doc(hidden)]
pub mod admit;
pub use pmi::PmiContexts;
mod annotations_native;
mod appearance_attributes;
pub(crate) mod carriers_parameterization;
mod cycles;
pub(crate) mod design;
mod drawings;
pub(crate) mod evaluation_cycles;
pub mod geometry_consistency;
mod geometry_payloads;
mod identity_order;
mod native_links;
mod physics;
mod pmi;
mod point_clouds;
mod presentation;
pub(crate) mod process;
mod products;
mod referential_integrity;
mod topology;

use annotations_native::{check_annotations, check_native_links};
use carriers_parameterization::{check_carrier_reachability, check_parameter_domains};
use evaluation_cycles::check_evaluation_cycles;
use geometry_consistency::{
    check_edge_endpoint_consistency, check_pcurve_surface_consistency,
    check_procedural_support_consistency, check_surface_curve_fit_home,
};
use identity_order::check_identity_and_order;
use pmi::check_pmi;
use presentation::check_presentation;
use topology::graphs::{
    check_child_list_reciprocity, check_closed_edges, check_coedge_pairing, check_loopless_faces,
    check_partial_topology, check_shell_connectivity, check_solid_edge_uses, check_wire_topology,
};
use topology::procedural_owners::check_procedural_owners;
use topology::{check_subdivision_schemes, check_tolerances, check_topology_tolerances};

fn record_finding(
    findings: &mut Vec<Finding>,
    check: Check,
    severity: Severity,
    entity: Option<&str>,
    message: Ruled<'_>,
) {
    let entity = entity.map(str::to_owned);
    findings.push(Finding {
        related: Vec::new(),
        check,
        rule: message.rule.clone(),
        severity,
        message: std::fmt::format(message.message),
        entity,
    });
}

fn record_related_finding(
    findings: &mut Vec<Finding>,
    check: Check,
    severity: Severity,
    entity: &str,
    related: &[&str],
    message: Ruled<'_>,
) {
    let mut finding = Finding {
        check,
        rule: message.rule.clone(),
        severity,
        message: std::fmt::format(message.message),
        entity: Some(entity.to_owned()),
        related: Vec::new(),
    };
    for &id in related {
        if id != entity && !finding.related.iter().any(|previous| previous == id) {
            finding.related.push(id.to_owned());
        }
    }
    findings.push(finding);
}

/// The refusal of a chain of state bases `depth` states long where it is
/// past the caller's ceiling `limit`: a refusal of the session, and no
/// finding on the document (§2.5).
pub(crate) fn state_chain_refusal(
    limit: u64,
    depth: u64,
) -> Option<cadmpeg_core::decode::ResourceLimit> {
    let additional = depth
        .checked_sub(limit)
        .filter(|additional| *additional > 0)?;
    Some(
        cadmpeg_core::decode::ResourceLimit::budget_exceeded(
            cadmpeg_core::decode::ResourceDimension::RecursionDepth,
            limit,
            limit,
            additional,
            "CADIR state base chain depth",
        )
        .with_scope(cadmpeg_core::decode::LimitScope::Session),
    )
}

/// The findings a validation run produces.
#[derive(Clone, Copy)]
enum Scope<'r> {
    /// Every finding of every rule.
    All,
    /// Every finding `route` admits. A pass that reports none of the route's
    /// rules does not run.
    Route(&'r admit::Admission),
    /// Whether `route` admits an Error finding. A pass that reports none of
    /// the route's rules does not run, and the run stops after the first
    /// pass that reports such a finding.
    Verdict(&'r admit::Admission),
}

impl Scope<'_> {
    fn runs(self, families: &[&str]) -> bool {
        match self {
            Self::All => true,
            Self::Route(route) | Self::Verdict(route) => {
                families.iter().any(|family| route.lists_family(family))
            }
        }
    }

    fn decided(self, findings: &[Finding]) -> bool {
        match self {
            Self::All | Self::Route(_) => false,
            Self::Verdict(route) => findings
                .iter()
                .any(|finding| finding.severity >= Severity::Error && route.admits(finding)),
        }
    }
}

/// The work of one validation pass.
type PassFn<'p> = Box<dyn Fn(&DecodeContext<'_>, &mut Vec<Finding>) -> Result<(), CodecError> + 'p>;

/// One validation pass and the rule families of the findings it reports
/// outside the design and process layers.
struct Pass<'p> {
    families: &'static [&'static str],
    run: PassFn<'p>,
}

impl<'p> Pass<'p> {
    fn new(
        families: &'static [&'static str],
        run: impl Fn(&DecodeContext<'_>, &mut Vec<Finding>) -> Result<(), CodecError> + 'p,
    ) -> Self {
        Self {
            families,
            run: Box::new(run),
        }
    }

    /// A pass that charges nothing and cannot fail.
    fn plain(families: &'static [&'static str], run: impl Fn(&mut Vec<Finding>) + 'p) -> Self {
        Self::new(families, move |_, findings| {
            run(findings);
            Ok(())
        })
    }
}

/// The rule families of [`check_topology_rules`].
const TOPOLOGY_FAMILIES: &[&str] = &[
    "topology",
    "carriers_parameterization",
    "validate",
    "geometry_consistency",
    "eval",
];

/// Whether `finding` belongs to one of `families` or to the design and
/// process layers, which no admission route reads.
fn reported_by(families: &[&str], finding: &Finding) -> bool {
    let rule = finding.rule.as_str();
    let family = rule.split_once('.').map_or(rule, |(family, _)| family);
    matches!(finding.check, Check::Design | Check::Process) || families.contains(&family)
}

/// Run `passes` in order into `findings`, as `scope` selects them.
fn run_passes(
    ctx: &DecodeContext<'_>,
    scope: Scope<'_>,
    passes: Vec<Pass<'_>>,
    findings: &mut Vec<Finding>,
) -> Result<(), CodecError> {
    for pass in passes {
        if !scope.runs(pass.families) {
            continue;
        }
        let start = findings.len();
        (pass.run)(ctx, findings)?;
        debug_assert!(
            findings[start..]
                .iter()
                .all(|finding| reported_by(pass.families, finding)),
            "a validation pass reported a rule outside its families {:?}: {:?}",
            pass.families,
            findings[start..]
                .iter()
                .find(|finding| !reported_by(pass.families, finding))
        );
        if scope.decided(&findings[start..]) {
            break;
        }
    }
    Ok(())
}

fn validate_model_with_index<'ir>(
    ctx: &DecodeContext<'_>,
    ir: &'ir CadIr,
    ids: &crate::index::ModelIndex<'ir>,
    scope: Scope<'_>,
) -> Result<ValidationReport, CodecError> {
    let _depth = ctx.enter_nested("IR neutral validation")?;

    let mut findings = Vec::new();
    let design_records = std::rc::Rc::new(design::records::DesignRecords::new(ir));
    let state_records = std::rc::Rc::new(design::states::States::new(ir));
    let doc_records = std::cell::OnceCell::new();
    let file_keys = products::decode_set::file_keys(ir);

    // The identity walk enumerates every entity id in the product document;
    // native links resolve against that set.
    let passes = vec![
        Pass::new(&["identity_order", "products"], |_, findings| {
            check_identity_and_order(ids, &file_keys, findings)
        }),
        Pass::plain(&["topology"], |findings| {
            check_tolerances(ir, findings);
        }),
        Pass::new(&["topology"], |ctx, findings| {
            topology::check_references_with(ctx, ir, ids, &doc_records, findings)
        }),
        Pass::plain(&["topology"], |findings| {
            check_procedural_owners(ir, findings);
        }),
        Pass::new(&["evaluation_cycles"], |ctx, findings| {
            check_evaluation_cycles(ctx, ir, ids, findings)
        }),
        Pass::plain(&["pmi"], |findings| {
            check_pmi(ir, findings);
        }),
        Pass::new(TOPOLOGY_FAMILIES, |ctx, findings| {
            check_topology_rules(ctx, ids, ids.native_view(), true, scope, findings)
        }),
        Pass::plain(&["annotations_native"], |findings| {
            check_native_links(ids.native_view(), ids, findings);
        }),
        Pass::plain(&["geometry_payloads"], |findings| {
            geometry_payloads::check_tessellations_with(ids, &state_records, findings);
        }),
        Pass::new(&["products"], |ctx, findings| {
            products::check_products_with(ctx, ir, &design_records, findings)
        }),
        Pass::plain(&["physics"], |findings| {
            physics::check_physics(ir, findings);
        }),
        Pass::plain(&["point_clouds"], |findings| {
            point_clouds::check_point_clouds(ir, findings);
        }),
        Pass::plain(&["presentation"], |findings| {
            check_presentation(ids, findings);
        }),
        Pass::plain(&["appearance_attributes"], |findings| {
            appearance_attributes::check_appearance_attributes_with(
                ir,
                ids,
                &doc_records,
                findings,
            );
        }),
        Pass::plain(&["native_links"], |findings| {
            native_links::check_native_links(ir, ids, findings);
        }),
        Pass::plain(&["drawings"], |findings| {
            drawings::check_drawings(ir, ids, findings);
        }),
        Pass::new(&["referential_integrity"], |ctx, findings| {
            referential_integrity::check_typed_references_with(
                ctx,
                ir,
                ids,
                &state_records,
                findings,
            )
        }),
        Pass::new(&["products"], |ctx, findings| {
            let matchers = design::matching::Matchers::shared(std::rc::Rc::clone(&state_records));
            process::check_design_and_process_with(
                ctx,
                std::rc::Rc::clone(&design_records),
                ids,
                &matchers,
                findings,
            )
        }),
    ];
    run_passes(ctx, scope, passes, &mut findings)?;

    Ok(ValidationReport {
        entity_counts: crate::document::census::count(ids.native_view()),
        findings,
    })
}

/// The rules of part 10 that read the records of one `Topology`: radial
/// rings, child lists, edges with no vertex, shell connectivity, partial
/// records, wire members, carrier reachability, parameter domains, the
/// coincidence of an edge's curve, a coedge's use curve, and a coedge's
/// pcurves with the vertices, topology tolerances, and subdivision schemes.
/// `index` holds the topology as the geometry of its document; `reach` is
/// the document whose records also reach carriers. With `caches`, each
/// procedural curve is compared with its solved carrier (Caches, K2).
/// `scope` selects the rules as [`run_passes`] does.
fn check_topology_rules(
    ctx: &DecodeContext<'_>,
    index: &crate::index::ModelIndex<'_>,
    reach: crate::native::view::NativeView<'_>,
    caches: bool,
    scope: Scope<'_>,
    findings: &mut Vec<Finding>,
) -> Result<(), CodecError> {
    let ir = index.ir();
    let passes = vec![
        Pass::new(&["topology"], move |_, findings| {
            check_coedge_pairing(ir, findings)
        }),
        Pass::plain(&["topology"], move |findings| {
            check_child_list_reciprocity(ir, findings);
        }),
        Pass::plain(&["topology"], move |findings| {
            check_closed_edges(ir, findings);
        }),
        Pass::plain(&["topology"], move |findings| {
            check_shell_connectivity(index, findings);
        }),
        Pass::plain(&["topology"], move |findings| {
            check_loopless_faces(index, findings);
        }),
        Pass::plain(&["topology"], move |findings| {
            check_solid_edge_uses(index, findings);
        }),
        Pass::plain(&["topology"], move |findings| {
            check_partial_topology(ir, findings);
        }),
        Pass::plain(&["topology"], move |findings| {
            check_wire_topology(ir, findings);
        }),
        Pass::new(
            &["carriers_parameterization", "validate"],
            move |ctx, findings| {
                if reach.ir.fragment {
                    record_finding(findings, Check::FragmentSkipped, Severity::Info, None,
                    crate::rule!("validate.skipped-carrier-reachability-document-wide-ownership", "skipped carrier_reachability: document-wide ownership requires a complete document"));
                    Ok(())
                } else {
                    check_carrier_reachability(ctx, reach, &ir.geometry, findings)
                }
            },
        ),
        Pass::new(&["carriers_parameterization"], move |ctx, findings| {
            check_parameter_domains(ctx, ir, findings)
        }),
        Pass::plain(&["geometry_consistency"], move |findings| {
            check_surface_curve_fit_home(ir, findings);
        }),
        Pass::new(&["geometry_consistency"], move |ctx, findings| {
            check_edge_endpoint_consistency(ctx, index, findings)
        }),
        // The pcurve and procedural support comparisons share one allowance
        // of model evaluations.
        Pass::new(&["geometry_consistency", "eval"], move |ctx, findings| {
            let evaluations = crate::eval::admission::ModelEvaluationPass::new();
            check_pcurve_surface_consistency(ctx, index, &evaluations, findings)?;
            if caches {
                check_procedural_support_consistency(ctx, index, &evaluations, findings)?;
            }
            evaluations.report(findings);
            Ok(())
        }),
        Pass::plain(&["topology"], move |findings| {
            check_topology_tolerances(ir, findings);
        }),
        Pass::plain(&["topology"], move |findings| {
            check_subdivision_schemes(&ir.geometry, findings);
        }),
    ];
    run_passes(ctx, scope, passes, findings)
}

/// `finding` on a record of a topology that the record `holder` holds, as a
/// finding of `check` on `holder`: the message names `what` and the record,
/// which leads the related entities.
fn nested_finding(mut finding: Finding, check: Check, holder: &str, what: &str) -> Finding {
    finding.message = match &finding.entity {
        Some(entity) => format!("{what}: record {entity}: {}", finding.message),
        None => format!("{what}: {}", finding.message),
    };
    if let Some(entity) = finding.entity.take() {
        finding.related.insert(0, entity);
    }
    finding.related.retain(|id| id != holder);
    finding.entity = Some(holder.to_owned());
    finding.check = check;
    finding
}

/// Validate an application-owned document under the explicit standalone policy.
fn standalone_validation(
    validate: impl FnOnce(&DecodeContext<'_>) -> Result<ValidationReport, CodecError>,
) -> Result<ValidationReport, CodecError> {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::default())?;
    let report = validate(&ctx)?;
    ctx.finish_session()?;
    Ok(report)
}

fn validate_annotations<'a>(
    ctx: &DecodeContext<'_>,
    ids: &crate::index::ModelIndex<'a>,
    annotations: &crate::annotations::Annotations,
    additional: impl IntoIterator<Item = &'a str>,
    findings: &mut Vec<Finding>,
) -> Result<(), CodecError> {
    let mut staged: Vec<&str> = additional.into_iter().collect();
    staged.sort_unstable();
    let all_ids = IndexWithStaged { index: ids, staged };
    check_annotations(ctx, ids.native_view(), annotations, &all_ids, findings)
}

/// A model index together with identities staged outside the document, sorted.
struct IndexWithStaged<'i, 'a> {
    index: &'i crate::index::ModelIndex<'a>,
    staged: Vec<&'a str>,
}

impl IdentitySet for IndexWithStaged<'_, '_> {
    fn contains(&self, id: &str) -> bool {
        IdentitySet::contains(self.index, id) || self.staged.binary_search(&id).is_ok()
    }
}

fn validate_model_with_annotations(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    annotations: &crate::annotations::Annotations,
    scope: Scope<'_>,
) -> Result<ValidationReport, CodecError> {
    let index = crate::index::ModelIndex::build(ir);
    let mut report = validate_model_with_index(ctx, ir, &index, scope)?;
    validate_annotations(
        ctx,
        &index,
        annotations,
        std::iter::empty(),
        &mut report.findings,
    )?;
    Ok(report)
}

/// Validate while treating staged retained-record identities as native entities.
pub fn validate_neutral_with_additional_native_identities<'a>(
    ir: &'a CadIr,
    additional: impl IntoIterator<Item = &'a str>,
) -> Result<ValidationReport, CodecError> {
    standalone_validation(|ctx| {
        let index = crate::index::ModelIndex::with_additional_native_identities(ir, additional);
        validate_model_with_index(ctx, ir, &index, Scope::All)
    })
}

/// Validate one neutral product model under the standalone application policy.
pub fn validate_neutral(ir: &CadIr) -> Result<ValidationReport, CodecError> {
    standalone_validation(|ctx| validate_neutral_for_decode(ctx, ir))
}

/// Validate a neutral model using the caller's input-scaled resource policy.
pub fn validate_neutral_for_decode(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
) -> Result<ValidationReport, CodecError> {
    let index = crate::index::ModelIndex::build(ir);
    validate_model_with_index(ctx, ir, &index, Scope::All)
}

/// Validate an application-owned model together with borrowed annotations.
pub fn validate_neutral_with_annotations(
    ir: &CadIr,
    annotations: &crate::annotations::Annotations,
) -> Result<ValidationReport, CodecError> {
    standalone_validation(|ctx| validate_model_with_annotations(ctx, ir, annotations, Scope::All))
}

/// Validate an application-owned model together with its decode-time source sidecar.
pub fn validate_neutral_with_source_fidelity(
    ir: &CadIr,
    source_fidelity: &SourceFidelity,
) -> Result<ValidationReport, CodecError> {
    standalone_validation(|ctx| {
        validate_neutral_with_source_fidelity_for_decode(ctx, ir, source_fidelity)
    })
}

/// Validate a model and its source sidecar using the caller's resource policy.
pub fn validate_neutral_with_source_fidelity_for_decode(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    source_fidelity: &SourceFidelity,
) -> Result<ValidationReport, CodecError> {
    let index = crate::index::ModelIndex::build(ir);
    let mut report = validate_model_with_index(ctx, ir, &index, Scope::All)?;
    validate_annotations(
        ctx,
        &index,
        &source_fidelity.annotations,
        source_fidelity
            .retained_records()
            .keys()
            .map(crate::ids::UnknownId::as_str),
        &mut report.findings,
    )?;
    products::decode_set::check_file_digests(ir, source_fidelity, &mut report.findings);
    Ok(report)
}

#[cfg(test)]
mod tests {
    #[test]
    fn validation_finding_keeps_absent_identity_and_formatted_message() {
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let mut findings = Vec::new();
        for entity in [None, Some("test:model:point#missing")] {
            super::record_finding(
                &mut findings,
                crate::report::check::Check::ReferentialIntegrity,
                crate::report::Severity::Error,
                entity,
                crate::rule!("test.unresolved-reference", "unresolved reference {}", 7),
            );
        }
        assert_eq!(findings.len(), 2);
        assert_eq!(findings[0].entity, None);
        assert_eq!(
            findings[1].entity.as_deref(),
            Some("test:model:point#missing")
        );
        for finding in findings {
            assert_eq!(
                finding.check,
                crate::report::check::Check::ReferentialIntegrity
            );
            assert_eq!(finding.severity, crate::report::Severity::Error);
            assert_eq!(finding.message, "unresolved reference 7");
        }
        ctx.finish_session().unwrap();
    }
}

#[cfg(test)]
mod caller_policy_tests {
    use super::{validate_neutral_for_decode, validate_neutral_with_source_fidelity_for_decode};
    use crate::{CadIr, SourceFidelity};
    use cadmpeg_core::{
        decode::{DecodeArena, DecodeContext, DecodePolicy, ResourceDimension},
        CodecError,
    };

    #[test]
    fn neutral_and_source_validation_preserve_caller_depth_limit() {
        let arena = DecodeArena::new();
        let mut policy = DecodePolicy::service();
        policy.limits.max_recursion_depth = 0;
        for sidecar in [false, true] {
            let ctx = DecodeContext::for_loaded_input(&arena, &policy, 1_000_000)
                .expect("loaded context");
            let ir = CadIr::empty();
            let result = if sidecar {
                validate_neutral_with_source_fidelity_for_decode(
                    &ctx,
                    &ir,
                    &SourceFidelity::new(crate::hash::digest::Sha256Digest::digest(&[])),
                )
            } else {
                validate_neutral_for_decode(&ctx, &ir)
            };
            assert!(
                matches!(result, Err(CodecError::ResourceLimit(limit)) if limit.dimension == ResourceDimension::RecursionDepth && limit.limit == 0)
            );
        }
    }
}
