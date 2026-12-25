// SPDX-License-Identifier: Apache-2.0

use super::{associated_point, with_expand, CandidateError, DecodeContext};
use crate::chunks::ArchiveVersion;
use crate::test_support::test_dump::{
    object_record_with_payload, point_payload, scan_with_objects, set_test_units, POINT_CLASS,
};

/// Decodes as the member at source order 0 of an instance expansion.
fn select_instance_member(context: &mut DecodeContext<'_>) {
    context.instance_selection = Some(
        super::super::InstanceSelection::new(
            0,
            &["root".to_string()],
            crate::wire::Uuid::from_wire([0x51; 16]),
            cadmpeg_ir::transform::Transform::identity(),
        )
        .expect("valid selection key"),
    );
}

#[test]
fn top_level_objects_do_not_count_toward_the_instance_entity_limit() {
    let point = object_record_with_payload(
        ArchiveVersion::V5,
        1,
        POINT_CLASS,
        &point_payload([2.0, 0.0, 0.0]),
    );
    let brep = object_record_with_payload(
        ArchiveVersion::V5,
        0x10,
        crate::brep::ON_BREP.to_wire(),
        &crate::test_support::test_archive::brep_payload(false),
    );
    let mut scan = scan_with_objects(&[point, brep]);
    set_test_units(&mut scan, 1.0);
    let decode = |limits| {
        with_expand(&scan, |expand| {
            let mut context = DecodeContext::new(
                cadmpeg_ir::codec::Codec::native_token(&crate::RhinoCodec),
                &scan,
                expand,
            )
            .expect("transaction");
            context.set_expansion_limits(limits);
            context
                .decode_geometry()
                .expect("top-level objects ignore the instance entity limit");
            assert!(!context
                .report
                .phase_warnings
                .messages()
                .any(|message| message
                    .contains("document instance entity budget exceeded (MAX_INSTANCE_ENTITIES)")));
            assert_eq!(context.expansion_budget.entities, 0);
            context.session.document().clone()
        })
    };
    let ir = decode([16, 16, 0]);
    assert_eq!(ir.geometry.bodies.len(), 2);
    assert_eq!(ir, decode([1 << 20; 3]));
}

/// Decodes `object` as an instance member with room for `entities` entities and
/// asserts that the decode leaves the member out with `warning`.
#[track_caller]
fn assert_instance_member_skipped(
    object: Vec<u8>,
    entities: usize,
    expectation: &str,
    warning: &str,
    is_left_out: impl FnOnce(&cadmpeg_ir::document::CadIr) -> bool,
) {
    let mut scan = scan_with_objects(&[object]);
    set_test_units(&mut scan, 1.0);
    with_expand(&scan, |expand| {
        let mut context = DecodeContext::new(
            cadmpeg_ir::codec::Codec::native_token(&crate::RhinoCodec),
            &scan,
            expand,
        )
        .expect("transaction");
        context.set_expansion_limits([16, 16, entities]);
        select_instance_member(&mut context);
        context.decode_geometry().expect(expectation);
        assert!(is_left_out(context.session.document()));
        assert!(context
            .report
            .phase_warnings
            .messages()
            .any(|message| message.contains(warning)));
        assert_eq!(expand.ctx().resource_refusal(), None);
    });
}

#[test]
fn point_commit_skips_the_instance_member_at_the_local_entity_limit() {
    let object = object_record_with_payload(
        ArchiveVersion::V5,
        1,
        POINT_CLASS,
        &point_payload([2.0, 0.0, 0.0]),
    );
    assert_instance_member_skipped(
        object,
        4,
        "five point entities exceeding four skip the point",
        "document instance entity budget exceeded (MAX_INSTANCE_ENTITIES)",
        |ir| ir.geometry.points.is_empty(),
    );
}

#[test]
fn instance_member_candidate_is_rejected_at_the_local_entity_limit() {
    let scan = scan_with_objects(&[]);
    with_expand(&scan, |expand| {
        let mut context = DecodeContext::new(
            cadmpeg_ir::codec::Codec::native_token(&crate::RhinoCodec),
            &scan,
            expand,
        )
        .expect("transaction");
        context.set_expansion_limits([16, 16, 0]);
        select_instance_member(&mut context);
        let error = context
            .validate_candidate(|ir, _| {
                ir.geometry
                    .points
                    .push(associated_point("rhino:test:point#one", "one"));
            })
            .expect_err("candidate exceeds zero entities");
        assert!(matches!(&error, CandidateError::Admission(message)
            if message == "document instance entity budget exceeded (MAX_INSTANCE_ENTITIES)"));
        assert!(context.session.document().geometry.points.is_empty());
        assert_eq!(expand.ctx().resource_refusal(), None);
    });
}
