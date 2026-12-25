// SPDX-License-Identifier: Apache-2.0
use crate::feature::maps::BodyForm;
use crate::feature::operation::{Operation, TrimSide};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

use crate::{
    feature::{history::History, split, ProjectionIndex},
    test_support::split::trim_fixture,
};

#[test]
fn surface_trim_reads_its_side_and_uses_the_input_body_as_result() {
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).expect("context");
    let (source, properties) = trim_fixture();
    let index = ProjectionIndex {
        properties: properties
            .iter()
            .map(|p| {
                (
                    (p.identity.segment_token.as_str(), p.identity.record_ordinal),
                    Some(p),
                )
            })
            .collect(),
        ..ProjectionIndex::default()
    };
    let mut losses = Vec::new();
    let result = split::project(
        &ctx,
        &source,
        None,
        &index,
        &History::default(),
        &mut losses,
    )
    .expect("projection")
    .expect("projected trim");
    let operations = index.operations.borrow();
    let Operation::Trim {
        targets,
        tools,
        keep,
    } = operations.get(&source.id()).expect("trim operation")
    else {
        panic!("trim")
    };
    assert!(matches!(keep, TrimSide::Reverse));
    assert!(matches!(&targets.form, BodyForm::One(native) if *native == properties[7].id()));
    assert!(matches!(&tools.form, BodyForm::One(native) if *native == properties[10].id()));
    assert_eq!(result.native_ref, properties[5].id());
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code.local_code(),
        "feature.split-trim-side-assumed"
    );
    assert_eq!(
        losses[0].code,
        crate::loss::InventorLossCode::FeatureSplitTrimSideAssumed
            .note("test")
            .code
    );
}
