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

#[test]
fn part_copy_result_body_requires_a_unique_link_or_a_single_feature_body() {
    use cadmpeg_ir::design::feature::FeatureOperation;
    for (count, copies, linked, expected) in [(1, 1, false, 1), (2, 1, false, 0), (2, 2, true, 2)] {
        let mut features = (0..copies)
            .map(|_| test_support::Feature::PartCopy {
                plane: false,
                valid_source: true,
                linked: false,
            })
            .collect::<Vec<_>>();
        features.push(test_support::Feature::Other("ReferencePlaneObject"));
        let mut streams = (0..count)
            .map(|index| {
                let name = if index == 0 {
                    "PARASOLID/STREAM0.P_B"
                } else {
                    "PARASOLID/STREAM1.P_B"
                };
                (
                    name,
                    test_support::role_partition_with_identifier(
                        "MONIKER/BODY_ID_ATTRIB",
                        "SE 7.0.0.1 Type86",
                        Some(f64::from(index + 1)),
                    ),
                )
            })
            .collect::<Vec<_>>();
        if linked {
            streams.push((
                "PartsLiteData",
                [
                    test_support::body_entry_created_by(0x0030_0803, 1, 2, "Second", "CopyB"),
                    test_support::body_entry_created_by(0x0030_0803, 15, 1, "First", "CopyA"),
                ]
                .concat(),
            ));
        }
        let bytes = test_support::feature_document_streams(
            &features,
            None,
            &[(10, "CopyA"), (11, "CopyB")],
            &streams,
        );
        let result = SolidEdgeCodec
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
            .unwrap();
        let resolved = result
            .ir()
            .design
            .features
            .iter()
            .filter_map(|feature| {
                let FeatureOperation::Stored { bodies, .. } = &feature.definition.operation else {
                    return None;
                };
                bodies.as_ref()
            })
            .collect::<Vec<_>>();
        assert_eq!(resolved.len(), expected);
        if expected == 2 {
            assert_eq!(
                resolved[0],
                &vec![result.ir().geometry.bodies[0].id.clone()]
            );
            assert_eq!(
                resolved[1],
                &vec![result.ir().geometry.bodies[1].id.clone()]
            );
        }
        if expected == 0 {
            assert!(result
                .report()
                .losses
                .iter()
                .any(|loss| loss.code.local_code() == "feature.part-copy-unread"
                    && loss.message.contains("result body")));
        }
    }
}

#[test]
fn part_copy_result_body_is_unread_when_a_later_feature_can_change_it() {
    use cadmpeg_ir::design::feature::FeatureOperation;
    let copy = || test_support::Feature::PartCopy {
        plane: false,
        valid_source: true,
        linked: false,
    };
    let change = || test_support::Feature::Part("JMProtrusionFunction");
    for (features, names, resolved) in [
        (
            vec![copy(), change()],
            [(10, "CopyA"), (11, "Change")],
            false,
        ),
        (
            vec![change(), copy()],
            [(10, "Change"), (11, "CopyA")],
            true,
        ),
    ] {
        let bytes = test_support::feature_document_streams(
            &features,
            None,
            &names,
            &[
                (
                    "PARASOLID/STREAM0.P_B",
                    test_support::role_partition_with_identifier(
                        "MONIKER/BODY_ID_ATTRIB",
                        "SE 7.0.0.1 Type86",
                        Some(1.0),
                    ),
                ),
                (
                    "PartsLiteData",
                    test_support::body_entry_created_by(0x0030_0803, 1, 1, "First", "CopyA"),
                ),
            ],
        );
        let result = SolidEdgeCodec
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
            .unwrap();
        let stated = result.ir().design.features.iter().any(|feature| {
            matches!(
                &feature.definition.operation,
                FeatureOperation::Stored { bodies: Some(bodies), .. } if bodies.len() == 1
            )
        });
        assert_eq!(stated, resolved);
    }
}
