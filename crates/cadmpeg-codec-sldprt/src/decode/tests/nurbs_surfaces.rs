// SPDX-License-Identifier: Apache-2.0
//! NURBS, offset, blend, and compact-carrier surface decode tests.

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::report::loss::LossTaxonomy;

use crate::test_support::container::make_block;
use crate::test_support::container::outer_header;
use crate::test_support::container::sldprt_with_body;
use crate::test_support::ir::strict_options;
use crate::test_support::parasolid::blend_on_swept_wall_body;
use crate::test_support::parasolid::blend_on_swept_wall_body_along;
use crate::test_support::parasolid::blend_triangle_body;
use crate::test_support::parasolid::nurbs_triangle_body;
use crate::test_support::parasolid::offset_triangle_body;
use crate::test_support::parasolid::parasolid_with_body;
use crate::test_support::parasolid::untyped_triangle;
use crate::SldprtCodec;

const EPS_COORD: f64 = 1.0e-12;

#[test]
fn faces_decode_nurbs_surface() {
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};

    let f = sldprt_with_body(&nurbs_triangle_body());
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
fn faces_decode_nested_offset_surface_with_hidden_support() {
    use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};

    let body = offset_triangle_body(181);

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
        ) && surface.id != result.ir().geometry.faces[0].surface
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
    let fit_tolerance = result
        .ir()
        .geometry
        .procedural_surfaces
        .iter()
        .find(|procedural| {
            matches!(
                procedural.definition(),
                cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::Blend(_)
            )
        })
        .expect("blend construction")
        .cache_fit_tolerance()
        .map(cadmpeg_ir::geometry::legacy_cache::FitTolerance::get);
    assert_eq!(cached, fit_tolerance.is_some());
    let (declared, mut approximate): (Vec<_>, Vec<_>) = result
        .report()
        .losses
        .iter()
        .filter(|loss| {
            loss.code == crate::loss::SldprtLossCode::GeometryCarrierApproximated.kind()
                && loss.message.contains("blend")
        })
        .partition(|loss| loss.message.starts_with("1 fitted blend surface(s)"));
    // A cache at the linear resolution is exact at that resolution and adds no
    // count (`sldprt.md` §7.4).
    let coarse = fit_tolerance.is_some_and(|tolerance| {
        tolerance > cadmpeg_parasolid::xt::emitted::carrier::LINEAR_RESOLUTION_MM
    });
    assert_eq!(declared.len(), usize::from(coarse));
    assert!(approximate.len() <= usize::from(cached), "{approximate:?}");
    if coarse {
        let tolerance = fit_tolerance.expect("a declared cache states its tolerance");
        assert_eq!(declared[0].message, format!(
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
fn a_blend_of_negative_signed_radius_solves_its_cache() {
    let blend = blend_cache(&blend_on_swept_wall_body_along(-0.1, false));
    let fit_tolerance = blend
        .fit_tolerance
        .expect("the section solve reads the radius magnitude");
    assert!(fit_tolerance < 1.0e-5, "{fit_tolerance}");
}

#[test]
fn a_blend_along_an_intersection_chart_solves_its_cache_on_the_chart() {
    let blend = blend_cache(&blend_on_swept_wall_body_along(0.1, true));
    let fit_tolerance = blend
        .fit_tolerance
        .expect("the spine evaluates through its chart cache");
    assert!(fit_tolerance < 1.0e-5, "{fit_tolerance}");
}

#[test]
fn a_blend_on_a_hidden_sweep_uses_the_blend_boundary_for_its_extent() {
    let blend = blend_cache(&blend_on_swept_wall_body(false, 0.0));
    let tolerance = blend
        .fit_tolerance
        .expect("the hidden wall spans the ball contacts");
    assert!(tolerance < 1.0e-5);
    assert_eq!(blend.unsolved, None);
    assert_eq!(blend.approximate, None);
}

#[test]
fn a_blend_cache_within_the_vertex_floor_is_kept_with_its_miss() {
    let blend = blend_cache(&blend_on_swept_wall_body(true, 5.0e-7));
    let fit_tolerance = blend
        .fit_tolerance
        .expect("a 0.5 um miss is the same branch");
    assert!(fit_tolerance >= 4.0e-4, "{fit_tolerance}");
    assert!(fit_tolerance <= 6.0e-4, "{fit_tolerance}");
    let message = blend.approximate.expect("the boundary miss is reported");
    let deviation: f64 = message
        .split("misses a face vertex by ")
        .nth(1)
        .unwrap()
        .split(" mm")
        .next()
        .unwrap()
        .parse()
        .unwrap();
    assert!((deviation - 5.0e-4).abs() <= 1.0e-9);
    assert!(message.contains("boundary check tolerance"), "{message}");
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
fn blend_emits_its_typed_support_and_no_support_for_an_absent_node() {
    use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};

    let result = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body(&blend_triangle_body())),
            &DecodeOptions::default(),
        )
        .unwrap();

    assert_eq!(result.ir().geometry.procedural_surfaces.len(), 1);
    let ProceduralSurfaceDefinition::Blend(definition_payload) =
        result.ir().geometry.procedural_surfaces[0].definition()
    else {
        panic!("rolling-ball construction");
    };
    let [first, second] = definition_payload.supports();
    let first = first.as_ref().expect("the plane support");
    assert!(result.ir().geometry.surfaces.iter().any(|surface| {
        surface.id == first.surface
            && matches!(
                surface.geometry,
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(_))
            )
    }));
    assert!(second.is_none());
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
                crate::test_support::parasolid::PARTITION_DESCRIPTION,
                crate::test_support::parasolid::BODY_SCHEMA,
                &offset_triangle_body(100),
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
    let validation =
        cadmpeg_ir::validate::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "findings: {:?}", validation.findings);
}

#[test]
fn cyclic_offset_surface_graph_remains_unknown() {
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};

    let body = offset_triangle_body(180);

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

    let fixture = sldprt_with_body(&untyped_triangle(0.0));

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
