// SPDX-License-Identifier: Apache-2.0
//! Angular sense and stored end faces of CC0 recipe revolutions.

use cadmpeg_core::serde_erase::json;
use std::io::Cursor;
use std::path::Path;

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::parameter::ParameterValue;
use cadmpeg_ir::{Codec, DecodeOptions};
use cadmpeg_measure::{MeasureInput, MeasureOptions, Measurer, Selection};

use crate::FcstdCodec;

const EPS_RECIPE_ANGLE: f64 = 1.0e-12;
const EPS_RECIPE_END_FACE_MM: f64 = 1.0e-8;
const EPS_RECIPE_END_FACE_AREA_MM2: f64 = 1.0e-7;

#[test]
fn revolve_recipe_sides_agree_with_stored_solid_end_faces() {
    for (file, first, second, symmetric) in [
        ("0.21.2-F06b", 270.0_f64, 0.0_f64, false),
        ("1.0.2-F06b", 270.0, 0.0, false),
        ("1.1.4-F06b", 270.0, 0.0, false),
        ("1.1.4-F15b", 90.0, 45.0, false),
        ("1.1.4-F15c", 180.0, 0.0, true),
    ] {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../corpus/freecad_fcstd/fixtures/recipes")
            .join(format!("{file}.FCStd"));
        let bytes = std::fs::read(path).expect("CC0 recipe");
        let decoded = FcstdCodec
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
            .expect("recipe decode");
        let ir = decoded.ir();
        let operation = ir
            .design
            .features
            .iter()
            .find_map(|feature| match &feature.definition.operation {
                FeatureOperation::Revolve(revolve) => Some(revolve),
                _ => None,
            })
            .expect("recipe revolution");
        let axis = operation.axis.as_ref().expect("axis");
        let resolved = axis.resolved.as_ref().expect("resolved axis");
        assert_eq!(
            resolved.origin.get(),
            cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0)
        );
        assert!((resolved.direction.as_raw().z - 1.0).abs() < EPS_RECIPE_ANGLE);
        assert!(!axis.inputs.is_empty());
        let angle = |dimension: &Dimension<cadmpeg_ir::scalar::Angle>| match dimension {
            Dimension::Literal(value) => value.get(),
            Dimension::Parameter(id) | Dimension::Negated(id) => {
                let parameter = ir.design.parameters.iter().find(|p| &p.id == id).unwrap();
                let Some(ParameterValue::Number(value)) = &parameter.value else {
                    panic!("angle parameter")
                };
                if matches!(dimension, Dimension::Negated(_)) {
                    -value.get()
                } else {
                    value.get()
                }
            }
        };
        let amount = |limit: &Limit<cadmpeg_ir::scalar::Angle>| {
            let Limit::Amount(value) = limit else {
                panic!("angle limit")
            };
            angle(value)
        };
        match operation.span.as_ref().expect("extent") {
            Span::Between { start, end } => {
                assert!(!symmetric);
                assert!((amount(end) - first.to_radians()).abs() < EPS_RECIPE_ANGLE);
                if second > 0.0 {
                    assert!((amount(start) - second.to_radians()).abs() < EPS_RECIPE_ANGLE);
                }
            }
            Span::Symmetric {
                amount: Some(value),
                ..
            } => {
                assert!(symmetric);
                assert!((angle(value) - first.to_radians()).abs() < EPS_RECIPE_ANGLE);
            }
            other @ Span::Symmetric { .. } => panic!("unexpected extent {other:?}"),
        }
        // The revolution is its Body's `Tip`: the Body's current state holds
        // the state after it (§5.4).
        let state = crate::test_support::state_of(ir, "Revolution", false)
            .expect("state after the revolution");
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let measured = Measurer::new(
            MeasureInput {
                ir: &state,
                fidelity: None,
                geometry_transferred: true,
            },
            MeasureOptions::default(),
        )
        .measure(
            &ctx,
            &Selection {
                all_faces: true,
                ..Selection::default()
            },
        )
        .expect("stored shape measurement");
        let report = json::to_value(measured).expect("measurement JSON");
        let (start, end) = if symmetric {
            (-first / 2.0, first / 2.0)
        } else {
            (-second, first)
        };
        for degrees in [start, end] {
            let radians = degrees.to_radians();
            let inner = [20.0 * radians.cos(), 20.0 * radians.sin(), 0.0];
            let outer = [30.0 * radians.cos(), 30.0 * radians.sin(), 40.0];
            let low = [inner[0].min(outer[0]), inner[1].min(outer[1]), 0.0];
            let high = [inner[0].max(outer[0]), inner[1].max(outer[1]), 40.0];
            assert!(
                report["faces"]
                    .as_array()
                    .expect("faces")
                    .iter()
                    .any(|face| {
                        if face["face"].as_str().is_none() {
                            return false;
                        }
                        if face["carrier"]["kind"] != "plane"
                            || !face["measures"]["area"]["value"]
                                .as_f64()
                                .is_some_and(|area| {
                                    (area - 400.0).abs() < EPS_RECIPE_END_FACE_AREA_MM2
                                })
                        {
                            return false;
                        }
                        let bbox = &face["measures"]["bbox"];
                        [("min", low), ("max", high)]
                            .into_iter()
                            .all(|(bound, expected)| {
                                ["x", "y", "z"]
                                    .into_iter()
                                    .zip(expected)
                                    .all(|(key, value)| {
                                        bbox[bound][key].as_f64().is_some_and(|actual| {
                                            (actual - value).abs() < EPS_RECIPE_END_FACE_MM
                                        })
                                    })
                            })
                    }),
                "{file}: no stored radial end face at {degrees} degrees"
            );
        }
    }
}
