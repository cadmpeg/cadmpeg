// SPDX-License-Identifier: Apache-2.0
//! A design document that breaks no part 10 rule, and helpers that build
//! and check variations of it.

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::design::selection::{OccurrencePath, PathStep, StepRef};
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::FinitePoint2;
use cadmpeg_ir::test_support::design::{id, stored};
use std::collections::BTreeSet;

use cadmpeg_ir::design::configuration::{Arrangement, ArrangementKind, Overrides};
use cadmpeg_ir::design::evaluation::StateBase;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::report::check::{Check, Finding};
use cadmpeg_ir::report::Severity;

pub(in crate::validate) fn set_base(ir: &mut CadIr, evaluation: usize, base: StateBase) {
    ir.design.evaluations[evaluation].content = Some(stored(base));
}

pub(in crate::validate) fn arrangement(key: &str, kind: ArrangementKind) -> Arrangement {
    Arrangement {
        name: NonBlankString::new(key.to_owned()),
        kind: Some(kind),
        ..Arrangement::new(
            id("arrangement", key),
            id("definition", "part"),
            Overrides::default(),
        )
    }
}

pub(in crate::validate) fn occurrence_path(keys: &[&str]) -> OccurrencePath {
    let steps = keys
        .iter()
        .map(|key| PathStep::new(StepRef::Occurrence(id("occurrence", key))));
    OccurrencePath(steps.collect())
}

pub(in crate::validate) fn point2(u: f64, v: f64) -> FinitePoint2 {
    FinitePoint2::new(Point2 { u, v }).unwrap()
}

pub(in crate::validate) fn line(start: [f64; 2], end: [f64; 2]) -> PlanarCurve {
    PlanarCurve::Line {
        start: point2(start[0], start[1]),
        end: point2(end[0], end[1]),
    }
}

pub(in crate::validate) fn family_findings(
    ir: &CadIr,
    family: Check,
    check: impl FnOnce(
        &DecodeContext<'_>,
        &CadIr,
        &ModelIndex<'_>,
        &mut Vec<Finding>,
    ) -> Result<(), CodecError>,
) -> Vec<Finding> {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::default()).unwrap();
    let index = ModelIndex::build(ir);
    let mut findings = Vec::new();
    {
        let _depth = ctx.enter_nested("IR neutral validation").unwrap();
        check(&ctx, ir, &index, &mut findings).unwrap();
    }
    ctx.finish_session().unwrap();
    findings.retain(|finding| finding.check == family);
    findings
}

pub(in crate::validate) fn design_findings(ir: &CadIr) -> Vec<Finding> {
    family_findings(ir, Check::Design, |ctx, ir, ids, findings| {
        let records = std::sync::Arc::new(cadmpeg_ir::queries::design::DesignRecords::new(ir));
        let states = super::states::States::new(ir);
        let matchers = super::matching::Matchers::new(&states);
        super::check_design(ctx, records, ids, &matchers, findings).map(|_| ())
    })
}

pub(in crate::validate) fn design_rule_findings(
    ir: &CadIr,
    rule: &str,
    severity: Option<Severity>,
) -> Vec<Finding> {
    design_findings(ir)
        .into_iter()
        .filter(|finding| {
            finding.rule.as_str() == rule
                && severity.is_none_or(|wanted| finding.severity == wanted)
        })
        .collect()
}

#[track_caller]
pub(in crate::validate) fn assert_no_design_finding(ir: &CadIr) {
    let findings = design_findings(ir);
    assert!(findings.is_empty(), "{findings:#?}");
}

#[track_caller]
pub(in crate::validate) fn assert_finding(ir: &CadIr, rule: &str) {
    let findings = design_findings(ir);
    assert!(
        findings
            .iter()
            .any(|finding| finding.severity == Severity::Error && finding.rule.as_str() == rule),
        "no design error with rule {rule:?} in {findings:#?}"
    );
}

#[track_caller]
pub(in crate::validate) fn assert_warning(ir: &CadIr, rule: &str) {
    let findings = design_findings(ir);
    assert!(
        findings
            .iter()
            .any(|finding| finding.severity == Severity::Warning && finding.rule.as_str() == rule),
        "no design warning with rule {rule:?} in {findings:#?}"
    );
}

#[track_caller]
pub(in crate::validate) fn assert_no_finding(ir: &CadIr, rule: &str) {
    let findings = design_findings(ir);
    assert!(
        !findings.iter().any(|finding| finding.rule.as_str() == rule),
        "a design finding with rule {rule:?} in {findings:#?}"
    );
}

pub(in crate::validate) fn on_the_smallest_default_stack<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> T {
    std::thread::Builder::new()
        .stack_size(1 << 20)
        .spawn(work)
        .unwrap()
        .join()
        .unwrap()
}

pub(in crate::validate) fn apart(ir: &CadIr) -> usize {
    let ends: BTreeSet<_> = ir.geometry.edges[0].vertices().collect();
    ir.geometry
        .edges
        .iter()
        .position(|edge| edge.vertices().all(|end| !ends.contains(end)))
        .unwrap()
}
