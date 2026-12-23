// SPDX-License-Identifier: Apache-2.0
//! Placed edges on trimmed curves, and on trims of trimmed curves.

use std::io::Cursor;

use cadmpeg_ir::{Codec, DecodeOptions};

use crate::test_support::test_archive::{archive_entries, assert_valid_document};
use crate::FcstdCodec;

/// Reads one edge on `curve` over `range`, in a shape with a location, and
/// checks that its carrier meets both of its stored vertices.
fn assert_placed_edge_meets_its_ends(curve: &str, range: [f64; 2], ends: [[f64; 3]; 2]) {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Part::Feature" name="Shape" id="1"/></Objects>
<ObjectData Count="1"><Object name="Shape"><Properties Count="1"><Property name="Shape" type="Part::PropertyPartShape"><Part file="Shape.brp"/></Property></Properties></Object></ObjectData>
</Document>"#;
    let [[ax, ay, az], [bx, by, bz]] = ends;
    let [first, last] = range;
    let brep = format!(
        "CASCADE Topology V1, (c) Matra-Datavision
Locations 1
1
1 0 0 10
0 1 0 20
0 0 1 30
Curve2ds 0
Curves 1
{curve}
Polygon3D 0
PolygonOnTriangulations 0
Surfaces 0
Triangulations 0
TShapes 5
Ve 0.001 {ax} {ay} {az} 0 0 1001000 *
Ve 0.001 {bx} {by} {bz} 0 0 1001000 *
Ed 0.001 1 1 0 1 1 0 {first} {last} 0 1001000 +5 0 -4 0 *
Wi 1001000 +3 0 *
Co 1001000 +2 1 *
+1 0 *"
    );
    let bytes = archive_entries(&[
        ("Document.xml", document.as_bytes()),
        ("Shape.brp", brep.as_bytes()),
    ]);
    let result = FcstdCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("placed trimmed curve");
    let geometry = &result.ir().geometry;
    assert_eq!(geometry.edges.len(), 1);
    let edge = &geometry.edges[0];
    let carrier = geometry
        .curves
        .iter()
        .find(|curve| Some(&curve.id) == edge.curve())
        .expect("edge curve");
    let range = edge.param_range().expect("edge range");
    for (parameter, [x, y, z]) in [range[0], range[1]].into_iter().zip(ends) {
        let point = cadmpeg_ir::eval::decode::curve_point(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            &carrier.geometry,
            parameter,
        )
        .expect("edge end")
        .get();
        let distance = point.distance(cadmpeg_ir::math::Point3::new(x + 10.0, y + 20.0, z + 30.0));
        assert!(distance < 1.0e-9, "{curve}: {point:?} at {parameter}");
    }
    assert_valid_document(result.ir());
}

/// The stored edge range is the file's parameter, `2 * focal` times the
/// carrier's.
#[test]
fn reads_a_placed_edge_on_a_trimmed_parabola() {
    // Focal distance 2: the point at u is (u * u / 8, u, 0).
    assert_placed_edge_meets_its_ends(
        "8 2 6\n4 0 0 0 0 0 1 1 0 0 0 1 0 2",
        [2.0, 6.0],
        [[0.5, 2.0, 0.0], [4.5, 6.0, 0.0]],
    );
}

#[test]
fn reads_a_placed_edge_on_a_trimmed_hyperbola() {
    // Radii 2 and 3: the point at u is (2 cosh u, 3 sinh u, 0).
    let at = |u: f64| [2.0 * u.cosh(), 3.0 * u.sinh(), 0.0];
    assert_placed_edge_meets_its_ends(
        "8 0.25 1.5\n5 0 0 0 0 0 1 1 0 0 0 1 0 2 3",
        [0.25, 1.5],
        [at(0.25), at(1.5)],
    );
}

/// A trim of a trim keeps the parameter of the curve under both.
#[test]
fn reads_a_placed_edge_on_a_trim_of_a_trimmed_curve() {
    assert_placed_edge_meets_its_ends(
        "8 5 7\n8 4 8\n4 0 0 0 0 0 1 1 0 0 0 1 0 2",
        [5.0, 7.0],
        [[3.125, 5.0, 0.0], [6.125, 7.0, 0.0]],
    );
    let at = |u: f64| [2.0 * u.cosh(), 3.0 * u.sinh(), 0.0];
    assert_placed_edge_meets_its_ends(
        "8 0.5 1\n8 0.25 1.5\n5 0 0 0 0 0 1 1 0 0 0 1 0 2 3",
        [0.5, 1.0],
        [at(0.5), at(1.0)],
    );
    assert_placed_edge_meets_its_ends(
        "8 2 3\n8 1 4\n1 0 0 0 1 0 0",
        [2.0, 3.0],
        [[2.0, 0.0, 0.0], [3.0, 0.0, 0.0]],
    );
}
