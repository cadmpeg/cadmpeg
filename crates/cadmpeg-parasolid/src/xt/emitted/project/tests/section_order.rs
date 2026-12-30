// SPDX-License-Identifier: Apache-2.0
//! Unit tests of the direction of the section parameter of a solved blend.

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::eval::decode::nurbs_surface_point;
use cadmpeg_ir::geometry::nurbs::NurbsSurface;
use cadmpeg_ir::geometry::pcurve::{Pcurve, PcurveGeometry, PcurveMetadata, PcurveNurbs};
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::ids::{PcurveId, SurfaceId};
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::scalar::DirectedParameterRange;
use cadmpeg_ir::topology::PcurveUse;

use super::key;
use super::stored_spine_fit::{add_face, bare_corner_blend, centre, chart, corners};
use crate::xt::emitted::project::site::{complete_blend_surface_caches, StoredSpineCharts};

/// The first support and the solved surface of a blend from a floor to a pipe over x from 0 to 10,
/// and the images of the start and the end of its section at x = 10. The edge from the floor to the
/// pipe there has a pcurve whose section parameter runs over each of `sections`.
fn solved(sections: &[[f64; 2]]) -> (SurfaceId, NurbsSurface, [Point3; 2]) {
    let (mut brep, _) = bare_corner_blend(chart(&[centre(0.0), centre(10.0)]));
    for (index, section) in sections.iter().enumerate() {
        add_face(&mut brep, &format!("face-{index}"), [0.0, 10.0], 1.0);
        let id = PcurveId::mint(key(&format!("across-{index}"))).unwrap();
        let poles = section.map(|v| Point2::new(10.0, v)).to_vec();
        let nurbs = PcurveNurbs::from_lanes(1, vec![0.0, 0.0, 1.0, 1.0], poles, None, false);
        brep.pcurves.push(Pcurve {
            id: id.clone(),
            geometry: PcurveGeometry::Nurbs {
                nurbs: nurbs.unwrap(),
            },
            metadata: PcurveMetadata::general(None, None, None),
        });
        brep.coedges[4 * index + 1].pcurves.push(PcurveUse {
            parameter_range: Some(DirectedParameterRange::new([0.0, 1.0]).unwrap()),
            ..PcurveUse::new(id)
        });
    }
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    complete_blend_surface_caches(&ctx, None, &mut brep, &StoredSpineCharts::new()).unwrap();
    let ProceduralSurfaceDefinition::Blend(blend) =
        brep.procedural_surfaces.last().unwrap().definition()
    else {
        panic!("a blend");
    };
    let first = blend.supports()[0].as_ref().unwrap().surface.clone();
    let Some(SurfaceGeometry::Procedural {
        cache: Some(SolvedSurfaceGeometry::Nurbs(surface)),
        ..
    }) = brep.surfaces.last().map(|surface| &surface.geometry)
    else {
        panic!("the blend has a cache");
    };
    let ends = [0.0, 1.0].map(|v| nurbs_surface_point(&ctx, surface, 10.0, v).unwrap().get());
    (first, surface.clone(), ends)
}

/// `docs/formats/parasolid.md` §6.5: the FIN of a `TRIMMED_CURVE` runs from its first parameter to
/// its second, so that a pcurve across a blend states the rail at which the section starts.
#[test]
fn a_pcurve_across_a_blend_states_the_direction_of_its_section() {
    let [_, floor, pipe, _] = corners([0.0, 10.0], 1.0);
    let near = |ends: [Point3; 2], expected: [Point3; 2]| {
        let pairs = ends.into_iter().zip(expected);
        pairs.for_each(|(end, expected)| assert!(end.distance(expected) < 1e-3, "{end:?}"));
    };
    let (first, along, ends) = solved(&[[0.0, 1.0]]);
    near(ends, [floor, pipe]);
    let (other, against, ends) = solved(&[[1.0, 0.0]]);
    near(ends, [pipe, floor]);
    assert_ne!(first, other);
    assert_ne!(along.normal_reversed(), against.normal_reversed());
    // Two pcurves that state both directions decide nothing.
    let (first, _, ends) = solved(&[[1.0, 0.0], [0.0, 1.0]]);
    near(ends, [floor, pipe]);
    assert_ne!(first, other);
}
