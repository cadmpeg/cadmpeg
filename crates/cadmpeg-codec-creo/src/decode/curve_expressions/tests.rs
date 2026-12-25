// SPDX-License-Identifier: Apache-2.0

fn expression_record(payload: &[u8]) -> crate::curve::CurveExpressionRecord {
    crate::curve::expression_records(payload)
        .pop()
        .expect("complete curve expression")
}

#[test]
fn curve_expression_frame_admits_only_finite_local_origin() {
    let payload = b"\xe0\x00entity(crv_fr_eqn)\0\xe3\xe0\x01id\0\x07\
        \xe0\x02local_sys\0\xf9\x04\x03\xe4\x0f\x0f\x0f\x0f\x0f\x18\xe5\x0f\x0f\x0f\
        \xe0\x0aexpression\0\xf8\x03r=5\0theta=0-t*360\0z=-2+10*t\0";
    let record = expression_record(payload);
    let slots = record
        .local_system
        .as_ref()
        .expect("local system")
        .explicit_slots
        .expect("explicit slots");
    let mut nonfinite = slots.get();
    nonfinite[9] = f64::NAN;
    assert!(cadmpeg_ir::units::FiniteVector::new(nonfinite).is_none());

    let helix =
        crate::decode::with_service_context(|ctx| crate::curve::expression_helix(ctx, &record))
            .expect("decode the expression helix")
            .expect("affine helix");
    let frame = super::curve_expression_frame(&record).expect("orthogonal frame");
    assert!(super::curve_expression_helix_definition(frame, &helix).is_some());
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
fn curve_expression_unique_name_keeps_its_spelling() {
    let payload = b"\xe0\x00entity(crv_fr_eqn)\0\xe3\xe0\x01id\0\x07\
        \xe0\x0aexpression\0\xf8\x01a=1\0";
    let record = expression_record(payload);
    let names = { super::curve_expression_parameter_names(&record.assignments) }
        .expect("compute the curve expression parameter names");
    assert_eq!(names, vec![Some("a".to_owned())]);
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

#[test]
fn curve_expression_assignment_indices_map_each_name() {
    let payload = b"\xe0\x00entity(crv_fr_eqn)\0\xe3\xe0\x01id\0\x07\
        \xe0\x0aexpression\0\xf8\x02a=1\0b=2\0";
    let record = expression_record(payload);
    let indices = super::curve_expression_assignment_indices(&record);
    let (by_name, unique) = (indices.by_name, indices.unique);
    assert_eq!(by_name.len(), 2);
    assert_eq!(unique.len(), 2);
}

#[test]
fn curve_expression_transfer_emits_one_feature() {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

    let payload = b"\xe0\x00entity(crv_fr_eqn)\0\xe3\xe0\x01id\0\x07\
        \xe0\x0aexpression\0\xf8\x01a=1\0";
    let record = expression_record(payload);
    let run = |policy: DecodePolicy| {
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(payload, &arena, &policy)
            .expect("root input fits the limit");
        let mut scan = crate::test_support::empty_container_scan();
        scan.curves.expressions.push(record.clone());
        let mut ir = cadmpeg_ir::document::CadIr::empty();
        let mut annotations = cadmpeg_ir::AnnotationBuilder::new();
        let mut carriers = crate::decode::source_carriers::SourceUnitCarriers::new(None);
        super::transfer_curve_expression_features(
            &ctx,
            &scan,
            &mut ir,
            &mut annotations,
            &std::collections::BTreeMap::new(),
            &mut carriers,
        )
    };
    assert_eq!(
        run(DecodePolicy::service()).expect("transfer curve expression features"),
        1
    );
}
