// SPDX-License-Identifier: Apache-2.0
//! The stored form of the native records that the design layer of an archive reads.

use crate::decode::NativeCompact;
use crate::design_v11::records::Records;

/// `row` with positive zeros: the stored form keeps no sign of a zero.
fn unsigned_zeros(row: &str) -> String {
    [", ", "]", ")", " }"]
        .iter()
        .fold(row.to_owned(), |row, end| {
            row.replace(&format!("-0.0{end}"), &format!("0.0{end}"))
        })
}

fn assert_the_stored_records_keep_every_field(name: &str, bytes: &[u8]) -> usize {
    crate::test_support::with_decode_context(|ctx| {
        let scan =
            crate::container::scan(ctx, cadmpeg_core::decode::View::over_retained(bytes)).unwrap();
        let token = cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec);
        let decoded = super::super::decode_scanned_document(
            ctx,
            token,
            &scan,
            crate::report::ReportScope::Standalone,
            std::collections::BTreeMap::new(),
            NativeCompact::ArchiveMember,
        )
        .unwrap();
        let stored = Records::load(ctx, decoded.ir.native.own(token).unwrap()).unwrap();
        let mut held = 0;
        for ((arena, decoded), (_, stored)) in decoded.records.rows().iter().zip(stored.rows()) {
            assert_eq!(decoded.len(), stored.len(), "{name}: {arena}");
            for (decoded, stored) in decoded.iter().zip(&stored) {
                assert_eq!(
                    unsigned_zeros(decoded),
                    unsigned_zeros(stored),
                    "{name}: {arena}"
                );
            }
            held += usize::from(!decoded.is_empty());
        }
        held
    })
}

macro_rules! documents {
    ($($name:literal),+ $(,)?) => {
        [$((
            $name,
            &include_bytes!(concat!("../../../../../corpus/f3d/", $name, ".f3d"))[..],
        )),+]
    };
}

#[test]
fn the_stored_records_of_a_document_keep_every_field() {
    for (name, bytes) in documents![
        "base_feature_two_named_bodies",
        "boundary_fill_two_cells",
        "chamfer_mixed_sets",
        "circular_axis_edge",
        "coil_join_face",
        "combine_keep_tools",
        "component_pattern_circular",
        "copy_paste_three_bodies",
        "corner_closure_square_relief",
        "draft_fixed_parting_line",
        "edge_flange_two_mitered",
        "emboss_raised",
        "extrude_two_sided_signs",
        "fillet_three_edges_at_corner",
        "form_plane_thickened",
        "hole_participants_edited",
        "joint_revolute_limits",
        "loft_body_edge",
        "mesh_cut_flip",
        "mirror_body_combine",
        "motion_link_reversed",
        "path_pattern_oriented",
        "revolve_two_sides_negative",
        "rib_two_lines",
        "shell_two_faces",
        "split_face_origin_axis",
        "sweep_sheet_edge",
        "thin_extrude_two_sided",
        "timeline_group_suppressed",
        "trim_plane_upper",
        "ucs_face_center",
        "unfold_one_bend",
    ] {
        assert!(
            assert_the_stored_records_keep_every_field(name, bytes) > 5,
            "{name}"
        );
    }
}
