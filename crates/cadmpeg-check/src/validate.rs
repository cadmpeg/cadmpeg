// SPDX-License-Identifier: Apache-2.0
//! Structural and numeric validation for [`CadIr`].
//!
//! Validation checks identity and arena order, references, topology rings,
//! carrier reachability, annotations, native links, parameter
//! domains, payload integrity, tessellation, numeric bounds, and geometric
//! consistency (edge-curve endpoints and pcurve surface images against vertex
//! positions). It does not evaluate interior surface membership or solid
//! closure.

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::index::identities::IdentitySet;
use cadmpeg_ir::report::check::{Check, Finding, Ruled, ValidationCoverage, ValidationReport};
use cadmpeg_ir::report::Severity;
use cadmpeg_ir::source_fidelity::SourceFidelity;

/// Narrow admissibility predicates as documented `Check` subsets.
#[doc(hidden)]
pub mod admit;
pub use design::StateDependencies;
pub use pmi::PmiContexts;
mod annotations_native;
mod appearance_attributes;
mod carriers_parameterization;
pub(crate) mod design;
mod drawings;
pub(crate) mod evaluation_cycles;
mod geometry_consistency;
mod geometry_payloads;
mod identity_order;
mod json_walk;
mod native_links;
mod physics;
mod pmi;
mod point_clouds;
mod presentation;
pub(crate) mod process;
mod products;
mod referential_integrity;
pub(crate) use referential_integrity::{check_entity, SeenPairs};
mod tolerances;
mod topology;
mod views;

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

/// Whether `message` names the record `id`: holds it as a word of its own,
/// which punctuation can enclose.
fn message_names(message: &str, id: &str) -> bool {
    message.match_indices(id).any(|(at, _)| {
        let Some(after_start) = at.checked_add(id.len()) else {
            return false;
        };
        let (Some(before), Some(after)) = (message.get(..at), message.get(after_start..)) else {
            return false;
        };
        before
            .chars()
            .rev()
            .take_while(|next| !next.is_whitespace())
            .all(|next| "([{,;:'\"`".contains(next))
            && (after
                .chars()
                .take_while(|next| !next.is_whitespace())
                .all(|next| ")]},;:.'\"`".contains(next))
                || after.starts_with("'s "))
    })
}

#[derive(Default)]
struct OwnerFindings {
    by_owner: std::collections::HashMap<String, Vec<usize>>,
    seen: usize,
}

impl OwnerFindings {
    fn names(
        &mut self,
        findings: &[Finding],
        owner: &str,
        target: &str,
        accept: fn(&Finding) -> bool,
    ) -> bool {
        for (position, finding) in findings.iter().enumerate().skip(self.seen) {
            if !accept(finding) {
                continue;
            }
            if let Some(entity) = &finding.entity {
                self.by_owner
                    .entry(entity.clone())
                    .or_default()
                    .push(position);
            }
        }
        self.seen = findings.len();
        self.by_owner.get(owner).is_some_and(|positions| {
            positions
                .iter()
                .any(|&position| message_names(&findings[position].message, target))
        })
    }
}

/// Keys present in both `native_options` and `source_settings` of one record.
pub(super) fn shared_option_keys<'a>(
    native: &'a cadmpeg_ir::design::options::NativeOptions,
    settings: &'a cadmpeg_ir::design::options::NativeOptions,
) -> impl Iterator<Item = &'a str> {
    native
        .keys()
        .filter(|key| settings.contains_key(*key))
        .map(cadmpeg_ir::design::names::CodecName::as_str)
}

fn check_native_ref(
    ids: &cadmpeg_ir::index::ModelIndex<'_>,
    check: Check,
    rule: &cadmpeg_ir::report::check::RuleName,
    owner: &str,
    target: &str,
    findings: &mut Vec<Finding>,
) {
    if !ids.native_record_owns(target) {
        record_finding(
            findings,
            check,
            Severity::Error,
            Some(owner),
            Ruled {
                rule,
                message: format_args!("native_ref `{target}` does not resolve"),
            },
        );
    }
}

fn record_finding(
    findings: &mut Vec<Finding>,
    check: Check,
    severity: Severity,
    entity: Option<&str>,
    message: Ruled<'_>,
) {
    let entity = entity.map(str::to_owned);
    findings.push(Finding {
        entity,
        ..Finding::new(
            check,
            message.rule.clone(),
            severity,
            std::fmt::format(message.message),
        )
    });
}

pub(super) fn record_error(
    findings: &mut Vec<Finding>,
    check: Check,
    entity: &str,
    message: Ruled<'_>,
) {
    record_finding(findings, check, Severity::Error, Some(entity), message);
}

pub(super) fn record_warning(
    findings: &mut Vec<Finding>,
    check: Check,
    entity: &str,
    message: Ruled<'_>,
) {
    record_finding(findings, check, Severity::Warning, Some(entity), message);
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
        entity: Some(entity.to_owned()),
        ..Finding::new(
            check,
            message.rule.clone(),
            severity,
            std::fmt::format(message.message),
        )
    };
    for &id in related {
        if id != entity && !finding.related.iter().any(|previous| previous == id) {
            finding.related.push(id.to_owned());
        }
    }
    findings.push(finding);
}

#[derive(Clone, Copy)]
enum Scope<'r> {
    All,
    ErrorsOnly,
    Route(&'r admit::Admission),
    Verdict(&'r admit::Admission),
}

impl Scope<'_> {
    fn runs(self, families: &[&str]) -> bool {
        match self {
            Self::All | Self::ErrorsOnly => true,
            Self::Route(route) | Self::Verdict(route) => {
                families.iter().any(|family| route.lists_family(family))
            }
        }
    }

    fn errors_only(self) -> bool {
        matches!(self, Self::ErrorsOnly)
    }

    fn decided(self, findings: &[Finding]) -> bool {
        match self {
            Self::All | Self::ErrorsOnly | Self::Route(_) => false,
            Self::Verdict(route) => findings
                .iter()
                .any(|finding| finding.severity >= Severity::Error && route.admits(finding)),
        }
    }
}

#[cfg(test)]
type PassFn<'p> = Box<dyn Fn(&DecodeContext<'_>, &mut Vec<Finding>) -> Result<(), CodecError> + 'p>;

type SharedPassFn<'p> =
    Box<dyn Fn(&DecodeContext<'_>, &mut Vec<Finding>) -> Result<(), CodecError> + Sync + 'p>;

enum Work<'p> {
    Shared(SharedPassFn<'p>),
    #[cfg(test)]
    Local(PassFn<'p>),
}

struct Pass<'p> {
    families: &'static [&'static str],
    reads: Option<fn(&Finding) -> bool>,
    first: bool,
    work: Work<'p>,
}

impl<'p> Pass<'p> {
    fn new(
        families: &'static [&'static str],
        run: impl Fn(&DecodeContext<'_>, &mut Vec<Finding>) -> Result<(), CodecError> + Sync + 'p,
    ) -> Self {
        Self {
            families,
            reads: None,
            first: false,
            work: Work::Shared(Box::new(run)),
        }
    }

    fn plain(
        families: &'static [&'static str],
        run: impl Fn(&mut Vec<Finding>) + Sync + 'p,
    ) -> Self {
        Self::new(families, move |_, findings| {
            run(findings);
            Ok(())
        })
    }

    #[cfg(test)]
    fn local(
        families: &'static [&'static str],
        run: impl Fn(&DecodeContext<'_>, &mut Vec<Finding>) -> Result<(), CodecError> + 'p,
    ) -> Self {
        Self {
            families,
            reads: None,
            first: false,
            work: Work::Local(Box::new(run)),
        }
    }

    fn reading(self, reads: fn(&Finding) -> bool) -> Self {
        Self {
            reads: Some(reads),
            ..self
        }
    }

    fn first(self) -> Self {
        Self {
            first: true,
            ..self
        }
    }

    fn reads_any(&self, earlier: &[Finding]) -> bool {
        self.reads.is_some_and(|reads| earlier.iter().any(reads))
    }

    fn run(&self, ctx: &DecodeContext<'_>, findings: &mut Vec<Finding>) -> Result<(), CodecError> {
        match &self.work {
            Work::Shared(run) => run(ctx, findings),
            #[cfg(test)]
            Work::Local(run) => run(ctx, findings),
        }
    }
}

const TOPOLOGY_FAMILIES: &[&str] = &[
    "topology",
    "carriers_parameterization",
    "validate",
    "geometry_consistency",
    "eval",
];

fn reported_by(families: &[&str], finding: &Finding) -> bool {
    let rule = finding.rule.as_str();
    let family = rule.split_once('.').map_or(rule, |(family, _)| family);
    matches!(finding.check, Check::Design | Check::Process) || families.contains(&family)
}

type Detached = (
    Result<(), CodecError>,
    Vec<Finding>,
    cadmpeg_core::decode::DecodeTrace,
);

pub(super) fn run_detached(
    checkpoint: &cadmpeg_core::decode::DecodeCheckpoint,
    run: impl FnOnce(&DecodeContext<'_>, &mut Vec<Finding>) -> Result<(), CodecError>,
) -> Detached {
    let arena = DecodeArena::new();
    let ctx = checkpoint.resume(&arena);
    let mut findings = Vec::new();
    let result = run(&ctx, &mut findings);
    (result, findings, ctx.take_trace())
}

fn run_passes(
    ctx: &DecodeContext<'_>,
    scope: Scope<'_>,
    passes: Vec<Pass<'_>>,
    records: usize,
    findings: &mut Vec<Finding>,
) -> Result<(), CodecError> {
    let mut schedule = cadmpeg_core::parallelism::Schedule::default();
    schedule.workers = schedule
        .workers
        .min(WORKERS)
        .min(cadmpeg_core::parallelism());
    if records >= EAGER_RECORDS {
        schedule.serial_span = std::time::Duration::ZERO;
    }
    run_passes_on(ctx, scope, passes, findings, schedule)
}

const WORKERS: usize = 16;

const EAGER_RECORDS: usize = 4096;

fn record_count(ir: &CadIr) -> usize {
    cadmpeg_ir::document::arena_lengths(ir).iter().sum()
}

type RunMarker = (std::sync::Arc<std::sync::atomic::AtomicUsize>, usize);

thread_local! {
    static RUNNING: std::cell::RefCell<Option<RunMarker>> =
        const { std::cell::RefCell::new(None) };
}

struct Running(Option<RunMarker>);

impl Running {
    fn enter(marker: Option<RunMarker>) -> Self {
        Self(RUNNING.replace(marker))
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        RUNNING.set(self.0.take());
    }
}

fn superseded() -> bool {
    RUNNING.with(|running| {
        running
            .borrow()
            .as_ref()
            .is_some_and(|(decided, at)| decided.load(std::sync::atomic::Ordering::Relaxed) < *at)
    })
}

fn run_passes_on(
    ctx: &DecodeContext<'_>,
    scope: Scope<'_>,
    passes: Vec<Pass<'_>>,
    findings: &mut Vec<Finding>,
    schedule: cadmpeg_core::parallelism::Schedule,
) -> Result<(), CodecError> {
    let passes: Vec<Pass<'_>> = passes
        .into_iter()
        .filter(|pass| scope.runs(pass.families))
        .collect();
    let started = (!schedule.runs_serially()).then(std::time::Instant::now);
    let mut next = 0;
    while next < passes.len()
        && started.is_none_or(|started| started.elapsed() < schedule.serial_span)
    {
        if run_serial(ctx, scope, &passes[next], findings)? {
            return Ok(());
        }
        next = next
            .checked_add(1_usize)
            .ok_or_else(|| CodecError::malformed("validation pass index overflow"))?;
    }
    if next == passes.len() {
        return Ok(());
    }
    let rest = &passes[next..];
    let checkpoint = ctx.checkpoint();
    #[cfg(test)]
    let mut shared: Vec<(usize, bool, &SharedPassFn<'_>)> = rest
        .iter()
        .enumerate()
        .filter_map(|(at, pass)| match &pass.work {
            Work::Shared(run) => Some((at, pass.reads.is_some(), run)),
            Work::Local(_) => None,
        })
        .collect();
    #[cfg(not(test))]
    let mut shared: Vec<(usize, bool, &SharedPassFn<'_>)> = rest
        .iter()
        .enumerate()
        .map(|(at, pass)| {
            let Work::Shared(run) = &pass.work;
            (at, pass.reads.is_some(), run)
        })
        .collect();
    if !matches!(scope, Scope::Verdict(_)) {
        shared.sort_by_key(|&(at, _, _)| !rest[at].first);
    }
    let decided = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(usize::MAX));
    let taken = std::sync::atomic::AtomicUsize::new(0);
    let mut results: Vec<Option<Detached>> =
        std::iter::repeat_with(|| None).take(rest.len()).collect();
    let shared_results = std::sync::Mutex::new(Vec::new());
    #[cfg(test)]
    let cap = cadmpeg_ir::test_support::evaluation_work::EVALUATION_CAP.with(std::cell::Cell::get);
    let worker_fn = || {
        #[cfg(test)]
        let _restore_cap = EvaluationCapGuard::install(cap);
        let mut ran = Vec::new();
        loop {
            let slot = taken.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let Some(&(at, reads, run)) = shared.get(slot) else {
                break;
            };
            if at > decided.load(std::sync::atomic::Ordering::Relaxed) {
                continue;
            }
            let running = Running::enter(Some((std::sync::Arc::clone(&decided), at)));
            let detached = run_detached(&checkpoint, |ctx, findings| run(ctx, findings));
            drop(running);
            if detached.0.is_ok() && !reads && scope.decided(&detached.1) {
                decided.fetch_min(at, std::sync::atomic::Ordering::Relaxed);
            }
            ran.push((at, detached));
        }
        shared_results
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .append(&mut ran);
    };
    #[cfg(test)]
    let run_local_in_join = matches!(scope, Scope::Verdict(_));
    let helper_cap = shared
        .iter()
        .filter(|&&(at, _, _)| rest[at].first)
        .count()
        .max(2)
        .min(schedule.workers)
        .min(shared.len());
    cadmpeg_core::parallelism::join_pool(helper_cap, &worker_fn, || {
        #[cfg(test)]
        if run_local_in_join {
            for (at, pass) in rest.iter().enumerate() {
                if let Work::Local(run) = &pass.work {
                    if at < decided.load(std::sync::atomic::Ordering::Relaxed) {
                        results[at] = Some(run_detached(&checkpoint, |ctx, findings| {
                            run(ctx, findings)
                        }));
                    }
                }
            }
        }
        worker_fn();
    });
    for (at, detached) in shared_results
        .into_inner()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
    {
        results[at] = Some(detached);
    }
    for (at, result) in results.into_iter().enumerate() {
        match result {
            #[cfg(test)]
            None if matches!(rest[at].work, Work::Local(_)) && !run_local_in_join => {
                if run_serial(ctx, scope, &rest[at], findings)? {
                    return Ok(());
                }
            }
            Some(_) if rest[at].reads_any(findings) => {
                if run_serial(ctx, scope, &rest[at], findings)? {
                    return Ok(());
                }
            }
            Some((Ok(()), mut ran, trace)) if ctx.accept_trace(&trace) => {
                check_families(&rest[at], &ran);
                let decided = scope.decided(&ran);
                findings.append(&mut ran);
                if decided {
                    return Ok(());
                }
            }
            _ => {
                for pass in &rest[at..] {
                    if run_serial(ctx, scope, pass, findings)? {
                        break;
                    }
                }
                return Ok(());
            }
        }
    }
    Ok(())
}

fn run_serial(
    ctx: &DecodeContext<'_>,
    scope: Scope<'_>,
    pass: &Pass<'_>,
    findings: &mut Vec<Finding>,
) -> Result<bool, CodecError> {
    let start = findings.len();
    pass.run(ctx, findings)?;
    check_families(pass, &findings[start..]);
    Ok(scope.decided(&findings[start..]))
}

fn check_families(pass: &Pass<'_>, findings: &[Finding]) {
    debug_assert!(
        findings
            .iter()
            .all(|finding| reported_by(pass.families, finding)),
        "a validation pass reported a rule outside its families {:?}: {:?}",
        pass.families,
        findings
            .iter()
            .find(|finding| !reported_by(pass.families, finding))
    );
}

const STATE_READERS: &[&str] = &[
    "geometry_payloads",
    "referential_integrity",
    "products",
    "topology",
];

fn warm_shared(
    workers: usize,
    ids: &cadmpeg_ir::index::ModelIndex<'_>,
    scope: Scope<'_>,
    states: impl FnOnce(),
) {
    if workers < 2 {
        return;
    }
    ids.warm_identities();
    if scope.runs(STATE_READERS) {
        states();
    }
}

fn validate_model_findings_with_index<'ir>(
    ctx: &DecodeContext<'_>,
    ir: &'ir CadIr,
    ids: &cadmpeg_ir::index::ModelIndex<'ir>,
    scope: Scope<'_>,
) -> Result<Vec<Finding>, CodecError> {
    let _depth = ctx.enter_nested("IR neutral validation")?;
    let _running = Running::enter(None);
    ids.warm_geometry();

    let mut findings = Vec::new();
    let design_records = std::sync::Arc::new(cadmpeg_ir::queries::design::DesignRecords::new(ir));
    let state_records: std::sync::OnceLock<std::sync::Arc<design::states::States<'_>>> =
        std::sync::OnceLock::new();
    let states = || -> &std::sync::Arc<design::states::States<'_>> {
        debug_assert!(
            state_records.get().is_some() || RUNNING.with(|running| running.borrow().is_none()),
            "a parallel pass reads stored states that no family in STATE_READERS names"
        );
        state_records.get_or_init(|| std::sync::Arc::new(design::states::States::new(ir)))
    };
    warm_shared(cadmpeg_core::parallelism(), ids, scope, || {
        states();
    });
    let doc_records = std::sync::OnceLock::new();
    let appearance_findings = std::sync::OnceLock::new();
    let get_appearance_findings = || -> &Vec<Finding> {
        appearance_findings.get_or_init(|| {
            let mut found = Vec::new();
            appearance_attributes::check_appearance_attributes_with(
                ir,
                ids,
                &doc_records,
                &mut found,
            );
            found
        })
    };
    let file_keys = products::decode_set::file_keys(ir);

    let passes = vec![
        Pass::new(&["identity_order", "products"], |_, findings| {
            check_identity_and_order(ids, &file_keys, findings)
        }),
        Pass::plain(&["topology"], |findings| {
            check_tolerances(ir, findings);
        }),
        Pass::plain(&["topology"], |findings| {
            topology::check_non_entity_references(ir, ids, findings);
        })
        .first(),
        Pass::plain(&["topology"], |findings| {
            check_procedural_owners(ir, findings);
        }),
        Pass::plain(&["evaluation_cycles"], |findings| {
            check_evaluation_cycles(ir, ids, findings);
        })
        .first(),
        Pass::plain(&["pmi"], |findings| {
            check_pmi(ids, &design_records, findings);
        }),
        Pass::new(TOPOLOGY_FAMILIES, |ctx, findings| {
            let defaults = cadmpeg_core::parallelism::Schedule::default();
            let nested_schedule = cadmpeg_core::parallelism::Schedule {
                workers: cadmpeg_core::parallelism(),
                serial_span: if record_count(ir) >= EAGER_RECORDS {
                    std::time::Duration::ZERO
                } else {
                    defaults.serial_span
                },
            };
            check_topology_rules(
                ctx,
                ids,
                ids.native_view(),
                !scope.errors_only(),
                scope,
                Some(nested_schedule),
                findings,
            )
        })
        .first(),
        Pass::plain(&["annotations_native"], |findings| {
            check_native_links(ids.native_view(), ids, findings);
        }),
        Pass::plain(&["geometry_payloads"], |findings| {
            geometry_payloads::check_tessellations_with(ids, states(), findings);
        }),
        Pass::plain(&["products"], |findings| {
            products::check_products_with(ids, &design_records, findings);
        }),
        Pass::plain(&["physics"], |findings| {
            physics::check_physics(ids, findings);
        }),
        Pass::plain(&["point_clouds"], |findings| {
            point_clouds::check_point_clouds(ir, findings);
        }),
        Pass::plain(&["saved_views"], |findings| {
            views::check_saved_views(ir, findings);
        }),
        Pass::plain(&["presentation"], |findings| {
            check_presentation(ids, findings);
        }),
        Pass::plain(&["appearance_attributes"], |findings| {
            findings.extend(get_appearance_findings().iter().cloned());
        }),
        Pass::plain(&["native_links"], |findings| {
            native_links::check_native_links(ir, ids, findings);
        }),
        Pass::plain(&["drawings"], |findings| {
            drawings::check_drawings(ids, findings);
        }),
        Pass::new(&["referential_integrity", "topology"], |ctx, findings| {
            referential_integrity::check_typed_references_sync_with(
                ctx,
                ir,
                ids,
                || &**states(),
                findings,
            )
        })
        .reading(|finding| finding.check == Check::ReferentialIntegrity)
        .first(),
        Pass::new(&["products"], |ctx, findings| {
            let matchers = design::matching::Matchers::shared(std::sync::Arc::clone(states()));
            if !scope.runs(&["appearance_attributes"]) {
                return process::check_design_and_process_with(
                    ctx,
                    std::sync::Arc::clone(&design_records),
                    ids,
                    &matchers,
                    findings,
                );
            }
            let earlier_design: Vec<Finding> = get_appearance_findings()
                .iter()
                .filter(|finding| finding.check == Check::Design)
                .cloned()
                .collect();
            if earlier_design.is_empty() {
                return process::check_design_and_process_with(
                    ctx,
                    std::sync::Arc::clone(&design_records),
                    ids,
                    &matchers,
                    findings,
                );
            }
            let seeded = earlier_design.len();
            let mut combined = earlier_design;
            let result = process::check_design_and_process_with(
                ctx,
                std::sync::Arc::clone(&design_records),
                ids,
                &matchers,
                &mut combined,
            );
            findings.extend(combined.drain(seeded..));
            result
        })
        .first(),
    ];
    run_passes(ctx, scope, passes, record_count(ir), &mut findings)?;
    Ok(findings)
}

fn validate_model_with_index<'ir>(
    ctx: &DecodeContext<'_>,
    ir: &'ir CadIr,
    ids: &cadmpeg_ir::index::ModelIndex<'ir>,
    scope: Scope<'_>,
) -> Result<ValidationReport, CodecError> {
    let findings = validate_model_findings_with_index(ctx, ir, ids, scope)?;

    Ok(ValidationReport {
        entity_counts: cadmpeg_ir::document::census::count(ids.native_view()),
        findings,
        ..ValidationReport::new(ValidationCoverage::for_document(ir))
    })
}

fn check_topology_rules(
    ctx: &DecodeContext<'_>,
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    reach: cadmpeg_ir::document::native_view::NativeView<'_>,
    caches: bool,
    scope: Scope<'_>,
    schedule: Option<cadmpeg_core::parallelism::Schedule>,
    findings: &mut Vec<Finding>,
) -> Result<(), CodecError> {
    let ir = index.ir();
    let item_workers = schedule
        .is_some_and(cadmpeg_core::parallelism::Schedule::runs_serially)
        .then_some(1);
    let passes = vec![
        Pass::new(&["topology"], move |_, findings| {
            check_coedge_pairing(ir, findings, item_workers)
        })
        .first(),
        Pass::plain(&["topology"], move |findings| {
            check_child_list_reciprocity(ir, findings, item_workers);
        })
        .first(),
        Pass::plain(&["topology"], move |findings| {
            check_closed_edges(ir, findings);
        }),
        Pass::plain(&["topology"], move |findings| {
            check_shell_connectivity(index, findings);
        })
        .first(),
        Pass::plain(&["topology"], move |findings| {
            check_loopless_faces(index, findings);
        }),
        Pass::plain(&["topology"], move |findings| {
            check_solid_edge_uses(index, findings, item_workers);
        })
        .first(),
        Pass::plain(&["topology"], move |findings| {
            if !scope.errors_only() {
                check_partial_topology(ir, findings);
            }
        }),
        Pass::plain(&["topology"], move |findings| {
            check_wire_topology(ir, findings, item_workers);
        })
        .first(),
        Pass::new(
            &["carriers_parameterization", "validate"],
            move |ctx, findings| {
                if reach.ir.fragment {
                    record_finding(findings, Check::FragmentSkipped, Severity::Info, None,
                    cadmpeg_ir::rule!("validate.skipped-carrier-reachability-document-wide-ownership", "skipped carrier_reachability: document-wide ownership requires a complete document"));
                    Ok(())
                } else {
                    check_carrier_reachability(ctx, reach, &ir.geometry, findings)
                }
            },
        )
        .first(),
        Pass::new(&["carriers_parameterization"], move |ctx, findings| {
            check_parameter_domains(ctx, index, findings)
        })
        .first(),
        Pass::plain(&["geometry_consistency"], move |findings| {
            check_surface_curve_fit_home(ir, findings);
        }),
        Pass::new(&["geometry_consistency"], move |ctx, findings| {
            check_edge_endpoint_consistency(ctx, index, findings, item_workers)
        })
        .first(),
        Pass::new(&["geometry_consistency", "eval"], move |ctx, findings| {
            let evaluations = cadmpeg_ir::eval::admission::ModelEvaluationPass::new();
            check_pcurve_surface_consistency(ctx, index, &evaluations, findings, item_workers)?;
            if caches && !superseded() {
                check_procedural_support_consistency(ctx, index, &evaluations, findings)?;
            }
            if !scope.errors_only() {
                evaluations.report(findings);
            }
            Ok(())
        })
        .first(),
        Pass::plain(&["topology"], move |findings| {
            check_topology_tolerances(ir, findings);
        }),
        Pass::plain(&["topology"], move |findings| {
            check_subdivision_schemes(&ir.geometry, findings);
        }),
    ];
    match schedule {
        Some(schedule) => run_passes_on(ctx, scope, passes, findings, schedule),
        None => run_passes(ctx, scope, passes, record_count(ir), findings),
    }
}

#[cfg(test)]
struct EvaluationCapGuard(Option<usize>);

#[cfg(test)]
impl EvaluationCapGuard {
    fn install(cap: Option<usize>) -> Self {
        Self(
            cadmpeg_ir::test_support::evaluation_work::EVALUATION_CAP
                .with(|slot| slot.replace(cap)),
        )
    }
}

#[cfg(test)]
impl Drop for EvaluationCapGuard {
    fn drop(&mut self) {
        cadmpeg_ir::test_support::evaluation_work::EVALUATION_CAP.with(|slot| slot.set(self.0));
    }
}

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

fn standalone_validation(
    validate: impl FnOnce(&DecodeContext<'_>) -> Result<ValidationReport, CodecError>,
) -> Result<ValidationReport, CodecError> {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::default())?;
    let report = validate(&ctx)?;
    ctx.finish_session()?;
    Ok(report)
}

fn validate_with_annotations<'a, 's>(
    ctx: &DecodeContext<'_>,
    ids: &cadmpeg_ir::index::ModelIndex<'a>,
    annotations: &cadmpeg_ir::annotations::Annotations,
    additional: impl IntoIterator<Item = &'s str>,
    model: impl FnOnce(&DecodeContext<'_>) -> Result<ValidationReport, CodecError>,
) -> Result<ValidationReport, CodecError> {
    let mut staged: Vec<&str> = additional.into_iter().collect();
    staged.sort_unstable();
    let all_ids = IndexWithStaged { index: ids, staged };
    if record_count(ids.ir()) >= EAGER_RECORDS && cadmpeg_core::parallelism() > 1 {
        ids.warm_identities();
        let checkpoint = ctx.checkpoint();
        let ann_out = std::sync::Mutex::new(None);
        let ann_task = || {
            let detached = run_detached(&checkpoint, |ann_ctx, findings| {
                check_annotations(ann_ctx, ids.native_view(), annotations, &all_ids, findings)
            });
            *ann_out
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(detached);
        };
        let mut report = cadmpeg_core::parallelism::join_pool(1, &ann_task, || model(ctx))?;
        if let Some((Ok(()), mut ann_findings, trace)) = ann_out
            .into_inner()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
        {
            if ctx.accept_trace(&trace) {
                report.findings.append(&mut ann_findings);
                return Ok(report);
            }
        }
        check_annotations(
            ctx,
            ids.native_view(),
            annotations,
            &all_ids,
            &mut report.findings,
        )?;
        return Ok(report);
    }
    let mut report = model(ctx)?;
    check_annotations(
        ctx,
        ids.native_view(),
        annotations,
        &all_ids,
        &mut report.findings,
    )?;
    Ok(report)
}

fn validate_annotations<'a, 's>(
    ctx: &DecodeContext<'_>,
    ids: &cadmpeg_ir::index::ModelIndex<'a>,
    annotations: &cadmpeg_ir::annotations::Annotations,
    additional: impl IntoIterator<Item = &'s str>,
    findings: &mut Vec<Finding>,
) -> Result<(), CodecError> {
    let mut staged: Vec<&str> = additional.into_iter().collect();
    staged.sort_unstable();
    let all_ids = IndexWithStaged { index: ids, staged };
    check_annotations(ctx, ids.native_view(), annotations, &all_ids, findings)
}

struct IndexWithStaged<'i, 'a, 's> {
    index: &'i cadmpeg_ir::index::ModelIndex<'a>,
    staged: Vec<&'s str>,
}

impl IdentitySet for IndexWithStaged<'_, '_, '_> {
    fn contains(&self, id: &str) -> bool {
        IdentitySet::contains(self.index, id) || self.staged.binary_search(&id).is_ok()
    }
}

fn validate_model_with_annotations(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    annotations: &cadmpeg_ir::annotations::Annotations,
    scope: Scope<'_>,
) -> Result<ValidationReport, CodecError> {
    let index = cadmpeg_ir::index::ModelIndex::build(ir);
    validate_with_annotations(ctx, &index, annotations, std::iter::empty(), |ctx| {
        validate_model_with_index(ctx, ir, &index, scope)
    })
}

/// Validate while treating staged retained-record identities as native entities.
pub fn validate_neutral_with_additional_native_identities<'a>(
    ir: &'a CadIr,
    additional: impl IntoIterator<Item = &'a str>,
) -> Result<ValidationReport, CodecError> {
    standalone_validation(|ctx| {
        let index =
            cadmpeg_ir::index::ModelIndex::with_additional_native_identities(ir, additional);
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
    let index = cadmpeg_ir::index::ModelIndex::build(ir);
    if cadmpeg_core::parallelism() > 1 {
        index.warm_geometry();
    }
    validate_neutral_with_index_for_decode(ctx, ir, &index)
}

/// Validate a neutral model for error-severity findings only using the caller's
/// resource policy, skipping warning/info-only passes, coverage synthesis, and
/// native-arena census counts.
pub fn validate_neutral_errors_for_decode(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
) -> Result<Vec<Finding>, CodecError> {
    let index = cadmpeg_ir::index::ModelIndex::build(ir);
    if cadmpeg_core::parallelism() > 1 {
        index.warm_geometry();
    }
    let mut findings = validate_model_findings_with_index(ctx, ir, &index, Scope::ErrorsOnly)?;
    findings.retain(|finding| finding.severity >= Severity::Error);
    Ok(findings)
}

/// Validate a neutral model using the caller's resource policy and a prebuilt
/// index constructed with [`cadmpeg_ir::index::ModelIndex::build`] for `ir`.
pub fn validate_neutral_with_index_for_decode<'a>(
    ctx: &DecodeContext<'_>,
    ir: &'a CadIr,
    index: &cadmpeg_ir::index::ModelIndex<'a>,
) -> Result<ValidationReport, CodecError> {
    validate_model_with_index(ctx, ir, index, Scope::All)
}

/// Validate an application-owned model together with borrowed annotations.
pub fn validate_neutral_with_annotations(
    ir: &CadIr,
    annotations: &cadmpeg_ir::annotations::Annotations,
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
    let index = cadmpeg_ir::index::ModelIndex::build(ir);
    validate_neutral_with_source_fidelity_and_index_for_decode(ctx, ir, source_fidelity, &index)
}

/// Validate a model and its source sidecar using the caller's resource policy
/// and a prebuilt index constructed with [`cadmpeg_ir::index::ModelIndex::build`]
/// for `ir`.
pub fn validate_neutral_with_source_fidelity_and_index_for_decode<'a>(
    ctx: &DecodeContext<'_>,
    ir: &'a CadIr,
    source_fidelity: &SourceFidelity,
    index: &cadmpeg_ir::index::ModelIndex<'a>,
) -> Result<ValidationReport, CodecError> {
    let mut report = validate_with_annotations(
        ctx,
        index,
        &source_fidelity.annotations,
        source_fidelity
            .retained_records()
            .keys()
            .map(cadmpeg_ir::ids::UnknownId::as_str),
        |ctx| validate_model_with_index(ctx, ir, index, Scope::All),
    )?;
    products::decode_set::check_file_digests(ir, source_fidelity, &mut report.findings);
    Ok(report)
}

#[cfg(test)]
mod caller_policy_tests {
    use super::{validate_neutral_for_decode, validate_neutral_with_source_fidelity_for_decode};
    use cadmpeg_core::{
        decode::{DecodeArena, DecodeContext, DecodePolicy, ResourceDimension},
        CodecError,
    };
    use cadmpeg_ir::{CadIr, SourceFidelity};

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
                    &SourceFidelity::new(cadmpeg_ir::hash::digest::Sha256Digest::digest(&[])),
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

#[cfg(test)]
mod pass_tests {
    use super::{run_passes_on, Pass, Scope};
    use crate::validate::admit::Admission;
    use cadmpeg_core::decode::test_support::ResourceUsage;
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    use cadmpeg_core::parallelism::Schedule;
    use cadmpeg_core::CodecError;
    use cadmpeg_ir::report::check::{Check, Finding};
    use cadmpeg_ir::report::Severity;
    use std::time::Duration;

    const PASSES: u64 = 12;

    fn passes() -> Vec<Pass<'static>> {
        (0..PASSES)
            .map(|at| {
                let reads = at == 5 || at == 8;
                let run = move |ctx: &DecodeContext<'_>, findings: &mut Vec<Finding>| {
                    ctx.charge_entities(10, "test validation pass")?;
                    let message = if reads {
                        format!("pass {at} after {}", findings.len())
                    } else {
                        format!("pass {at}")
                    };
                    super::record_finding(
                        findings,
                        Check::ReferentialIntegrity,
                        if at == 3 {
                            Severity::Error
                        } else {
                            Severity::Info
                        },
                        Some(&format!("test:model:point#{at}")),
                        cadmpeg_ir::rule!("test.pass", "{message}"),
                    );
                    Ok(())
                };
                let pass = if at == 5 {
                    Pass::local(&["test"], run)
                } else {
                    Pass::new(&["test"], run)
                };
                let pass = if reads {
                    pass.reading(|finding| finding.check == Check::ReferentialIntegrity)
                } else {
                    pass
                };
                if at == 8 || at == 10 {
                    pass.first()
                } else {
                    pass
                }
            })
            .collect()
    }

    fn run(
        scope: Scope<'_>,
        max_entities: u64,
        schedule: Schedule,
    ) -> (Result<(), CodecError>, Vec<Finding>, ResourceUsage) {
        let arena = DecodeArena::new();
        let mut policy = DecodePolicy::service();
        policy.limits.max_entities = max_entities;
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
        let mut findings = Vec::new();
        let result = run_passes_on(&ctx, scope, passes(), &mut findings, schedule);
        (result, findings, ctx.usage())
    }

    #[test]
    fn shared_states_are_built_before_parallel_passes() {
        const PHYSICS: &[cadmpeg_ir::report::check::RuleName] =
            &[cadmpeg_ir::rule_name!("physics.collider-primitive-invalid")];
        const PRODUCTS: &[cadmpeg_ir::report::check::RuleName] = &[cadmpeg_ir::rule_name!(
            "products.product-definition-places-itself"
        )];
        let ir = cadmpeg_ir::CadIr::empty();
        let index = cadmpeg_ir::index::ModelIndex::build(&ir);
        for (workers, what, scope, expected) in [
            (4, "all", Scope::All, 1),
            (
                4,
                "products",
                Scope::Route(&Admission::new(PRODUCTS, false)),
                1,
            ),
            (
                4,
                "physics",
                Scope::Route(&Admission::new(PHYSICS, false)),
                0,
            ),
            (1, "all", Scope::All, 0),
        ] {
            let mut built = 0;
            super::warm_shared(workers, &index, scope, || built += 1);
            assert_eq!(built, expected, "{workers} workers, {what}");
        }
    }

    #[test]
    fn a_validation_inside_a_pass_runs_apart_from_the_outer_run() {
        let ir = cadmpeg_ir::test_support::design::document();
        let expected = super::validate_neutral(&ir).unwrap().findings;
        let schedule = Schedule {
            serial_span: Duration::ZERO,
            workers: 4,
        };
        let inner = std::sync::Mutex::new(None);
        let position = || super::RUNNING.with_borrow(|running| running.as_ref().map(|(_, at)| *at));
        let passes = vec![
            Pass::plain(&["test"], |_| {}),
            Pass::plain(&["test"], |_| {
                let before = position();
                let report = super::validate_neutral(&ir);
                *inner.lock().unwrap() = Some((before, report, position()));
            }),
        ];
        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
        run_passes_on(&ctx, Scope::All, passes, &mut Vec::new(), schedule).unwrap();
        let (before, report, after) = inner.into_inner().unwrap().unwrap();
        assert_eq!(before, Some(1));
        assert_eq!(report.unwrap().findings, expected);
        assert_eq!(after, before);
        assert_eq!(position(), None);
    }

    #[test]
    fn a_panic_in_a_run_restores_the_marker_before_it() {
        let marker = |at| Some((std::sync::Arc::default(), at));
        let position = || super::RUNNING.with_borrow(|running| running.as_ref().map(|(_, at)| *at));
        let outer = super::Running::enter(marker(1));
        let caught = std::panic::catch_unwind(|| {
            let _inner = super::Running::enter(marker(2));
            panic!("a pass panicked");
        });
        assert!(caught.is_err());
        assert_eq!(position(), Some(1));
        drop(outer);
        assert_eq!(position(), None);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn validation_of_several_scopes_always_returns() {
        const CHILD: &str = "CADMPEG_TEST_VALIDATE_SCOPES";
        const ROUNDS: usize = 200;
        const LIMIT: Duration = Duration::from_secs(120);
        if std::env::var_os(CHILD).is_some() {
            let mut ir = cadmpeg_ir::test_support::design::document();
            let scope = ir.design.scopes[0].clone();
            ir.design.scopes.extend(vec![scope; 63]);
            let point = ir.geometry.points[0].clone();
            ir.geometry
                .points
                .extend((0..super::EAGER_RECORDS).map(|at| {
                    let mut point = point.clone();
                    point.id = cadmpeg_ir::test_support::design::id("point", &at.to_string());
                    point
                }));
            for _ in 0..ROUNDS {
                let arena = DecodeArena::new();
                let policy = DecodePolicy::default();
                let ctx = DecodeContext::for_loaded_input(&arena, &policy, 1_000_000).unwrap();
                super::validate_neutral_for_decode(&ctx, &ir).unwrap();
            }
            return;
        }
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "validate::pass_tests::validation_of_several_scopes_always_returns",
            ])
            .env(CHILD, "1")
            .env(cadmpeg_core::parallelism::THREADS_ENV, "32")
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let started = std::time::Instant::now();
        let status = loop {
            if let Some(status) = child.try_wait().unwrap() {
                break Some(status);
            }
            if started.elapsed() > LIMIT {
                child.kill().unwrap();
                child.wait().unwrap();
                break None;
            }
            std::thread::sleep(Duration::from_millis(50));
        };
        let status = status.expect("validation did not return: its passes wait for each other");
        assert!(status.success(), "{status}");
    }

    #[test]
    fn parallel_passes_match_the_serial_run() {
        const RULES: &[cadmpeg_ir::report::check::RuleName] =
            &[cadmpeg_ir::rule_name!("test.pass")];
        const ROUTE: &Admission = &Admission::new(RULES, false);
        let serial = Schedule {
            serial_span: Duration::ZERO,
            workers: 1,
        };
        let parallel = Schedule {
            serial_span: Duration::ZERO,
            workers: 4,
        };
        for scope in [Scope::All, Scope::Verdict(ROUTE)] {
            for max_entities in [10 * PASSES, 55] {
                let (serial_result, serial_findings, serial_usage) =
                    run(scope, max_entities, serial);
                let (parallel_result, parallel_findings, parallel_usage) =
                    run(scope, max_entities, parallel);
                assert_eq!(format!("{serial_result:?}"), format!("{parallel_result:?}"));
                assert_eq!(serial_findings, parallel_findings);
                assert_eq!(serial_usage, parallel_usage);
            }
        }
        let (result, findings, _) = run(Scope::All, 55, serial);
        assert!(matches!(result, Err(CodecError::ResourceLimit(_))));
        assert_eq!(findings.len(), 5);
        let (result, findings, _) = run(Scope::Verdict(ROUTE), 10 * PASSES, parallel);
        assert!(result.is_ok());
        assert_eq!(findings.len(), 4, "a verdict stops after the deciding pass");
    }
}
