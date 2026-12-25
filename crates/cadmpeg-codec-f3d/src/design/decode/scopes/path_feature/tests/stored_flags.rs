// SPDX-License-Identifier: Apache-2.0

use super::super::loft_merge_flag_loss;
use super::{
    exact_path_feature_construction, listed_loft, loft_prefix, loft_scope_with_members,
    push_loft_body, rail_sweep_construction, six_lane_sweep_bytes, six_lane_sweep_scope,
    DesignPathFeatureConstruction, LISTED_LOFT_MEMBERS,
};
use crate::records::feature::path_features::DesignStoredFlag;
use cadmpeg_core::decode::u64_from_index;

/// Length of a same-segment reference and of a typed reference in a list.
const REFERENCE: usize = 11;
const TYPED_REFERENCE: usize = 51;
/// Length of the body head before the first reference of the Loft body.
const BODY_HEAD: usize = 12;

fn flag(value: u8, offset: usize) -> DesignStoredFlag {
    DesignStoredFlag {
        value,
        offset: u64_from_index(offset),
    }
}

#[test]
fn standard_and_compact_loft_bodies_store_the_closed_and_solid_flags_after_the_rail_list() {
    let mut standard = loft_prefix(29, true, false);
    standard.truncate(33);
    standard.push(0);
    let body = standard.len();
    push_loft_body(&mut standard, true, &[40, 50], &[29, 44], false);
    // The head, the null reference, the selector, the null reference, and
    // the counted rail list.
    let trailer = body + BODY_HEAD + 1 + 4 + 1 + 4 + 2 * REFERENCE;
    standard[trailer] = 1;
    let construction = listed_loft(&standard, LISTED_LOFT_MEMBERS.to_vec());
    assert_eq!(construction.rail_groups, vec![40, 50]);
    assert_eq!(construction.closed_flag, Some(flag(1, trailer)));
    assert_eq!(construction.solid_flag, Some(flag(0, trailer + 1)));

    let mut compact = loft_prefix(25, false, false);
    compact.truncate(30);
    let body = compact.len();
    push_loft_body(&mut compact, false, &[50], &[29, 44], true);
    let trailer = body + BODY_HEAD + 1 + 1 + 4 + TYPED_REFERENCE;
    compact[trailer + 1] = 7;
    let construction = listed_loft(&compact, LISTED_LOFT_MEMBERS.to_vec());
    assert_eq!(construction.rail_groups, vec![50]);
    assert_eq!(construction.closed_flag, Some(flag(0, trailer)));
    assert_eq!(construction.solid_flag, Some(flag(7, trailer + 1)));
}

#[test]
fn loft_lists_that_reach_the_reference_table_keep_their_reading_and_store_no_flags() {
    let mut bytes = loft_prefix(29, true, false);
    bytes.truncate(33);
    bytes.push(0);
    let body = bytes.len();
    push_loft_body(&mut bytes, true, &[40, 50], &[29, 44], false);
    let trailer = body + BODY_HEAD + 1 + 4 + 1 + 4 + 2 * REFERENCE;
    let mut scope = loft_scope_with_members(LISTED_LOFT_MEMBERS.to_vec());
    scope
        .try_edit(|draft| {
            draft.reference_count_offset = u64_from_index(trailer + 2);
            draft.layout_fixture_references();
        })
        .unwrap();
    let Some(DesignPathFeatureConstruction::Loft(construction)) = exact_path_feature_construction(
        &bytes,
        &crate::design::test_support::indexed_record_offsets_for_test(&bytes),
        &scope,
        &[],
    ) else {
        panic!("a Loft")
    };
    assert_eq!(construction.section_records, vec![29, 44]);
    assert_eq!(construction.rail_groups, vec![40, 50]);
    assert_eq!(
        (construction.closed_flag, construction.solid_flag),
        (None, None)
    );
}

#[test]
fn three_flag_loft_bodies_and_unread_lists_store_no_flags() {
    let mut three_flag = loft_prefix(24, false, true);
    three_flag.truncate(29);
    push_loft_body(&mut three_flag, true, &[40], &[29, 44], false);
    let construction = listed_loft(&three_flag, LISTED_LOFT_MEMBERS.to_vec());
    assert_eq!(construction.operation_offset, 24);
    assert_eq!(construction.section_records, vec![29, 44]);
    assert_eq!(
        (construction.closed_flag, construction.solid_flag),
        (None, None)
    );

    let mut unread = loft_prefix(29, true, false);
    unread.truncate(33);
    unread.push(0);
    push_loft_body(&mut unread, true, &[60], &[29, 44], false);
    let construction = listed_loft(&unread, LISTED_LOFT_MEMBERS.to_vec());
    assert!(construction.section_records.is_empty());
    assert_eq!(
        (construction.closed_flag, construction.solid_flag),
        (None, None)
    );
}

#[test]
fn six_lane_sweep_scopes_store_the_solid_flag_eleven_bytes_after_the_operation() {
    for (prologue, operation) in [
        (vec![(20, 1), (25, 4), (29, 1), (30, 3), (36, 0)], 225),
        (vec![(21, 2), (25, 1), (26, 3), (32, 1)], 221),
    ] {
        let (bytes, _) = six_lane_sweep_bytes(&prologue);
        let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
        let Some(DesignPathFeatureConstruction::Sweep(sweep)) =
            exact_path_feature_construction(&bytes, &records, &six_lane_sweep_scope(), &[])
        else {
            panic!("a six-lane Sweep: {prologue:?}")
        };
        assert_eq!(sweep.operation_offset, operation);
        let at = usize::try_from(operation).unwrap() + 11;
        assert_eq!(sweep.solid_flag, Some(flag(bytes[at], at)), "{prologue:?}");
    }
}

/// The bytes that a short six-lane Sweep sets from its operation at
/// `operation`: the lead bytes, the solid flag, the scaling bytes, the
/// references at `guides`, and the orientation.
fn short_sweep(
    operation: usize,
    guide_flag: u8,
    scaling: [u8; 2],
    guides: &[usize],
    orientation: (usize, u8),
) -> Vec<(usize, u8)> {
    let prologue = if operation == 25 { (20, 1) } else { (21, 1) };
    let mut bytes = vec![
        prologue,
        (operation, 1),
        (operation + 4, 1),
        (operation + 5, guide_flag),
        (operation + 7, 1),
        (operation + 8, scaling[0]),
        (operation + 9, scaling[1]),
        (operation + orientation.0, orientation.1),
        (operation + orientation.0 + 4, 1),
    ];
    for guide in guides {
        bytes.extend([(operation + guide, 1), (operation + guide + 1, 7)]);
    }
    bytes
}

#[test]
fn a_short_six_lane_sweep_reads_its_controls_four_bytes_earlier() {
    use crate::records::feature::path_features::DesignSweepProfileScaling as Scaling;
    for operation in [21, 25] {
        for (guide_flag, scaling, guides, orientation, expected) in [
            (0, [1, 1], &[][..], (124, 1), (Some((1, 124)), None)),
            (0, [1, 0], &[][..], (124, 2), (Some((2, 124)), None)),
            (
                1,
                [1, 0],
                &[90][..],
                (134, 4),
                (Some((4, 134)), Some(Scaling::Stretch)),
            ),
            (
                1,
                [1, 1],
                &[90][..],
                (134, 3),
                (Some((3, 134)), Some(Scaling::Scale)),
            ),
            // Orientation 5 belongs to a Sweep with guide faces.
            (1, [1, 0], &[78][..], (134, 5), (None, None)),
        ] {
            let bytes = short_sweep(operation, guide_flag, scaling, guides, orientation);
            let sweep = rail_sweep_construction(&bytes);
            let at = 200 + operation;
            assert_eq!(sweep.solid_flag, Some(flag(1, at + 7)), "{bytes:?}");
            let read = sweep.orientation.map(|read| (read.value, read.offset));
            let stored = expected
                .0
                .map(|(value, delta)| (value, u64::try_from(at + delta).unwrap()));
            assert_eq!(read, stored, "{bytes:?}");
            assert_eq!(sweep.profile_scaling, expected.1, "{bytes:?}");
        }
    }
}

#[test]
fn a_short_six_lane_sweep_needs_its_lead_bytes_and_its_orientation() {
    let short = |edit: Option<(usize, u8)>| {
        let mut bytes = short_sweep(25, 0, [1, 1], &[], (124, 2));
        bytes.extend(edit.map(|(delta, value)| (25 + delta, value)));
        let sweep = rail_sweep_construction(&bytes);
        (sweep.solid_flag.is_some(), sweep.orientation.is_some())
    };
    assert_eq!(short(None), (true, true));
    assert_eq!(short(Some((4, 0))), (true, true));
    for edit in [
        (4, 2),
        // The guide byte is set without a guide reference.
        (5, 1),
        (6, 1),
        (123, 1),
        (124, 0),
        (124, 6),
        (128, 0),
    ] {
        assert_eq!(short(Some(edit)), (false, false), "{edit:?}");
    }
}

/// The scope body of a short six-lane Sweep whose references carry a type
/// GUID, from its result operation. `rail` adds a guide rail.
fn typed_short_sweep(operation: u32, lead: u8, rail: bool, orientation: u32) -> Vec<u8> {
    const TYPE: &str = "11111111-2222-3333-4444-555555555555";
    let reference = |bytes: &mut Vec<u8>, target: u64| {
        crate::test_support::typed_local_reference(bytes, target, TYPE);
    };
    let mut bytes = operation.to_le_bytes().to_vec();
    bytes.extend([lead, u8::from(rail), 0, 1, 1, 0]);
    bytes.extend([0; 3 * 8]);
    for lane in [92, 94, 91, 93] {
        reference(&mut bytes, lane);
    }
    bytes.push(0);
    reference(&mut bytes, 3);
    if rail {
        reference(&mut bytes, 5);
    } else {
        bytes.push(0);
    }
    for record in [7, 96, 95] {
        reference(&mut bytes, record);
    }
    bytes.extend(orientation.to_le_bytes());
    bytes.extend(1_u32.to_le_bytes());
    bytes
}

/// The Sweep scope of [`six_lane_sweep_bytes`] with `body` from its operation
/// at `operation`, and with a frame long enough for that body.
fn sweep_with_body(
    operation: usize,
    body: &[u8],
) -> (
    crate::records::feature::path_features::DesignSweepConstruction,
    Option<cadmpeg_ir::report::loss::LossNote>,
) {
    const EXTRA: usize = 600;
    let prologue: &[(usize, u8)] = if operation == 25 { &[(20, 1)] } else { &[] };
    let (mut bytes, _) = six_lane_sweep_bytes(prologue);
    bytes.splice(723..723, [0; EXTRA]);
    let at = 200 + operation;
    bytes[at..at + body.len()].copy_from_slice(body);
    let mut scope = six_lane_sweep_scope();
    scope
        .try_edit(|draft| {
            draft.frame_length += u64_from_index(EXTRA);
            draft.reference_count_offset += u64_from_index(EXTRA);
            draft.paired_byte_offset = draft.byte_offset + draft.frame_length;
            draft.layout_fixture_references();
            draft.layout_fixture_tail();
        })
        .unwrap();
    let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
    let Some(DesignPathFeatureConstruction::Sweep(sweep)) =
        exact_path_feature_construction(&bytes, &records, &scope, &[])
    else {
        panic!("a six-lane Sweep")
    };
    let loss = super::super::sweep_lead_flag_loss(&bytes, &scope, &sweep);
    (sweep, loss)
}

#[test]
fn a_short_sweep_with_typed_references_reads_its_controls() {
    use crate::records::feature::extrude::DesignExtrudeOperation;
    use crate::records::feature::path_features::DesignSweepProfileScaling;
    for operation in [21, 25] {
        for lead in [0, 1] {
            for (rail, orientation, delta) in [(false, 2, 444), (false, 1, 444), (true, 4, 494)] {
                let body = typed_short_sweep(2, lead, rail, orientation);
                assert_eq!(body.len(), delta + 8);
                let (sweep, loss) = sweep_with_body(operation, &body);
                let at = 200 + operation;
                assert_eq!(sweep.operation, DesignExtrudeOperation::Cut);
                assert_eq!(sweep.operation_offset, u64_from_index(at));
                assert_eq!(sweep.solid_flag, Some(flag(1, at + 7)));
                assert_eq!(
                    sweep.orientation.map(|read| (read.value, read.offset)),
                    Some((orientation, u64_from_index(at + delta)))
                );
                assert_eq!(
                    sweep.profile_scaling,
                    rail.then_some(DesignSweepProfileScaling::Stretch)
                );
                assert_eq!(
                    loss.map(|loss| loss.code),
                    (lead == 0)
                        .then(|| crate::loss::F3dLossCode::FeatureSweepLeadFlagAssumed.kind())
                );
            }
        }
    }
}

#[test]
fn a_six_lane_sweep_solid_flag_at_the_reference_table_is_not_read() {
    let (bytes, _) = six_lane_sweep_bytes(&[(20, 1), (25, 4), (29, 1), (30, 3), (36, 1)]);
    let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
    let mut scope = six_lane_sweep_scope();
    scope
        .try_edit(|draft| {
            draft.reference_count_offset = draft.byte_offset + 36;
            draft.layout_fixture_references();
        })
        .unwrap();
    let Some(DesignPathFeatureConstruction::Sweep(sweep)) =
        exact_path_feature_construction(&bytes, &records, &scope, &[])
    else {
        panic!("a six-lane Sweep")
    };
    assert_eq!(sweep.operation_offset, 225);
    assert_eq!(sweep.solid_flag, None);
}

#[test]
fn a_six_lane_sweep_of_another_prologue_or_scope_body_start_stores_no_solid_flag() {
    for prologue in [
        vec![(15, 1), (21, 2), (25, 4), (29, 1), (30, 3), (36, 1)],
        vec![
            (20, 1),
            (25, 4),
            (29, 1),
            (30, 1),
            (32, 1),
            (33, 1),
            (34, 1),
        ],
        vec![(20, 1), (25, 4), (29, 1), (33, 1), (34, 1), (36, 1)],
        vec![(21, 2), (25, 1), (26, 3), (31, 1), (32, 1)],
    ] {
        let (bytes, _) = six_lane_sweep_bytes(&prologue);
        let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
        let Some(DesignPathFeatureConstruction::Sweep(sweep)) =
            exact_path_feature_construction(&bytes, &records, &six_lane_sweep_scope(), &[])
        else {
            panic!("a six-lane Sweep: {prologue:?}")
        };
        assert_eq!(sweep.solid_flag, None, "{prologue:?}");
    }
}

/// The standard and the compact four-flag Loft whose merge flag is `merge`,
/// with a body that omits the condition word.
fn four_flag_lofts(merge: u8) -> [Vec<u8>; 2] {
    let mut standard = loft_prefix(29, true, false);
    standard[28] = merge;
    standard.truncate(33);
    standard.push(0);
    let mut compact = loft_prefix(25, false, false);
    compact[24] = merge;
    compact.truncate(30);
    [standard, compact].map(|mut bytes| {
        push_loft_body(&mut bytes, false, &[40], &[29, 44], false);
        bytes
    })
}

#[test]
fn the_merge_flag_of_a_loft_scope_type_version_other_than_nine_is_charged() {
    let scope = loft_scope_with_members(LISTED_LOFT_MEMBERS.to_vec());
    for merge in [0, 1] {
        for bytes in four_flag_lofts(merge) {
            let construction = listed_loft(&bytes, LISTED_LOFT_MEMBERS.to_vec());
            assert_eq!(construction.merge_flag.map(|flag| flag.value), Some(merge));
            assert_eq!(loft_merge_flag_loss(&scope, &construction, Some(9)), None);
            for version in [Some(8), Some(10), None] {
                assert_eq!(
                    loft_merge_flag_loss(&scope, &construction, version).map(|loss| loss.code),
                    Some(crate::loss::F3dLossCode::FeatureLoftMergeFlagAssumed.kind())
                );
            }
        }
    }
}

#[test]
fn a_loft_that_states_no_merge_flag_has_no_merge_flag_loss() {
    let scope = loft_scope_with_members(LISTED_LOFT_MEMBERS.to_vec());
    let mut three_flags = loft_prefix(24, false, true);
    three_flags.truncate(29);
    push_loft_body(&mut three_flags, false, &[40], &[29, 44], false);
    let construction = listed_loft(&three_flags, LISTED_LOFT_MEMBERS.to_vec());
    assert_eq!(construction.section_records, [29, 44]);
    assert_eq!(loft_merge_flag_loss(&scope, &construction, Some(7)), None);

    let [mut standard, _] = four_flag_lofts(1);
    standard[28] = 7;
    let construction = listed_loft(&standard, LISTED_LOFT_MEMBERS.to_vec());
    assert_eq!(loft_merge_flag_loss(&scope, &construction, Some(8)), None);
}
