// SPDX-License-Identifier: Apache-2.0
//! STEP writer and round-trip tests for path-qualified occurrence overrides.

use cadmpeg_ir::appearance::{Appearance, AppearanceBinding, AppearanceTarget};
use cadmpeg_ir::design::ids::{ConfigurationId, FeatureId};
use cadmpeg_ir::design::refs::{ConfigurationRef, Evaluated, StateRef};
use cadmpeg_ir::design::selection::{OccurrencePath, PathStep, StepRef};
use cadmpeg_ir::examples::unit_cube;
use cadmpeg_ir::ids::{AppearanceBindingId, AppearanceId, OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::provenance::ExternalDocument;
use cadmpeg_ir::products::{Occurrence, ProductDefinition, ProductDefinitionKind, Storage};
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::topology::Color;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;

use crate::loss::StepLossCode;
use crate::parse::{parse as parse_step, Value};
use crate::test_support::exchange::{decode_source, written_step};
use crate::test_support::{assert_valid, has_loss, retains_record};
use crate::StepSchema;

const BLUE: (f64, f64, f64) = (0.0, 0.0, 1.0);
const RED: (f64, f64, f64) = (1.0, 0.0, 0.0);
const GREEN: (f64, f64, f64) = (0.0, 1.0, 0.0);
const YELLOW: (f64, f64, f64) = (1.0, 1.0, 0.0);

fn rgb(r: f64, g: f64, b: f64) -> Color {
    Color::new(r, g, b, 1.0).expect("valid opaque RGB color")
}

fn rgb_of(color: Option<Color>) -> Option<(f64, f64, f64)> {
    color.map(|c| (c.r(), c.g(), c.b()))
}

fn translation(x: f64, y: f64, z: f64) -> Transform {
    let mut rows = Transform::identity().affine_rows();
    rows[0][3] = x;
    rows[1][3] = y;
    rows[2][3] = z;
    Transform::affine(rows).expect("finite translation")
}

fn def_id(key: &str) -> ProductDefinitionId {
    ProductDefinitionId::mint(format!("test:model:product-definition#{key}")).expect("def id")
}

fn occ_id(key: &str) -> OccurrenceId {
    OccurrenceId::mint(format!("test:model:occurrence#{key}")).expect("occ id")
}

fn occ_path(keys: &[&str]) -> OccurrencePath {
    OccurrencePath(
        keys.iter()
            .map(|key| PathStep::new(StepRef::Occurrence(occ_id(key))))
            .collect(),
    )
}

fn add_override(
    ir: &mut CadIr,
    binding_key: &str,
    appearance_key: &str,
    name: &str,
    color: (f64, f64, f64),
    target: InstanceTarget<AppearanceTarget>,
) {
    let app_id =
        AppearanceId::mint(format!("test:model:appearance#{appearance_key}")).expect("app id");
    ir.model.appearances.push(Appearance {
        name: Some(name.to_owned()),
        base_color: Some(rgb(color.0, color.1, color.2)),
        ..Appearance::new(app_id.clone())
    });
    let bind_id =
        AppearanceBindingId::mint(format!("test:model:binding#{binding_key}")).expect("binding id");
    ir.model
        .appearance_bindings
        .push(AppearanceBinding::new(bind_id, target, app_id));
}

/// Minimal nested assembly from issue #5563:
/// - One blue part placed twice in a subassembly (`sub-1`, `sub-2` -> `part-1`, `part-2`).
/// - One face of the part has its own yellow appearance.
/// - Only `sub-1 -> part-2` gets a red occurrence override.
fn nested_four_copy_fixture() -> (CadIr, cadmpeg_ir::ids::BodyId, cadmpeg_ir::ids::FaceId) {
    let mut ir = unit_cube().expect("unit cube fixture is admitted");
    let body_id = ir.geometry.bodies[0].id.clone();
    let yellow_face_id = ir.geometry.faces[0].id.clone();
    ir.geometry.bodies[0].color = Some(rgb(BLUE.0, BLUE.1, BLUE.2));
    ir.geometry.faces[0].color = Some(rgb(YELLOW.0, YELLOW.1, YELLOW.2));

    let mut part = ProductDefinition::new(def_id("part"), Storage::Embedded);
    part.kind = Some(ProductDefinitionKind::Part);
    part.label = Some("Part".into());
    part.bodies = vec![body_id.clone()];

    let mut sub = ProductDefinition::new(def_id("sub"), Storage::Embedded);
    sub.kind = Some(ProductDefinitionKind::Assembly);
    sub.label = Some("Subassembly".into());
    sub.occurrences = vec![occ_id("part-1"), occ_id("part-2")];

    let mut root = ProductDefinition::root(def_id("root"), ExternalDocument::default());
    root.label = Some("Root".into());
    root.occurrences = vec![occ_id("sub-1"), occ_id("sub-2")];

    let make_occ = |key: &str, name: &str, proto: &str, x: f64, y: f64| Occurrence {
        name: Some(name.into()),
        ..Occurrence::new(occ_id(key), def_id(proto), Some(translation(x, y, 0.0)))
    };

    ir.model.product_definitions = vec![part, sub, root];
    ir.model.occurrences = vec![
        make_occ("sub-1", "sub-1", "sub", 0.0, 0.0),
        make_occ("sub-2", "sub-2", "sub", 0.0, 50.0),
        make_occ("part-1", "part-1", "part", 0.0, 0.0),
        make_occ("part-2", "part-2", "part", 20.0, 0.0),
    ];

    add_override(
        &mut ir,
        "red-s1-p2",
        "override-red",
        "override red",
        RED,
        InstanceTarget {
            entity: AppearanceTarget::Body(body_id.clone()),
            path: Some(occ_path(&["sub-1", "part-2"])),
            state: None,
        },
    );

    (ir, body_id, yellow_face_id)
}

/// Locates the four decoded `(sub_name, part_name)` occurrence paths in a
/// decoded IR without relying on input IDs or record order.
fn decoded_path(ir: &CadIr, sub_name: &str, part_name: &str) -> OccurrencePath {
    let sub_occ = ir
        .model
        .occurrences
        .iter()
        .find(|occ| occ.name.as_deref() == Some(sub_name))
        .expect("subassembly occurrence");
    let part_occ = ir
        .model
        .occurrences
        .iter()
        .find(|occ| occ.name.as_deref() == Some(part_name))
        .expect("part occurrence");
    OccurrencePath(vec![
        PathStep::new(StepRef::Occurrence(sub_occ.id.clone())),
        PathStep::new(StepRef::Occurrence(part_occ.id.clone())),
    ])
}

/// Independently extracts `(sub_name, part_name)` from each emitted
/// `CONTEXT_DEPENDENT_OVER_RIDING_STYLED_ITEM.style_context` directly from the
/// parsed STEP exchange.
fn emitted_cdorsi_contexts(step_text: &str) -> Vec<Vec<String>> {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let (exchange, _) = parse_step(step_text.as_bytes(), &ctx).expect("valid STEP exchange");

    let mut rel_to_name = std::collections::BTreeMap::new();
    for (_, cdsr) in exchange.entities("CONTEXT_DEPENDENT_SHAPE_REPRESENTATION") {
        let Some(p) = cdsr
            .partials
            .iter()
            .find(|partial| partial.name == "CONTEXT_DEPENDENT_SHAPE_REPRESENTATION")
        else {
            continue;
        };
        let (Some(Value::Reference(rel_id)), Some(Value::Reference(pds_id))) =
            (p.parameters.first(), p.parameters.get(1))
        else {
            continue;
        };
        let Some(pds) = exchange.records().get(*pds_id) else {
            continue;
        };
        let Some(Value::Reference(nauo_id)) = pds
            .partials
            .iter()
            .find(|partial| partial.name == "PRODUCT_DEFINITION_SHAPE")
            .and_then(|pp| pp.parameters.get(2))
        else {
            continue;
        };
        let Some(nauo) = exchange.records().get(*nauo_id) else {
            continue;
        };
        let Some(Value::String(name)) = nauo
            .partials
            .iter()
            .find(|partial| partial.name == "NEXT_ASSEMBLY_USAGE_OCCURRENCE")
            .and_then(|np| np.parameters.get(1))
        else {
            continue;
        };
        rel_to_name.insert(rel_id, String::from_utf8_lossy(name).into_owned());
    }

    exchange
        .entities("CONTEXT_DEPENDENT_OVER_RIDING_STYLED_ITEM")
        .map(|(_, rec)| {
            let p = rec
                .partials
                .iter()
                .find(|partial| partial.name == "CONTEXT_DEPENDENT_OVER_RIDING_STYLED_ITEM")
                .expect("CDORSI partial");
            let Value::List(list) = p.parameters.last().expect("style_context") else {
                panic!("style_context must be a list");
            };
            list.iter()
                .map(|value| {
                    let Value::Reference(rel_id) = value else {
                        panic!("style_context element must be a reference");
                    };
                    rel_to_name
                        .get(rel_id)
                        .cloned()
                        .expect("relationship must belong to a CDSR/NAUO")
                })
                .collect()
        })
        .collect()
}

fn assert_four_copy_colors(
    decoded: &CadIr,
    expected_override_path: (&str, &str),
    expected_override_color: (f64, f64, f64),
) {
    let body_defs: Vec<_> = decoded
        .model
        .product_definitions
        .iter()
        .filter(|def| !def.bodies.is_empty())
        .collect();
    assert_eq!(body_defs.len(), 1, "part definition must stay shared");
    let body_id = body_defs[0].bodies[0].clone();

    let yellow_faces: Vec<_> = decoded
        .geometry
        .faces
        .iter()
        .filter(|face| {
            rgb_of(
                decoded
                    .effective_display_color(&InstanceTarget {
                        entity: AppearanceTarget::Face(face.id.clone()),
                        path: None,
                        state: None,
                    })
                    .expect("face color resolves"),
            ) == Some(YELLOW)
        })
        .collect();
    assert_eq!(yellow_faces.len(), 1, "exactly one face carries yellow");
    let yellow_face = yellow_faces[0].id.clone();

    let plain_face = decoded
        .geometry
        .faces
        .iter()
        .find(|face| face.id != yellow_face)
        .expect("uncolored face")
        .id
        .clone();

    for sub in ["sub-1", "sub-2"] {
        for part in ["part-1", "part-2"] {
            let path = decoded_path(decoded, sub, part);
            let expected = if (sub, part) == expected_override_path {
                expected_override_color
            } else {
                BLUE
            };
            assert_eq!(
                rgb_of(
                    decoded
                        .effective_display_color(&InstanceTarget {
                            entity: AppearanceTarget::Body(body_id.clone()),
                            path: Some(path.clone()),
                            state: None,
                        })
                        .expect("body color resolves")
                ),
                Some(expected),
                "wrong body color at ({sub}, {part})"
            );
            assert_eq!(
                rgb_of(
                    decoded
                        .effective_display_color(&InstanceTarget {
                            entity: AppearanceTarget::Face(plain_face.clone()),
                            path: Some(path.clone()),
                            state: None,
                        })
                        .expect("plain face color resolves")
                ),
                Some(expected),
                "wrong plain face color at ({sub}, {part})"
            );
            assert_eq!(
                rgb_of(
                    decoded
                        .effective_display_color(&InstanceTarget {
                            entity: AppearanceTarget::Face(yellow_face.clone()),
                            path: Some(path),
                            state: None,
                        })
                        .expect("yellow face color resolves")
                ),
                Some(YELLOW),
                "yellow face lost precedence at ({sub}, {part})"
            );
        }
    }
}

#[test]
fn nested_occurrence_override_round_trips_across_supporting_schemas() {
    let (ir, _, _) = nested_four_copy_fixture();
    for schema in [
        StepSchema::Ap203Edition2,
        StepSchema::Ap214,
        StepSchema::Ap242Edition1,
        StepSchema::Ap242Edition2,
        StepSchema::Ap242Edition3,
    ] {
        let (text, report) = written_step(&ir, schema);
        assert!(
            report.losses.is_empty(),
            "{schema:?}: unexpected write losses: {:#?}",
            report.losses
        );
        assert_eq!(
            emitted_cdorsi_contexts(&text),
            vec![vec!["sub-1".to_owned(), "part-2".to_owned()]],
            "{schema:?}: wrong CDORSI style_context:\n{text}"
        );

        let decoded = decode_source(text);
        assert_valid(decoded.ir());
        assert!(
            !decoded
                .report()
                .losses
                .iter()
                .any(|loss| loss.code == StepLossCode::DecodeWarning.kind()),
            "{schema:?}: unexpected decode warnings: {:#?}",
            decoded.report().losses
        );
        assert_four_copy_colors(decoded.ir(), ("sub-1", "part-2"), RED);
    }
}

#[test]
fn reordering_subassemblies_keeps_override_on_same_path_and_edits_to_green() {
    let (mut ir, _, _) = nested_four_copy_fixture();
    let root = ir
        .model
        .product_definitions
        .iter_mut()
        .find(|def| def.id == def_id("root"))
        .expect("root def");
    root.occurrences.swap(0, 1);
    ir.model.occurrences.swap(0, 1);

    let (text, report) = written_step(&ir, StepSchema::Ap242Edition3);
    assert!(report.losses.is_empty(), "{:#?}", report.losses);
    assert_eq!(
        emitted_cdorsi_contexts(&text),
        vec![vec!["sub-1".to_owned(), "part-2".to_owned()]]
    );
    let decoded = decode_source(text);
    assert_valid(decoded.ir());
    assert_four_copy_colors(decoded.ir(), ("sub-1", "part-2"), RED);

    // Edit the override appearance to green and confirm the other three stay blue.
    let override_app = ir
        .model
        .appearances
        .iter_mut()
        .find(|app| app.name.as_deref() == Some("override red"))
        .expect("override appearance");
    override_app.name = Some("override green".into());
    override_app.base_color = Some(rgb(GREEN.0, GREEN.1, GREEN.2));

    let (green_text, green_report) = written_step(&ir, StepSchema::Ap242Edition3);
    assert!(green_report.losses.is_empty(), "{:#?}", green_report.losses);
    assert_eq!(
        emitted_cdorsi_contexts(&green_text),
        vec![vec!["sub-1".to_owned(), "part-2".to_owned()]]
    );
    let green_decoded = decode_source(green_text);
    assert_valid(green_decoded.ir());
    assert_four_copy_colors(green_decoded.ir(), ("sub-1", "part-2"), GREEN);
}

#[test]
fn occurrence_override_fails_closed_for_ap203e1() {
    let (ir, _, _) = nested_four_copy_fixture();
    let (text, report) = written_step(&ir, StepSchema::Ap203Edition1);
    assert!(
        !text.contains("CONTEXT_DEPENDENT_OVER_RIDING_STYLED_ITEM"),
        "AP203e1 must not emit CDORSI: {text}"
    );
    assert!(!text.contains("COLOUR_RGB('override red'"));
    assert!(has_loss(
        &report.losses,
        StepLossCode::AppearanceBindingInstanceOmitted.kind(),
        &["test:model:binding#red-s1-p2"]
    ));
    let decoded = decode_source(text);
    assert_valid(decoded.ir());
    let yellow_faces = decoded
        .ir()
        .geometry
        .faces
        .iter()
        .filter(|face| {
            rgb_of(
                decoded
                    .ir()
                    .effective_display_color(&InstanceTarget {
                        entity: AppearanceTarget::Face(face.id.clone()),
                        path: None,
                        state: None,
                    })
                    .expect("face color resolves"),
            ) == Some(YELLOW)
        })
        .count();
    let blue_faces = decoded
        .ir()
        .geometry
        .faces
        .iter()
        .filter(|face| {
            rgb_of(
                decoded
                    .ir()
                    .effective_display_color(&InstanceTarget {
                        entity: AppearanceTarget::Face(face.id.clone()),
                        path: None,
                        state: None,
                    })
                    .expect("face color resolves"),
            ) == Some(BLUE)
        })
        .count();
    assert_eq!(yellow_faces, 1);
    assert_eq!(blue_faces, decoded.ir().geometry.faces.len() - 1);
    assert!(decoded
        .ir()
        .model
        .appearance_bindings
        .iter()
        .all(|binding| binding.target.path.is_none()));
}

#[test]
fn occurrence_override_fails_closed_for_dangling_contradictory_and_config_paths() {
    let (mut ir, body_id, _) = nested_four_copy_fixture();

    // Add an unrelated part that owns its own body so we can test wrong-owner paths.
    let other_body = cadmpeg_ir::ids::BodyId::mint("test:model:body#other").expect("other body id");
    let mut other_part = ProductDefinition::new(def_id("other"), Storage::Embedded);
    other_part.kind = Some(ProductDefinitionKind::Part);
    other_part.label = Some("Other".into());
    other_part.bodies = vec![other_body.clone()];
    ir.model.product_definitions.insert(0, other_part);

    // 1. Dangling path.
    add_override(
        &mut ir,
        "dangling",
        "dangling",
        "dangling green",
        GREEN,
        InstanceTarget {
            entity: AppearanceTarget::Body(body_id.clone()),
            path: Some(occ_path(&["sub-1", "missing"])),
            state: None,
        },
    );
    // 2. Discontinuous / broken parent-child chain.
    add_override(
        &mut ir,
        "broken-chain",
        "broken-chain",
        "broken green",
        GREEN,
        InstanceTarget {
            entity: AppearanceTarget::Body(body_id.clone()),
            path: Some(occ_path(&["sub-1", "sub-2"])),
            state: None,
        },
    );
    // 3. Contradictory owner: path ends at `part`, binding targets `other_body`.
    add_override(
        &mut ir,
        "wrong-owner",
        "wrong-owner",
        "wrong owner green",
        GREEN,
        InstanceTarget {
            entity: AppearanceTarget::Body(other_body),
            path: Some(occ_path(&["sub-1", "part-1"])),
            state: None,
        },
    );
    // 4. Configuration/state-specific style without path.
    let cfg = ConfigurationId::mint("test:model:configuration#alt").expect("cfg id");
    let feat = FeatureId::mint("test:model:feature#alt").expect("feature id");
    add_override(
        &mut ir,
        "state-only",
        "state-only",
        "state green",
        GREEN,
        InstanceTarget {
            entity: AppearanceTarget::Body(body_id.clone()),
            path: None,
            state: Some(StateRef {
                configuration: Some(cfg.clone()),
                ..StateRef::new(Evaluated::Tool(feat))
            }),
        },
    );
    // 5. Occurrence step qualified with a configuration.
    let mut cfg_path = occ_path(&["sub-2", "part-1"]);
    cfg_path.0[1].configuration = Some(ConfigurationRef::Local(cfg));
    add_override(
        &mut ir,
        "config-step",
        "config-step",
        "config step green",
        GREEN,
        InstanceTarget {
            entity: AppearanceTarget::Body(body_id),
            path: Some(cfg_path),
            state: None,
        },
    );

    let (text, report) = written_step(&ir, StepSchema::Ap242Edition3);
    assert_eq!(
        emitted_cdorsi_contexts(&text),
        vec![vec!["sub-1".to_owned(), "part-2".to_owned()]]
    );
    for omitted in [
        "test:model:binding#dangling",
        "test:model:binding#broken-chain",
        "test:model:binding#wrong-owner",
        "test:model:binding#state-only",
        "test:model:binding#config-step",
    ] {
        assert!(
            has_loss(
                &report.losses,
                StepLossCode::AppearanceBindingInstanceOmitted.kind(),
                &[omitted]
            ),
            "missing omitted binding {omitted} in {:#?}",
            report.losses
        );
    }
    let decoded = decode_source(text);
    assert_valid(decoded.ir());
    assert_four_copy_colors(decoded.ir(), ("sub-1", "part-2"), RED);
}

#[test]
fn nested_face_occurrence_override_and_conflict_work_cleanly() {
    let (mut ir, body_id, _) = nested_four_copy_fixture();
    let plain_face = ir.geometry.faces[1].id.clone();

    add_override(
        &mut ir,
        "face-green-s2-p1",
        "face-green",
        "face green",
        GREEN,
        InstanceTarget {
            entity: AppearanceTarget::Face(plain_face),
            path: Some(occ_path(&["sub-2", "part-1"])),
            state: None,
        },
    );
    // Conflicting second override on the same body + path.
    add_override(
        &mut ir,
        "conflict-s1-p2",
        "conflict-green",
        "conflict green",
        GREEN,
        InstanceTarget {
            entity: AppearanceTarget::Body(body_id),
            path: Some(occ_path(&["sub-1", "part-2"])),
            state: None,
        },
    );

    let (text, report) = written_step(&ir, StepSchema::Ap242Edition3);
    assert_eq!(
        report
            .losses
            .iter()
            .filter(|loss| loss.code == StepLossCode::AppearanceBindingTargetConflict.kind())
            .count(),
        1,
        "{:#?}",
        report.losses
    );
    assert!(has_loss(
        &report.losses,
        StepLossCode::AppearanceBindingTargetConflict.kind(),
        &["test:model:binding#conflict-s1-p2"]
    ));

    let decoded = decode_source(text);
    assert_valid(decoded.ir());
    let s2_p1_green_faces = decoded
        .ir()
        .geometry
        .faces
        .iter()
        .filter(|face| {
            rgb_of(
                decoded
                    .ir()
                    .effective_display_color(&InstanceTarget {
                        entity: AppearanceTarget::Face(face.id.clone()),
                        path: Some(decoded_path(decoded.ir(), "sub-2", "part-1")),
                        state: None,
                    })
                    .expect("s2-p1 face"),
            ) == Some(GREEN)
        })
        .count();
    assert_eq!(s2_p1_green_faces, 1);
    let s1_p1_green_faces = decoded
        .ir()
        .geometry
        .faces
        .iter()
        .filter(|face| {
            rgb_of(
                decoded
                    .ir()
                    .effective_display_color(&InstanceTarget {
                        entity: AppearanceTarget::Face(face.id.clone()),
                        path: Some(decoded_path(decoded.ir(), "sub-1", "part-1")),
                        state: None,
                    })
                    .expect("s1-p1 face"),
            ) == Some(GREEN)
        })
        .count();
    assert_eq!(s1_p1_green_faces, 0);
}

#[test]
fn hidden_color_occurrence_override_hides_only_that_instance() {
    let (mut ir, _, _) = nested_four_copy_fixture();
    ir.model.appearance_bindings[0].visible = Some(false);

    let (text, report) = written_step(&ir, StepSchema::Ap242Edition3);
    assert!(report.losses.is_empty(), "{:#?}", report.losses);
    assert!(text.contains("INVISIBILITY("));

    let decoded = decode_source(text);
    assert_valid(decoded.ir());
    let body_id = decoded.ir().geometry.bodies[0].id.clone();
    for sub in ["sub-1", "sub-2"] {
        for part in ["part-1", "part-2"] {
            let expected = (sub, part) != ("sub-1", "part-2");
            assert_eq!(
                decoded
                    .ir()
                    .effective_visibility(&InstanceTarget {
                        entity: AppearanceTarget::Body(body_id.clone()),
                        path: Some(decoded_path(decoded.ir(), sub, part)),
                        state: None,
                    })
                    .expect("visibility resolves"),
                expected,
                "wrong visibility at ({sub}, {part})"
            );
        }
    }
    assert!(decoded
        .ir()
        .model
        .occurrences
        .iter()
        .all(|occ| occ.visible != Some(false)));
}

#[test]
fn reader_fails_closed_on_broken_cdorsi_style_context() {
    let (ir, _, _) = nested_four_copy_fixture();
    let (mut text, _) = written_step(&ir, StepSchema::Ap242Edition3);
    let cdorsi_line = text
        .lines()
        .find(|line| line.contains("CONTEXT_DEPENDENT_OVER_RIDING_STYLED_ITEM("))
        .expect("CDORSI line")
        .to_owned();
    let cdorsi_id = cdorsi_line
        .split_once('=')
        .expect("entity id")
        .0
        .trim()
        .trim_start_matches('#');
    let (_, rest) = cdorsi_line
        .rsplit_once('(')
        .expect("style_context list start");
    let first_ref = rest
        .split(',')
        .next()
        .expect("first context ref")
        .trim_end_matches("));");
    let broken = cdorsi_line.replace(&format!("({rest}"), &format!("({first_ref},{first_ref}));"));
    text = text.replace(&cdorsi_line, &broken);

    let decoded = decode_source(text);
    assert_valid(decoded.ir());
    assert!(retains_record(
        decoded.ir(),
        &format!("step:data:context_dependent_over_riding_styled_item#{cdorsi_id}")
    ));
    assert!(has_loss(
        &decoded.report().losses,
        cadmpeg_ir::unknown::part::record_undecoded_kind(),
        &["CONTEXT_DEPENDENT_OVER_RIDING_STYLED_ITEM"]
    ));
    assert_four_copy_colors(decoded.ir(), ("none", "none"), BLUE);
}
