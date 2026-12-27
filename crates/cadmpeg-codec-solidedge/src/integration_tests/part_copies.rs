// SPDX-License-Identifier: Apache-2.0

use crate::test_support;

#[test]
fn part_copy_linked_stored_and_wrong_class() {
    use cadmpeg_ir::design::feature::{FeatureOperation, StoredOrigin};
    for (plane, valid_source, linked) in [
        (true, true, false),
        (false, true, false),
        (true, false, false),
        (false, false, false),
        (true, true, true),
        (false, true, true),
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
        if valid_source && linked && !plane {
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
            let FeatureOperation::Native { native_options, .. } = &feature.definition.operation
            else {
                panic!("expected native part copy");
            };
            assert_eq!(native_options.len(), if valid_source { 4 } else { 0 });
            let code = if valid_source {
                SolidEdgeLossCode::FeaturePartCopyUnread
            } else {
                SolidEdgeLossCode::FeatureKindUnknown
            };
            assert!(result
                .report()
                .losses
                .iter()
                .any(|loss| loss.code == code.note("").code));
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
        linked: true,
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
            match (&result.ir().design.features[0].definition.operation, stated) {
                (
                    FeatureOperation::Stored {
                        origin: StoredOrigin::Linked(link),
                        ..
                    },
                    true,
                ) => assert!(link.document.is_some()),
                (FeatureOperation::Native { native_options, .. }, false) => {
                    assert_eq!(native_options.len(), 4);
                    assert!(result
                        .ir()
                        .model
                        .product_definitions
                        .iter()
                        .any(|definition| !definition.is_root() && definition.unstated.is_some()));
                    assert!(result
                        .report()
                        .losses
                        .iter()
                        .any(|loss| loss.code
                            == SolidEdgeLossCode::FeaturePartCopyUnread.note("").code));
                }
                _ => panic!("a linked copy requires a readable source path"),
            }
        }
    }
}

#[test]
fn part_copy_placement_follows_the_mirror_slot() {
    use crate::loss::SolidEdgeLossCode;
    use crate::test_support::body_records::{copy_document, CopySpec};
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
        let operation = &result.ir().design.features[0].definition.operation;
        let native_options = match (operation, expected) {
            (
                FeatureOperation::Stored {
                    origin: StoredOrigin::Linked(link),
                    native_options,
                    ..
                },
                Some(expected),
            ) => {
                let actual = link.transform.unwrap();
                for (actual, expected) in actual
                    .affine_rows()
                    .iter()
                    .flatten()
                    .zip(expected.iter().flatten())
                {
                    assert!((actual - expected).abs() < 1e-12);
                }
                assert!(link.associative.is_none());
                assert!(link.state.is_none());
                native_options
            }
            (FeatureOperation::Native { native_options, .. }, None) => native_options,
            _ => panic!("placement must read before the copy becomes stored"),
        };
        assert_eq!(native_options.len(), 4);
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
fn a_native_part_copy_keeps_readable_numeric_slots_when_placement_does_not_read() {
    use crate::loss::SolidEdgeLossCode;
    use crate::test_support::body_records::{copy_document, CopySpec};
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::options::NativeOption;

    let result = test_support::decode(copy_document(&CopySpec {
        scales: [f64::NAN, 2.0, 3.0],
        ..CopySpec::default()
    }));
    let FeatureOperation::Native { native_options, .. } =
        &result.ir().design.features[0].definition.operation
    else {
        panic!("expected native part copy");
    };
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

const RESULT_BODY: &str = "result_body";
use crate::feature_list::feature_id;
use crate::loss::SolidEdgeLossCode;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::{CodecName, NativeNameValue};
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::refs::EntityRef;
use cadmpeg_ir::design::selection::{Anchor, Picks};
const FUNCTION: &str = "JMPartCopyFunction";
use crate::test_support::body_records::{copy_document, part_copy_body_record, CopySpec};
use crate::test_support::{body_record, decode};

fn result_option(
    result: &cadmpeg_ir::codec::DecodeResult,
) -> Option<&cadmpeg_ir::design::selection::SetSelection> {
    let FeatureOperation::Stored { native_options, .. } =
        &result.ir().design.features[0].definition.operation
    else {
        panic!("expected stored part copy");
    };
    match native_options
        .get(&CodecName::new(&cadmpeg_ir::codec_id!("solidedge"), RESULT_BODY).unwrap())
    {
        Some(NativeOption::Selection(selection)) => Some(selection),
        None => None,
        _ => panic!("expected result-body selection"),
    }
}

fn assert_result(result: &cadmpeg_ir::codec::DecodeResult, stated: bool) {
    let ir = result.ir();
    let FeatureOperation::Stored { bodies, .. } = &ir.design.features[0].definition.operation
    else {
        panic!("expected stored part copy");
    };
    let expected = stated.then(|| vec![ir.geometry.bodies[0].id.clone()]);
    assert_eq!(*bodies, expected);
    assert!(ir.design.features[0].unstated.is_some());
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| { loss.code == SolidEdgeLossCode::FeaturePartCopyUnread.note("").code }));
    let mut ir = ir.clone();
    ir.source = None;
    let report = cadmpeg_ir::validate::validate_neutral(&ir).unwrap();
    assert!(
        report
            .findings
            .iter()
            .all(|finding| { finding.severity < cadmpeg_ir::report::Severity::Error }),
        "{:?}",
        report.findings
    );
}

#[test]
fn part_copy_text_creator_states_its_unchanged_saved_body() {
    let result = decode(copy_document(&CopySpec {
        records: &[part_copy_body_record(1, "10+1", &[10])],
        ..CopySpec::default()
    }));
    assert_result(&result, true);
    assert!(result_option(&result).is_none());
    assert!(result.report().losses.iter().any(|loss| {
        loss.code == SolidEdgeLossCode::FeaturePartCopyAssumed.note("").code
            && loss.entity.as_deref() == Some(feature_id(10).as_str())
    }));
}

#[test]
fn part_copy_before_a_hole_names_the_final_body_and_the_hole_target() {
    use cadmpeg_ir::design::options::Targets;
    for features in [&[10, 11][..], &[10][..]] {
        let result = decode(copy_document(&CopySpec {
            functions: &[(FUNCTION, false), ("JMHoleFunction", false)],
            records: &[part_copy_body_record(1, "10+1", features)],
            ..CopySpec::default()
        }));
        assert_result(&result, false);
        let selection = result_option(&result).unwrap();
        assert_eq!(selection.at, Anchor::Current);
        let Picks::Named(picks) = &selection.picks else {
            panic!("expected named result body");
        };
        let [pick] = picks.as_slice() else {
            panic!("expected one saved body");
        };
        assert_eq!(
            pick.native.as_ref().unwrap().value,
            NativeNameValue::Integers(vec![1])
        );
        assert_eq!(
            pick.resolved,
            Some(vec![EntityRef::Body(
                result.ir().geometry.bodies[0].id.clone()
            )])
        );
        let FeatureOperation::Hole(hole) = &result.ir().design.features[1].definition.operation
        else {
            panic!("expected hole");
        };
        if features.contains(&11) {
            assert_copy_target(hole.targets.as_ref(), 1);
        } else {
            assert_eq!(hole.targets, Some(Targets::All));
        }
    }
}

#[test]
fn part_copy_unlisted_or_invalid_text_creator_states_no_body() {
    for (text, features) in [("12+1", vec![10]), ("10+1", vec![11]), ("10", vec![10])] {
        let result = decode(copy_document(&CopySpec {
            records: &[part_copy_body_record(1, text, &features)],
            ..CopySpec::default()
        }));
        assert_result(&result, false);
        assert!(result_option(&result).is_none());
    }
}

#[test]
fn part_copy_saved_body_needs_an_active_copy_and_the_end_state() {
    for spec in [
        CopySpec {
            functions: &[(FUNCTION, true)],
            ..CopySpec::default()
        },
        CopySpec {
            functions: &[(FUNCTION, false), ("JMHoleFunction", false)],
            last: Some(10),
            ..CopySpec::default()
        },
    ] {
        let result = decode(copy_document(&CopySpec {
            records: &[part_copy_body_record(1, "10+1", &[10])],
            ..spec
        }));
        assert_result(&result, false);
        assert!(result_option(&result).is_none());
    }
}

#[test]
fn part_copy_missing_saved_body_keeps_its_native_identifier() {
    for saved in [true, false] {
        let result = decode(copy_document(&CopySpec {
            records: &[part_copy_body_record(9, "10+1", &[10])],
            saved,
            ..CopySpec::default()
        }));
        assert_result(&result, false);
        let selection = result_option(&result).unwrap();
        let Picks::Named(picks) = &selection.picks else {
            panic!("expected named result body");
        };
        assert_eq!(selection.at, Anchor::Current);
        assert_eq!(
            picks.as_slice()[0].native.as_ref().unwrap().value,
            NativeNameValue::Integers(vec![9])
        );
        assert!(picks.as_slice()[0].resolved.is_none());
    }
}

#[test]
fn part_copy_unchanged_body_requires_each_later_effect_to_be_accounted_for() {
    for (function, suppressed, other_record, stated) in [
        ("JMHoleFunction", true, false, true),
        ("JMHoleFunction", false, false, false),
        ("JMHoleFunction", false, true, true),
        ("JMThinwallAssocFunctionNew", false, true, false),
        ("UnreadFunction", false, true, false),
        (FUNCTION, false, true, true),
        (FUNCTION, false, false, false),
    ] {
        let mut records = vec![part_copy_body_record(1, "10+1", &[10])];
        if other_record {
            let mut record = body_record(1, 0x0c, 11, &[11], "");
            let at = 8 + crate::layout::part_owner_body_tail::BODY_ID;
            record[at..at + 4].copy_from_slice(&2_u32.to_le_bytes());
            records.push(record);
        }
        let result = decode(copy_document(&CopySpec {
            functions: &[(FUNCTION, false), (function, suppressed)],
            records: &records,
            ..CopySpec::default()
        }));
        assert_result(&result, stated);
        assert_eq!(result_option(&result).is_some(), !stated);
    }
}

#[test]
fn part_copy_record_ignores_only_listed_suppressed_features() {
    for (other, suppressed, stated) in [(11, true, true), (11, false, false), (99, true, false)] {
        let result = decode(copy_document(&CopySpec {
            functions: &[(FUNCTION, false), ("JMHoleFunction", suppressed)],
            records: &[part_copy_body_record(1, "10+1", &[10, other])],
            ..CopySpec::default()
        }));
        assert_result(&result, stated);
        assert_eq!(result_option(&result).is_some(), !stated);
    }
}

#[test]
fn part_copy_other_body_proof_needs_a_different_body_identifier() {
    for other_body in [1, 2] {
        let result = decode(copy_document(&CopySpec {
            functions: &[(FUNCTION, false), ("JMHoleFunction", false)],
            records: &[
                part_copy_body_record(1, "10+1", &[10]),
                part_copy_body_record(other_body, "99+1", &[11]),
            ],
            ..CopySpec::default()
        }));
        assert_result(&result, other_body == 2);
        assert_eq!(result_option(&result).is_some(), other_body == 1);
    }
}

fn assert_copy_target(targets: Option<&cadmpeg_ir::design::options::Targets>, body: u32) {
    let Some(cadmpeg_ir::design::options::Targets::Selected(selection)) = targets else {
        panic!("expected one input body target");
    };
    assert_eq!(selection.at, Anchor::Input);
    let Picks::Named(picks) = &selection.picks else {
        panic!("expected named body");
    };
    let [pick] = picks.as_slice() else {
        panic!("expected one body");
    };
    assert_eq!(
        pick.native.as_ref().unwrap().value,
        NativeNameValue::Integers(vec![i64::from(body)])
    );
    assert!(pick.resolved.is_none());
}

#[test]
fn a_placed_copy_names_only_its_body_as_a_later_hole_target() {
    let result = decode(copy_document(&CopySpec {
        functions: &[(FUNCTION, false), ("JMHoleFunction", false)],
        records: &[part_copy_body_record(1, "10+1", &[10, 11]), {
            let mut record = body_record(1, 0x0c, 99, &[99], "");
            let at = crate::layout::part_owner_body_record::LEN
                + crate::layout::part_owner_body_tail::BODY_ID;
            record[at..at + 4].copy_from_slice(&2_u32.to_le_bytes());
            record
        }],
        mirror: 1200,
        plane: Some(([0.0, 0.025, 0.0], [0.0, 1.0, 0.0])),
        body_ids: &[1, 2],
        ..CopySpec::default()
    }));
    let ir = result.ir();
    let FeatureOperation::Stored {
        origin: cadmpeg_ir::design::feature::StoredOrigin::Linked(link),
        ..
    } = &ir.design.features[0].definition.operation
    else {
        panic!("expected stored copy");
    };
    assert!((link.transform.unwrap().affine_rows()[1][3] - 50.0).abs() < 1e-12);
    let FeatureOperation::Hole(hole) = &ir.design.features[1].definition.operation else {
        panic!("expected hole");
    };
    assert_copy_target(hole.targets.as_ref(), 1);
    assert_eq!(ir.geometry.bodies.len(), 2);
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == SolidEdgeLossCode::FeatureBooleanTargetAssumed.note("").code));
}

#[test]
fn a_part_without_a_copy_keeps_feature_and_body_order() {
    let result = decode(copy_document(&CopySpec {
        functions: &[("JMProtrusionFunction", false), ("JMHoleFunction", false)],
        records: &[],
        body_ids: &[1, 2],
        ..CopySpec::default()
    }));
    let ir = result.ir();
    assert_eq!(
        ir.design
            .features
            .iter()
            .map(|feature| &feature.id)
            .collect::<Vec<_>>(),
        [&feature_id(10), &feature_id(11)]
    );
    assert_eq!(
        ir.geometry
            .bodies
            .iter()
            .map(|body| &body.id)
            .collect::<Vec<_>>(),
        [&crate::brep::body_id(0, 2), &crate::brep::body_id(1, 2)]
    );
    assert!(result.report().losses.iter().all(|loss| loss.code
        != SolidEdgeLossCode::FeaturePartCopyAssumed.note("").code
        && loss.code != SolidEdgeLossCode::FeaturePartCopyUnread.note("").code));
}

#[test]
fn a_copy_target_requires_one_record_and_an_earlier_active_creator() {
    for (creator, suppressed, second) in [
        ("10+1", false, true),
        ("10+1", true, false),
        ("12+1", false, false),
    ] {
        let mut records = vec![part_copy_body_record(1, creator, &[10, 11])];
        if second {
            records.push(part_copy_body_record(2, "10+1", &[10, 11]));
        }
        let result = decode(copy_document(&CopySpec {
            functions: &[(FUNCTION, suppressed), ("JMHoleFunction", false)],
            records: &records,
            body_ids: &[1, 2],
            ..CopySpec::default()
        }));
        let FeatureOperation::Hole(hole) = &result.ir().design.features[1].definition.operation
        else {
            panic!("expected hole");
        };
        let Some(cadmpeg_ir::design::options::Targets::Selected(selection)) = &hole.targets else {
            panic!("expected unread target");
        };
        assert!(matches!(selection.picks, Picks::Unread));
    }
}
