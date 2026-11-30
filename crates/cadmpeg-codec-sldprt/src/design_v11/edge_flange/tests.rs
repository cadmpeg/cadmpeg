use super::*;
use cadmpeg_ir::design::selection::Picked;

const TOLERANCE: f64 = 1.0e-12;

fn feature() -> FeatureId {
    FeatureId::mint("sldprt:model:feature#900:7").expect("a feature id")
}

fn built() -> (FeatureInputTopology, Picked) {
    input_topology(&feature(), [0.0, 30.0, 1.5], [40.0, 30.0, 1.5]).expect("an input topology")
}

#[test]
fn the_input_topology_holds_the_one_picked_edge() {
    let (input, _) = built();
    assert_eq!(input.input_of, feature());
    assert_eq!(input.edges.len(), 1);
    assert_eq!(input.vertices.len(), 2);
    assert_eq!(input.edge_geometry.len(), 1);
    let sample = &input.edge_geometry[0];
    assert_eq!(sample.edge, input.edges[0]);
    let middle = sample.interior.get();
    assert_eq!([middle.x, middle.y, middle.z], [20.0, 30.0, 1.5]);
    let start = sample.start.expect("the start vertex").get();
    let end = sample.end.expect("the end vertex").get();
    assert_eq!([start.x, start.y, start.z], [0.0, 30.0, 1.5]);
    assert_eq!([end.x, end.y, end.z], [40.0, 30.0, 1.5]);
    let tangent = *sample.tangent.expect("a tangent").as_raw();
    assert!((tangent.x - 1.0).abs() < TOLERANCE);
    assert!(tangent.y.abs() < TOLERANCE && tangent.z.abs() < TOLERANCE);
}

#[test]
fn the_pick_names_the_edge_and_witnesses_its_sample() {
    let (input, picked) = built();
    assert_eq!(
        picked.target,
        PickTarget::Native {
            within: Some(NativeOwner::Feature(feature())),
        }
    );
    let native = picked.native.expect("a native name");
    assert_eq!(
        native.value,
        NativeNameValue::Text(NonBlankString::new(input.edges[0].as_str()).expect("text"))
    );
    let witness = picked.witness.expect("a witness");
    assert_eq!(witness.point, Some(input.edge_geometry[0].interior));
    assert_eq!(witness.direction, input.edge_geometry[0].tangent);
    assert_eq!(
        witness.endpoints,
        input.edge_geometry[0]
            .start
            .zip(input.edge_geometry[0].end)
            .map(|(a, b)| [a, b])
    );
}

#[test]
fn a_zero_length_edge_has_no_input_topology() {
    assert!(input_topology(&feature(), [1.0, 2.0, 3.0], [1.0, 2.0, 3.0]).is_none());
}

#[test]
fn the_note_names_each_flange_and_its_reason() {
    assert!(note(&[]).is_none());
    let text = note(&[(feature(), "no wall")]).expect("a note").message;
    assert!(text.contains("1 sheet-metal edge flanges"));
    assert!(text.contains("#900:7 (no wall)"));
}

const STATED_LENGTH: f64 = 12.5;
const STATED_ANGLE: f64 = 1.25;

fn stated(id: &str, kind: &serde_json::Value, value: f64) -> DesignParameter {
    cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
        "id": id,
        "scope": "sldprt:model:product-definition#root",
        "name": "D7",
        "kind": {"kind": "quantity", "value": kind},
        "definition": {"kind": "expression", "value": {"kind": "neutral",
            "value": {"text": "1", "refs": [], "measures": []}}},
        "value": {"kind": "number", "value": value},
        "native_options": {},
        "source_settings": {},
    }))
    .expect("a design parameter")
}

#[test]
fn a_dimension_reads_the_number_of_its_design_parameter_by_quantity() {
    let length = stated(
        "sldprt:model:parameter#900:7:0",
        &cadmpeg_core::json!({"length": 1, "mass": 0, "angle": 0, "time": 0}),
        STATED_LENGTH,
    );
    let angle = stated(
        "sldprt:model:parameter#900:7:1",
        &cadmpeg_core::json!({"length": 0, "mass": 0, "angle": 1, "time": 0}),
        STATED_ANGLE,
    );
    let (length_id, angle_id) = (length.id.clone(), angle.id.clone());
    let parameters = [length, angle];
    assert_eq!(length_of(&parameters, &length_id), Some(STATED_LENGTH));
    assert_eq!(angle_of(&parameters, &angle_id), Some(STATED_ANGLE));
    assert_eq!(length_of(&parameters, &angle_id), None);
    assert_eq!(angle_of(&parameters, &length_id), None);
}
