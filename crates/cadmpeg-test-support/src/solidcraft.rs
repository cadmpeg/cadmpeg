// SPDX-License-Identifier: Apache-2.0
//! `SolidCraft` design documents: lookups by name, and a part with a cut that
//! depends on a box no target can state.

use cadmpeg_core::json;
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
