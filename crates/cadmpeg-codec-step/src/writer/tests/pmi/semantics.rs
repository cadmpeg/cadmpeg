// SPDX-License-Identifier: Apache-2.0
//! Datums, dimensions and geometric tolerances.

use super::{
    annotation, cube, face, faces, id, is, json, parse, references, round_trips, target, write,
    BTreeMap, PmiAnnotation, StepSchema, Value,
};

pub(super) fn length(value: f64) -> Value {
    cadmpeg_core::json!({"value": value, "quantity": "length"})
}

pub(super) fn nominal(value: f64) -> Value {
    cadmpeg_core::json!({"kind": "literal", "value": length(value)})
}

pub(super) fn datum(key: &str, names: &[&str]) -> PmiAnnotation {
    annotation(
        key,
        &faces(names),
        &cadmpeg_core::json!({"kind": "datum", "identification": key}),
    )
}

/// A dimension with the members `members`.
pub(super) fn dimension(key: &str, names: &[&str], kind: &str, members: &Value) -> PmiAnnotation {
    let mut definition = cadmpeg_core::json!({
        "kind": "dimension",
        "dimension": {"kind": kind},
        "modifiers": [],
    });
    let rows = definition.as_object_mut().expect("object");
    for (name, value) in members.as_object().expect("object") {
        rows.insert(name.clone(), value.clone());
    }
    let mut annotation = annotation(key, &faces(names), &definition);
    // The name of a size states its category.
    if matches!(
        kind,
        "diameter" | "radius" | "spherical_diameter" | "spherical_radius"
    ) {
        annotation.name = None;
    }
    annotation
}

/// A tolerance of 0.1 mm with the members `members`.
pub(super) fn tolerance(key: &str, names: &[&str], kind: &str, members: &Value) -> PmiAnnotation {
    let mut definition = cadmpeg_core::json!({
        "kind": "geometric_tolerance",
        "tolerance": {"kind": kind},
        "magnitude": length(0.1),
        "modifiers": [],
        "zones": [],
    });
    let rows = definition.as_object_mut().expect("object");
    for (name, value) in members.as_object().expect("object") {
        rows.insert(name.clone(), value.clone());
    }
    annotation(key, &faces(names), &definition)
}

/// The subtypes of `geometric_tolerance_with_datum_reference`, whose
/// `datum_system` is a set of one or more.
pub(super) const NEED_DATUMS: [&str; 8] = [
    "coaxiality",
    "angularity",
    "perpendicularity",
    "parallelism",
    "concentricity",
    "symmetry",
    "circular_runout",
    "total_runout",
];

pub(super) fn none() -> Value {
    cadmpeg_core::json!({})
}

#[test]
fn every_datum_target_form_reads_back() {
    let placement = cadmpeg_core::json!([
        [0.0, -1.0, 0.0, 5.0],
        [1.0, 0.0, 0.0, 6.0],
        [0.0, 0.0, 1.0, 10.0]
    ]);
    let forms = [
        cadmpeg_core::json!({"kind": "point"}),
        cadmpeg_core::json!({"kind": "line", "length": 4.0}),
        cadmpeg_core::json!({"kind": "line", "length": 5.0}),
        cadmpeg_core::json!({"kind": "rectangle", "length": 4.0, "width": 2.0}),
        cadmpeg_core::json!({"kind": "rectangle", "length": 5.0, "width": 2.0}),
        cadmpeg_core::json!({"kind": "circle", "diameter": 4.0}),
        cadmpeg_core::json!({"kind": "circle", "diameter": 5.0}),
        cadmpeg_core::json!({"kind": "circular_curve", "diameter": 4.0}),
        cadmpeg_core::json!({"kind": "area"}),
        cadmpeg_core::json!({"kind": "curve"}),
        cadmpeg_core::json!({"kind": "native", "codec": "step", "value": {"kind": "text", "value": "free form"}}),
    ];
    let mut annotations = vec![datum("A", &["bottom"]), datum("B", &[])];
    for (index, form) in forms.iter().enumerate() {
        let mut definition = cadmpeg_core::json!({
            "kind": "datum_target",
            "form": form,
            "identification": (index + 1).to_string(),
            "basis": [],
        });
        let rows = definition.as_object_mut().expect("object");
        if index % 2 == 0 {
            rows.insert("datum".into(), id("B").into());
        }
        if index < 8 {
            rows.insert("placement".into(), placement.clone());
        } else {
            let edge = target("edge", &index.to_string());
            rows.insert("basis".into(), vec![edge].into());
        }
        if index == 1 {
            let movable = cadmpeg_core::json!({"direction": [0.0, 0.0, 1.0]});
            rows.insert("movable".into(), movable);
        }
        let key = format!("target {index}");
        annotations.push(annotation(&key, &faces(&["top"]), &definition));
    }
    round_trips(&cube(annotations));
}

#[test]
fn a_datum_system_reads_back_its_compartments_and_modifiers() {
    let reference = |key: &str, precedence: u32, modifiers: Value| cadmpeg_core::json!({"datum": id(key), "precedence": precedence, "modifiers": modifiers});
    let common = |key: &str, modifiers: Value| cadmpeg_core::json!({"datum": id(key), "precedence": 2, "modifiers": modifiers});
    let system = |references: &Value| cadmpeg_core::json!({"kind": "datum_system", "references": references});
    let none = Value::Array(Vec::new());
    let references = cadmpeg_core::json!([
        reference(
            "A",
            1,
            cadmpeg_core::json!([{"kind": "maximum_material_requirement"}, {"kind": "distance", "distance": 0.2}])
        ),
        common("B", cadmpeg_core::json!([{"kind": "translation"}])),
        common("C", none.clone()),
        reference("D", 3, none.clone()),
    ]);
    round_trips(&cube(vec![
        datum("A", &["bottom", "top"]),
        datum("B", &["front"]),
        datum("C", &["left"]),
        datum("D", &["front"]),
        annotation("system", &none, &system(&references)),
        tolerance(
            "position",
            &["right"],
            "position",
            &cadmpeg_core::json!({"datum_system": id("system")}),
        ),
    ]));
}

#[test]
fn a_tolerance_without_a_magnitude_reads_back() {
    let mut unstated = tolerance("flatness", &["top"], "flatness", &none());
    if let cadmpeg_ir::pmi::PmiDefinition::GeometricTolerance { magnitude, .. } =
        &mut unstated.definition
    {
        *magnitude = None;
    }
    round_trips(&cube(vec![unstated]));
}

#[test]
fn every_dimension_reads_back() {
    let along = cadmpeg_core::json!({"kind": "direction", "value": [0.0, 0.6, 0.8]});
    let fit = cadmpeg_core::json!({
        "form_variance": "H", "zone": "hole", "grade": "7", "source": {"kind": "iso286"}
    });
    let mut annotations = vec![
        datum("A", &["bottom"]),
        dimension(
            "size",
            &["top"],
            "size",
            &cadmpeg_core::json!({"nominal": nominal(10.0)}),
        ),
        dimension("none", &["bottom"], "size", &none()),
        dimension("two", &["top", "left"], "size", &none()),
        dimension("diameter", &["front"], "diameter", &none()),
        dimension("radius", &["back"], "radius", &none()),
        dimension("sd", &["left"], "spherical_diameter", &none()),
        dimension("sr", &["right"], "spherical_radius", &none()),
        dimension(
            "location",
            &["left", "front", "right"],
            "location",
            &cadmpeg_core::json!({"first_side": 2, "nominal": nominal(10.0), "along": along}),
        ),
        dimension(
            "from the datum",
            &["bottom", "top"],
            "location",
            &cadmpeg_core::json!({"first_side": 1}),
        ),
        dimension(
            "one face on both sides",
            &["top", "top"],
            "location",
            &cadmpeg_core::json!({"first_side": 1}),
        ),
        dimension(
            "directed",
            &["left", "right"],
            "directed_location",
            &cadmpeg_core::json!({"first_side": 1}),
        ),
    ];
    for selection in ["small", "large", "equal"] {
        let members = cadmpeg_core::json!({
            "angle_selection": selection,
            "nominal": {"kind": "literal", "value": {"value": 0.5, "quantity": "angle"}},
        });
        let key = format!("{selection} size");
        annotations.push(dimension(&key, &["top"], "angular_size", &members));
        let mut members = members;
        members["first_side"] = 1.into();
        let key = format!("{selection} location");
        annotations.push(dimension(
            &key,
            &["top", "left"],
            "angular_location",
            &members,
        ));
    }
    let tolerances = [
        cadmpeg_core::json!({"kind": "deviations", "value": {"lower": -0.1, "upper": 0.2}}),
        cadmpeg_core::json!({"kind": "basic"}),
        cadmpeg_core::json!({"kind": "single_limit", "value": "minimum"}),
        cadmpeg_core::json!({"kind": "single_limit", "value": "maximum"}),
        cadmpeg_core::json!({"kind": "fit", "value": {"fit": fit}}),
        cadmpeg_core::json!({"kind": "fit", "value": {"fit": fit, "deviations": {"kind": "unchecked", "lower": 0.0, "upper": 0.5}}}),
    ];
    for (index, tolerance) in tolerances.iter().enumerate() {
        let members = cadmpeg_core::json!({"nominal": nominal(10.0), "tolerance": tolerance});
        let key = format!("tolerance {index}");
        annotations.push(dimension(&key, &["top"], "size", &members));
    }
    let modifiers = cadmpeg_core::json!([
        {"kind": "reference"},
        {"kind": "statistical"},
        {"kind": "controlled_radius"},
        {"kind": "envelope"},
        {"kind": "independency"},
        {"kind": "native", "codec": "step", "value": {"kind": "text", "value": "square"}},
    ]);
    for (key, modifiers) in [
        ("envelope", cadmpeg_core::json!([modifiers[3]])),
        ("independency", cadmpeg_core::json!([modifiers[4]])),
        ("all modifiers", modifiers.clone()),
    ] {
        let members = cadmpeg_core::json!({"nominal": nominal(10.0), "modifiers": modifiers});
        annotations.push(dimension(key, &["top"], "size", &members));
    }
    let limits = cadmpeg_core::json!({"lower": -0.5, "upper": 0.25});
    let mut shown = dimension(
        "limits",
        &["top"],
        "size",
        &cadmpeg_core::json!({"nominal": nominal(10.0), "tolerance": {"kind": "deviations", "value": limits}}),
    );
    shown.source_settings = json::from_value(cadmpeg_core::json!({
        "step:tolerance_display": {"kind": "text", "value": {"kind": "literal", "value": "limits"}}
    }))
    .expect("settings");
    annotations.push(shown);
    annotations.push(dimension(
        "basic without a nominal",
        &["top"],
        "size",
        &cadmpeg_core::json!({"tolerance": {"kind": "basic"}}),
    ));
    annotations.push(dimension(
        "exact with deviations",
        &["top"],
        "size",
        &cadmpeg_core::json!({
            "nominal": nominal(10.0),
            "tolerance": {"kind": "deviations", "value": {"lower": -0.5, "upper": 0.25}},
            "modifiers": [{"kind": "theoretically_exact"}],
        }),
    ));
    annotations.push(dimension(
        "exact with one limit",
        &["top"],
        "size",
        &cadmpeg_core::json!({
            "nominal": nominal(10.0),
            "tolerance": {"kind": "single_limit", "value": "maximum"},
            "modifiers": [{"kind": "theoretically_exact"}],
        }),
    ));
    round_trips(&cube(annotations));
}

#[test]
fn a_length_along_a_path_reads_back() {
    let path = |edges: &[&str]| {
        let path = edges.iter().map(|edge| target("edge", edge));
        cadmpeg_core::json!({"kind": "curve_length", "path": path.collect::<Vec<_>>()})
    };
    let along = |key: &str, names: &[&str], edges: &[&str], members: &Value| {
        let mut members = members.clone();
        members["dimension"] = path(edges);
        dimension(key, names, "size", &members)
    };
    let mut unnamed = along("unnamed", &["left"], &[], &none());
    unnamed.name = None;
    round_trips(&cube(vec![
        along("size", &["top"], &["1", "2"], &none()),
        along(
            "location",
            &["left", "right"],
            &["0"],
            &cadmpeg_core::json!({"first_side": 1, "nominal": nominal(10.0)}),
        ),
        unnamed,
    ]));
}

#[test]
fn every_geometric_tolerance_reads_back() {
    let kinds = [
        "straightness",
        "flatness",
        "roundness",
        "cylindricity",
        "coaxiality",
        "line_profile",
        "surface_profile",
        "angularity",
        "perpendicularity",
        "parallelism",
        "position",
        "concentricity",
        "symmetry",
        "circular_runout",
        "total_runout",
    ];
    let reference = cadmpeg_core::json!({"datum": id("A"), "precedence": 1, "modifiers": []});
    let system = cadmpeg_core::json!({"kind": "datum_system", "references": [reference]});
    let mut annotations = vec![
        datum("A", &["bottom"]),
        annotation("system", &Value::Array(Vec::new()), &system),
    ];
    annotations.extend(kinds.map(|kind| {
        let mut members = none();
        if NEED_DATUMS.contains(&kind) {
            members["datum_system"] = id("system").into();
        }
        tolerance(kind, &["top"], kind, &members)
    }));
    let projection = cadmpeg_core::json!({
        "boundaries": [face("left"), face("right")],
        "end": [face("front"), face("back")],
        "length": 5.0,
        "offset": 1.5,
    });
    let plain = cadmpeg_core::json!({
        "boundaries": [], "end": [face("bottom")], "length": 2.0
    });
    let zones = cadmpeg_core::json!([
        {"form": {"kind": "cylindrical_or_circular"}, "projections": [projection, plain]},
        {"form": {"kind": "spherical"}, "projections": []},
        {"form": {"kind": "native", "codec": "step", "value": {"kind": "text", "value": "square"}}, "projections": []},
    ]);
    let on = |key: &str, of: &str| {
        let mut row = tolerance(key, &[], "straightness", &none());
        row.targets = json::from_value(cadmpeg_core::json!([
            {"entity": {"kind": "annotation", "annotation": id(of)}}
        ]))
        .expect("target");
        row
    };
    annotations.extend([
        tolerance(
            "zones",
            &["top"],
            "position",
            &cadmpeg_core::json!({"zones": zones}),
        ),
        tolerance(
            "modifiers",
            &["bottom", "top"],
            "position",
            &cadmpeg_core::json!({"modifiers": [{"kind": "maximum_material_requirement"}, {"kind": "free_state"}]}),
        ),
        tolerance(
            "around",
            &["left", "right"],
            "surface_profile",
            &cadmpeg_core::json!({"modifiers": [{"kind": "all_around"}]}),
        ),
        tolerance(
            "unit",
            &["top"],
            "flatness",
            &cadmpeg_core::json!({
                "defined_unit": length(25.0),
                "defined_area_unit": {"kind": "rectangular"},
                "defined_area_second_unit": length(50.0),
            }),
        ),
        tolerance(
            "unequal",
            &["top"],
            "surface_profile",
            &cadmpeg_core::json!({"displacement": 0.02, "maximum_upper": 0.3, "modifiers": [{"kind": "maximum_material_requirement"}]}),
        ),
        tolerance("upper", &["left"], "position", &none()),
        tolerance(
            "lower",
            &["left"],
            "position",
            &cadmpeg_core::json!({"composite_of": id("upper")}),
        ),
        dimension("size", &["right"], "size", &none()),
        on("of a size", "size"),
    ]);
    round_trips(&cube(annotations));
}

#[test]
fn every_target_kind_reads_back() {
    let ir = cube(Vec::new());
    let body = ir.geometry.bodies[0].id.to_string();
    let mut annotations = Vec::new();
    for (kind, id) in [
        ("body", body.rsplit_once('#').expect("body").1),
        ("face", "top"),
        ("edge", "0"),
        ("vertex", "3"),
    ] {
        let mut row = tolerance(kind, &[], "flatness", &none());
        row.targets = vec![json::from_value(target(kind, id)).expect("target")];
        annotations.push(row);
    }
    round_trips(&cube(annotations));
}

/// Each aspect identifies the items of its own annotation, and an item that
/// several annotations name keeps all of them.
#[test]
fn faces_on_one_aspect_stay_on_one_aspect() {
    let ir = cube(vec![
        datum("A", &["top", "bottom"]),
        tolerance("both", &["top", "bottom"], "flatness", &none()),
        tolerance("top", &["top"], "flatness", &none()),
        dimension("top size", &["top"], "size", &none()),
    ]);
    round_trips(&ir);
    let (text, _) = write(&ir, StepSchema::Ap242Edition3);
    let exchange = parse(&text);
    let mut aspects = BTreeMap::<u64, Vec<usize>>::new();
    for record in exchange.records().values() {
        if is(record, "ITEM_IDENTIFIED_REPRESENTATION_USAGE")
            || is(record, "GEOMETRIC_ITEM_SPECIFIC_USAGE")
        {
            let parameters = &record.partials.first().parameters;
            let aspect = references(&parameters[2])[0];
            let items = references(&parameters[4]).len();
            aspects.entry(aspect).or_default().push(items);
        }
    }
    let mut items = aspects.into_values().collect::<Vec<_>>();
    items.sort();
    assert_eq!(items, [[1], [2]]);
}
