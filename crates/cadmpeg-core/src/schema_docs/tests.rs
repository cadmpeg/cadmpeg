// SPDX-License-Identifier: Apache-2.0
use serde_json::Value;

use super::check_descriptions;
use crate::json;

/// The findings in `schema` under a documented root.
fn findings(mut schema: Value) -> Vec<String> {
    schema["description"] = "Root.".into();
    check_descriptions(&schema)
}

#[test]
fn a_missing_or_blank_description_is_reported_at_the_root_and_on_properties() {
    let schema = json!({
        "properties": {
            "documented": {"type": "string", "description": "Text."},
            "missing": {"$ref": "#/$defs/A"},
            "blank/~": {"type": "string", "description": " \n"},
            "any": true,
        },
    });
    let mut found = check_descriptions(&schema);
    found.sort();
    assert_eq!(
        found,
        [
            "#",
            "#/properties/any",
            "#/properties/blank~1~0",
            "#/properties/missing"
        ]
    );
}

#[test]
fn a_definition_without_a_description_is_reported() {
    for keyword in ["$defs", "definitions"] {
        let schema = json!({
            keyword: {
                "Documented": {"type": "string", "description": "Text."},
                "Missing": {"type": "string"},
            },
        });
        assert_eq!(findings(schema), [format!("#/{keyword}/Missing")]);
    }
}

#[test]
fn a_union_variant_without_a_description_is_reported() {
    for keyword in ["oneOf", "anyOf"] {
        let schema = json!({
            keyword: [
                {"const": "documented", "description": "A name."},
                {"const": "missing"},
                {"type": "object", "properties": {"kind": {"const": "record"}}},
                {"type": "null"},
            ],
        });
        assert_eq!(
            findings(schema),
            [format!("#/{keyword}/1"), format!("#/{keyword}/2")]
        );
    }
}

#[test]
fn a_name_in_an_enum_list_is_a_variant_without_a_description() {
    let schema = json!({"type": ["string", "null"], "enum": ["a", "b", null]});
    assert_eq!(findings(schema), ["#/enum/0", "#/enum/1"]);
}

#[test]
fn an_option_needs_no_variant_description_and_its_schema_is_walked() {
    let schema = json!({
        "anyOf": [
            {"type": "object", "properties": {"field": {"type": "string"}}},
            {"type": "null"},
        ],
    });
    assert_eq!(findings(schema), ["#/anyOf/0/properties/field"]);
}

#[test]
fn a_tag_and_the_value_key_of_a_documented_variant_need_no_description() {
    let schema = json!({
        "oneOf": [{
            "description": "A variant.",
            "properties": {
                "kind": {"type": "string", "const": "variant"},
                "value": {"type": "object", "properties": {"inner": {"type": "string"}}},
            },
        }],
    });
    assert_eq!(
        findings(schema),
        ["#/oneOf/0/properties/value/properties/inner"]
    );
}

#[test]
fn only_the_value_key_beside_one_tag_of_a_documented_variant_is_exempt() {
    let tag = json!({"const": "variant"});
    let text = json!({"type": "string"});
    let cases = [
        (
            json!({"description": "A variant.", "properties": {"kind": tag, "data": text}}),
            vec!["#/oneOf/0/properties/data"],
        ),
        (
            json!({
                "description": "A variant.",
                "properties": {"kind": tag, "value": text, "other": {"description": "Other."}},
            }),
            vec!["#/oneOf/0/properties/value"],
        ),
        (
            json!({"properties": {"kind": tag, "value": text}}),
            vec!["#/oneOf/0", "#/oneOf/0/properties/value"],
        ),
        (
            json!({"description": "A variant.", "properties": {"value": text}}),
            vec!["#/oneOf/0/properties/value"],
        ),
    ];
    for (variant, expected) in cases {
        assert_eq!(findings(json!({"oneOf": [variant]})), expected);
    }
}

#[test]
fn every_subschema_position_is_walked() {
    let object = json!({"type": "object", "properties": {"field": {"type": "string"}}});
    for keyword in ["items", "additionalProperties", "not", "if", "then", "else"] {
        assert_eq!(
            findings(json!({keyword: object})),
            [format!("#/{keyword}/properties/field")]
        );
    }
    for keyword in ["items", "prefixItems", "allOf"] {
        assert_eq!(
            findings(json!({keyword: [object]})),
            [format!("#/{keyword}/0/properties/field")]
        );
    }
    assert_eq!(
        findings(json!({"patternProperties": {"^a$": object}})),
        ["#/patternProperties/^a$/properties/field"]
    );
}
