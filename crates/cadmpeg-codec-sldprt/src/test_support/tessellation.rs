// SPDX-License-Identifier: Apache-2.0
//! Synthetic display-list tessellation payloads for crate tests.

use super::container::make_block;
use super::container::sldprt_with_body;
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::tessellation::{Meshed, Tessellation, TessellationId, TessellationMesh};

/// Build a display-list descriptor header followed by its payload bytes.
pub(crate) fn descriptor(item_size: u32, kind: u32, count: u32, data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend(item_size.to_le_bytes());
    out.extend(kind.to_le_bytes());
    out.extend(2_u32.to_le_bytes());
    out.extend(count.to_le_bytes());
    out.extend(data);
    out
}

/// The corners of the triangle with legs of one metre along x and y.
pub(crate) const UNIT_TRIANGLE: [f32; 9] = [0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0];

pub(crate) fn display_list_payload() -> Vec<u8> {
    display_list_payload_with_positions(UNIT_TRIANGLE)
}

/// One compact triangle table with three positions, in metres.
pub(crate) fn display_list_payload_with_positions(positions: [f32; 9]) -> Vec<u8> {
    let mut b = b"uoTempBodyTessData_c".to_vec();
    b.extend_from_slice(&[0u8; 8]);
    b.extend_from_slice(b"uoTempFaceTessData_c");
    b.extend_from_slice(&1u32.to_le_bytes());
    b.extend_from_slice(&1u32.to_le_bytes());
    b.extend(face_table(positions));
    b
}

/// The descriptors of one compact triangle table with the three `positions`,
/// in metres.
pub(crate) fn face_table(positions: [f32; 9]) -> Vec<u8> {
    let mut out = descriptor(4, 8, 1, &3u32.to_le_bytes());
    let positions = positions
        .into_iter()
        .flat_map(f32::to_le_bytes)
        .collect::<Vec<_>>();
    out.extend(descriptor(12, 100, 3, &positions));
    out.extend(descriptor(12, 100, 3, &[0u8; 36]));
    out.extend(descriptor(4, 8, 4, &[0; 16]));
    out.extend(descriptor(4, 8, 1, &4u32.to_le_bytes()));
    out.extend(descriptor(1, 8, 4, &[0; 4]));
    out
}

/// Table metadata after the sixth descriptor: `state` at `M+0x60` and `key` at `M+0x64`.
pub(crate) fn face_key_metadata_with_state(state: u32, key: u32) -> Vec<u8> {
    let mut metadata = vec![0; 0x80];
    metadata[0x60..0x64].copy_from_slice(&state.to_le_bytes());
    metadata[0x64..0x68].copy_from_slice(&key.to_le_bytes());
    metadata
}

/// Table metadata after the sixth descriptor: `1` at `M+0x60` and `key` at `M+0x64`.
pub(crate) fn face_key_metadata(key: u32) -> Vec<u8> {
    face_key_metadata_with_state(1, key)
}

pub(crate) fn extended_display_list_payload() -> Vec<u8> {
    let mut payload = display_list_payload();
    let marker = b"uoTempFaceTessData_c";
    let extension = [1_u32, 0, 0, 0x0020_1296, 0, 0, 0, 0]
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .collect::<Vec<_>>();
    let at = payload
        .windows(marker.len())
        .position(|bytes| bytes == marker)
        .expect("face tessellation class")
        + marker.len()
        + 8;
    payload.splice(at..at, extension);
    payload
}

pub(crate) fn sldprt_with_body_and_display_list(body: &[u8]) -> Vec<u8> {
    sldprt_with_body_and_display_payload(body, &display_list_payload())
}

pub(crate) fn sldprt_with_body_and_display_payload(body: &[u8], display: &[u8]) -> Vec<u8> {
    let mut f = sldprt_with_body(body);
    f.extend(make_block(0x41, "Contents/DisplayLists", display));
    f
}

/// Append a class declaration followed by one scene source binding per
/// identifier (`sldprt.md` §8).
pub(crate) fn class_with_sources(payload: &mut Vec<u8>, name: &str, sources: &[u32]) {
    payload.extend_from_slice(&[0xff, 0xff, 0x01, 0x00]);
    payload.extend_from_slice(&(u16::try_from(name.len()).expect("length fits u16")).to_le_bytes());
    payload.extend_from_slice(name.as_bytes());
    for source in sources {
        payload.extend_from_slice(&crate::layout::display_lists_scene_source_binding::MARKER_VALUE);
        payload.extend_from_slice(&source.to_le_bytes());
    }
}

/// A mesh of the top face of the first body, the plane `z = 10`, that leaves the square `inner`
/// open in the square from `(0, 0)` to `(10, 10)`.
pub(crate) fn open_top_mesh(geometry: &Topology, id: &str, inner: [(f64, f64); 4]) -> Tessellation {
    let top = geometry
        .faces
        .iter()
        .find(|face| {
            let surface = geometry.surfaces.iter().find(|s| s.id == face.surface);
            matches!(
                surface.and_then(|surface| surface.geometry.solved()),
                Some(SolvedSurfaceGeometry::Plane(plane)) if plane.origin().get().z == 10.0
                    && plane.frame().axis().as_raw().z.abs() == 1.0
            )
        })
        .unwrap();
    let corners = [(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)];
    let vertices = corners
        .into_iter()
        .chain(inner)
        .map(|(x, y)| Point3::new(x, y, 10.0))
        .collect();
    let triangles = (0..4)
        .flat_map(|side| {
            let next = (side + 1) % 4;
            [[side, next, next + 4], [side, next + 4, side + 4]]
        })
        .collect();
    let mut mesh = Tessellation::new(
        TessellationId::mint(id).unwrap(),
        TessellationMesh::List {
            vertices,
            triangles,
        },
        Vec::new(),
    )
    .unwrap();
    mesh.of = Meshed::Body {
        body: geometry.bodies[0].id.clone(),
        faces: vec![top.id.clone()],
    };
    mesh
}
