// SPDX-License-Identifier: Apache-2.0
//! NURBS, offset, blend, and compact-carrier surface decode tests.

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::report::loss::LossTaxonomy;

use crate::test_support::container::make_block;
use crate::test_support::container::outer_header;
use crate::test_support::container::sldprt_with_body;
use crate::test_support::ir::strict_options;
use crate::test_support::parasolid::be16;
use crate::test_support::parasolid::be32;
use crate::test_support::parasolid::bef64;
use crate::test_support::parasolid::blend_on_swept_wall_body;
use crate::test_support::parasolid::blend_triangle_body;
use crate::test_support::parasolid::bridge;
use crate::test_support::parasolid::coedge;
use crate::test_support::parasolid::compact_counted_nurbs_surface_carrier;
use crate::test_support::parasolid::compact_f64_array;
use crate::test_support::parasolid::cylinder_carrier;
use crate::test_support::parasolid::edge_use;
use crate::test_support::parasolid::f64_array;
use crate::test_support::parasolid::line_carrier;
use crate::test_support::parasolid::loop_head;
use crate::test_support::parasolid::markerless_nurbs_surface_carrier;
use crate::test_support::parasolid::nurbs_surface_carrier;
use crate::test_support::parasolid::nurbs_surface_carrier_with_v_knot_storage;
use crate::test_support::parasolid::offset_surface_carrier;
use crate::test_support::parasolid::parasolid_with_body;
use crate::test_support::parasolid::triangle_body;
use crate::test_support::parasolid::u16_array;
use crate::test_support::parasolid::untyped_triangle;
use crate::test_support::parasolid::vertex_use;
use crate::test_support::parasolid::world_point;
use crate::SldprtCodec;

const EPS_COORD: f64 = 1.0e-12;

#[test]
fn faces_decode_nurbs_surface() {
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};

    let mut body = triangle_body();
    body.extend(nurbs_surface_carrier(180, 181, 10));
    let bridge = body
        .windows(2)
        .position(|w| w == [0x00, 0x0e])
        .expect("bridge");
    body[bridge + 26..bridge + 28].copy_from_slice(&180u16.to_be_bytes());
    let f = sldprt_with_body(&body);
    let mut cur = Cursor::new(f);

    let result = SldprtCodec
        .decode(&mut cur, &DecodeOptions::default())
        .unwrap();

    let nurbs = result
        .ir()
        .geometry
        .surfaces
        .iter()
        .find_map(|surface| match &surface.geometry {
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)) => Some(nurbs),
            _ => None,
        })
        .expect("NURBS surface");
    assert_eq!((nurbs.u_degree(), nurbs.v_degree()), (1, 1));
    assert_eq!((nurbs.u_count(), nurbs.v_count()), (2, 2));
    assert_eq!(nurbs.poles().len(), 4);
}

#[test]
fn faces_decode_compact_counted_nurbs_surface_arrays() {
    use cadmpeg_ir::geometry::SolvedSurfaceGeometry;

    let mut body = triangle_body();
    body.extend(compact_counted_nurbs_surface_carrier(180, 181, 10));
    let bridge = body
        .windows(2)
        .position(|window| window == [0x00, 0x0e])
        .expect("bridge");
    body[bridge + 26..bridge + 28].copy_from_slice(&180u16.to_be_bytes());

    let result = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body(&body)),
            &DecodeOptions::default(),
        )
        .unwrap();

    let Some(SolvedSurfaceGeometry::Nurbs(surface)) =
        result.ir().geometry.surfaces[0].geometry.solved()
    else {
        panic!("compact counted NURBS surface");
    };
    assert_eq!((surface.u_degree(), surface.v_degree()), (1, 1));
    assert_eq!((surface.u_count(), surface.v_count()), (2, 2));
    assert_eq!(surface.u_knots().as_slice(), [0.0, 0.0, 1.0, 1.0]);
    assert_eq!(surface.v_knots().as_slice(), [0.0, 0.0, 1.0, 1.0]);
    let poles = surface.poles();
    assert_eq!(poles.len(), 4);
    assert_eq!(poles[3].z, 500.0);
    let validation =
        cadmpeg_ir::validate::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "findings: {:?}", validation.findings);
}

#[test]
fn conflicting_compact_counted_surface_array_is_rejected() {
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};

    let mut body = triangle_body();
    body.extend(compact_counted_nurbs_surface_carrier(180, 181, 10));
    body.extend(compact_f64_array(182, &[1.0; 12]));
    let bridge = body
        .windows(2)
        .position(|window| window == [0x00, 0x0e])
        .expect("bridge");
    body[bridge + 26..bridge + 28].copy_from_slice(&180u16.to_be_bytes());

    let result = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body(&body)),
            &DecodeOptions::default(),
        )
        .unwrap();

    assert!(matches!(
        result.ir().geometry.surfaces[0].geometry,
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { .. })
    ));
}

#[test]
fn short_compact_surface_knot_array_is_rejected_without_panicking() {
    let mut bytes = compact_counted_nurbs_surface_carrier(180, 181, 10);
    let multiplicity_attr = 183u16.to_be_bytes();
    let header = bytes
        .windows(4)
        .position(|window| window == [0, 4, multiplicity_attr[0], multiplicity_attr[1]])
        .expect("u multiplicity header");
    bytes[header + 1] = 1;

    assert!(
        !crate::brep::spline::scan_surface_carriers(&bytes, &mut Vec::new()).contains_key(&180)
    );
}

#[test]
fn faces_decode_nested_offset_surface_with_hidden_support() {
    use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};

    let mut body = triangle_body();
    let bridge = body
        .windows(2)
        .position(|window| window == [0x00, 0x0e])
        .expect("bridge");
    body[bridge + 26..bridge + 28].copy_from_slice(&180u16.to_be_bytes());
    body.extend(offset_surface_carrier(180, 181, 0.002));
    body.extend(offset_surface_carrier(181, 100, 0.003));

    let result = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body(&body)),
            &DecodeOptions::default(),
        )
        .unwrap();

    assert_eq!(result.ir().geometry.procedural_surfaces.len(), 2);
    assert_eq!(result.ir().geometry.surfaces.len(), 3);
    assert!(result
        .ir()
        .geometry
        .procedural_surfaces
        .iter()
        .any(|surface| {
            match surface.definition() {
                ProceduralSurfaceDefinition::Offset(matched_payload) => matches!(
                    (matched_payload.distance(),),
                    (distance,) if (distance.get() - 2.0).abs() < f64::EPSILON
                ),
                _ => false,
            }
        }));
    assert!(result.ir().geometry.surfaces.iter().any(|surface| {
        matches!(
            surface.geometry,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(_))
        ) && surface.id.as_str().contains("hidden-support-surf#100")
    }));

    let face_surface = &result.ir().geometry.faces[0].surface;
    let point = cadmpeg_ir::eval::model_surface_point_by_id(
        cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
        &cadmpeg_ir::index::ModelIndex::build(result.ir()),
        face_surface,
        0.0,
        0.0,
    )
    .expect("nested offset evaluation");
    assert!((point.z - 5.0).abs() < EPS_COORD);
    let validation =
        cadmpeg_ir::validate::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "findings: {:?}", validation.findings);
}

/// The fit tolerance, in millimetres, of the cache the decoded blend holds.
fn blend_cache_fit_tolerance(body: &[u8]) -> Option<f64> {
    blend_cache(body).fit_tolerance
}

/// The decoded blend's cache and the losses that report on it.
struct DecodedBlend {
    /// The fit tolerance of the cache.
    fit_tolerance: Option<f64>,
    /// The loss that reports a blend without a cache.
    unsolved: Option<String>,
    /// The loss that reports a kept cache that misses its face.
    approximate: Option<String>,
}

fn blend_cache(body: &[u8]) -> DecodedBlend {
    use cadmpeg_ir::geometry::SurfaceGeometry;

    let result = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body(body)),
            &DecodeOptions::default(),
        )
        .unwrap();
    let cached = result.ir().geometry.surfaces.iter().any(|surface| {
        matches!(
            surface.geometry,
            SurfaceGeometry::Procedural { cache: Some(_), .. }
        )
    });
    let fit_tolerance = result.ir().geometry.procedural_surfaces[0]
        .cache_fit_tolerance()
        .map(cadmpeg_ir::geometry::legacy_cache::FitTolerance::get);
    assert_eq!(cached, fit_tolerance.is_some());
    let (losses, mut approximate): (Vec<_>, Vec<_>) = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == crate::loss::SldprtLossCode::GeometryCarrierApproximated.kind())
        .partition(|loss| loss.message.starts_with("1 fitted blend surface(s)"));
    assert_eq!(losses.len(), usize::from(cached));
    assert!(approximate.len() <= usize::from(cached), "{approximate:?}");
    if let Some(tolerance) = fit_tolerance {
        assert_eq!(losses[0].message, format!(
            "1 fitted blend surface(s) use approximate carriers; largest fit tolerance {tolerance} mm."
        ));
    }
    let unsolved: Vec<_> = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == crate::loss::SldprtLossCode::GeometryBlendCacheUnsolved.kind())
        .map(|loss| loss.message.clone())
        .collect();
    assert_eq!(unsolved.len(), usize::from(!cached), "{unsolved:?}");

    DecodedBlend {
        fit_tolerance,
        unsolved: unsolved.into_iter().next(),
        approximate: approximate.pop().map(|loss| loss.message.clone()),
    }
}

#[test]
fn a_blend_on_a_swept_support_solves_its_cache_through_the_face_on_the_sweep() {
    let blend = blend_cache(&blend_on_swept_wall_body(true, 0.0));
    let fit_tolerance = blend
        .fit_tolerance
        .expect("the wall's face states the sweep");
    assert!(fit_tolerance < 1.0e-5);
    assert_eq!(blend.approximate, None);
}

#[test]
fn a_blend_on_a_sweep_that_no_face_carries_has_no_cache() {
    assert_eq!(
        blend_cache_fit_tolerance(&blend_on_swept_wall_body(false, 0.0)),
        None
    );
}

#[test]
fn a_blend_cache_within_the_vertex_floor_is_kept_with_its_miss() {
    let blend = blend_cache(&blend_on_swept_wall_body(true, 5.0e-7));
    let fit_tolerance = blend
        .fit_tolerance
        .expect("a 0.5 um miss is the same branch");
    assert!(fit_tolerance >= 4.0e-4, "{fit_tolerance}");
    assert!(fit_tolerance <= 6.0e-4, "{fit_tolerance}");
    assert_eq!(blend.approximate, None, "a 0.5 um miss is within 1e-3 mm");
}

#[test]
fn a_blend_cache_covers_a_vertex_inside_a_quarter_of_the_radius() {
    // A 1 mm miss on a 100 mm ball is the same branch; the face's edges
    // state no tolerance, so the kept cache is reported as approximate.
    let blend = blend_cache(&blend_on_swept_wall_body(true, 0.001));
    let fit_tolerance = blend
        .fit_tolerance
        .expect("a 1 mm miss on a 100 mm ball is the same branch");
    assert!(fit_tolerance >= 0.9, "{fit_tolerance}");
    assert!(fit_tolerance <= 1.1, "{fit_tolerance}");
    let message = blend
        .approximate
        .expect("the approximate cache is reported");
    assert!(message.contains("misses a face vertex by"), "{message}");
    assert!(message.contains("the face keeps the cache"), "{message}");
}

#[test]
fn a_blend_cache_past_a_quarter_of_the_radius_from_a_vertex_is_refused() {
    let blend = blend_cache(&blend_on_swept_wall_body(true, 0.03));
    assert_eq!(blend.fit_tolerance, None);
    let message = blend
        .unsolved
        .expect("the blend without a cache is reported");
    assert!(message.contains("a quarter of the radius"), "{message}");
}

#[test]
fn blend_emits_typed_and_opaque_hidden_support_surfaces() {
    use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};

    let result = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body(&blend_triangle_body())),
            &DecodeOptions::default(),
        )
        .unwrap();

    assert_eq!(result.ir().geometry.procedural_surfaces.len(), 1);
    assert_eq!(result.ir().geometry.surfaces.len(), 3);
    let ProceduralSurfaceDefinition::Blend(definition_payload) =
        result.ir().geometry.procedural_surfaces[0].definition()
    else {
        panic!("rolling-ball construction");
    };
    let supports = definition_payload.supports();

    let support_surfaces: Vec<_> = supports
        .iter()
        .flatten()
        .map(|support| {
            result
                .ir()
                .geometry
                .surfaces
                .iter()
                .find(|surface| surface.id == support.surface)
                .expect("find the blend support surface")
        })
        .collect();
    assert!(matches!(
        support_surfaces[0].geometry,
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(_))
    ));
    assert!(matches!(
        support_surfaces[1].geometry,
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { .. })
    ));
    for surface in support_surfaces {
        assert!(surface.id.as_str().contains("hidden-support-surf#"));
    }
    assert!(result.report().losses.iter().any(|loss| {
        loss.message
            .contains("1 untyped surface carrier(s) are retained as opaque hidden supports")
    }));
    let validation =
        cadmpeg_ir::validate::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "findings: {:?}", validation.findings);
}

#[test]
fn merged_sites_retain_procedural_surface_constructions() {
    let mut source = outer_header();
    for (type_id, section) in [
        (0x20, "Contents/Config-0-Partition"),
        (0x21, "Contents/Config-1-Partition"),
    ] {
        source.extend(make_block(
            type_id,
            section,
            &parasolid_with_body(
                "partition body",
                "SCH_SW_33103_11000",
                &blend_triangle_body(),
            ),
        ));
    }

    let result = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();

    assert_eq!(result.ir().geometry.procedural_surfaces.len(), 2);
    assert!(result
        .ir()
        .geometry
        .procedural_surfaces
        .iter()
        .all(|construction| {
            result.ir().geometry.surfaces.iter().any(|surface| {
                matches!(
                    &surface.geometry,
                    cadmpeg_ir::geometry::SurfaceGeometry::Procedural {
                        construction: candidate,
                        ..
                    } if candidate == &construction.id
                )
            })
        }));
    assert!(result.report().losses.iter().any(|loss| {
        loss.message
            .contains("2 untyped surface carrier(s) are retained as opaque hidden supports")
    }));
    let validation =
        cadmpeg_ir::validate::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "findings: {:?}", validation.findings);
}

#[test]
fn cyclic_offset_surface_graph_remains_unknown() {
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};

    let mut body = triangle_body();
    let bridge = body
        .windows(2)
        .position(|window| window == [0x00, 0x0e])
        .expect("bridge");
    body[bridge + 26..bridge + 28].copy_from_slice(&180u16.to_be_bytes());
    body.extend(offset_surface_carrier(180, 181, 0.002));
    body.extend(offset_surface_carrier(181, 180, 0.003));

    let result = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body(&body)),
            &DecodeOptions::default(),
        )
        .unwrap();

    assert!(result.ir().geometry.procedural_surfaces.is_empty());
    assert!(matches!(
        result.ir().geometry.surfaces[0].geometry,
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { .. })
    ));
}

#[test]
fn surface_rejects_nonzero_terminal_multiplicity() {
    let bytes =
        nurbs_surface_carrier_with_v_knot_storage(180, 181, 10, &[2, 2, 1], &[0.0, 1.0, 2.0]);
    assert!(
        !crate::brep::spline::scan_surface_carriers(&bytes, &mut Vec::new()).contains_key(&180)
    );
}

#[test]
fn surface_descriptor_uses_terminal_array_references() {
    use cadmpeg_ir::geometry::SolvedSurfaceGeometry;

    let mut bytes = nurbs_surface_carrier(180, 181, 10);
    let descriptor = bytes
        .windows(2)
        .position(|window| window == [0x00, 0x7e])
        .expect("surface descriptor");

    // Replace only the five terminal references. The complete fixed fields
    // remain valid, so a parser that uses any earlier descriptor window must
    // fail to recover this carrier.
    for (index, reference) in [190u16, 191, 192, 193, 194].into_iter().enumerate() {
        let at = descriptor + 34 + index * 2;
        bytes[at..at + 2].copy_from_slice(&reference.to_be_bytes());
    }
    bytes.extend(f64_array(
        0x2d,
        190,
        &[
            10.0, 0.0, 0.0, 10.0, 1.0, 0.0, 11.0, 0.0, 0.0, 11.0, 1.0, 0.0,
        ],
    ));
    bytes.extend(u16_array(191, &[2, 2]));
    bytes.extend(u16_array(192, &[2, 2]));
    bytes.extend(f64_array(0x80, 193, &[0.0, 1.0]));
    bytes.extend(f64_array(0x80, 194, &[0.0, 1.0]));

    let carrier = crate::brep::spline::scan_surface_carriers(&bytes, &mut Vec::new())
        .remove(&180)
        .expect("surface carrier");
    let Some(SolvedSurfaceGeometry::Nurbs(surface)) = carrier.geometry.solved() else {
        panic!("expected NURBS surface");
    };
    let poles = surface.poles();
    assert_eq!(poles[0].x, 10_000.0);
    assert_eq!(poles[3].y, 1_000.0);
}

#[test]
fn faces_decode_markerless_nurbs_surface_arrays() {
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};

    let mut body = triangle_body();
    body.extend(markerless_nurbs_surface_carrier(180, 181, 10));
    let bridge = body
        .windows(2)
        .position(|window| window == [0x00, 0x0e])
        .expect("bridge");
    body[bridge + 26..bridge + 28].copy_from_slice(&180u16.to_be_bytes());

    let result = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body(&body)),
            &DecodeOptions::default(),
        )
        .unwrap();

    let nurbs = result
        .ir()
        .geometry
        .surfaces
        .iter()
        .find_map(|surface| match &surface.geometry {
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)) => Some(nurbs),
            _ => None,
        })
        .expect("NURBS surface");
    assert_eq!((nurbs.u_count(), nurbs.v_count()), (2, 2));
}

#[test]
fn face_on_untyped_surface_keeps_topology() {
    use cadmpeg_ir::geometry::SolvedSurfaceGeometry;

    let f = sldprt_with_body(&untyped_triangle(0.0));
    let mut cur = Cursor::new(f);
    let result = SldprtCodec
        .decode(&mut cur, &DecodeOptions::default())
        .unwrap();

    assert_eq!(result.ir().geometry.faces.len(), 1);
    let Some(SolvedSurfaceGeometry::Unknown {
        record: Some(record),
    }) = result.ir().geometry.surfaces[0].geometry.solved()
    else {
        panic!("opaque surface has no replay record");
    };
    let unknowns = result.ir().native_unknowns("sldprt").unwrap();
    let retained = unknowns
        .iter()
        .find(|unknown| unknown.id == *record)
        .expect("opaque surface record");
    assert!(retained
        .links
        .iter()
        .any(|link| link.as_str() == result.ir().geometry.surfaces[0].id.as_str()));
    assert!(result
        .report()
        .losses
        .iter()
        .any(|l| l.code.taxonomy() == LossTaxonomy::GeometryNotTransferred));
    let report =
        cadmpeg_ir::validate::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(report.is_ok(), "findings: {:?}", report.findings);
}

#[test]
fn a_pinned_decode_admits_topology_resting_on_an_untyped_surface() {
    use cadmpeg_ir::report::loss::LossTaxonomy;

    let mut body = Vec::new();
    body.extend(bridge(10, 20, 999));
    body.extend(loop_head(20, 30, 10));
    body.extend(coedge(30, 20, 31, 50, 0, 40, false));
    body.extend(coedge(31, 20, 32, 51, 0, 41, false));
    body.extend(coedge(32, 20, 30, 52, 0, 42, false));
    body.extend(edge_use(40, 0));
    body.extend(edge_use(41, 0));
    body.extend(edge_use(42, 0));
    body.extend(vertex_use(50, 60));
    body.extend(vertex_use(51, 61));
    body.extend(vertex_use(52, 62));
    body.extend(world_point(60, [0.0, 0.0, 0.0]));
    body.extend(world_point(61, [1.0, 0.0, 0.0]));
    body.extend(world_point(62, [0.0, 1.0, 0.0]));
    crate::test_support::parasolid::complete_fixture_vertex_owners(&mut body);
    let fixture = sldprt_with_body(&body);

    let salvaged = SldprtCodec
        .decode(&mut Cursor::new(fixture.clone()), &DecodeOptions::default())
        .expect("salvage keeps the topology decode");
    assert_eq!(salvaged.ir().geometry.faces.len(), 1);
    let census = salvaged
        .report()
        .losses
        .iter()
        .find(|l| l.code.taxonomy() == LossTaxonomy::GeometryNotTransferred)
        .expect("untyped support surface raises a census note");
    assert!(!strict_options().strictness.refuses(census, false));

    let pinned = SldprtCodec
        .decode(&mut Cursor::new(fixture), &strict_options())
        .expect("the untyped-surface census pins no strict floor");
    assert_eq!(pinned.ir().geometry.faces.len(), 1);
}

#[test]
fn compact_carrier_shapes_decode() {
    use crate::brep::{parse_carrier, Carrier, CurveCarrier, SurfaceCarrier};
    use cadmpeg_ir::geometry::{
        CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
    };

    // Cylinder (tag 00 33, 10 f64): origin, axis, radius, refdir.
    let mut cyl = vec![0x00, 0x33];
    be16(&mut cyl, 5);
    be32(&mut cyl, 0);
    for _ in 0..5 {
        be16(&mut cyl, 0);
    }
    cyl.push(0x2b);
    for v in [0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.05, 1.0, 0.0, 0.0] {
        bef64(&mut cyl, v);
    }
    match parse_carrier(&cyl, 0).unwrap() {
        Carrier::Surface(SurfaceCarrier {
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder_surface)),
            ..
        }) => {
            let axis = cylinder_surface.frame().axis().as_raw();
            let radius = cylinder_surface.radius().get();
            assert_eq!(radius, 50.0); // 0.05 m ×1000
            assert_eq!(axis.z, 1.0);
        }
        other => panic!("expected cylinder, got {other:?}"),
    }

    // Circle (tag 00 1f, 10 f64): radius is the tenth value.
    let mut circ = vec![0x00, 0x1f];
    be16(&mut circ, 6);
    be32(&mut circ, 0);
    for _ in 0..5 {
        be16(&mut circ, 0);
    }
    circ.push(0x2d);
    for v in [0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 0.003] {
        bef64(&mut circ, v);
    }
    match parse_carrier(&circ, 0).unwrap() {
        Carrier::Curve(CurveCarrier {
            marker_reversed: Some(true),
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle_curve)),
            ..
        }) => {
            let radius = circle_curve.radius().get();
            assert_eq!(radius, 3.0);
        }
        other => panic!("expected circle, got {other:?}"),
    }

    // A bad marker (not 2b/2d) rejects the candidate.
    let mut bad = cyl.clone();
    bad[2 + 2 + 4 + 10] = 0x00;
    assert!(parse_carrier(&bad, 0).is_none());
}

#[test]
fn compact_carriers_reject_zero_direction_frames() {
    use crate::brep::parse_carrier;

    let line = line_carrier(5, [0.0, 0.0, 0.0], [0.0, 0.0, 0.0]);
    assert!(parse_carrier(&line, 0).is_none());

    let cylinder = cylinder_carrier(6, [0.0, 0.0, 0.0], [0.0, 0.0, 0.0], 1.0);
    assert!(parse_carrier(&cylinder, 0).is_none());
}

fn surface_reading_conflict_messages(body: &[u8]) -> Vec<String> {
    let result = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body(body)),
            &DecodeOptions::default(),
        )
        .unwrap();
    result
        .report()
        .losses
        .iter()
        .filter(|loss| {
            loss.code == crate::loss::SldprtLossCode::GeometrySurfaceCarrierAmbiguous.kind()
                && loss
                    .message
                    .contains("two different analytic or B-surface readings")
        })
        .map(|loss| loss.message.clone())
        .collect()
}

#[test]
fn two_different_plane_records_of_one_face_support_are_withheld_and_named() {
    let mut body = triangle_body();
    body.extend(crate::test_support::parasolid::plane_carrier(
        100,
        [0.0, 0.0, 0.5],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
    ));
    let messages = surface_reading_conflict_messages(&body);
    assert_eq!(messages.len(), 1);
    assert!(messages[0].starts_with("1 node index(es)"));
    assert!(messages[0].contains("attr 100"));
}

#[test]
fn a_repeated_identical_plane_record_is_one_surface_reading() {
    let mut body = triangle_body();
    body.extend(crate::test_support::parasolid::plane_carrier(
        100,
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
    ));
    assert!(surface_reading_conflict_messages(&body).is_empty());
}
