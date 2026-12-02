// SPDX-License-Identifier: Apache-2.0
//! Presentations: text, strokes, meshes, leaders and dimension displays.

use super::{
    annotation, canonical, charged, cube, faces, id, json, parse, read, references, round_trips,
    target, write, CadIr, Meshed, PmiAnnotation, StepLossCode, StepSchema, Value, EDITIONS,
};

use cadmpeg_ir::geometry::analytic::LineCurve;
use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::ids::CurveId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::pmi::{Placement, PmiDefinition};
use cadmpeg_ir::tessellation::{Tessellation, TessellationId, TessellationMesh};

/// A plane with its x axis along y and its y axis along z.
fn plane() -> Value {
    cadmpeg_core::json!([
        [0.0, 0.0, 1.0, 10.0],
        [1.0, 0.0, 0.0, 20.0],
        [0.0, 1.0, 0.0, 30.0]
    ])
}

pub(super) fn placed(at: Option<[f64; 2]>) -> Value {
    let mut value = cadmpeg_core::json!({"plane": plane()});
    if let Some(at) = at {
        value["at"] = at.to_vec().into();
    }
    cadmpeg_core::json!({"kind": "plane", "value": value})
}

/// A presentation with the members `members`.
pub(super) fn presentation(key: &str, targets: &Value, members: &Value) -> PmiAnnotation {
    let mut definition = cadmpeg_core::json!({
        "kind": "presentation", "semantics": [], "curves": [], "assets": []
    });
    let rows = definition.as_object_mut().expect("object");
    for (name, value) in members.as_object().expect("object") {
        rows.insert(name.clone(), value.clone());
    }
    annotation(key, targets, &definition)
}

fn no_targets() -> Value {
    Value::Array(Vec::new())
}

pub(super) fn size(key: &str) -> PmiAnnotation {
    annotation(
        key,
        &faces(&["top"]),
        &cadmpeg_core::json!({
            "kind": "dimension",
            "dimension": {"kind": "size"},
            "nominal": {"kind": "literal", "value": {"value": 10.0, "quantity": "length"}},
            "modifiers": [],
        }),
    )
}

fn line(id: &str, x: f64) -> Curve {
    let line = LineCurve::try_new(Point3::new(x, 40.0, 50.0), Vector3::new(0.0, 1.0, 0.0));
    let mut curve = Curve {
        id: CurveId::mint(id).expect("identity"),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Line(line.expect("line"))),
        source_object: Some(cadmpeg_ir::SourceObjectAssociation {
            format: cadmpeg_ir::codec_id!("step"),
            geometry_role: None,
            object_id: cadmpeg_core::nonblank_literal!("1"),
            instance_path: Vec::new(),
        }),
        parameter_range: None,
    };
    curve.parameter_range = json::from_value(cadmpeg_core::json!([0.0, 7.0])).expect("range");
    curve
}

fn drawn(annotations: Vec<PmiAnnotation>) -> CadIr {
    let mut ir = cube(annotations);
    ir.geometry.curves.push(line("test:pmi:curve#1", 1.0));
    ir.geometry.curves.push(line("test:pmi:curve#2", 2.0));
    ir
}

/// F4 (a) of the review: text and targets.
#[test]
fn text_keeps_its_targets() {
    round_trips(&cube(vec![
        presentation(
            "note",
            &faces(&["top", "left"]),
            &cadmpeg_core::json!({"text": "break edges", "placement": placed(None)}),
        ),
        presentation(
            "edge note",
            &cadmpeg_core::json!([target("edge", "0")]),
            &cadmpeg_core::json!({"text": "deburr", "placement": placed(None)}),
        ),
    ]));
}

/// F4 (b) of the review: text that is moved in its plane.
#[test]
fn text_keeps_its_point_in_the_plane() {
    let ir = cube(vec![presentation(
        "note",
        &no_targets(),
        &cadmpeg_core::json!({"text": "moved", "placement": placed(Some([3.0, 4.0]))}),
    )]);
    round_trips(&ir);
    let (text, _) = write(&ir, StepSchema::Ap242Edition3);
    assert!(text.contains("CARTESIAN_POINT('',(10.,23.,34.))"), "{text}");
}

#[test]
fn text_keeps_its_anchor() {
    let anchored = |horizontal: &str, vertical: &str| {
        presentation(
            vertical,
            &no_targets(),
            &cadmpeg_core::json!({
                "text": vertical, "placement": placed(None),
                "anchor": {"horizontal": horizontal, "vertical": vertical}
            }),
        )
    };
    let ir = cube(vec![
        anchored("left", "baseline"),
        anchored("center", "middle"),
        anchored("right", "top"),
        anchored("left", "bottom"),
    ]);
    round_trips(&ir);
    let (text, _) = write(&ir, StepSchema::Ap242Edition3);
    for alignment in [
        "'baseline left'",
        "'middle centre'",
        "'top right'",
        "'bottom left'",
    ] {
        assert!(text.contains(alignment), "{alignment}: {text}");
    }
    let (_, report) = write(
        &drawn(vec![presentation(
            "symbol",
            &no_targets(),
            &cadmpeg_core::json!({
                "placement": placed(None), "curves": ["test:pmi:curve#1"],
                "anchor": {"horizontal": "center", "vertical": "middle"}
            }),
        )]),
        StepSchema::Ap242Edition3,
    );
    assert!(charged(&report).iter().any(|(code, message)| {
        *code == StepLossCode::PmiAnnotationReduced
            && message.contains("the point that lies at its placement")
    }));
}

#[test]
fn text_keeps_its_rotation_in_the_plane() {
    let turned = |text: Option<&str>, at: Option<[f64; 2]>| {
        let mut placement = placed(at);
        placement["value"]["rotation"] = 0.5.into();
        let curves = cadmpeg_core::json!({
            "placement": placement.clone(), "curves": ["test:pmi:curve#1"]
        });
        let members = match text {
            Some(text) => cadmpeg_core::json!({"text": text, "placement": placement}),
            None => curves,
        };
        drawn(vec![presentation("note", &no_targets(), &members)])
    };
    for at in [[3.0, 4.0], [0.0, 0.0]] {
        let stated = (at != [0.0, 0.0]).then_some(at);
        let (text, _) = write(&turned(Some("moved"), stated), StepSchema::Ap242Edition3);
        let ir = read(&text);
        let PmiDefinition::Presentation(note) = &ir.model.pmi[0].definition else {
            panic!("{:?}", ir.model.pmi);
        };
        let Some(Placement::Plane {
            plane: written,
            at: Some(point),
            rotation: Some(rotation),
        }) = &note.placement
        else {
            panic!("{:?}", note.placement);
        };
        assert!((rotation.get() - 0.5).abs() < 1.0e-12, "{rotation:?}");
        let [x, y] = *point.as_raw();
        assert!((x - at[0]).hypot(y - at[1]) < 1.0e-12, "{point:?}");
        let rows = json::to_value(written.affine_rows()).expect("rows");
        assert_eq!(rows, plane());
    }

    let (_, report) = write(&turned(None, None), StepSchema::Ap242Edition3);
    assert!(charged(&report).iter().any(|(code, message)| {
        *code == StepLossCode::PmiAnnotationReduced && message.contains("rotation in its plane")
    }));
}

/// F4 (c) of the review: text and the curve under it.
#[test]
fn text_keeps_the_curves_that_are_drawn_with_it() {
    let curves = cadmpeg_core::json!(["test:pmi:curve#1", "test:pmi:curve#2"]);
    round_trips(&drawn(vec![
        presentation(
            "text and curve",
            &no_targets(),
            &cadmpeg_core::json!({"text": "t", "placement": placed(None), "curves": ["test:pmi:curve#1"]}),
        ),
        presentation(
            "curves",
            &faces(&["top"]),
            &cadmpeg_core::json!({"placement": placed(None), "curves": curves}),
        ),
        presentation(
            "curves in no plane",
            &no_targets(),
            &cadmpeg_core::json!({"curves": ["test:pmi:curve#2"]}),
        ),
    ]));
}

#[test]
fn a_drawn_curve_is_in_no_shape_representation() {
    let ir = drawn(vec![presentation(
        "curve",
        &no_targets(),
        &cadmpeg_core::json!({"curves": ["test:pmi:curve#1"]}),
    )]);
    let (text, _) = write(&ir, StepSchema::Ap242Edition3);
    let exchange = parse(&text);
    let sets = exchange
        .entities("GEOMETRIC_CURVE_SET")
        .map(|(_, record)| references(&record.partials.first().parameters[1]).len());
    assert_eq!(sets.collect::<Vec<_>>(), [1, 1]);
    let mut other = ir;
    other.model.pmi.clear();
    let (text, _) = write(&other, StepSchema::Ap242Edition3);
    let exchange = parse(&text);
    let sets = exchange
        .entities("GEOMETRIC_CURVE_SET")
        .map(|(_, record)| references(&record.partials.first().parameters[1]).len());
    assert_eq!(sets.collect::<Vec<_>>(), [2]);
}

#[test]
fn a_mesh_that_a_presentation_draws_reads_back() {
    let mut ir = cube(vec![
        size("size"),
        presentation(
            "meshed",
            &no_targets(),
            &cadmpeg_core::json!({"placement": placed(None), "semantics": [id("size")]}),
        ),
    ]);
    let vertices = [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0)];
    let vertices = vertices.map(|(x, y)| Point3::new(x, y, 20.0)).to_vec();
    let mut mesh = Tessellation::new(
        TessellationId::mint("test:pmi:mesh#1").expect("identity"),
        TessellationMesh::from_list_lanes(vertices, vec![[0, 1, 2]], None).expect("list"),
        Vec::new(),
    )
    .expect("mesh");
    mesh.of = Meshed::Presentation {
        presentation: ir.model.pmi[0].id.clone(),
    };
    ir.model.tessellations.push(mesh);
    round_trips(&ir);

    let (text, _) = write(&ir, StepSchema::Ap242Edition3);
    assert!(!text.contains("TESSELLATED_SHAPE_REPRESENTATION"), "{text}");
}

#[test]
fn a_leader_keeps_its_path_from_the_tip() {
    let path = cadmpeg_core::json!([[0.0, 0.0], [3.0, 4.0], [8.0, 4.0]]);
    let form = cadmpeg_core::json!({"kind": "leader", "path": path});
    round_trips(&drawn(vec![
        presentation(
            "text",
            &faces(&["top"]),
            &cadmpeg_core::json!({"form": form, "text": "hole", "placement": placed(None)}),
        ),
        presentation(
            "curve",
            &no_targets(),
            &cadmpeg_core::json!({"form": form, "placement": placed(None), "curves": ["test:pmi:curve#1"]}),
        ),
    ]));
}

#[test]
fn a_font_family_is_the_one_that_is_stated() {
    let ir = cube(vec![
        presentation(
            "stated",
            &no_targets(),
            &cadmpeg_core::json!({
                "text": "a", "placement": placed(None), "text_style": {"font_family": "Arial"}
            }),
        ),
        presentation(
            "unstated",
            &no_targets(),
            &cadmpeg_core::json!({"text": "b", "placement": placed(None)}),
        ),
    ]);
    round_trips(&ir);
    let (text, _) = write(&ir, StepSchema::Ap242Edition3);
    assert!(text.contains("EXTERNALLY_DEFINED_TEXT_FONT(IDENTIFIER('Arial')"));
    assert!(text.contains("PRE_DEFINED_TEXT_FONT('')"));
}

#[test]
fn a_dimension_display_states_the_value_format_of_its_dimension() {
    let form = |decimals: u8, trimmed: bool| {
        let number = cadmpeg_core::json!({"decimals": decimals, "trim_zeros": trimmed});
        cadmpeg_core::json!({
            "kind": "dimension", "number_format": number, "anchors": []
        })
    };
    let shows = |key: &str, of: &str, form: &Value| {
        presentation(
            key,
            &no_targets(),
            &cadmpeg_core::json!({
                "form": form, "text": "10", "placement": placed(None), "semantics": [id(of)]
            }),
        )
    };
    let plain = cadmpeg_core::json!({"kind": "dimension", "anchors": []});
    round_trips(&cube(vec![
        size("two"),
        size("four"),
        size("plain"),
        shows("two decimals", "two", &form(2, false)),
        shows("four decimals", "four", &form(4, true)),
        shows("no format", "plain", &plain),
    ]));
}

#[test]
fn a_hidden_presentation_stays_hidden() {
    let mut hidden = presentation(
        "hidden",
        &no_targets(),
        &cadmpeg_core::json!({"text": "t", "placement": placed(None)}),
    );
    hidden.visible = Some(false);
    let ir = cube(vec![hidden]);
    for schema in EDITIONS {
        let (text, report) = write(&ir, schema);
        if schema.supports_visibility() {
            assert_eq!(charged(&report), []);
            assert_eq!(canonical(&read(&text)), canonical(&ir));
        } else {
            assert!(matches!(
                charged(&report)[..],
                [(StepLossCode::HiddenPmiVisibilityUnsupported, _)]
            ));
        }
    }
}

/// `draughting_model_item_association` admits an item and a definition once in
/// a model.
#[test]
fn presentations_of_one_dimension_are_in_several_models() {
    let shows = |key: &str, of: &[&str]| {
        let semantics = of.iter().map(|of| id(of)).collect::<Vec<_>>();
        presentation(
            key,
            &faces(&["top", "bottom"]),
            &cadmpeg_core::json!({
                "text": key, "placement": placed(None), "semantics": semantics
            }),
        )
    };
    let ir = cube(vec![
        size("one"),
        size("two"),
        shows("first", &["one", "two"]),
        shows("second", &["one"]),
        shows("third", &["two", "one"]),
    ]);
    round_trips(&ir);
    let (text, _) = write(&ir, StepSchema::Ap242Edition3);
    assert!(parse(&text).entities("DRAUGHTING_MODEL").count() > 1);
}

/// A presentation names the aspect of its targets, which the reader must not
/// take as the datum of that aspect.
#[test]
fn a_presentation_of_the_face_of_a_datum_keeps_the_face() {
    round_trips(&cube(vec![
        annotation(
            "A",
            &faces(&["top"]),
            &cadmpeg_core::json!({"kind": "datum", "identification": "A"}),
        ),
        presentation(
            "label",
            &faces(&["top"]),
            &cadmpeg_core::json!({
                "text": "A", "placement": placed(None), "semantics": [id("A")]
            }),
        ),
        presentation(
            "note",
            &faces(&["top"]),
            &cadmpeg_core::json!({"text": "note", "placement": placed(None)}),
        ),
    ]));
}
