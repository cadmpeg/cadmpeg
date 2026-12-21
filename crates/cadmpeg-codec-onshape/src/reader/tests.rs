// SPDX-License-Identifier: Apache-2.0
use super::refusal::Cause;
use super::{archive, id, part_bodies, part_studio_bodies, topology, Model, OnshapeLossCode};
use crate::test_support::{fixture, Report};
use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;
use serde_json::Value;
use std::io::{Cursor, Read, Write};

#[test]
fn occurrence_counts_ignore_long_tokens_and_span_writes() {
    let text = br#"["id:1","id:10","longer id:1","id:1"]"#;
    for width in 1..=text.len() {
        let key = b"id:1".as_slice();
        let mut counter = super::OccurrenceCounts {
            counts: [(key, 0)].into(),
            longest: key.len(),
            token: Vec::new(),
            skipped: false,
        };
        for chunk in text.chunks(width) {
            counter.write_all(chunk).unwrap();
        }
        assert_eq!(counter.counts[key], 2);
    }
}

/// The revolve fixture's bundle with `states` as its bodydetails, each a list of
/// (part id, part name).
fn with_parts(states: &[(usize, &[(&str, &str)])]) -> Vec<u8> {
    let fixture: &[u8] = &fixture("revolve");
    let mut archive = zip::ZipArchive::new(Cursor::new(fixture)).unwrap();
    let mut output = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default();
    for i in 0..archive.len() {
        let mut member = archive.by_index(i).unwrap();
        let name = member.name().unwrap().into_owned();
        if name.contains("/bodydetails/") {
            continue;
        }
        let mut bytes = Vec::new();
        member.read_to_end(&mut bytes).unwrap();
        output.start_file(name.as_str(), options).unwrap();
        output.write_all(&bytes).unwrap();
    }
    for (ordinal, parts) in states {
        let bodies: Vec<Value> = parts
            .iter()
            .map(|(id, name)| json!({"id": id, "type": "SOLID", "properties": {"name": name}}))
            .collect();
        output
            .start_file(
                format!("partstudios/studio/bodydetails/{ordinal}.json"),
                options,
            )
            .unwrap();
        output
            .write_all(
                json!({"bodies": bodies, "microversionId": {"theId": "synthetic-microversion"}})
                    .to_string()
                    .as_bytes(),
            )
            .unwrap();
    }
    let indices: Vec<usize> = states.iter().map(|(ordinal, _)| *ordinal).collect();
    output
        .start_file("partstudios/studio/bodydetails/index.json", options)
        .unwrap();
    output
        .write_all(json!(indices).to_string().as_bytes())
        .unwrap();
    output.finish().unwrap().into_inner()
}

fn bound_parts(states: &[(usize, &[(&str, &str)])], creators: &[usize]) -> Vec<usize> {
    let mut report = Report::default();
    let mut model = crate::test_support::read_bytes(
        std::path::Path::new("synthetic.onshape-bundle"),
        &fixture("revolve"),
        &mut report,
    )
    .unwrap();
    model.ir.geometry.bodies[0].name = Some("Part B".to_owned());
    let bytes = with_parts(states);
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, view) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &bytes,
        &arena,
        &cadmpeg_core::decode::DecodePolicy::default(),
    )
    .unwrap();
    let bundle = archive::Bundle::open(&ctx, view).unwrap();
    let inputs = topology::Inputs::new(
        &bundle,
        "partstudios/studio",
        "synthetic-microversion",
        &[],
        &mut super::Report::default(),
    );
    let bound = part_bodies(creators, &inputs, &model, usize::MAX);
    assert!(bound
        .values()
        .flatten()
        .all(|body| *body == model.ir.geometry.bodies[0].id));
    bound.into_keys().collect()
}

#[test]
fn a_part_binds_to_the_feature_that_made_it_by_its_unique_name() {
    // The first feature makes a part the STEP export does not hold; the second makes the
    // STEP body's part.
    let states: [(usize, &[(&str, &str)]); 4] = [
        (0, &[]),
        (1, &[("a", "Part A")]),
        (2, &[("a", "Part A")]),
        (3, &[("a", "Part A"), ("b", "Part B")]),
    ];
    assert_eq!(bound_parts(&states, &[0, 2]), [2]);
    // Without the state after a feature, its part is not guessed.
    assert!(bound_parts(&states[..3], &[0, 2]).is_empty());
    // Two features claiming the one body of that name bind neither.
    let claimed: [(usize, &[(&str, &str)]); 4] = [
        (0, &[]),
        (1, &[("b", "Part B")]),
        (2, &[]),
        (3, &[("c", "Part B")]),
    ];
    assert!(bound_parts(&claimed, &[0, 2]).is_empty());

    let two: [(usize, &[(&str, &str)]); 2] = [(0, &[]), (1, &[("b", "Part B"), ("c", "Part C")])];
    assert_eq!(bound_parts(&two, &[0]), [0]);
}

/// The revolve fixture's model with its body owned by one of two root products, each placed
/// once; `x` moves the second placement.
fn two_part_studio(x: f64) -> Model {
    let mut report = Report::default();
    let model = crate::test_support::read_bytes(
        std::path::Path::new("synthetic.onshape-bundle"),
        &fixture("revolve"),
        &mut report,
    )
    .unwrap();
    let mut ir = model.ir.clone();
    let body = ir.geometry.bodies[0].id.as_str().to_owned();
    // As in a Part Studio's export, the part's name is on its product, not its body.
    ir.geometry.bodies[0].name = None;
    ir.model.product_definitions = json::from_value(json!([
        {"id": "synthetic:test:component#first", "kind": "part", "label": "Part 1", "bodies": [body], "bom_properties": {}, "storage":{"kind":"embedded"}, "occurrences":[], "instance_bodies":[]},
        {"id": "synthetic:test:component#second", "kind": "part", "label": "Part 2", "bodies": [], "bom_properties": {}, "storage":{"kind":"embedded"}, "occurrences":[], "instance_bodies":[]},
    ]))
    .unwrap();
    let placed = |key: u32, definition: &str, x: f64| {
        json!({"id": format!("synthetic:test:occurrence#{key}"),
            "prototype": format!("synthetic:test:component#{definition}"),
            "overrides": [],
            "transform": [[1.0, 0.0, 0.0, x], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]]})
    };
    ir.model.occurrences =
        json::from_value(json!([placed(0, "first", 0.0), placed(1, "second", x)])).unwrap();
    ir.finalize();
    Model { ir, ..model }
}

#[test]
fn part_studio_parts_are_one_design_but_moved_parts_stay_placed() {
    let mut model = two_part_studio(0.0);
    part_studio_bodies(&mut model);
    assert!(model.ir.model.occurrences.is_empty());
    assert_eq!(model.ir.model.product_definitions.len(), 2);
    assert!(model.ir.model.occurrences.is_empty());
    assert_eq!(model.ir.geometry.bodies[0].name.as_deref(), Some("Part 1"));

    let mut moved = two_part_studio(30.0);
    part_studio_bodies(&mut moved);
    assert_eq!(moved.ir.model.occurrences.len(), 2);
    assert!(!moved.ir.model.occurrences.is_empty());
}

#[test]
fn a_part_label_names_the_part_body_over_its_solid_name() {
    let mut model = two_part_studio(0.0);
    model.ir.geometry.bodies[0].name = Some("Body1".to_owned());
    part_studio_bodies(&mut model);
    assert_eq!(model.ir.geometry.bodies[0].name.as_deref(), Some("Part 1"));
}

/// The two-product studio with both placements owned by one root file product.
fn rooted_two_part_studio() -> Model {
    let model = two_part_studio(0.0);
    let mut wire = json::to_value(&model.ir).unwrap();
    wire["model"]["product_definitions"]
        .as_array_mut()
        .unwrap()
        .push(json!({
            "id":"synthetic:test:component#whole", "storage":{"kind":"file", "document":{}},
            "bodies":[], "bom_properties":{},
            "occurrences":["synthetic:test:occurrence#0", "synthetic:test:occurrence#1"],
            "instance_bodies":[]
        }));
    Model {
        ir: cadmpeg_ir::CadIr::from_json(&wire.to_string()).unwrap(),
        ..model
    }
}

#[test]
fn part_studio_flattening_flattens_a_rooted_studio_in_the_unmodified_state() {
    let mut model = rooted_two_part_studio();
    part_studio_bodies(&mut model);
    assert!(model.ir.model.occurrences.is_empty());
    assert!(model.ir.model.product_definitions[2].occurrences.is_empty());
}

#[test]
fn part_studio_flattening_keeps_insertion_state_and_nested_ownership() {
    for state in [
        "override",
        "suppressed",
        "unstated-placement",
        "hidden",
        "nested",
        "shared",
        "external",
    ] {
        let mut model = rooted_two_part_studio();
        let child = model.ir.model.occurrences[0].id.clone();
        match state {
            "override" => {
                model.ir.model.occurrences[0].overrides = json::from_value(json!([
                    {"path":[{"occurrence":{"kind":"occurrence","value":child}}], "visible":false}
                ]))
                .unwrap();
            }
            "suppressed" => model.ir.model.occurrences[0].suppressed = Some(true),
            "unstated-placement" => model.ir.model.occurrences[0].transform = None,
            "hidden" => model.ir.model.occurrences[0].visible = Some(false),
            "nested" => {
                model.ir.model.product_definitions[2].occurrences.remove(0);
                model.ir.model.product_definitions[1]
                    .occurrences
                    .push(child);
            }
            "shared" => {
                model.ir.model.occurrences[1].prototype =
                    model.ir.model.occurrences[0].prototype.clone();
            }
            "external" => {
                let child = model.ir.model.occurrences[0].prototype.as_str().to_owned();
                let definition = model
                    .ir
                    .model
                    .product_definitions
                    .iter_mut()
                    .find(|d| d.id.as_str() == child)
                    .unwrap();
                definition.storage = cadmpeg_ir::products::Storage::External(
                    cadmpeg_ir::products::ExternalDocument::default(),
                );
            }
            _ => panic!("unknown synthetic insertion state"),
        }
        let before = model.ir.clone();
        part_studio_bodies(&mut model);
        assert_eq!(model.ir, before, "{state}");
    }
}

#[test]
fn omitted_feature_has_no_placement_or_suppression_annotation() {
    let mut model = crate::test_support::read_bytes(
        std::path::Path::new("synthetic.onshape-bundle"),
        &fixture("default-plane-regions"),
        &mut Report::default(),
    )
    .unwrap();
    model.source_fidelity.annotations = cadmpeg_ir::annotations::Annotations::default();
    let source = json!({"featureId":"drawn-profile","featureType":"newSketch"});
    super::annotate(
        &mut model,
        &[source],
        &super::history::History::default(),
        &std::collections::BTreeSet::new(),
    )
    .unwrap();
    for key in [
        id("sketch", "drawn-profile"),
        id("feature", "drawn-profile"),
    ] {
        assert!(!model
            .source_fidelity
            .annotations
            .exactness()
            .contains_key(key.as_str()));
    }
}

#[test]
fn sweep_losses_distinguish_support_from_malformed_records_and_budgets() {
    let mut feature = json!({"featureType":"sweep", "parameters":[
        {"parameterId":"bodyType","value":"SOLID"},
        {"parameterId":"operationType","value":"NEW"},
        {"parameterId":"profiles","queries":[]},
        {"parameterId":"path","queries":[]}
    ]});
    let support = super::mapping_loss_code(&feature, false, true, &Cause::Other);
    assert!(OnshapeLossCode::SweepNotSupported.matches(&support.note("support")));
    for (budget, valid_suppression, cause) in [
        (true, true, Cause::Other),
        (false, false, Cause::Other),
        (false, true, Cause::PathBudget),
    ] {
        let code = super::mapping_loss_code(&feature, budget, valid_suppression, &cause);
        assert!(OnshapeLossCode::HistoryNotSupported.matches(&code.note("history")));
    }
    feature["parameters"] = json!(null);
    let malformed = super::mapping_loss_code(&feature, false, true, &Cause::Other);
    assert!(OnshapeLossCode::HistoryNotSupported.matches(&malformed.note("record")));
}

#[test]
fn custom_features_keep_the_history_loss_whatever_their_type() {
    for (kind, extra) in [
        (
            "extrude",
            json!({"parameters":[{"parameterId":"bodyType","value":"THIN"}]}),
        ),
        (
            "sweep",
            json!({"parameters":[
                {"parameterId":"bodyType","value":"SOLID"},
                {"parameterId":"operationType","value":"NEW"},
                {"parameterId":"profiles","queries":[]},
                {"parameterId":"path","queries":[]}
            ]}),
        ),
    ] {
        let mut feature = extra;
        feature["featureType"] = json!(kind);
        let built_in = super::mapping_loss_code(&feature, false, true, &Cause::Other);
        assert!(!OnshapeLossCode::HistoryNotSupported.matches(&built_in.note("built-in")));
        feature["namespace"] = json!("synthetic");
        let custom = super::mapping_loss_code(&feature, false, true, &Cause::Other);
        assert!(OnshapeLossCode::HistoryNotSupported.matches(&custom.note("custom")));
        feature["namespace"] = json!("");
        let empty = super::mapping_loss_code(&feature, false, true, &Cause::Other);
        assert!(!OnshapeLossCode::HistoryNotSupported.matches(&empty.note("built-in")));
    }
}

#[test]
fn rollback_ids_bind_multiple_parts_after_names_change() {
    let mut report = Report::default();
    let mut model = crate::test_support::read_bytes(
        std::path::Path::new("synthetic.onshape-bundle"),
        &fixture("revolve"),
        &mut report,
    )
    .unwrap();
    let mut second = model.ir.geometry.bodies[0].clone();
    second.id = cadmpeg_ir::ids::BodyId::mint(id("body", "second")).unwrap();
    second.name = Some("Final second".into());
    model.ir.geometry.bodies[0].name = Some("Final first".into());
    model.ir.geometry.bodies.push(second);
    let bytes = with_parts(&[
        (0, &[]),
        (1, &[("first", "Initial"), ("second", "Initial")]),
        (2, &[("first", "Final first"), ("second", "Final second")]),
    ]);
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, view) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &bytes,
        &arena,
        &cadmpeg_core::decode::DecodePolicy::default(),
    )
    .unwrap();
    let bundle = archive::Bundle::open(&ctx, view).unwrap();
    let inputs = topology::Inputs::new(
        &bundle,
        "partstudios/studio",
        "synthetic-microversion",
        &[],
        &mut super::Report::default(),
    );
    assert!(inputs.parts(0).unwrap().is_empty());
    assert_eq!(inputs.parts(1).unwrap().len(), 2);
    assert_eq!(inputs.parts(2).unwrap().len(), 2);
    let bound = part_bodies(&[0], &inputs, &model, 2);
    assert_eq!(
        bound[&0],
        model
            .ir
            .geometry
            .bodies
            .iter()
            .map(|body| body.id.clone())
            .collect::<Vec<_>>()
    );
}
