// SPDX-License-Identifier: Apache-2.0
//! Crate-wide IR tests with no single production owner.

#![allow(clippy::redundant_closure_for_method_calls)]
#![allow(clippy::ignored_unit_patterns)]

use crate::draft::{DraftError, ModelDraft};
use crate::validate::validate_neutral;
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::ids::{BodyId, CurveId, PointId, RegionId, ShellId, VertexId};
use cadmpeg_ir::report::check::{Check, ValidationReport};
use cadmpeg_ir::report::Severity;
use cadmpeg_ir::test_support::integration::point;
use cadmpeg_ir::topology::{Body, BodyKind, Region, Shell, Vertex};
use cadmpeg_ir::SourceObjectAssociation;
use proptest::prelude::{ProptestConfig, Strategy};
use proptest::string::string_regex;
use proptest::{prop_assert, prop_assert_eq, proptest};

const SEG: &str = "[a-z][a-z0-9_-]{0,7}";

const FORMAT: &str = "[a-z][a-z0-9]{0,7}";

fn config() -> ProptestConfig {
    ProptestConfig::with_cases(64)
}

fn id_strategy() -> impl Strategy<Value = String> {
    (
        string_regex(FORMAT).unwrap(),
        string_regex(SEG).unwrap(),
        string_regex(SEG).unwrap(),
        string_regex(SEG).unwrap(),
    )
        .prop_map(|(a, b, c, k)| format!("{a}:{b}:{c}#{k}"))
}

#[test]
fn source_association_is_a_free_carrier_root() {
    let mut ir = CadIr::empty();
    ir.geometry.curves.push(Curve {
        parameter_range: None,
        id: CurveId::mint("synthetic:source:curve#0").expect("valid identity"),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Unknown { record: None }),
        source_object: Some(SourceObjectAssociation {
            geometry_role: None,
            format: cadmpeg_ir::codec_id!("rhino"),
            object_id: cadmpeg_core::text::NonBlankString::new(
                "00000000-0000-0000-0000-000000000000",
            )
            .expect("nonempty source identity"),
            instance_path: Vec::new(),
        }),
    });
    cadmpeg_ir::examples::add_document_root(&mut ir);
    let report = validate_neutral(&ir).expect("validate the neutral model");
    assert!(report.is_ok(), "{:?}", report.findings);
    let parsed = CadIr::from_json(&ir.to_canonical_json().unwrap()).unwrap();
    assert_eq!(parsed, ir);
}

fn ir_strategy() -> impl Strategy<Value = CadIr> {
    proptest::collection::btree_set(id_strategy(), 1..=8).prop_map(|ids| {
        let mut ir = CadIr::empty();
        for id in ids {
            ir.geometry.points.push(point(&id));
        }
        ir.finalize();
        cadmpeg_ir::examples::add_document_root(&mut ir);
        ir
    })
}

fn has_error(report: &ValidationReport, check: Check) -> bool {
    report
        .findings
        .iter()
        .any(|finding| finding.check == check && finding.severity == Severity::Error)
}

fn strip_one_namespace_component(id: &str) -> String {
    let (namespace, key) = id.split_once('#').expect("generated id has key");
    let mut parts = namespace.split(':');
    let a = parts.next().expect("first component");
    let b = parts.next().expect("second component");
    format!("{a}:{b}#{key}")
}

fn insert_free_vertex_shell(
    draft: &mut ModelDraft,
    point_id: &str,
    vertex_id: &str,
    body_id: &str,
    region_id: &str,
    shell_id: &str,
) {
    draft.insert(point(point_id)).unwrap();
    draft
        .insert(Vertex {
            id: VertexId::mint(vertex_id).expect("valid identity"),
            point: PointId::mint(point_id).expect("valid identity"),
            tolerance: None,
        })
        .unwrap();
    draft
        .insert(Body {
            unstated: None,
            id: BodyId::mint(body_id).expect("valid identity"),
            kind: BodyKind::Wire,
            transform: None,
            name: None,
            color: None,
            visible: None,
        })
        .unwrap();
    draft
        .insert(Region::new(
            RegionId::mint(region_id).expect("valid identity"),
            BodyId::mint(body_id).expect("valid identity"),
            vec![ShellId::mint(shell_id).expect("valid identity")],
        ))
        .unwrap();
    draft
        .insert(Shell::with_free_vertex(
            ShellId::mint(shell_id).expect("valid identity"),
            RegionId::mint(region_id).expect("valid identity"),
            VertexId::mint(vertex_id).expect("valid identity"),
        ))
        .unwrap();
}

proptest! {
    #![proptest_config(config())]

    #[test]
    fn generated_documents_validate_clean(ir in ir_strategy()) {
        let report = validate_neutral(&ir).expect("validate the neutral model");
        prop_assert_eq!(
            report.error_count(),
            0,
            "findings: {:?}",
            report.findings
        );
    }

    #[test]
    fn single_invariant_breaks_are_caught(ir in ir_strategy()) {
        {
            let malformed = strip_one_namespace_component(ir.geometry.points[0].id.as_str());
            prop_assert!(PointId::mint(malformed.clone()).is_err());
            let wire = json::to_string(&malformed).unwrap();
            prop_assert!(serde_json::from_str::<PointId>(&wire).is_err());
        }

        {
            let mut broken = ir.clone();
            broken.geometry.points.push(broken.geometry.points[0].clone());
            let report = validate_neutral(&broken).expect("validate the neutral model");
            prop_assert!(
                has_error(&report, Check::Identity),
                "findings: {:?}",
                report.findings
            );
        }

        if ir.geometry.points.len() >= 2 {
            let mut broken = ir.clone();
            broken.geometry.points.swap(0, 1);
            let report = validate_neutral(&broken).expect("validate the neutral model");
            prop_assert!(
                has_error(&report, Check::ArenaOrder),
                "findings: {:?}",
                report.findings
            );
        }

        {
            let mut broken = ir.clone();
            broken.geometry.vertices.push(Vertex {
                id: "prop:test:vertex#dangling".try_into().expect("valid identity"),
                point: PointId::mint("x:y:z#missing").expect("valid identity"),
                tolerance: None,
            });
            broken.finalize();
            let report = validate_neutral(&broken).expect("validate the neutral model");
            prop_assert!(
                has_error(&report, Check::ReferentialIntegrity),
                "findings: {:?}",
                report.findings
            );
        }
    }

    #[test]
    fn draft_commit_rejects_dangling_references(
        (point_id, vertex_id, body_id, region_id, shell_id) in (
            id_strategy(),
            id_strategy(),
            id_strategy(),
            id_strategy(),
            id_strategy(),
        )
            .prop_filter("distinct ids", |(p, v, b, r, s)| {
                let ids = [p.as_str(), v.as_str(), b.as_str(), r.as_str(), s.as_str()];
                (0..ids.len()).all(|i| (i + 1..ids.len()).all(|j| ids[i] != ids[j]))
            })
    ) {
        let missing = "x:y:z#missing";
        let mut dangling = ModelDraft::new();
        dangling
            .insert(Vertex {
                id: vertex_id.clone().try_into().expect("valid identity"),
                point: missing.try_into().expect("valid identity"),
                tolerance: None,
            })
            .unwrap();
        let mut base = CadIr::empty();
        let dangling_result = dangling.commit_model(&mut base, &cadmpeg_core::decode::test_support::service_decode_context()).unwrap();
        let is_unresolved = matches!(
            dangling_result,
            Err(DraftError::UnresolvedReference { .. })
        );
        prop_assert!(
            is_unresolved,
            "expected UnresolvedReference, got {:?}",
            dangling_result
        );

        let mut draft = ModelDraft::new();
        insert_free_vertex_shell(
            &mut draft,
            &point_id,
            &vertex_id,
            &body_id,
            &region_id,
            &shell_id,
        );
        let mut base = CadIr::empty();
        draft.commit_model(&mut base, &cadmpeg_core::decode::test_support::service_decode_context()).unwrap().unwrap();
        base.finalize();
        cadmpeg_ir::examples::add_document_root(&mut base);
        let report = validate_neutral(&base).expect("validate the neutral model");
        prop_assert_eq!(
            report.error_count(),
            0,
            "findings: {:?}",
            report.findings
        );
    }
}

mod appearance;
mod attributes;
mod codec;
mod design_root;
mod document;
mod eval_admission;
mod examples;
mod give_up;
mod give_up_paths;
mod native;
mod periodic_and_analytic;
mod pmi;
mod presentation;
mod repro;
mod schema;
mod stand_ins;
mod subd;
mod vertex_tolerance;
mod write;
mod write_partial;
