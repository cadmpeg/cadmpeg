// SPDX-License-Identifier: Apache-2.0
//! Which records each part of a document with sheets and solids holds.

use super::without_sheets;
use crate::test_support::test_solids_and_structure::{
    explicit_open_shell_file, explicit_tetrahedron_solid_file,
};
use crate::test_support::{beside, decode, with_desktop_context};
use crate::IgesVersion;
use cadmpeg_ir::examples::unit_cube;
use cadmpeg_ir::ids::PointId;
use cadmpeg_ir::topology::BodyKind;
use cadmpeg_ir::CadIr;

fn parts(ir: &CadIr, version: IgesVersion) -> Option<[CadIr; 2]> {
    with_desktop_context(|ctx| without_sheets(ctx, ir, version).expect("the records are read"))
}

/// The square sheet beside the cube.
fn sheet_and_cube() -> CadIr {
    beside(
        decode(explicit_open_shell_file()).ir().clone(),
        unit_cube().expect("the cube"),
    )
}

#[test]
fn each_part_holds_the_records_of_its_bodies() {
    let ir = sheet_and_cube();
    for version in [IgesVersion::V5_1, IgesVersion::V5_2] {
        let [rest, sheets] = parts(&ir, version).expect("two parts");
        assert_eq!(sheets.geometry.bodies.len(), 1, "{version:?}");
        assert_eq!(sheets.geometry.bodies[0].kind, BodyKind::Sheet);
        assert_eq!(sheets.geometry.faces.len(), 1, "{version:?}");
        assert_eq!(sheets.geometry.surfaces.len(), 1, "{version:?}");
        assert_eq!(sheets.geometry.edges.len(), 4, "{version:?}");
        assert_eq!(sheets.geometry.vertices.len(), 4, "{version:?}");
        assert_eq!(sheets.geometry.points.len(), 4, "{version:?}");
        assert!(rest
            .geometry
            .bodies
            .iter()
            .all(|body| body.kind != BodyKind::Sheet));
        assert_eq!(rest.geometry.faces.len(), 6, "{version:?}");
        assert_eq!(rest.geometry.edges.len(), 12, "{version:?}");
    }
}

#[test]
fn a_record_that_no_body_uses_stays_out_of_the_sheet_part() {
    let mut ir = sheet_and_cube();
    let mut free = ir.geometry.points[0].clone();
    free.id = PointId::mint("test:model:point#free").expect("identity grammar");
    let id = free.id.clone();
    ir.geometry.points.push(free);
    ir.finalize();
    let [rest, sheets] = parts(&ir, IgesVersion::V5_1).expect("two parts");
    let holds = |part: &CadIr| part.geometry.points.iter().any(|point| point.id == id);
    assert!(holds(&rest));
    assert!(!holds(&sheets));
}

#[test]
fn a_support_that_both_kinds_of_body_use_is_in_both_parts() {
    let mut ir = sheet_and_cube();
    let [rest, _] = parts(&ir, IgesVersion::V5_1).expect("two parts");
    let shared = rest.geometry.faces[0].surface.clone();
    let solid_faces = rest
        .geometry
        .faces
        .iter()
        .map(|face| face.id.clone())
        .collect::<Vec<_>>();
    let sheet_face = ir
        .geometry
        .faces
        .iter_mut()
        .find(|face| !solid_faces.contains(&face.id))
        .expect("the sheet face");
    sheet_face.surface = shared.clone();
    for part in parts(&ir, IgesVersion::V5_1).expect("two parts") {
        assert!(part
            .geometry
            .surfaces
            .iter()
            .any(|surface| surface.id == shared));
    }
}

#[test]
fn a_document_that_one_form_holds_is_not_divided() {
    let both = sheet_and_cube();
    for version in [IgesVersion::V4_0, IgesVersion::V5_0, IgesVersion::V5_3] {
        assert!(parts(&both, version).is_none(), "{version:?}");
    }
    for bytes in [
        explicit_open_shell_file(),
        explicit_tetrahedron_solid_file(),
    ] {
        assert!(parts(decode(bytes).ir(), IgesVersion::V5_1).is_none());
    }
}
