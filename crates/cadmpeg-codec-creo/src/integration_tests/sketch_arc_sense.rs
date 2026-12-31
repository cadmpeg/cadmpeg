// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::design::ops::sketch::PlanarCurve;

pub(super) fn nist_ctc_01_saved_arc_keeps_its_left_half(
    result: &cadmpeg_test_support::EditableDecodeResult,
) {
    assert!(result.ir().design.sketch_entities.iter().any(|entity| {
        let Some(PlanarCurve::Arc {
            center,
            radius,
            start,
            end,
        }) = entity.definition.solved_curve()
        else {
            return false;
        };
        (center.u + 325.0).abs() < 1e-9
            && center.v.abs() < 1e-9
            && (radius.get() - 20.0).abs() < 1e-9
            && (start.get() - std::f64::consts::FRAC_PI_2).abs() < 1e-12
            && (end.get() - 3.0 * std::f64::consts::FRAC_PI_2).abs() < 1e-12
    }));
}

#[test]
fn saved_section_arc_keeps_its_quarter_turn_or_reports_unread_angles() {
    for orientation in [None, Some(0), Some(1)] {
        for (parameters, angles_agree) in [
            (b"\x18\xe0\x02t1\0\x12".as_slice(), true),
            (b"\x12\xe0\x02t1\0\x18".as_slice(), false),
        ] {
            let readable = angles_agree && orientation != Some(1);
            let mut payload = b"feat_defs_917\0\xe0\x00gsec2d_ptr\0".to_vec();
            if let Some(orientation) = orientation {
                payload.extend_from_slice(
                    b"\xe0\x00segtab_ptr\0\xf8\x01\xf7\x33\xfb\xe2\
                \xe0\x01type\0\x03\xe0\x01dir\0\xf8\x03\x00\xe5\
                \xe0\x01pointid\0\xf8\x02\x01\x02\xe0\x01cntrid\0\x03\
                \xe0\x01arcorient\0",
                );
                payload.push(orientation);
                payload.extend_from_slice(
                    b"\xe0\x01verhor\0\xf6\xe0\x01radius\0\xf6\
                \xe0\x01radius2\0\xf6\xe0\x01ext_id\0\x09\xf2\xf7\x33\xe2\
                \xe0\x00order_table\0\xf8\x02\xf7\x42\xfb\xe2\
                \xe0\x01ext_id\0\x00\xe0\x01int_id\0\x00\xe0\x01bitmask\0\x00\
                \xf1\xf7\x42\xe2\x09\x03\x00\xe2",
                );
            }
            payload.extend_from_slice(
                b"\xe0\x00p_saved_result\0\xe0\x00entity(arc)\0\xe3\
            \xe0\x01id\0\x03\xe0\x00gen_info\0\xe2\
            \xe0\x02center\0\xf1\xf8\x03\x2a\xf0\x00\xe4\x18\
            \xe0\x02radius\0\x2a\xf0\x00\
            \xe0\x02end1\0\xf8\x03\x2f\x00\x00\x2a\xf0\x00\x18\
            \xe0\x02end2\0\xf8\x03\x2a\xf0\x00\x2f\x00\x00\x18\
            \xe0\x02t0\0",
            );
            payload.extend_from_slice(parameters);
            payload.extend_from_slice(b"\xf1\xf7\x42\xe3");
            let result = super::decode(crate::test_support::build_prt(
                "test",
                &[("FeatDefs", payload)],
            ));
            let arcs = result
                .ir()
                .design
                .sketch_entities
                .iter()
                .filter_map(|entity| match entity.definition.solved_curve()? {
                    PlanarCurve::Arc { start, end, .. } => Some((start.get(), end.get())),
                    _ => None,
                })
                .collect::<Vec<_>>();
            if readable {
                assert_eq!(arcs, [(0.0, std::f64::consts::FRAC_PI_2)]);
            } else {
                assert!(arcs.is_empty());
                // A segment row keeps its arc in the sketch without a curve.
                assert_eq!(
                    result.ir().design.sketch_entities.iter().any(|entity| {
                        crate::test_support::test_design::entity_kind(entity) == Some("creo:arc")
                    }),
                    orientation.is_some()
                );
                // The arc is reported once, by its segment or by itself.
                let unread_saved_arcs = result
                    .report()
                    .losses
                    .iter()
                    .filter(|loss| {
                        loss.code
                            == crate::loss::CreoLossCode::SectionSegmentGeometryUnresolved.kind()
                    })
                    .filter(|loss| loss.message.contains("unread saved arc"))
                    .count();
                assert_eq!(unread_saved_arcs, usize::from(orientation.is_none()));
                assert!(result.report().losses.iter().any(|loss| {
                    loss.code == crate::loss::CreoLossCode::SectionSegmentGeometryUnresolved.kind()
                }));
            }
        }
    }
}
