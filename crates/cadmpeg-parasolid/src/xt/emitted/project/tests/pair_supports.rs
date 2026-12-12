// SPDX-License-Identifier: Apache-2.0
//! Unit tests of the support pairs a rolling ball reads.

use std::collections::HashMap;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::geometry::analytic::{LineCurve, PlaneSurface};
use cadmpeg_ir::geometry::blends::{BlendCrossSection, BlendRadiusLaw, BlendSupport};
use cadmpeg_ir::geometry::legacy_cache::CacheContract;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::surface_payloads::BlendSurfacePayload;
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, ProceduralSurface, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface,
    SurfaceGeometry,
};
use cadmpeg_ir::ids::{CurveId, ProceduralSurfaceId, SurfaceId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::units::{FinitePoint3, UnitVector3};

use crate::xt::emitted::blend_fit::{Side, SolvedSpines};
use crate::xt::emitted::project::site::{RollingIndex, RollingMemo, RollingSides};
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

fn line(origin: Point3) -> CurveGeometry {
    CurveGeometry::Solved(SolvedCurveGeometry::Line(LineCurve::new(
        FinitePoint3::new(origin).unwrap(),
        UnitVector3::normalized(Vector3::new(1.0, 0.0, 0.0)).unwrap(),
    )))
}

/// Add an uncached constant-radius blend of `radius` on `supports` along
/// the spine `spine`, and return its surface.
fn add_blend(
    brep: &mut ProjectedBrep,
    name: &str,
    supports: [&SurfaceId; 2],
    radius: f64,
    spine: Option<CurveGeometry>,
) -> SurfaceId {
    let construction = ProceduralSurfaceId::mint(key(&format!("{name}-construction"))).unwrap();
    let surface = SurfaceId::mint(key(name)).unwrap();
    let spine = spine.map(|geometry| {
        let id = CurveId::mint(key(&format!("{name}-spine"))).unwrap();
        brep.curves.push(Curve {
            id: id.clone(),
            geometry,
            parameter_range: None,
            source_object: None,
        });
        id
    });
    let blend = BlendSurfacePayload::try_new(
        supports.map(|support| {
            Some(BlendSupport {
                surface: support.clone(),
                reversed: false,
            })
        }),
        spine,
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
    surface
}

/// The floor `z = 0`, the wall `y = 0`, a unit blend between them along x,
/// and the support pair of the wall and that blend.
fn wall_and_corner_pair() -> (ProjectedBrep, [SurfaceId; 2], SurfaceId) {
    let floor = plane("floor", Vector3::new(0.0, 0.0, 1.0));
    let wall = plane("wall", Vector3::new(0.0, 1.0, 0.0));
    let (floor_id, wall_id) = (floor.id.clone(), wall.id.clone());
    let mut brep = ProjectedBrep {
        surfaces: vec![floor, wall],
        ..ProjectedBrep::default()
    };
    let corner = add_blend(
        &mut brep,
        "corner",
        [&floor_id, &wall_id],
        1.0,
        Some(line(Point3::new(0.0, 1.0, 1.0))),
    );
    let pair = add_blend(&mut brep, "pair", [&wall_id, &corner], 0.0, None);
    (brep, [wall_id, corner], pair)
}

#[test]
fn a_support_pair_with_a_blend_member_takes_the_member_the_face_meets() {
    let (brep, [wall, corner], pair) = wall_and_corner_pair();
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let index = RollingIndex::new(&brep);
    let solved_spines = SolvedSpines::default();
    let rolling = RollingSides {
        ctx: &ctx,
        index: &index,
        solved_spines: &solved_spines,
    };
    let spine = line(Point3::new(0.0, 3.0, 3.0));
    let radius = cadmpeg_ir::scalar::Length::new(2.0).unwrap();
    let vertices = [Point3::new(0.0, 3.0, 1.0), Point3::new(4.0, 3.0, 1.0)];
    for (meets, expected) in [(&wall, Some(&wall)), (&corner, Some(&corner))] {
        let member = rolling
            .pair_support(&pair, &spine, radius, &vertices, |member| member == meets)
            .unwrap();
        assert_eq!(member, expected);
    }
    let both = rolling
        .pair_support(&pair, &spine, radius, &vertices, |_| true)
        .unwrap();
    assert_eq!(both, None);
}

#[test]
fn a_nested_support_pair_with_a_blend_member_rolls_on_each_member() {
    let (brep, _, pair) = wall_and_corner_pair();
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let index = RollingIndex::new(&brep);
    let solved_spines = SolvedSpines::default();
    let rolling = RollingSides {
        ctx: &ctx,
        index: &index,
        solved_spines: &solved_spines,
    };
    let spine = line(Point3::new(0.0, 3.0, 3.0));
    let vertices = [Point3::new(0.0, 3.0, 1.0), Point3::new(4.0, 3.0, 1.0)];
    let memo: RollingMemo<'_, '_> = std::cell::RefCell::new(HashMap::new());
    let candidates = rolling
        .candidates(&pair, &spine, &vertices, 0, &memo)
        .unwrap()
        .expect("each member is a side");
    assert_eq!(candidates.len(), 2);
    assert!(matches!(candidates[0], Side::Surface(_)));
    assert!(matches!(candidates[1], Side::Blend(_)));
}
