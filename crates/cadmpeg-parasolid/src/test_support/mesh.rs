// SPDX-License-Identifier: Apache-2.0
//! Models with polygonal faces and transmit streams with MESH records.

use super::{FixtureError, Stated};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::tessellation::{
    Meshed, ShadedVertex, Tessellation, TessellationId, TessellationMesh,
};
use cadmpeg_ir::topology::{Body, BodyKind};

/// The emitter profile of the mesh fixtures.
#[must_use]
pub fn profile() -> crate::xt::encode::EmitterProfile<'static> {
    crate::xt::encode::EmitterProfile {
        schema: crate::xt::encode::SchemaDiscriminant::SchSw33103,
        length_scale: 0.001,
        body_resolution_size: 1000.0,
        body_linear_resolution: 1.0e-8,
        first_use_marker: Some(0xff),
        terminator: None,
        refused_body_kinds: &[],
        color_attribute_family: "SDL/TYSA_COLOUR",
        color_attribute_code: 8001,
        inherited_face_colours: true,
        product_label: "XT",
        derived_seam_curve_prefix: None,
        line_edge_trims: true,
    }
}

/// A one-face body whose loopless face lies on a closed polygonal surface.
#[cfg(test)]
#[must_use]
pub fn mesh_body(vertices: Vec<Point3>, triangles: Vec<[u32; 3]>) -> CadIr {
    use cadmpeg_ir::geometry::sampled::PolygonalSurface;
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
    use cadmpeg_ir::topology::{FaceLoops, Shell};

    let mut ir = cadmpeg_ir::examples::unit_cube()
        .unwrap_or_else(|error| panic!("the example cube: {error:?}"));
    let model = &mut ir.geometry;
    model.faces.truncate(1);
    let face = &mut model.faces[0];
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
    model.surfaces[0].geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Polygonal(
        PolygonalSurface::new(vertices, triangles, 0.0)
            .unwrap_or_else(|error| panic!("an admitted mesh: {error:?}")),
    ));
    ir
}

/// A model with one region-free body of `kind` and one shaded tetrahedron
/// tessellation that names it. Each normal is a widened `f32` value.
pub fn mesh_only_body(kind: BodyKind) -> Result<CadIr, FixtureError> {
    let (vertices, triangles) = tetrahedron();
    let normals = [
        [-0.577_350_26_f32, -0.577_350_26, -0.577_350_26],
        [0.894_427_2, -0.447_213_6, 0.0],
        [0.0, 0.832_050_3, 0.554_700_2],
        [0.0, 0.0, 1.0],
    ];
    let body = BodyId::mint("test:model:body#mesh").stated("identity grammar")?;
    let mut ir = CadIr::empty();
    ir.geometry.bodies.push(Body {
        id: body.clone(),
        kind,
        transform: None,
        name: None,
        color: None,
        visible: None,
        unstated: None,
    });
    let rows = vertices
        .into_iter()
        .zip(normals)
        .map(|(position, [x, y, z])| ShadedVertex {
            position,
            normal: Vector3::new(f64::from(x), f64::from(y), f64::from(z)),
        })
        .collect();
    let tessellation = Tessellation::new(
        TessellationId::mint("test:model:tessellation#mesh").stated("identity grammar")?,
        TessellationMesh::ShadedList {
            vertices: rows,
            triangles,
        },
        Vec::new(),
    )
    .stated("an admitted tessellation")?
    .with_of(Meshed::Body {
        body,
        faces: Vec::new(),
    });
    ir.model.tessellations.push(tessellation);
    Ok(ir)
}

/// The model of [`mesh_only_body`] with its last triangle removed: an open
/// triangle set whose boundary is the three sides of that triangle.
pub fn open_mesh_only_body(kind: BodyKind) -> Result<CadIr, FixtureError> {
    let mut ir = mesh_only_body(kind)?;
    let tessellation = ir.model.tessellations.remove(0);
    let vertices = tessellation
        .vertices()
        .into_iter()
        .zip(tessellation.vertex_normals())
        .map(|(position, normal)| ShadedVertex {
            position: position.get(),
            normal: normal.get(),
        })
        .collect();
    let mut triangles = tessellation.triangles();
    triangles.pop();
    let open = Tessellation::new(
        tessellation.id.clone(),
        TessellationMesh::ShadedList {
            vertices,
            triangles,
        },
        Vec::new(),
    )
    .stated("an admitted tessellation")?
    .with_of(tessellation.of.clone());
    ir.model.tessellations.push(open);
    Ok(ir)
}

/// A closed tetrahedron in millimetres with outward triangles.
#[must_use]
pub fn tetrahedron() -> (Vec<Point3>, Vec<[u32; 3]>) {
    (
        vec![
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(10.0, 0.0, 0.0),
            Point3::new(0.0, 20.0, 0.0),
            Point3::new(0.0, 0.0, 30.0),
        ],
        vec![[0, 2, 1], [0, 1, 3], [1, 2, 3], [0, 3, 2]],
    )
}

/// A tetrahedron transmit stream whose MESH record receives its PSM mesh, and
/// the `MESH FILE` sequence that holds that mesh.
///
/// The transmit stream nulls `psm_imesh`, states receive index `1`, and omits
/// the PSM mesh records. The mesh file lists the PSM mesh in its leading
/// pointer-list block and states the records in their written form.
#[cfg(test)]
#[must_use]
pub fn received_pair() -> (Vec<u8>, Vec<u8>) {
    const PSM_TYPES: std::ops::RangeInclusive<u16> = 189..=193;
    let (vertices, triangles) = tetrahedron();
    let stream =
        crate::xt::encode::write_transmit_stream(&mesh_body(vertices, triangles), &profile())
            .unwrap_or_else(|error| panic!("the fixture is admitted: {error:?}"));
    let records = crate::records::PrimaryRecords::read(&stream)
        .unwrap_or_else(|error| panic!("the fixture is admitted: {error:?}"))
        .unwrap_or_else(|| panic!("the fixture states the value"));
    let mesh = records
        .nodes()
        .find(|node| node.kind() == 201)
        .unwrap_or_else(|| panic!("the fixture states the value"));
    let psm = mesh
        .pointer("psm_imesh")
        .unwrap_or_else(|| panic!("the fixture states the value"));
    let mut transmit = stream.clone();
    transmit[mesh
        .field_range("psm_imesh")
        .unwrap_or_else(|| panic!("the fixture states the value"))]
    .copy_from_slice(&[0, 1]);
    transmit[mesh
        .field_range("rcv_index")
        .unwrap_or_else(|| panic!("the fixture states the value"))]
    .copy_from_slice(&1_u32.to_be_bytes());
    let psm_nodes = records
        .nodes()
        .filter(|node| PSM_TYPES.contains(&node.kind()))
        .collect::<Vec<_>>();
    for node in psm_nodes.iter().rev() {
        transmit.drain(node.range());
    }
    let description = b": MESH FILE created by test";
    let schema = b"SCH_999_13006_13006";
    let mut mesh_file = b"PS".to_vec();
    mesh_file.extend_from_slice(
        &u32::try_from(description.len())
            .unwrap_or_else(|error| panic!("the fixture is admitted: {error:?}"))
            .to_be_bytes(),
    );
    mesh_file.extend_from_slice(description);
    mesh_file.extend_from_slice(
        &u32::try_from(schema.len())
            .unwrap_or_else(|error| panic!("the fixture is admitted: {error:?}"))
            .to_be_bytes(),
    );
    mesh_file.extend_from_slice(schema);
    mesh_file.extend_from_slice(&201_u16.to_be_bytes());
    mesh_file.extend_from_slice(&0_u32.to_be_bytes());
    let block = psm_nodes
        .iter()
        .map(crate::records::primary::Node::index)
        .max()
        .unwrap_or_else(|| panic!("the fixture states the value"))
        + 1;
    mesh_file.extend_from_slice(&74_u16.to_be_bytes());
    mesh_file.push(0xff);
    mesh_file.extend_from_slice(&1_u32.to_be_bytes());
    crate::pointer::write(&mut mesh_file, block)
        .unwrap_or_else(|| panic!("the fixture states the value"));
    mesh_file.extend_from_slice(&1_u32.to_be_bytes());
    crate::pointer::write(&mut mesh_file, 1)
        .unwrap_or_else(|| panic!("the fixture states the value"));
    crate::pointer::write(&mut mesh_file, psm)
        .unwrap_or_else(|| panic!("the fixture states the value"));
    for node in &psm_nodes {
        mesh_file.extend_from_slice(&stream[node.range()]);
    }
    mesh_file.extend_from_slice(&[0, 1, 0, 1]);
    (transmit, mesh_file)
}
