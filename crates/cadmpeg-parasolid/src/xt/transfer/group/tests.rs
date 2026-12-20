// SPDX-License-Identifier: Apache-2.0
//! Unit tests for the GROUP record transfer.

use std::collections::BTreeMap;

use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue};
use cadmpeg_ir::document::CadIr;

use super::{attach_groups, GroupFact, StreamGroups, GROUP_ATTRIBUTE, GROUP_MEMBER_ATTRIBUTE};
use crate::xt::identity::{ParasolidAnnotationProfile, ParasolidIdentityProfile, XtProfiles};

const NX_PROFILES: XtProfiles<'static> = XtProfiles::new(
    &ParasolidIdentityProfile::new("nx"),
    &ParasolidAnnotationProfile,
);

#[test]
fn a_group_with_an_unowned_member_targets_the_document() {
    let mut ir = CadIr::empty();
    attach_groups(
        &mut ir,
        NX_PROFILES,
        &BTreeMap::from([(3, "seg".to_owned())]),
        vec![StreamGroups {
            ordinal: 3,
            groups: vec![GroupFact {
                node_id: 40,
                kind: 2,
                pos: 117,
                members: vec![(9, None)],
            }],
        }],
        &BTreeMap::new(),
    )
    .expect("the group transfers");
    let rows: Vec<(&str, &str, &AttributeTarget, &[Option<AttributeValue>])> = ir
        .model
        .attributes
        .iter()
        .map(|row| {
            (
                row.id.as_str(),
                row.name.as_str(),
                &row.target.entity,
                row.values.as_slice(),
            )
        })
        .collect();
    assert_eq!(
        rows,
        [
            (
                "nx:xt:group#seg-117",
                GROUP_ATTRIBUTE,
                &AttributeTarget::Document,
                [
                    Some(AttributeValue::Integer(40)),
                    Some(AttributeValue::Integer(2)),
                    Some(AttributeValue::Integer(1)),
                ]
                .as_slice(),
            ),
            (
                "nx:xt:group-member#seg-117-0",
                GROUP_MEMBER_ATTRIBUTE,
                &AttributeTarget::Document,
                [
                    Some(AttributeValue::Integer(40)),
                    Some(AttributeValue::Integer(2)),
                    Some(AttributeValue::Integer(9)),
                ]
                .as_slice(),
            ),
        ]
    );
}
