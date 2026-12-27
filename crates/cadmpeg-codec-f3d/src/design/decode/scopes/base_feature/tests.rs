// SPDX-License-Identifier: Apache-2.0
//! The Base Feature scope that a timeline object owns, with body runs whose
//! references state their type.

use super::{
    timeline_body_owners, timeline_owned_base_feature, PasteNodes, BODY_TO_COMPONENT_TYPE_GUID,
    NULL_GUID, PASTE_BODIES_TYPE_GUID,
};
use crate::loss::F3dLossCode;
use crate::test_support::{indexed_header, lp_utf16, typed_local_reference};
use cadmpeg_core::decode::{u64_from_index, View};
use cadmpeg_f3d_native::records::feature::base_feature::{
    DesignBaseFeatureConstruction, DesignPasteSource,
};
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use cadmpeg_f3d_native::records::presentation::BODY_PRESENTATION_TYPE_GUID;
use cadmpeg_ir::report::loss::LossKind;
use std::collections::HashMap;

const OWNER: u32 = 50;
const SCOPE: u32 = 51;
const GROUP_TYPE: &str = "2CA5A1CD-C99B-4C9B-91AF-57989148E841";
const BASE_FEATURE_TYPE: &str = "D7015B81-AB4D-4C89-BED7-AA4411E1964A";

fn owned_scope(start: usize, reference_count: usize) -> DesignParameterScope {
    let mut scope = DesignParameterScope::try_empty(
        "f3d:Design1/BulkStream.dat:design-parameter-scope#51",
        DesignFeatureKind::BaseFeature,
        SCOPE,
    )
    .unwrap();
    scope
        .try_edit(|draft| {
            draft.byte_offset = u64_from_index(start);
            draft.reference_count_offset = u64_from_index(reference_count);
            draft.layout_fixture_references();
            draft.paired_byte_offset = draft.kind_offset + 96;
            draft.frame_length = draft.paired_byte_offset - draft.byte_offset;
            draft.layout_fixture_tail();
        })
        .unwrap();
    scope
}

/// The construction of the scope that an object of the type `owner_type` owns
/// with two bodies, 71 and 72 as parameter bodies and 61 and 62 as results.
/// The object names the body groups 81 and 82.
fn owned(
    owner_type: &str,
    paired: bool,
    nodes: &PasteNodes,
) -> (Option<DesignBaseFeatureConstruction>, Vec<LossKind>) {
    let mut bytes = Vec::new();
    indexed_header(&mut bytes, *b"300", OWNER);
    bytes.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0]);
    bytes.extend_from_slice(&2_u32.to_le_bytes());
    typed_local_reference(&mut bytes, 81, GROUP_TYPE);
    typed_local_reference(&mut bytes, 82, GROUP_TYPE);
    typed_local_reference(&mut bytes, u64::from(SCOPE), BASE_FEATURE_TYPE);
    bytes.extend_from_slice(&[0; 28]);
    lp_utf16(&mut bytes, NULL_GUID);
    if paired {
        indexed_header(&mut bytes, *b"264", OWNER);
    }
    let start = bytes.len();
    indexed_header(&mut bytes, *b"301", SCOPE);
    bytes.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 0, 1]);
    bytes.extend_from_slice(&4_u32.to_le_bytes());
    for body in [71, 72, 61, 62] {
        typed_local_reference(&mut bytes, body, BODY_PRESENTATION_TYPE_GUID);
        bytes.extend_from_slice(&[0; 4]);
    }
    let reference_count = bytes.len();
    bytes.resize(reference_count + 512, 0);
    let scope = owned_scope(start, reference_count);
    let types = [crate::design::test_support::segment_type(
        "f3d:Design1/MetaStream.dat:design-type#0".into(),
        0,
        owner_type,
        1,
        vec![u64::from(OWNER)],
    )];
    let records = crate::metastream::IndexedRecordOffsets::build(&bytes);
    let owners = timeline_body_owners(&bytes, &records, types.iter());
    let mut losses = Vec::new();
    let construction = crate::test_support::with_decode_context(|ctx| {
        timeline_owned_base_feature(
            ctx,
            View::over_retained(&bytes),
            &scope,
            &owners[&SCOPE],
            nodes,
            &mut losses,
        )
        .unwrap()
    });
    (
        construction,
        losses.into_iter().map(|loss| loss.code).collect(),
    )
}

fn sources_of_groups(sources: &[(u64, u64)]) -> PasteNodes {
    PasteNodes {
        groups: sources
            .iter()
            .map(|&(group, entity_suffix)| {
                let source = DesignPasteSource {
                    entity_suffix,
                    node_guid_offset: 0,
                };
                (group, source)
            })
            .collect::<HashMap<_, _>>(),
        ..PasteNodes::default()
    }
}

#[test]
fn a_paste_reads_typed_body_runs_and_the_sources_of_its_groups() {
    let paired = F3dLossCode::FeatureOwnedBodyPairingAssumed.kind();
    let unresolved = F3dLossCode::FeaturePasteSourcesUnresolved.kind();
    for (owner_type, groups, sources, losses) in [
        (
            PASTE_BODIES_TYPE_GUID,
            &[(81, 91), (82, 92)][..],
            &[91, 92][..],
            &[&paired, &paired][..],
        ),
        (
            PASTE_BODIES_TYPE_GUID,
            &[(81, 91)][..],
            &[][..],
            &[&paired, &unresolved][..],
        ),
        (
            BODY_TO_COMPONENT_TYPE_GUID,
            &[(81, 91), (82, 92)][..],
            &[][..],
            &[&paired][..],
        ),
    ] {
        let (construction, charged) = owned(owner_type, true, &sources_of_groups(groups));
        let construction = construction.expect("the two body runs");
        assert_eq!(construction.timeline_owner(), Some(OWNER));
        assert!(construction.body_entity_suffixes().eq([61, 62]));
        assert!(
            construction
                .copy_source_suffixes()
                .eq(sources.iter().copied()),
            "{owner_type} {groups:?}"
        );
        assert!(
            charged.iter().eq(losses.iter().copied()),
            "{owner_type} {groups:?} {charged:?}"
        );
    }
}

#[test]
fn an_object_without_a_paired_header_reads_no_typed_body_runs() {
    for owner_type in [PASTE_BODIES_TYPE_GUID, BODY_TO_COMPONENT_TYPE_GUID] {
        assert_eq!(
            owned(owner_type, false, &PasteNodes::default()),
            (None, vec![]),
            "{owner_type}"
        );
    }
}
