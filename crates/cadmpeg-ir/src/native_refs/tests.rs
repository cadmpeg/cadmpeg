// SPDX-License-Identifier: Apache-2.0
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;

use super::{of_record, targets};
use crate::assets::{Asset, AssetContent};
use crate::design::configuration::FeatureStateOverride;
use crate::design::feature::{Feature, FeatureDefinition, FeatureOperation, Link, StoredOrigin};
use crate::design::ops::datum::{Datum, DatumElement};
use crate::design::options::NativeOptions;
use crate::design::tests::root_fixtures::designs;
use crate::document::{Design, Model, Process};
use crate::ids::Identity;
use crate::process::setup::{FunctionStep, NcFunction, ProgramStep, Step};
use crate::process::tests::root_fixtures::processes;
use crate::products::{Occurrence, ProductDefinition, Storage};

/// The places of the schema that hold a `native_ref`: a type, and its
/// property whose value states the key. A place that the schema gains joins
/// its walk, the fixture [`model`], [`design`], or [`process`], and this list.
const PLACES: [(&str, &str); 31] = [
    ("Datum", "link"),
    ("Design", "arrangements"),
    ("Design", "configurations"),
    ("Design", "evaluations"),
    ("Design", "features"),
    ("Design", "parameters"),
    ("Design", "sheet_metal_rules"),
    ("Design", "sketch_constraints"),
    ("Design", "sketch_entities"),
    ("Design", "sketches"),
    ("Design", "spatial_sketch_constraints"),
    ("Design", "spatial_sketch_entities"),
    ("Design", "spatial_sketches"),
    ("Design", "spreadsheets"),
    ("DesignScope", "current"),
    ("FeatureOperation", "origin"),
    ("Model", "appearance_bindings"),
    ("Model", "assets"),
    ("Model", "declared_measures"),
    ("Model", "drawings"),
    ("Model", "occurrences"),
    ("Model", "pmi"),
    ("Model", "presentation_layers"),
    ("Model", "product_definitions"),
    ("Process", "operations"),
    ("Process", "presets"),
    ("Process", "programs"),
    ("Process", "setups"),
    ("Process", "tools"),
    ("ProgramStep", "value"),
    ("Step", "value"),
];

/// The native record that the fixtures name at a place.
fn target(owner: &str, property: &str) -> Identity {
    Identity::new(format!("test:native:record#{owner}.{property}")).unwrap()
}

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

/// Adds to `places` each reference in `schema`, a part of the type `owner`
/// under its property `property`, to one of the types `holders`.
fn add_places<'a>(
    schema: &'a serde_json::Value,
    (owner, property): (&'a str, &'a str),
    holders: &BTreeSet<&str>,
    places: &mut BTreeSet<(&'a str, &'a str)>,
) {
    match schema {
        serde_json::Value::Object(fields) => {
            for (key, value) in fields {
                match value {
                    serde_json::Value::String(name)
                        if key == "$ref"
                            && holders.contains(name.trim_start_matches("#/$defs/")) =>
                    {
                        places.insert((owner, property));
                    }
                    serde_json::Value::Object(properties) if key == "properties" => {
                        for (property, value) in properties {
                            add_places(value, (owner, property), holders, places);
                        }
                    }
                    _ => add_places(value, (owner, property), holders, places),
                }
            }
        }
        serde_json::Value::Array(values) => {
            for value in values {
                add_places(value, (owner, property), holders, places);
            }
        }
        _ => {}
    }
}

#[test]
fn the_schema_holds_a_native_ref_at_each_listed_place() {
    let schema: serde_json::Value = serde_json::from_str(crate::CADIR_JSON_SCHEMA).unwrap();
    let types = schema["$defs"].as_object().unwrap();
    let holders = types
        .iter()
        .filter(|(_, definition)| states_native_ref(definition))
        .map(|(name, _)| name.as_str())
        .collect::<BTreeSet<_>>();
    let mut places = BTreeSet::new();
    for (name, definition) in types {
        add_places(definition, (name, ""), &holders, &mut places);
    }
    assert_eq!(places, BTreeSet::from(PLACES));
}

/// Names [`target`] in each record of the arenas `$arena` of `$home`.
macro_rules! name_targets {
    ($home:ident, $owner:literal; $($arena:ident),* $(,)?) => {$(
        for record in &mut $home.$arena {
            record.native_ref = Some(target($owner, stringify!($arena)));
        }
    )*};
}

/// A model with a record in each arena whose records hold a `native_ref`.
fn model() -> Model {
    let mut model = Model::default();
    model.pmi.push(
        json::from_value(json!({
            "id": "test:model:pmi#1",
            "targets": [],
            "definition": {"kind": "datum"},
            "native_options": {},
            "source_settings": {},
        }))
        .unwrap(),
    );
    model.presentation_layers.push(
        json::from_value(json!({"id": "test:model:layer#1", "name": "Layer", "items": []}))
            .unwrap(),
    );
    let part = "test:model:product-definition#1".try_into().unwrap();
    model.occurrences.push(Occurrence::new(
        "test:model:occurrence#1".try_into().unwrap(),
        part,
        None,
    ));
    model.product_definitions.push(ProductDefinition::new(
        "test:model:product-definition#1".try_into().unwrap(),
        Storage::Embedded,
    ));
    model.declared_measures.push(
        json::from_value(json!({
            "id": "test:model:declared-measure#1",
            "target": {"kind": "unresolved"},
            "quantity": {"kind": "volume", "value": 1.0},
        }))
        .unwrap(),
    );
    let content = AssetContent::External {
        uri: cadmpeg_core::nonblank_literal!("image.png"),
    };
    let id = "test:model:asset#1".try_into().unwrap();
    let named = Some(target("Model", "assets"));
    model
        .assets
        .push(Asset::try_new(id, None, None, content, named).unwrap());
    model.appearance_bindings.push(
        json::from_value(json!({
            "id": "test:model:appearance-binding#1",
            "target": {"entity": {"kind": "body", "value": "test:brep:body#1"}},
            "appearance": "test:model:appearance#1",
            "channels": {},
        }))
        .unwrap(),
    );
    model.drawings.push(
        json::from_value(json!({
            "id": "test:model:drawing#1",
            "definition": {"kind": "template", "fields": []},
            "assets": [],
            "native_options": {},
            "source_settings": {},
        }))
        .unwrap(),
    );
    name_targets!(model, "Model";
        pmi,
        presentation_layers,
        product_definitions,
        occurrences,
        declared_measures,
        appearance_bindings,
        drawings,
    );
    model
}

/// The design fixture with a `native_ref` at each place, those of a feature
/// definition in a feature and in an override.
fn design() -> Design {
    let mut design = designs().remove(1);
    name_targets!(design, "Design";
        features,
        sketches,
        sketch_entities,
        sketch_constraints,
        spatial_sketches,
        spatial_sketch_entities,
        spatial_sketch_constraints,
        parameters,
        spreadsheets,
        sheet_metal_rules,
        configurations,
        arrangements,
        evaluations,
    );
    for state in design
        .scopes
        .iter_mut()
        .flat_map(|scope| &mut scope.current)
    {
        state.native_ref = Some(target("DesignScope", "current"));
    }
    let link = |target| Link {
        source: None,
        document: None,
        transform: None,
        scale: None,
        associative: None,
        state: None,
        native_ref: Some(target),
    };
    let stored = |target| FeatureOperation::Stored {
        bodies: None,
        tessellations: Vec::new(),
        origin: StoredOrigin::Linked(Box::new(link(target))),
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    };
    let datum = FeatureOperation::Datum(Box::new(Datum {
        element: DatumElement::Points(Vec::new()),
        link: Some(link(target("Datum", "link"))),
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }));
    let definition = |operation| FeatureDefinition {
        operation,
        assembly: None,
        refine: None,
        fuzzy_tolerance: None,
    };
    let overriding = |target| {
        let state = FeatureStateOverride {
            suppressed: None,
            definition: Some(definition(stored(target))),
        };
        BTreeMap::from([(design.features[0].id.clone(), state)])
    };
    let configured = overriding(target("Overrides", "configuration"));
    let arranged = overriding(target("Overrides", "arrangement"));
    design.configurations[0].overrides.features = configured;
    design.arrangements[0].overrides.features = arranged;
    for operation in [stored(target("FeatureOperation", "origin")), datum] {
        let feature = Feature {
            definition: definition(operation),
            ..design.features[0].clone()
        };
        design.features.push(feature);
    }
    design
}

/// The process fixture with a `native_ref` at each place, those of a function
/// step in a folder and in a group.
fn process() -> Process {
    let mut process = processes().remove(1);
    name_targets!(process, "Process"; setups, operations, tools, presets, programs);
    let function = |target| FunctionStep {
        function: NcFunction::Stop,
        suppressed: None,
        native_ref: Some(target),
    };
    process.setups[0].steps.push(Step::Folder {
        name: None,
        steps: vec![Step::Function(function(target("Step", "value")))],
    });
    process.programs[0].steps.push(ProgramStep::Group {
        name: None,
        steps: vec![ProgramStep::Function(function(target(
            "ProgramStep",
            "value",
        )))],
    });
    process
}

/// The walks of a document find what the walk of a record finds in the
/// serialization, for a document that fills each place of the schema.
#[test]
fn the_walks_find_each_native_ref_of_a_document() {
    let (model, design, process) = (model(), design(), process());
    let mut stated = BTreeSet::new();
    let mut state = |target: &str| {
        stated.insert(target.to_owned());
    };
    of_record(&model, &mut state).unwrap();
    of_record(&design, &mut state).unwrap();
    of_record(&process, &mut state).unwrap();
    for (owner, property) in PLACES {
        let target = target(owner, property);
        assert!(stated.contains(target.as_str()), "{target}");
    }
    let found = targets(&model, &design, &process)
        .into_iter()
        .map(str::to_owned)
        .collect::<BTreeSet<_>>();
    assert_eq!(found, stated);
}

/// A `native_ref` names a native record at any depth of a record, as a
/// field or as the key of a map; a label whose text is `native_ref` names
/// nothing (§2).
#[test]
fn a_native_ref_names_its_text_at_any_depth() {
    let value = json!({
        "native_ref": "test:native:a#1",
        "label": "native_ref",
        "nested": {
            "native_ref": "test:native:b#1",
            "items": [{"native_ref": "test:native:c#1"}, "native_ref"],
            "count": {"native_ref": 3},
        },
    });
    let mut found = BTreeSet::new();
    of_record(&value, &mut |text: &str| {
        found.insert(text.to_owned());
    })
    .unwrap();
    assert_eq!(
        found,
        BTreeSet::from([
            "test:native:a#1".to_owned(),
            "test:native:b#1".to_owned(),
            "test:native:c#1".to_owned(),
        ])
    );
}
