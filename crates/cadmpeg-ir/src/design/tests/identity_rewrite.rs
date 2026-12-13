use crate::design::construction::{
    kinds, AnyConstruction, Construction, ConstructionInput, FrameAxis, InputReference, PostStep,
    SourceMode,
};
use crate::design::dimension::Dimension;
use crate::design::ids::{ConfigurationId, ParameterId};
use crate::design::names::NativeNameValue;
use crate::design::options::{NativeOption, NativeOptions};
use crate::design::refs::StateRef;
use crate::design::selection::OrderedSelection;
use crate::scalar::Length;
use crate::schema::rewrite::typed::{IdentityMap, RewriteIdentities, TextReplacements};
use cadmpeg_core::serde_erase::json;

#[test]
fn native_option_lists_rewrite_nested_parameter_references() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let id = ParameterId::mint("test:model:parameter#one").unwrap();
    let option = NativeOption::List(vec![NativeOption::List(vec![NativeOption::Length(
        Dimension::Parameter(id),
    )])]);
    let mut map = IdentityMap::new(|id: &str| Ok(id.replace("test:model:", "test:placed:")));
    let rewritten = option.rewrite_identities(&ctx, &mut map).unwrap();
    map.finish().unwrap();
    assert_eq!(
        json::to_value(rewritten).unwrap(),
        cadmpeg_core::json!({
            "kind":"list", "value":[{"kind":"list", "value":[{"kind":"length", "value":{"kind":"parameter", "value":"test:placed:parameter#one"}}]}]
        })
    );
}

#[test]
fn state_references_visit_and_rewrite_each_v11_evaluated_form() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    for (source, expected, target) in [
        (
            cadmpeg_core::json!({"kind":"state","value":{"kind":"start","value":"test:model:container#one"}}),
            cadmpeg_core::json!({"kind":"state","value":{"kind":"start","value":"test:placed:container#one"}}),
            "test:model:container#one",
        ),
        (
            cadmpeg_core::json!({"kind":"state","value":{"kind":"after","value":{"kind":"feature","value":"test:model:feature#one"}}}),
            cadmpeg_core::json!({"kind":"state","value":{"kind":"after","value":{"kind":"feature","value":"test:placed:feature#one"}}}),
            "test:model:feature#one",
        ),
        (
            cadmpeg_core::json!({"kind":"state","value":{"kind":"after","value":{"kind":"container","value":"test:model:container#one"}}}),
            cadmpeg_core::json!({"kind":"state","value":{"kind":"after","value":{"kind":"container","value":"test:placed:container#one"}}}),
            "test:model:container#one",
        ),
        (
            cadmpeg_core::json!({"kind":"tool","value":"test:model:feature#one"}),
            cadmpeg_core::json!({"kind":"tool","value":"test:placed:feature#one"}),
            "test:model:feature#one",
        ),
    ] {
        for configuration in [false, true] {
            let mut source = cadmpeg_core::json!({"of":source});
            let mut expected = cadmpeg_core::json!({"of":expected});
            let mut targets = vec![target.to_owned()];
            if configuration {
                source["configuration"] = "test:model:configuration#one".into();
                expected["configuration"] = "test:placed:configuration#one".into();
                targets.insert(0, "test:model:configuration#one".to_owned());
            }
            let state: StateRef = json::from_value(source.clone()).unwrap();
            let mut seen = Vec::new();
            state
                .visit_identity_references(&ctx, &mut |id| {
                    seen.push(id.to_owned());
                    Ok(())
                })
                .unwrap();
            assert_eq!(seen, targets);
            let rewrite = |id: &str| Ok(id.replace("test:model:", "test:placed:"));
            let mut map = IdentityMap::new(rewrite);
            let state = state.rewrite_identities(&ctx, &mut map).unwrap();
            map.finish().unwrap();
            assert_eq!(json::to_value(state).unwrap(), expected);
        }
    }
}

#[test]
fn construction_graph_walks_nested_selections_bindings_and_configuration_keys() {
    let literal = "test:model:parameter#one";
    let selection: OrderedSelection = json::from_value(cadmpeg_core::json!({
        "at":{"kind":"input"},
        "picks":{"kind":"named","value":[{
            "target":{"kind":"datum","value":{"feature":"test:model:feature#datum"}},
            "context":{"kind":"definition","value":{"definition":"test:model:definition#part","configuration":{"kind":"local","value":"test:model:configuration#one"}}},
            "native":{"codec":"f3d","value":{"kind":"text","value":literal}},
            "domain":{"kind":"limits","value":{"start":{"target":{"kind":"feature","value":"test:model:feature#limit"}}}}
        }]},
        "native":[literal]
    })).unwrap();
    let point = Construction::<kinds::Point> {
        inputs: vec![ConstructionInput {
            role: None,
            reference: Some(InputReference::Picks(selection)),
            value: None,
            reversed: None,
        }],
        after: vec![PostStep::Translate {
            axis: FrameAxis::X,
            distance: Dimension::Parameter(ParameterId::mint(literal).unwrap()),
        }],
        mode: Some(SourceMode {
            codec: crate::codec_id!("f3d"),
            method: NativeNameValue::Text(
                cadmpeg_core::text::NonBlankString::new(literal).unwrap(),
            ),
            native_options: std::collections::BTreeMap::from([(
                crate::design::names::CodecName::try_from(literal.to_owned()).unwrap(),
                NativeOption::Text(Dimension::Literal(
                    cadmpeg_core::text::NonBlankString::new(literal).unwrap(),
                )),
            )]),
            source_settings: NativeOptions::new(),
        }),
        resolved_in: std::collections::BTreeMap::from([(
            ConfigurationId::mint("test:model:configuration#two").unwrap(),
            crate::units::FinitePoint3::new(crate::math::Point3::new(1.0, 2.0, 3.0)).unwrap(),
        )]),
        solution: None,
        resolved: None,
    };
    let input = ConstructionInput {
        role: None,
        reference: Some(InputReference::Built(Box::new(AnyConstruction::Point(
            point,
        )))),
        value: Some(crate::design::construction::ScalarDimension::Length(
            Dimension::Literal(Length::new(4.0).unwrap()),
        )),
        reversed: None,
    };
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let mut seen = std::collections::BTreeSet::new();
    input
        .visit_identity_references(&ctx, &mut |id| {
            seen.insert(id.to_owned());
            Ok(())
        })
        .unwrap();
    assert_eq!(
        seen,
        [
            "test:model:feature#datum",
            "test:model:definition#part",
            "test:model:configuration#one",
            "test:model:feature#limit",
            literal,
            "test:model:configuration#two"
        ]
        .into_iter()
        .map(str::to_owned)
        .collect()
    );
    let replacements = std::collections::BTreeMap::from([(
        literal.to_owned(),
        "test:placed:parameter#one".to_owned(),
    )]);
    let replacements = TextReplacements::build(replacements.iter()).unwrap();
    let mut map = IdentityMap::new(|id: &str| Ok(id.replace("test:model:", "test:placed:")))
        .with_text_replacements(&replacements);
    let rewritten = input.rewrite_identities(&ctx, &mut map).unwrap();
    map.finish().unwrap();
    let text = json::to_string(&rewritten).unwrap();
    assert!(text.contains("test:placed:feature#datum"));
    assert!(text.contains("test:placed:configuration#two"));
    let Some(InputReference::Built(built)) = rewritten.reference else {
        panic!("built input");
    };
    let AnyConstruction::Point(point) = *built else {
        panic!("point");
    };
    let mode = point.mode.unwrap();
    assert_eq!(
        mode.method,
        NativeNameValue::Text(cadmpeg_core::text::NonBlankString::new(literal).unwrap())
    );
    assert!(mode.native_options.contains_key(literal));
    let Some(InputReference::Picks(selection)) = &point.inputs[0].reference else {
        panic!("picks");
    };
    assert_eq!(selection.native.as_ref().unwrap().as_slice(), [literal]);
}

#[test]
fn rewriting_identities_keeps_a_split_side_and_its_piece() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let name: crate::design::names::TopoName = json::from_value(cadmpeg_core::json!({
        "kind": "split",
        "value": {
            "feature": "test:model:feature#cut",
            "from": {
                "kind": "generated",
                "value": {
                    "kind": "face",
                    "feature": "test:model:feature#boss",
                    "index": 1
                }
            },
            "piece": 2,
            "side": "negative"
        }
    }))
    .unwrap();
    let mut map = IdentityMap::new(|id: &str| Ok(id.replace("test:model:", "test:placed:")));
    let rewritten = name.rewrite_identities(&ctx, &mut map).unwrap();
    map.finish().unwrap();
    let value = json::to_value(&rewritten).unwrap();
    assert_eq!(value["value"]["side"], "negative");
    assert_eq!(value["value"]["piece"], 2);
    assert_eq!(value["value"]["feature"], "test:placed:feature#cut");
    assert_eq!(
        value["value"]["from"]["value"]["feature"],
        "test:placed:feature#boss"
    );
}
