// SPDX-License-Identifier: Apache-2.0
use crate::curve::CurveExpressionAssignment;
use crate::curve::CurveExpressionEquation;
use crate::curve::CurveExpressionEvaluation;
use crate::curve::CurveExpressionLine;
use crate::curve::CurveExpressionSolveBlock;
use crate::curve::CurveExpressionValue;
use crate::curve::DepdbCurveRow;
use crate::curve::ExternalRelationSymbols;
use crate::curve::SolveUnknown;
use cadmpeg_ir::scalar::FiniteReal;

mod affine;
mod cross_section_terminal;
mod dimensions;
mod dump;
mod expression_programs;
mod packed;
mod relation_solving;
mod relation_text_functions;
mod relations;
mod row_boundary;
mod rows;
mod scan;
mod seam;

/// One equation that solves for `x`.
fn single_unknown_block(left: &str, right: &str, dependency: &str) -> CurveExpressionSolveBlock {
    CurveExpressionSolveBlock {
        equations: vec![CurveExpressionEquation {
            left: left.to_owned(),
            right: right.to_owned(),
            dependencies: vec![dependency.to_owned()],
            offset: 0,
        }],
        assignments: Vec::new(),
        unknowns: vec![SolveUnknown {
            name: "x".to_owned(),
            solution: None,
        }],
        offset: 0,
        for_offset: 1,
        work_caps: std::collections::BTreeSet::new(),
    }
}

fn parse_depdb_segment(
    segment: &[u8],
    offset: usize,
) -> Result<Option<DepdbCurveRow>, cadmpeg_core::CodecError> {
    crate::decode::with_service_context(|ctx| {
        crate::curve::parse_depdb_curve_segment(ctx, segment, offset)
    })
}

fn expression_lines<T: AsRef<str>>(source: &[T]) -> Vec<CurveExpressionLine> {
    source
        .iter()
        .enumerate()
        .map(|(offset, text)| CurveExpressionLine {
            text: text.as_ref().to_owned(),
            offset,
        })
        .collect()
}

fn evaluate_expression_program_details(
    lines: &[CurveExpressionLine],
    model_name: Option<&str>,
    external_symbols: &ExternalRelationSymbols,
) -> CurveExpressionEvaluation {
    crate::decode::with_service_context(|ctx| {
        crate::curve::evaluate_expression_program_details(ctx, lines, model_name, external_symbols)
    })
    .expect("test curve expression evaluation")
}

fn evaluate_expression_program(
    lines: &[CurveExpressionLine],
    model_name: Option<&str>,
    external_symbols: &ExternalRelationSymbols,
) -> Vec<CurveExpressionAssignment> {
    evaluate_expression_program_details(lines, model_name, external_symbols).assignments
}

/// Evaluates source lines that name no model and no external symbols.
fn evaluate_source<T: AsRef<str>>(source: &[T]) -> CurveExpressionEvaluation {
    evaluate_expression_program_details(
        &expression_lines(source),
        None,
        &ExternalRelationSymbols::default(),
    )
}

fn number(value: f64) -> CurveExpressionValue {
    CurveExpressionValue::Number(FiniteReal::new(value).expect("finite relation fixture"))
}

fn length(value: f64) -> CurveExpressionValue {
    CurveExpressionValue::Length(FiniteReal::new(value).expect("finite relation fixture"))
}
