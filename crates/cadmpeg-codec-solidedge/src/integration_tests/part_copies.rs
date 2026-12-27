// SPDX-License-Identifier: Apache-2.0

use crate::test_support;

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
            suppressed: false,
            older_classes: false,
        }]);
        let result = test_support::decode(bytes);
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
fn part_copy_result_body_needs_one_design_body_and_no_other_body_feature() {
    use cadmpeg_ir::design::feature::FeatureOperation;
    let copy_state = |suppressed| test_support::Feature::PartCopy {
        plane: false,
        valid_source: true,
        linked: false,
        suppressed,
        older_classes: false,
    };
    let copy = || copy_state(false);
    let change = || test_support::Feature::Part("JMProtrusionFunction");
    let design = "SE 7.0.0.1 Type86";
    let suppressed_change = || test_support::Feature::PartState("JMProtrusionFunction", 0x10);
    for (features, last, roles, resolved) in [
        (vec![copy()], None, vec![design], true),
        (vec![copy()], None, vec![design, design], false),
        (vec![copy()], None, vec!["SE 7.0.0.1 Type96"], false),
        (vec![copy(), copy()], None, vec![design], false),
        (vec![copy(), change()], None, vec![design], false),
        (vec![change(), copy()], None, vec![design], false),
        (vec![copy_state(true)], None, vec![design], false),
        (vec![copy(), suppressed_change()], None, vec![design], true),
        (vec![suppressed_change(), copy()], None, vec![design], true),
        (
            vec![suppressed_change(), copy()],
            Some(10),
            vec![design],
            false,
        ),
    ] {
        let streams = ["PARASOLID/STREAM0.P_B", "PARASOLID/STREAM1.P_B"]
            .into_iter()
            .zip(roles)
            .map(|(name, role)| {
                (
                    name,
                    test_support::role_partition_with_identifier(
                        "MONIKER/BODY_ID_ATTRIB",
                        role,
                        Some(1.0),
                    ),
                )
            })
            .collect::<Vec<_>>();
        let bytes = test_support::feature_document_streams(&features, last, &[], &streams);
        let result = test_support::decode(bytes);
        let ir = result.ir();
        let stated = ir
            .design
            .features
            .iter()
            .filter_map(|feature| match &feature.definition.operation {
                FeatureOperation::Stored { bodies, .. } => bodies.as_deref(),
                _ => None,
            })
            .collect::<Vec<_>>();
        if resolved {
            assert_eq!(stated, [std::slice::from_ref(&ir.geometry.bodies[0].id)]);
        } else {
            assert!(stated.is_empty());
            assert!(result.report().losses.iter().any(|loss| {
                loss.code.local_code() == "feature.part-copy-unread"
                    && loss.message.contains("result body")
            }));
        }
    }
}

#[test]
fn part_copy_document_reads_under_both_class_names_and_needs_a_whole_link() {
    use cadmpeg_ir::design::feature::{FeatureOperation, StoredOrigin};
    let whole = test_support::link_stream(["source.par", "source.par"], [None, None]);
    let header = crate::layout::link_stream_header::LEN;
    for older_classes in [false, true] {
        for (stream, stated) in [
            (whole.clone(), true),
            (whole[..header + 4].to_vec(), false),
            (Vec::new(), false),
        ] {
            let features = [test_support::Feature::PartCopy {
                plane: false,
                valid_source: true,
                linked: true,
                suppressed: false,
                older_classes,
            }];
            let bytes = test_support::feature_document_streams(
                &features,
                None,
                &[],
                &[("JSite4000/\u{1}Ole", stream)],
            );
            let result = test_support::decode(bytes);
            let FeatureOperation::Stored {
                origin: StoredOrigin::Linked(link),
                ..
            } = &result.ir().design.features[0].definition.operation
            else {
                panic!("expected linked stored body")
            };
            assert_eq!(link.document.is_some(), stated, "{older_classes}");
            assert_eq!(
                result.report().losses.iter().any(|loss| {
                    loss.code.local_code() == "feature.part-copy-unread"
                        && loss.message.contains("external document")
                }),
                !stated
            );
        }
    }
}

#[path = "../test_support/body_records.rs"]
pub(super) mod body_records;

#[test]
fn part_copy_placement_follows_the_mirror_slot() {
    use crate::loss::SolidEdgeLossCode;
    use body_records::{copy_document, CopySpec};
    use cadmpeg_ir::design::feature::{FeatureOperation, StoredOrigin};

    let identity = [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ];
    let reflected = [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, -1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ];
    let offset = [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, -1.0, 0.0, 50.0],
        [0.0, 0.0, 1.0, 0.0],
    ];
    let tilted = [
        [0.28, 0.0, -0.96, 60.0],
        [0.0, 1.0, 0.0, 0.0],
        [-0.96, 0.0, -0.28, 80.0],
    ];
    let y = [0.0, 1.0, 0.0];
    for (mirror, plane, scales, expected) in [
        (0, None, [1.0; 3], Some(identity)),
        (0, None, [2.0; 3], Some(identity)),
        (1200, Some(([0.0; 3], y)), [1.0; 3], Some(reflected)),
        (1200, Some(([0.0; 3], y)), [2.0; 3], Some(reflected)),
        (1200, Some(([0.01, 0.025, 0.0], y)), [1.0; 3], Some(offset)),
        (
            1200,
            Some(([0.03, 0.0, 0.04], [0.6, 0.0, 0.8])),
            [1.0; 3],
            Some(tilted),
        ),
        (1200, Some(([0.0, 0.025, 0.0], y)), [2.0; 3], None),
        (0, None, [-1.0; 3], None),
        (0, None, [1.0, 2.0, 1.0], None),
        (1200, Some(([0.0; 3], [0.0, 2.0, 0.0])), [1.0; 3], None),
        (1, None, [1.0; 3], None),
        (1100, None, [1.0; 3], None),
        (999, None, [1.0; 3], None),
    ] {
        let result = test_support::decode(copy_document(&CopySpec {
            mirror,
            plane,
            scales,
            ..CopySpec::default()
        }));
        let FeatureOperation::Stored {
            origin: StoredOrigin::Linked(link),
            native_options,
            ..
        } = &result.ir().design.features[0].definition.operation
        else {
            panic!("expected linked stored body");
        };
        assert_eq!(link.transform.is_some(), expected.is_some());
        if let (Some(actual), Some(expected)) = (link.transform, expected) {
            for (actual, expected) in actual
                .affine_rows()
                .iter()
                .flatten()
                .zip(expected.iter().flatten())
            {
                assert!((actual - expected).abs() < 1e-12);
            }
        }
        assert_eq!(native_options.len(), 4);
        assert!(link.associative.is_none());
        assert!(link.state.is_none());
        for code in [
            SolidEdgeLossCode::FeaturePartCopyAssumed,
            SolidEdgeLossCode::FeaturePartCopyUnread,
        ] {
            assert!(result
                .report()
                .losses
                .iter()
                .any(|loss| loss.code == code.note("").code));
        }
    }
}

#[test]
fn part_copy_keeps_readable_numeric_slots_when_a_scale_does_not_read() {
    use crate::loss::SolidEdgeLossCode;
    use body_records::{copy_document, CopySpec};
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::feature::{FeatureOperation, StoredOrigin};
    use cadmpeg_ir::design::options::NativeOption;

    let result = test_support::decode(copy_document(&CopySpec {
        scales: [f64::NAN, 2.0, 3.0],
        ..CopySpec::default()
    }));
    let FeatureOperation::Stored {
        origin: StoredOrigin::Linked(link),
        native_options,
        ..
    } = &result.ir().design.features[0].definition.operation
    else {
        panic!("expected linked stored body");
    };
    assert!(link.scale.is_none());
    assert!(link.transform.is_none());
    assert_eq!(native_options.len(), 3);
    for (name, expected) in [
        ("copy_scale_y", 2.0),
        ("copy_scale_z", 3.0),
        ("copy_double_4", 1.0),
    ] {
        let key =
            cadmpeg_ir::design::names::CodecName::new(&cadmpeg_ir::codec_id!("solidedge"), name)
                .unwrap();
        let Some(NativeOption::Real(Dimension::Literal(value))) = native_options.get(&key) else {
            panic!("expected native real");
        };
        assert_eq!(value.get(), expected);
    }
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == SolidEdgeLossCode::FeaturePartCopyUnread.note("").code));
}
