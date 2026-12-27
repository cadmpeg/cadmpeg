// SPDX-License-Identifier: Apache-2.0

use crate::test_support::test_archive::{archive_entries, decode_entries, decode_shape};
use crate::FcstdCodec;
use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
use cadmpeg_ir::report::Severity;
use cadmpeg_ir::topology::Sense;
use cadmpeg_ir::{Codec, DecodeOptions, DecodeResult};
use std::fmt::Write;
use std::io::Cursor;

fn pcurve_brep(
    locations: &str,
    representations: &str,
    face_support: usize,
    wire_location: usize,
) -> String {
    format!(
        "CASCADE Topology V1, (c) Matra-Datavision
{locations}
Curve2ds 3
1 0 0 1 0
1 3 0 1 0
1 7 0 1 0
Curves 1
1 0 0 0 1 0 0
Polygon3D 0
PolygonOnTriangulations 0
Surfaces 2
1 0 0 0 0 0 1 1 0 0 0 1 0
1 0 0 1 0 0 1 1 0 0 0 1 0
Triangulations 0
TShapes 5
Ve 0.001 0 0 0 0 0 1001000 *
Ve 0.001 1 0 0 0 0 1001000 *
Ed 0.001 1 1 0 1 1 0 0 1 {representations} 0 1001000 +5 0 -4 0 *
Wi 1001000 +3 0 -3 0 *
Fa 0 0.001 1 {face_support} 1001000 +2 {wire_location} *
+1 0 *"
    )
}

fn decode_shapes(shapes: &[(&str, String)]) -> DecodeResult {
    let mut objects = String::new();
    let mut object_data = String::new();
    for (index, (name, _)) in shapes.iter().enumerate() {
        write!(
            objects,
            "<Object type=\"Part::Feature\" name=\"{name}\" id=\"{}\"/>",
            index + 1
        )
        .expect("fixture object declaration");
        write!(object_data,"<Object name=\"{name}\"><Properties Count=\"1\"><Property name=\"Shape\" type=\"Part::PropertyPartShape\"><Part file=\"{name}.brp\"/></Property></Properties></Object>").expect("fixture object properties");
    }
    let document = format!("<Document SchemaVersion=\"4\" FileVersion=\"1\"><Objects Count=\"{count}\">{objects}</Objects><ObjectData Count=\"{count}\">{object_data}</ObjectData></Document>", count=shapes.len());
    let names: Vec<_> = shapes
        .iter()
        .map(|(name, _)| format!("{name}.brp"))
        .collect();
    let mut entries = vec![("Document.xml", document.as_bytes())];
    entries.extend(
        names
            .iter()
            .zip(shapes)
            .map(|(name, (_, brep))| (name.as_str(), brep.as_bytes())),
    );
    let bytes = archive_entries(&entries);
    FcstdCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("pcurve representations decode")
}

fn decode_pcurves(locations: &str, representations: &str) -> DecodeResult {
    decode_shapes(&[("Shape", pcurve_brep(locations, representations, 0, 0))])
}

fn selected_origins(result: &DecodeResult) -> Vec<f64> {
    result
        .ir()
        .geometry
        .coedges
        .iter()
        .map(|coedge| {
            let reference = &coedge.pcurves[0];
            let pcurve = result
                .ir()
                .geometry
                .pcurves
                .iter()
                .find(|pcurve| pcurve.id == reference.pcurve)
                .expect("selected pcurve exists");
            let PcurveGeometry::Line(line) = &pcurve.geometry else {
                panic!("line pcurve expected");
            };
            line.origin().as_raw().u
        })
        .collect()
}

fn edge_intervals(result: &DecodeResult) -> Vec<[f64; 2]> {
    result
        .ir()
        .geometry
        .coedges
        .iter()
        .map(|coedge| {
            let stated = coedge.pcurves[0].parameter_range.expect("an interval");
            match coedge.sense {
                Sense::Forward => stated.endpoints(),
                Sense::Reversed => stated.reversed().endpoints(),
            }
        })
        .collect()
}

#[test]
fn later_matching_pcurve_replaces_curve_and_range() {
    for (representations, origin, range) in [
        ("2 1 1 0 0 1 2 2 1 0 2 5", 3.0, [2.0, 5.0]),
        ("2 2 1 0 2 5 2 1 1 0 0 1", 0.0, [0.0, 1.0]),
        ("2 1 1 0 0 1 2 2 1 0 2 5 2 3 2 0 0 1", 3.0, [2.0, 5.0]),
    ] {
        let result = decode_pcurves("Locations 0", representations);
        assert_eq!(selected_origins(&result), [origin, origin]);
        assert_eq!(edge_intervals(&result), [range, range]);
    }
}

#[test]
fn replacement_between_single_and_paired_pcurves_keeps_orientation() {
    let single_then_pair = decode_pcurves("Locations 0", "2 1 1 0 0 1 3 2 3 C0 1 0 0 1");
    assert_eq!(selected_origins(&single_then_pair), [3.0, 7.0]);
    let pair_then_single = decode_pcurves("Locations 0", "3 2 3 C0 1 0 0 1 2 1 1 0 0 1");
    assert_eq!(selected_origins(&pair_then_single), [0.0, 0.0]);
    let pair_then_pair = decode_pcurves("Locations 0", "3 1 2 C0 1 0 0 1 3 2 3 C0 1 0 0 1");
    assert_eq!(selected_origins(&pair_then_pair), [3.0, 7.0]);
}

#[test]
fn distinct_location_references_with_equal_transforms_report_ambiguity() {
    for locations in [
        "Locations 2\n1\n1 0 0 0\n0 1 0 0\n0 0 1 0\n1\n1 0 0 0\n0 1 0 0\n0 0 1 0",
        "Locations 2\n1\n1 0 0 0\n0 1 0 0\n0 0 1 0\n2\n1 1 0",
    ] {
        let result = decode_pcurves(locations, "2 1 1 1 0 1 2 2 1 2 0 1");
        assert_eq!(result.ir().geometry.edges.len(), 1);
        assert!(result
            .ir()
            .geometry
            .coedges
            .iter()
            .all(|coedge| coedge.pcurves.is_empty()));
        assert!(result.ir().geometry.pcurves.is_empty());
        assert!(result.report().losses.iter().any(|loss| {
            loss.code.local_code() == "pcurve.location-ambiguous"
                && loss.severity == Severity::Blocking
        }));
        let validation = cadmpeg_check::validate::validate_neutral(result.ir()).unwrap();
        assert!(
            validation.findings.iter().all(|finding| {
                finding.severity != Severity::Error
                    || finding.check == cadmpeg_ir::report::check::Check::Identity
            }),
            "{:?}",
            validation.findings
        );
    }
}

#[test]
fn canonical_location_aliases_select_last_exact_chain_and_ignore_equal_matrices() {
    let locations =
        "Locations 3\n1\n1 0 0 7\n0 1 0 0\n0 0 1 0\n1\n1 0 0 7\n0 1 0 0\n0 0 1 0\n2\n1 1 0";
    for representations in [
        "2 1 1 1 0 1 2 2 1 3 2 5 2 3 1 2 0 1",
        "2 3 1 2 0 1 2 1 1 1 0 1 2 2 1 3 2 5",
    ] {
        let result = decode_shapes(&[("Shape", pcurve_brep(locations, representations, 1, 0))]);
        assert_eq!(selected_origins(&result), [3.0, 3.0]);
        assert!(!result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code.local_code() == "pcurve.location-ambiguous"));
        assert_eq!(edge_intervals(&result), [[2.0, 5.0]; 2]);
    }
}

#[test]
fn edge_placement_and_inverse_representation_cancel_before_pcurve_matching() {
    let locations =
        "Locations 3\n1\n1 0 0 7\n0 1 0 0\n0 0 1 0\n1\n1 0 0 -7\n0 1 0 0\n0 0 1 0\n2\n1 -1 0";
    let result = decode_shapes(&[(
        "Shape",
        pcurve_brep(locations, "2 2 1 3 0 1 2 3 1 2 0 1", 0, 1),
    )]);
    assert_eq!(selected_origins(&result), [3.0, 3.0]);
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.local_code() == "pcurve.location-ambiguous"));
}

#[test]
fn distinct_equal_matrix_datums_do_not_merge_topology_but_aliases_do() {
    let locations =
        "Locations 3\n1\n1 0 0 7\n0 1 0 0\n0 0 1 0\n1\n1 0 0 7\n0 1 0 0\n0 0 1 0\n2\n1 1 0";
    for (second_location, expected_edges) in [(2, 2), (3, 1)] {
        let brep = format!(
            "CASCADE Topology V1, (c) Matra-Datavision
{locations}
Curve2ds 0
Curves 1
1 0 0 0 1 0 0
Polygon3D 0
PolygonOnTriangulations 0
Surfaces 0
Triangulations 0
TShapes 4
Ve 0.001 0 0 0 0 0 1001000 *
Ve 0.001 1 0 0 0 0 1001000 *
Ed 0.001 1 1 0 1 1 0 0 1 0 1001000 +4 0 -3 0 *
Co 1001000 +2 1 +2 {second_location} *
+1 0 *"
        );
        let result = decode_shapes(&[("Shape", brep)]);
        assert_eq!(result.ir().geometry.edges.len(), expected_edges);
        assert_eq!(result.ir().geometry.vertices.len(), 2 * expected_edges);
        assert_eq!(result.ir().geometry.points.len(), 2 * expected_edges);
        let repeated = result
            .report()
            .losses
            .iter()
            .filter(|loss| {
                loss.code
                    == crate::loss::FreecadLossCode::TopologyRecordRepeated
                        .note(String::new())
                        .code
            })
            .count();
        assert_eq!(repeated > 0, expected_edges == 1, "{repeated}");
    }
}

#[test]
fn bounded_location_expansion_withholds_only_its_payload_before_topology_mutation() {
    let locations = "Locations 4\n1\n1 0 0 0\n0 1 0 0\n0 0 1 0\n1\n1 0 0 0\n0 1 0 0\n0 0 1 0\n2\n1 1 2 1 0\n2\n3 32769 0";
    let result = decode_shapes(&[
        ("Bounded", pcurve_brep(locations, "2 1 1 0 0 1", 0, 0)),
        ("Complete", pcurve_brep("Locations 0", "2 1 1 0 0 1", 0, 0)),
    ]);
    let payloads = crate::test_support::shape_payloads(result.ir());
    assert_eq!(payloads.len(), 2);
    let bounded = payloads
        .iter()
        .find(|payload| payload.id.contains("Bounded"))
        .unwrap();
    let tables = cadmpeg_brep::Tables::from_shape(&bounded.payload).unwrap();
    assert_eq!(tables.locations.len(), 4);
    assert_eq!(tables.tshapes.len(), 5);
    assert_eq!(result.ir().geometry.bodies.len(), 1);
    assert_eq!(result.ir().geometry.faces.len(), 1);
    assert_eq!(result.ir().geometry.edges.len(), 1);
    assert_eq!(result.ir().geometry.vertices.len(), 2);
    assert!(result
        .ir()
        .geometry
        .faces
        .iter()
        .all(|face| face.id.as_str().contains("Complete")));
    assert!(result
        .report()
        .losses
        .iter()
        .any(
            |loss| loss.code.local_code() == "topology.location-identity-bounded"
                && loss.severity == Severity::Blocking
        ));
    assert!(result
        .ir()
        .geometry
        .coedges
        .iter()
        .all(|coedge| !coedge.pcurves.is_empty()));
}

#[test]
fn a_face_two_shells_list_with_opposite_senses_is_two_faces() {
    let brep = "CASCADE Topology V1, (c) Matra-Datavision
Locations 0
Curve2ds 0
Curves 1
1 0 0 0 1 0 0
Polygon3D 0
PolygonOnTriangulations 0
Surfaces 1
1 0 0 0 0 0 1 1 0 0 0 1 0
Triangulations 0
TShapes 8
Ve 0.001 0 0 0 0 0 1001000 *
Ve 0.001 1 0 0 0 0 1001000 *
Ed 0.001 1 1 0 1 1 0 0 1 0 1001000 +8 0 -7 0 *
Wi 1001000 +6 0 -6 0 *
Fa 0 0.001 1 0 1001000 +5 0 *
Sh 1001000 +4 0 *
Sh 1001000 -4 0 *
Co 1001000 +3 0 +2 0 *
+1 0 *"
        .to_owned();
    let result = decode_shapes(&[("Shape", brep)]);
    let faces = &result.ir().geometry.faces;
    let [first, second] = faces.as_slice() else {
        panic!("one face per shell: {faces:#?}");
    };
    assert_ne!(first.id, second.id);
    assert_ne!(first.shell, second.shell);
    assert_ne!(first.sense, second.sense);
    assert!(
        faces
            .iter()
            .any(|face| face.id.as_str().ends_with("%7Euse2")),
        "{faces:#?}"
    );
    assert!(!result.report().losses.iter().any(|loss| matches!(
        loss.code.local_code(),
        "topology.record-repeated" | "id.repeated"
    )));
}

#[test]
fn an_unreadable_seam_pcurve_leaves_its_pair_bound() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Part::Feature" name="Shape" id="1"/></Objects>
<ObjectData Count="1"><Object name="Shape"><Properties Count="1"><Property name="Shape" type="Part::PropertyPartShape"><Part file="Shape.brp"/></Property></Properties></Object></ObjectData>
</Document>"#;
    let brep = b"CASCADE Topology V1, (c) Matra-Datavision
Locations 0
Curve2ds 2
1 0 0 0 0
1 6.283185307179586 0 0 1
Curves 1
1 1 0 0 0 0 1
Polygon3D 0
PolygonOnTriangulations 0
Surfaces 1
2 0 0 0 0 0 1 1 0 0 0 1 0 1
Triangulations 0
TShapes 8
Ve 0.001 1 0 0 0 0 1001000 *
Ve 0.001 1 0 1 0 0 1001000 *
Ed 0.001 1 1 0 1 1 0 0 1 3 1 2 C0 1 0 0 1 0 1001000 +8 0 -7 0 *
Wi 1001000 +6 0 -6 0 *
Fa 0 0.001 1 0 1001000 +5 0 *
Sh 1001000 +4 0 *
So 1001000 +3 0 *
Co 1001000 +2 0 *
+1 0 *";
    let result = decode_entries(&[("Document.xml", document.as_bytes()), ("Shape.brp", brep)])
        .expect("cylindrical seam");
    let geometry = &result.ir().geometry;
    let [pcurve] = geometry.pcurves.as_slice() else {
        panic!("one readable seam curve: {:?}", geometry.pcurves);
    };
    let bound: Vec<_> = geometry
        .coedges
        .iter()
        .flat_map(|coedge| &coedge.pcurves)
        .map(|bound| &bound.pcurve)
        .collect();
    assert_eq!(bound, [&pcurve.id]);
    let code = crate::loss::FreecadLossCode::PcurveNotTransferred
        .note("")
        .code;
    let losses = result.report().losses.iter();
    assert_eq!(losses.filter(|loss| loss.code == code).count(), 1);
}

#[test]
fn a_falling_pcurve_range_is_dropped_and_the_shape_is_kept() {
    let brep = b"CASCADE Topology V1, (c) Matra-Datavision
Locations 0
Curve2ds 2
1 0 0 1 0
1 1 0 -1 0
Curves 2
1 0 0 0 1 0 0
1 1 0 0 -1 0 0
Polygon3D 0
PolygonOnTriangulations 0
Surfaces 1
1 0 0 0 0 0 1 1 0 0 0 1 0
Triangulations 0
TShapes 6
Ve 0.001 0 0 0 0 0 1001000 *
Ve 0.001 1 0 0 0 0 1001000 *
Ed 0.001 1 1 0 1 1 0 0 1 2 1 1 0 1 0 0 1001000 +6 0 -5 0 *
Ed 0.001 1 1 0 1 2 0 0 1 2 2 1 0 0 1 0 1001000 +5 0 -6 0 *
Wi 1001000 +4 0 +3 0 *
Fa 0 0.001 1 0 1001000 +2 0 *
+1 0 *";
    let result = decode_shape(brep).expect("a face with a falling pcurve range");
    let geometry = &result.ir().geometry;
    assert_eq!(geometry.faces.len(), 1);
    assert_eq!(geometry.pcurves.len(), 2);
    let range_on = |pcurve: &str| {
        geometry
            .coedges
            .iter()
            .flat_map(|coedge| &coedge.pcurves)
            .find(|used| used.pcurve.as_str().contains(pcurve))
            .unwrap_or_else(|| panic!("no coedge uses {pcurve}"))
            .parameter_range
            .map(cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange::endpoints)
    };
    assert_eq!(range_on("3%3A2%3A1"), None);
    assert_eq!(range_on("4%3A2%3A1"), Some([0.0, 1.0]));
}

#[test]
fn single_pcurve_matching_after_dropping_identity_datums_is_selected() {
    let identity_chain = "Locations 4\n\
1\n1 0 0 0\n0 1 0 0\n0 0 1 0\n\
1\n1 0 0 0\n0 1 0 0\n0 0 1 0\n\
1\n1 0 0 0\n0 1 0 0\n0 0 1 0\n\
2\n2 1 3 1 0";
    let result = decode_shapes(&[("Shape", pcurve_brep(identity_chain, "2 2 1 4 2 5", 1, 0))]);
    assert_eq!(selected_origins(&result), [3.0, 3.0]);
    assert_eq!(edge_intervals(&result), [[2.0, 5.0]; 2]);
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.local_code() == "pcurve.location-ambiguous"));

    let conjugated = "Locations 4\n\
1\n1 0 0 0\n0 1 0 0\n0 0 1 0\n\
1\n1 0 0 5\n0 1 0 0\n0 0 1 0\n\
1\n1 0 0 0\n0 1 0 0\n0 0 1 0\n\
2\n2 -1 3 1 2 1 0";
    let result = decode_shapes(&[("Shape", pcurve_brep(conjugated, "2 2 1 4 2 5", 1, 0))]);
    assert_eq!(selected_origins(&result), [3.0, 3.0]);
    assert_eq!(edge_intervals(&result), [[2.0, 5.0]; 2]);
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.local_code() == "pcurve.location-ambiguous"));
}

#[test]
fn single_pcurve_on_distinct_non_identity_equal_matrix_datum_stays_ambiguous() {
    let locations = "Locations 2\n1\n1 0 0 7\n0 1 0 0\n0 0 1 0\n1\n1 0 0 7\n0 1 0 0\n0 0 1 0";
    let result = decode_shapes(&[("Shape", pcurve_brep(locations, "2 2 1 2 2 5", 1, 0))]);
    assert!(result
        .ir()
        .geometry
        .coedges
        .iter()
        .all(|coedge| coedge.pcurves.is_empty()));
    assert!(result.ir().geometry.pcurves.is_empty());
    assert!(result.report().losses.iter().any(|loss| {
        loss.code.local_code() == "pcurve.location-ambiguous" && loss.severity == Severity::Blocking
    }));
}
