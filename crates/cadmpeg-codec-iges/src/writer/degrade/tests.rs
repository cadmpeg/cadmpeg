// SPDX-License-Identifier: Apache-2.0

use cadmpeg_test_support::assembly::two_cubes;
use cadmpeg_test_support::losses::charged;
use std::collections::BTreeSet;
use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::examples::{add_document_root, unit_cube};
use cadmpeg_ir::geometry::curve_payloads::SubsetCurveConstruction;
use cadmpeg_ir::geometry::helix::{
    HelixCircleProfile, HelixCurveConstruction, HelixFrame, HelixPathConstruction,
    HelixSurfaceConstruction, HelixSurfaceProfile,
};
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::surface_payloads::ExtrusionSurfaceConstruction;
use cadmpeg_ir::geometry::{
    CompositeCurveSegment, CompositeCurveTransition, Curve, CurveGeometry, ProceduralCurve,
    ProceduralSurface, SolvedCurveGeometry, SurfaceGeometry,
};
use cadmpeg_ir::ids::{CurveId, ProceduralCurveId, ProceduralSurfaceId, SurfaceId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;

use super::{empty_file, synthesize_dropping, Uses};
use crate::test_support::test_solids_and_structure::explicit_tetrahedron_solid_file;
use crate::{IgesCodec, IgesVersion};
use cadmpeg_core::CodecError;

fn desktop<T>(write: impl FnOnce(&cadmpeg_core::decode::DecodeContext<'_>) -> T) -> T {
    crate::test_support::with_desktop_context(write)
}

fn cube() -> CadIr {
    let mut ir = unit_cube().expect("the example cube builds");
    add_document_root(&mut ir);
    ir
}

#[test]
fn the_faces_on_an_unwritable_edge_are_dropped_and_the_rest_is_written() {
    let mut ir = cube();
    ir.geometry.edges[0]
        .set_curve(None)
        .expect("an edge may state no curve");
    let edge = ir.geometry.edges[0].id.as_str().to_owned();
    let faces = Uses::new(&ir).faces[edge.as_str()]
        .iter()
        .map(|face| (*face).to_owned())
        .collect::<Vec<_>>();
    let synthesis = desktop(|ctx| {
        synthesize_dropping(
            ctx,
            cadmpeg_ir::codec::Codec::native_token(&crate::IgesCodec),
            &ir,
            IgesVersion::V5_3,
        )
    })
    .expect("the rest is written");
    let omitted = charged(&synthesis.losses, "iges/writer.face-omitted");
    assert_eq!(omitted.len(), faces.len(), "{omitted:?}");
    for face in &faces {
        assert!(
            omitted
                .iter()
                .any(|message| message.contains(face.as_str())),
            "{omitted:?}"
        );
    }
    assert!(charged(&synthesis.losses, "export/output.empty").is_empty());
    assert_eq!(synthesis.counts.get("510_face"), Some(&4));
}

#[test]
fn one_pass_finds_every_face_it_refuses_and_each_keeps_its_own_reason() {
    let mut ir = cube();
    let users = |ir: &CadIr, edge: usize| {
        Uses::new(ir).faces[ir.geometry.edges[edge].id.as_str()]
            .iter()
            .map(|face| (*face).to_owned())
            .collect::<BTreeSet<_>>()
    };
    let first = users(&ir, 0);
    let opposite = (1..ir.geometry.edges.len())
        .find(|edge| users(&ir, *edge).is_disjoint(&first))
        .expect("a cube has an edge that shares no face with the first");
    let second = users(&ir, opposite);
    let edges = [0, opposite].map(|edge| ir.geometry.edges[edge].id.as_str().to_owned());
    for edge in [0, opposite] {
        ir.geometry.edges[edge]
            .set_curve(None)
            .expect("an edge may state no curve");
    }

    let refused = desktop(|ctx| {
        crate::writer::synthesize(
            ctx,
            cadmpeg_ir::codec::Codec::native_token(&crate::IgesCodec),
            &ir,
            IgesVersion::V5_3,
        )
    })
    .err()
    .expect("four faces are refused");
    assert_eq!(1 + refused.also.len(), 4, "{refused:?}");

    let synthesis = dropping(&ir);
    let omitted = charged(&synthesis.losses, "iges/writer.face-omitted");
    assert_eq!(omitted.len(), 4, "{omitted:?}");
    for (faces, edge) in [(first, &edges[0]), (second, &edges[1])] {
        for face in faces {
            assert!(
                omitted
                    .iter()
                    .any(|message| message.contains(&face) && message.ends_with(edge.as_str())),
                "{face} {edge}: {omitted:?}"
            );
        }
    }
    assert_eq!(synthesis.counts.get("510_face"), Some(&2));
}

#[test]
fn one_pass_finds_every_trimmed_surface_it_refuses_in_a_version_without_shells() {
    let mut ir = cube();
    let faces = Uses::new(&ir).faces[ir.geometry.edges[0].id.as_str()]
        .iter()
        .map(|face| (*face).to_owned())
        .collect::<BTreeSet<_>>();
    assert_eq!(faces.len(), 2);
    ir.geometry.edges[0]
        .set_curve(None)
        .expect("an edge may state no curve");

    let (unjoined, _, _) = crate::writer::unjoined::unjoined_open_shells(&ir, IgesVersion::V5_0)
        .expect("version 5.0 defines no solid");
    let token = || cadmpeg_ir::codec::Codec::native_token(&crate::IgesCodec);
    let refused =
        desktop(|ctx| crate::writer::synthesize(ctx, token(), &unjoined, IgesVersion::V5_0))
            .err()
            .expect("two faces are refused");
    assert_eq!(1 + refused.also.len(), 2, "{refused:?}");

    let synthesis = desktop(|ctx| synthesize_dropping(ctx, token(), &ir, IgesVersion::V5_0))
        .expect("the rest is written");
    let omitted = charged(&synthesis.losses, "iges/writer.face-omitted");
    assert_eq!(omitted.len(), 2, "{omitted:?}");
    for face in faces {
        assert!(
            omitted.iter().any(|message| message.contains(&face)),
            "{face}: {omitted:?}"
        );
    }
    let surfaces = ["143_bounded_surface", "144_trimmed_surface"]
        .iter()
        .filter_map(|entity| synthesis.counts.get(*entity))
        .sum::<usize>();
    assert_eq!(surfaces, 4, "{:?}", synthesis.counts);
}

#[test]
fn a_body_under_a_singular_transform_is_dropped_and_the_empty_file_is_written() {
    let mut ir = cube();
    ir.geometry.bodies[0].transform = Transform::affine([
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 0.0, 0.0],
    ]);
    let body = ir.geometry.bodies[0].id.to_string();
    let synthesis = desktop(|ctx| {
        synthesize_dropping(
            ctx,
            cadmpeg_ir::codec::Codec::native_token(&crate::IgesCodec),
            &ir,
            IgesVersion::V5_3,
        )
    })
    .expect("the rest is written");
    let omitted = charged(&synthesis.losses, "iges/writer.body-omitted");
    assert_eq!(omitted.len(), 1, "{omitted:?}");
    assert!(omitted[0].contains(&body));
    assert!(charged(&synthesis.losses, "iges/writer.face-omitted").is_empty());
    assert_eq!(charged(&synthesis.losses, "export/output.empty").len(), 1);
    let text = String::from_utf8(synthesis.bytes).expect("IGES Fixed ASCII is UTF-8");
    assert!(text
        .lines()
        .any(|card| card.as_bytes().get(72) == Some(&b'T')));
    assert!(!text
        .lines()
        .any(|card| card.as_bytes().get(72) == Some(&b'D')));
}

#[test]
fn the_empty_file_charges_each_record_that_no_body_uses() {
    let mut ir = cube();
    let mut free = ir.geometry.points[0].clone();
    free.id = "test:model:point#free".try_into().expect("valid identity");
    ir.geometry.points.push(free);
    let error = CodecError::NotImplemented("no culprit".into());
    let synthesis = desktop(|ctx| {
        empty_file(
            ctx,
            cadmpeg_ir::codec::Codec::native_token(&crate::IgesCodec),
            &ir,
            IgesVersion::V5_3,
            &error,
            Vec::new(),
        )
    })
    .expect("the empty file is written");
    let free = charged(&synthesis.losses, "iges/writer.free-geometry-omitted");
    assert_eq!(
        free,
        ["free record test:model:point#free was not written: not implemented yet: no culprit"]
    );
    assert_eq!(
        charged(&synthesis.losses, "iges/writer.body-omitted").len(),
        1
    );
}

fn cube_on_a_cyclic_subset() -> (CadIr, String) {
    let mut ir = cube();
    let curve = ir.geometry.edges[0]
        .curve()
        .expect("the cube's edges have curves")
        .clone();
    let construction =
        ProceduralCurveId::mint("test:model:construction#cyclic").expect("valid identity");
    ir.geometry
        .curves
        .iter_mut()
        .find(|carrier| carrier.id == curve)
        .expect("the edge's curve")
        .geometry = CurveGeometry::Procedural {
        construction: construction.clone(),
        cache: None,
    };
    let subset = SubsetCurveConstruction::try_new(curve.clone(), [0.0, 1.0], true, None)
        .expect("a subset of the curve");
    ir.geometry
        .add_procedural_curve(
            &curve,
            ProceduralCurve::new(construction, ProceduralCurveDefinition::Subset(subset)),
        )
        .expect("the construction defines the curve");
    (ir, curve.to_string())
}

#[test]
fn a_subset_curve_that_cannot_be_restated_drops_only_the_faces_on_it() {
    let (cube, curve) = cube_on_a_cyclic_subset();
    let edge = cube.geometry.edges[0].id.as_str().to_owned();
    let faces = Uses::new(&cube).faces[edge.as_str()]
        .iter()
        .map(|face| (*face).to_owned())
        .collect::<Vec<_>>();
    let mut ir = IgesCodec
        .decode(
            &mut Cursor::new(explicit_tetrahedron_solid_file()),
            &DecodeOptions::default(),
        )
        .expect("the tetrahedron decodes")
        .ir()
        .clone();
    ir.native = cadmpeg_ir::native::Native::default();
    let tetrahedron_faces = ir.geometry.faces.len();
    ir.geometry.append(cube.geometry);
    ir.finalize();

    let synthesis = desktop(|ctx| {
        synthesize_dropping(
            ctx,
            cadmpeg_ir::codec::Codec::native_token(&crate::IgesCodec),
            &ir,
            IgesVersion::V5_3,
        )
    })
    .expect("the rest is written");
    let omitted = charged(&synthesis.losses, "iges/writer.face-omitted");
    assert_eq!(omitted.len(), faces.len(), "{omitted:?}");
    for face in &faces {
        assert!(
            omitted
                .iter()
                .any(|message| message.contains(face.as_str())),
            "{omitted:?}"
        );
    }
    let free = charged(&synthesis.losses, "iges/writer.free-geometry-omitted");
    assert_eq!(free.len(), 1, "{free:?}");
    assert!(free[0].contains(&curve), "{free:?}");
    assert!(charged(&synthesis.losses, "iges/writer.body-omitted").is_empty());
    assert!(charged(&synthesis.losses, "export/output.empty").is_empty());

    let read = IgesCodec
        .decode(&mut Cursor::new(synthesis.bytes), &DecodeOptions::default())
        .expect("the written file decodes");
    assert_eq!(
        read.ir().geometry.faces.len(),
        tetrahedron_faces + 6 - faces.len()
    );
}

#[test]
fn a_named_curve_no_face_or_body_uses_is_dropped_alone() {
    let mut ir = cube();
    let mut free = ir.geometry.curves[0].clone();
    free.id = "test:model:curve#free".try_into().expect("valid identity");
    ir.geometry.curves.push(free);
    let unwritten =
        super::naming("test:model:curve#free")(CodecError::NotImplemented("unwritable".into()));
    let (smaller, notes) =
        super::without_free_carriers(&ir, &unwritten).expect("the named curve is dropped");
    assert_eq!(smaller.geometry.curves.len(), ir.geometry.curves.len() - 1);
    assert!(smaller
        .geometry
        .curves
        .iter()
        .all(|curve| curve.id.as_str() != "test:model:curve#free"));
    assert_eq!(
        notes
            .iter()
            .map(|note| note.message.as_str())
            .collect::<Vec<_>>(),
        ["free record test:model:curve#free was not written: not implemented yet: unwritable"]
    );
}

fn composite_of(child: &str) -> CurveGeometry {
    let segment = CompositeCurveSegment {
        curve: CurveId::try_from(child).expect("identity grammar"),
        same_sense: true,
        transition: CompositeCurveTransition::Continuous,
    };
    CurveGeometry::Solved(SolvedCurveGeometry::Composite {
        segments: vec![segment].try_into().expect("one segment"),
        self_intersect: None,
    })
}

/// Adds two composite curves that no face or body uses, each listing the other.
fn add_free_cycle(ir: &mut CadIr) -> [&'static str; 2] {
    let ids = ["test:model:curve#aa", "test:model:curve#ab"];
    for (id, child) in [(ids[0], ids[1]), (ids[1], ids[0])] {
        let mut curve = ir.geometry.curves[0].clone();
        curve.id = id.try_into().expect("valid identity");
        curve.geometry = composite_of(child);
        ir.geometry.curves.push(curve);
    }
    ids
}

/// Makes the curve of the first edge a composite that lists itself, and returns
/// the faces on that edge.
fn close_a_cycle_on_the_first_edge(ir: &mut CadIr) -> BTreeSet<String> {
    let edge = &ir.geometry.edges[0];
    let faces = Uses::new(ir).faces[edge.id.as_str()]
        .iter()
        .map(|face| (*face).to_owned())
        .collect();
    let curve = edge.curve().expect("the cube's edges have curves").clone();
    let carrier = ir
        .geometry
        .curves
        .iter_mut()
        .find(|carrier| carrier.id == curve)
        .expect("the edge's curve");
    carrier.geometry = composite_of(curve.as_str());
    faces
}

fn assert_faces_omitted(synthesis: &super::Synthesis, faces: &BTreeSet<String>) {
    let omitted = charged(&synthesis.losses, "iges/writer.face-omitted");
    assert_eq!(omitted.len(), faces.len(), "{omitted:?}");
    for face in faces {
        assert!(
            omitted
                .iter()
                .any(|message| message.contains(face.as_str())),
            "{face}: {omitted:?}"
        );
    }
    assert!(charged(&synthesis.losses, "iges/writer.body-omitted").is_empty());
}

#[test]
fn a_composite_cycle_on_an_edge_drops_only_the_faces_on_it() {
    let mut ir = two_cubes();
    add_document_root(&mut ir);
    let faces = close_a_cycle_on_the_first_edge(&mut ir);
    assert_eq!(faces.len(), 2);

    let synthesis = dropping(&ir);
    assert_faces_omitted(&synthesis, &faces);
    assert_eq!(synthesis.counts.get("510_face"), Some(&10));
}

#[test]
fn a_cycle_of_free_composites_is_dropped_alone() {
    let mut ir = cube();
    let ids = add_free_cycle(&mut ir);

    let synthesis = dropping(&ir);
    let free = charged(&synthesis.losses, "iges/writer.free-geometry-omitted");
    assert_eq!(free.len(), 2, "{free:?}");
    for id in ids {
        assert!(free.iter().any(|message| message.contains(id)), "{free:?}");
    }
    assert!(charged(&synthesis.losses, "iges/writer.face-omitted").is_empty());
    assert_eq!(synthesis.counts.get("510_face"), Some(&6));
}

#[test]
fn a_free_cycle_beside_a_cycle_on_an_edge_keeps_the_other_faces() {
    let mut ir = two_cubes();
    add_document_root(&mut ir);
    let faces = close_a_cycle_on_the_first_edge(&mut ir);
    add_free_cycle(&mut ir);

    let synthesis = dropping(&ir);
    assert_faces_omitted(&synthesis, &faces);
    let free = charged(&synthesis.losses, "iges/writer.free-geometry-omitted");
    assert_eq!(free.len(), 2, "{free:?}");
    assert_eq!(synthesis.counts.get("510_face"), Some(&10));
}

fn wire_frame() -> HelixFrame {
    HelixFrame {
        center: Point3::new(0.0, 0.0, 0.0),
        major: Vector3::new(6.0, 0.0, 0.0),
        minor: Vector3::new(0.0, 6.0, 0.0),
        pitch: Vector3::new(0.0, 0.0, 2.0),
        axis: Vector3::new(0.0, 0.0, 1.0),
    }
}

const TURN: [f64; 2] = [0.0, std::f64::consts::TAU];

fn state_uncached_helix_surface(ir: &mut CadIr, owner: &SurfaceId) {
    let construction =
        ProceduralSurfaceId::mint("test:model:procedural_surface#wire").expect("valid identity");
    ir.geometry
        .surfaces
        .iter_mut()
        .find(|surface| surface.id == *owner)
        .expect("the surface")
        .geometry = SurfaceGeometry::Procedural {
        construction: construction.clone(),
        cache: None,
    };
    let helix = HelixSurfaceConstruction::try_new(
        [-std::f64::consts::PI, std::f64::consts::PI],
        TURN,
        HelixPathConstruction::try_new(TURN, wire_frame(), 0.0).expect("a helix path"),
        HelixSurfaceProfile::Circle(HelixCircleProfile::try_new(0.0, 0.5).expect("a circle")),
    )
    .expect("a helix surface");
    ir.geometry
        .add_procedural_surface(
            owner,
            ProceduralSurface::new(
                construction,
                ProceduralSurfaceDefinition::Helix {
                    construction: Box::new(helix),
                },
                None,
            ),
        )
        .expect("the construction defines the surface");
}

fn add_uncached_helix_curve(ir: &mut CadIr) -> CurveId {
    let id = CurveId::mint("test:model:curve#reference").expect("valid identity");
    let construction =
        ProceduralCurveId::mint("test:model:construction#reference").expect("valid identity");
    ir.geometry.curves.push(Curve::new(
        id.clone(),
        CurveGeometry::Procedural {
            construction: construction.clone(),
            cache: None,
        },
    ));
    let helix =
        HelixCurveConstruction::try_new(TURN, wire_frame(), 0.0, None).expect("a helix curve");
    ir.geometry
        .add_procedural_curve(
            &id,
            ProceduralCurve::new(construction, ProceduralCurveDefinition::Helix(helix)),
        )
        .expect("the construction defines the curve");
    id
}

fn state_extrusion(ir: &mut CadIr, owner: &SurfaceId, directrix: &CurveId) {
    let construction =
        ProceduralSurfaceId::mint("test:model:procedural_surface#swept").expect("valid identity");
    ir.geometry
        .surfaces
        .iter_mut()
        .find(|surface| surface.id == *owner)
        .expect("the surface")
        .geometry = SurfaceGeometry::Procedural {
        construction: construction.clone(),
        cache: None,
    };
    let extrusion = ExtrusionSurfaceConstruction::try_new(
        directrix.clone(),
        Some(TURN),
        Vector3::new(1.0, 0.0, 0.0),
        None,
        None,
    )
    .expect("an extrusion");
    ir.geometry
        .add_procedural_surface(
            owner,
            ProceduralSurface::new(
                construction,
                ProceduralSurfaceDefinition::Extrusion(extrusion),
                None,
            ),
        )
        .expect("the construction defines the surface");
}

fn dropping(ir: &CadIr) -> super::Synthesis {
    desktop(|ctx| {
        synthesize_dropping(
            ctx,
            cadmpeg_ir::codec::Codec::native_token(&crate::IgesCodec),
            ir,
            IgesVersion::V5_3,
        )
    })
    .expect("the file is written")
}

#[test]
fn uncached_carriers_that_no_face_uses_are_dropped_alone() {
    let mut ir = cube();
    let mut surface = ir.geometry.surfaces[0].clone();
    surface.id = SurfaceId::mint("test:model:surface#support").expect("valid identity");
    let support = surface.id.clone();
    ir.geometry.surfaces.push(surface);
    state_uncached_helix_surface(&mut ir, &support);

    let reference = add_uncached_helix_curve(&mut ir);

    let synthesis = dropping(&ir);
    for code in [
        "export/output.empty",
        "iges/writer.body-omitted",
        "iges/writer.face-omitted",
    ] {
        assert!(charged(&synthesis.losses, code).is_empty(), "{code}");
    }
    let free = charged(&synthesis.losses, "iges/writer.free-geometry-omitted");
    for id in [support.as_str(), reference.as_str()] {
        let record = format!("free record {id} was not written");
        assert_eq!(
            free.iter()
                .filter(|message| message.starts_with(&record))
                .count(),
            1,
            "{free:?}"
        );
    }
    let read = IgesCodec
        .decode(&mut Cursor::new(synthesis.bytes), &DecodeOptions::default())
        .expect("the written file decodes");
    assert_eq!(read.ir().geometry.bodies.len(), 1);
    assert_eq!(read.ir().geometry.faces.len(), 6);
}

#[test]
fn an_uncached_helix_surface_drops_only_the_face_on_it() {
    let mut ir = cube();
    let face = ir.geometry.faces[0].id.as_str().to_owned();
    let owner = ir.geometry.faces[0].surface.clone();
    state_uncached_helix_surface(&mut ir, &owner);

    let synthesis = dropping(&ir);
    let omitted = charged(&synthesis.losses, "iges/writer.face-omitted");
    assert_eq!(omitted.len(), 1, "{omitted:?}");
    assert!(omitted[0].contains(&face), "{omitted:?}");
    assert!(omitted[0].contains(owner.as_str()), "{omitted:?}");
    assert!(charged(&synthesis.losses, "export/output.empty").is_empty());
    let read = IgesCodec
        .decode(&mut Cursor::new(synthesis.bytes), &DecodeOptions::default())
        .expect("the written file decodes");
    assert_eq!(read.ir().geometry.faces.len(), 5);
}

#[test]
fn an_uncached_directrix_drops_the_face_on_its_extrusion_and_names_the_directrix() {
    let mut ir = cube();
    let face = ir.geometry.faces[0].id.as_str().to_owned();
    let owner = ir.geometry.faces[0].surface.clone();
    let directrix = add_uncached_helix_curve(&mut ir);
    state_extrusion(&mut ir, &owner, &directrix);

    let synthesis = dropping(&ir);
    let omitted = charged(&synthesis.losses, "iges/writer.face-omitted");
    assert_eq!(omitted.len(), 1, "{omitted:?}");
    assert!(omitted[0].contains(&face), "{omitted:?}");
    assert!(omitted[0].contains(directrix.as_str()), "{omitted:?}");
    assert!(charged(&synthesis.losses, "export/output.empty").is_empty());
}

#[test]
fn a_free_extrusion_of_an_uncached_directrix_leaves_the_other_free_curves() {
    let mut ir = cube();
    let mut surface = ir.geometry.surfaces[0].clone();
    surface.id = SurfaceId::mint("test:model:surface#swept").expect("valid identity");
    let swept = surface.id.clone();
    let line = ir.geometry.curves[0].clone();
    ir.geometry = cadmpeg_ir::brep::Topology::default();
    ir.geometry.surfaces.push(surface);
    ir.geometry.curves.push(line);
    let directrix = add_uncached_helix_curve(&mut ir);
    state_extrusion(&mut ir, &swept, &directrix);

    let synthesis = dropping(&ir);
    assert!(charged(&synthesis.losses, "export/output.empty").is_empty());
    let free = charged(&synthesis.losses, "iges/writer.free-geometry-omitted");
    for id in [swept.as_str(), directrix.as_str()] {
        let record = format!("free record {id} was not written");
        assert_eq!(
            free.iter()
                .filter(|message| message.starts_with(&record))
                .count(),
            1,
            "{free:?}"
        );
    }
    let read = IgesCodec
        .decode(&mut Cursor::new(synthesis.bytes), &DecodeOptions::default())
        .expect("the written file decodes");
    assert_eq!(read.ir().geometry.curves.len(), 1);
}

#[test]
fn an_unjoined_face_copies_the_last_edge_record_of_an_identity() {
    let mut ir = cube();
    let mut last = ir.geometry.edges[0].clone();
    last.tolerance = cadmpeg_ir::scalar::PositiveLength::new(0.25);
    assert_ne!(ir.geometry.edges[0].tolerance, last.tolerance);
    ir.geometry.edges.push(last.clone());
    let (unjoined, _, _) = crate::writer::unjoined::unjoined_open_shells(&ir, IgesVersion::V5_0)
        .expect("version 5.0 defines no solid");
    let copies: Vec<_> = (unjoined.geometry.edges.iter())
        .filter(|edge| {
            edge.id
                .as_str()
                .starts_with(&format!("{}:unjoined.", last.id))
        })
        .collect();
    assert_eq!(copies.len(), 1);
    assert_eq!(copies[0].tolerance, last.tolerance);
}

#[test]
fn dropping_one_face_from_a_two_face_body_keeps_the_other_face() {
    let mut ir = cube();
    let keep_two: BTreeSet<_> = ir
        .geometry
        .faces
        .iter()
        .take(2)
        .map(|face| face.id.clone())
        .collect();
    let kept_face = ir.geometry.faces[0].id.clone();
    let bad_face = ir.geometry.faces[1].id.clone();
    ir.geometry.faces.retain(|face| keep_two.contains(&face.id));
    for coedge in &mut ir.geometry.coedges {
        coedge.radial_next = coedge.id.clone();
    }
    ir.geometry.bodies[0].kind = cadmpeg_ir::topology::BodyKind::Sheet;
    let bad_surface = ir.geometry.faces[1].surface.clone();
    ir.geometry
        .surfaces
        .retain(|surface| surface.id != bad_surface);
    let synthesis = dropping(&ir);
    let omitted = charged(&synthesis.losses, "iges/writer.face-omitted");
    assert_eq!(omitted.len(), 1, "{omitted:?}");
    assert!(
        omitted[0].contains(bad_face.as_str()),
        "kept={kept_face} bad={bad_face}: {omitted:?}"
    );
    assert_eq!(synthesis.counts.get("510_face"), Some(&1));
}

#[test]
fn dropping_one_face_per_shell_in_a_two_shell_body_keeps_remaining_faces() {
    let mut ir = cube();
    let mut second_shell_faces = Vec::new();
    let region_id = ir.geometry.regions[0].id.clone();
    let first_shell = ir.geometry.shells[0].id.clone();
    let second_shell = cadmpeg_ir::ids::ShellId::mint("test:model:shell#second").unwrap();
    ir.geometry.shells.push(cadmpeg_ir::topology::Shell::new(
        second_shell.clone(),
        region_id,
    ));
    let body_id = ir.geometry.bodies[0].id.clone();
    ir.geometry.regions[0] = cadmpeg_ir::topology::Region::new(
        ir.geometry.regions[0].id.clone(),
        body_id,
        vec![first_shell, second_shell.clone()],
    );
    for face in ir.geometry.faces.iter_mut().skip(3) {
        face.shell = second_shell.clone();
        second_shell_faces.push(face.id.clone());
    }
    let bad_first = ir.geometry.faces[0].id.clone();
    let bad_second = second_shell_faces[0].clone();
    let bad_surfaces = [
        ir.geometry.faces[0].surface.clone(),
        ir.geometry.faces[3].surface.clone(),
    ];
    ir.geometry
        .surfaces
        .retain(|surface| !bad_surfaces.contains(&surface.id));
    ir.geometry.bodies[0].kind = cadmpeg_ir::topology::BodyKind::Sheet;
    let synthesis = dropping(&ir);
    let omitted = charged(&synthesis.losses, "iges/writer.face-omitted");
    assert_eq!(omitted.len(), 2, "{omitted:?}");
    assert!(
        omitted.iter().any(|m| m.contains(bad_first.as_str())),
        "{omitted:?}"
    );
    assert!(
        omitted.iter().any(|m| m.contains(bad_second.as_str())),
        "{omitted:?}"
    );
    assert_eq!(synthesis.counts.get("510_face"), Some(&4));
}

#[test]
fn a_construction_without_a_carrier_is_a_free_record() {
    let mut ir = cube();
    let construction =
        ProceduralSurfaceId::mint("test:model:procedural-surface#free").expect("valid identity");
    ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
        construction.clone(),
        ProceduralSurfaceDefinition::Unknown {
            record: None,
            cache: None,
        },
        None,
    ));
    let free = super::free_records(&ir);
    assert!(free.contains(construction.as_str()), "{free:?}");
    let body = ir.geometry.bodies[0].id.as_str();
    assert!(!free.contains(body), "{free:?}");
}
