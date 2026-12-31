// SPDX-License-Identifier: Apache-2.0
//! Shared neutral, fidelity, native, and measurement validators.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
use crate::InputCatalog;
use std::collections::BTreeSet;

use cadmpeg_check::validate::{
    validate_neutral_with_index_for_decode,
    validate_neutral_with_source_fidelity_and_index_for_decode,
};
use cadmpeg_core::{decode::DecodeContext, CodecError};
use cadmpeg_ir::{
    codec::write::{CheckedDocument, EncodeInput},
    index::ModelIndex,
    report::check::{Finding, ValidationReport},
    CadIr, SourceFidelity,
};
use cadmpeg_measure::{MeasureOptions, WorkProfile};

const TWO_PHASE_GEOMETRY_RECORDS: usize = 500_000;
const TWO_PHASE_EVALUATION_RECORDS: usize = 250_000;

/// The geometry measurement findings a check adds to its report.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GeometryFindings {
    /// Every measurement finding: ring and pcurve order, orientation,
    /// closure, and the declared-measure comparisons.
    All,
    /// Only the declared-measure comparisons, the measurement findings that
    /// can be errors. The others are warnings or information.
    Declared,
}

impl GeometryFindings {
    fn measures(self, document: &CadIr) -> bool {
        match self {
            Self::All => {
                !document.geometry.faces.is_empty() || !document.geometry.bodies.is_empty()
            }
            Self::Declared => !document.model.declared_measures.is_empty(),
        }
    }

    fn run_with_index<'ir>(
        self,
        ctx: &DecodeContext<'_>,
        document: &'ir CadIr,
        index: &ModelIndex<'ir>,
        options: MeasureOptions,
    ) -> Result<Vec<Finding>, CodecError> {
        match self {
            Self::All => cadmpeg_measure::check_findings_with_index(ctx, document, index, options),
            Self::Declared => {
                cadmpeg_measure::declared_findings_with_index(ctx, document, index, options)
            }
        }
    }
}

fn topology_record_count(geometry: &cadmpeg_ir::brep::Topology) -> Option<usize> {
    [
        geometry.bodies.len(),
        geometry.regions.len(),
        geometry.shells.len(),
        geometry.faces.len(),
        geometry.loops.len(),
        geometry.coedges.len(),
        geometry.edges.len(),
        geometry.vertices.len(),
        geometry.points.len(),
        geometry.surfaces.len(),
        geometry.curves.len(),
        geometry.subds.len(),
        geometry.pcurves.len(),
        geometry.procedural_surfaces.len(),
        geometry.procedural_curves.len(),
    ]
    .into_iter()
    .try_fold(0_usize, usize::checked_add)
}

fn validation_record_count(document: &CadIr) -> Option<usize> {
    let evaluation_records = document
        .design
        .evaluations
        .iter()
        .filter_map(|evaluation| evaluation.content.as_ref())
        .try_fold(0_usize, |total, content| {
            total.checked_add(topology_record_count(&content.delta.records)?)
        })?;
    topology_record_count(&document.geometry)?.checked_add(evaluation_records)
}

fn run_validation_phases<E>(
    ctx: &DecodeContext<'_>,
    workers: usize,
    two_phase: bool,
    neutral: impl Fn(&DecodeContext<'_>) -> Result<ValidationReport, E> + Sync,
    native: impl Fn(&DecodeContext<'_>) -> Result<Vec<Finding>, E>,
    measured: impl Fn(&DecodeContext<'_>) -> Result<Vec<Finding>, E> + Sync,
) -> Result<(ValidationReport, Vec<Finding>, Vec<Finding>), E> {
    if two_phase {
        let remote = [Remote::Neutral];
        let (forked, native_fork) = ctx.fork_each_beside(
            workers,
            &remote,
            |ctx, _| neutral(ctx).ok(),
            Some(|ctx: &DecodeContext<'_>| native(ctx).ok()),
        );
        let neutral_fork = forked.into_iter().next();
        let neutral_report = match neutral_fork {
            Some(fork) if ctx.commit_fork(&fork) => fork.value,
            _ => neutral(ctx)?,
        };
        let native_findings = match native_fork {
            Some(fork) if ctx.commit_fork(&fork) => fork.value,
            _ => native(ctx)?,
        };
        let measured_findings = measured(ctx)?;
        return Ok((neutral_report, native_findings, measured_findings));
    }
    let remote = [Remote::Neutral, Remote::Geometry];
    let (forked, native_fork) = ctx.fork_each_beside(
        workers,
        &remote,
        |ctx, validator| match validator {
            Remote::Neutral => neutral(ctx).ok(),
            Remote::Geometry => measured(ctx).ok().map(|findings| ValidationReport {
                findings,
                ..ValidationReport::new(cadmpeg_ir::report::check::ValidationCoverage::default())
            }),
        },
        Some(|ctx: &DecodeContext<'_>| native(ctx).ok()),
    );
    let mut forked = forked.into_iter();
    let (neutral_fork, geometry_fork) = (forked.next(), forked.next());
    let neutral_report = match neutral_fork {
        Some(fork) if ctx.commit_fork(&fork) => fork.value,
        _ => neutral(ctx)?,
    };
    let native_findings = match native_fork {
        Some(fork) if ctx.commit_fork(&fork) => fork.value,
        _ => native(ctx)?,
    };
    let measured_findings = match geometry_fork {
        Some(fork) if ctx.commit_fork(&fork) => fork.value.findings,
        _ => measured(ctx)?,
    };
    Ok((neutral_report, native_findings, measured_findings))
}

/// Compose every validator used by document checks under the caller's session.
/// `geometry` selects the measurement findings the report holds.
pub fn check_with_context(
    ctx: &DecodeContext<'_>,
    inputs: &InputCatalog,
    document: &CadIr,
    source: Option<&SourceFidelity>,
    work: WorkProfile,
    geometry: GeometryFindings,
) -> Result<ValidationReport, CodecError> {
    let options = MeasureOptions {
        work,
        ..MeasureOptions::default()
    };
    let mut skipped_native = BTreeSet::new();
    let mut has_native = false;
    for codec in inputs
        .descriptors()
        .filter_map(|descriptor| descriptor.codec())
    {
        let id = codec.id().as_str();
        if document.native.namespace_any(id).is_some() {
            if ctx.wants_native(id) {
                has_native = true;
            } else {
                skipped_native.insert(id.to_owned());
            }
        }
    }
    if let Some(source) = &document.source {
        let id = source.format();
        if !ctx.wants_native(id) && document.native.namespace_any(id).is_none() {
            skipped_native.insert(id.to_owned());
        }
    }
    let measures = geometry.measures(document);
    let workers = if has_native || measures {
        cadmpeg_core::parallelism()
    } else {
        1
    };
    let two_phase_threshold = if document.design.evaluations.is_empty() {
        TWO_PHASE_GEOMETRY_RECORDS
    } else {
        TWO_PHASE_EVALUATION_RECORDS
    };
    let two_phase = workers > 1
        && measures
        && validation_record_count(document).is_none_or(|count| count >= two_phase_threshold);
    let shared_index = ModelIndex::build(document);
    if workers > 1 {
        shared_index.warm_geometry();
    }
    let neutral = |ctx: &DecodeContext<'_>| match source {
        Some(source) => validate_neutral_with_source_fidelity_and_index_for_decode(
            ctx,
            document,
            source,
            &shared_index,
        ),
        None => validate_neutral_with_index_for_decode(ctx, document, &shared_index),
    };
    let native = |ctx: &DecodeContext<'_>| validate_native(ctx, inputs, document, source);
    let measured = |ctx: &DecodeContext<'_>| {
        geometry.run_with_index(ctx, document, &shared_index, options.clone())
    };
    let (mut report, native_findings, measured_findings) =
        run_validation_phases(ctx, workers, two_phase, neutral, native, measured)?;
    report.coverage.skipped_native = skipped_native;
    report.findings.extend(native_findings);
    report.findings.extend(measured_findings);
    Ok(report)
}

/// A document and the report of [`check_with_context`] on it.
///
/// It borrows the document, which thus cannot change between the check and the
/// export:
///
/// ```compile_fail,E0502
/// use cadmpeg_core::decode::DecodeContext;
/// use cadmpeg_ir::codec::write::EncodeInput;
/// use cadmpeg_registry::{Checked, GeometryFindings, InputCatalog};
/// fn edit(ctx: &DecodeContext<'_>, inputs: &InputCatalog, ir: &mut cadmpeg_ir::CadIr) {
///     let work = cadmpeg_measure::WorkProfile::Desktop;
///     let input = EncodeInput::new(ir, None);
///     let checked = Checked::check(ctx, inputs, input, work, GeometryFindings::All).unwrap();
///     ir.finalize();
///     let _ = EncodeInput::checked(&checked);
/// }
/// ```
#[derive(Debug)]
pub struct Checked<'a> {
    input: EncodeInput<'a>,
    report: ValidationReport,
}

impl<'a> Checked<'a> {
    /// Checks the document of `input` with its fidelity.
    ///
    /// # Errors
    ///
    /// A session ceiling of `ctx` ran out, or a validator failed.
    pub fn check(
        ctx: &DecodeContext<'_>,
        inputs: &InputCatalog,
        input: EncodeInput<'a>,
        work: WorkProfile,
        geometry: GeometryFindings,
    ) -> Result<Self, CodecError> {
        let report = check_with_context(ctx, inputs, input.ir(), input.fidelity(), work, geometry)?;
        Ok(Self { input, report })
    }

    /// The report, without the document.
    #[must_use]
    pub fn into_report(self) -> ValidationReport {
        self.report
    }
}

impl CheckedDocument for Checked<'_> {
    fn input(&self) -> EncodeInput<'_> {
        self.input
    }

    fn report(&self) -> &ValidationReport {
        &self.report
    }
}

enum Remote {
    Neutral,
    Geometry,
}

/// Run the validator for each requested, registered namespace present in the document.
pub fn validate_native(
    ctx: &DecodeContext<'_>,
    inputs: &InputCatalog,
    document: &CadIr,
    source: Option<&SourceFidelity>,
) -> Result<Vec<Finding>, CodecError> {
    let mut findings = Vec::new();
    for descriptor in inputs.descriptors() {
        let Some(codec) = descriptor.codec() else {
            continue;
        };
        let id = codec.id().as_str();
        if ctx.wants_native(id) && document.native.namespace_any(id).is_some() {
            findings.extend(codec.validate_native(ctx, document, source)?);
        }
    }
    Ok(findings)
}

#[cfg(test)]
mod tests {
    use super::run_validation_phases;
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    use cadmpeg_core::CodecError;
    use cadmpeg_ir::report::check::{Check, Finding, ValidationCoverage, ValidationReport};
    use cadmpeg_ir::report::Severity;

    fn finding(rule: &str, msg: &str) -> Finding {
        Finding::new(
            Check::ReferentialIntegrity,
            cadmpeg_ir::rule_name!("validate.pass"),
            Severity::Warning,
            format!("{rule}:{msg}"),
        )
    }

    fn execute(
        workers: usize,
        two_phase: bool,
        max_entities: u64,
    ) -> (Result<Vec<Finding>, CodecError>, u64) {
        let arena = DecodeArena::new();
        let mut policy = DecodePolicy::service();
        policy.limits.max_entities = max_entities;
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
        let res = run_validation_phases(
            &ctx,
            workers,
            two_phase,
            |ctx| {
                ctx.charge_entities(10, "neutral")?;
                Ok(ValidationReport {
                    findings: vec![finding("neutral", "n1")],
                    ..ValidationReport::new(ValidationCoverage::default())
                })
            },
            |ctx| {
                ctx.charge_entities(20, "native")?;
                Ok(vec![finding("native", "a1")])
            },
            |ctx| {
                ctx.charge_entities(30, "measured")?;
                Ok(vec![finding("measured", "m1")])
            },
        );
        let findings = res.map(|(mut report, native, measured)| {
            report.findings.extend(native);
            report.findings.extend(measured);
            report.findings
        });
        (findings, ctx.usage().entities)
    }

    #[test]
    fn two_phase_matches_overlapped_and_serial_findings_and_charges() {
        for max_entities in [100_u64, 55, 25, 5] {
            let serial = execute(1, false, max_entities);
            let overlapped = execute(4, false, max_entities);
            let two_phase = execute(4, true, max_entities);
            assert_eq!(format!("{overlapped:?}"), format!("{serial:?}"));
            assert_eq!(format!("{two_phase:?}"), format!("{serial:?}"));
        }
    }

    /// Run the two phases once, and return whether neutral and native ran at
    /// the same time on two threads.
    fn two_phase_overlaps() -> bool {
        use std::sync::{Condvar, Mutex};
        use std::thread::ThreadId;
        use std::time::Duration;

        let arena = DecodeArena::new();
        let mut policy = DecodePolicy::service();
        policy.limits.max_entities = 100;
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
        let arrived = Mutex::new((None::<ThreadId>, None::<ThreadId>));
        let changed = Condvar::new();
        let meets_peer = |is_native: bool| {
            let id = std::thread::current().id();
            let mut guard = arrived.lock().expect("lock");
            if is_native {
                guard.1 = Some(id);
            } else {
                guard.0 = Some(id);
            }
            changed.notify_all();
            let (guard, _) = changed
                .wait_timeout_while(guard, Duration::from_secs(1), |pair| {
                    pair.0.is_none() || pair.1.is_none()
                })
                .expect("wait");
            guard.0.is_some() && guard.1.is_some() && guard.0 != guard.1
        };
        let overlapped = Mutex::new([false; 2]);
        let saw_before_measured = Mutex::new(None::<u64>);
        let res = run_validation_phases::<CodecError>(
            &ctx,
            2,
            true,
            |ctx| {
                assert_eq!(ctx.usage().entities, 0, "neutral must start on a fork");
                let met = meets_peer(false);
                overlapped.lock().expect("lock")[0] = met;
                ctx.charge_entities(10, "neutral")?;
                Ok(ValidationReport {
                    findings: vec![finding("neutral", "n1")],
                    ..ValidationReport::new(ValidationCoverage::default())
                })
            },
            |ctx| {
                assert_eq!(ctx.usage().entities, 0, "native must start on a fork");
                let met = meets_peer(true);
                overlapped.lock().expect("lock")[1] = met;
                ctx.charge_entities(20, "native")?;
                Ok(vec![finding("native", "a1")])
            },
            |ctx| {
                *saw_before_measured.lock().expect("lock") = Some(ctx.usage().entities);
                ctx.charge_entities(30, "measured")?;
                Ok(vec![finding("measured", "m1")])
            },
        );
        let (report, native, measured) = res.expect("validation phases");
        assert_eq!(*saw_before_measured.lock().expect("lock"), Some(30));
        assert_eq!(report.findings.len(), 1);
        assert_eq!(native.len(), 1);
        assert_eq!(measured.len(), 1);
        assert_eq!(ctx.usage().entities, 60);
        let overlapped = overlapped.into_inner().expect("lock");
        overlapped == [true; 2]
    }

    /// The pool gives no helper while other calls hold every worker, so a run
    /// without overlap is repeated.
    #[test]
    fn two_phase_runs_neutral_and_native_on_forks_before_measured() {
        let parallel = cadmpeg_core::parallelism() >= 2;
        let attempts = if parallel { 60 } else { 1 };
        let overlapped = (0..attempts).any(|_| two_phase_overlaps());
        assert_eq!(overlapped, parallel, "neutral and native did not overlap");
    }

    fn three_way_overlaps() -> bool {
        use std::sync::{Condvar, Mutex};
        use std::thread::ThreadId;
        use std::time::Duration;

        let arena = DecodeArena::new();
        let mut policy = DecodePolicy::service();
        policy.limits.max_entities = 100;
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
        let arrived = Mutex::new([None::<ThreadId>; 3]);
        let changed = Condvar::new();
        let meets_peers = |slot: usize| {
            let id = std::thread::current().id();
            let mut guard = arrived.lock().expect("lock");
            guard[slot] = Some(id);
            changed.notify_all();
            let (guard, _) = changed
                .wait_timeout_while(guard, Duration::from_secs(1), |ids| {
                    ids.iter().any(Option::is_none)
                })
                .expect("wait");
            let [Some(a), Some(b), Some(c)] = *guard else {
                return false;
            };
            a != b && b != c && a != c
        };
        let res = run_validation_phases::<CodecError>(
            &ctx,
            3,
            false,
            |ctx| {
                let met = meets_peers(0);
                ctx.charge_entities(10, "neutral")?;
                Ok(ValidationReport {
                    findings: vec![finding("neutral", if met { "ok" } else { "seq" })],
                    ..ValidationReport::new(ValidationCoverage::default())
                })
            },
            |ctx| {
                let met = meets_peers(1);
                ctx.charge_entities(20, "native")?;
                Ok(vec![finding("native", if met { "ok" } else { "seq" })])
            },
            |ctx| {
                let met = meets_peers(2);
                ctx.charge_entities(30, "measured")?;
                Ok(vec![finding("measured", if met { "ok" } else { "seq" })])
            },
        );
        let (report, native, measured) = res.expect("validation phases");
        assert_eq!(ctx.usage().entities, 60);
        report.findings[0].message.ends_with(":ok")
            && native[0].message.ends_with(":ok")
            && measured[0].message.ends_with(":ok")
    }

    #[test]
    fn overlapped_runs_neutral_native_and_measured_concurrently() {
        let three_way = cadmpeg_core::parallelism() >= 3;
        let attempts = if three_way { 60 } else { 1 };
        let overlapped = (0..attempts).any(|_| three_way_overlaps());
        assert_eq!(
            overlapped, three_way,
            "neutral, native, and measured did not overlap on three threads"
        );
    }
}
