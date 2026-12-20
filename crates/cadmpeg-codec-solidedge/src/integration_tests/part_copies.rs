// SPDX-License-Identifier: Apache-2.0

use crate::{test_support, SolidEdgeCodec};
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use std::io::Cursor;

#[test]
fn part_copy_linked_stored_and_wrong_class() {
    use cadmpeg_ir::design::feature::{FeatureOperation, StoredOrigin};
    for (plane, valid_source, linked) in [
        (true, true, false),
        (false, true, false),
        (true, false, false),
        (true, true, true),
    ] {
        let bytes = test_support::feature_document(&[test_support::Feature::PartCopy {
            plane,
            valid_source,
            linked,
        }]);
        let result = SolidEdgeCodec
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
            .unwrap();
        let feature = &result.ir().design.features[0];
        if valid_source {
            let FeatureOperation::Stored {
                bodies,
                origin: StoredOrigin::Linked(link),
                native_options,
                ..
            } = &feature.definition.operation
            else {
                panic!("expected linked stored body")
            };
            assert!(bodies.is_none());
            assert!(link.source.is_none());
            assert_eq!(link.document.is_some(), linked);
            assert_eq!(link.scale.unwrap().get(), 1.0);
            let codes: Vec<_> = result
                .report()
                .losses
                .iter()
                .map(|loss| loss.code.local_code())
                .collect();
            assert!(codes.contains(&"feature.part-copy-assumed"));
            assert!(codes.contains(&"feature.part-copy-unread"));
            assert!(!codes.contains(&"feature.kind-unknown"));
            assert_eq!(native_options.len(), 4);
        } else {
            assert!(matches!(
                feature.definition.operation,
                FeatureOperation::Native { .. }
            ));
        }
        assert!(feature.unstated.is_some());
        let mut ir = result.ir().clone();
        ir.source = None;
        let report = cadmpeg_ir::validate::validate_neutral(&ir).unwrap();
        assert!(
            report
                .findings
                .iter()
                .all(|f| f.severity < cadmpeg_ir::report::Severity::Error),
            "{:?}",
            report.findings
        );
    }
}
