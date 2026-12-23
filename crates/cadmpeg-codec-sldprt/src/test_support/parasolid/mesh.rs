// SPDX-License-Identifier: Apache-2.0
//! Synthetic mesh-support ownership graphs.

use cadmpeg_parasolid::test_support::sequence::{node_with_program, sequence_of, F, NULL_REAL};

pub(crate) fn mesh_body_sequence(body_count: u16, faces_per_body: u16) -> Vec<u8> {
    use F::{B, C, I, P, R};
    let mut nodes = Vec::new();
    for body in 0..body_count {
        let base = body * 40;
        nodes.push((
            12,
            base + 2,
            vec![
                I(30),
                P(1),
                P(1),
                P(1),
                P(1),
                P(1),
                P(1),
                R(1000.0),
                R(1.0e-8),
                P(1),
                P(1),
                P(1),
                B(1),
                P(1),
                B(1),
                B(0),
                P(base + 4),
                P(1),
                P(1),
                P(1),
                P(base + 3),
                P(1),
                P(1),
            ],
        ));
        nodes.push((
            13,
            base + 4,
            vec![
                I(3),
                P(1),
                P(base + 2),
                P(1),
                P(base + 5),
                P(1),
                P(1),
                P(base + 3),
                P(1),
            ],
        ));
        for face in 0..faces_per_body {
            nodes.push((
                14,
                base + 5 + face,
                vec![
                    I(u32::from(4 + face)),
                    P(1),
                    R(NULL_REAL),
                    P(1),
                    P(1),
                    P(1),
                    P(base + 4),
                    P(base + 20 + face),
                    C(b'+'),
                    P(1),
                    P(1),
                    P(1),
                    P(1),
                    P(1),
                ],
            ));
        }
    }
    let (mut stream, _) = sequence_of(&nodes);
    stream.truncate(stream.len() - 4);
    let mut program = vec![13, 4];
    program.extend(b"MESH");
    program.push(4);
    program.extend(b"Mesh");
    for (name, pointer, data_type) in [
        ("node_id", 0u16, b'd'),
        ("attributes_features", 1019, 0),
        ("owner", 1007, 0),
        ("next", 1006, 0),
        ("previous", 1006, 0),
        ("geometric_owner", 141, 0),
        ("sense", 0, b'c'),
        ("mesh_box", 0, b'b'),
        ("transform", 100, 0),
        ("rcv_key", 1041, 0),
        ("rcv_index", 0, b'd'),
        ("psm_imesh", 189, 0),
        ("pff_imesh", 188, 0),
    ] {
        program.push(u8::try_from(name.len()).unwrap());
        program.extend(name.as_bytes());
        program.extend(pointer.to_be_bytes());
        program.extend(1u16.to_be_bytes());
        if pointer == 0 {
            program.extend([1, data_type]);
        }
    }
    let mut first = true;
    for body in 0..body_count {
        for face in 0..faces_per_body {
            let base = body * 40;
            node_with_program(
                &mut stream,
                201,
                if first { &program } else { &[] },
                base + 20 + face,
                &[
                    I(u32::from(20 + face)),
                    P(1),
                    P(base + 5 + face),
                    P(1),
                    P(1),
                    P(1),
                    C(b'+'),
                    R(0.0),
                    R(1.0),
                    R(0.0),
                    R(1.0),
                    R(0.0),
                    R(1.0),
                    P(1),
                    P(1),
                    I(1),
                    P(1),
                    P(1),
                ],
            );
            first = false;
        }
    }
    stream.extend([0, 1, 0, 1]);
    stream
}

/// A one-face closed tetrahedron model built with [`cadmpeg_ir::geometry::sampled::PolygonalSurface`]
/// encoded as an embedded Parasolid `MESH` (201) + `PSM_MESH` (189) transmit stream.
pub(crate) fn decoded_mesh_tetrahedron_stream() -> Vec<u8> {
    use cadmpeg_ir::geometry::sampled::PolygonalSurface;
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::tessellation::{
        Meshed, ShadedVertex, Tessellation, TessellationId, TessellationMesh,
    };
    use cadmpeg_ir::topology::{FaceLoops, Shell};
    use cadmpeg_parasolid::xt::encode::{write_transmit_stream, SchemaDiscriminant};

    let mut ir = cadmpeg_ir::examples::unit_cube().expect("example cube");
    let model = &mut ir.geometry;
    let body_id = model.bodies[0].id.clone();
    model.faces.truncate(1);
    let face = &mut model.faces[0];
    let face_id = face.id.clone();
    face.loops = FaceLoops::unspecified(Vec::new());
    let surface_id = face.surface.clone();
    let shell = &model.shells[0];
    model.shells = vec![Shell::new(shell.id.clone(), shell.region.clone())];
    model.loops.clear();
    model.coedges.clear();
    model.edges.clear();
    model.vertices.clear();
    model.points.clear();
    model.curves.clear();
    model.pcurves.clear();
    model.surfaces.retain(|surface| surface.id == surface_id);

    let vertices = vec![
        Point3::new(0.0, 0.0, 0.0),
        Point3::new(10.0, 0.0, 0.0),
        Point3::new(0.0, 10.0, 0.0),
        Point3::new(0.0, 0.0, 10.0),
    ];
    let triangles = vec![[0, 2, 1], [0, 1, 3], [1, 2, 3], [2, 0, 3]];
    model.surfaces[0].geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Polygonal(
        PolygonalSurface::new(vertices.clone(), triangles.clone(), 0.01)
            .expect("polygonal tetrahedron"),
    ));
    let shaded_vertices = vertices
        .into_iter()
        .map(|position| ShadedVertex {
            position,
            normal: Vector3::new(0.0, 0.0, 1.0),
        })
        .collect();
    let tessellation = Tessellation::new(
        TessellationId::mint("test:model:tessellation#tetrahedron").expect("tessellation id"),
        TessellationMesh::ShadedList {
            vertices: shaded_vertices,
            triangles,
        },
        Vec::new(),
    )
    .expect("shaded tessellation")
    .with_of(Meshed::Body {
        body: body_id,
        faces: vec![face_id],
    });
    ir.model.tessellations.push(tessellation);
    write_transmit_stream(
        &ir,
        &crate::writer::emitter_profile(SchemaDiscriminant::SchSw33103, 0.001),
    )
    .expect("encode mesh transmit stream")
}

/// Split [`decoded_mesh_tetrahedron_stream`] into `(transmit, mesh_file)` where
/// the `MESH` (201) record receives its `PSM_MESH` (189) from the following
/// `: MESH FILE` stream via `rcv_index = 1`.
pub(crate) fn received_mesh_tetrahedron_pair() -> (Vec<u8>, Vec<u8>) {
    use cadmpeg_parasolid::records::PrimaryRecords;

    const PSM_TYPES: std::ops::RangeInclusive<u16> = 189..=193;
    let stream = decoded_mesh_tetrahedron_stream();
    let records = PrimaryRecords::read(&stream)
        .expect("embedded mesh stream parses")
        .expect("framed embedded mesh stream");
    let first_start = records
        .nodes()
        .next()
        .expect("at least one node")
        .range()
        .start;
    let psm = records
        .nodes()
        .find(|node| node.kind() == 189)
        .expect("PSM_MESH node")
        .index();

    let mut transmit = stream[..first_start].to_vec();
    let mut max_index = 0_u32;
    for node in records.nodes() {
        max_index = max_index.max(node.index());
        if PSM_TYPES.contains(&node.kind()) {
            continue;
        }
        let range = node.range();
        let mut raw = stream[range.clone()].to_vec();
        if node.kind() == 201 {
            let rcv_range = node.field_range("rcv_index").expect("MESH rcv_index");
            let psm_range = node.field_range("psm_imesh").expect("MESH psm_imesh");
            raw[rcv_range.start - range.start..rcv_range.end - range.start]
                .copy_from_slice(&1_u32.to_be_bytes());
            assert_eq!(psm_range.len(), 2, "compact psm_imesh pointer");
            raw[psm_range.start - range.start..psm_range.end - range.start]
                .copy_from_slice(&[0x00, 0x01]);
        }
        transmit.extend_from_slice(&raw);
    }
    transmit.extend_from_slice(&[0, 1, 0, 1]);

    let description = b": MESH FILE created by modeller version 3301255";
    let schema = b"SCH_3301255_33001_13006";
    let mut mesh_file = b"PS".to_vec();
    mesh_file.extend_from_slice(&u32::try_from(description.len()).unwrap().to_be_bytes());
    mesh_file.extend_from_slice(description);
    mesh_file.extend_from_slice(&u32::try_from(schema.len()).unwrap().to_be_bytes());
    mesh_file.extend_from_slice(schema);
    mesh_file.extend_from_slice(&201_u16.to_be_bytes());
    mesh_file.extend_from_slice(&0_u32.to_be_bytes());
    let block = max_index + 1;
    mesh_file.extend_from_slice(&74_u16.to_be_bytes());
    mesh_file.push(0xff);
    mesh_file.extend_from_slice(&1_u32.to_be_bytes());
    cadmpeg_parasolid::pointer::write(&mut mesh_file, block).expect("block index fits");
    mesh_file.extend_from_slice(&1_u32.to_be_bytes());
    cadmpeg_parasolid::pointer::write(&mut mesh_file, 1).expect("null pointer");
    cadmpeg_parasolid::pointer::write(&mut mesh_file, psm).expect("psm pointer");
    for node in records
        .nodes()
        .filter(|node| PSM_TYPES.contains(&node.kind()))
    {
        mesh_file.extend_from_slice(&stream[node.range()]);
    }
    mesh_file.extend_from_slice(&[0, 1, 0, 1]);
    (transmit, mesh_file)
}
