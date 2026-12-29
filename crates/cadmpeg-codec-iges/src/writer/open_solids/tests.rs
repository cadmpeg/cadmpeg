// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::examples::{add_document_root, unit_cube};
use cadmpeg_ir::ids::CurveId;
use cadmpeg_ir::scalar::ParameterInterval;
use cadmpeg_ir::topology::{BodyKind, CoedgeUseCurve};
use cadmpeg_ir::CadIr;
use cadmpeg_test_support::losses::charged;

use crate::test_support::{decode, write_at};
use crate::IgesVersion;

fn cube() -> CadIr {
    let mut ir = unit_cube().expect("the example cube builds");
    add_document_root(&mut ir);
    ir
}

/// The cube without its last face, still stated as a solid body.
fn cube_without_a_top() -> CadIr {
    let mut ir = cube();
    let top = ir.geometry.faces[5].id.clone();
    cadmpeg_ir::codec::write::leave_out(&mut ir.geometry, |face| face.id == top, |_| false);
    assert_eq!(ir.geometry.bodies[0].kind, BodyKind::Solid);
    ir
}

#[test]
fn a_solid_that_does_not_close_keeps_all_its_faces_in_a_sheet_body() {
    let ir = cube_without_a_top();
    let body = ir.geometry.bodies[0].id.as_str();
    for version in [IgesVersion::V5_1, IgesVersion::V5_2, IgesVersion::V5_3] {
        let (report, bytes) = write_at(&ir, version);
        let open = charged(&report.losses, "iges/writer.solid-open");
        assert!(matches!(&open[..], [one] if one.contains(body)), "{open:?}");
        assert!(charged(&report.losses, "iges/writer.face-omitted").is_empty());
        let read = decode(bytes);
        let geometry = &read.ir().geometry;
        assert_eq!(geometry.faces.len(), 5, "{version:?}");
        assert!(geometry
            .bodies
            .iter()
            .all(|body| body.kind == BodyKind::Sheet));
    }
    let (closed, _) = write_at(&cube(), IgesVersion::V5_3);
    assert!(charged(&closed.losses, "iges/writer.solid-open").is_empty());
}

#[test]
fn a_coedge_with_its_own_curve_is_written_on_the_curve_of_its_edge() {
    let mut ir = cube();
    let edge = ir.geometry.coedges[0].edge.clone();
    let edge = (ir.geometry.edges.iter())
        .find(|stated| stated.id == edge)
        .expect("the coedge names an edge of the cube");
    let shared = edge.curve().expect("the edge has a curve").clone();
    let range = edge.param_range().expect("the edge has a range").get();
    let mut own = (ir.geometry.curves.iter())
        .find(|curve| curve.id == shared)
        .expect("the edge names a curve of the cube")
        .clone();
    own.id = CurveId::mint("test:model:curve#own").expect("the id is valid");
    ir.geometry.coedges[0].use_curve = Some(CoedgeUseCurve {
        curve: own.id.clone(),
        parameter_range: ParameterInterval::new(range).expect("the range is ordered"),
    });
    ir.geometry.curves.push(own);
    let coedge = ir.geometry.coedges[0].id.as_str();
    for version in [IgesVersion::V5_0, IgesVersion::V5_3] {
        let (report, bytes) = write_at(&ir, version);
        let omitted = charged(&report.losses, "iges/writer.coedge-curve-omitted");
        assert!(
            matches!(&omitted[..], [one] if one.contains(coedge)),
            "{omitted:?}"
        );
        assert!(charged(&report.losses, "iges/writer.face-omitted").is_empty());
        let read = decode(bytes);
        let geometry = &read.ir().geometry;
        assert_eq!(geometry.faces.len(), 6, "{version:?}");
        let shared_only = decode(write_at(&cube(), version).1);
        assert_eq!(
            geometry.curves.len(),
            shared_only.ir().geometry.curves.len(),
            "{version:?}"
        );
    }
}
