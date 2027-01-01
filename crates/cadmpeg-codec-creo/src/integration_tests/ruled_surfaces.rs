// SPDX-License-Identifier: Apache-2.0

use std::f64::consts::{FRAC_PI_2, FRAC_PI_4};

use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::model_surface_point_by_id;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::ids::SurfaceId;
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::scalar::IncreasingParameterInterval;
use cadmpeg_test_support::ids::mint;

use crate::test_support::ruled_rows::{surface_row, Rail};

#[test]
fn mixed_ruled_rails_decode_and_evaluate_over_the_arc_interval() {
    for labelled in [false, true] {
        for line_first in [false, true] {
            for lower_bound in [0.0, FRAC_PI_2] {
                for flip in [1, 0xf6] {
                    let mut arc = Rail::upper_arc();
                    if lower_bound != 0.0 {
                        let Rail::Arc { bounds, .. } = &mut arc else {
                            panic!("expected an arc rail");
                        };
                        *bounds = [vec![0x12], vec![0x11]];
                    }
                    let mut rails = [Rail::lower_line(flip), arc];
                    if !line_first {
                        rails.reverse();
                    }
                    let mut payload = b"srf_array\0\xf8\x01".to_vec();
                    payload.extend(surface_row(7, labelled, &rails));
                    payload.extend_from_slice(b"crv_array\0\xf3\xf8\0");
                    let result = crate::test_support::decode_section("VisibGeom", payload);
                    let ir = result.ir();
                    let surface = mint::<SurfaceId>("creo:visibgeom:surface#7");
                    let procedural = ir
                        .geometry
                        .procedural_surfaces
                        .first()
                        .expect("ruled construction");
                    let ProceduralSurfaceDefinition::Ruled {
                        first,
                        second,
                        cache: None,
                    } = procedural.definition()
                    else {
                        panic!("ruled surface definition");
                    };
                    let (line, arc) = if line_first {
                        (first, second)
                    } else {
                        (second, first)
                    };
                    for (id, is_line) in [(line, true), (arc, false)] {
                        let curve = ir
                            .geometry
                            .curves
                            .iter()
                            .find(|curve| curve.id == *id)
                            .expect("rail curve");
                        assert_eq!(
                            curve
                                .parameter_range
                                .map(IncreasingParameterInterval::endpoints),
                            Some([lower_bound, lower_bound + FRAC_PI_2])
                        );
                        assert_eq!(
                            matches!(
                                &curve.geometry,
                                CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(_))
                            ),
                            is_line
                        );
                        assert_eq!(
                            matches!(
                                &curve.geometry,
                                CurveGeometry::Solved(SolvedCurveGeometry::Circle(_))
                            ),
                            !is_line
                        );
                    }
                    let index = ModelIndex::build(ir);
                    let v_line = if line_first { 0.0 } else { 1.0 };
                    for (u, v, expected) in [
                        (lower_bound, v_line, [4.0, 0.0, 0.0]),
                        (lower_bound + FRAC_PI_4, v_line, [2.0, 2.0, 0.0]),
                        (lower_bound + FRAC_PI_2, v_line, [0.0, 4.0, 0.0]),
                        (
                            lower_bound + FRAC_PI_4,
                            0.5,
                            [1.0 + 2.0_f64.sqrt() / 2.0, 1.0 + 2.0_f64.sqrt() / 2.0, 3.0],
                        ),
                    ] {
                        let point: [f64; 3] = model_surface_point_by_id(
                            EvaluationAdmission::Standard,
                            &index,
                            &surface,
                            u,
                            v,
                        )
                        .expect("evaluate mixed ruled surface")
                        .get()
                        .into();
                        assert!(point
                            .into_iter()
                            .zip(expected)
                            .all(|(actual, expected)| (actual - expected).abs() <= 1.0e-12));
                    }
                    assert!(!result.report().losses.iter().any(|loss| loss.code
                        == crate::loss::CreoLossCode::RuledArcEndBoundAssumed.kind()));
                }
            }
        }
    }
}

#[test]
fn an_assumed_arc_bound_names_the_record_of_its_table() {
    for (section, header, entity) in [
        ("VisibGeom", &b""[..], "creo:visibgeom:ruled_rail#7:2"),
        ("ND:0:NovisGeom:0", b"", "creo:novisgeom:surface#7"),
        (
            "ND:0:Xsections:0",
            b"Sld_Xsections\0",
            "creo:cross_section_geometry:surface_row#7",
        ),
    ] {
        for inferred in [false, true] {
            let arc = Rail::Arc {
                center: [0.0, 0.0, 6.0],
                radius: 2.0,
                ends: [[2.0, 0.0, 6.0], [-2.0, 0.0, 6.0]],
                bounds: [vec![0x12], vec![if inferred { 0x11 } else { 0x14 }]],
                flip: 1,
            };
            let mut payload = header.to_vec();
            payload.extend_from_slice(b"srf_array\0\xf8\x01");
            payload.extend(surface_row(7, false, &[Rail::lower_line(1), arc]));
            payload.extend_from_slice(b"crv_array\0\xf3\xf8\0");
            let result = crate::test_support::decode_section(section, payload);
            let assumed = crate::loss::CreoLossCode::RuledArcEndBoundAssumed.kind();
            let named = result
                .report()
                .losses
                .iter()
                .filter(|loss| loss.code == assumed)
                .map(|loss| loss.entity.as_deref())
                .collect::<Vec<_>>();
            let expected = inferred.then_some(Some(entity));
            assert_eq!(named, expected.into_iter().collect::<Vec<_>>(), "{section}");
        }
    }
}
