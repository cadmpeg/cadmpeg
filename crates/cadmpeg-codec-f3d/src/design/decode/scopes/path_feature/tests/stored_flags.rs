// SPDX-License-Identifier: Apache-2.0

use super::{
    exact_path_feature_construction, six_lane_sweep_bytes, six_lane_sweep_scope,
    DesignPathFeatureConstruction,
};
use cadmpeg_core::decode::u64_from_index;
use cadmpeg_f3d_native::records::feature::path_features::DesignStoredFlag;

fn flag(value: u8, offset: usize) -> DesignStoredFlag {
    DesignStoredFlag {
        value,
        offset: u64_from_index(offset),
    }
}

/// The scope body of a short six-lane Sweep whose references carry a type
/// GUID, from its result operation. `faces` adds a group of guide faces and
/// `rail` a guide rail.
fn typed_short_sweep(
    operation: u32,
    chain: u8,
    [faces, rail]: [bool; 2],
    orientation: u32,
) -> Vec<u8> {
    const TYPE: &str = "11111111-2222-3333-4444-555555555555";
    let reference = |bytes: &mut Vec<u8>, target: u64| {
        crate::test_support::typed_local_reference(bytes, target, TYPE);
    };
    let mut bytes = operation.to_le_bytes().to_vec();
    bytes.extend([chain, u8::from(faces || rail), 0, 1, 1, 0]);
    bytes.extend([0; 3 * 8]);
    for lane in [92, 94, 91, 93] {
        reference(&mut bytes, lane);
    }
    if faces {
        reference(&mut bytes, 4);
    } else {
        bytes.push(0);
    }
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
    prologue: &[(usize, u8)],
    body: &[u8],
) -> Option<DesignPathFeatureConstruction> {
    const EXTRA: usize = 600;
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
    exact_path_feature_construction(&bytes, &records, &scope, &[])
}

#[test]
fn a_six_lane_sweep_without_a_known_prologue_states_no_operation() {
    let body = typed_short_sweep(2, 0, [false; 2], 2);
    assert!(sweep_with_body(25, &[(20, 1)], &body).is_some());
    for prologue in [&[(20, 1), (11, 7)][..], &[(20, 2)]] {
        assert_eq!(sweep_with_body(25, prologue, &body), None, "{prologue:?}");
    }
}

#[test]
fn a_short_sweep_with_typed_references_reads_its_controls() {
    use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;
    use cadmpeg_f3d_native::records::feature::path_features::DesignSweepProfileScaling;
    for (operation, prologue) in [(21, &[][..]), (25, &[(20, 1)])] {
        for chain in [0, 1] {
            for (rail, orientation, delta) in [(false, 2, 444), (false, 1, 444), (true, 4, 494)] {
                let body = typed_short_sweep(2, chain, [false, rail], orientation);
                assert_eq!(body.len(), delta + 8);
                let Some(DesignPathFeatureConstruction::Sweep(sweep)) =
                    sweep_with_body(operation, prologue, &body)
                else {
                    panic!("a six-lane Sweep")
                };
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
                assert_eq!(sweep.chain_selection, Some(flag(chain, at + 4)));
                assert_eq!(sweep.guide_faces, None);
            }
        }
    }
}

#[test]
fn a_short_sweep_names_its_group_of_guide_faces() {
    let body = typed_short_sweep(2, 1, [true, false], 5);
    let Some(DesignPathFeatureConstruction::Sweep(sweep)) = sweep_with_body(25, &[(20, 1)], &body)
    else {
        panic!("a six-lane Sweep")
    };
    assert_eq!(sweep.guide_faces, Some(4));
    assert_eq!(sweep.orientation, None);
    assert_eq!(sweep.profile_scaling, None);
}
