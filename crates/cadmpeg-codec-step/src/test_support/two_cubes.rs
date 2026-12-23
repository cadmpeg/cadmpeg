// SPDX-License-Identifier: Apache-2.0
//! A unit cube with a second cube beside it.

use cadmpeg_ir::examples::unit_cube;
use cadmpeg_ir::topology::BodyKind;
use cadmpeg_ir::CadIr;
use cadmpeg_test_support::polyhedron::{box_faces, polyhedron};

/// Adds a cube of side 3 to `ir`, with its least corner at x = 20.
#[track_caller]
pub(crate) fn append_second_cube(ir: &mut CadIr) {
    let second = polyhedron(
        &[
            [20.0, 0.0, 0.0],
            [23.0, 0.0, 0.0],
            [23.0, 3.0, 0.0],
            [20.0, 3.0, 0.0],
            [20.0, 0.0, 3.0],
            [23.0, 0.0, 3.0],
            [23.0, 3.0, 3.0],
            [20.0, 3.0, 3.0],
        ],
        &box_faces([0, 1, 2, 3, 4, 5, 6, 7])
            .iter()
            .map(<[usize; 4]>::as_slice)
            .collect::<Vec<_>>(),
    )
    .expect("second cube");
    ir.geometry.bodies.extend(second.geometry.bodies);
    ir.geometry.regions.extend(second.geometry.regions);
    ir.geometry.shells.extend(second.geometry.shells);
    ir.geometry.faces.extend(second.geometry.faces);
    ir.geometry.loops.extend(second.geometry.loops);
    ir.geometry.coedges.extend(second.geometry.coedges);
    ir.geometry.edges.extend(second.geometry.edges);
    ir.geometry.vertices.extend(second.geometry.vertices);
    ir.geometry.points.extend(second.geometry.points);
    ir.geometry.curves.extend(second.geometry.curves);
    ir.geometry.surfaces.extend(second.geometry.surfaces);
}

/// A unit cube named `first` and a cube of side 3 named `second` beside it, in
/// a document that states no product structure. The second is a sheet body
/// with `sheet`.
#[track_caller]
pub(crate) fn named_two_cubes(sheet: bool) -> CadIr {
    let mut ir = unit_cube().expect("unit cube");
    append_second_cube(&mut ir);
    ir.geometry.bodies[0].name = Some("first".to_owned());
    ir.geometry.bodies[1].name = Some("second".to_owned());
    if sheet {
        ir.geometry.bodies[1].kind = BodyKind::Sheet;
    }
    ir
}
