// SPDX-License-Identifier: Apache-2.0

fn expression_record(payload: &[u8]) -> crate::curve::CurveExpressionRecord {
    crate::curve::expression_records(payload)
        .pop()
        .expect("complete curve expression")
}

#[test]
fn assignments_that_read_each_other_have_cyclic_edges() {
    let payload = b"\xe0\x00entity(crv_fr_eqn)\0\xe3\xe0\x01id\0\x07\
        \xe0\x0aexpression\0\xf8\x05a=e\0b=c+d\0c=d\0d=c\0e=1\0";
    let record = expression_record(payload);
    let indices = super::curve_expression_assignment_indices(&record);
    // `b` leads to the cycle of `c` and `d`, and `a` to no cycle.
    assert_eq!(
        super::curve_expression_cyclic_edges(&record, &indices.unique),
        std::collections::HashSet::from([(2, 3), (3, 2)])
    );
}

#[test]
fn an_assignment_that_reads_itself_has_a_cyclic_edge() {
    let payload = b"\xe0\x00entity(crv_fr_eqn)\0\xe3\xe0\x01id\0\x07\
        \xe0\x0aexpression\0\xf8\x02a=b+1\0b=b+1\0";
    let record = expression_record(payload);
    let indices = super::curve_expression_assignment_indices(&record);
    assert_eq!(
        super::curve_expression_cyclic_edges(&record, &indices.unique),
        std::collections::HashSet::from([(1, 1)])
    );
}

#[test]
fn curve_expression_repeated_names_get_occurrence_suffixes() {
    let payload = b"\xe0\x00entity(crv_fr_eqn)\0\xe3\xe0\x01id\0\x07\
        \xe0\x0aexpression\0\xf8\x02a=1\0a=2\0";
    let record = expression_record(payload);
    let names = { super::curve_expression_parameter_names(&record.assignments) }
        .expect("compute the curve expression parameter names");
    assert_eq!(names, vec![Some("a#1".to_owned()), Some("a#2".to_owned())]);
}
