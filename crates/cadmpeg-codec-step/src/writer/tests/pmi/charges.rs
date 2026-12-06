// SPDX-License-Identifier: Apache-2.0
//! What the writer drops or reduces, and charges.

use super::{annotation, charged, cube, faces, read, write, StepLossCode, StepSchema, Value};

const PLANE: &str = "[[1.0,0.0,0.0,0.0],[0.0,1.0,0.0,0.0],[0.0,0.0,1.0,0.0]]";

/// Asserts that one annotation of `definition` is charged with `code` and a
/// message that holds `what`.
fn is_charged(targets: &Value, definition: &str, code: StepLossCode, what: &str) {
    let definition = definition.replace("PLANE", PLANE);
    let definition: Value = serde_json::from_str(&definition).expect("definition");
    let ir = cube(vec![annotation("subject", targets, &definition)]);
    let (text, report) = write(&ir, StepSchema::Ap242Edition3);
    let charged = charged(&report);
    assert!(
        charged
            .iter()
            .any(|(charged, message)| *charged == code && message.contains(what)),
        "{what}: {charged:#?}\n{text}"
    );
    let written = read(&text).model.pmi.len();
    let dropped = code == StepLossCode::PmiAnnotationNotWritten;
    assert_eq!(written, usize::from(!dropped), "{what}");
}

#[test]
fn an_annotation_that_is_not_written_is_charged() {
    let top = faces(&["top"]);
    let two = faces(&["top", "left"]);
    let dimension = |rest: &str| format!(r#"{{"kind":"dimension","modifiers":[],{rest}}}"#);
    let tolerance = |rest: &str| {
        format!(
            r#"{{"kind":"geometric_tolerance","magnitude":{{"value":0.1,"quantity":"length"}},"zones":[],{rest}}}"#
        )
    };
    let drawn = |rest: &str| {
        format!(r#"{{"kind":"presentation","semantics":[],"curves":[],"assets":[],{rest}}}"#)
    };
    for (targets, definition, what) in [
        (
            &two,
            dimension(r#""dimension":{"kind":"location"}"#),
            "does not state its sides",
        ),
        (
            &two,
            dimension(r#""dimension":{"kind":"angular_location"},"angle_selection":"large""#),
            "does not state its sides",
        ),
        (&top, dimension(r#""dimension":{"kind":"area"}"#), "area"),
        (
            &top,
            dimension(r#""dimension":{"kind":"ordinate"}"#),
            "ordinate",
        ),
        (
            &top,
            tolerance(
                r#""modifiers":[],"tolerance":{"kind":"native","codec":"step","value":{"kind":"text","value":"vendor"}}"#,
            ),
            "no entity for the characteristic",
        ),
        (
            &top,
            tolerance(
                r#""modifiers":[{"kind":"native","codec":"step","value":{"kind":"text","value":"vendor"}}],"tolerance":{"kind":"flatness"}"#,
            ),
            "no name for a modifier",
        ),
        (
            &top,
            tolerance(r#""modifiers":[{"kind":"all_around"}],"tolerance":{"kind":"flatness"}"#),
            "all-around",
        ),
        (
            &top,
            tolerance(
                r#""modifiers":[],"tolerance":{"kind":"flatness"},"defined_area_unit":{"kind":"native","codec":"step","value":{"kind":"text","value":"vendor"}}"#,
            ),
            "unit area",
        ),
        (
            &top,
            r#"{"kind":"datum_system","references":[]}"#.into(),
            "no datum reference",
        ),
        (&top, drawn(r#""text":"note""#), "draws nothing"),
        (
            &top,
            drawn(r#""placement":{"kind":"plane","value":{"plane":PLANE}}"#),
            "draws nothing",
        ),
        (
            &top,
            drawn(
                r#""text":"t","placement":{"kind":"drawing","value":{"on":"test:drawing:sheet#1"}}"#,
            ),
            "on a drawing",
        ),
        (
            &top,
            dimension(
                r#""dimension":{"kind":"linear"},"measured":{"kind":"sheet","value":"test:drawing:sheet#1"}"#,
            ),
            "measures a sheet",
        ),
    ] {
        is_charged(
            targets,
            &definition,
            StepLossCode::PmiAnnotationNotWritten,
            what,
        );
    }
}

#[test]
fn a_part_that_is_not_written_is_charged() {
    let top = faces(&["top"]);
    let two = faces(&["top", "left"]);
    let none = faces(&[]);
    let mesh = Value::Array(vec![cadmpeg_core::json!({
        "entity": {"kind": "external", "document": "other", "object": "7"}
    })]);
    let dimension = |rest: &str| {
        let modifiers = if rest.contains("modifiers") {
            ""
        } else {
            r#""modifiers":[],"#
        };
        format!(r#"{{"kind":"dimension",{modifiers}{rest}}}"#)
    };
    let drawn = |rest: &str| {
        format!(
            r#"{{"kind":"presentation","semantics":[],"curves":[],"assets":[],"text":"t","placement":{{"kind":"plane","value":{{"plane":PLANE}}}},{rest}}}"#
        )
    };
    let point = |kind: &str| {
        format!(
            r#"{{"kind":"datum_target","form":{{"kind":"{kind}"}},{}}}"#,
            r#""basis":[],"movable":{}"#
        )
    };
    for (targets, definition, what) in [
        (
            &top,
            dimension(r#""dimension":{"kind":"angular_size"}"#),
            "angle selection",
        ),
        (
            &none,
            dimension(r#""dimension":{"kind":"size"}"#),
            "no item stands for it",
        ),
        (
            &top,
            dimension(r#""dimension":{"kind":"size"},"decimals":3"#),
            "number of decimals",
        ),
        (
            &top,
            dimension(r#""dimension":{"kind":"diameter"}"#),
            "states its category",
        ),
        (
            &top,
            dimension(
                r#""dimension":{"kind":"size"},"modifiers":[{"kind":"native","codec":"sldprt","value":{"kind":"integers","value":[7]}}]"#,
            ),
            "a modifier of a dimension, which STEP has no name for",
        ),
        (
            &top,
            dimension(
                r#""dimension":{"kind":"size"},"modifiers":[{"kind":"native","codec":"sldprt","value":{"kind":"text","value":"theoretical"}}]"#,
            ),
            "a modifier of a dimension, which STEP has no name for",
        ),
        (
            &top,
            dimension(
                r#""dimension":{"kind":"size"},"tolerance":{"kind":"general"},"modifiers":[{"kind":"theoretically_exact"}]"#,
            ),
            "the note theoretical beside a tolerance",
        ),
        (
            &top,
            dimension(
                r#""dimension":{"kind":"size"},"modifiers":[{"kind":"native","codec":"step","value":{"kind":"text","value":"theoretical"}}]"#,
            ),
            "the note theoretical beside a tolerance",
        ),
        (
            &top,
            dimension(r#""dimension":{"kind":"size"},"along":{"kind":"sheet_x"}"#),
            "axis of the sheet",
        ),
        (
            &top,
            dimension(
                r#""dimension":{"kind":"native","codec":"step","value":{"kind":"text","value":"vendor"}},"tolerance":{"kind":"deviations","value":{"lower":-0.1,"upper":0.1}}"#,
            ),
            "deviations of a dimension whose quantity is not stated",
        ),
        (&top, point("point"), "which has no direction"),
        (&top, drawn(r#""form":{"kind":"note"}"#), "form of a note"),
        (
            &top,
            drawn(r#""form":{"kind":"leader","path":[]}"#),
            "form of a leader",
        ),
        (
            &top,
            drawn(r#""form":{"kind":"balloon"}"#),
            "form of a balloon",
        ),
        (
            &top,
            drawn(r#""text_style":{"height":3.5}"#),
            "height of its text",
        ),
        (
            &top,
            drawn(r#""form":{"kind":"dimension","anchors":[[1.0,2.0]]}"#),
            "lines of a dimension",
        ),
        (
            &top,
            drawn(r#""form":{"kind":"dimension","anchors":[],"number_format":{"decimals":2}}"#),
            "number format",
        ),
        (
            &mesh,
            drawn(r#""form":{"kind":"dimension","anchors":[]}"#),
            "no item in the file",
        ),
    ] {
        is_charged(
            targets,
            &definition,
            StepLossCode::PmiAnnotationReduced,
            what,
        );
    }
    for kind in ["linear", "extent"] {
        let definition = dimension(&format!(r#""dimension":{{"kind":"{kind}"}}"#));
        is_charged(
            &two,
            &definition,
            StepLossCode::PmiDimensionKindAssumed,
            "assumed",
        );
    }
}

#[test]
fn text_at_a_point_is_charged_for_the_axes_that_it_does_not_state() {
    let definition = r#"{"kind":"presentation","semantics":[],"curves":[],"assets":[],
        "text":"t","placement":{"kind":"point","value":[1.0,2.0,3.0]}}"#;
    is_charged(
        &faces(&[]),
        definition,
        StepLossCode::PmiAnnotationReduced,
        "its point states no axes",
    );
}

/// A semantic annotation that is marked, and one whose visibility is stated.
#[test]
fn a_mark_and_a_visibility_are_charged() {
    let definition = cadmpeg_core::json!({"kind": "datum", "identification": "A"});
    let mut row = annotation("A", &faces(&["top"]), &definition);
    row.visible = Some(false);
    row.unstated = Some(cadmpeg_ir::topology::Unstated::Members);
    let (_, report) = write(&cube(vec![row]), StepSchema::Ap242Edition3);
    let charged = charged(&report);
    for what in [
        "the mark that its source states more",
        "the visibility of a semantic",
    ] {
        assert!(
            charged.iter().any(|(code, message)| {
                *code == StepLossCode::PmiAnnotationReduced && message.contains(what)
            }),
            "{charged:#?}"
        );
    }
}

/// No distance from a feature to itself is written for a location whose sides
/// the document does not state.
#[test]
fn a_location_without_sides_is_not_written_on_one_aspect() {
    let definition = cadmpeg_core::json!({
        "kind": "dimension", "dimension": {"kind": "location"}, "modifiers": [],
    });
    let ir = cube(vec![annotation("d", &faces(&["top", "left"]), &definition)]);
    let (text, report) = write(&ir, StepSchema::Ap242Edition3);
    assert!(!text.contains("DIMENSIONAL_LOCATION"), "{text}");
    assert!(matches!(
        charged(&report)[..],
        [(StepLossCode::PmiAnnotationNotWritten, _)]
    ));
}
