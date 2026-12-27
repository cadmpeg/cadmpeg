// SPDX-License-Identifier: Apache-2.0
//! `SolidCraft` design documents: lookups by name, and a part with a cut that
//! depends on a box no target can state.

use cadmpeg_core::json;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::expr::{Expression, ExpressionDialect, ExpressionToken};
use cadmpeg_ir::CadIr;
use serde_json::Value;

/// The feature of `document` named `name`.
#[track_caller]
pub fn feature<'a>(document: &'a Value, name: &str) -> &'a Value {
    row(document, "features", name)
}

/// The parameter of `document` named `name`.
#[track_caller]
pub fn parameter<'a>(document: &'a Value, name: &str) -> &'a Value {
    row(document, "params", name)
}

/// The unparsed `solidcraft` expression `text`.
///
/// # Panics
///
/// Panics if the dialect name is blank.
pub fn solidcraft_text(text: &str) -> Expression {
    Expression::Source {
        dialect: ExpressionDialect::Native(
            NonBlankString::new("solidcraft").expect("a dialect name"),
        ),
        tokens: vec![ExpressionToken::Text(text.to_owned())],
        unplaced: Vec::new(),
    }
}

/// A sketched rectangle extruded to the parameter `d = 2 * w + 5 mm`, as
/// `decode` reads its `solidcraft/87` document, without the source.
///
/// # Panics
///
/// Panics if the decoded part states no parameter `d` or no bounded extrusion.
pub fn rectangle_ir(decode: impl FnOnce(&Value) -> CadIr) -> CadIr {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::ops::shared::{Limit, Span};

    let source = json!({
        "format":"solidcraft/87", "name":"Rectangle", "units":"mm",
        "params":[
            {"name":"w","expr":"20 mm","unit":"mm","model":false},
            {"name":"h","expr":"10 mm","unit":"mm","model":false},
            {"name":"d","expr":"2 * w + 5 mm","unit":"mm","model":false}
        ],
        "features":[
            {"id":1,"name":"Sketch","type":"sketch", "plane":{"type":"origin","name":"XY"},
             "sketch":{"points":[{"id":"origin","pos":[0.0,0.0],"fixed":true},
                 {"id":"p1","pos":[0.0,0.0]}, {"id":"p2","pos":[20.0,0.0]},
                 {"id":"p3","pos":[20.0,10.0]}, {"id":"p4","pos":[0.0,10.0]}],
                 "curves":[{"id":"l1","type":"line","a":1,"b":2},
                     {"id":"l2","type":"line","a":2,"b":3},
                     {"id":"l3","type":"line","a":3,"b":4},
                     {"id":"l4","type":"line","a":4,"b":1}],
                 "constraints":[{"id":"k1","type":"coincident","p":0,"q":1},
                     {"id":"k2","type":"horizontal","l":0}, {"id":"k3","type":"vertical","l":1},
                     {"id":"k4","type":"horizontal","l":2}, {"id":"k5","type":"vertical","l":3},
                     {"id":"k6","type":"distance_x","p":1,"q":2,"value":20.0,"param":"w"},
                     {"id":"k7","type":"distance_y","p":2,"q":3,"value":10.0,"param":"h"}]}},
            {"id":2,"name":"Extrude1","type":"extrude","sketch":1,"profiles":{"type":"all"},
             "extent":{"distance":"d","direction":"positive"},"operation":"new_body"}
        ]
    });
    let mut ir = decode(&source);
    ir.source = None;
    let depth = ir
        .design
        .parameters
        .iter()
        .find(|parameter| {
            parameter
                .name
                .as_ref()
                .is_some_and(|name| name.as_str() == "d")
        })
        .expect("parameter d")
        .id
        .clone();
    let FeatureOperation::Extrude(extrude) = &mut ir.design.features[1].definition.operation else {
        panic!("extrude");
    };
    let Some(Span::Between { end, .. }) = &mut extrude.span else {
        panic!("span");
    };
    **end = Limit::Amount(Dimension::Parameter(depth));
    ir
}

/// `ir`, a dependency-cut part, with a second base feature and the parameters
/// `w` and `d = 2 * w + 5 mm`: the depth of the first feature follows `d`, and
/// the added feature `Outside` drives the first.
///
/// # Panics
///
/// Panics if `ir` holds no feature or parameter, or if its first feature is not
/// native.
pub fn with_outside_driver(mut ir: CadIr) -> CadIr {
    use cadmpeg_ir::design::dimension::{Dimension, ParameterRef, RefTarget};
    use cadmpeg_ir::design::feature::{Driver, FeatureOperation};
    use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
    use cadmpeg_ir::design::options::NativeOption;
    use cadmpeg_ir::design::parameter::ParameterDefinition;

    let outside_id = FeatureId::compose(
        &cadmpeg_ir::identity_namespace!("solidcraft", "design", "feature"),
        cadmpeg_ir::identity_key!("outside"),
    );
    let mut outside = ir.design.features[0].clone();
    outside.id = outside_id.clone();
    outside.name = Some("Outside".to_owned());
    outside.driven_by = None;
    outside.placement = None;
    outside.native_ref = None;
    outside.suppressed = None;
    outside.component = None;
    outside.unstated = None;
    if let FeatureOperation::Native {
        native_options,
        source_settings,
        ..
    } = &mut outside.definition.operation
    {
        native_options.clear();
        source_settings.clear();
    }
    ir.design.features.push(outside);

    let w_id = ParameterId::compose(
        &cadmpeg_ir::identity_namespace!("solidcraft", "design", "parameter"),
        cadmpeg_ir::identity_key!("w"),
    );
    let d_id = ParameterId::compose(
        &cadmpeg_ir::identity_namespace!("solidcraft", "design", "parameter"),
        cadmpeg_ir::identity_key!("d"),
    );
    let mut width = ir.design.parameters[0].clone();
    width.id = w_id.clone();
    width.name = NonBlankString::new("w");
    width.owner = None;
    width.definition = ParameterDefinition::Expression(solidcraft_text("20 mm"));
    let mut depth = width.clone();
    depth.id = d_id.clone();
    depth.name = NonBlankString::new("d");
    depth.definition = ParameterDefinition::Expression(Expression::Source {
        dialect: ExpressionDialect::Native(NonBlankString::new("solidcraft").unwrap()),
        tokens: vec![
            ExpressionToken::Text("2 * ".to_owned()),
            ExpressionToken::Reference(ParameterRef {
                target: RefTarget::Parameter(w_id),
                through: None,
            }),
            ExpressionToken::Text(" + 5 mm".to_owned()),
        ],
        unplaced: Vec::new(),
    });
    ir.design.parameters.push(width);
    ir.design.parameters.push(depth);

    let FeatureOperation::Native { native_options, .. } =
        &mut ir.design.features[0].definition.operation
    else {
        panic!("base");
    };
    native_options.insert(
        cadmpeg_ir::codec_name!("solidcraft:depth"),
        NativeOption::Length(Dimension::Parameter(d_id)),
    );
    ir.design.features[0].driven_by = Some(Driver::Feature(outside_id));
    ir
}

/// A `solidcraft/87` sketch feature of the closed rectangle through `corners`.
#[must_use]
pub fn rectangle(id: u64, name: &str, plane: &Value, corners: [[f64; 2]; 4]) -> Value {
    json!({
        "id": id,
        "name": name,
        "suppressed": false,
        "type": "sketch",
        "plane": plane,
        "sketch": {
            "points": [
                {"id": "origin", "pos": [0.0, 0.0]},
                {"id": "p1", "pos": corners[0]},
                {"id": "p2", "pos": corners[1]},
                {"id": "p3", "pos": corners[2]},
                {"id": "p4", "pos": corners[3]}
            ],
            "curves": [
                {"id": "c1", "type": "line", "a": 1, "b": 2},
                {"id": "c2", "type": "line", "a": 2, "b": 3},
                {"id": "c3", "type": "line", "a": 3, "b": 4},
                {"id": "c4", "type": "line", "a": 4, "b": 1}
            ],
            "constraints": []
        }
    })
}

#[track_caller]
fn row<'a>(document: &'a Value, list: &str, name: &str) -> &'a Value {
    document[list]
        .as_array()
        .expect("an array of rows")
        .iter()
        .find(|row| row["name"] == name)
        .unwrap_or_else(|| panic!("no {name} in {list} of {document}"))
}

/// The part that `source`, a `solidcraft/87` document, holds after `decode`.
/// Its parameters and features are stated here. The box is made native, and one
/// evaluation holds the state after it.
pub fn dependency_cut_ir(mut source: Value, decode: impl FnOnce(&Value) -> CadIr) -> CadIr {
    use cadmpeg_ir::design::evaluation::{
        Evaluation, EvaluationStatus, StateBase, StateContent, StateDelta,
    };
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::options::{Boolean, BooleanOp, NativeOptions, Targets};
    use cadmpeg_ir::design::refs::{EntityRef, Evaluated, Member, Position};
    use cadmpeg_ir::design::selection::{Anchor, Members, PickTarget, Picked, Picks, Selection};

    source["params"] = json!([{"name":"r","expr":"2 mm","unit":"mm","model":false}]);
    source["features"] = json!([
        {"id":1,"name":"Base","type":"box","corner":[0,0,0],"length":"20 mm","width":"10 mm","height":"5 mm","operation":"new_body"},
        {"id":2,"name":"Sketch","type":"sketch","plane":{"type":"custom","plane":{"origin":[0,0,5],"x_dir":[1,0,0],"y_dir":[0,1,0]}},"sketch":{"points":[{"id":"origin","pos":[0,0],"fixed":true},{"id":"center","pos":[10,5],"fixed":true}],"curves":[{"id":"circle","type":"circle","c":1,"r":2.0}],"constraints":[{"id":"radius","type":"radius","c":0,"value":2.0,"param":"r"}]}},
        {"id":3,"name":"Extrude","type":"extrude","sketch":2,"profiles":{"type":"all"},"extent":{"distance":"5 mm","direction":"negative"},"operation":"cut"}
    ]);
    let mut ir = decode(&source);
    ir.source = None;
    let corners = [
        [0., 0., 0.],
        [20., 0., 0.],
        [20., 10., 0.],
        [0., 10., 0.],
        [0., 0., 5.],
        [20., 0., 5.],
        [20., 10., 5.],
        [0., 10., 5.],
    ];
    let faces = crate::polyhedron::box_faces([0, 1, 2, 3, 4, 5, 6, 7]);
    let refs: Vec<_> = faces.iter().map(<[usize; 4]>::as_slice).collect();
    ir.geometry = crate::polyhedron::polyhedron(&corners, &refs)
        .unwrap()
        .geometry;
    let body = ir.geometry.bodies[0].id.clone();
    ir.model.product_definitions[0].bodies = vec![body.clone()];
    ir.design.features[0].definition.operation = FeatureOperation::Native {
        kind: cadmpeg_ir::codec_name!("solidcraft:unsupported"),
        marker: None,
        geometry: None,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    };
    let FeatureOperation::Extrude(extrude) = &mut ir.design.features[2].definition.operation else {
        panic!("extrude")
    };
    extrude.output.boolean = Some(Boolean::Apply {
        op: BooleanOp::Cut,
        targets: Some(Targets::Selected(Selection {
            at: Anchor::Input,
            picks: Picks::Named(
                Members::new(vec![Picked {
                    target: PickTarget::Native { within: None },
                    context: None,
                    native: None,
                    domain: None,
                    witness: None,
                    resolved: Some(vec![EntityRef::Body(body)]),
                    resolution: None,
                }])
                .unwrap(),
            ),
            native: None,
        })),
    });
    ir.design.evaluations = vec![Evaluation {
        id: "synthetic:test:evaluation#boundary".try_into().unwrap(),
        scope: ir.design.scopes[0].definition.clone(),
        configuration: None,
        of: Evaluated::State(Position::After(Member::Feature(
            ir.design.features[0].id.clone(),
        ))),
        status: EvaluationStatus::Current,
        content: Some(StateContent {
            base: StateBase::Empty,
            delta: StateDelta {
                records: ir.geometry.clone(),
                ..Default::default()
            },
        }),
        native_ref: None,
    }];
    ir.design.scopes[0].current.clear();
    ir
}
