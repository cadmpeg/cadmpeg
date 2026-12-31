// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeMap;

use cadmpeg_core::decode::ContentScope;

use crate::validate::validate_neutral;
use cadmpeg_ir::appearance::{Appearance, AppearanceBinding, AppearanceTarget};
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
use cadmpeg_ir::design::configuration::AppearancePrecedence;
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::examples::unit_cube;
use cadmpeg_ir::ids::{AppearanceId, AttributeId};
use cadmpeg_ir::report::check::Check;
use cadmpeg_ir::CadIr;

const ATTRIBUTE: &str = "test:model:attribute#1";
const BINDING: &str = "test:model:appearance-binding#1";

fn attribute(target: AttributeTarget, values: Vec<Option<AttributeValue>>) -> SourceAttribute {
    SourceAttribute {
        values,
        ..SourceAttribute::new(
            AttributeId::mint(ATTRIBUTE).unwrap(),
            target.into(),
            "Property".into(),
        )
    }
}

fn appearance() -> Appearance {
    Appearance {
        id: AppearanceId::mint("test:model:appearance#1").unwrap(),
        name: None,
        asset_guid: None,
        library_id: None,
        visual_guid: None,
        physical_token: None,
        schema: None,
        category: None,
        base_color: None,
        properties: BTreeMap::new(),
        textures: Vec::new(),
    }
}

fn binding(target: AppearanceTarget) -> AppearanceBinding {
    AppearanceBinding {
        id: BINDING.try_into().unwrap(),
        target: target.into(),
        appearance: appearance().id,
        precedence: None,
        source_entity_id: None,
        visible: None,
        channels: BTreeMap::new(),
        native_ref: None,
    }
}

fn design_findings(ir: &CadIr, entity: &str) -> Vec<String> {
    validate_neutral(ir)
        .unwrap()
        .findings
        .into_iter()
        .filter(|finding| {
            finding.check == Check::Design && finding.entity.as_deref() == Some(entity)
        })
        .map(|finding| finding.message)
        .collect()
}

fn with_attribute(target: AttributeTarget, values: Vec<Option<AttributeValue>>) -> Vec<String> {
    let mut ir = unit_cube().unwrap();
    ir.model.attributes.push(attribute(target, values));
    design_findings(&ir, ATTRIBUTE)
}

#[test]
fn a_record_target_names_an_arena_and_an_id_of_it() {
    let ir = unit_cube().unwrap();
    let body = ir.geometry.bodies[0].id.to_string();
    let record = |arena: &str, id: &str| AttributeTarget::Record {
        arena: cadmpeg_core::text::NonBlankString::new(arena).unwrap(),
        id: id.try_into().unwrap(),
    };
    assert_eq!(
        with_attribute(record("bodies", &body), Vec::new()),
        Vec::<String>::new()
    );
    assert_eq!(
        with_attribute(record("attributes", ATTRIBUTE), Vec::new()),
        Vec::<String>::new()
    );
    assert_eq!(
        with_attribute(record("faces", &body), Vec::new()),
        [format!(
            "record target `{body}` is no record of arena `faces`"
        )]
    );
    for arena in ["setups", "geometry", "Bodies"] {
        assert_eq!(
            with_attribute(record(arena, &body), Vec::new()),
            [format!("record target names `{arena}`, which is no arena of the model, the design, or the topology")]
        );
    }

    let mut ir = unit_cube().unwrap();
    ir.model.appearances.push(appearance());
    ir.model
        .appearance_bindings
        .push(binding(AppearanceTarget::Record {
            arena: cadmpeg_core::text::NonBlankString::new("point_clouds").unwrap(),
            id: "test:model:cloud#1".try_into().unwrap(),
        }));
    assert_eq!(
        design_findings(&ir, BINDING),
        ["record target `test:model:cloud#1` is no record of arena `point_clouds`"]
    );
    ir.model.appearance_bindings[0] = binding(AppearanceTarget::Occurrence(
        "test:model:occurrence#1".try_into().unwrap(),
    ));
    ir.model.appearance_bindings[0].precedence = Some(AppearancePrecedence::Outer);
    assert!(design_findings(&ir, BINDING).is_empty());
    let missing: Vec<_> = validate_neutral(&ir)
        .unwrap()
        .findings
        .into_iter()
        .filter(|finding| {
            finding.check == Check::ReferentialIntegrity
                && finding.entity.as_deref() == Some(BINDING)
        })
        .map(|finding| (finding.rule.as_str().to_owned(), finding.message))
        .collect();
    assert_eq!(
        missing,
        [(
            "referential_integrity.unresolved-typed-reference".into(),
            "references missing occurrence `test:model:occurrence#1`".into()
        )]
    );
}

#[test]
fn an_unresolved_binding_states_what_the_decoder_read_and_no_instance() {
    let findings = |edit: &dyn Fn(&mut AppearanceBinding)| {
        let mut ir = unit_cube().unwrap();
        ir.model.appearances.push(appearance());
        let mut assigned = binding(AppearanceTarget::Unresolved);
        assigned.source_entity_id = Some("#7".into());
        edit(&mut assigned);
        ir.model.appearance_bindings.push(assigned);
        design_findings(&ir, BINDING)
    };
    assert!(findings(&|_| {}).is_empty());
    assert_eq!(
        findings(&|binding| binding.source_entity_id = None),
        ["an unresolved target states neither source_entity_id nor native_ref"]
    );
    assert_eq!(
        findings(&|binding| binding.source_entity_id = Some(" ".into())),
        ["source_entity_id is blank"]
    );
    assert_eq!(
        findings(&|binding| {
            binding.target.state = Some(cadmpeg_ir::design::refs::StateRef::new(
                cadmpeg_ir::design::refs::Evaluated::Tool(
                    cadmpeg_ir::design::ids::FeatureId::mint("test:design:feature#1").unwrap(),
                ),
            ));
        }),
        ["an unresolved target states a path or a state"]
    );
}

#[test]
fn an_attribute_on_a_design_record_or_reading_a_parameter_needs_the_design_class() {
    let mass = ParameterId::mint("test:design:parameter#mass").unwrap();
    let scoped = |target, values| {
        let mut ir = CadIr::empty();
        ir.set_scope(ContentScope::geometry());
        ir.model.attributes.push(attribute(target, values));
        ir.scope_violations()
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
    };
    let violation = vec![
        "the document's scope excludes design but model arena `attributes` holds a reference into it"
            .to_owned(),
    ];
    for target in [
        AttributeTarget::Feature(
            cadmpeg_ir::design::ids::FeatureId::mint("test:design:feature#1").unwrap(),
        ),
        AttributeTarget::Sketch(
            cadmpeg_ir::design::ids::SketchId::mint("test:design:sketch#1").unwrap(),
        ),
        AttributeTarget::Parameter(mass.clone()),
    ] {
        assert_eq!(scoped(target, Vec::new()), violation);
    }
    assert_eq!(
        scoped(
            AttributeTarget::Document,
            vec![Some(AttributeValue::Parameter(mass))]
        ),
        violation
    );
    assert!(scoped(AttributeTarget::Document, vec![None]).is_empty());
}

fn assembly() -> CadIr {
    use cadmpeg_ir::products::{ProductDefinition, Storage};
    let mut ir = unit_cube().unwrap();
    ir.model.appearances.push(appearance());
    let mut assembly = ProductDefinition::new(
        "test:model:product#assembly".try_into().unwrap(),
        Storage::Embedded,
    );
    assembly
        .occurrences
        .push("test:model:occurrence#part".try_into().unwrap());
    let part = ProductDefinition::new(
        "test:model:product#part".try_into().unwrap(),
        Storage::Embedded,
    );
    ir.model.product_definitions.extend([assembly, part]);
    ir
}

fn precedence_findings(
    target: AppearanceTarget,
    path: bool,
    precedence: Option<AppearancePrecedence>,
) -> Vec<String> {
    let mut ir = assembly();
    let mut stated = binding(target);
    if path {
        stated.target.path = Some(cadmpeg_ir::design::selection::OccurrencePath(vec![
            cadmpeg_ir::design::selection::PathStep::new(
                cadmpeg_ir::design::selection::StepRef::Occurrence(
                    "test:model:occurrence#part".try_into().unwrap(),
                ),
            ),
        ]));
    }
    stated.precedence = precedence;
    ir.model.appearance_bindings.push(stated);
    validate_neutral(&ir)
        .unwrap()
        .findings
        .into_iter()
        .filter(|finding| {
            finding.check == Check::Design
                && finding.entity.as_deref() == Some(BINDING)
                && matches!(
                    finding.rule.as_str(),
                    "appearance_attributes.states-no-precedence-target-placed-definition"
                        | "appearance_attributes.definition-target-states-path"
                )
        })
        .map(|finding| finding.message)
        .collect()
}

#[test]
fn a_binding_states_precedence_where_a_placed_definition_can_state_a_nearer_target() {
    let body = || AppearanceTarget::Body(unit_cube().unwrap().geometry.bodies[0].id.clone());
    let assembly =
        || AppearanceTarget::Definition("test:model:product#assembly".try_into().unwrap());
    let part = || AppearanceTarget::Definition("test:model:product#part".try_into().unwrap());
    let none: Vec<String> = Vec::new();
    let unstated =
        ["states no precedence on a target a placed definition can state a nearer target under"];
    let stated =
        ["states a precedence on a target no placed definition states a nearer target under"];

    assert_eq!(precedence_findings(body(), false, None), none);
    assert_eq!(
        precedence_findings(body(), false, Some(AppearancePrecedence::Outer)),
        stated
    );
    assert_eq!(precedence_findings(body(), true, None), unstated);
    assert_eq!(
        precedence_findings(body(), true, Some(AppearancePrecedence::Nearest)),
        none
    );
    assert_eq!(precedence_findings(assembly(), false, None), unstated);
    assert_eq!(
        precedence_findings(assembly(), false, Some(AppearancePrecedence::Outer)),
        none
    );
    assert_eq!(precedence_findings(part(), false, None), none);
    assert_eq!(
        precedence_findings(part(), true, None),
        ["a definition target states a path"]
    );
}

#[test]
fn a_record_target_names_no_arena_another_arm_names() {
    let mut ir = assembly();
    let body = ir.geometry.bodies[0].id.to_string();
    ir.model
        .appearance_bindings
        .push(binding(AppearanceTarget::Record {
            arena: cadmpeg_core::nonblank_const!("bodies"),
            id: body.try_into().unwrap(),
        }));
    assert_eq!(
        design_findings(&ir, BINDING),
        ["record target names `bodies`, whose records another target arm names"]
    );
}

#[test]
fn two_bindings_of_one_target_with_different_appearances_are_a_warning() {
    let mut ir = assembly();
    let mut other = appearance();
    other.id = AppearanceId::mint("test:model:appearance#2").unwrap();
    ir.model.appearances.push(other.clone());
    let target = AppearanceTarget::Face(ir.geometry.faces[0].id.clone());
    let first = binding(target.clone());
    let mut second = binding(target);
    second.id = "test:model:appearance-binding#2".try_into().unwrap();
    second.appearance = other.id;
    ir.model.appearance_bindings.extend([first, second]);
    let findings = validate_neutral(&ir).unwrap().findings;
    let warned: Vec<_> = findings
        .iter()
        .filter(|finding| {
            finding.severity == cadmpeg_ir::report::Severity::Warning
                && finding.rule.as_str()
                    == "appearance_attributes.another-binding-names-same-target-path"
        })
        .map(|finding| finding.entity.as_deref())
        .collect();
    assert_eq!(warned, [Some("test:model:appearance-binding#2")]);
}

#[test]
fn two_unresolved_bindings_with_different_appearances_name_no_one_target() {
    let mut ir = assembly();
    let mut other = appearance();
    other.id = AppearanceId::mint("test:model:appearance#2").unwrap();
    ir.model.appearances.push(other.clone());
    let mut first = binding(AppearanceTarget::Unresolved);
    first.source_entity_id = Some("#10".into());
    let mut second = binding(AppearanceTarget::Unresolved);
    second.id = "test:model:appearance-binding#2".try_into().unwrap();
    second.source_entity_id = Some("#20".into());
    second.appearance = other.id;
    ir.model.appearance_bindings.extend([first, second]);
    let findings = validate_neutral(&ir).unwrap().findings;
    assert!(
        findings.iter().all(|finding| finding.rule.as_str()
            != "appearance_attributes.another-binding-names-same-target-path"),
        "{findings:?}"
    );
}
