// SPDX-License-Identifier: Apache-2.0
//! Standalone topology follows IGES subordinate status.

use cadmpeg_ir::codec::{Codec, DecodeOptions};
use std::io::Cursor;

#[test]
fn dependent_curve_carriers_are_retained_without_standalone_wire_topology() {
    use crate::test_support::test_owned::{owned_test_file, OwnedTestEntity};
    for (kind, parameters) in [
        (100, "100,0,0,0,1,0,0,1;"),
        (110, "110,2,3,0,4,3,0;"),
        (126, "126,1,1,0,0,1,0,0,0,1,1,1,1,0,0,0,1,0,0,0,1,0,0,1;"),
    ] {
        for status in ["00010000", "00030000"] {
            let bytes =
                owned_test_file(&[OwnedTestEntity::new(kind, 0, "CURVE", status, parameters)]);
            let decoded = crate::IgesCodec
                .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
                .expect("dependent curve");
            assert_eq!(decoded.ir().geometry.curves.len(), 1);
            assert!(decoded.ir().geometry.bodies.is_empty());
            assert!(decoded.ir().geometry.edges.is_empty());
            assert!(decoded.ir().geometry.vertices.is_empty());
            assert!(decoded.ir().geometry.points.is_empty());
            assert!(decoded.ir().geometry.curves[0].parameter_range.is_some());
        }
    }
    let decoded = crate::test_support::decode(
        crate::test_support::test_procedural_surfaces::cacheless_line_tabulated_surface_file(),
    );
    assert!(
        !decoded.ir().geometry.curves.is_empty(),
        "surface support remains live"
    );
}

#[test]
fn consumed_boundary_carriers_keep_their_source_intervals() {
    let decoded = crate::test_support::decode(
        crate::test_support::test_surface_fixtures::trimmed_plane_file(),
    );
    assert_eq!(decoded.ir().geometry.curves.len(), 2);
    assert!(decoded
        .ir()
        .geometry
        .curves
        .iter()
        .all(|curve| curve.parameter_range
            == cadmpeg_ir::scalar::IncreasingParameterInterval::new([0.0, 4.0])));
}

#[test]
fn logical_group_members_keep_their_physical_wire_geometry() {
    use crate::test_support::test_owned::{owned_test_file, OwnedTestEntity};
    let bytes = owned_test_file(&[
        OwnedTestEntity::new(110, 0, "MEMBER", "00020000", "110,0,0,0,1,0,0;"),
        OwnedTestEntity::new(402, 7, "GROUP", "00000000", "402,1,1;"),
    ]);
    let decoded = crate::IgesCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("logically grouped wire");
    assert_eq!(decoded.ir().geometry.bodies.len(), 1);
    assert_eq!(decoded.ir().geometry.edges.len(), 1);
    assert_eq!(decoded.ir().geometry.vertices.len(), 2);
    assert!(cadmpeg_check::validate::validate_neutral(decoded.ir())
        .expect("wire validation")
        .is_ok());
}

#[test]
fn v4_noncanonical_line_font_loss_carries_provenance() {
    use crate::loss::IgesLossCode;
    use crate::test_support::test_owned::{
        owned_test_file_with_global_and_line_fonts, OwnedTestEntity,
    };
    use crate::test_support::{decode, source_tag, GLOBAL_V4_0};

    let result = decode(owned_test_file_with_global_and_line_fonts(
        &[OwnedTestEntity::new(
            110,
            0,
            "LINE",
            "00000000",
            "110,0,0,0,1,0,0;",
        )],
        GLOBAL_V4_0,
        &[(1, 0)],
    ));
    let loss = result
        .report()
        .losses
        .iter()
        .find(|loss| loss.code == IgesLossCode::DirectoryMetadataNoncanonical.kind())
        .expect("expected directory.metadata-noncanonical loss");
    assert_eq!(
        source_tag(loss),
        Some("directory_entry:D1"),
        "missing provenance on {loss:#?}"
    );
}
