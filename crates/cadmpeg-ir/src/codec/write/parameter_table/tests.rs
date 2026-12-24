// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::design::dimension::{ParameterRef, RefTarget};
use crate::design::expr::{Neutral, Node};

/// Parameter `n`, whose expression is the sum of `reads`.
fn parameter(n: usize, reads: &[usize]) -> (ParameterId, Option<Expression>) {
    let sum = reads
        .iter()
        .map(|&read| {
            Node::Reference(ParameterRef {
                target: RefTarget::Parameter(id(read)),
                through: None,
            })
        })
        .reduce(|sum, read| Node::add(sum, crate::design::expr::AddOp::Add, read));
    (id(n), sum.map(|sum| Expression::Neutral(Neutral(sum))))
}

fn id(n: usize) -> ParameterId {
    ParameterId::mint(format!("test:table:parameter#{n}")).expect("identity grammar")
}

/// The rows of the table of `parameters`, each with whether its expression
/// states it, the positions it leaves out, and those that close a cycle. The
/// parameters `valued` have a stored value.
fn table(
    parameters: &[(ParameterId, Option<Expression>)],
    valued: &[usize],
) -> (Vec<(usize, bool)>, Vec<usize>, Vec<usize>) {
    let list = parameters
        .iter()
        .map(|(id, expression)| (id, expression.as_ref()))
        .collect::<Vec<_>>();
    let table = parameter_table(
        &list,
        |_, expression| expression.ok_or("no expression"),
        |_, expression, table| {
            for read in expression.references() {
                assert!(table.held(read.local().unwrap()).is_some());
            }
            Ok::<_, &str>(())
        },
        |index, _| valued.contains(&index).then_some(()),
    );
    let rows = table.rows.iter();
    (
        rows.map(|row| (row.index, row.instead.is_none())).collect(),
        table.omitted.iter().map(|(index, _)| *index).collect(),
        table.cycle_breaks().collect(),
    )
}

#[test]
fn a_parameter_comes_after_those_it_reads_and_else_in_list_order() {
    let list = [
        parameter(0, &[2]),
        parameter(1, &[]),
        parameter(2, &[3]),
        parameter(3, &[]),
    ];
    let (rows, omitted, broken) = table(&list, &[1, 3]);
    assert_eq!(rows, [(1, false), (3, false), (2, true), (0, true)]);
    assert!(omitted.is_empty() && broken.is_empty());
}

#[test]
fn a_reader_of_an_omitted_parameter_falls_back_to_its_value_and_its_readers_keep_theirs() {
    let list = [
        parameter(0, &[1]),
        parameter(1, &[2]),
        parameter(2, &[3]),
        parameter(3, &[]),
    ];
    let (rows, omitted, broken) = table(&list, &[1]);
    assert_eq!(rows, [(1, false), (0, true)]);
    assert_eq!(omitted, [3, 2]);
    assert!(broken.is_empty());
}

#[test]
fn one_member_of_a_cycle_takes_its_value_and_a_reader_of_the_cycle_does_not() {
    let list = [
        parameter(0, &[1]),
        parameter(1, &[2]),
        parameter(2, &[1]),
        parameter(3, &[3]),
    ];
    let (rows, omitted, broken) = table(&list, &[0, 1, 2]);
    assert_eq!(rows, [(1, false), (0, true), (2, true)]);
    assert_eq!(omitted, [3]);
    assert_eq!(broken, [1, 3]);
}

#[test]
fn a_cycle_is_closed_at_its_first_parameter_with_a_stored_value() {
    let list = [
        parameter(0, &[1]),
        parameter(1, &[2]),
        parameter(2, &[0]),
        parameter(3, &[0]),
    ];
    let (rows, omitted, broken) = table(&list, &[1, 2]);
    assert_eq!(rows, [(1, false), (0, true), (2, true), (3, true)]);
    assert!(omitted.is_empty());
    assert_eq!(broken, [1]);
}

#[test]
fn a_parameter_without_a_form_closes_no_cycle() {
    let list = [parameter(0, &[1]), parameter(1, &[0])];
    let list = list
        .iter()
        .map(|(id, expression)| (id, expression.as_ref()))
        .collect::<Vec<_>>();
    let table = parameter_table(
        &list,
        |index, _| (index == 0).then_some(()).ok_or("no form"),
        |_, (), _| Ok(()),
        |_, _| Some(()),
    );
    let instead = table.rows.iter().map(|row| (row.index, &row.instead));
    assert_eq!(
        instead.collect::<Vec<_>>(),
        [(1, &Some(NoExpression::NoForm("no form"))), (0, &None)]
    );
}
