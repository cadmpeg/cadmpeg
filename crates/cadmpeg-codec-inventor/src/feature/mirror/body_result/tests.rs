// SPDX-License-Identifier: Apache-2.0

use crate::feature::maps::BodyDecision;
use crate::feature::operation::Operation;
use crate::record_identity::Located;
use crate::test_support::mirror::new_body_form;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

#[test]
fn mirror_new_body_uses_the_source_collection_and_generated_result() {
    let (fixture, source) = new_body_form();
    let resolved = fixture
        .index()
        .resolve(&source, &fixture.label, |_| None)
        .expect("new body");
    let Operation::MirrorBodies {
        source: selected, ..
    } = resolved.operation
    else {
        panic!("mirror shape")
    };
    assert!(
        matches!(selected.decision, BodyDecision::Local { native, names }
        if native == fixture.properties[2].id() && names == vec![fixture.properties[3].id()])
    );
    assert_eq!(
        resolved.result.expect("result").bodies[0].as_str(),
        fixture.properties.last().expect("output").id()
    );
}

#[test]
fn body_copy_refusals_emit_the_pinned_instance_map_loss() {
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).expect("context");
    for (name, fixture, source) in crate::test_support::mirror::body_copy_refusal_cases() {
        let mut refusal = None;
        assert!(
            fixture
                .index()
                .project(
                    &ctx,
                    &source,
                    &fixture.label,
                    |_| None,
                    |value| refusal = Some(value),
                    |_| {}
                )
                .is_none(),
            "{name}"
        );
        let losses =
            super::super::native_losses(&[source], crate::feature::node::Nodes::EMPTY, &[refusal]);
        assert_eq!(losses.len(), 1, "{name}");
        assert_eq!(
            losses[0].code.local_code(),
            "feature.mirror-instance-map-native",
            "{name}"
        );
    }
}

#[test]
fn replacement_boolean_bytes_select_the_historical_body_and_offset_plane() {
    let (mut fixture, source) = crate::test_support::mirror::replacement_form();
    let mut bytes = crate::test_support::test_fixtures::content_at(102, 19, &[]);
    bytes.extend_from_slice(&0_u32.to_le_bytes());
    bytes.extend_from_slice(&0_u32.to_le_bytes());
    bytes.push(1);
    let parsed = crate::test_support::test_fixtures::parse(&bytes, |ctx, source| {
        crate::feature::parse_boolean(ctx, source, 19)
    })
    .expect("true Boolean bytes");
    fixture.properties[1] = Located::new(
        parsed,
        crate::record_identity::RecordTypeId::from_bytes(crate::feature::BOOLEAN_TYPE),
        fixture.properties[1].identity.segment_token.clone(),
        102,
    );
    let resolved = fixture
        .index()
        .resolve(&source, &fixture.label, |_| None)
        .expect("replacement");
    let Operation::MirrorBodies {
        source: selected,
        plane,
    } = resolved.operation
    else {
        panic!("mirror shape")
    };
    assert!(
        matches!(selected.decision, BodyDecision::Local { native, names }
        if native == fixture.properties[2].id() && names == vec![fixture.properties[3].id()])
    );
    assert_eq!(
        plane.origin.get(),
        cadmpeg_ir::math::Point3::new(20.0, 0.0, 0.0)
    );
    assert_eq!(
        plane.normal,
        cadmpeg_ir::units::UnitVector3::normalized(cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0))
            .expect("normal")
    );
    assert_eq!(plane.record, fixture.planes[0].id());
    assert_eq!(
        resolved.result.expect("result").bodies[0].as_str(),
        fixture.properties[3].id()
    );
}

#[test]
fn mirror_source_resolves_to_the_current_body_of_its_wrapper() {
    let (fixture, source) = new_body_form();
    let body = cadmpeg_ir::ids::BodyId::mint("inventor:brep:entity#1").expect("body id");
    let joined = std::collections::HashMap::from([(fixture.properties[3].id(), body.clone())]);
    let source_after = |bodies: &std::collections::HashMap<_, _>| {
        let mut operation = fixture
            .index()
            .resolve(&source, &fixture.label, |_| None)
            .expect("new body")
            .operation;
        operation.resolve(bodies, &std::collections::HashSet::new(), None, false);
        let Operation::MirrorBodies { source, .. } = operation else {
            panic!("mirror shape")
        };
        source.decision
    };
    let BodyDecision::Named { bodies, native } = source_after(&joined) else {
        panic!("resolved source")
    };
    assert_eq!(&bodies[..], &[body]);
    assert_eq!(native, fixture.properties[2].id());
    // A wrapper without a current body leaves the source unresolved.
    assert!(matches!(
        source_after(&std::collections::HashMap::new()),
        BodyDecision::Local { .. }
    ));
}
