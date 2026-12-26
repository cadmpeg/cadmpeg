// SPDX-License-Identifier: Apache-2.0
//! Mesh files written and read back through the public codecs.

use std::io::Cursor;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::products::{ExternalDocument, Occurrence, ProductDefinition, Storage};
use cadmpeg_ir::topology::BodyKind;
use cadmpeg_ir::{CadIr, Codec, DecodeOptions};

use crate::loss::MeshLossCode;
use crate::{ColladaCodec, GltfCodec, ObjCodec, OffCodec, PlyCodec, StlCodec, ThreeMfCodec};

const CUBE_OFF: &str = "OFF\n8 6 0\n0 0 0\n10 0 0\n10 10 0\n0 10 0\n0 0 10\n10 0 10\n10 10 10\n0 10 10\n4 0 3 2 1\n4 4 5 6 7\n4 0 1 5 4\n4 1 2 6 5\n4 2 3 7 6\n4 3 0 4 7\n";

fn decode(codec: &dyn Codec, bytes: &[u8]) -> CadIr {
    codec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode mesh file")
        .into_parts()
        .0
}

fn write(codec: &dyn Encoder, ir: &CadIr) -> Vec<u8> {
    let mut bytes = Vec::new();
    codec
        .plan(EncodeInput::new(ir, None))
        .and_then(|plan| plan.write_to(&mut bytes))
        .expect("write mesh file");
    bytes
}

fn volume(ir: &CadIr) -> f64 {
    let mut volume = 0.0;
    for tessellation in &ir.model.tessellations {
        let points: Vec<Point3> = tessellation
            .vertices()
            .into_iter()
            .map(cadmpeg_ir::units::FinitePoint3::get)
            .collect();
        for corners in tessellation.triangles() {
            let [a, b, c] = corners.map(|at| {
                let point = points[usize::try_from(at).expect("index")];
                cadmpeg_ir::math::Vector3::new(point.x, point.y, point.z)
            });
            volume += a.dot(b.cross(c)) / 6.0;
        }
    }
    volume
}

fn faceted(ir: &CadIr) -> CadIr {
    let arena = DecodeArena::new();
    let ctx = DecodeContext::for_loaded_input(&arena, &DecodePolicy::default(), 1024)
        .expect("admit input");
    crate::faceted(&ctx, ir.clone()).expect("facet mesh")
}

#[test]
fn each_written_format_keeps_the_solid() {
    let cube = decode(&OffCodec, CUBE_OFF.as_bytes());
    assert!((volume(&cube) - 1000.0).abs() < 1.0e-9);
    let pairs: [(&dyn Codec, &dyn Encoder); 5] = [
        (&StlCodec, &StlCodec),
        (&ObjCodec, &ObjCodec),
        (&ThreeMfCodec, &ThreeMfCodec),
        (&PlyCodec, &PlyCodec),
        (&OffCodec, &OffCodec),
    ];
    for (reader, writer) in pairs {
        let read = decode(reader, &write(writer, &cube));
        assert!(
            (volume(&read) - 1000.0).abs() < 1.0e-3,
            "{}: {}",
            writer.id(),
            volume(&read)
        );
        assert_eq!(read.model.tessellations[0].triangles().len(), 12);
        assert_eq!(read.model.tessellations[0].vertices().len(), 8);
    }
}

#[test]
fn a_closed_mesh_is_a_solid_of_plane_faces() {
    let solid = faceted(&decode(&OffCodec, CUBE_OFF.as_bytes()));
    assert_eq!(solid.geometry.bodies.len(), 1);
    assert_eq!(solid.geometry.bodies[0].kind, BodyKind::Solid);
    assert_eq!(solid.geometry.faces.len(), 12);
    assert_eq!(solid.geometry.edges.len(), 18);
    let mesh = decode(&StlCodec, &write(&StlCodec, &solid));
    assert!((volume(&mesh) - 1000.0).abs() < 1.0e-3);
}

#[test]
fn an_open_mesh_is_a_sheet() {
    let open = CUBE_OFF
        .replace("8 6 0", "8 5 0")
        .replace("4 3 0 4 7\n", "");
    let sheet = faceted(&decode(&OffCodec, open.as_bytes()));
    assert_eq!(sheet.geometry.bodies.len(), 1);
    assert_eq!(sheet.geometry.bodies[0].kind, BodyKind::Sheet);
    assert_eq!(sheet.geometry.faces.len(), 10);
}

#[test]
fn an_ascii_stl_file_reads() {
    let text = "solid s\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 1 0 0\nvertex 0 1 0\nendloop\nendfacet\nendsolid s\n";
    let ir = decode(&StlCodec, text.as_bytes());
    assert_eq!(ir.model.tessellations[0].triangles(), vec![[0, 1, 2]]);
}

#[test]
fn a_gltf_scene_is_read_z_up_in_millimetres() {
    let text = r#"{"asset":{"version":"2.0"},"scene":0,"scenes":[{"nodes":[0]}],"nodes":[{"mesh":0,"translation":[0,1,0]}],"meshes":[{"primitives":[{"attributes":{"POSITION":0}}]}],"accessors":[{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"}],"bufferViews":[{"buffer":0,"byteLength":36}],"buffers":[{"byteLength":36,"uri":"data:application/octet-stream;base64,AAAAAAAAAAAAAAAAAACAPwAAAAAAAAAAAAAAAAAAgD8AAAAA"}]}"#;
    let ir = decode(&GltfCodec, text.as_bytes());
    let points: Vec<Point3> = ir.model.tessellations[0]
        .vertices()
        .into_iter()
        .map(cadmpeg_ir::units::FinitePoint3::get)
        .collect();
    assert_eq!(points[0], Point3::new(0.0, 0.0, 1000.0));
    assert_eq!(points[1], Point3::new(1000.0, 0.0, 1000.0));
    assert_eq!(points[2], Point3::new(0.0, 0.0, 2000.0));
}

#[test]
fn a_collada_scene_applies_its_unit_and_up_axis() {
    let text = r##"<?xml version="1.0"?><COLLADA xmlns="http://www.collada.org/2005/11/COLLADASchema" version="1.4.1"><asset><unit name="centimeter" meter="0.01"/><up_axis>Z_UP</up_axis></asset><library_geometries><geometry id="g"><mesh><source id="p"><float_array id="pa" count="9">0 0 0 1 0 0 0 1 0</float_array><technique_common><accessor source="#pa" count="3" stride="3"/></technique_common></source><vertices id="v"><input semantic="POSITION" source="#p"/></vertices><triangles count="1"><input semantic="VERTEX" source="#v" offset="0"/><p>0 1 2</p></triangles></mesh></geometry></library_geometries><library_visual_scenes><visual_scene id="s"><node><instance_geometry url="#g"/></node></visual_scene></library_visual_scenes><scene><instance_visual_scene url="#s"/></scene></COLLADA>"##;
    let ir = decode(&ColladaCodec, text.as_bytes());
    let points: Vec<Point3> = ir.model.tessellations[0]
        .vertices()
        .into_iter()
        .map(cadmpeg_ir::units::FinitePoint3::get)
        .collect();
    assert_eq!(points[1], Point3::new(10.0, 0.0, 0.0));
}

#[test]
fn damaged_files_are_refused() {
    let codecs: [(&dyn Codec, &[u8]); 5] = [
        (&StlCodec, b"solid x\nfacet"),
        (&PlyCodec, b"ply\nformat ascii 1.0\nelement vertex 3\n"),
        (&OffCodec, b"OFF\n3 1 0\n0 0"),
        (&GltfCodec, b"glTF\x02\0\0\0\xff\xff\xff\xff"),
        (&ThreeMfCodec, b"PK\x03\x04"),
    ];
    for (codec, bytes) in codecs {
        let read = codec.decode(&mut Cursor::new(bytes), &DecodeOptions::default());
        let empty = read.map_or(true, |read| read.ir().model.tessellations.is_empty());
        assert!(empty, "{}", codec.id());
    }
}

fn read_reports(codec: &dyn Codec, text: &str, code: MeshLossCode) -> bool {
    let read = codec
        .decode(&mut Cursor::new(text.as_bytes()), &DecodeOptions::default())
        .expect("decode mesh file");
    let losses = &read.report().losses;
    losses.iter().any(|loss| loss.code == code.note("").code)
}

fn write_reports(ir: &CadIr, code: MeshLossCode) -> bool {
    let arena = DecodeArena::new();
    let ctx = DecodeContext::for_loaded_input(&arena, &DecodePolicy::default(), 1024)
        .expect("admit input");
    let written = crate::collect::collect(&ctx, ir).expect("collect the shown meshes");
    let losses = &written.losses;
    losses.iter().any(|loss| loss.code == code.note("").code)
}

#[test]
fn a_reader_reports_what_a_mesh_file_does_not_carry_over() {
    assert!(read_reports(
        &OffCodec,
        CUBE_OFF,
        MeshLossCode::SourceUnitAssumed
    ));
    let plain = "v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n";
    let painted = format!("usemtl red\n{plain}");
    let broken = format!("{plain}f 1 2 99\n");
    for (text, material, facet) in [
        (plain, false, false),
        (painted.as_str(), true, false),
        (broken.as_str(), false, true),
    ] {
        let reports = |code| read_reports(&ObjCodec, text, code);
        assert_eq!(reports(MeshLossCode::SourceMaterialOmitted), material);
        assert_eq!(reports(MeshLossCode::SourceFacetSkipped), facet);
    }
}

#[test]
fn a_face_without_a_surface_leaves_a_reported_hole() {
    let mut solid = faceted(&decode(&OffCodec, CUBE_OFF.as_bytes()));
    assert!(!write_reports(&solid, MeshLossCode::WriterFaceUnmeshed));
    assert!(!write_reports(&solid, MeshLossCode::WriterMeshOpen));
    solid.model.tessellations.clear();
    solid.geometry.surfaces[0].geometry =
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None });
    assert!(write_reports(&solid, MeshLossCode::WriterFaceUnmeshed));
    assert!(write_reports(&solid, MeshLossCode::WriterMeshOpen));
}

#[test]
fn an_assembly_that_contains_itself_is_written_without_placements() {
    let definition = |name: &str| {
        ProductDefinitionId::mint(format!("test:model:product-definition#{name}"))
            .expect("a definition id")
    };
    let occurrence = |name: &str| {
        OccurrenceId::mint(format!("test:model:occurrence#{name}")).expect("an occurrence id")
    };
    let mut ir = faceted(&decode(&OffCodec, CUBE_OFF.as_bytes()));
    let mut root = ProductDefinition::root(definition("root"), ExternalDocument::default());
    root.occurrences = vec![occurrence("part")];
    let mut part = ProductDefinition::new(definition("part"), Storage::Embedded);
    part.occurrences = vec![occurrence("itself")];
    ir.model.product_definitions = vec![root, part];
    ir.model.occurrences = vec![
        Occurrence::new(occurrence("part"), definition("part"), None),
        Occurrence::new(occurrence("itself"), definition("part"), None),
    ];
    assert!(write_reports(&ir, MeshLossCode::WriterPlacementUnresolved));
}
