// SPDX-License-Identifier: Apache-2.0
use std::collections::BTreeSet;

/// The schema types that the walks of the module read `native_ref` from. A
/// type that gains the field joins its walk and this list.
const WALKED: [&str; 30] = [
    "AppearanceBinding",
    "Arrangement",
    "Asset",
    "CurrentState",
    "DeclaredMeasure",
    "DesignConfiguration",
    "DesignParameter",
    "Drawing",
    "Evaluation",
    "Feature",
    "FunctionStep",
    "Link",
    "Occurrence",
    "Operation",
    "PlanarSketchConstraint",
    "PlanarSketchEntity",
    "PmiAnnotation",
    "PresentationLayer",
    "Preset",
    "ProductDefinition",
    "Program",
    "Setup",
    "SheetMetalRule",
    "Sketch",
    "SpatialSketch",
    "SpatialSketchConstraint",
    "SpatialSketchEntity",
    "Spreadsheet",
    // The arm `Linked` holds the fields of its `Link`.
    "StoredOrigin",
    "Tool",
];

fn states_native_ref(schema: &serde_json::Value) -> bool {
    match schema {
        serde_json::Value::Object(fields) => {
            fields
                .get("properties")
                .is_some_and(|properties| properties.get("native_ref").is_some())
                || fields.values().any(states_native_ref)
        }
        serde_json::Value::Array(values) => values.iter().any(states_native_ref),
        _ => false,
    }
}

#[test]
fn the_walks_read_each_type_that_states_a_native_ref() {
    let schema: serde_json::Value = serde_json::from_str(crate::CADIR_JSON_SCHEMA).unwrap();
    let stating: BTreeSet<&str> = schema["$defs"]
        .as_object()
        .unwrap()
        .iter()
        .filter(|(_, definition)| states_native_ref(definition))
        .map(|(name, _)| name.as_str())
        .collect();
    assert_eq!(stating, BTreeSet::from(WALKED));
}
