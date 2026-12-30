// SPDX-License-Identifier: Apache-2.0

use crate::test_support::decode;
use crate::test_support::test_owned::{owned_test_file, OwnedTestEntity};
use cadmpeg_ir::SourceGeometryRole;

#[test]
fn failed_trim_marks_its_support_before_any_neutral_owner_exists() {
    let support = || {
        OwnedTestEntity::new(
            128,
            0,
            "SUPPORT",
            "00000000",
            "128,1,1,1,1,0,0,1,0,0,0,0,1,1,0,0,1,1,1,1,1,1,0,0,0,1,0,0,0,1,0,1,1,0,0,1,0,1;",
        )
    };
    let independent = crate::test_support::decode(owned_test_file(&[support()]));
    assert_eq!(
        independent.ir().geometry.surfaces[0]
            .source_object
            .as_ref()
            .unwrap()
            .geometry_role,
        Some(SourceGeometryRole::Independent)
    );
    let failed = crate::test_support::decode(owned_test_file(&[
        support(),
        OwnedTestEntity::new(144, 0, "TRIM", "00000000", "144,1,2,0,0;"),
    ]));
    assert!(failed.ir().geometry.faces.is_empty());
    assert_eq!(failed.ir().geometry.surfaces.len(), 1);
    assert_eq!(
        failed.ir().geometry.surfaces[0]
            .source_object
            .as_ref()
            .unwrap()
            .geometry_role,
        Some(SourceGeometryRole::Support)
    );
    assert!(!failed.report().losses.is_empty());
}

#[test]
fn logical_group_members_keep_their_independent_geometry_role() {
    let result = crate::test_support::decode(owned_test_file(&[
        OwnedTestEntity::new(110, 0, "LINE", "00000000", "110,0,0,0,1,0,0;"),
        OwnedTestEntity::new(402, 7, "GROUP", "00000000", "402,1,1;"),
    ]));
    assert_eq!(
        result.ir().geometry.curves[0]
            .source_object
            .as_ref()
            .unwrap()
            .geometry_role,
        Some(SourceGeometryRole::Independent)
    );
}

#[test]
fn declared_counts_cannot_make_support_scanning_escape_the_primary_span() {
    use crate::parameter::{ParameterRecord, Token, TokenValue};
    let values = [102, i64::MAX, 1, 3];
    let tokens = values
        .into_iter()
        .enumerate()
        .map(|(index, value)| Token::from_test(TokenValue::Integer(value), index..index + 1))
        .collect();
    let record =
        ParameterRecord::from_test_tokens(5, 1..2, Vec::new(), values.len(), tokens, Vec::new());
    let owner = crate::test_support::directory_target(5, 102);
    let mut targets = Vec::new();
    super::visit_support_fields(&owner, &record, &mut |index, _| {
        targets.push(record.integer(index).unwrap());
    });
    assert_eq!(targets, [1, 3]);
}

#[test]
fn unreadable_owner_flag_keeps_its_readable_support_pointer() {
    use crate::test_support::test_owned::{owned_test_file, OwnedTestEntity};

    for claim in ["1E999", "bad", "3Hbad"] {
        let bytes = owned_test_file(&[
            OwnedTestEntity::new(108, 0, "PLANE", "00000000", "108,0,0,1,0,0,0,0,0,0;"),
            OwnedTestEntity::new(144, 0, "OWNER", "00000000", format!("144,1,{claim},0;")),
        ]);
        let result = decode(bytes);
        assert_eq!(result.ir().geometry.surfaces.len(), 1);
        assert_eq!(
            result.ir().geometry.surfaces[0]
                .source_object
                .as_ref()
                .unwrap()
                .geometry_role,
            Some(cadmpeg_ir::SourceGeometryRole::Support)
        );
    }
}

#[test]
fn visit_fixed_items_rejects_zero_stride_without_panicking() {
    use crate::parameter::{ParameterRecord, Token, TokenValue};
    let values = [102, 2, 1, 3];
    let tokens = values
        .into_iter()
        .enumerate()
        .map(|(index, value)| Token::from_test(TokenValue::Integer(value), index..index + 1))
        .collect();
    let record =
        ParameterRecord::from_test_tokens(5, 1..2, Vec::new(), values.len(), tokens, Vec::new());
    let mut visited = Vec::new();
    super::visit_fixed_items(&record, 1, 2, 0, &mut |index, _| visited.push(index));
    assert!(visited.is_empty());
    super::visit_fixed_items(&record, 1, 2, 1, &mut |index, _| visited.push(index));
    assert_eq!(visited, [2, 3]);
}
