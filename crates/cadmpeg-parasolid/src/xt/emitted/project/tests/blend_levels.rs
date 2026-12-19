// SPDX-License-Identifier: Apache-2.0
//! Unit tests of the order in which blend caches solve.

use cadmpeg_ir::geometry::analytic::PlaneSurface;
use cadmpeg_ir::geometry::blends::{BlendCrossSection, BlendRadiusLaw, BlendSupport};
use cadmpeg_ir::geometry::legacy_cache::CacheContract;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::surface_payloads::BlendSurfacePayload;
use cadmpeg_ir::geometry::{ProceduralSurface, SolvedSurfaceGeometry, Surface, SurfaceGeometry};
use cadmpeg_ir::ids::{FaceId, ProceduralSurfaceId, ShellId, SurfaceId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::{Face, FaceLoops, Sense};

use crate::xt::emitted::project::site::blend_support_levels;
use crate::xt::emitted::project::ProjectedBrep;

fn key(name: &str) -> String {
    format!("test:model:entity#synthetic:{name}")
}

fn plane(name: &str, normal: Vector3) -> Surface {
    Surface {
        id: SurfaceId::mint(key(name)).unwrap(),
        source_object: None,
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            PlaneSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                normal,
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        )),
    }
}

/// Add a constant-radius blend of `radius` on `supports`, with no cache, and
/// one face on it.
fn add_blend(brep: &mut ProjectedBrep, name: &str, supports: [&SurfaceId; 2], radius: f64) {
    let construction = ProceduralSurfaceId::mint(key(&format!("{name}-construction"))).unwrap();
    let surface = SurfaceId::mint(key(name)).unwrap();
    let blend = BlendSurfacePayload::try_new(
        supports.map(|support| {
            Some(BlendSupport {
                surface: support.clone(),
                reversed: false,
            })
        }),
        None,
        BlendRadiusLaw::Constant {
            signed_radius: cadmpeg_ir::scalar::Length::new(radius).unwrap(),
        },
        BlendCrossSection::Circular,
        CacheContract::from_form(None),
    )
    .unwrap();
    brep.procedural_surfaces.push(ProceduralSurface::new(
        construction.clone(),
        ProceduralSurfaceDefinition::Blend(blend),
        None,
    ));
    brep.surfaces.push(Surface {
        id: surface.clone(),
        source_object: None,
        geometry: SurfaceGeometry::Procedural {
            construction,
            cache: None,
        },
    });
    brep.faces.push(Face {
        non_boundary_wires: Vec::new(),
        id: FaceId::mint(key(&format!("{name}-face"))).unwrap(),
        shell: ShellId::mint(key("shell")).unwrap(),
        surface,
        sense: Sense::Forward,
        loops: FaceLoops::unspecified(Vec::new()),
        name: None,
        color: None,
        tolerance: None,
    });
}

#[test]
fn a_blend_on_a_blend_solves_after_its_support() {
    let floor = plane("floor", Vector3::new(0.0, 0.0, 1.0));
    let wall = plane("wall", Vector3::new(0.0, 1.0, 0.0));
    let (floor_id, wall_id) = (floor.id.clone(), wall.id.clone());
    let mut brep = ProjectedBrep {
        surfaces: vec![floor, wall],
        ..ProjectedBrep::default()
    };
    let inner = SurfaceId::mint(key("inner")).unwrap();
    let corner = SurfaceId::mint(key("corner")).unwrap();
    // Faces 0 and 1 roll on the blends that faces 2 and 3 carry.
    add_blend(&mut brep, "outer", [&floor_id, &inner], 1.0);
    add_blend(&mut brep, "inner", [&wall_id, &corner], 2.0);
    add_blend(&mut brep, "corner", [&floor_id, &wall_id], 5.0);
    add_blend(&mut brep, "side", [&floor_id, &wall_id], 3.0);
    assert_eq!(
        blend_support_levels(&brep),
        vec![vec![2, 3], vec![1], vec![0]]
    );
}

#[test]
fn blends_that_support_each_other_solve_in_one_level() {
    let floor = plane("floor", Vector3::new(0.0, 0.0, 1.0));
    let floor_id = floor.id.clone();
    let mut brep = ProjectedBrep {
        surfaces: vec![floor],
        ..ProjectedBrep::default()
    };
    let first = SurfaceId::mint(key("first")).unwrap();
    let second = SurfaceId::mint(key("second")).unwrap();
    add_blend(&mut brep, "first", [&floor_id, &second], 1.0);
    add_blend(&mut brep, "second", [&floor_id, &first], 1.0);
    assert_eq!(blend_support_levels(&brep), vec![vec![0, 1]]);
}

#[test]
fn blend_issues_follow_face_order_across_levels_and_concurrent_states() {
    use crate::xt::emitted::project::site::{
        complete_blend_surface_caches, BlendCacheIssue, BlendUnsolved, StoredSpineCharts,
    };
    use crate::xt::emitted::replay_solves::ReplaySolves;

    let floor = plane("floor", Vector3::new(0.0, 0.0, 1.0));
    let wall = plane("wall", Vector3::new(0.0, 1.0, 0.0));
    let (floor_id, wall_id) = (floor.id.clone(), wall.id.clone());
    let mut brep = ProjectedBrep {
        surfaces: vec![floor, wall],
        ..ProjectedBrep::default()
    };
    let inner = SurfaceId::mint(key("inner")).unwrap();
    add_blend(&mut brep, "outer", [&floor_id, &inner], 1.0);
    add_blend(&mut brep, "inner", [&wall_id, &floor_id], 2.0);
    add_blend(&mut brep, "side", [&floor_id, &wall_id], 3.0);
    let expected: Vec<_> = brep
        .faces
        .iter()
        .zip([1.0, 2.0, 3.0])
        .map(|(face, radius)| BlendCacheIssue::Unsolved {
            face: face.id.clone(),
            radius,
            why: BlendUnsolved::NoSpine,
        })
        .collect();
    let solves = ReplaySolves::default();
    crate::test_support::with_decode_context(|ctx| {
        let mut complete = || {
            complete_blend_surface_caches(ctx, Some(&solves), &mut brep, &StoredSpineCharts::new())
                .unwrap()
                .issues
        };
        assert_eq!(complete(), expected);
        let _busy = solves.blend_workers(cadmpeg_core::parallelism());
        assert_eq!(solves.blend_workers(2).count, 0);
        assert_eq!(complete(), expected);
    });
}
