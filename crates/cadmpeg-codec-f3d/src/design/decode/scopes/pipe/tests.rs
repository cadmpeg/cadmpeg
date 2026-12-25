// SPDX-License-Identifier: Apache-2.0

use crate::records::feature::scope::DesignScopePayload;
use crate::test_support::pipe::{Config, Fixture, Layout, References, SectionFrame};
use cadmpeg_core::serde_erase::json;

fn exact_prefix(
    bytes: &[u8],
    start: usize,
) -> Option<crate::records::feature::path_features::DesignPipeConstruction> {
    super::pipe_prefix(bytes, start)?.construction()
}

#[test]
fn pipe_source_binds_group_with_three_byte_flag_block() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let native = Fixture::new(Config {
        group_flags: &[1, 0, 0],
        ..Default::default()
    })
    .decode(&ctx)
    .unwrap();
    let group = &native.design_construction_operand_groups[0];
    assert_eq!(
        group.paired_byte_offset - group.frame.opaque_index_offset(),
        53
    );
    assert!(matches!(
        native.design_parameter_scopes[0].payload(),
        DesignScopePayload::Pipe(Some(_))
    ));
}

#[test]
fn pipe_source_uses_structural_prefixes_and_canonical_owners() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    for legacy in [false, true] {
        for hollow in [false, true] {
            for renumber in [false, true] {
                for variant in [false, true] {
                    let fixture = Fixture::new(Config {
                        legacy,
                        hollow,
                        variant,
                        layout: Layout {
                            shift_lanes: true,
                            renumber,
                            ..Default::default()
                        },
                        ..Default::default()
                    });
                    let native = fixture.decode(&ctx).unwrap();
                    assert_eq!(native.design_parameter_scopes.len(), 1);
                    let scope = &native.design_parameter_scopes[0];
                    let DesignScopePayload::Pipe(Some(pipe)) = scope.payload() else {
                        panic!("complete Pipe source")
                    };
                    assert_eq!(pipe.is_hollow, hollow);
                    assert_eq!(pipe.operation_offset, if legacy { 26 } else { 22 });
                    assert_eq!(pipe.is_hollow_offset, pipe.operation_offset - 1);
                    assert_eq!(pipe.opaque_post_operation_offset, pipe.operation_offset + 4);
                    assert_eq!(pipe.opaque_post_operation, [1, 1]);
                    assert_eq!(pipe.record_indexes, [100, 103, 106, 109]);
                    for (ordinal, expected) in [1.0, 0.0, 0.6, 0.15].into_iter().enumerate() {
                        let owner = native
                            .design_parameter_owners
                            .iter()
                            .find(|owner| owner.record_index() == pipe.record_indexes[ordinal])
                            .unwrap();
                        assert_eq!(owner.evaluated_value().get(), expected);
                        assert_eq!(
                            owner.evaluated_value_offset(),
                            cadmpeg_core::decode::u64_from_index(fixture.lane_starts[ordinal] + 40)
                        );
                        assert_eq!(owner.local_ordinal(), u32::try_from(ordinal).unwrap());
                        assert_eq!(owner.frame_length(), if variant { 104 } else { 103 });
                    }
                }
            }
        }
    }
}

#[test]
fn pipe_source_preserves_all_control_values_and_raw_bytes() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    for (values, hollow, operation) in [
        ([1.0, 0.0, 3.0, 0.2], true, 4),
        ([0.0, 1.0, 1.27, 0.0889], true, 4),
        ([1.0, 0.0, 1.0, 0.25], false, 4),
        ([1.0, 0.0, 2.0, 0.5], false, 1),
    ] {
        let native = Fixture::new(Config {
            hollow,
            operation,
            values,
            ..Default::default()
        })
        .decode(&ctx)
        .unwrap();
        let DesignScopePayload::Pipe(Some(pipe)) = native.design_parameter_scopes[0].payload()
        else {
            panic!("control-shaped source")
        };
        assert_eq!(pipe.is_hollow, hollow);
        assert_eq!(pipe.opaque_post_operation, [1, 1]);
        for (ordinal, id) in pipe.record_indexes.iter().enumerate() {
            let owner = native
                .design_parameter_owners
                .iter()
                .find(|owner| owner.record_index() == *id)
                .unwrap();
            assert_eq!(
                owner.evaluated_value().get().to_bits(),
                values[ordinal].to_bits()
            );
        }
    }
}

#[test]
fn pipe_source_requires_the_complete_scalar_and_owner_grammars() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    for (offset, byte) in [
        (11, 1),
        (19, 0),
        (20, 0),
        (24, 0),
        (29, 1),
        (35, 1),
        (36, 1),
        (39, 1),
        (48, 0),
        (53, 1),
        (63, 1),
        (67, 0),
        (68, 11),
        (72, 1),
        (80, 0),
        (85, 1),
        (92, 0),
        (93, 11),
        (97, 1),
    ] {
        let mut fixture = Fixture::new(Config::default());
        fixture.bulk[fixture.lane_starts[0] + offset] = byte;
        let native = fixture.decode(&ctx).unwrap();
        assert!(
            matches!(
                native.design_parameter_scopes[0].payload(),
                DesignScopePayload::Pipe(None)
            ),
            "scalar mutation {offset}"
        );
    }
    for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let native = Fixture::new(Config {
            values: [1.0, 0.0, value, 0.15],
            ..Default::default()
        })
        .decode(&ctx)
        .unwrap();
        assert!(matches!(
            native.design_parameter_scopes[0].payload(),
            DesignScopePayload::Pipe(None)
        ));
    }
    for offset in [79, 80, 81, 93] {
        let mut fixture = Fixture::new(Config {
            variant: true,
            ..Default::default()
        });
        fixture.bulk[fixture.lane_starts[0] + offset] = 3;
        let native = fixture.decode(&ctx).unwrap();
        assert!(
            matches!(
                native.design_parameter_scopes[0].payload(),
                DesignScopePayload::Pipe(None)
            ),
            "variant mutation {offset}"
        );
    }
}

#[test]
fn pipe_source_rejects_false_operation25_and_invalid_hollow() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    for hollow in [2_u8, 255] {
        let mut fixture = Fixture::new(Config::default());
        fixture.bulk[21] = hollow;
        let native = fixture.decode(&ctx).unwrap();
        assert!(matches!(
            native.design_parameter_scopes[0].payload(),
            DesignScopePayload::Pipe(None)
        ));
    }
    let mut fixture = Fixture::new(Config::default());
    fixture.bulk[21..32].fill(0);
    fixture.bulk[25..29].copy_from_slice(&4_u32.to_le_bytes());
    let native = fixture.decode(&ctx).unwrap();
    assert!(matches!(
        native.design_parameter_scopes[0].payload(),
        DesignScopePayload::Pipe(None)
    ));
}

#[test]
fn pipe_source_preserves_optional_point_versions_and_shifted_links() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    for version in [2, 3] {
        for legacy in [false, true] {
            let fixture = Fixture::new(Config {
                legacy,
                point_version: Some(version),
                layout: Layout {
                    shift_lanes: true,
                    ..Default::default()
                },
                ..Default::default()
            });
            let native = fixture.decode(&ctx).unwrap();
            let DesignScopePayload::Pipe(Some(pipe)) = native.design_parameter_scopes[0].payload()
            else {
                panic!("point Pipe")
            };
            let selection = pipe.point_selection.as_ref().unwrap();
            assert_eq!(
                selection.prefix_reference_offset,
                if legacy { 33 } else { 29 }
            );
            assert_eq!(selection.point_data.point_record_index, 500);
            assert_eq!(
                selection
                    .point_data
                    .position
                    .map(cadmpeg_ir::scalar::FiniteReal::get),
                [0.25, 0.5, 0.75]
            );
            assert_eq!(selection.point_data.rule.reference_type(), 1);
            assert_eq!(selection.point_data.rule.inputs().len(), 1);
            assert_eq!(selection.point_data.rule.inputs()[0].record_index(), 510);
        }
    }
}

#[test]
fn pipe_source_rejects_duplicate_swapped_and_unclassified_references() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    for (ordinal, id) in [(0, 103_u32), (0, 200), (4, 100), (6, 500)] {
        let mut fixture = Fixture::new(Config::default());
        let at = fixture.table + 5 + 11 * ordinal;
        fixture.bulk[at..at + 4].copy_from_slice(&id.to_le_bytes());
        let native = fixture.decode(&ctx).unwrap();
        assert!(matches!(
            native.design_parameter_scopes[0].payload(),
            DesignScopePayload::Pipe(None)
        ));
    }
}

#[test]
fn pipe_source_requires_semantic_types_and_exact_indexed_boundaries() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    for old in [
        super::pipe::SCALAR_GUID,
        super::pipe::SCALAR_BASE,
        super::pipe::PIPE_BASE,
    ] {
        let mut fixture = Fixture::new(Config::default());
        let at = fixture
            .meta
            .windows(old.len())
            .position(|bytes| bytes == old.as_bytes())
            .unwrap();
        fixture.meta[at] = b'0';
        let native = fixture.decode(&ctx).unwrap();
        assert!(matches!(
            native.design_parameter_scopes[0].payload(),
            DesignScopePayload::Pipe(None)
        ));
    }
    for primary in [false, true] {
        let mut fixture = Fixture::new(Config::default());
        let secondary_at = fixture.meta.len() - 20 - 16 * fixture.secondary.len();
        let table = if primary {
            secondary_at - 16 * fixture.records.len()
        } else {
            secondary_at + 4
        };
        let at = table + 16 + 8;
        let original = if primary {
            fixture.records[1].1
        } else {
            fixture.secondary[1].1
        };
        fixture.meta[at..at + 8].copy_from_slice(&(original + 1).to_le_bytes());
        let native = fixture.decode(&ctx).unwrap();
        assert!(matches!(
            native.design_parameter_scopes[0].payload(),
            DesignScopePayload::Pipe(None)
        ));
    }
}

/// Prepend `prefix` to the `BulkStream` and shift both `MetaStream` indexes past it.
fn prepend_indexed(fixture: &mut Fixture, mut prefix: Vec<u8>) {
    let secondary_at = fixture.meta.len() - 20 - 16 * fixture.secondary.len();
    let primary_at = secondary_at - 16 * fixture.records.len();
    let shift = cadmpeg_core::decode::u64_from_index(prefix.len());
    for (ordinal, (_, offset)) in fixture.records.iter_mut().enumerate() {
        *offset += shift;
        let at = primary_at + 16 * ordinal + 8;
        fixture.meta[at..at + 8].copy_from_slice(&offset.to_le_bytes());
    }
    for (ordinal, (_, offset)) in fixture.secondary.iter_mut().enumerate() {
        *offset += shift;
        let at = secondary_at + 4 + 16 * ordinal + 8;
        fixture.meta[at..at + 8].copy_from_slice(&offset.to_le_bytes());
    }
    prefix.extend_from_slice(&fixture.bulk);
    fixture.bulk = prefix;
}

#[test]
fn pipe_source_rejects_a_second_complete_same_id_scalar() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let mut fixture = Fixture::new(Config::default());
    let start = fixture.lane_starts[0];
    let duplicate = fixture.bulk[start..start + 122].to_vec();
    prepend_indexed(&mut fixture, duplicate);
    let native = fixture.decode(&ctx).unwrap();
    assert!(matches!(
        native.design_parameter_scopes[0].payload(),
        DesignScopePayload::Pipe(None)
    ));
}

#[test]
fn pipe_source_ignores_the_first_unreferenced_scalar_decoy() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let mut fixture = Fixture::new(Config::default());
    let start = fixture.lane_starts[0];
    let mut decoy = fixture.bulk[start..start + 122].to_vec();
    for (at, id) in [(7, 600_u32), (49, 601), (81, 602), (110, 600)] {
        decoy[at..at + 4].copy_from_slice(&id.to_le_bytes());
    }
    prepend_indexed(&mut fixture, decoy);
    let native = fixture.decode(&ctx).unwrap();
    let DesignScopePayload::Pipe(Some(pipe)) = native.design_parameter_scopes[0].payload() else {
        panic!("indexed relation survives an unreferenced first decoy")
    };
    assert_eq!(pipe.record_indexes, [100, 103, 106, 109]);
}

#[test]
fn pipe_source_rejects_an_extra_indexed_unclassified_reference() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let native = Fixture::new(Config {
        layout: Layout {
            extra_reference: true,
            ..Default::default()
        },
        ..Default::default()
    })
    .decode(&ctx)
    .unwrap();
    assert!(matches!(
        native.design_parameter_scopes[0].payload(),
        DesignScopePayload::Pipe(None)
    ));
}

#[test]
fn pipe_source_rejects_foreign_group_owner_and_nonzero_role_low_word() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    for owner in [false, true] {
        let mut fixture = Fixture::new(Config::default());
        let start =
            usize::try_from(fixture.records.iter().find(|(id, _)| *id == 310).unwrap().1).unwrap();
        let paired = usize::try_from(
            fixture
                .secondary
                .iter()
                .find(|(id, _)| *id == 310)
                .unwrap()
                .1,
        )
        .unwrap();
        let at = if owner { paired - 10 } else { start + 42 };
        fixture.bulk[at..at + 4].copy_from_slice(&11_u32.to_le_bytes());
        let native = fixture.decode(&ctx).unwrap();
        assert!(matches!(
            native.design_parameter_scopes[0].payload(),
            DesignScopePayload::Pipe(None)
        ));
    }
}

#[test]
fn pipe_source_requires_both_point_links_and_the_single_input() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    for mutation in 0..4 {
        let mut fixture = Fixture::new(Config {
            point_version: Some(2),
            ..Default::default()
        });
        let start =
            usize::try_from(fixture.records.iter().find(|(id, _)| *id == 500).unwrap().1).unwrap();
        let paired = usize::try_from(
            fixture
                .secondary
                .iter()
                .find(|(id, _)| *id == 500)
                .unwrap()
                .1,
        )
        .unwrap();
        match mutation {
            0 => fixture.bulk[29..33].copy_from_slice(&510_u32.to_le_bytes()),
            1 => fixture.bulk[paired - 10..paired - 6].copy_from_slice(&410_u32.to_le_bytes()),
            2 => fixture.bulk[paired - 15..paired - 11].copy_from_slice(&u32::MAX.to_le_bytes()),
            3 => fixture.bulk[start + 42..start + 50].copy_from_slice(&f64::NAN.to_le_bytes()),
            _ => panic!("unexpected branch"),
        }
        let native = fixture.decode(&ctx).unwrap();
        assert!(
            matches!(
                native.design_parameter_scopes[0].payload(),
                DesignScopePayload::Pipe(None)
            ),
            "point mutation {mutation}"
        );
    }
}

#[test]
fn pipe_source_rejects_consistent_foreign_scalar_owners_and_reversed_groups() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let mut fixture = Fixture::new(Config::default());
    for relative in [25, 68, 93] {
        let at = fixture.lane_starts[0] + relative;
        fixture.bulk[at..at + 4].copy_from_slice(&11_u32.to_le_bytes());
    }
    let native = fixture.decode(&ctx).unwrap();
    assert!(matches!(
        native.design_parameter_scopes[0].payload(),
        DesignScopePayload::Pipe(None)
    ));
    let mut fixture = Fixture::new(Config {
        operation: 1,
        ..Default::default()
    });
    for (ordinal, id) in [(5, 310_u32), (6, 410), (7, 300), (8, 400)] {
        let at = fixture.table + 5 + 11 * ordinal;
        fixture.bulk[at..at + 4].copy_from_slice(&id.to_le_bytes());
    }
    let native = fixture.decode(&ctx).unwrap();
    assert!(matches!(
        native.design_parameter_scopes[0].payload(),
        DesignScopePayload::Pipe(None)
    ));
}

#[test]
fn pipe_point_input_count_rejects_an_unbounded_run() {
    let mut fixture = Fixture::new(Config {
        point_version: Some(3),
        ..Default::default()
    });
    let paired = usize::try_from(
        fixture
            .secondary
            .iter()
            .find(|(id, _)| *id == 500)
            .unwrap()
            .1,
    )
    .unwrap();
    fixture.bulk[paired - 15..paired - 11].copy_from_slice(&u32::MAX.to_le_bytes());
    let records = crate::metastream::IndexedRecordOffsets::build(&fixture.bulk);
    let types = crate::design::decode::meta::StreamTypes::from_iter([(
        500_u64,
        (super::pipe::POINT_GUID, 3_u32),
    )]);
    assert!(super::exact_point_data_construction(
        &fixture.bulk,
        &records,
        std::iter::once(&500_u32),
        &types
    )
    .is_none());
}

#[test]
fn pipe_prefixes_keep_independent_hollow_and_opaque_fields() {
    use crate::records::feature::extrude::DesignExtrudeOperation;
    let controls: &[(&str, bool, DesignExtrudeOperation, usize)] = &[
        (
            "0300000033343011020000000000000000000000010000000001040000000101",
            true,
            DesignExtrudeOperation::NewBody,
            26,
        ),
        (
            "0300000032383607010000000000000000000000010000000001040000000101",
            true,
            DesignExtrudeOperation::NewBody,
            26,
        ),
        (
            "030000003338377a020000000000000000000000000004000000010101850200",
            false,
            DesignExtrudeOperation::NewBody,
            22,
        ),
        (
            "03000000333837bf020000000000000000000000000001000000010101d10200",
            false,
            DesignExtrudeOperation::Join,
            22,
        ),
    ];
    for (encoded, hollow, operation, operation_at) in controls {
        let raw: cadmpeg_ir::native::bytes::NativeBytes<Vec<u8>> =
            json::from_value(cadmpeg_core::json!(encoded)).unwrap();
        let mut bytes = vec![0; 17];
        bytes.extend_from_slice(&raw);
        let actual = exact_prefix(&bytes, 17).unwrap();
        assert_eq!(actual.operation, *operation);
        assert_eq!(
            actual.operation_offset,
            u64::try_from(17 + operation_at).unwrap()
        );
        assert_eq!(actual.is_hollow, *hollow);
        assert_eq!(
            actual.is_hollow_offset,
            u64::try_from(16 + operation_at).unwrap()
        );
        assert_eq!(actual.opaque_post_operation, [1, 1]);
        assert_eq!(
            actual.opaque_post_operation_offset,
            u64::try_from(21 + operation_at).unwrap()
        );
        let mut altered = bytes.clone();
        altered[17 + operation_at + 4..17 + operation_at + 6].copy_from_slice(&[0, 255]);
        assert_eq!(
            exact_prefix(&altered, 17).unwrap().opaque_post_operation,
            [0, 255]
        );
        for (at, value) in [(17 + operation_at - 1, 2), (28, 1), (17 + operation_at, 0)] {
            let mut invalid = bytes.clone();
            invalid[at] = value;
            assert!(exact_prefix(&invalid, 17).is_none());
        }
        assert!(exact_prefix(&bytes[..17 + operation_at + 5], 17).is_none());
    }
    let mut unobserved = vec![0; 31];
    unobserved[25..29].copy_from_slice(&4u32.to_le_bytes());
    unobserved[29..31].copy_from_slice(&[1, 1]);
    assert!(exact_prefix(&unobserved, 0).is_none());
}

fn decoded_section(
    config: Config,
) -> Option<crate::records::feature::path_features::DesignPipeSection> {
    let native = Fixture::new(config)
        .decode(&cadmpeg_core::decode::test_support::service_decode_context())
        .unwrap();
    let DesignScopePayload::Pipe(Some(pipe)) = native.design_parameter_scopes[0].payload() else {
        panic!("complete Pipe source")
    };
    pipe.section
}

#[test]
fn pipe_source_reads_the_section_shape_after_the_prefix() {
    use crate::records::feature::path_features::DesignPipeSectionShape;
    for legacy in [false, true] {
        for operation in [4, 1] {
            for (stored, shape) in [
                (0, DesignPipeSectionShape::Circular),
                (1, DesignPipeSectionShape::Square),
                (2, DesignPipeSectionShape::Triangular),
            ] {
                let section = decoded_section(Config {
                    legacy,
                    operation,
                    section: Some(SectionFrame::of(stored)),
                    ..Default::default()
                })
                .expect("section frame");
                assert_eq!(section.shape_value, stored);
                assert_eq!(section.shape(), Some(shape));
                assert_eq!(section.shape_offset, if legacy { 32 + 67 } else { 28 + 67 });
            }
        }
    }
    assert_eq!(decoded_section(Config::default()), None);
    let unnamed = decoded_section(Config {
        section: Some(SectionFrame::of(3)),
        ..Default::default()
    })
    .expect("section frame");
    assert_eq!((unnamed.shape_value, unnamed.shape()), (3, None));
}

#[test]
fn pipe_source_leaves_an_inexact_section_frame_unread() {
    let frames = [
        SectionFrame {
            separator: 1,
            ..SectionFrame::of(0)
        },
        SectionFrame {
            path: 410,
            ..SectionFrame::of(0)
        },
        SectionFrame {
            references: [103, 100, 310, 106, 109],
            ..SectionFrame::of(0)
        },
        SectionFrame {
            references: [103, 100, 100, 106, 109],
            ..SectionFrame::of(0)
        },
    ];
    for frame in frames {
        assert_eq!(
            decoded_section(Config {
                section: Some(frame),
                ..Default::default()
            }),
            None
        );
    }
}

#[test]
fn pipe_source_leaves_the_section_frame_of_a_point_selection_unread() {
    for point_version in [2, 3] {
        assert_eq!(
            decoded_section(Config {
                point_version: Some(point_version),
                section: Some(SectionFrame::of(1)),
                ..Default::default()
            }),
            None
        );
    }
}

#[test]
fn pipe_source_needs_the_whole_section_frame_before_the_table() {
    let fixture = Fixture::new(Config {
        section: Some(SectionFrame::of(1)),
        ..Default::default()
    });
    let native = fixture
        .decode(&cadmpeg_core::decode::test_support::service_decode_context())
        .unwrap();
    let DesignScopePayload::Pipe(Some(pipe)) = native.design_parameter_scopes[0].payload() else {
        panic!("complete Pipe source")
    };
    let table = usize::try_from(pipe.section.expect("section frame").shape_offset).unwrap() + 4;
    let read = |table: usize| {
        super::section_frame_shape(
            &fixture.bulk,
            table,
            usize::try_from(pipe.opaque_post_operation_offset).unwrap() + 2,
            pipe.record_indexes,
            200,
            310,
        )
    };
    assert_eq!(read(table), pipe.section);
    assert_eq!(read(table - 1), None);
}
#[test]
fn pipe_prefix_retains_operation_when_hollow_is_invalid() {
    let mut compact = [0_u8; 28];
    compact[21] = 2;
    compact[22..26].copy_from_slice(&2_u32.to_le_bytes());
    compact[26..28].copy_from_slice(&[7, 9]);
    let prefix = super::pipe_prefix(&compact, 0).unwrap();
    assert_eq!(
        prefix.operation,
        Some(crate::records::feature::extrude::DesignExtrudeOperation::Cut)
    );
    assert_eq!(prefix.operation_value, Some(2));
    assert_eq!(prefix.operation_offset, 22);
    assert_eq!(prefix.is_hollow_value, Some(2));
    assert_eq!(prefix.is_hollow_offset, 21);
    assert_eq!(
        prefix
            .opaque_post_operation
            .map(cadmpeg_ir::native::bytes::NativeBytes::into_inner),
        Some([7, 9])
    );
    assert!(exact_prefix(&compact, 0).is_none());
}

#[test]
fn pipe_prefix_retains_hollow_when_operation_is_unknown() {
    let mut legacy = [0_u8; 32];
    legacy[20] = 1;
    legacy[25] = 1;
    legacy[26..30].copy_from_slice(&99_u32.to_le_bytes());
    legacy[30..32].copy_from_slice(&[1, 255]);
    let prefix = super::pipe_prefix(&legacy, 0).unwrap();
    assert_eq!(prefix.operation, None);
    assert_eq!(prefix.operation_value, Some(99));
    assert_eq!(prefix.operation_offset, 26);
    assert_eq!(prefix.is_hollow_value, Some(1));
    assert_eq!(prefix.is_hollow_offset, 25);
    assert_eq!(
        prefix
            .opaque_post_operation
            .map(cadmpeg_ir::native::bytes::NativeBytes::into_inner),
        Some([1, 255])
    );
    assert!(exact_prefix(&legacy, 0).is_none());
}

#[test]
fn pipe_prefix_retains_bounded_fields_when_suffix_is_truncated() {
    let mut compact = [0_u8; 26];
    compact[21] = 0;
    compact[22..26].copy_from_slice(&4_u32.to_le_bytes());
    let prefix = super::pipe_prefix(&compact, 0).unwrap();
    assert_eq!(
        prefix.operation,
        Some(crate::records::feature::extrude::DesignExtrudeOperation::NewBody)
    );
    assert_eq!(prefix.operation_value, Some(4));
    assert_eq!(prefix.is_hollow_value, Some(0));
    assert_eq!(prefix.opaque_post_operation, None);
    assert!(exact_prefix(&compact, 0).is_none());
}

#[test]
fn incomplete_pipe_reports_observed_controls_but_complete_pipe_does_not() {
    use crate::records::feature::scope::DesignFeatureKind;
    use crate::test_support::pipe::{Config, Fixture, Layout};
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    for incomplete in [false, true] {
        let fixture = Fixture::new(Config {
            layout: Layout {
                extra_reference: incomplete,
                ..Layout::default()
            },
            ..Config::default()
        });
        let (native, losses) = fixture.decode_with_losses(&ctx).unwrap();
        let scope = native
            .design_parameter_scopes
            .iter()
            .find(|scope| scope.kind() == DesignFeatureKind::Pipe)
            .unwrap();
        assert_eq!(
            matches!(scope.payload(), DesignScopePayload::Pipe(None)),
            incomplete
        );
        let note = losses.iter().find(|loss| {
            loss.code == crate::loss::F3dLossCode::FeatureNativeValueOmitted.kind()
                && loss.message.contains("incomplete Pipe")
        });
        assert_eq!(note.is_some(), incomplete);
        if let Some(note) = note {
            assert!(note.message.contains("operation control"));
            assert!(note.message.contains("hollow control"));
            assert!(!note.message.contains("point constructions"));
            assert!(!note.message.contains("section frame"));
        }
    }
}

#[test]
fn pipe_with_typed_references_states_its_controls_and_section() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    for (legacy, operation, shape) in [(false, 4, 0), (true, 2, 1), (true, 1, 2)] {
        let fixture = Fixture::new(Config {
            legacy,
            operation,
            section: Some(SectionFrame::of(shape)),
            layout: Layout {
                references: References::Typed,
                ..Default::default()
            },
            ..Default::default()
        });
        let native = fixture.decode(&ctx).unwrap();
        let scope = &native.design_parameter_scopes[0];
        let DesignScopePayload::Pipe(Some(pipe)) = scope.payload() else {
            panic!("a Pipe with typed references")
        };
        let prefix = if legacy { 32 } else { 28 };
        assert_eq!(pipe.operation_offset + 6, prefix);
        assert_eq!(pipe.record_indexes, [100, 103, 106, 109]);
        let section = pipe.section.expect("the section");
        assert_eq!(section.shape_value, shape);
        assert_eq!(section.shape_offset, prefix + 307);
        for (id, start) in pipe.record_indexes.iter().zip(fixture.lane_starts) {
            let owner = native
                .design_parameter_owners
                .iter()
                .find(|owner| owner.record_index() == *id)
                .unwrap();
            assert_eq!(owner.frame_length(), 303);
            assert_eq!(
                owner.evaluated_value_offset(),
                cadmpeg_core::decode::u64_from_index(start + 80)
            );
        }
    }
}

#[test]
fn a_typed_pipe_section_must_name_the_owners_of_the_scope() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let native = Fixture::new(Config {
        section: Some(SectionFrame {
            path: 200,
            ..SectionFrame::of(1)
        }),
        layout: Layout {
            references: References::Typed,
            ..Default::default()
        },
        ..Default::default()
    })
    .decode(&ctx)
    .unwrap();
    let DesignScopePayload::Pipe(Some(pipe)) = native.design_parameter_scopes[0].payload() else {
        panic!("a Pipe with typed references")
    };
    assert_eq!(pipe.section, None);
}
