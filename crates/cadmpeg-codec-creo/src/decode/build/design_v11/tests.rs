// SPDX-License-Identifier: Apache-2.0
use cadmpeg_core::serde_erase::json;
use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::design::feature::OperationFamily;
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::selection::{Anchor, PickTarget, Picks};
use cadmpeg_ir::report::check::Check;
use cadmpeg_test_support::EditableDecodeResult;

use super::*;
use crate::decode::feature_record::{GeneratedEntity, RowParameter, RowValue};
use crate::decode::section::test_support::section;
use crate::feature::schema::SchemaClass;

fn feature_id(key: u32) -> FeatureId {
    FeatureId::mint(format!("creo:model:feature#{key}")).expect("feature id")
}

fn record(key: u32, operation: Operation) -> FeatureRecord {
    FeatureRecord {
        name: Some(format!("Feature {key}")),
        native_ref: Some(format!("creo:featdefs:feature_definition#{key}")),
        ..FeatureRecord::new(feature_id(key), operation)
    }
}

fn unread() -> Operation {
    Operation::Native {
        kind: "Future Feature".to_owned(),
    }
}

fn body(key: &str) -> cadmpeg_ir::topology::Body {
    json::from_value(cadmpeg_core::json!({
        "id": format!("creo:visibgeom:body#{key}"),
        "kind": "solid",
    }))
    .expect("body")
}

fn part(bodies: &[&str]) -> (CadIr, ProductDefinitionId) {
    let mut ir = CadIr::empty();
    ir.geometry.bodies = bodies.iter().map(|key| body(key)).collect();
    let definition = crate::decode::with_service_context(|ctx| {
        root_definition(ctx, &mut ir, ProductDefinitionKind::Part)
    })
    .expect("root definition");
    (ir, definition)
}

fn feature_carriers(records: Vec<FeatureRecord>) -> SourceUnitCarriers {
    let mut carriers = SourceUnitCarriers::default();
    for record in records {
        carriers.admit_feature(record).expect("feature");
    }
    carriers
}

/// The design of a model with `records`, `sections`, and one body, and the
/// losses of its projection.
fn project_model(
    records: Vec<FeatureRecord>,
    sections: Vec<crate::decode::section::Section>,
) -> (CadIr, Vec<LossNote>) {
    let carriers = &mut feature_carriers(records);
    let (mut ir, definition) = part(&["1"]);
    for section in sections {
        carriers.admit_section(section);
    }
    let mut losses = Vec::new();
    crate::decode::with_service_context(|ctx| {
        project(
            ctx,
            &crate::test_support::empty_container_scan(),
            carriers,
            &mut ir,
            &definition,
            &mut losses,
        )
    })
    .expect("projection");
    let findings = cadmpeg_ir::validate::validate_neutral(&ir)
        .expect("validation")
        .findings
        .into_iter()
        .filter(|finding| finding.check == Check::Design)
        // The model holds no native records: the projection alone ran.
        .filter(|finding| finding.rule.as_str() != "design.native-ref-does-not-resolve")
        .map(|finding| finding.message)
        .collect::<Vec<_>>();
    assert!(findings.is_empty(), "{findings:?}");
    (ir, losses)
}

fn stated(ir: &CadIr, key: u32) -> &Feature {
    ir.design
        .features
        .iter()
        .find(|feature| feature.id == feature_id(key))
        .expect("projected feature")
}

fn native(ir: &CadIr, key: u32) -> (&str, &cadmpeg_ir::design::options::NativeOptions) {
    match &stated(ir, key).definition.operation {
        FeatureOperation::Native {
            kind,
            native_options,
            ..
        } => (kind.as_str(), native_options),
        other => panic!("no native operation: {other:?}"),
    }
}

#[test]
fn the_timeline_lists_the_records_in_their_order() {
    let (ir, _) = project_model(vec![record(40, unread()), record(1, unread())], Vec::new());
    let scope = &ir.design.scopes[0];
    assert_eq!(scope.roots.len(), 1);
    let [Container::Ordered {
        kind: OrderedKind::Timeline,
        members,
        rollback,
        ..
    }] = ir.design.containers.as_slice()
    else {
        panic!("no timeline: {:?}", ir.design.containers);
    };
    assert_eq!(
        *members,
        [40, 1].map(|key| Member::Feature(feature_id(key)))
    );
    assert_eq!(*rollback, None, "the decoder reads no insert position");
    assert_eq!(scope.current.len(), 1);
    assert_eq!(
        scope.current[0].at,
        Position::After(Member::Container(scope.roots[0].clone()))
    );
    assert_eq!(scope.current[0].bodies, [ir.geometry.bodies[0].id.clone()]);
    let feature = stated(&ir, 40);
    assert_eq!(feature.name.as_deref(), Some("Feature 40"));
    assert_eq!(
        feature
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str),
        Some("creo:featdefs:feature_definition#40")
    );
    assert_eq!(
        feature.suppressed, None,
        "the decoder does not read Creo suppression"
    );
}

#[test]
fn a_section_no_feature_lists_is_a_sketch_feature_outside_the_timeline() {
    let sketch = SketchId::mint("creo:model:sketch#917").expect("sketch id");
    let owner = FeatureId::mint("creo:model:sketch_feature#917").expect("feature id");
    let (ir, _) = project_model(
        vec![record(40, unread())],
        vec![section(&sketch, Vec::new(), Vec::new())],
    );
    assert_eq!(ir.design.scopes[0].roots.len(), 2);
    assert!(ir.design.containers.iter().any(|container| matches!(
        container,
        Container::Unordered { members, .. }
            if *members == BTreeSet::from([Member::Feature(owner.clone())])
    )));
    let feature = ir
        .design
        .features
        .iter()
        .find(|feature| feature.id == owner)
        .expect("sketch feature");
    assert_eq!(
        feature.definition.operation,
        FeatureOperation::Sketch(sketch.clone())
    );
    assert_eq!(feature.name, None);
    assert_eq!(ir.design.sketches[0].owner, owner);
}

#[test]
fn sections_alone_state_no_timeline_and_leave_the_bodies_unproduced() {
    let sketch = SketchId::mint("creo:model:sketch#917").expect("sketch id");
    let (ir, _) = project_model(Vec::new(), vec![section(&sketch, Vec::new(), Vec::new())]);
    let scope = &ir.design.scopes[0];
    assert!(matches!(
        ir.design.containers.as_slice(),
        [Container::Unordered { .. }]
    ));
    assert!(scope.current.is_empty());
    assert_eq!(
        scope.unproduced,
        BTreeSet::from([ir.geometry.bodies[0].id.clone()])
    );
}

#[test]
fn the_one_feature_that_consumes_a_section_owns_it() {
    use crate::decode::operation::{Effect, Extrude, Profile, Travel};
    let sketch = SketchId::mint("creo:model:sketch#917").expect("sketch id");
    let unlisted = FeatureId::mint("creo:model:sketch_feature#917").expect("feature id");
    let extrude = Operation::Extrude(Extrude {
        measured_from_section: false,
        profile: Profile::Sketch(sketch.clone()),
        travel: Travel::Unread,
        extent: None,
        effect: Effect::Unread,
        solid: None,
    });
    let records = |count: u32| {
        (40..40 + count)
            .map(|key| record(key, extrude.clone()))
            .collect()
    };
    let sections = || vec![section(&sketch, Vec::new(), Vec::new())];
    let (ir, _) = project_model(records(1), sections());
    assert_eq!(ir.design.sketches[0].owner, feature_id(40));
    assert_eq!(ir.design.features.len(), 1);
    let (ir, _) = project_model(records(2), sections());
    assert_eq!(ir.design.sketches[0].owner, unlisted);
    let FeatureOperation::Extrude(extrude) = &stated(&ir, 40).definition.operation else {
        panic!("extrude");
    };
    assert!(matches!(extrude.profile.picks, Picks::Unread));
    assert!(extrude.profile.native.is_some());
}

#[test]
fn a_typed_operation_is_marked_where_the_rows_hold_choices() {
    let plane = || Operation::DatumPlane(None);
    let (ir, _) = project_model(
        vec![
            record(1, plane()),
            FeatureRecord {
                choices: true,
                ..record(2, plane())
            },
            FeatureRecord {
                choices: true,
                ..record(3, unread())
            },
        ],
        Vec::new(),
    );
    assert_eq!(stated(&ir, 1).unstated, None);
    assert_eq!(stated(&ir, 2).unstated, Some(Unstated::Members));
    assert_eq!(
        stated(&ir, 3).unstated,
        None,
        "a native operation has no members to leave out"
    );
}

#[test]
fn a_feature_states_later_parents_at_the_current_state() {
    let child = FeatureRecord {
        dependencies: vec![feature_id(1), feature_id(50), feature_id(99)],
        ..record(40, unread())
    };
    let (ir, losses) = project_model(
        vec![record(1, unread()), child, record(50, unread())],
        Vec::new(),
    );
    let (_, options) = native(&ir, 40);
    let [(key, NativeOption::OrderedSelection(parents))] = options.iter().collect::<Vec<_>>()[..]
    else {
        panic!("one selection: {options:?}");
    };
    assert_eq!(key.as_str(), "creo:parents");
    let Picks::Named(picks) = &parents.picks else {
        panic!("named parents");
    };
    assert_eq!(
        picks
            .as_slice()
            .iter()
            .map(|pick| pick.target.clone())
            .collect::<Vec<_>>(),
        [
            PickTarget::Feature(feature_id(1)),
            PickTarget::Feature(feature_id(50))
        ]
    );
    assert!(native(&ir, 1).1.is_empty(), "a feature with no parent");
    assert_eq!(parents.at, Anchor::Current);
    assert!(losses.is_empty(), "{losses:?}");
}

#[test]
fn a_recipe_parent_is_named_even_when_an_operand_uses_its_result() {
    use crate::decode::operation::{Operand, Round};
    let parent = feature_id(1);
    let child = FeatureRecord {
        recipe_parent: Some(parent.clone()),
        dependencies: vec![parent.clone()],
        ..record(
            2,
            Operation::Round(Round {
                edges: Operand::generated(
                    vec![(parent.clone(), 77)],
                    "creo:allfeatur:fillet#2".into(),
                ),
                radius: None,
            }),
        )
    };
    let (ir, _) = project_model(vec![record(1, unread()), child], Vec::new());
    let FeatureOperation::Fillet(fillet) = &stated(&ir, 2).definition.operation else {
        panic!("expected a fillet");
    };
    let NativeOption::OrderedSelection(parents) = fillet
        .native_options
        .get(&options::key("parents").unwrap())
        .unwrap()
    else {
        panic!("expected parent selection");
    };
    let Picks::Named(picks) = &parents.picks else {
        panic!("expected named picks");
    };
    assert_eq!(picks.as_slice()[0].target, PickTarget::Feature(parent));
}

#[test]
fn row_values_are_native_options_under_their_names() {
    let parameter = |name: &str, value| RowParameter {
        name: name.to_owned(),
        value,
    };
    let holder = FeatureRecord {
        row_classes: BTreeSet::from([SchemaClass::Protrusion, SchemaClass::Round]),
        parameters: vec![
            parameter("affected_edge_ids", RowValue::Integers(vec![7, 9])),
            parameter("replay", RowValue::Integer(1)),
            parameter("replay", RowValue::Blank),
            parameter("direction", RowValue::Reals(vec![0.5, f64::INFINITY])),
            parameter("revolution_extent", RowValue::FullTurn),
            parameter(
                "generated_entities",
                RowValue::Generated(vec![GeneratedEntity {
                    entity: 5,
                    source: 6,
                    class: 7,
                }]),
            ),
        ],
        ..record(40, unread())
    };
    let (ir, _) = project_model(vec![holder], Vec::new());
    let (kind, options) = native(&ir, 40);
    assert_eq!(kind, "creo:feature", "rows that establish no class");
    let options = options
        .iter()
        .map(|(key, value)| (key.as_str(), json::to_value(value).expect("option wire")))
        .collect::<BTreeMap<_, _>>();
    let integer = |value: i64| json::to_value(NativeOption::Integer(literal(value))).expect("wire");
    let list =
        |values: &[serde_json::Value]| cadmpeg_core::json!({"kind": "list", "value": values});
    assert_eq!(
        options["creo:affected_edge_ids"],
        list(&[integer(7), integer(9)])
    );
    assert_eq!(options["creo:replay"]["value"][0], integer(1));
    assert_eq!(options["creo:replay"]["value"][1]["kind"], "blank");
    assert_eq!(options["creo:direction"]["value"][0]["kind"], "real");
    assert_eq!(options["creo:direction"]["value"][1]["kind"], "text");
    assert_eq!(options["creo:revolution_extent"]["kind"], "text");
    assert_eq!(
        options["creo:generated_entities"],
        list(&[list(&[integer(5), integer(6), integer(7)])])
    );
    assert_eq!(
        options["creo:row_classes"]["value"]
            .as_array()
            .map(Vec::len),
        Some(2)
    );
}

#[test]
fn operations_keep_their_native_kind() {
    let classed = FeatureRecord {
        class: Some(SchemaClass::Round),
        row_classes: BTreeSet::from([SchemaClass::Round, SchemaClass::Cut]),
        ..record(1, unread())
    };
    let (ir, _) = project_model(
        vec![
            classed,
            record(2, unread()),
            record(3, Operation::StoredGeometry),
            record(
                4,
                Operation::Merge {
                    faces: crate::decode::operation::Faces::Unread,
                },
            ),
            record(
                5,
                Operation::TreeNode(crate::decode::operation::TreeNode::Annotations),
            ),
            FeatureRecord {
                family: Some("Divide Surface".to_owned()),
                ..record(6, unread())
            },
        ],
        Vec::new(),
    );
    let (_, selected_options) = native(&ir, 1);
    assert_eq!(
        selected_options.get(&options::key("schema_class").unwrap()),
        Some(&NativeOption::Integer(literal(i64::from(
            SchemaClass::Round.code()
        ))))
    );
    let NativeOption::List(row_classes) = selected_options
        .get(&options::key("row_classes").unwrap())
        .unwrap()
    else {
        panic!("expected both row classes");
    };
    assert_eq!(row_classes.len(), 2);
    assert_eq!(
        [1, 2, 3, 4, 5, 6].map(|key| native(&ir, key).0.to_owned()),
        [
            format!("creo:{}", SchemaClass::Round),
            "creo:feature".to_owned(),
            "creo:stored_geometry".to_owned(),
            "creo:merge".to_owned(),
            "creo:annotations".to_owned(),
            "creo:Divide Surface".to_owned(),
        ]
    );
}

#[test]
fn a_kind_with_no_typed_form_for_what_is_read_keeps_its_family() {
    let (ir, _) = project_model(
        vec![
            record(1, Operation::BoundaryBlend),
            record(2, Operation::Mirror),
            record(3, Operation::Sketch(None)),
        ],
        Vec::new(),
    );
    for (key, expected) in [
        (1, OperationFamily::Loft),
        (2, OperationFamily::Pattern),
        (3, OperationFamily::Sketch),
    ] {
        assert!(matches!(
            stated(&ir, key).definition.operation,
            FeatureOperation::Unresolved { family, .. } if family == expected
        ));
    }
}

#[test]
fn unread_extrusion_direction_names_its_feature_in_a_loss() {
    use crate::decode::operation::{Effect, Extrude, Profile, Travel};
    let extrude = Operation::Extrude(Extrude {
        measured_from_section: false,
        profile: Profile::Unread,
        travel: Travel::Unread,
        extent: None,
        effect: Effect::Unread,
        solid: None,
    });
    let (ir, losses) = project_model(vec![record(40, extrude)], Vec::new());
    let note = losses
        .iter()
        .find(|loss| loss.code == crate::loss::CreoLossCode::ExtrudeDirectionUnresolved.kind())
        .expect("direction loss");
    assert!(note.message.contains(ir.design.features[0].id.as_str()));
    let start = losses
        .iter()
        .find(|loss| loss.code == crate::loss::CreoLossCode::ExtrudeStartUnresolved.kind())
        .expect("start loss");
    assert!(start.message.contains(ir.design.features[0].id.as_str()));
}

fn literal<T>(value: T) -> cadmpeg_ir::design::dimension::Dimension<T> {
    cadmpeg_ir::design::dimension::Dimension::Literal(value)
}

#[test]
fn a_model_with_no_feature_list_states_no_design_records() {
    let (mut ir, definition) = part(&["1", "2"]);
    let scan = crate::test_support::empty_container_scan();
    crate::decode::with_service_context(|ctx| {
        project(
            ctx,
            &scan,
            &SourceUnitCarriers::default(),
            &mut ir,
            &definition,
            &mut Vec::new(),
        )
    })
    .expect("projection");
    assert_eq!(ir.design, CadIr::empty().design);
}

#[test]
fn the_root_definition_is_stated_once_and_owns_every_body() {
    let (mut ir, definition) = part(&["1"]);
    assert_eq!(definition.as_str(), "creo:model:product_definition#root");
    assert!(ir.model.product_definitions[0].is_root());
    assert_eq!(
        ir.model.product_definitions[0].kind,
        Some(ProductDefinitionKind::Part)
    );
    assert_eq!(
        ir.model.product_definitions[0].bodies,
        [ir.geometry.bodies[0].id.clone()]
    );
    let again = crate::decode::with_service_context(|ctx| {
        root_definition(ctx, &mut ir, ProductDefinitionKind::Part)
    })
    .expect("root definition");
    assert_eq!(again, definition);
    assert_eq!(ir.model.product_definitions.len(), 1);
}

/// Every committed fixture with a feature list decodes to one scope over the
/// root definition, a fixture with none to no design records, and the design
/// records pass the part 10 design checks.
#[test]
fn fixture_decodes_state_a_scope_that_passes_the_design_checks() {
    let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/fixtures");
    let mut paths = std::fs::read_dir(&fixtures)
        .expect("fixture directory")
        .map(|entry| entry.expect("fixture entry").path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "prt"))
        .collect::<Vec<_>>();
    paths.sort();
    assert!(!paths.is_empty());
    for path in paths {
        let bytes = std::fs::read(&path).expect("fixture bytes");
        let result = crate::CreoCodec
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
            .expect("fixture decode");
        let result = EditableDecodeResult::from(result);
        let ir = result.ir();
        if ir.design == CadIr::empty().design {
            continue;
        }
        assert_eq!(ir.design.scopes.len(), 1, "{}", path.display());
        assert_eq!(
            ir.design.scopes[0].definition.as_str(),
            "creo:model:product_definition#root"
        );
        for sketch in &ir.design.sketches {
            assert!(
                ir.design
                    .features
                    .iter()
                    .any(|feature| feature.id == sketch.owner),
                "{}: {} has no owner",
                path.display(),
                sketch.id
            );
        }
        let findings = cadmpeg_ir::validate::validate_neutral(ir)
            .expect("validation")
            .findings
            .into_iter()
            .filter(|finding| finding.check == Check::Design)
            .map(|finding| finding.message)
            .collect::<Vec<_>>();
        assert!(findings.is_empty(), "{}: {findings:?}", path.display());
        for face in &ir.geometry.faces {
            if crate::identity::numbered_identity(face.id.as_str(), names::FACE).is_some() {
                let entity = cadmpeg_ir::design::refs::EntityRef::Face(face.id.clone());
                assert!(
                    ir.design.names.entries().contains_key(&entity),
                    "{}: {} has no name entry",
                    path.display(),
                    face.id
                );
            }
        }
    }
}

#[test]
fn the_boolean_the_decoder_infers_and_the_order_it_infers_are_marked() {
    use crate::decode::operation::{Effect, Extrude, Profile, Revolve, Travel};
    let extrude = |effect| {
        Operation::Extrude(Extrude {
            measured_from_section: false,
            profile: Profile::Unread,
            travel: Travel::Unread,
            extent: None,
            effect,
            solid: None,
        })
    };
    let revolve = Operation::Revolve(Revolve {
        profile: Profile::Unread,
        axis: None,
        angle: None,
        effect: Effect::Join,
        solid: None,
    });
    let records = vec![
        record(1, extrude(Effect::NewBody)),
        record(2, revolve),
        record(3, extrude(Effect::Cut)),
        record(4, extrude(Effect::Unread)),
    ];
    let carriers = feature_carriers(records.clone());
    let (ir, _) = project_model(records, Vec::new());
    let mut scan = crate::test_support::empty_container_scan();
    scan.features.operations = (1..=4)
        .map(|feature_id| crate::feature::operations::FeatureOperation {
            feature_id,
            kind: crate::feature::operations::OperationKind::Native,
            name: crate::feature::operations::OperationName::Derived,
            recipe: crate::feature::operations::RecipeResolution::None,
            display_state_conflict: false,
            depdb: None,
            offset: 0,
        })
        .collect();
    let marks = |scan: &ContainerScan| {
        let mut annotations = AnnotationBuilder::new();
        mark_inferred(scan, &carriers, &ir, &mut annotations).expect("marks");
        let annotations = annotations.build();
        let unresolved = cadmpeg_ir::validate::validate_neutral_with_annotations(&ir, &annotations)
            .expect("validation")
            .findings
            .into_iter()
            .filter(|finding| finding.check == Check::Annotations)
            .map(|finding| finding.message)
            .collect::<Vec<_>>();
        assert!(unresolved.is_empty(), "{unresolved:?}");
        annotations
            .exactness()
            .iter()
            .flat_map(|(key, note)| {
                note.fields()
                    .iter()
                    .map(|(field, mark)| (key.to_string(), field.as_str().to_owned(), *mark))
            })
            .collect::<Vec<_>>()
    };
    let boolean = |key: u32| {
        (
            feature_id(key).to_string(),
            "definition.operation.value.output.boolean".to_owned(),
            Exactness::Inferred,
        )
    };
    assert_eq!(marks(&scan), [boolean(1), boolean(2)]);
    scan.features.operations.pop();
    assert_eq!(
        marks(&scan),
        [
            boolean(1),
            boolean(2),
            (
                "creo:model:timeline#root".to_owned(),
                "value.members".to_owned(),
                Exactness::Inferred,
            ),
        ]
    );
}

#[test]
fn flange_angle_assumption_counts_only_flanges_with_a_read_angle() {
    use crate::decode::operation::Operation;
    let angle = cadmpeg_ir::scalar::Angle::new(1.0).expect("angle");
    let codes = |operations: &[Operation]| {
        super::flange_loss_notes(operations)
            .into_iter()
            .map(|note| (note.code.to_string(), note.message))
            .collect::<Vec<_>>()
    };

    let unread = codes(&[Operation::Flange { angle: None }]);
    assert_eq!(unread.len(), 1);
    assert_eq!(unread[0].0, "creo/feature.flange-operands-unresolved");
    assert!(unread[0].1.starts_with("1 flange"));

    let mixed = codes(&[
        Operation::Flange { angle: None },
        Operation::Flange { angle: Some(angle) },
    ]);
    assert_eq!(mixed.len(), 2);
    assert!(mixed[0].1.starts_with("2 flange"));
    assert_eq!(mixed[1].0, "creo/feature.flange-angle-assumed");
    assert!(mixed[1].1.starts_with("1 flange"));

    assert!(codes(&[]).is_empty());
}

#[test]
fn a_chamfer_distance_read_from_its_only_dimension_row_is_charged_by_feature() {
    use crate::decode::operation::{Chamfer, Operand};
    let chamfer = |from_dimension| {
        Operation::Chamfer(Chamfer {
            edges: Operand::Unread,
            distance: None,
            distance_from_dimension: from_dimension,
        })
    };
    let kind = crate::loss::CreoLossCode::FeatureChamferDistanceAssumed.kind();
    let (_, none) = project_model(vec![record(50, chamfer(false))], Vec::new());
    assert!(none.iter().all(|loss| loss.code != kind));
    let (ir, losses) = project_model(vec![record(50, chamfer(true))], Vec::new());
    let charged: Vec<_> = losses.iter().filter(|loss| loss.code == kind).collect();
    assert_eq!(charged.len(), 1);
    assert!(charged[0]
        .message
        .contains(ir.design.features[0].id.as_str()));
}

#[test]
fn a_hole_direction_read_from_the_axis_sign_is_charged_by_feature() {
    use crate::decode::operation::{Hole, HoleForm};
    let hole = |direction_from_axis| {
        Operation::Hole(Hole {
            entry: None,
            placements: Vec::new(),
            direction_from_axis,
            form: HoleForm::Simple,
            diameter: None,
            depth: None,
            flat_bottom: true,
        })
    };
    let kind = crate::loss::CreoLossCode::FeatureHoleDirectionAssumed.kind();
    let (_, none) = project_model(vec![record(50, hole(false))], Vec::new());
    assert!(none.iter().all(|loss| loss.code != kind));
    let (ir, losses) = project_model(vec![record(50, hole(true))], Vec::new());
    let charged: Vec<_> = losses.iter().filter(|loss| loss.code == kind).collect();
    assert_eq!(charged.len(), 1);
    assert!(charged[0]
        .message
        .contains(ir.design.features[0].id.as_str()));
}

#[test]
fn a_shell_states_its_inferred_side_and_its_unread_selection_apart() {
    use crate::decode::operation::Operand;
    use cadmpeg_ir::design::options::WallSide;
    use cadmpeg_ir::scalar::PositiveLength;
    let direction = crate::loss::CreoLossCode::FeatureShellDirectionInferred.kind();
    let definition = crate::loss::CreoLossCode::FeatureShellDefinitionIncomplete.kind();
    let shell = |removed, thickness, side| Operation::Shell {
        removed,
        removed_from_reference: false,
        thickness,
        side,
    };

    let (ir, losses) = project_model(
        vec![record(51, shell(Operand::Unread, None, None))],
        Vec::new(),
    );
    assert!(losses.iter().all(|loss| loss.code != direction));
    let unread: Vec<_> = losses
        .iter()
        .filter(|loss| loss.code == definition)
        .collect();
    assert_eq!(unread.len(), 1);
    assert!(unread[0]
        .message
        .contains(ir.design.features[0].id.as_str()));

    let thickness = PositiveLength::new(2.0).expect("positive thickness");
    let (ir, losses) = project_model(
        vec![record(
            52,
            shell(
                Operand::Native("removed faces".to_owned()),
                Some(thickness),
                Some(WallSide::Inside),
            ),
        )],
        Vec::new(),
    );
    for kind in [&direction, &definition] {
        let found: Vec<_> = losses.iter().filter(|loss| loss.code == *kind).collect();
        assert_eq!(found.len(), 1);
        assert!(found[0].message.contains(ir.design.features[0].id.as_str()));
    }
}

#[test]
fn a_shell_states_a_removed_face_read_from_its_entity_table_reference() {
    use crate::decode::operation::Faces;
    let assumed = crate::loss::CreoLossCode::FeatureShellRemovedFaceAssumed.kind();
    let definition = crate::loss::CreoLossCode::FeatureShellDefinitionIncomplete.kind();
    for removed_from_reference in [false, true] {
        let shell = Operation::Shell {
            removed: Faces::generated(vec![(feature_id(50), 9)], "removed faces".to_owned()),
            removed_from_reference,
            thickness: cadmpeg_ir::scalar::PositiveLength::new(2.0),
            side: Some(cadmpeg_ir::design::options::WallSide::Inside),
        };
        let (ir, losses) = project_model(vec![record(50, unread()), record(53, shell)], Vec::new());
        let found: Vec<_> = losses.iter().filter(|loss| loss.code == assumed).collect();
        assert_eq!(found.len(), usize::from(removed_from_reference));
        for loss in found {
            assert!(loss.message.contains(ir.design.features[1].id.as_str()));
        }
        assert!(losses.iter().all(|loss| loss.code != definition));
    }
}

#[test]
fn finished_body_proves_only_unique_surface_producers_active() {
    let mut scan = crate::test_support::empty_container_scan();
    scan.surfaces.rows = crate::surface::rows(&[7, 0x22, 4, 1, 0, 0, 0xe3, 9, 0x22, 6, 1, 0, 0]);
    scan.surfaces.nonvisible_rows = crate::surface::rows(&[8, 0x22, 5, 1, 0, 0]);
    let records = [
        record(4, unread()),
        record(5, unread()),
        record(6, unread()),
    ];
    let timeline = records.iter().collect::<Vec<_>>();
    let names = names::Names::new(&scan, records.iter().map(|r| &r.id));
    let (mut ir, definition) = part(&["1"]);
    ir.geometry.regions.push(cadmpeg_ir::topology::Region::new(
        "creo:visibgeom:region#1".try_into().expect("region"),
        ir.geometry.bodies.first().expect("body").id.clone(),
        vec!["creo:visibgeom:shell#1".try_into().expect("shell")],
    ));
    ir.geometry.shells.push(cadmpeg_ir::topology::Shell::new(
        "creo:visibgeom:shell#1".try_into().expect("shell"),
        "creo:visibgeom:region#1".try_into().expect("region"),
    ));
    ir.geometry.faces = [7, 8]
        .into_iter()
        .map(|id| {
            json::from_value(cadmpeg_core::json!({
                "id": format!("creo:visibgeom:face#{id}"),
                "shell": "creo:visibgeom:shell#1",
                "surface": format!("creo:visibgeom:surface#{id}"),
                "sense": "forward",
                "loops": {"kind": "unspecified", "loops": []}
            }))
            .expect("face")
        })
        .collect();
    let bodies = ir
        .geometry
        .bodies
        .iter()
        .map(|b| b.id.clone())
        .collect::<Vec<_>>();
    assert_eq!(
        active_features(&ir, &bodies, &timeline, &names),
        BTreeSet::from([feature_id(4)])
    );
    assert!(active_features(&ir, &[], &timeline, &names).is_empty());
    let shell = ir.geometry.shells.pop().expect("shell");
    assert!(active_features(&ir, &bodies, &timeline, &names).is_empty());
    ir.geometry.shells.push(shell);
    let region = ir.geometry.regions.pop().expect("region");
    assert!(active_features(&ir, &bodies, &timeline, &names).is_empty());
    ir.geometry.regions.push(region);
    let body = ir.geometry.bodies.pop().expect("body");
    assert!(active_features(&ir, &bodies, &timeline, &names).is_empty());
    ir.geometry.bodies.push(body);
    let carriers = feature_carriers(records.to_vec());
    crate::decode::with_service_context(|ctx| {
        project(ctx, &scan, &carriers, &mut ir, &definition, &mut Vec::new())
    })
    .expect("projection");
    assert_eq!(
        ir.design
            .features
            .iter()
            .map(|f| f.suppressed.clone())
            .collect::<Vec<_>>(),
        [
            Some(cadmpeg_ir::design::dimension::Dimension::Literal(false)),
            None,
            None
        ]
    );
    let repeated = [&records[0], &records[0]];
    assert!(active_features(&ir, &bodies, &repeated, &names).is_empty());
    ir.geometry.faces.clear();
    assert!(active_features(&ir, &bodies, &timeline, &names).is_empty());
}
