// SPDX-License-Identifier: Apache-2.0
//! A geometry-only STEP import charges `export:evaluation.stale` for an
//! unmarked stale current state. A live feature history records no such loss.

use std::collections::BTreeMap;

use cadmpeg_ir::codec::write::target::TargetRequest;
use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::edit::Literal;
use cadmpeg_ir::design::evaluation::{CurrentState, EvaluationStatus};
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::units::{Unit, UnitFactor, UnitSymbol};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::export::ExportReport;
use cadmpeg_ir::report::strictness::Strictness;
use cadmpeg_ir::scalar::FiniteReal;
use serde_json::Value;

use super::*;

fn plan(ir: &CadIr) -> (ExportReport, Value) {
    let planned = crate::test_support::encoder()
        .plan(
            EncodeInput::new(ir, None).with_target(TargetRequest::Explicit("solidcraft:json-v87")),
        )
        .unwrap();
    let report = planned.report().clone();
    let mut bytes = Vec::new();
    planned.write_to(&mut bytes).unwrap();
    let document = cadmpeg_core::serde_erase::json::from_slice(&bytes).unwrap();
    (report, document)
}

fn stale_losses(report: &ExportReport) -> Vec<&str> {
    report
        .losses
        .iter()
        .filter(|loss| loss.code.local_code() == "evaluation.stale")
        .map(|loss| loss.message.as_str())
        .collect()
}

fn geometry_only(status: EvaluationStatus) -> (CadIr, String) {
    let mut ir = design::cube();
    let body = ir.geometry.bodies[0].id.clone();
    let timeline = ir.design.containers[0].id().clone();
    let state_id = timeline.as_str().to_owned();
    ir.design.scopes[0].current = vec![CurrentState {
        at: Position::Start(timeline),
        bodies: vec![body],
        poses: BTreeMap::new(),
        status,
        native_ref: None,
    }];
    (ir, state_id)
}

fn assert_import(document: &Value) {
    let features = document["features"].as_array().unwrap();
    assert_eq!(features.len(), 1);
    assert_eq!(features[0]["type"], "import");
}

#[test]
fn geometry_import_charges_a_stale_current_state() {
    let (ir, state_id) = geometry_only(EvaluationStatus::Stale);
    assert!(ir.design.features.is_empty());
    assert!(!ir.design.scopes[0].current[0].bodies.is_empty());
    let (report, document) = plan(&ir);
    assert_import(&document);
    let stale = stale_losses(&report);
    assert_eq!(stale.len(), 1, "{stale:?}");
    assert!(stale[0].contains(&state_id), "{}", stale[0]);
}

#[test]
fn geometry_import_of_a_current_state_has_no_stale_loss() {
    let (ir, _) = geometry_only(EvaluationStatus::Current);
    let (report, document) = plan(&ir);
    assert_import(&document);
    assert!(stale_losses(&report).is_empty(), "{:?}", report.losses);
}

#[test]
fn live_features_omit_evaluation_stale_after_set_dimension() {
    let mut ir = design::cube();
    design::push_sketch(
        &mut ir,
        "Sketch",
        design::frame(UnitVector3::Z_AXIS),
        design::polygon(&[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]]),
    );
    design::push_extrusion(&mut ir, "Extrude", "Sketch", Boolean::NewBody, 10.0);
    let Dimension::Parameter(depth_id) =
        design::push_length::<cadmpeg_ir::scalar::Length>(&mut ir, "Extrude", "depth", 10.0)
    else {
        panic!("length parameter");
    };
    let extrude = design::extrude(&mut ir, "Extrude");
    let Some(Span::Between { end, .. }) = &mut extrude.span else {
        panic!("span");
    };
    **end = Limit::Amount(Dimension::Parameter(depth_id.clone()));
    ir.edit(&Strictness::default())
        .unwrap()
        .set_dimension(
            &depth_id,
            Literal::Number {
                value: FiniteReal::new(12.0).unwrap(),
                unit: Unit(vec![UnitFactor {
                    symbol: UnitSymbol::Mm,
                    power: std::num::NonZeroI8::new(1).unwrap(),
                }]),
            },
        )
        .unwrap();
    assert!(!ir.design.features.is_empty());
    assert_eq!(
        ir.design.scopes[0].current[0].status,
        EvaluationStatus::Stale
    );
    assert!(!ir.design.scopes[0].current[0].bodies.is_empty());
    let (report, document) = plan(&ir);
    let features = document["features"].as_array().unwrap();
    assert!(features.iter().any(|feature| feature["type"] == "extrude"));
    assert!(features.iter().all(|feature| feature["type"] != "import"));
    assert!(stale_losses(&report).is_empty(), "{:?}", report.losses);
}
