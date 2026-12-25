// SPDX-License-Identifier: Apache-2.0

use crate::test_support::edit;
use cadmpeg_core::serde_erase::json;

use crate::examples::unit_cube;
use crate::geometry::SurfaceGeometry;
use crate::ids::UnknownId;
use crate::test_support::make_first_face_surface_unknown;
use crate::unknown::NativeUnknownRecord;

#[test]
fn numerical_audit_large_finite_axis_keeps_an_orthogonal_reference() {
    let axis = crate::math::Vector3::new(f64::MAX, f64::MAX, 0.0);
    let reference = crate::geometry::derive_reference_direction(axis);
    assert_eq!(reference, crate::math::Vector3::new(0.0, 0.0, 1.0));
    assert_eq!(axis.dot(reference), 0.0);
}

#[test]
fn unknown_surface_json_round_trips() {
    let mut ir = unit_cube().expect("valid unit cube fixture");
    let rec = UnknownId::mint("synthetic:cube:unknown#0").expect("valid identity");
    ir.set_native_unknowns(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        "synthetic",
        &[NativeUnknownRecord {
            id: rec.clone(),
            links: Vec::new(),
        }],
    )
    .unwrap();
    make_first_face_surface_unknown(&mut ir, Some(rec));

    let json = ir.to_canonical_json().unwrap();
    let parsed = crate::CadIr::from_json(&json).unwrap();
    assert_eq!(parsed, ir, "round-trip must preserve the unknown surface");
}

#[test]
fn an_absent_blend_tangent_is_spelled_null_and_no_magic_value() {
    use crate::geometry::variable_blends::VariableBlendInterpolationPoint;
    use crate::math::{Point3, Vector3};

    let point = VariableBlendInterpolationPoint {
        parameter: 0.25,
        radius: 2.0,
        tangents: [None, Some(1.0e37)],
        location: Point3::new(0.0, 0.0, 0.0),
        normal: Vector3::new(0.0, 0.0, 1.0),
    };
    let wire = json::to_value(&point).unwrap();
    assert_eq!(wire["tangents"], cadmpeg_core::json!([null, 1.0e37]));
    assert_eq!(
        json::from_value::<VariableBlendInterpolationPoint>(wire).unwrap(),
        point
    );
}

#[test]
fn loft_subdata_type_211_preserves_headers_independent_of_payload_size() {
    let table = crate::geometry::lofts::LoftSubdata::type_211([4, 0], [2.0, 3.0]);
    assert_eq!(table.row_count(), 4);
    assert_eq!(table.column_count(), 0);
    assert_eq!(
        json::from_value::<crate::geometry::lofts::LoftSubdata>(json::to_value(&table).unwrap())
            .unwrap(),
        table
    );
}

#[test]
fn law_edge_keeps_its_flat_curve_and_endpoints_wire_shape() {
    let expression = crate::geometry::laws::LawExpression::Edge {
        curve: crate::geometry::lofts::LoftPathCurve {
            id: crate::ids::CurveId::mint("test:model:curve#law").expect("valid identity"),
            endpoints: Some([None, Some(2.0)]),
        },
        parameters: [-1.0, 3.0],
    };
    let wire = json::to_value(&expression).unwrap();
    assert_eq!(wire["kind"], "edge");
    assert_eq!(wire["curve"], "test:model:curve#law");
    assert_eq!(wire["endpoints"], cadmpeg_core::json!([null, 2.0]));
    assert_eq!(
        json::from_value::<crate::geometry::laws::LawExpression>(wire).unwrap(),
        expression
    );
}

fn ranged_spring_definition() -> crate::geometry::procedural_curves::ProceduralCurveDefinition {
    crate::geometry::procedural_curves::ProceduralCurveDefinition::Spring(
        crate::geometry::curve_payloads::SpringCurvePayload::try_new(
            crate::geometry::surface_curves::SpringLayout::ContextFirst {
                supports: [
                    crate::geometry::surface_curves::SpringSupport::Ranges([
                        [0.0, 1.0],
                        [2.0, 3.0],
                    ]),
                    crate::geometry::surface_curves::SpringSupport::Ranges([
                        [4.0, 5.0],
                        [6.0, 7.0],
                    ]),
                ],
                first_pcurve: Box::new(crate::geometry::surface_curves::SpringPcurve::Range([
                    8.0, 9.0,
                ])),
                second_pcurve: None,
                parameter_range: [-1.0, 2.0],
                discontinuities: [Vec::new(), Vec::new(), Vec::new()],
                discontinuity_flag: true,
                cache: None,
            },
            4,
        )
        .unwrap(),
    )
}

#[test]
fn the_spring_layout_is_one_nested_tagged_object() {
    let definition = ranged_spring_definition();
    let wire = json::to_value(&definition).unwrap();
    assert_eq!(wire["kind"], "spring");
    assert!(wire.get("context").is_none());
    assert!(wire.get("surface_parameter_ranges").is_none());
    assert_eq!(wire["layout"]["kind"], "context_first");
    assert_eq!(
        wire["layout"]["supports"][0],
        cadmpeg_core::json!({"kind": "ranges", "value": [[0.0, 1.0], [2.0, 3.0]]})
    );
    assert_eq!(
        wire["layout"]["first_pcurve"],
        cadmpeg_core::json!({"kind": "range", "value": [8.0, 9.0]})
    );
    assert!(wire["layout"].get("form").is_none());
    assert_eq!(
        json::from_value::<crate::geometry::procedural_curves::ProceduralCurveDefinition>(wire)
            .unwrap(),
        definition
    );
}

#[test]
fn projection_role_keeps_the_native_string_wire_shape() {
    let tail = crate::geometry::surface_curves::ProjectionTail::Ranged {
        flag: true,
        parameter_range: [-1.0, 2.0],
        role: crate::geometry::surface_curves::ProjectionRole::Surf2,
    };
    let wire = json::to_value(&tail).unwrap();
    assert_eq!(wire["role"], "surf2");
    assert_eq!(
        json::from_value::<crate::geometry::surface_curves::ProjectionTail>(wire).unwrap(),
        tail
    );
    let error =
        json::from_value::<crate::geometry::surface_curves::ProjectionTail>(cadmpeg_core::json!({
            "kind": "ranged",
            "flag": true,
            "parameter_range": [-1.0, 2.0],
            "role": "other"
        }))
        .unwrap_err();
    assert!(error.to_string().contains("projection role field"));
}

#[test]
fn procedural_carrier_serialization_preserves_checked_solved_cache() {
    use crate::geometry::{CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry};
    let curve = CurveGeometry::Procedural {
        construction: "test:model:procedural_curve#0"
            .try_into()
            .expect("valid identity"),
        cache: Some(SolvedCurveGeometry::Degenerate(
            crate::geometry::analytic::DegenerateCurve::try_new(crate::math::Point3::new(
                1.0, 2.0, 3.0,
            ))
            .unwrap(),
        )),
    };
    let surface = SurfaceGeometry::Procedural {
        construction: "test:model:procedural_surface#0"
            .try_into()
            .expect("valid identity"),
        cache: Some(SolvedSurfaceGeometry::Unknown { record: None }),
    };
    let curve_wire = json::to_value(&curve).unwrap();
    let surface_wire = json::to_value(&surface).unwrap();
    assert_eq!(
        json::from_value::<CurveGeometry>(curve_wire.clone()).unwrap(),
        curve
    );
    assert_eq!(
        json::from_value::<SurfaceGeometry>(surface_wire.clone()).unwrap(),
        surface
    );
    assert!(json::from_value::<SolvedCurveGeometry>(curve_wire).is_err());
    assert!(json::from_value::<SolvedSurfaceGeometry>(surface_wire).is_err());
}

#[test]
fn a_solved_cache_refuses_a_procedural_carrier_as_an_unknown_variant() {
    use crate::geometry::{CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry};

    let mut curve = cadmpeg_core::json!({
        "kind": "procedural",
        "construction": "test:model:procedural_curve#0"
    });
    let mut surface = cadmpeg_core::json!({
        "kind": "procedural",
        "construction": "test:model:procedural_surface#0"
    });
    for _ in 0..3 {
        let error = json::from_value::<SolvedCurveGeometry>(curve.clone())
            .unwrap_err()
            .to_string();
        assert!(error.contains("unknown variant `procedural`"), "{error}");
        let error = json::from_value::<SolvedSurfaceGeometry>(surface.clone())
            .unwrap_err()
            .to_string();
        assert!(error.contains("unknown variant `procedural`"), "{error}");

        curve = cadmpeg_core::json!({
            "kind": "transformed",
            "basis": curve,
            "transform": json::to_value(crate::transform::Transform::default()).unwrap()
        });
        surface = cadmpeg_core::json!({
            "kind": "transformed",
            "basis": surface,
            "transform": json::to_value(crate::transform::Transform::default()).unwrap()
        });
    }

    let solved = CurveGeometry::Solved(SolvedCurveGeometry::Transformed(
        crate::geometry::PlacedCurve::try_new(
            Box::new(SolvedCurveGeometry::Unknown { record: None }),
            crate::transform::Transform::default(),
        )
        .expect("placed curve"),
    ));
    assert_eq!(
        json::from_value::<CurveGeometry>(json::to_value(&solved).unwrap()).unwrap(),
        solved
    );
    let solved = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Transformed(
        crate::geometry::PlacedSurface::try_new(
            Box::new(SolvedSurfaceGeometry::Unknown { record: None }),
            crate::transform::Transform::default(),
        )
        .expect("placed surface"),
    ));
    assert_eq!(
        json::from_value::<SurfaceGeometry>(json::to_value(&solved).unwrap()).unwrap(),
        solved
    );
}

fn unsupported_context() -> crate::geometry::intersection_curves::IntcurveSupportContext {
    use crate::geometry::intersection_curves::{IntcurveSupportContext, IntcurveSupportSide};
    IntcurveSupportContext::try_new(
        [
            IntcurveSupportSide {
                surface: None,
                pcurve: None,
            },
            IntcurveSupportSide {
                surface: None,
                pcurve: None,
            },
        ],
        [0.0, 1.0],
        [Vec::new(), Vec::new(), Vec::new()],
    )
    .expect("finite ordered support context")
}

mod compound_components;
mod compound_loft;
mod fit_tolerance;

mod tspline_subtransform;

mod vertex_blend_twists;

mod variable_blend_cache;

mod revision_compound_loft;

mod revision_compound_loft_tail;

mod revision_g2_blend;

mod loft_path;

mod loft_subdata;

mod surface_curve_family;

mod rolling_ball_jet;

mod rolling_ball_side;

mod variable_blend_value;

#[test]
fn support_context_admission_preserves_mapping_and_numeric_invariants() {
    use super::intersection_curves::{IntcurveSupportContext, IntcurveSupportSide};
    use super::procedural_curves::{DirectedParameterRange, SupportPcurve};
    use crate::geometry::pcurve::{LinePcurve, PcurveGeometry};
    let sides = [
        IntcurveSupportSide {
            surface: None,
            pcurve: Some(SupportPcurve::new(
                PcurveGeometry::Line(
                    LinePcurve::try_new(
                        crate::math::Point2::new(0.0, 0.0),
                        crate::math::Point2::new(1.0, 0.0),
                    )
                    .unwrap(),
                ),
                Some(DirectedParameterRange::new([5.0, 2.0]).unwrap()),
            )),
        },
        IntcurveSupportSide {
            surface: None,
            pcurve: None,
        },
    ];
    let empty = || std::array::from_fn(|_| Vec::new());
    let mut context = IntcurveSupportContext::try_new(sides.clone(), [0.0, 1.0], empty()).unwrap();
    let original = context.clone();
    assert!(IntcurveSupportContext::try_new(sides.clone(), [1.0, 1.0], empty()).is_err());
    assert!(IntcurveSupportContext::try_new(sides.clone(), [1.0, 0.0], empty()).is_err());
    assert!(IntcurveSupportContext::try_new(sides.clone(), [0.0, f64::INFINITY], empty()).is_err());
    assert!(
        IntcurveSupportContext::try_new(sides, [0.0, 1.0], [vec![f64::NAN], vec![], vec![]])
            .is_err()
    );
    assert!(edit::replace(&mut context, |previous| {
        let sides = previous.sides().clone();
        let mut range = previous.parameter_range().endpoints();
        let discontinuities = crate::scalar::FiniteReal::raw_lanes(
            previous.discontinuities().expect("stated discontinuities"),
        );
        {
            let range: &mut [f64; 2] = &mut range;
            *range = [1.0, 1.0];
        };
        crate::geometry::intersection_curves::IntcurveSupportContext::try_new(
            sides,
            range,
            discontinuities,
        )
    })
    .is_err());
    assert_eq!(context, original);
    assert!(edit::replace(&mut context, |previous| {
        let sides = previous.sides().clone();
        let range = previous.parameter_range().endpoints();
        let mut discontinuities = crate::scalar::FiniteReal::raw_lanes(
            previous.discontinuities().expect("stated discontinuities"),
        );
        {
            let discontinuities: &mut [Vec<f64>; 3] = &mut discontinuities;

            discontinuities[1].push(f64::INFINITY);
        };
        crate::geometry::intersection_curves::IntcurveSupportContext::try_new(
            sides,
            range,
            discontinuities,
        )
    })
    .is_err());
    assert_eq!(context, original);
    let mut wire = json::to_value(&context).unwrap();
    assert_eq!(
        json::from_value::<IntcurveSupportContext>(wire.clone()).unwrap(),
        context
    );
    wire["parameter_range"] = cadmpeg_core::json!([1.0, 1.0]);
    assert!(json::from_value::<IntcurveSupportContext>(wire).is_err());
    edit::replace(&mut context, |previous| {
        let mut sides = previous.sides().clone();
        let mut range = previous.parameter_range().endpoints();
        let discontinuities = crate::scalar::FiniteReal::raw_lanes(
            previous.discontinuities().expect("stated discontinuities"),
        );
        {
            let sides: &mut [crate::geometry::intersection_curves::IntcurveSupportSide; 2] =
                &mut sides;
            let range: &mut [f64; 2] = &mut range;

            sides[0].pcurve.as_mut().unwrap().parameter_range = None;
            *range = [1.0, 1.0];
        };
        crate::geometry::intersection_curves::IntcurveSupportContext::try_new(
            sides,
            range,
            discontinuities,
        )
    })
    .unwrap();
    let unchanged = context.clone();
    assert!(edit::replace(&mut context, |previous| {
        let mut sides = previous.sides().clone();
        let range = previous.parameter_range().endpoints();
        let discontinuities = crate::scalar::FiniteReal::raw_lanes(
            previous.discontinuities().expect("stated discontinuities"),
        );
        {
            let sides: &mut [crate::geometry::intersection_curves::IntcurveSupportSide; 2] =
                &mut sides;

            sides[0].pcurve.as_mut().unwrap().parameter_range =
                Some(DirectedParameterRange::new([5.0, 2.0]).unwrap());
        };
        crate::geometry::intersection_curves::IntcurveSupportContext::try_new(
            sides,
            range,
            discontinuities,
        )
    })
    .is_err());
    assert_eq!(context, unchanged);
}

#[test]
fn composite_curve_requires_a_segment_on_construction_and_serde() {
    use super::{
        CompositeCurveSegment, CompositeCurveSegments, CompositeCurveTransition, CurveGeometry,
        SolvedCurveGeometry,
    };
    assert!(CompositeCurveSegments::try_from(Vec::new()).is_err());
    let segment = CompositeCurveSegment {
        curve: crate::ids::CurveId::mint("synthetic:test:curve#child").unwrap(),
        same_sense: true,
        transition: CompositeCurveTransition::Continuous,
    };
    let mut segments = CompositeCurveSegments::try_from(vec![segment]).unwrap();
    segments[0].same_sense = false;
    let curve = CurveGeometry::Solved(SolvedCurveGeometry::Composite {
        segments,
        self_intersect: None,
    });
    let wire = cadmpeg_core::json!({"kind": "solved", "value": {
        "kind": "composite",
        "segments": [{"curve": "synthetic:test:curve#child", "same_sense": false, "transition": "continuous"}],
    }});
    assert_eq!(json::to_value(&curve).unwrap(), wire);
    assert_eq!(
        json::from_value::<CurveGeometry>(wire.clone()).unwrap(),
        curve
    );
    let mut empty = wire;
    empty["value"]["segments"] = cadmpeg_core::json!([]);
    assert!(json::from_value::<CurveGeometry>(empty).is_err());
}

mod offset_coordinate;

mod tolerant_intersection;

mod loft_scale_prefix;

mod helix_payloads;

mod procedural_surface_payloads;

mod procedural_curve_payloads;

mod record_bounds;
mod revolution_payloads;

#[test]
fn a_law_surface_full_tail_states_its_solved_cache_contract() {
    let tail = crate::geometry::laws::LawSurfaceTail::Full {
        cache: crate::geometry::legacy_cache::LegacyCache::try_new(0.25).expect("fit tolerance"),
    };
    let wire = json::to_value(tail.clone()).unwrap();
    assert_eq!(
        wire,
        cadmpeg_core::json!({"kind": "full", "cache": {"fit_tolerance": 0.25}})
    );
    assert_eq!(
        json::from_value::<crate::geometry::laws::LawSurfaceTail>(wire).unwrap(),
        tail
    );
}

mod nesting_bound;
mod support_mapping;

mod carrier_interval;
mod closed_traversal_range;
