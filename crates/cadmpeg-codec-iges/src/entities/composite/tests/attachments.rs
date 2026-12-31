// SPDX-License-Identifier: Apache-2.0

use super::{composite, decode_v4_with_line_fonts, joined_lines, point};
use crate::loss::IgesLossCode;
use crate::test_support::test_owned::{owned_test_file_with_global, OwnedTestEntity};
use crate::test_support::{code_count, decode, reported_count, GLOBAL_V5_0};

fn attached_composite(
    attachments: impl IntoIterator<Item = OwnedTestEntity>,
    members: &str,
) -> Vec<OwnedTestEntity> {
    attachments
        .into_iter()
        .chain(joined_lines())
        .chain([composite(members)])
        .collect()
}

#[test]
fn decode_projects_a_v4_composite_with_a_point_attachment() {
    let result = decode_v4_with_line_fonts(
        &attached_composite([point("POINT", "116,0,0,0,0;")], "102,3,1,3,5;"),
        1,
    );

    assert_eq!(result.ir().geometry.procedural_curves.len(), 1);
    assert_eq!(
        code_count(result.report(), IgesLossCode::GeometryNotProjected),
        0
    );
}

#[test]
fn decode_projects_a_v5_composite_with_a_connect_point_attachment() {
    let connect_point = OwnedTestEntity::new(
        132,
        0,
        "CONNECT",
        "00010400",
        "132,0,0,0,0,1,1,2HP1,0,3HCP1,0,1,1,0,0;",
    );
    let result = decode(owned_test_file_with_global(
        &attached_composite([connect_point], "102,3,1,3,5;"),
        GLOBAL_V5_0,
    ));

    assert_eq!(result.ir().geometry.procedural_curves.len(), 1);
    assert_eq!(
        code_count(result.report(), IgesLossCode::GeometryNotProjected),
        0
    );
}

#[test]
fn decode_rejects_a_composite_point_attachment_at_the_wrong_curve_endpoint() {
    let result = decode_v4_with_line_fonts(
        &attached_composite([point("POINT", "116,0.5,0,0,0;")], "102,3,1,3,5;"),
        1,
    );

    assert!(result.ir().geometry.procedural_curves.is_empty());
    assert_eq!(
        reported_count(result.report(), IgesLossCode::GeometryNotProjected),
        1
    );
}

#[test]
fn decode_rejects_consecutive_point_members_in_a_composite_with_curve_members() {
    let points = [
        point("POINT1", "116,0,0,0,0;"),
        point("POINT2", "116,0,0,0,0;"),
    ];
    let result = decode_v4_with_line_fonts(&attached_composite(points, "102,4,1,3,5,7;"), 1);

    assert!(result.ir().geometry.procedural_curves.is_empty());
    assert_eq!(
        reported_count(result.report(), IgesLossCode::GeometryNotProjected),
        1
    );
}

#[test]
fn noncanonical_composite_metadata_losses_carry_provenance() {
    use crate::test_support::source_tag;

    let result = decode(owned_test_file_with_global(
        &[
            OwnedTestEntity::new(110, 0, "L1", "00000000", "110,0,0,0,1,0,0;"),
            OwnedTestEntity::new(110, 0, "L2", "00000000", "110,1,0,0,2,0,0;"),
            OwnedTestEntity::new(102, 0, "COMP", "00000000", "102,2,1,3;"),
        ],
        GLOBAL_V5_0,
    ));
    let noncanonical: Vec<_> = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == IgesLossCode::DirectoryMetadataNoncanonical.kind())
        .collect();
    assert!(!noncanonical.is_empty(), "{:#?}", result.report().losses);
    for loss in noncanonical {
        assert_eq!(
            source_tag(loss),
            Some("directory_entry:D5"),
            "missing provenance on {loss:#?}"
        );
    }
}
