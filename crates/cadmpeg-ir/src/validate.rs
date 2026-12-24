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
    check::{Check, Finding, Ruled, ValidationCoverage, ValidationReport},
    Severity,
};
use crate::source_fidelity::SourceFidelity;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_core::CodecError;
use std::collections::BTreeMap;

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

/// The records by identity. A repeated identity keeps its first record.
fn by_id<'a, T>(records: &'a [T], id: impl Fn(&'a T) -> &'a str) -> BTreeMap<&'a str, &'a T> {
    let mut index = BTreeMap::new();
    for record in records {
        index.entry(id(record)).or_insert(record);
    }
    index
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
#[cfg(test)]
type PassFn<'p> = Box<dyn Fn(&DecodeContext<'_>, &mut Vec<Finding>) -> Result<(), CodecError> + 'p>;

/// The work of a pass that may run on a worker thread.
type SharedPassFn<'p> =
    Box<dyn Fn(&DecodeContext<'_>, &mut Vec<Finding>) -> Result<(), CodecError> + Sync + 'p>;

/// Where a pass may run.
enum Work<'p> {
    /// On any thread.
    Shared(SharedPassFn<'p>),
    /// On the calling thread only.
    #[cfg(test)]
    Local(PassFn<'p>),
}

/// One validation pass, the rule families of the findings it reports
/// outside the design and process layers, the earlier passes' findings
/// it reads, and whether workers start it before the passes ahead of it.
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

    /// A pass that charges nothing and cannot fail.
    fn plain(
        families: &'static [&'static str],
        run: impl Fn(&mut Vec<Finding>) + Sync + 'p,
    ) -> Self {
        Self::new(families, move |_, findings| {
            run(findings);
            Ok(())
        })
    }

    /// A pass that runs on the calling thread.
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

    /// This pass, reading the findings of earlier passes that `reads`
    /// selects.
    fn reading(self, reads: fn(&Finding) -> bool) -> Self {
        Self {
            reads: Some(reads),
            ..self
        }
    }

    /// This pass, which workers start before the passes ahead of it outside
    /// a verdict scope: it takes longest, so the run ends soonest when it
    /// starts first. Its findings keep their place in pass order.
    fn first(self) -> Self {
        Self {
            first: true,
            ..self
        }
    }

    /// Whether this pass reads one of `earlier`.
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

/// A pass run on its own context: its result, findings, and charges.
type Detached = (
    Result<(), CodecError>,
    Vec<Finding>,
    cadmpeg_core::decode::DecodeTrace,
);

fn run_detached(
    checkpoint: &cadmpeg_core::decode::DecodeCheckpoint,
    run: impl FnOnce(&DecodeContext<'_>, &mut Vec<Finding>) -> Result<(), CodecError>,
) -> Detached {
    let arena = DecodeArena::new();
    let ctx = checkpoint.resume(&arena);
    let mut findings = Vec::new();
    let result = run(&ctx, &mut findings);
    (result, findings, ctx.take_trace())
}

/// Run `passes` into `findings` as `scope` selects them, with the findings,
/// charges and refusals of running them in order on `ctx`.
///
/// Passes start on `ctx` in order. Once the first have run for the serial
/// span of [`Schedule`](cadmpeg_core::parallelism::Schedule), the rest run
/// at once on worker threads, each on a context resumed from one checkpoint,
/// and `ctx` accepts their charges in pass order. From the first pass that
/// failed or whose charges `ctx` refuses, the passes run again on `ctx` in
/// order, which reproduces the serial refusal. A pass that reads findings
/// of earlier passes runs again on `ctx` when one of them reported such a
/// finding.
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

/// The most worker threads one run of passes starts. One pass bounds a run's
/// wall time, so more workers would only hold more passes' working memory at
/// once.
const WORKERS: usize = 16;

/// The records of a document from which its passes start on worker threads
/// without a serial span. The first pass of a larger document runs past the
/// span on its own; the passes of a smaller one together take about as long.
const EAGER_RECORDS: usize = 4096;

/// The number of records of `ir`'s model arenas.
fn record_count(ir: &CadIr) -> usize {
    crate::document::arena_lengths(ir).iter().sum()
}

/// The verdict of the run whose pass a thread runs, and that pass's position
/// in the run.
type RunMarker = (std::sync::Arc<std::sync::atomic::AtomicUsize>, usize);

thread_local! {
    static RUNNING: std::cell::RefCell<Option<RunMarker>> =
        const { std::cell::RefCell::new(None) };
}

/// The marker of this thread for as long as the guard lives; the marker
/// before it returns on drop.
///
/// A worker that waits for a nested parallel call may take work of another
/// run meanwhile, on the stack of the pass that waits. Work that may start
/// there and reads the marker starts under a marker of its own run, or none.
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

/// Whether the pass running on this thread can no longer change its run's
/// result: an earlier pass of the run decided its scope, so the run never
/// reads this pass's findings.
fn superseded() -> bool {
    RUNNING.with(|running| {
        running
            .borrow()
            .as_ref()
            .is_some_and(|(decided, at)| decided.load(std::sync::atomic::Ordering::Relaxed) < *at)
    })
}

/// [`run_passes`] on `schedule`.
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
        next += 1;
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
    // A verdict run skips the passes not yet started once one decides it,
    // so there the workers start passes in order.
    if !matches!(scope, Scope::Verdict(_)) {
        shared.sort_by_key(|&(at, _, _)| !rest[at].first);
    }
    // The first pass whose own findings decide `scope`: later passes not yet
    // started need not run.
    let decided = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(usize::MAX));
    let taken = std::sync::atomic::AtomicUsize::new(0);
    let mut results: Vec<Option<Detached>> =
        std::iter::repeat_with(|| None).take(rest.len()).collect();
    let shared_results = std::sync::Mutex::new(Vec::new());
    #[cfg(test)]
    let cap = crate::test_support::evaluation_work::EVALUATION_CAP.with(std::cell::Cell::get);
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
            // A pass that reads earlier findings ran without them.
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

/// Run `pass` on `ctx` into `findings`; whether its findings decide `scope`.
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

/// The rule families of the passes that read stored states.
const STATE_READERS: &[&str] = &["geometry_payloads", "referential_integrity", "products"];

/// Builds what the passes that `scope` selects share and what is itself built
/// in parallel, before any pass runs on a worker.
///
/// A worker that waits for a nested parallel call may take another pass
/// meanwhile. Were the call made inside a [`std::sync::OnceLock`], a pass that
/// needs the same value would wait for its own thread, and the run would never
/// end.
fn warm_shared(
    workers: usize,
    ids: &crate::index::ModelIndex<'_>,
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

fn validate_model_with_index<'ir>(
    ctx: &DecodeContext<'_>,
    ir: &'ir CadIr,
    ids: &crate::index::ModelIndex<'ir>,
    scope: Scope<'_>,
) -> Result<ValidationReport, CodecError> {
    let _depth = ctx.enter_nested("IR neutral validation")?;
    let _running = Running::enter(None);
    ids.warm_geometry();

    let mut findings = Vec::new();
    let design_records = std::sync::Arc::new(design::records::DesignRecords::new(ir));
    // Built once for the passes that read stored states.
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
        })
        .first(),
        Pass::plain(&["topology"], |findings| {
            check_procedural_owners(ir, findings);
        }),
        Pass::new(&["evaluation_cycles"], |ctx, findings| {
            check_evaluation_cycles(ctx, ir, ids, findings)
        })
        .first(),
        Pass::plain(&["pmi"], |findings| {
            check_pmi(ir, findings);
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
                true,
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
            findings.extend(get_appearance_findings().iter().cloned());
        }),
        Pass::plain(&["native_links"], |findings| {
            native_links::check_native_links(ir, ids, findings);
        }),
        Pass::plain(&["drawings"], |findings| {
            drawings::check_drawings(ir, ids, findings);
        }),
        // A typed reference that an earlier referential-integrity finding of
        // its owner names is not reported again.
        Pass::new(&["referential_integrity"], |ctx, findings| {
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

    Ok(ValidationReport {
        coverage: ValidationCoverage::for_document(ir),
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
            check_shell_connectivity(index, findings, item_workers);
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
            check_partial_topology(ir, findings);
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
                    crate::rule!("validate.skipped-carrier-reachability-document-wide-ownership", "skipped carrier_reachability: document-wide ownership requires a complete document"));
                    Ok(())
                } else {
                    check_carrier_reachability(ctx, reach, &ir.geometry, findings)
                }
            },
        )
        .first(),
        Pass::new(&["carriers_parameterization"], move |ctx, findings| {
            check_parameter_domains(ctx, ir, findings)
        })
        .first(),
        Pass::plain(&["geometry_consistency"], move |findings| {
            check_surface_curve_fit_home(ir, findings);
        }),
        Pass::new(&["geometry_consistency"], move |ctx, findings| {
            check_edge_endpoint_consistency(ctx, index, findings, item_workers)
        })
        .first(),
        // The pcurve and procedural support comparisons share one allowance
        // of model evaluations.
        Pass::new(&["geometry_consistency", "eval"], move |ctx, findings| {
            let evaluations = crate::eval::admission::ModelEvaluationPass::new();
            check_pcurve_surface_consistency(ctx, index, &evaluations, findings, item_workers)?;
            if caches && !superseded() {
                check_procedural_support_consistency(ctx, index, &evaluations, findings)?;
            }
            evaluations.report(findings);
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
        Self(crate::test_support::evaluation_work::EVALUATION_CAP.with(|slot| slot.replace(cap)))
    }
}

#[cfg(test)]
impl Drop for EvaluationCapGuard {
    fn drop(&mut self) {
        crate::test_support::evaluation_work::EVALUATION_CAP.with(|slot| slot.set(self.0));
    }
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

/// `model`'s report, then the findings of the annotation keys of
/// `annotations` and the identities of `ids` and `additional`, with the
/// findings, charges and refusals of running them in that order on `ctx`.
///
/// The annotation checks of a document of [`EAGER_RECORDS`] or more records
/// start at once on a worker thread, on a context resumed from a checkpoint
/// of `ctx`, and `ctx` accepts their charges after `model`'s. Where it
/// refuses them, or the checks failed, they run again on `ctx`.
fn validate_with_annotations<'a, 's>(
    ctx: &DecodeContext<'_>,
    ids: &crate::index::ModelIndex<'a>,
    annotations: &crate::annotations::Annotations,
    additional: impl IntoIterator<Item = &'s str>,
    model: impl FnOnce(&DecodeContext<'_>) -> Result<ValidationReport, CodecError>,
) -> Result<ValidationReport, CodecError> {
    let mut staged: Vec<&str> = additional.into_iter().collect();
    staged.sort_unstable();
    let all_ids = IndexWithStaged { index: ids, staged };
    if record_count(ids.ir()) >= EAGER_RECORDS && cadmpeg_core::parallelism() > 1 {
        // The annotation task and the model's own warm-up both read the
        // universe; see [`warm_shared`].
        ids.warm_identities();
        let checkpoint = ctx.checkpoint();
        let ann_out = std::sync::Mutex::new(None);
        let ann_task = || {
            let arena = DecodeArena::new();
            let ann_ctx = checkpoint.resume(&arena);
            let mut findings = Vec::new();
            let result = check_annotations(
                &ann_ctx,
                ids.native_view(),
                annotations,
                &all_ids,
                &mut findings,
            );
            *ann_out
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) =
                Some((result, findings, ann_ctx.take_trace()));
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
    ids: &crate::index::ModelIndex<'a>,
    annotations: &crate::annotations::Annotations,
    additional: impl IntoIterator<Item = &'s str>,
    findings: &mut Vec<Finding>,
) -> Result<(), CodecError> {
    let mut staged: Vec<&str> = additional.into_iter().collect();
    staged.sort_unstable();
    let all_ids = IndexWithStaged { index: ids, staged };
    check_annotations(ctx, ids.native_view(), annotations, &all_ids, findings)
}

/// A model index together with identities staged outside the document, sorted.
struct IndexWithStaged<'i, 'a, 's> {
    index: &'i crate::index::ModelIndex<'a>,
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
    annotations: &crate::annotations::Annotations,
    scope: Scope<'_>,
) -> Result<ValidationReport, CodecError> {
    let index = crate::index::ModelIndex::build(ir);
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
    validate_neutral_with_index_for_decode(ctx, ir, &index)
}

/// Validate a neutral model using the caller's resource policy and a prebuilt
/// index constructed with [`crate::index::ModelIndex::build`] for `ir`.
pub fn validate_neutral_with_index_for_decode<'a>(
    ctx: &DecodeContext<'_>,
    ir: &'a CadIr,
    index: &crate::index::ModelIndex<'a>,
) -> Result<ValidationReport, CodecError> {
    validate_model_with_index(ctx, ir, index, Scope::All)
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
    validate_neutral_with_source_fidelity_and_index_for_decode(ctx, ir, source_fidelity, &index)
}

/// Validate a model and its source sidecar using the caller's resource policy
/// and a prebuilt index constructed with [`crate::index::ModelIndex::build`]
/// for `ir`.
pub fn validate_neutral_with_source_fidelity_and_index_for_decode<'a>(
    ctx: &DecodeContext<'_>,
    ir: &'a CadIr,
    source_fidelity: &SourceFidelity,
    index: &crate::index::ModelIndex<'a>,
) -> Result<ValidationReport, CodecError> {
    let mut report = validate_with_annotations(
        ctx,
        index,
        &source_fidelity.annotations,
        source_fidelity
            .retained_records()
            .keys()
            .map(crate::ids::UnknownId::as_str),
        |ctx| validate_model_with_index(ctx, ir, index, Scope::All),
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

#[cfg(test)]
mod pass_tests {
    use super::{run_passes_on, Pass, Scope};
    use crate::report::check::{Check, Finding};
    use crate::report::Severity;
    use crate::validate::admit::Admission;
    use cadmpeg_core::decode::test_support::ResourceUsage;
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    use cadmpeg_core::parallelism::Schedule;
    use cadmpeg_core::CodecError;
    use std::time::Duration;

    const PASSES: u64 = 12;

    /// Passes that each charge ten entities and report one finding; pass 3
    /// reports an Error, pass 5 runs on the calling thread, passes 5 and 8
    /// report how many findings came before theirs, and workers start passes
    /// 8 and 10 first.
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
                        crate::rule!("test.pass", "{message}"),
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

    /// The states that passes share are built before a parallel run that
    /// reads them, and are left to the first reader in a serial run.
    #[test]
    fn shared_states_are_built_before_parallel_passes() {
        const PHYSICS: &[crate::report::check::RuleName] =
            &[crate::rule_name!("physics.collider-primitive-invalid")];
        const PRODUCTS: &[crate::report::check::RuleName] = &[crate::rule_name!(
            "products.product-definition-places-itself"
        )];
        let ir = crate::CadIr::empty();
        let index = crate::index::ModelIndex::build(&ir);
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

    /// A worker that waits inside a pass may take a whole validation: it
    /// runs apart from the waiting run, whose marker is back when it ends.
    #[test]
    fn a_validation_inside_a_pass_runs_apart_from_the_outer_run() {
        let ir = crate::validate::design::fixture::document();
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

    /// Validation of a document with several design scopes returns, however
    /// its passes meet on the pool's workers. The runs are in a child process,
    /// which sets its own thread count and can be stopped when it hangs.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn validation_of_several_scopes_always_returns() {
        const CHILD: &str = "CADMPEG_TEST_VALIDATE_SCOPES";
        const ROUNDS: usize = 200;
        const LIMIT: Duration = Duration::from_secs(120);
        if std::env::var_os(CHILD).is_some() {
            let mut ir = crate::validate::design::fixture::document();
            let scope = ir.design.scopes[0].clone();
            ir.design.scopes.extend(vec![scope; 63]);
            let point = ir.geometry.points[0].clone();
            ir.geometry
                .points
                .extend((0..super::EAGER_RECORDS).map(|at| {
                    let mut point = point.clone();
                    point.id = crate::validate::design::fixture::id("point", &at.to_string());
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

    /// Passes run on worker threads report the findings, charges and
    /// refusal of the serial run, in its order.
    #[test]
    fn parallel_passes_match_the_serial_run() {
        const RULES: &[crate::report::check::RuleName] = &[crate::rule_name!("test.pass")];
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
            // Enough for every pass, then a refusal at the sixth.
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
