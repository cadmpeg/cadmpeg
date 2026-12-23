// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::topology::Sense;
use cadmpeg_test_support::EditableDecodeResult;

use super::{assert_valid, decode};

/// Decodes the float-packed native fixture `name`.
#[track_caller]
fn decode_native_fixture(name: &str) -> EditableDecodeResult {
    let path = format!(
        "{}/tests/fixtures/float_packed_native_{name}.catpart",
        env!("CARGO_MANIFEST_DIR")
    );
    decode(std::fs::read(path).expect("read the native fixture"))
}

/// Decodes the positive and negative fixtures of `carrier`. Each holds one
/// valid face with its sense in `senses` that passes `check`, on equal
/// surfaces.
#[track_caller]
fn assert_sense_pair(
    carrier: &str,
    senses: [Sense; 2],
    check: impl Fn(&EditableDecodeResult),
) -> [EditableDecodeResult; 2] {
    let results = ["positive", "negative"]
        .map(|control| decode_native_fixture(&format!("{carrier}_{control}")));
    for (result, sense) in results.iter().zip(senses) {
        assert_valid(result);
        assert_eq!(result.ir().geometry.faces.len(), 1, "{carrier}");
        assert_eq!(result.ir().geometry.faces[0].sense, sense, "{carrier}");
        check(result);
    }
    assert_eq!(
        results[0].ir().geometry.surfaces,
        results[1].ir().geometry.surfaces,
        "{carrier}"
    );
    results
}

#[test]
fn native_cylinder_faces_follow_outer_control_in_the_preserved_chart() {
    assert_sense_pair("cylinder", [Sense::Forward, Sense::Reversed], |result| {
        assert!(matches!(
            result.ir().geometry.surfaces[0].geometry,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(_))
        ));
    });
}

#[test]
fn native_nurbs_faces_follow_outer_control_without_transposing_the_carrier() {
    assert_sense_pair("nurbs", [Sense::Forward, Sense::Reversed], |result| {
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface)) =
            &result.ir().geometry.surfaces[0].geometry
        else {
            panic!("direct native NURBS carrier");
        };
        assert!(!surface.normal_reversed());
        assert_eq!(surface.u_degree(), 2);
        assert_eq!(surface.v_degree(), 2);
    });
}

#[test]
fn native_revolution_line_faces_follow_outer_control_in_profile_angle_order() {
    use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
    let [positive, negative] = assert_sense_pair(
        "revolution_line",
        [Sense::Forward, Sense::Reversed],
        |result| {
            let geometry = &result.ir().geometry;
            assert_eq!(geometry.edges.len(), 4);
            assert_eq!(geometry.loops.len(), 1);
            assert_eq!(geometry.vertices.len(), 4);
            assert_eq!(geometry.procedural_surfaces.len(), 1);
            assert!(matches!(
                geometry.procedural_surfaces[0].definition(),
                ProceduralSurfaceDefinition::Revolution(_)
            ));
            let SurfaceGeometry::Procedural {
                cache: Some(SolvedSurfaceGeometry::Nurbs(surface)),
                ..
            } = &geometry.surfaces[0].geometry
            else {
                panic!("revolution cache");
            };
            assert_eq!(surface.u_degree(), 1);
            assert_eq!(surface.v_degree(), 2);
            assert!(!surface.normal_reversed());
        },
    );
    assert_eq!(
        positive.ir().geometry.procedural_surfaces,
        negative.ir().geometry.procedural_surfaces
    );
}

#[test]
fn native_revolution_arc_source_abstentions_remain_native() {
    for name in ["revolution_arc_positive", "revolution_arc_negative"] {
        let result = decode_native_fixture(name);
        assert_valid(&result);
        assert!(result.ir().geometry.faces.is_empty());
        assert!(result.ir().geometry.surfaces.is_empty());
        assert!(result
            .source_fidelity()
            .retained_records()
            .values()
            .any(|record| record.data().is_some()));
    }
}

#[test]
fn native_positive_torus_face_keeps_major_minor_chart_order() {
    let result = decode_native_fixture("torus_positive");
    assert_valid(&result);
    let geometry = &result.ir().geometry;
    assert_eq!(geometry.faces.len(), 1);
    assert_eq!(geometry.faces[0].sense, Sense::Forward);
    assert_eq!(geometry.edges.len(), 4);
    assert_eq!(geometry.coedges.len(), 4);
    assert_eq!(geometry.loops.len(), 1);
    assert_eq!(geometry.vertices.len(), 4);
    assert!(matches!(
        geometry.surfaces[0].geometry,
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(_))
    ));
}

#[test]
fn native_negative_torus_face_keeps_carrier_and_reverses_sense() {
    let positive = decode_native_fixture("torus_positive");
    let negative = decode_native_fixture("torus_negative");
    assert_valid(&positive);
    assert_valid(&negative);
    assert_eq!(negative.ir().geometry.faces.len(), 1);
    assert_eq!(negative.ir().geometry.faces[0].sense, Sense::Reversed);
    assert_eq!(
        positive.ir().geometry.surfaces,
        negative.ir().geometry.surfaces
    );
    assert_eq!(
        positive.ir().geometry.faces[0].surface,
        negative.ir().geometry.faces[0].surface
    );
}

#[test]
fn native_cone_source_controls_preserve_positive_chart_sense() {
    assert_sense_pair("cone_hplus", [Sense::Forward, Sense::Reversed], |result| {
        assert!(matches!(
            result.ir().geometry.surfaces[0].geometry,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(_))
        ));
    });
}

#[test]
fn native_cone_source_controls_reverse_negative_chart_sense() {
    assert_sense_pair("cone_hminus", [Sense::Reversed, Sense::Forward], |result| {
        assert!(matches!(
            result.ir().geometry.surfaces[0].geometry,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(_))
        ));
    });
}
