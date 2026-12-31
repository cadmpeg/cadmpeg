// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::{
    CompositeCurveSegment, CompositeCurveTransition, CurveGeometry, PlacedCurve,
    SolvedCurveGeometry,
};

fn model(rows: &[(&str, &[&str])]) -> CadIr {
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let template = ir.geometry.curves[0].clone();
    ir.geometry.curves = rows
        .iter()
        .map(|(identity, children)| {
            let mut curve = template.clone();
            curve.id = (*identity).try_into().unwrap();
            curve.geometry = CurveGeometry::Solved(SolvedCurveGeometry::Composite {
                segments: children
                    .iter()
                    .map(|child| CompositeCurveSegment {
                        curve: (*child).try_into().unwrap(),
                        same_sense: true,
                        transition: CompositeCurveTransition::Discontinuous,
                    })
                    .collect::<Vec<_>>()
                    .try_into()
                    .unwrap(),
                self_intersect: None,
            });
            curve
        })
        .collect();
    ir
}

#[test]
fn composite_cycle_validation_reports_each_cycle_once_in_lexical_order() {
    let ir = model(&[
        ("test:model:curve#z", &["test:model:curve#z"]),
        (
            "test:model:curve#a",
            &["test:model:curve#a", "test:model:curve#a"],
        ),
    ]);
    let mut findings = Vec::new();
    super::check(&ir, &mut findings);
    assert_eq!(
        findings
            .iter()
            .map(|finding| finding.entity.as_deref())
            .collect::<Vec<_>>(),
        [Some("test:model:curve#a"), Some("test:model:curve#z")]
    );
    for finding in findings {
        assert_eq!(
            finding.check,
            cadmpeg_ir::report::check::Check::ReferentialIntegrity
        );
        assert_eq!(finding.severity, cadmpeg_ir::report::Severity::Error);
        assert_eq!(finding.message, "composite curve graph contains a cycle");
    }
}

#[test]
fn a_chain_of_composites_longer_than_the_recursion_limit_validates() {
    let names = (0..300)
        .map(|index| format!("test:model:curve#{index:03}"))
        .collect::<Vec<_>>();
    let joined = names.iter().map(String::as_str).collect::<Vec<_>>();
    let rows = joined.windows(2).map(|pair| (pair[0], &pair[1..]));
    let ir = model(&rows.collect::<Vec<_>>());
    let report = crate::validate::validate_neutral(&ir).expect("no limit refuses the chain");
    let rule = cadmpeg_ir::rule_name!("topology.composite-curve-graph-contains-cycle");
    assert!(report.findings.iter().all(|finding| finding.rule != rule));
}

#[test]
fn composite_cycle_validation_admits_repeated_acyclic_edges_and_missing_children() {
    let ir = model(&[
        (
            "test:model:curve#a",
            &["test:model:curve#b", "test:model:curve#b"],
        ),
        ("test:model:curve#b", &["test:model:curve#missing"]),
    ]);
    let mut findings = Vec::new();
    super::check(&ir, &mut findings);
    assert!(findings.is_empty(), "{findings:?}");
}

#[test]
fn a_cycle_through_a_placed_composite_is_reported() {
    let mut ir = model(&[
        ("test:model:curve#a", &["test:model:curve#b"]),
        ("test:model:curve#b", &["test:model:curve#a"]),
    ]);
    let CurveGeometry::Solved(composite) = ir.geometry.curves[1].geometry.clone() else {
        panic!("the model states composites")
    };
    let placed = PlacedCurve::try_new(
        Box::new(composite),
        cadmpeg_ir::transform::Transform::identity(),
    )
    .unwrap();
    ir.geometry.curves[1].geometry =
        CurveGeometry::Solved(SolvedCurveGeometry::Transformed(placed));

    let mut findings = Vec::new();
    super::check(&ir, &mut findings);
    assert_eq!(findings.len(), 1, "{findings:?}");
}
