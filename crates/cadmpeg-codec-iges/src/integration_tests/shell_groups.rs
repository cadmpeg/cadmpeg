// SPDX-License-Identifier: Apache-2.0
//! A sheet shell that loses the face joining its other faces, written as one
//! shell for each joined group and read back as valid sheet bodies.

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::geometry::{PlacedSurface, SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::BodyKind;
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
    let middle = ir.geometry.faces[1].surface.clone();
    let surface = ir
        .geometry
        .surfaces
        .iter_mut()
        .find(|surface| surface.id == middle)
        .expect("the middle surface");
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
