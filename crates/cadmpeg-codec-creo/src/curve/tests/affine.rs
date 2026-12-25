// SPDX-License-Identifier: Apache-2.0
const EPS_NONLINEAR_VALUE: f64 = 1.0e-9;

use crate::curve::curve_expression_solve_program;
use crate::curve::quantity_value;
use crate::curve::solve_unique_affine_system;
use crate::curve::tests::evaluate_expression_program;
use crate::curve::tests::evaluate_expression_program_details;
use crate::curve::tests::evaluate_source;
use crate::curve::tests::expression_lines;
use crate::curve::tests::length;
use crate::curve::tests::number;
use crate::curve::AffineEquationRow;
use crate::curve::CurveExpressionEquation;
use crate::curve::CurveExpressionSolveBlock;
use crate::curve::CurveExpressionValue;
use crate::curve::ExternalRelationSymbols;
use crate::curve::RelationDimension;
use crate::curve::RelationEvaluationContext;
use crate::curve::SolveUnknown;
use std::collections::BTreeMap;

fn infer_solve_variable_dimensions(
    block: &CurveExpressionSolveBlock,
    values: &BTreeMap<String, CurveExpressionValue>,
    known_dimensions: &[Option<RelationDimension>],
    context: RelationEvaluationContext<'_>,
) -> Option<Vec<RelationDimension>> {
    crate::decode::with_service_context(|ctx| {
        crate::curve::infer_solve_variable_dimensions(
            ctx,
            block,
            values,
            known_dimensions,
            context,
            &mut std::collections::BTreeSet::new(),
        )
    })
    .expect("test dimension inference")
}

#[test]
fn solves_complete_affine_simultaneous_equations() {
    let evaluation = evaluate_source(&[
        "x=0",
        "y=0",
        "sum=10",
        "SOLVE",
        "x+y=sum",
        "x-y=2",
        "FOR x,y",
        "product=x*y",
    ]);

    assert_eq!(evaluation.solve_solutions[&3], [number(6.0), number(4.0),]);
    assert_eq!(evaluation.assignments.len(), 4);
    assert_eq!(
        evaluation
            .assignments
            .iter()
            .map(|assignment| assignment.value.clone())
            .collect::<Vec<_>>(),
        [
            Some(number(6.0)),
            Some(number(4.0)),
            Some(number(10.0)),
            Some(number(24.0)),
        ]
    );
}

#[test]
fn infers_missing_solve_dimensions_through_known_quantities() {
    let evaluation = evaluate_source(&[
        "speed=2[mm/s]",
        "total=10[mm]",
        "SOLVE",
        "distance+speed*duration=total",
        "duration=2[s]",
        "FOR distance,duration",
    ]);

    assert_eq!(
        evaluation.solve_solutions[&2],
        [
            length(6.0),
            quantity_value(2.0, RelationDimension::TIME).expect("finite relation fixture"),
        ]
    );
}

#[test]
fn leaves_free_solve_dimensions_unresolved() {
    let evaluation = evaluate_source(&["SOLVE", "x+y=y", "x-y=x", "FOR x,y"]);

    assert!(evaluation.solve_solutions.is_empty());
    assert!(evaluation.assignments.is_empty());
}

#[test]
fn rejects_missing_solve_dimensions_with_conflicting_units() {
    let evaluation = evaluate_source(&["SOLVE", "x=1[mm]", "x=1[s]", "FOR x"]);

    assert!(evaluation.solve_solutions.is_empty());
    assert!(evaluation.assignments.is_empty());
}

#[test]
fn leaves_underdetermined_affine_systems_unsolved() {
    let evaluation = evaluate_source(&["x=0", "y=0", "SOLVE", "x+y=10", "FOR x,y"]);

    assert!(evaluation.solve_solutions.is_empty());
    assert_eq!(evaluation.assignments[0].value, None);
    assert_eq!(evaluation.assignments[1].value, None);
}

#[test]
fn rejects_overflow_when_reducing_affine_comparison() {
    let overflow = expression_lines(&[
        "x=0",
        "limit=1e308",
        "SOLVE",
        "if(limit-(-limit)>0,x,0)=1",
        "FOR x",
    ]);
    let evaluation =
        evaluate_expression_program_details(&overflow, None, &ExternalRelationSymbols::default());
    assert!(evaluation.solve_solutions.is_empty());
    assert_eq!(evaluation.assignments[0].value, None);
}

#[test]
fn leaves_inconsistent_affine_systems_unsolved() {
    let evaluation = evaluate_source(&[
        "x=0", "y=0", "SOLVE", "x+y=10", "x-y=2", "x+y=11", "FOR x,y",
    ]);

    assert!(evaluation.solve_solutions.is_empty());
    assert_eq!(evaluation.assignments[0].value, None);
    assert_eq!(evaluation.assignments[1].value, None);
}

#[test]
fn solves_unique_nonlinear_simultaneous_equations() {
    let evaluation = evaluate_source(&["x=2", "SOLVE", "x*x*x=8", "FOR x", "after=x+1"]);

    let [CurveExpressionValue::Number(solution)] = evaluation.solve_solutions[&1].as_slice() else {
        panic!("expected one numeric nonlinear solution");
    };
    assert!((solution.get() - 2.0).abs() <= EPS_NONLINEAR_VALUE);
    let Some(CurveExpressionValue::Number(after)) = &evaluation.assignments[1].value else {
        panic!("expected evaluated assignment after nonlinear solve");
    };
    assert!((after.get() - 3.0).abs() <= EPS_NONLINEAR_VALUE);
}

#[test]
fn rejects_nonlinear_roots_with_rank_deficient_jacobian() {
    let evaluation = evaluate_source(&["x=0", "SOLVE", "x*x*x=0", "FOR x"]);

    assert!(evaluation.solve_solutions.is_empty());
    assert_eq!(evaluation.assignments.len(), 1);
    assert_eq!(evaluation.assignments[0].value, None);
}

#[test]
fn rejects_nonlinear_systems_with_multiple_roots() {
    let evaluation = evaluate_source(&["x=1", "SOLVE", "x*x=4", "FOR x"]);

    assert!(evaluation.solve_solutions.is_empty());
    assert_eq!(evaluation.assignments.len(), 1);
    assert_eq!(evaluation.assignments[0].value, None);
}

#[test]
fn affine_solver_is_invariant_under_independent_equation_scaling() {
    let mut rows = [
        AffineEquationRow {
            coefficients: vec![1e-15, 0.0],
            rhs: 6e-15,
        },
        AffineEquationRow {
            coefficients: vec![0.0, 1e15],
            rhs: 4e15,
        },
    ];

    let solution =
        crate::decode::with_service_context(|ctx| solve_unique_affine_system(ctx, &mut rows, 2))
            .expect("solve unique affine system")
            .expect("independently scaled unique system");
    assert!((solution[0] - 6.0).abs() <= 1.0e-12);
    assert!((solution[1] - 4.0).abs() <= 1.0e-12);
}

#[test]
fn infers_integral_dimensions_through_sqrt_for_untyped_variables() {
    let block = CurveExpressionSolveBlock {
        equations: vec![CurveExpressionEquation {
            left: "sqrt(area)".to_owned(),
            right: "length".to_owned(),
            dependencies: vec!["area".to_owned(), "length".to_owned()],
            offset: 0,
        }],
        assignments: Vec::new(),
        unknowns: vec![SolveUnknown {
            name: "area".to_owned(),
            solution: None,
        }],
        offset: 0,
        for_offset: 1,
        work_caps: std::collections::BTreeSet::new(),
    };
    let values = BTreeMap::from([("length".to_owned(), length(2.0))]);

    assert_eq!(
        infer_solve_variable_dimensions(
            &block,
            &values,
            &[None],
            RelationEvaluationContext::default(),
        ),
        Some(vec![RelationDimension {
            length: 2,
            mass: 0,
            time: 0,
            angle: 0,
            temperature: 0,
        }]),
    );

    let mut non_integral = block;
    non_integral.equations[0].left = "area".to_owned();
    non_integral.equations[0].right = "sqrt(length)".to_owned();
    assert_eq!(
        infer_solve_variable_dimensions(
            &non_integral,
            &values,
            &[None],
            RelationEvaluationContext::default(),
        ),
        None,
    );
}

#[test]
fn unterminated_solve_block_cannot_create_assignments() {
    let lines = expression_lines(&["before=1", "SOLVE", "false_parameter=2", "after=3"]);

    let program = curve_expression_solve_program(&lines);
    assert!(program.unresolved_control);
    assert!(program.blocks.is_empty());
    let assignments =
        evaluate_expression_program(&lines, None, &ExternalRelationSymbols::default());
    assert_eq!(assignments.len(), 1);
    assert_eq!(assignments[0].parameter_target(), Some(("before", None)));
}

#[test]
fn unresolved_non_smooth_blocks_invalidate_seeds_without_losing_constants() {
    for seed in [-4, 0, 4] {
        for equation in ["min(x,-x)=-2", "mod(x,2)=0"] {
            let lines = expression_lines(&[
                format!("x={seed}"),
                "c=7".to_owned(),
                "SOLVE".to_owned(),
                equation.to_owned(),
                "FOR x".to_owned(),
                "r=x+c".to_owned(),
                "q=c+1".to_owned(),
            ]);
            let evaluation = evaluate_expression_program_details(
                &lines,
                None,
                &ExternalRelationSymbols::default(),
            );
            assert!(evaluation.solve_solutions.is_empty());
            assert_eq!(evaluation.assignments.len(), 4);
            assert_eq!(evaluation.assignments[0].value, None);
            assert_eq!(evaluation.assignments[2].value, None);
            assert_eq!(
                evaluation.assignments[1].value,
                Some(CurveExpressionValue::Number(
                    cadmpeg_ir::scalar::FiniteReal::new(7.0).expect("finite constant")
                ))
            );
            assert_eq!(
                evaluation.assignments[3].value,
                Some(CurveExpressionValue::Number(
                    cadmpeg_ir::scalar::FiniteReal::new(8.0).expect("finite constant expression")
                ))
            );
        }
    }
}

#[test]
fn nonlinear_explicit_zero_is_a_seed_and_failed_blocks_do_not_leak_old_values() {
    for (equation, expected) in [("x*x*x+x=10", Some(2.0)), ("x*x+1=0", None)] {
        let evaluation =
            evaluate_source(&["x=0", "c=7", "SOLVE", equation, "FOR x", "r=x+c", "q=c+1"]);
        if let Some(expected) = expected {
            let [CurveExpressionValue::Number(value)] = evaluation.solve_solutions[&2].as_slice()
            else {
                panic!("explicit numeric zero must initialize the nonlinear solve");
            };
            assert!((value.get() - expected).abs() <= EPS_NONLINEAR_VALUE);
            let Some(CurveExpressionValue::Number(after)) = &evaluation.assignments[2].value else {
                panic!("solved value must supply the dependent relation");
            };
            assert!((after.get() - 9.0).abs() <= EPS_NONLINEAR_VALUE);
        } else {
            assert!(evaluation.solve_solutions.is_empty());
            assert_eq!(evaluation.assignments[0].value, None);
            assert_eq!(evaluation.assignments[2].value, None);
        }
        assert_eq!(
            evaluation.assignments[3].value,
            quantity_value(8.0, RelationDimension::default())
        );
    }
}

#[test]
fn preceding_affine_solution_supplies_the_next_nonlinear_seed() {
    let evaluation = evaluate_source(&[
        "SOLVE",
        "x=2",
        "FOR x",
        "SOLVE",
        "x*x*x+x=10",
        "FOR x",
        "after=x+1",
    ]);
    assert_eq!(evaluation.solve_solutions.len(), 2);
    for offset in [0, 3] {
        let [CurveExpressionValue::Number(value)] = evaluation.solve_solutions[&offset].as_slice()
        else {
            panic!("the ordered solve must supply a numeric result");
        };
        assert!((value.get() - 2.0).abs() <= EPS_NONLINEAR_VALUE);
    }
    let Some(CurveExpressionValue::Number(after)) = &evaluation.assignments[0].value else {
        panic!("the second result must supply the following assignment");
    };
    assert!((after.get() - 3.0).abs() <= EPS_NONLINEAR_VALUE);
}
