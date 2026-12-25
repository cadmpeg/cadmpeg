// SPDX-License-Identifier: Apache-2.0
//! A sheet shell that loses the face joining its other faces, and a hollow
//! solid that loses a face, written as one shell for each part that holds
//! together and read back as valid sheet bodies.

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::geometry::{PlacedSurface, SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::ids::ShellId;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::{BodyKind, Region, Shell};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;
use cadmpeg_test_support::polyhedron::polyhedron;

use crate::loss::IgesLossCode;
use crate::test_support::plan_at;
use crate::{IgesCodec, IgesVersion};

/// A sheet of three unit squares A, B and C in a row on `z = 0`. B shares an
/// edge with A and one with C; A and C share nothing. B lies on its plane
/// under a uniform scale about the origin, which keeps the plane `z = 0`;
/// the writer writes no face on that placed surface, so it drops B.
fn strip() -> CadIr {
    let mut ir = polyhedron(
        &[
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [2.0, 0.0, 0.0],
            [3.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [1.0, 1.0, 0.0],
            [2.0, 1.0, 0.0],
            [3.0, 1.0, 0.0],
        ],
        &[&[0, 1, 5, 4], &[1, 2, 6, 5], &[2, 3, 7, 6]],
    )
    .expect("a strip of squares");
    ir.geometry.bodies[0].kind = BodyKind::Sheet;
    scale_surface_of(&mut ir, 1);
    ir
}

/// Puts the face `face` on a copy of its plane under a uniform scale about the
/// origin. The writer writes no face on that placed surface, so it drops it.
fn scale_surface_of(ir: &mut CadIr, face: usize) {
    let scaled = ir.geometry.faces[face].surface.clone();
    let surface = ir
        .geometry
        .surfaces
        .iter_mut()
        .find(|surface| surface.id == scaled)
        .expect("the surface of the face");
    let SurfaceGeometry::Solved(basis) = &surface.geometry else {
        panic!("a solved plane");
    };
    let scale = Transform::affine([
        [2.0, 0.0, 0.0, 0.0],
        [0.0, 2.0, 0.0, 0.0],
        [0.0, 0.0, 2.0, 0.0],
    ])
    .expect("a similarity");
    surface.geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Transformed(
        PlacedSurface::try_new(Box::new(basis.clone()), scale).expect("a placed plane"),
    ));
}

/// The corners of the cube from `low` to `high` along each axis.
fn cube_corners(low: f64, high: f64) -> [[f64; 3]; 8] {
    [
        [low, low, low],
        [high, low, low],
        [high, high, low],
        [low, high, low],
        [low, low, high],
        [high, low, high],
        [high, high, high],
        [low, high, high],
    ]
}

/// Moves the faces from `first` on to a second shell of the one region.
fn split_shell(ir: &mut CadIr, first: usize) {
    let kept = ir.geometry.shells[0].id.clone();
    let added = ShellId::try_from("test:brep:shell#second".to_owned()).expect("a shell id");
    let region = &mut ir.geometry.regions[0];
    *region = Region::new(
        region.id.clone(),
        region.body.clone(),
        vec![kept, added.clone()],
    );
    let shell = Shell::new(added.clone(), region.id.clone());
    ir.geometry.shells.push(shell);
    for face in &mut ir.geometry.faces[first..] {
        face.shell = added.clone();
    }
}

/// A cube of side 4 about the origin with a cubic cavity of side 2, whose
/// faces are the second shell of the one region.
fn hollow_cube() -> CadIr {
    let corners = [cube_corners(-2.0, 2.0), cube_corners(-1.0, 1.0)].concat();
    let mut ir = polyhedron(
        &corners,
        &[
            &[0, 3, 2, 1],
            &[4, 5, 6, 7],
            &[0, 1, 5, 4],
            &[1, 2, 6, 5],
            &[2, 3, 7, 6],
            &[3, 0, 4, 7],
            &[8, 9, 10, 11],
            &[12, 15, 14, 13],
            &[8, 12, 13, 9],
            &[9, 13, 14, 10],
            &[10, 14, 15, 11],
            &[11, 15, 12, 8],
        ],
    )
    .expect("a hollow cube");
    split_shell(&mut ir, 6);
    ir
}

fn count(losses: &[LossNote], code: IgesLossCode) -> usize {
    losses
        .iter()
        .filter(|loss| loss.code == code.kind())
        .count()
}

#[test]
fn a_shell_that_loses_its_joining_face_is_written_as_one_shell_per_group() {
    let ir = strip();
    let plan = plan_at(IgesVersion::V5_3, &ir, None).expect("plan the strip");
    let mut output = Vec::new();
    let report = plan.write_to(&mut output).expect("write the strip");
    assert_eq!(
        count(&report.losses, IgesLossCode::WriterFaceOmitted),
        1,
        "{:?}",
        report.losses
    );
    assert_eq!(
        count(&report.losses, IgesLossCode::WriterShellSplit),
        1,
        "{:?}",
        report.losses
    );
    let decoded = IgesCodec
        .decode(&mut Cursor::new(output), &DecodeOptions::default())
        .expect("decode the written strip");
    let validation =
        cadmpeg_ir::validate_neutral(decoded.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "{validation:#?}");
    let bodies = &decoded.ir().geometry.bodies;
    assert_eq!(bodies.len(), 2);
    assert!(bodies.iter().all(|body| body.kind == BodyKind::Sheet));
    assert_eq!(decoded.ir().geometry.faces.len(), 2);
}

#[test]
fn a_hollow_solid_that_loses_a_face_is_written_as_one_shell_for_each_of_its_shells() {
    let mut ir = hollow_cube();
    let whole = plan_at(IgesVersion::V5_3, &ir, None)
        .expect("plan the hollow cube")
        .write_to(&mut Vec::new())
        .expect("write the hollow cube");
    assert_eq!(count(&whole.losses, IgesLossCode::WriterShellSplit), 0);

    scale_surface_of(&mut ir, 1);
    let plan = plan_at(IgesVersion::V5_3, &ir, None).expect("plan the open cube");
    let mut output = Vec::new();
    let report = plan.write_to(&mut output).expect("write the open cube");
    for (code, expected) in [
        (IgesLossCode::WriterFaceOmitted, 1),
        (IgesLossCode::WriterShellSplit, 1),
        (IgesLossCode::WriterBodyOmitted, 0),
    ] {
        assert_eq!(count(&report.losses, code), expected, "{:?}", report.losses);
    }
    let decoded = IgesCodec
        .decode(&mut Cursor::new(output), &DecodeOptions::default())
        .expect("decode the written cube");
    let validation =
        cadmpeg_ir::validate_neutral(decoded.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "{validation:#?}");
    let geometry = &decoded.ir().geometry;
    assert_eq!(geometry.bodies.len(), 2);
    assert!(geometry
        .bodies
        .iter()
        .all(|body| body.kind == BodyKind::Sheet));
    let mut faces = geometry
        .shells
        .iter()
        .map(|shell| geometry.stated_shell_faces(&shell.id).count())
        .collect::<Vec<_>>();
    faces.sort_unstable();
    assert_eq!(faces, [5, 6]);
}

#[test]
fn shells_of_one_sheet_that_share_an_edge_are_written_as_one_shell() {
    // Two squares that meet along one edge, each in a shell of its own.
    let mut ir = polyhedron(
        &[
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [1.0, 1.0, 0.0],
            [0.0, 1.0, 0.0],
            [1.0, 0.0, 1.0],
            [1.0, 1.0, 1.0],
        ],
        &[&[0, 1, 2, 3], &[1, 4, 5, 2]],
    )
    .expect("two squares");
    ir.geometry.bodies[0].kind = BodyKind::Sheet;
    split_shell(&mut ir, 1);
    let plan = plan_at(IgesVersion::V5_3, &ir, None).expect("plan the squares");
    let mut output = Vec::new();
    let report = plan.write_to(&mut output).expect("write the squares");
    assert_eq!(
        count(&report.losses, IgesLossCode::WriterShellSplit),
        1,
        "{:?}",
        report.losses
    );
    let decoded = IgesCodec
        .decode(&mut Cursor::new(output), &DecodeOptions::default())
        .expect("decode the written squares");
    let geometry = &decoded.ir().geometry;
    assert_eq!(geometry.bodies.len(), 1);
    assert_eq!(geometry.faces.len(), 2);
}
