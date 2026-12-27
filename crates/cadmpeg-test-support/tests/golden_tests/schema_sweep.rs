// SPDX-License-Identifier: Apache-2.0
//! Every type the `CadIr` JSON Schema reaches has one spelling for each value
//! (`docs/cadir-v11.md` §2.5), whatever source shape its reader has.
//!
//! The sweep starts from the committed goldens, the example documents, and the
//! hand-written documents of the unknown-key sweep, and builds every target
//! they leave unreached from the schema. Each struct position then refuses a
//! key no member declares, `null` for an `Option` member, the omission of
//! every other member, and a repeated key. A target the sweep cannot reach
//! fails the test.

use cadmpeg_core::json;
use cadmpeg_core::serde_erase::from_json_value;
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::CadIr;
use serde_json::Value;

use super::{collect_documents, hand_written_documents, parsed_goldens, states_native_elision};

#[test]
fn sidecar_class_sets_have_unique_members_in_schema() {
    let schema: Value = serde_json::from_str(cadmpeg_ir::DECODE_SIDECAR_JSON_SCHEMA)
        .expect("the sidecar schema is JSON");
    for path in [
        "/$defs/RetainedSourceRecord/properties/untyped/uniqueItems",
        "/$defs/SourceFidelity/properties/unrepresented/uniqueItems",
    ] {
        assert_eq!(schema.pointer(path), Some(&Value::Bool(true)), "{path}");
    }
}

#[test]
fn every_sidecar_schema_position_has_one_spelling() {
    use cadmpeg_core::decode::{ArenaClass, DecodeDepth};
    use cadmpeg_ir::hash::digest::Sha256Digest;
    use cadmpeg_ir::ids::UnknownId;
    use cadmpeg_ir::report::decode::DecodeReport;
    use cadmpeg_ir::{DecodeSidecar, RetainedSourceRecord, SourceFidelity};

    let digest = Sha256Digest::digest(b"schema sweep");
    let report = DecodeReport::of_cadir_read(Vec::new(), DecodeDepth::Design);
    let mut fidelity = SourceFidelity::new(digest.clone());
    fidelity
        .insert_retained_record(
            UnknownId::mint("synthetic:source:record#one").expect("record identity"),
            RetainedSourceRecord::whole("source", vec![1])
                .with_untyped([ArenaClass::Model, ArenaClass::Design]),
        )
        .expect("distinct record identity");
    let sidecar = DecodeSidecar::bind_sha256(digest, report, fidelity);
    let document =
        cadmpeg_ir::hash::finite_json::to_json_value(&sidecar).expect("the sidecar serializes");
    let schema: Value = serde_json::from_str(cadmpeg_ir::DECODE_SIDECAR_JSON_SCHEMA)
        .expect("the sidecar schema is JSON");
    let read = |text: &str| {
        let value = DecodeSidecar::read(text)
            .map(|(sidecar, _)| sidecar)
            .map_err(|error| <serde_json::Error as serde::de::Error>::custom(error.to_string()))?;
        cadmpeg_ir::hash::finite_json::to_json_value(&value)
    };
    let mut classified = document.clone();
    classified["fidelity"]["annotations"]["exactness"] = json!({
        "synthetic:source:record#one": {"kind": "fields", "fields": {"name": "derived"}},
    });
    read(&classified.to_string()).expect("the classified sidecar reads");
    let report = cadmpeg_test_support::schema_sweep::sweep(
        &schema,
        &[document.clone(), classified],
        &document,
        &read,
    );
    assert!(report.unreached.is_empty(), "{:?}", report.unreached);
    assert!(report.unprobed.is_empty(), "{:?}", report.unprobed);
    assert!(report.accepting.is_empty(), "{:?}", report.accepting);
}

#[test]
fn every_schema_position_has_one_spelling() {
    let schema: Value =
        serde_json::from_str(cadmpeg_ir::CADIR_JSON_SCHEMA).expect("the schema is JSON");
    let empty = cadmpeg_ir::hash::finite_json::to_json_value(&CadIr::empty())
        .expect("the empty document serializes");
    let read = |text: &str| {
        cadmpeg_ir::hash::finite_json::to_json_value(&serde_json::from_str::<CadIr>(text)?)
    };
    let report = cadmpeg_test_support::schema_sweep::sweep(&schema, &documents(), &empty, &read);
    println!(
        "reached {} of {} definitions and probed {} struct positions, {} data-free \
         enums, {} sets and pair-maps, and {} ordered member lists; {} targets from \
         documents, {} built from the schema; {} uninhabited; read {} documents",
        report.definitions_reached,
        report.definitions,
        report.positions,
        report.names,
        report.sets,
        report.ordered,
        report.from_documents,
        report.built,
        report.uninhabited.len(),
        report.reads,
    );
    assert!(
        report.unreached.is_empty(),
        "{} schema targets are reached by no document:\n{}",
        report.unreached.len(),
        report.unreached.join("\n")
    );
    assert!(
        report.unprobed.is_empty(),
        "{} value positions have no sample to probe. Give each one in `seed_documents()` \
         in crates/cadmpeg-test-support/tests/golden_tests/schema_sweep.rs: a document \
         the readers accept that holds the position, and for a unique list two of its \
         members:\n{}",
        report.unprobed.len(),
        report.unprobed.join("\n")
    );
    let mut accepting = report.accepting;
    for admitted in INTERIM_SECOND_SPELLINGS {
        assert!(
            accepting.remove(*admitted),
            "the interim second spelling is no longer admitted; delete its entry: {admitted}"
        );
    }
    assert!(
        accepting.is_empty(),
        "{} second spellings are admitted:\n{}",
        accepting.len(),
        accepting.iter().cloned().collect::<Vec<_>>().join("\n")
    );
}

const INTERIM_SECOND_SPELLINGS: &[&str] = &[
    "#/$defs/PmiDefinition/oneOf/4/properties/modifiers: duplicate member is accepted",
    "#/$defs/PmiDefinition/oneOf/4/properties/modifiers: two members out of order are read and written back sorted",
];

fn documents() -> Vec<Value> {
    let mut documents = Vec::new();
    for (_, golden) in parsed_goldens() {
        let mut roots = Vec::new();
        collect_documents(golden, &mut String::new(), &mut roots, &mut Vec::new());
        documents.extend(
            roots
                .into_iter()
                .filter(|(_, ir)| !states_native_elision(ir))
                .map(|(_, ir)| ir.clone()),
        );
    }
    let examples = [
        CadIr::empty(),
        cadmpeg_ir::examples::unit_cube().expect("the unit cube builds"),
        cadmpeg_ir::examples::directed_subd_sum().expect("the subd sum builds"),
    ];
    documents.extend(
        examples
            .iter()
            .map(|ir| json::to_value(ir).expect("a CadIr serializes")),
    );
    documents.extend(hand_written_documents().into_iter().map(|(_, ir)| ir));
    for (name, seed) in seed_documents() {
        if let Err(error) = from_json_value::<CadIr>(&seed) {
            panic!("the {name} seed does not read back: {error}");
        }
        documents.push(seed);
    }
    documents
}

fn seed_documents() -> Vec<(&'static str, Value)> {
    let identity = json!(cadmpeg_ir::transform::Transform::identity());
    let polar = |poles: Value| {
        json!({
            "geometry": {
                "kind": "polar_nurbs",
                "degree": 1,
                "knots": [0.0, 0.0, 1.0, 1.0],
                "periodic": false,
                "poles": poles,
            },
            "id": "test:sweep:pcurve#0",
            "metadata": {"form": {"fit_tolerance": 0.01}, "kind": "general"},
        })
    };
    let parameter = |key: u32| json!({"target": {"kind": "parameter", "value": format!("test:sweep:parameter#{key}")}});
    let measure = |kind: &str| json!({"kind": {"kind": kind}, "of": {"kind": "model"}});
    vec![
        (
            "polynomial polar NURBS",
            document(
                "pcurves",
                polar(json!({
                    "kind": "polynomial",
                    "poles": [
                        {"axial": 0.0, "radial": {"u": 1.0, "v": 0.0}},
                        {"axial": 1.0, "radial": {"u": 1.0, "v": 1.0}},
                    ],
                })),
            ),
        ),
        (
            "rational polar NURBS",
            document(
                "pcurves",
                polar(json!({
                    "kind": "rational",
                    "poles": [
                        {"axial": 0.0, "radial": {"u": 1.0, "v": 0.0}, "weight": 1.0},
                        {"axial": 1.0, "radial": {"u": 1.0, "v": 1.0}, "weight": 1.0},
                    ],
                })),
            ),
        ),
        (
            "corner channel",
            document(
                "tessellations",
                json!({
                    "channels": [{
                        "addressing": {"kind": "corner", "indices": [0, 0, 0]},
                        "data": "AAAAAAAAAAA=",
                        "item_size": 8,
                        "kind": "test:channel",
                    }],
                    "feature_edges": [],
                    "id": "test:sweep:tessellation#0",
                    "of": {"kind": "unresolved"},
                    "mesh": {
                        "kind": "shaded_list",
                        "triangles": [[0, 1, 2]],
                        "vertices": [
                            {"normal": {"x": 0.0, "y": 0.0, "z": 1.0}, "position": {"x": 0.0, "y": 0.0, "z": 0.0}},
                            {"normal": {"x": 0.0, "y": 0.0, "z": 1.0}, "position": {"x": 1.0, "y": 0.0, "z": 0.0}},
                            {"normal": {"x": 0.0, "y": 0.0, "z": 1.0}, "position": {"x": 0.0, "y": 1.0, "z": 0.0}},
                        ],
                    },
                    "texture_assignments": [],
                    "texture_coordinates": [],
                    "triangle_groups": [],
                }),
            ),
        ),
        (
            "neutral parameter expression with a blank native option",
            design_document(
                "parameters",
                json!({
                    "definition": {
                        "kind": "expression",
                        "value": {
                            "kind": "neutral",
                            "value": {
                                "text": "@0 > $0",
                                "refs": [parameter(0)],
                                "measures": [measure("length")],
                            },
                        },
                    },
                    "id": "test:sweep:parameter#1",
                    "kind": {"kind": "boolean"},
                    "native_options": {"test:note": {"kind": "blank", "value": " "}},
                    "scope": "test:sweep:product-definition#0",
                    "source_settings": {},
                }),
            ),
        ),
        (
            "sketch loop inventory with directed fragment uses",
            design_document(
                "sketches",
                json!({
                    "id": "test:sweep:sketch#0",
                    "owner": "test:sweep:feature#0",
                    "plane": {"kind": "block"},
                    "solve": {"status": "current"},
                    "loops": [
                        {"kind": "unread"},
                        {"kind": "boundary", "value": [
                            {
                                "entity": "test:sweep:sketch-entity#0",
                                "fragment": {
                                    "index": 0,
                                    "count": 2,
                                    "ends": [{"u": 0.0, "v": 0.0}, {"u": 1.0, "v": 0.0}],
                                },
                                "reversed": true,
                            },
                            {"entity": "test:sweep:sketch-entity#1", "reversed": false},
                        ]},
                    ],
                    "native_options": {},
                    "source_settings": {},
                }),
            ),
        ),
        (
            "sketch block instance with resolved placement",
            design_document(
                "sketch_entities",
                json!({
                    "id": "test:sweep:sketch-entity#0",
                    "sketch": "test:sweep:sketch#0",
                    "definition": {
                        "kind": "defined",
                        "value": {
                            "form": {
                                "kind": "block_instance",
                                "value": {
                                    "block": "test:sweep:sketch#1",
                                    "angle": {"kind": "literal", "value": 0.5},
                                    "scale": {"kind": "literal", "value": 2.0},
                                    "placement": [[1.0, 0.0, 3.0], [0.0, 1.0, 4.0]],
                                },
                            },
                        },
                    },
                    "roles": [],
                    "native_options": {},
                    "source_settings": {},
                }),
            ),
        ),
        (
            "current state with poses",
            design_document(
                "scopes",
                json!({
                    "active_arrangements": [],
                    "current": [{
                        "at": {"kind": "start", "value": "test:sweep:container#0"},
                        "bodies": [],
                        "poses": [
                            [
                                [{"occurrence": {"kind": "occurrence", "value": "test:sweep:occurrence#0"}}],
                                identity,
                            ],
                            [
                                [{"occurrence": {"kind": "native", "value": {"codec": "inventor", "value": {"kind": "text", "value": "occurrence 1"}}}}],
                                identity,
                            ],
                        ],
                        "status": "current",
                    }],
                    "definition": "test:sweep:product-definition#0",
                    "occurrences": {},
                    "roots": ["test:sweep:container#0"],
                    "unproduced": ["test:sweep:body#0", "test:sweep:body#1"],
                }),
            ),
        ),
        (
            "evaluation state delta with names, instance_bodies, and poses",
            design_document(
                "evaluations",
                json!({
                    "content": {
                        "base": {"kind": "empty"},
                        "delta": {
                            "instance_bodies": [
                                [
                                    [{"occurrence": {"kind": "occurrence", "value": "test:sweep:occurrence#0"}}],
                                    ["test:sweep:body#0"],
                                ],
                                [
                                    [{"occurrence": {"kind": "occurrence", "value": "test:sweep:occurrence#1"}}],
                                    null,
                                ],
                            ],
                            "members": {},
                            "names": [
                                [{"kind": "body", "value": "test:sweep:body#0"}, null],
                                [{"kind": "body", "value": "test:sweep:body#1"}, null],
                            ],
                            "owners": {},
                            "poses": [
                                [
                                    [{"occurrence": {"kind": "occurrence", "value": "test:sweep:occurrence#0"}}],
                                    identity,
                                ],
                                [
                                    [{"occurrence": {"kind": "occurrence", "value": "test:sweep:occurrence#1"}}],
                                    null,
                                ],
                            ],
                            "records": cadmpeg_ir::document::Topology::default(),
                            "removed": [],
                        },
                    },
                    "id": "test:sweep:evaluation#0",
                    "of": {"kind": "state", "value": {"kind": "start", "value": "test:sweep:container#0"}},
                    "scope": "test:sweep:product-definition#0",
                    "status": "current",
                }),
            ),
        ),
        ("presentation text style and other names", {
            let mut document = json::to_value(CadIr::empty()).expect("a CadIr serializes");
            document["model"]["pmi"] = json!([
                {
                    "id": "test:sweep:pmi#other",
                    "targets": [],
                    "definition": {
                        "kind": "dimension",
                        "dimension": {
                            "kind": "native", "codec": "step",
                            "value": {"kind": "text", "value": "chamfer"}
                        },
                        "modifiers": [],
                    },
                    "native_options": {},
                    "source_settings": {},
                },
                {
                    "id": "test:sweep:pmi#styled",
                    "targets": [],
                    "definition": {
                        "kind": "presentation",
                        "semantics": [],
                        "curves": [],
                        "assets": [],
                        "anchor": {"horizontal": "left", "vertical": "baseline"},
                        "text_style": {"height": 2.5, "font_family": "iso"},
                        "form": {"kind": "dimension", "anchors": []},
                    },
                    "native_options": {},
                    "source_settings": {},
                },
                {
                    "id": "test:sweep:pmi#tolerance",
                    "targets": [],
                    "definition": {
                        "kind": "geometric_tolerance",
                        "magnitude": {"quantity": "length", "value": 0.05},
                        "modifiers": [],
                        "tolerance": {
                            "kind": "native", "codec": "step",
                            "value": {"kind": "text", "value": "vendor"}
                        },
                        "zones": [],
                    },
                    "native_options": {},
                    "source_settings": {},
                },
            ]);
            document
        }),
        ("drawn edge classes", {
            let mut document = json::to_value(CadIr::empty()).expect("a CadIr serializes");
            document["model"]["drawings"] = json!([{
                "id": "test:sweep:drawing#view",
                "definition": {
                    "kind": "view",
                    "shows": [],
                    "edge_classes": {"hidden_hard": false, "visible_seam": true},
                    "curves": [],
                },
                "assets": [],
                "native_options": {},
                "source_settings": {},
            }]);
            document
        }),
        (
            "turning limits and a neutral process expression",
            process_limits_document(),
        ),
        (
            "hole with points centers",
            design_document(
                "features",
                json!({
                    "definition": {
                        "operation": {
                            "kind": "hole",
                            "value": {
                                "native_options": {},
                                "positions": {
                                    "kind": "points",
                                    "value": {
                                        "centers": ["points", "circles"],
                                        "points": {
                                            "at": {"kind": "input"},
                                            "picks": {"kind": "unread"},
                                        },
                                    },
                                },
                                "series": [],
                                "shape": {"kind": "bore"},
                                "source_settings": {},
                            },
                        },
                    },
                    "id": "test:sweep:feature#0",
                }),
            ),
        ),
        (
            "hole with points_and_placed centers",
            design_document(
                "features",
                json!({
                    "definition": {
                        "operation": {
                            "kind": "hole",
                            "value": {
                                "native_options": {},
                                "positions": {
                                    "kind": "points_and_placed",
                                    "value": {
                                        "centers": ["points", "circles"],
                                        "placed": [],
                                        "points": {
                                            "at": {"kind": "input"},
                                            "picks": {"kind": "unread"},
                                        },
                                    },
                                },
                                "series": [],
                                "shape": {"kind": "bore"},
                                "source_settings": {},
                            },
                        },
                    },
                    "id": "test:sweep:feature#0",
                }),
            ),
        ),
        (
            "corner seam with a butt seam and a round relief",
            corner_seam_document(
                json!({"kind": "butt", "value": {"gap": {"kind": "literal", "value": 0.5}}}),
                Some(
                    json!({"kind": "round", "value": {"diameter": {"kind": "literal", "value": 2.0}}}),
                ),
            ),
        ),
        (
            "corner seam with an overlap seam and a square relief",
            corner_seam_document(
                json!({"kind": "overlap", "value": {"gap": {"kind": "literal", "value": 0.0}, "over": "second"}}),
                Some(
                    json!({"kind": "square", "value": {"width": {"kind": "literal", "value": 2.0}}}),
                ),
            ),
        ),
        (
            "corner seam with a native seam and no stated relief",
            corner_seam_document(json!({"kind": "native", "value": "test:seam"}), None),
        ),
        (
            "corner seam with a trim-to-bend relief",
            corner_seam_document(
                json!({"kind": "overlap", "value": {}}),
                Some(json!({"kind": "trim_to_bend"})),
            ),
        ),
        (
            "corner relief with a round relief about the wall end lines",
            corner_relief_document(
                json!({"kind": "round", "value": {"diameter": {"kind": "literal", "value": 8.0}}}),
                "wall_end_lines",
            ),
        ),
        (
            "corner relief with a square relief of no stated width",
            corner_relief_document(json!({"kind": "square", "value": {}}), "bend_centre_lines"),
        ),
        (
            "corner relief with a tear",
            corner_relief_document(json!({"kind": "tear"}), "wall_end_lines"),
        ),
        (
            "pick resolution with alias and unresolved evidence",
            design_document(
                "features",
                json!({
                    "id": "test:sweep:feature#0",
                    "definition": {
                        "operation": {
                            "kind": "delete_bodies",
                            "value": {
                                "bodies": {
                                    "at": {"kind": "input"},
                                    "picks": {
                                        "kind": "named",
                                        "value": [
                                            {
                                                "target": {"kind": "feature", "value": "test:sweep:feature#1"},
                                                "resolved": [{"kind": "edge", "value": "test:sweep:edge#0"}]
                                            },
                                            {
                                                "target": {"kind": "feature", "value": "test:sweep:feature#2"},
                                                "resolved": [{"kind": "edge", "value": "test:sweep:edge#0"}],
                                                "resolution": {"kind": "alias"}
                                            },
                                            {
                                                "target": {"kind": "feature", "value": "test:sweep:feature#3"},
                                                "resolution": {
                                                    "kind": "unresolved",
                                                    "reason": "multiple_candidates",
                                                    "candidates": [{"kind": "edge", "value": "test:sweep:edge#0"}]
                                                }
                                            },
                                            {
                                                "target": {"kind": "feature", "value": "test:sweep:feature#4"},
                                                "resolution": {
                                                    "kind": "unresolved",
                                                    "reason": "not_found"
                                                }
                                            },
                                            {
                                                "target": {"kind": "feature", "value": "test:sweep:feature#5"},
                                                "resolution": {
                                                    "kind": "unresolved",
                                                    "reason": "conflicting_identities"
                                                }
                                            },
                                            {
                                                "target": {"kind": "feature", "value": "test:sweep:feature#6"},
                                                "resolution": {
                                                    "kind": "unresolved",
                                                    "reason": "different_evaluation"
                                                }
                                            }
                                        ]
                                    }
                                },
                                "native_options": {},
                                "source_settings": {}
                            }
                        }
                    }
                }),
            ),
        ),
    ]
}

fn corner_seam_document(seam: Value, relief: Option<Value>) -> Value {
    let edge = |key: u32| {
        json!({
            "at": {"kind": "input"},
            "picks": {"kind": "named", "value": [{"target": {"kind": "feature", "value": format!("test:sweep:feature#{key}")}}]},
        })
    };
    let mut value = json!({
        "corners": [[edge(1), edge(2)], [edge(3), edge(4)]],
        "rule": "test:sweep:sheet-metal-rule#0",
    });
    value["seam"] = seam;
    if let Some(relief) = relief {
        value["relief"] = relief;
    }
    corner_document("corner_seam", &value)
}

/// A design whose one feature is a one-corner relief about `centre`.
fn corner_relief_document(relief: Value, centre: &str) -> Value {
    let edge = |key: u32| {
        json!({
            "at": {"kind": "input"},
            "picks": {"kind": "named", "value": [{"target": {"kind": "feature", "value": format!("test:sweep:feature#{key}")}}]},
        })
    };
    let mut value = json!({
        "corners": [[edge(1), edge(2)]],
        "centre": centre,
    });
    value["relief"] = relief;
    corner_document("corner_relief", &value)
}

/// A design whose one feature is the sheet-metal operation `kind` of `value`.
fn corner_document(kind: &str, value: &Value) -> Value {
    design_document(
        "features",
        json!({
            "definition": {
                "operation": {
                    "kind": "sheet_metal",
                    "value": {
                        "kind": {"kind": kind, "value": value},
                        "native_options": {},
                        "source_settings": {},
                    },
                },
            },
            "id": "test:sweep:feature#0",
        }),
    )
}

/// Heights, radial limits, axial limits, a tool guid, and a neutral process
/// expression. No other document states these arms.
fn process_limits_document() -> Value {
    let parameters = json!([
        "test:sweep:process-parameter#0",
        "test:sweep:process-parameter#1",
    ]);
    let choice = |value: Value| json!({"parameters": parameters.clone(), "value": value});
    let kind = |name: &str| json!({"kind": name});
    let tagged = |name: &str, value: Value| json!({"kind": name, "value": value});
    let rate = json!({"kind": "per_time", "value": {"kind": "literal", "value": 1.0}});
    let feeds = json!([
        [{"kind": "cutting"}, rate],
        [{"kind": "plunge"}, rate],
    ]);
    let technology = json!({
        "compensation": choice(kind("left")),
        "coolant": choice(kind("off")),
        "corners": choice(json!("sharp")),
        "cut_mode": choice(kind("climb")),
        "feeds": feeds.clone(),
        "helix_rise": choice(tagged("pitch", json!({"kind": "literal", "value": 1.0}))),
        "jet_cut": choice(kind("through")),
        "pass_transition": choice(json!("arc")),
        "rest": choice(kind("setup_stock")),
        "spindle_direction": choice(json!("clockwise")),
        "stepdown_rule": choice(json!("fixed")),
        "tabs": {
            "placement": tagged("native", json!("mode")),
            "shape": choice(json!("rectangular")),
        },
        "thread_hand": choice(json!("right")),
        "turning_side": choice(json!("outside")),
    });
    let height = |from: Value| json!({"from": choice(from)});
    let from_base = |base: Value| choice(json!({"kind": "from", "value": {"base": base}}));
    let axial = |base: Value, point: Option<&str>| {
        let mut limit = json!({"base": choice(base)});
        if let Some(point) = point {
            limit["point"] = choice(json!(point));
        }
        limit
    };
    let operation = |key: &str, heights: Value, radii: Value, axial_limits: Value| {
        json!({
            "axial": axial_limits,
            "configuration_states": {},
            "features": [],
            "geometry": [],
            "groups": [],
            "heights": heights,
            "id": format!("test:sweep:operation#{key}"),
            "kind": {"class": {"kind": "milling", "value": "side"}, "kind": "machining"},
            "native_kind": {"codec": "f3d", "value": {"kind": "text", "value": key}},
            "cycle": {
                "kind": choice(kind("drill")),
                "probe_at": choice(json!("nominal")),
            },
            "leads": {
                "entry": {
                    "line_turn": choice(json!({
                        "from": choice(json!("cut")),
                        "kind": "angle",
                    })),
                },
            },
            "linking": {"retract": choice(kind("full"))},
            "plunge": {"kind": choice(kind("tool_axis"))},
            "radii": radii,
            "technology": technology.clone(),
        })
    };
    let mut document = json::to_value(CadIr::empty()).expect("a CadIr serializes");
    document["process"]["operations"] = json!([
        operation(
            "0",
            json!({
                "bottom": height(kind("model_bottom")),
                "clearance": height(kind("wcs")),
                "feed": height(kind("stock_bottom")),
                "retract": height(kind("stock_top")),
                "top": height(kind("model_top")),
            }),
            json!({
                "inner": from_base(kind("stock_inner")),
                "inner_clearance": from_base(tagged("selection_max", json!("drive"))),
                "outer": from_base(kind("stock_outer")),
                "outer_clearance": from_base(tagged("selection_min", json!("drive"))),
                "outer_retract": from_base(json!({
                    "kind": "positions",
                    "value": {"side": choice(json!("front")), "slot": "points"},
                })),
            }),
            json!({
                "back": axial(kind("model_back"), Some("cutting_edge")),
                "front": axial(kind("model_front"), Some("contact_point")),
            }),
        ),
        operation(
            "1",
            json!({
                "bottom": height(kind("wcs")),
                "clearance": height(tagged("height", json!("clearance"))),
                "feed": height(kind("geometry")),
                "retract": height(tagged("selection", json!("slot"))),
                "top": height(tagged("native", json!("mode"))),
            }),
            json!({
                "inner": from_base(tagged("limit", json!("outer"))),
                "outer": choice(json!({
                    "kind": "absolute",
                    "value": {"kind": "radius", "value": {"kind": "literal", "value": 1.0}},
                })),
                "outer_clearance": from_base(tagged("native", json!("mode"))),
            }),
            json!({
                "back": axial(tagged("native", json!("mode")), None),
                "front": axial(kind("stock_front"), None),
            }),
        ),
    ]);
    document["process"]["tools"] = json!([{
        "class": "flat_endmill",
        "cutter": {},
        "id": "test:sweep:tool#0",
        "library": {"kind": "guid", "value": "00112233-4455-6677-8899-aabbccddeeff"},
        "native_kind": {"codec": "f3d", "value": {"kind": "text", "value": "tool"}},
        "nc": {},
    }]);
    document["process"]["parameters"] = json!([{
        "definition": {
            "kind": "expression",
            "value": {
                "kind": "neutral",
                "value": {
                    "measures": [{"kind": {"kind": "length"}, "of": {"kind": "model"}}],
                    "refs": [{"kind": "process", "value": "test:sweep:process-parameter#0"}],
                    "text": "@0 > $0",
                },
            },
        },
        "id": "test:sweep:process-parameter#0",
        "name": "depth",
        "owner": {"kind": "operation", "value": "test:sweep:operation#0"},
    }]);
    document["process"]["presets"] = json!([{
        "id": "test:sweep:preset#0",
        "nc": {},
        "technology": {"feeds": feeds},
        "tool": "test:sweep:tool#0",
    }]);
    document["process"]["programs"] = json!([{
        "id": "test:sweep:program#0",
        "output": {"unit": choice(json!("mm"))},
        "steps": [],
        "unstated": "members",
    }]);
    document["process"]["setups"] = json!([{
        "id": "test:sweep:setup#0",
        "job": choice(kind("milling")),
        "scope": "test:sweep:product-definition#0",
        "steps": [],
        "stock": choice(tagged("native", json!("mode"))),
        "wcs": {
            "orientation": choice(kind("model")),
            "origin": choice(kind("model_origin")),
        },
        "work_offsets": [choice(kind("default"))],
        "workpieces": [],
    }]);
    document
}

fn design_document(arena: &str, element: Value) -> Value {
    let mut document = json::to_value(CadIr::empty()).expect("a CadIr serializes");
    assert!(
        document["design"].get(arena).is_some(),
        "no design arena {arena}"
    );
    document["design"][arena] = Value::Array(vec![element]);
    document
}

fn document(arena: &str, element: Value) -> Value {
    let mut document = json::to_value(CadIr::empty()).expect("a CadIr serializes");
    let home = ["geometry", "model"]
        .into_iter()
        .find(|home| document[*home].get(arena).is_some())
        .unwrap_or_else(|| panic!("no document root holds the arena {arena}"));
    document[home][arena] = Value::Array(vec![element]);
    document
}
