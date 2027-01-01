// SPDX-License-Identifier: Apache-2.0

use crate::draft::tests::point;
use crate::draft::tests::point_draft;
use crate::draft::DraftError;
use cadmpeg_ir::annotations::Annotations;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::Exactness;

#[test]
fn adding_accounting_preserves_entities_and_commits_exactness() {
    let identity = "test:model:point#accounted";
    let mut draft = point_draft(identity).with_accounting();
    assert_eq!(draft.geometry().points, vec![point(identity)]);
    assert_eq!(
        draft.insert(point(identity)),
        Err(DraftError::IdentityCollision(identity.into()))
    );
    draft.exactness(identity, Exactness::Derived);
    let placed = "test:model:point#placed";
    let stated = "test:model:point#stated";
    let position = cadmpeg_ir::field_name!("position");
    for id in [placed, stated] {
        draft.insert(point(id)).unwrap();
    }
    draft.derived_field(placed, position.clone());
    let mut base = CadIr::empty();
    let mut annotations = Annotations::default();
    draft
        .commit(
            &mut base,
            &mut annotations,
            &cadmpeg_core::decode::test_support::service_decode_context(),
        )
        .unwrap()
        .unwrap();

    assert_eq!(base.geometry.points, [identity, placed, stated].map(point));
    assert_eq!(
        annotations.exactness()[identity].entity(),
        Exactness::Derived
    );
    let note = &annotations.exactness()[placed];
    assert_eq!(note.entity(), Exactness::ByteExact);
    assert_eq!(
        note.fields().iter().collect::<Vec<_>>(),
        [(&position, &Exactness::Derived)]
    );
    assert!(!annotations.exactness().contains_key(stated));
}

#[test]
fn rejected_accounted_draft_does_not_retain_the_annotation_copy() {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    let identity = "test:model:point#existing";
    let mut base = CadIr::empty();
    base.geometry.points.push(point(identity));
    let mut builder = cadmpeg_ir::annotations::AnnotationBuilder::new();
    builder.exactness(identity, Exactness::Inferred);
    let mut annotations = builder.build();
    let before = (base.clone(), annotations.clone());
    let mut draft = point_draft(identity).with_accounting();
    draft.exactness(identity, Exactness::Derived);
    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::service();
    policy.limits.max_retained_bytes = u64::try_from(identity.len()).unwrap();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    assert_eq!(
        draft.commit(&mut base, &mut annotations, &ctx).unwrap(),
        Err(DraftError::IdentityCollision(identity.into()))
    );
    assert_eq!((base, annotations), before);
    ctx.finish_session().unwrap();
}
