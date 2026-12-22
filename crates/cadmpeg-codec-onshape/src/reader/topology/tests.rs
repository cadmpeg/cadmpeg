// SPDX-License-Identifier: Apache-2.0
use super as topology;
use cadmpeg_core::json;
use serde_json::Value;

#[test]
fn tangent_propagation_follows_vertices_and_refuses_incomplete_chains() {
    let edge = |name: &str, vertices: Value, tangent: Value| {
        json!({"id":name,"vertices":vertices,
        "geometry":{"startVector":tangent,"endVector":tangent}})
    };
    let state = topology::State::testing(vec![
        edge("first", json!(["a", "b"]), topology::point([1.0, 0.0, 0.0])),
        edge("next", json!(["b", "c"]), topology::point([-1.0, 0.0, 0.0])),
        edge(
            "corner",
            json!(["c", "d"]),
            topology::point([0.0, 1.0, 0.0]),
        ),
    ]);
    let selected = topology::Picked {
        ids: vec!["first".to_owned()],
    };
    let expanded = state.tangent_chain(&selected).unwrap();
    assert_eq!(expanded.ids, ["first", "next"]);
    let state = topology::State::testing(vec![edge("first", json!(["a", "b"]), Value::Null)]);
    assert!(state
        .tangent_chain(&selected)
        .unwrap_err()
        .contains("endpoint tangents"));
}

fn cylinder_state(surface_type: &str) -> (topology::State, Value) {
    let circle = |name: &str, x: f64| json!({"id":name,"curve":{"type":"CIRCLE","origin":{"x":x,"y":0.0,"z":0.0}}});
    let face = json!({"id":"cyl",
        "surface":{"type":surface_type,"origin":{"x":0.04,"y":0.0,"z":0.0},
        "axis":{"x":-1.0,"y":0.0,"z":0.0},"radius":0.008},
        "loops":[{"coedges":[{"edgeId":"low"}]},{"coedges":[{"edgeId":"high"}]}]});
    let feature = json!({"parameters":[{"parameterId":"entities",
        "queries":[{"deterministicIds":["cyl"]}]}]});
    (
        topology::State::testing_faces(vec![face], vec![circle("low", 0.04), circle("high", 0.0)]),
        feature,
    )
}

#[test]
fn a_cylindrical_face_states_its_axis_radius_and_axial_extent_in_millimetres() {
    let (state, feature) = cylinder_state("CYLINDER");
    let cylinder = state.cylinder(&feature, "entities").unwrap();
    assert_eq!(cylinder.origin, [40.0, 0.0, 0.0]);
    assert_eq!(cylinder.axis, [-1.0, 0.0, 0.0]);
    assert!((cylinder.radius - 8.0).abs() < 1e-12);
    assert!((cylinder.low - 0.0).abs() < 1e-12 && (cylinder.high - 40.0).abs() < 1e-12);
}

#[test]
fn a_face_that_is_not_cylindrical_is_not_a_cylindrical_axis() {
    let (state, feature) = cylinder_state("PLANE");
    assert!(state
        .cylinder(&feature, "entities")
        .unwrap_err()
        .reason
        .contains("not cylindrical"));
}

fn assert_close(actual: [f64; 3], expected: [f64; 3]) {
    for (actual, expected) in actual.iter().zip(expected) {
        assert!((actual - expected).abs() < 1e-9, "{actual} vs {expected}");
    }
}

fn sample_ellipse(
    center: [f64; 3],
    normal: [f64; 3],
    major_axis: [f64; 3],
    radii: [f64; 2],
    angle: f64,
) -> topology::EdgeSample {
    let [major_radius, minor_radius] = radii;
    let minor = topology::cross(normal, major_axis);
    let at = |angle: f64| -> [f64; 3] {
        [0, 1, 2].map(|k| {
            center[k]
                + major_radius * angle.cos() * major_axis[k]
                + minor_radius * angle.sin() * minor[k]
        })
    };
    let edge = json!({
        "id": "e",
        "curve": {"type": "ELLIPSE", "origin": topology::point(center),
            "normal": topology::point(normal), "majorAxis": topology::point(major_axis),
            "majorRadius": major_radius, "minorRadius": minor_radius},
        "geometry": {"startPoint": topology::point(at(angle - 0.2)),
            "endPoint": topology::point(at(angle + 0.2)),
            "midPoint": topology::point(at(angle))},
    });
    topology::sample(&edge).unwrap()
}

#[test]
fn ellipse_edges_sample_the_point_and_tangent_from_the_equation() {
    let (a, b, t) = (0.04, 0.01, 0.7_f64);
    let sample = sample_ellipse([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [a, b], t);
    let point = [a * t.cos() * 1000.0, b * t.sin() * 1000.0, 0.0];
    assert_close(sample.interior, point);
    let derivative = [-a * t.sin(), b * t.cos(), 0.0];
    let length = derivative.iter().map(|v| v * v).sum::<f64>().sqrt();
    assert_close(sample.tangent, derivative.map(|v| v / length));
}

#[test]
fn ellipse_tangent_follows_a_rotated_frame_and_a_flipped_normal() {
    let diagonal = std::f64::consts::FRAC_1_SQRT_2;
    let (major_radius, minor_radius, angle) = (0.03_f64, 0.02_f64, 2.0_f64);
    let center = [0.01, 0.02, 0.03];
    let sample = sample_ellipse(
        center,
        [0.0, 0.0, -1.0],
        [diagonal, diagonal, 0.0],
        [major_radius, minor_radius],
        angle,
    );
    // The minor axis is normal x major = (diagonal, -diagonal, 0) for normal (0, 0, -1).
    let major = [diagonal, diagonal, 0.0];
    let minor = [diagonal, -diagonal, 0.0];
    let derivative: [f64; 3] = [0, 1, 2]
        .map(|k| -major_radius * angle.sin() * major[k] + minor_radius * angle.cos() * minor[k]);
    let length = derivative.iter().map(|v| v * v).sum::<f64>().sqrt();
    assert_close(sample.tangent, derivative.map(|v| v / length));
    let point: [f64; 3] = [0, 1, 2].map(|k| {
        1000.0
            * (center[k]
                + major_radius * angle.cos() * major[k]
                + minor_radius * angle.sin() * minor[k])
    });
    assert_close(sample.interior, point);
}

#[test]
fn ellipse_with_a_missing_field_names_it() {
    for (field, expected) in [
        ("majorAxis", "ellipse major axis is missing"),
        ("normal", "ellipse normal is missing"),
        (
            "majorRadius",
            "ellipse majorRadius is missing or not positive",
        ),
        (
            "minorRadius",
            "ellipse minorRadius is missing or not positive",
        ),
    ] {
        let edge = json!({
            "id": "e",
            "curve": {"type": "ELLIPSE", "origin": topology::point([0.0; 3]),
                "normal": topology::point([0.0, 0.0, 1.0]),
                "majorAxis": topology::point([1.0, 0.0, 0.0]),
                "majorRadius": 2.0, "minorRadius": 1.0},
            "geometry": {"startPoint": topology::point([0.0; 3]),
                "endPoint": topology::point([0.0; 3]),
                "midPoint": topology::point([2.0, 0.0, 0.0])},
        });
        let mut edge = edge;
        edge["curve"].as_object_mut().unwrap().remove(field);
        assert_eq!(topology::sample(&edge).unwrap_err(), expected);
    }
}

#[test]
fn unsupported_curve_types_name_the_stored_fields() {
    let edge = json!({
        "id": "e",
        "curve": {"type": "BSPLINE", "degree": 3},
        "geometry": {"startPoint": topology::point([0.0; 3]),
            "endPoint": topology::point([0.0; 3]),
            "midPoint": topology::point([0.0; 3])},
    });
    let reason = topology::sample(&edge).unwrap_err();
    assert!(reason.starts_with("BSPLINE input edges have no tangent rule"));
    assert!(reason.contains("degree, type"));
}

fn ellipse_edge(normal: [f64; 3], from: f64, to: f64) -> Value {
    let (a, b) = (0.02, 0.01);
    let at = |angle: f64| [a * angle.cos(), b * angle.sin(), 0.0];
    json!({
        "id": "e",
        "curve": {"type": "ELLIPSE", "origin": topology::point([0.0; 3]),
            "normal": topology::point(normal), "majorAxis": topology::point([1.0, 0.0, 0.0]),
            "majorRadius": a, "minorRadius": b},
        "geometry": {"startPoint": topology::point(at(from)),
            "endPoint": topology::point(at(to)),
            "midPoint": topology::point(at(std::f64::consts::FRAC_PI_4))},
    })
}

#[test]
fn ellipse_tangent_follows_the_stored_traversal_for_either_normal_sign() {
    let (a, b, t) = (0.02, 0.01, std::f64::consts::FRAC_PI_4);
    let derivative = [-a * t.sin(), b * t.cos(), 0.0];
    let length = derivative.iter().map(|v| v * v).sum::<f64>().sqrt();
    let forward = derivative.map(|v| v / length);
    for normal in [[0.0, 0.0, 1.0], [0.0, 0.0, -1.0]] {
        let ahead =
            topology::sample(&ellipse_edge(normal, 0.0, std::f64::consts::FRAC_PI_2)).unwrap();
        assert_close(ahead.tangent, forward);
        let back =
            topology::sample(&ellipse_edge(normal, std::f64::consts::FRAC_PI_2, 0.0)).unwrap();
        assert_close(back.tangent, forward.map(|v| -v));
    }
}

#[test]
fn a_closed_ellipse_edge_stays_unsampled() {
    let error =
        topology::sample(&ellipse_edge([0.0, 0.0, 1.0], 0.0, std::f64::consts::TAU)).unwrap_err();
    assert!(error.contains("traversal direction"), "{error}");
}

#[test]
fn a_closed_ellipse_reads_its_stored_start_tangent() {
    let mut edge = ellipse_edge([0.0, 0.0, 1.0], 0.0, std::f64::consts::TAU);
    let derivative = [-0.02_f64, 0.01, 0.0];
    let length = derivative[0].hypot(derivative[1]);
    let expected = derivative.map(|value| value / length);
    for sense in [-1.0, 1.0] {
        edge["geometry"]["startVector"] = topology::point([0.0, sense, 0.0]);
        let sample = topology::sample(&edge).unwrap();
        assert_close(sample.tangent, expected.map(|value| value * sense));
    }
    edge["geometry"]["startVector"] = topology::point([1.0, 0.0, 0.0]);
    assert!(topology::sample(&edge).unwrap_err().contains("not tangent"));
}

#[test]
fn intersection_edge_uses_two_stored_cylinders_and_its_start_tangent() {
    let y = 3.0_f64.sqrt() * 0.001;
    let edge = json!({"id":"e","curve":{"type":"ICURVE"},
        "geometry":{"startPoint":topology::point([0.001,y,0.0]),
        "midPoint":topology::point([0.001,y,0.001]),
        "endPoint":topology::point([0.001,y,0.002]),
        "startVector":topology::point([0.0,0.0,1.0])}});
    let face = |x| {
        json!({"surface":{"type":"CYLINDER",
        "origin":topology::point([x,0.0,0.0]),
        "axis":topology::point([0.0,0.0,1.0]),"radius":0.002},
        "loops":[{"coedges":[{"edgeId":"e"}]}]})
    };
    let mut faces = std::collections::BTreeMap::from([
        ("first".to_owned(), face(0.0)),
        ("second".to_owned(), face(0.002)),
    ]);
    let sample = topology::intersection_sample(&edge, &faces).unwrap();
    assert_close(sample.tangent, [0.0, 0.0, 1.0]);
    assert_close(sample.interior, [1.0, 3.0_f64.sqrt(), 1.0]);
    faces.get_mut("second").unwrap()["surface"]["type"] = json!("OTHER");
    assert!(topology::intersection_sample(&edge, &faces).is_none());
}

#[test]
fn absent_edge_in_earlier_states_is_classified() {
    assert_eq!(
        topology::absent_edge_case(3, &[0, 2], false),
        "earlier state only"
    );
}

#[test]
fn absent_edge_in_later_states_is_classified() {
    assert_eq!(topology::absent_edge_case(3, &[0, 5], false), "later state");
}

#[test]
fn absent_edge_in_own_result_is_classified() {
    assert_eq!(
        topology::absent_edge_case(3, &[4, 5], false),
        "feature own result"
    );
}

#[test]
fn absent_sketch_edge_is_classified() {
    assert_eq!(topology::absent_edge_case(3, &[], true), "sketch edge");
}

#[test]
fn absent_edge_without_captured_state_is_classified() {
    assert_eq!(
        topology::absent_edge_case(3, &[], false),
        "no captured state"
    );
}
