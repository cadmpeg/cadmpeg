// SPDX-License-Identifier: Apache-2.0
//! Unit tests of one blend surface that carries two mirrored faces.

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::geometry::{CurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry};

use super::stored_spine_fit::{add_face, bare_corner_blend, centre, chart, corners};
use crate::xt::emitted::blend_surface::{vertex_miss, BlendCache, ProjectedSpine};
use crate::xt::emitted::project::site::{
    complete_blend_surface_caches, BlendCacheIssue, StoredSpineCharts,
};

const LEFT: [f64; 2] = [-10.0, -8.0];
const RIGHT: [f64; 2] = [8.0, 10.0];

#[test]
fn a_surface_of_two_mirrored_faces_passes_through_both() {
    for faces in [[LEFT, RIGHT], [RIGHT, LEFT]] {
        let spine = chart(&[centre(-12.0), centre(12.0)]);
        let (mut brep, _) = bare_corner_blend(spine.clone());
        add_face(&mut brep, "first", faces[0], 1.0);
        add_face(&mut brep, "second", faces[1], 1.0);
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let caches =
            complete_blend_surface_caches(&ctx, None, &mut brep, &StoredSpineCharts::new())
                .unwrap();
        assert!(!caches
            .issues
            .iter()
            .any(|issue| matches!(issue, BlendCacheIssue::Unsolved { .. })));
        let Some(SurfaceGeometry::Procedural {
            cache: Some(SolvedSurfaceGeometry::Nurbs(surface)),
            ..
        }) = brep.surfaces.last().map(|surface| &surface.geometry)
        else {
            panic!("the blend surface keeps a cache");
        };
        let cache = BlendCache {
            surface: surface.clone(),
            fit_tolerance: 0.0,
        };
        let spine = CurveGeometry::Solved(spine);
        for face in faces {
            let miss = vertex_miss(
                &ctx,
                &cache,
                &ProjectedSpine::new(&spine),
                &corners(face, 1.0),
            )
            .unwrap()
            .unwrap();
            assert!(miss < 1.0e-3, "face over {face:?} misses by {miss} mm");
        }
    }
}

#[test]
fn a_surface_that_misses_the_vertices_of_one_of_its_faces_is_not_emitted() {
    for sides in [[1.0, -1.0], [-1.0, 1.0]] {
        let (mut brep, _) = bare_corner_blend(chart(&[centre(-12.0), centre(12.0)]));
        add_face(&mut brep, "first", LEFT, sides[0]);
        add_face(&mut brep, "second", RIGHT, sides[1]);
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let caches =
            complete_blend_surface_caches(&ctx, None, &mut brep, &StoredSpineCharts::new())
                .unwrap();
        let unsolved = caches
            .issues
            .iter()
            .filter(|issue| matches!(issue, BlendCacheIssue::Unsolved { .. }))
            .count();
        assert_eq!(unsolved, 2);
        assert!(matches!(
            brep.surfaces.last().map(|surface| &surface.geometry),
            Some(SurfaceGeometry::Procedural { cache: None, .. })
        ));
    }
}
