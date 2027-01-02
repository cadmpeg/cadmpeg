// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};

#[test]
fn polycurve_states_continuity_where_adjacent_pieces_meet() {
    use crate::test_support::test_archive as support;
    use cadmpeg_ir::geometry::CompositeCurveTransition;

    let children = [
        line([0.0, 0.0, 0.0], [1.0, 0.0, 0.0]),
        line([1.0, 0.0, 0.0], [1.0, 1.0, 0.0]),
        line([1.0, 1.5, 0.0], [0.0, 0.0, 0.0]),
    ];
    let bytes = support::archive(&[support::object_record(
        4,
        support::POLYCURVE_CLASS,
        &support::polycurve_payload(&[0.0, 1.0, 2.0, 3.0], &children),
    )]);
    assert_eq!(
        composite_transitions(bytes),
        [
            CompositeCurveTransition::Continuous,
            CompositeCurveTransition::Discontinuous,
            CompositeCurveTransition::Continuous,
        ]
    );
}

#[test]
fn polycurve_tests_continuity_on_file_unit_coordinates() {
    use crate::test_support::test_archive as support;
    use cadmpeg_ir::geometry::CompositeCurveTransition;

    let join = 1.0 + 2.0_f64.powi(-33);
    let children = [
        line([0.0, 0.0, 0.0], [1.0, 0.0, 0.0]),
        line([join, 0.0, 0.0], [1.0, 1.0, 0.0]),
    ];
    let inches = 8;
    let bytes = support::archive_unit(
        inches,
        &[support::object_record(
            4,
            support::POLYCURVE_CLASS,
            &support::polycurve_payload(&[0.0, 1.0, 2.0], &children),
        )],
    );
    assert_eq!(
        composite_transitions(bytes),
        [
            CompositeCurveTransition::Continuous,
            CompositeCurveTransition::Discontinuous,
        ]
    );
}

#[test]
fn construction_profiles_that_do_not_meet_report_the_moved_join() {
    use crate::test_support::test_archive as support;
    use cadmpeg_ir::codec::{Codec, DecodeOptions};

    let gapped = |dimension: i32| {
        let segment = |start, end| {
            let (class, mut payload) = line(start, end);
            payload.truncate(payload.len() - 4);
            payload.extend(dimension.to_le_bytes());
            (class, payload)
        };
        let payload = support::polycurve_payload(
            &[0.0, 1.0, 2.0],
            &[
                segment([0.0, 0.0, 0.0], [1.0, 0.0, 0.0]),
                segment([1.0, 0.01, 0.0], [2.0, 0.0, 0.0]),
            ],
        );
        support::class_wrapper(support::POLYCURVE_CLASS, &payload)
    };
    let (class, straight) = line([0.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
    let mut sum = vec![0x10];
    sum.extend([0_u8; 72]);
    sum.extend(gapped(3));
    sum.extend(support::class_wrapper(class, &straight));
    let extrusion =
        crate::extrusion::tests::payload_with_profile(2, [false, false], None, gapped(2));
    for record in [
        support::object_record(8, crate::surfaces::SUM_SURFACE.to_wire(), &sum),
        support::object_record(0x10, support::EXTRUSION_CLASS, &extrusion),
    ] {
        let decoded = crate::RhinoCodec
            .decode(
                &mut std::io::Cursor::new(support::archive(&[record])),
                &DecodeOptions::default(),
            )
            .expect("the construction decodes");
        assert_eq!(decoded.ir().geometry.surfaces.len(), 1);
        let joins = decoded
            .report()
            .losses
            .iter()
            .filter(|loss| loss.code == crate::loss::RhinoLossCode::PolycurveJoinGap.kind())
            .count();
        assert_eq!(joins, 1, "{:?}", decoded.report().losses);
    }
}

#[test]
fn a_resource_limit_below_a_polycurve_stays_a_resource_limit() {
    use super::{decoded_nurbs, line_nurbs, test_association, CandidateError};
    use cadmpeg_ir::scalar::FiniteReal;

    let curve = crate::decoded_curve::DecodedCurve::Compound {
        children: vec![(FiniteReal::ZERO, decoded_nurbs(line_nurbs(0.0, 1.0, false)))],
        end_parameter: FiniteReal::ONE,
        scale: super::MillimeterScale::IDENTITY,
        warnings: super::Diagnostics::new(),
    };
    let mut policy = cadmpeg_core::decode::DecodePolicy::service();
    policy.limits.max_recursion_depth = 1;
    let refusal = cadmpeg_core::decode::test_support::with_decode_context(&[0], &policy, |ctx| {
        super::super::commit_curve_tree(
            ctx,
            &mut super::CadIr::empty(),
            &mut cadmpeg_ir::Annotations::default(),
            curve,
            super::super::CurveTreeSource {
                key: "a",
                association: &test_association(),
                path: "root",
            },
        )
    });
    assert!(matches!(
        refusal,
        Err(CandidateError::Codec(
            cadmpeg_core::CodecError::ResourceLimit(_)
        ))
    ));
}

fn line(origin: [f64; 3], direction: [f64; 3]) -> ([u8; 16], Vec<u8>) {
    use crate::test_support::test_archive as support;
    (
        support::LINE_CLASS,
        support::line_payload(origin, direction, [0.0, 1.0]),
    )
}

fn composite_transitions(bytes: Vec<u8>) -> Vec<cadmpeg_ir::geometry::CompositeCurveTransition> {
    use cadmpeg_ir::codec::{Codec, DecodeOptions};

    let decoded = crate::RhinoCodec
        .decode(&mut std::io::Cursor::new(bytes), &DecodeOptions::default())
        .expect("the polycurve archive decodes");
    decoded
        .ir()
        .geometry
        .curves
        .iter()
        .find_map(|curve| match &curve.geometry {
            CurveGeometry::Solved(SolvedCurveGeometry::Composite { segments, .. }) => Some(
                segments
                    .iter()
                    .map(|segment| segment.transition)
                    .collect::<Vec<_>>(),
            ),
            _ => None,
        })
        .expect("the polycurve decodes to a composite curve")
}

#[test]
fn a_polycurve_derives_its_transitions_and_the_pieces_that_it_moves() {
    use crate::test_support::test_archive as support;
    use cadmpeg_ir::codec::{Codec, DecodeOptions};
    use cadmpeg_ir::Exactness;

    let children = [
        line([0.0, 0.0, 0.0], [1.0, 0.0, 0.0]),
        line([1.0, 0.0, 0.0], [1.0, 1.0, 0.0]),
    ];
    let bytes = support::archive(&[support::object_record(
        4,
        support::POLYCURVE_CLASS,
        &support::polycurve_payload(&[0.0, 1.0, 2.0], &children),
    )]);
    let decoded = crate::RhinoCodec
        .decode(&mut std::io::Cursor::new(bytes), &DecodeOptions::default())
        .expect("the polycurve archive decodes");
    let exactness = decoded.source_fidelity().annotations.exactness();
    let (composite, segments) = decoded
        .ir()
        .geometry
        .curves
        .iter()
        .find_map(|curve| match &curve.geometry {
            CurveGeometry::Solved(SolvedCurveGeometry::Composite { segments, .. }) => {
                Some((&curve.id, segments))
            }
            _ => None,
        })
        .expect("a composite curve");
    let note = &exactness[composite.as_str()];
    assert_eq!(note.entity(), Exactness::ByteExact);
    let fields = note
        .fields()
        .iter()
        .map(|(field, exactness)| (field.as_str(), *exactness))
        .collect::<Vec<_>>();
    assert_eq!(
        fields,
        [
            ("geometry.value.segments.0.transition", Exactness::Derived),
            ("geometry.value.segments.1.transition", Exactness::Derived),
        ]
    );
    let pieces = segments
        .iter()
        .map(|segment| {
            exactness
                .get(segment.curve.as_str())
                .map(cadmpeg_ir::annotations::ExactnessNote::entity)
        })
        .collect::<Vec<_>>();
    assert_eq!(pieces, [None, Some(Exactness::Derived)]);
}
