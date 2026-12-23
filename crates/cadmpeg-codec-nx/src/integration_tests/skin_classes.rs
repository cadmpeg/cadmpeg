// SPDX-License-Identifier: Apache-2.0
//! `SKIN` operations resolve their parameter-class selector instead of defaulting to `Loft`.

use cadmpeg_ir::codec::{Codec, CodecBackend, DecodeOptions};
use cadmpeg_ir::design::feature::{FeatureOperation, OperationFamily};
use std::io::Cursor;

#[test]
fn skin_operations_dispatch_by_parameter_class_and_not_as_loft() {
    let part = crate::test_support::test_om::composed_feature_history_payload_with_classes(
        &[
            (&[0xff; 4], "SKIN", vec![3, 0, 0, 1, 0]),
            (&[0xff; 4], "SKIN", vec![4, 0, 0, 1, 0]),
            (&[0xff; 4], "SKIN", vec![5, 0, 0, 1, 0]),
            (&[0xff; 4], "SKIN", vec![99, 0, 0, 1, 0]),
        ],
        &[
            "UGS::FF_SWEPT_PARMS",
            "UGS::FF_RULED_PARMS",
            "UGS::FF_BOUNDED_PLANE_PARMS",
        ],
        &[],
    );
    let file =
        crate::test_support::test_prt::prt_with_named_payloads(&[("/Root/UG_PART/UG_PART", part)]);
    let decoded = crate::NxCodec
        .decode(&mut Cursor::new(file), &DecodeOptions::default())
        .expect("synthesized SKIN part should decode");
    let ir = decoded.ir();
    let skin_features = ir
        .design
        .features
        .iter()
        .filter(|feature| feature.name.as_deref() == Some("SKIN"))
        .collect::<Vec<_>>();
    assert_eq!(skin_features.len(), 4);

    let families = skin_features[..3]
        .iter()
        .map(|feature| match &feature.definition.operation {
            FeatureOperation::Unresolved { family, .. } => *family,
            other => panic!("expected unresolved operation, got {other:?}"),
        })
        .collect::<Vec<_>>();
    assert_eq!(
        families,
        [
            OperationFamily::Sweep,
            OperationFamily::ImplicitSweep,
            OperationFamily::Patch,
        ]
    );
    assert!(!families.contains(&OperationFamily::Loft));
    assert!(matches!(
        &skin_features[3].definition.operation,
        FeatureOperation::Native { kind, .. } if kind.as_str() == "nx:SKIN"
    ));

    crate::test_support::with_decode_context(|ctx| {
        assert!(<crate::NxCodec as CodecBackend>::validate_native(
            ctx,
            cadmpeg_ir::codec::Codec::native_token(&crate::NxCodec),
            ir,
            None
        )
        .unwrap()
        .is_empty());
    });
}
