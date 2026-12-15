// SPDX-License-Identifier: Apache-2.0
//! Text B-rep payloads for parser and decode tests.

/// A text payload whose `Polygon3D` table holds `count` empty polygons.
pub(crate) fn polygon_payload(count: usize) -> Vec<u8> {
    let mut text = format!(
        "CASCADE Topology V1, (c) Matra-Datavision\nLocations 0\nCurve2ds 0\nCurves 0\nPolygon3D {count}\n"
    );
    for _ in 0..count {
        text.push_str("0 0 0\n");
    }
    text.push_str("PolygonOnTriangulations 0\nSurfaces 0\nTriangulations 0\nTShapes 0\n");
    text.into_bytes()
}
