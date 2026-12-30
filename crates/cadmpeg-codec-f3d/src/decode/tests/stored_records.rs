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

#[test]
fn the_stored_records_of_a_document_keep_every_field() {
    for (name, bytes) in [
        (
            "base_feature_two_named_bodies",
            &include_bytes!("../../../../../corpus/f3d/base_feature_two_named_bodies.f3d")[..],
        ),
        (
            "boundary_fill_two_cells",
            &include_bytes!("../../../../../corpus/f3d/boundary_fill_two_cells.f3d")[..],
        ),
        (
            "chamfer_mixed_sets",
            &include_bytes!("../../../../../corpus/f3d/chamfer_mixed_sets.f3d")[..],
        ),
        (
            "circular_axis_edge",
            &include_bytes!("../../../../../corpus/f3d/circular_axis_edge.f3d")[..],
        ),
        (
            "coil_join_face",
            &include_bytes!("../../../../../corpus/f3d/coil_join_face.f3d")[..],
        ),
        (
            "combine_keep_tools",
            &include_bytes!("../../../../../corpus/f3d/combine_keep_tools.f3d")[..],
        ),
        (
            "component_pattern_circular",
            &include_bytes!("../../../../../corpus/f3d/component_pattern_circular.f3d")[..],
        ),
        (
            "copy_paste_three_bodies",
            &include_bytes!("../../../../../corpus/f3d/copy_paste_three_bodies.f3d")[..],
        ),
        (
            "corner_closure_square_relief",
            &include_bytes!("../../../../../corpus/f3d/corner_closure_square_relief.f3d")[..],
        ),
        (
            "draft_fixed_parting_line",
            &include_bytes!("../../../../../corpus/f3d/draft_fixed_parting_line.f3d")[..],
        ),
        (
            "edge_flange_two_mitered",
            &include_bytes!("../../../../../corpus/f3d/edge_flange_two_mitered.f3d")[..],
        ),
        (
            "emboss_raised",
            &include_bytes!("../../../../../corpus/f3d/emboss_raised.f3d")[..],
        ),
        (
            "extrude_two_sided_signs",
            &include_bytes!("../../../../../corpus/f3d/extrude_two_sided_signs.f3d")[..],
        ),
        (
            "fillet_three_edges_at_corner",
            &include_bytes!("../../../../../corpus/f3d/fillet_three_edges_at_corner.f3d")[..],
        ),
        (
            "form_plane_thickened",
            &include_bytes!("../../../../../corpus/f3d/form_plane_thickened.f3d")[..],
        ),
        (
            "hole_participants_edited",
            &include_bytes!("../../../../../corpus/f3d/hole_participants_edited.f3d")[..],
        ),
        (
            "joint_revolute_limits",
            &include_bytes!("../../../../../corpus/f3d/joint_revolute_limits.f3d")[..],
        ),
        (
            "loft_body_edge",
            &include_bytes!("../../../../../corpus/f3d/loft_body_edge.f3d")[..],
        ),
        (
            "mesh_cut_flip",
            &include_bytes!("../../../../../corpus/f3d/mesh_cut_flip.f3d")[..],
        ),
        (
            "mirror_body_combine",
            &include_bytes!("../../../../../corpus/f3d/mirror_body_combine.f3d")[..],
        ),
        (
            "motion_link_reversed",
            &include_bytes!("../../../../../corpus/f3d/motion_link_reversed.f3d")[..],
        ),
        (
            "path_pattern_oriented",
            &include_bytes!("../../../../../corpus/f3d/path_pattern_oriented.f3d")[..],
        ),
        (
            "revolve_two_sides_negative",
            &include_bytes!("../../../../../corpus/f3d/revolve_two_sides_negative.f3d")[..],
        ),
        (
            "rib_two_lines",
            &include_bytes!("../../../../../corpus/f3d/rib_two_lines.f3d")[..],
        ),
        (
            "shell_two_faces",
            &include_bytes!("../../../../../corpus/f3d/shell_two_faces.f3d")[..],
        ),
        (
            "split_face_origin_axis",
            &include_bytes!("../../../../../corpus/f3d/split_face_origin_axis.f3d")[..],
        ),
        (
            "sweep_sheet_edge",
            &include_bytes!("../../../../../corpus/f3d/sweep_sheet_edge.f3d")[..],
        ),
        (
            "thin_extrude_two_sided",
            &include_bytes!("../../../../../corpus/f3d/thin_extrude_two_sided.f3d")[..],
        ),
        (
            "timeline_group_suppressed",
            &include_bytes!("../../../../../corpus/f3d/timeline_group_suppressed.f3d")[..],
        ),
        (
            "trim_plane_upper",
            &include_bytes!("../../../../../corpus/f3d/trim_plane_upper.f3d")[..],
        ),
        (
            "ucs_face_center",
            &include_bytes!("../../../../../corpus/f3d/ucs_face_center.f3d")[..],
        ),
        (
            "unfold_one_bend",
            &include_bytes!("../../../../../corpus/f3d/unfold_one_bend.f3d")[..],
        ),
    ] {
        assert!(
            assert_the_stored_records_keep_every_field(name, bytes) > 5,
            "{name}"
        );
    }
}
