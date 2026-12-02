// SPDX-License-Identifier: Apache-2.0

use crate::design::feature_project::reverse_normal::project_reverse_normal;
use crate::design::feature_project::scope_order::authored_scope_ordinals;
use crate::records::feature::body_ops::DesignReverseNormalOperation;
use crate::records::feature::scope::{
    DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut,
};
use crate::records::identity::{Located, ReferenceRun};
use crate::records::references::DesignClassTag;
use crate::records::topology::construction::{
    DesignConstructionOperandGroup, DesignConstructionOperandGroupDraft,
    DesignConstructionOperandGroupFrame, DesignConstructionOperandGroupFrameDraft,
    DesignConstructionOperandRole,
};
use crate::records::topology::extrude_selection::DesignOperandRole;
use crate::test_support::reverse_normal::{linked, timeline};
use cadmpeg_core::decode::u64_from_index;
use cadmpeg_ir::features::selections::BodySelection;
use cadmpeg_ir::features::{FeatureDefinition, FeatureOperation};

const STREAM: &str = "f3d:native/BulkStream.dat";
const SCOPE: u32 = 700;
const GROUP: u32 = 704;
const BODIES: [u32; 2] = [707, 711];

fn scope(body_group: Option<u32>) -> DesignParameterScope {
    let mut scope = DesignParameterScope::empty(
        &format!("{STREAM}:design-parameter-scope#{SCOPE}"),
        DesignFeatureKind::ReverseNormal,
        SCOPE,
    );
    scope
        .try_edit(|draft| {
            draft.reference_members = ReferenceRun::unlocated(vec![GROUP, BODIES[0], BODIES[1]]);
            draft.layout_fixture_references();
            draft.paired_byte_offset = draft.paired_byte_offset.max(draft.kind_offset + 96);
            draft.frame_length = draft.paired_byte_offset - draft.byte_offset;
            draft.layout_fixture_tail();
        })
        .unwrap();
    if let DesignScopePayloadMut::ReverseNormal(slot) = scope.payload_mut() {
        *slot = body_group.map(|value| DesignReverseNormalOperation {
            body_group: Located { value, offset: 26 },
            link: None,
        });
    }
    scope
}

fn group(scope_reference_ordinal: u32, members: &[u32]) -> DesignConstructionOperandGroup {
    DesignConstructionOperandGroup::try_from(DesignConstructionOperandGroupDraft {
        id: format!("{STREAM}:design-construction-operand-group#{GROUP}"),
        scope_record_index: SCOPE,
        scope_reference_ordinal,
        record_index: GROUP,
        byte_offset: 0,
        class_tag: DesignClassTag::try_from("329".to_owned()).unwrap(),
        members: members
            .iter()
            .copied()
            .enumerate()
            .map(|(index, value)| Located {
                value,
                offset: u64_from_index(index) * 11,
            })
            .collect(),
        lost_edge_references: Vec::new(),
        frame: DesignConstructionOperandGroupFrame::try_from(
            DesignConstructionOperandGroupFrameDraft {
                member_count_offset: 0,
                auxiliary_records: Vec::new(),
                auxiliary_paths: Vec::new(),
                trailing_records: Vec::new(),
                trailing_transforms: Vec::new(),
                trailing_dual_transforms: Vec::new(),
                trailing_flags: Vec::new(),
                opaque_index: 1,
                opaque_index_offset: 18,
                opaque_scalar: 0.0,
                opaque_scalar_offset: 22,
                variant: false,
                closing_flag: false,
            },
        )
        .unwrap(),
        operand_role: DesignConstructionOperandRole::Other(DesignOperandRole::BODIES_A),
        role_offset: 0,
        paired_class_tag: DesignClassTag::try_from("268".to_owned()).unwrap(),
        paired_byte_offset: 0,
    })
    .unwrap()
}

fn reversal(group: &DesignConstructionOperandGroup) -> FeatureDefinition {
    FeatureDefinition::Operation(FeatureOperation::ReverseShape {
        source: BodySelection::Native(group.id.clone()),
    })
}

#[test]
fn whole_body_members_project_a_shape_reversal() {
    let group = group(0, &BODIES);
    let definition = project_reverse_normal(&scope(Some(GROUP)), std::slice::from_ref(&group));
    assert_eq!(definition, Some(reversal(&group)));
}

#[test]
fn body_group_outside_the_prefix_and_reference_table_stays_native() {
    for (target, ordinal, members) in [
        (None, 0, &BODIES[..]),
        (Some(BODIES[0]), 0, &BODIES),
        (Some(GROUP), 1, &BODIES),
        (Some(GROUP), 0, &[BODIES[1], BODIES[0]]),
        (Some(GROUP), 0, &BODIES[..1]),
    ] {
        let group = group(ordinal, members);
        let definition = project_reverse_normal(&scope(target), &[group]);
        assert_eq!(definition, None);
    }
}

/// A Reverse Normal scope at `record_index` whose prefix stores `link`.
#[test]
fn linked_scopes_take_the_timeline_positions_after_their_timeline_item() {
    const LINK: &str = "180f14e0-154e-434b-acff-8bfbd101803c";
    const OTHER_LINK: &str = "2a6b1c7d-0e3f-4a5b-9c8d-7e6f5a4b3c2d";
    let scopes = [
        linked(100, Some(LINK)),
        linked(200, None),
        linked(250, Some(LINK)),
        linked(300, Some(LINK)),
        linked(400, Some(OTHER_LINK)),
    ];
    let timelines = [timeline(&[100, 200])];
    let authored = authored_scope_ordinals(&scopes, &timelines).unwrap();
    let mut ordinals = authored
        .iter()
        .map(|((_, record_index), ordinal)| (*record_index, *ordinal))
        .collect::<Vec<_>>();
    ordinals.sort_unstable();
    assert_eq!(ordinals, [(100, 0), (200, 3), (250, 1), (300, 2)]);
    let ordered = crate::design::feature_project::reverse_normal::record_ordered_linked_scopes(
        &scopes, &timelines, &authored,
    );
    assert_eq!(
        ordered
            .iter()
            .map(|scope| (scope.scope_id.as_str(), scope.link.as_str()))
            .collect::<Vec<_>>(),
        [(scopes[2].id.as_str(), LINK), (scopes[3].id.as_str(), LINK),]
    );
}

#[test]
fn a_link_that_two_timeline_items_carry_leaves_its_followers_unplaced() {
    const LINK: &str = "180f14e0-154e-434b-acff-8bfbd101803c";
    const OTHER_LINK: &str = "2a6b1c7d-0e3f-4a5b-9c8d-7e6f5a4b3c2d";
    let scopes = [
        linked(100, Some(LINK)),
        linked(200, Some(LINK)),
        linked(250, Some(LINK)),
        linked(300, Some(LINK)),
        linked(400, Some(OTHER_LINK)),
    ];
    let authored = authored_scope_ordinals(&scopes, &[timeline(&[100, 200])]).unwrap();
    let mut ordinals = authored
        .iter()
        .map(|((_, record_index), ordinal)| (*record_index, *ordinal))
        .collect::<Vec<_>>();
    ordinals.sort_unstable();
    assert_eq!(ordinals, [(100, 0), (200, 1)]);
    let unplaced =
        crate::design::feature_project::reverse_normal::unplaced_linked_scopes(&scopes, &authored);
    assert_eq!(
        unplaced
            .iter()
            .map(|scope| (scope.scope_id.as_str(), scope.link.as_str(), scope.shared))
            .collect::<Vec<_>>(),
        [
            (scopes[2].id.as_str(), LINK, true),
            (scopes[3].id.as_str(), LINK, true),
            (scopes[4].id.as_str(), OTHER_LINK, false),
        ]
    );
}

#[test]
fn placed_linked_scopes_without_a_timeline_item_for_their_link_are_not_record_ordered() {
    const LINK: &str = "180f14e0-154e-434b-acff-8bfbd101803c";
    let scopes = [linked(100, Some(LINK)), linked(200, Some(LINK))];
    let ordinals: std::collections::HashMap<(&str, u32), u64> = scopes
        .iter()
        .zip(0..)
        .map(|(scope, ordinal)| ((STREAM, scope.record_index), ordinal))
        .collect();
    assert!(
        crate::design::feature_project::reverse_normal::record_ordered_linked_scopes(
            &scopes,
            &[],
            &ordinals
        )
        .is_empty()
    );
}
