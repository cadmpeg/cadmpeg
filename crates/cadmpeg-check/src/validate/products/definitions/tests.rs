// SPDX-License-Identifier: Apache-2.0
//! Part 10, Products (§8.1): each rule broken once by an invented document,
//! and the document that obeys it.

use crate::validate::products::tests::found;
use cadmpeg_core::decode::ContentScope;
use cadmpeg_core::text::NonBlankString;

use crate::validate::design::fixture;
use cadmpeg_ir::design::configuration::OccurrenceOverride;
use cadmpeg_ir::design::nested_override::{NestedOverride, RepresentationRef};
use cadmpeg_ir::design::refs::ConfigurationRef;
use cadmpeg_ir::design::selection::{OccurrencePath, PathStep, StepRef};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{BodyId, OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::products::{
    GeneratedFrom, InstanceBodies, ListedContent, MemberAction, MemberRule, Occurrence,
    ProductDefinition, Representation, RepresentationContent, RepresentationMember, Storage,
};
use cadmpeg_ir::report::Severity;
use cadmpeg_ir::test_support::design::id;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::ExternalDocument;

fn occurrence(key: &str) -> OccurrenceId {
    id("occurrence", key)
}

fn definition(key: &str) -> ProductDefinitionId {
    id("definition", key)
}

fn path(keys: &[&str]) -> OccurrencePath {
    OccurrencePath(
        keys.iter()
            .map(|key| PathStep::new(StepRef::Occurrence(occurrence(key))))
            .collect(),
    )
}

fn assembly() -> CadIr {
    let mut ir = cadmpeg_ir::test_support::design::document();
    let mut assembly = ProductDefinition::new(definition("assembly"), Storage::Embedded);
    assembly.occurrences.push(occurrence("a"));
    let mut sub = ProductDefinition::new(definition("sub"), Storage::Embedded);
    sub.occurrences.push(occurrence("b"));
    ir.model.product_definitions.extend([assembly, sub]);
    ir.model
        .product_definitions
        .sort_by(|left, right| left.id.cmp(&right.id));
    ir.model.occurrences.extend([
        Occurrence::new(occurrence("a"), definition("sub"), None),
        Occurrence::new(occurrence("b"), definition("part"), None),
    ]);
    ir
}

fn definition_mut<'a>(ir: &'a mut CadIr, key: &str) -> &'a mut ProductDefinition {
    let id = definition(key);
    ir.model
        .product_definitions
        .iter_mut()
        .find(|definition| definition.id == id)
        .unwrap()
}

fn occurrence_mut<'a>(ir: &'a mut CadIr, key: &str) -> &'a mut Occurrence {
    let id = occurrence(key);
    ir.model
        .occurrences
        .iter_mut()
        .find(|occurrence| occurrence.id == id)
        .unwrap()
}

fn error_on(key: &str, kind: &str) -> Vec<(Severity, Option<String>)> {
    vec![(Severity::Error, Some(format!("test:design:{kind}#{key}")))]
}

fn name(text: &str) -> NonBlankString {
    NonBlankString::new(text).unwrap()
}

fn named(text: &str) -> RepresentationRef {
    RepresentationRef::Named(name(text))
}

fn listed(bodies: Vec<BodyId>) -> RepresentationContent {
    RepresentationContent::Listed(ListedContent {
        bodies,
        ..ListedContent::new()
    })
}

fn representations<'a>(ir: &'a mut CadIr, key: &str) -> &'a mut Vec<Representation> {
    definition_mut(ir, key)
        .representations
        .get_or_insert_default()
}

fn listed_mut<'a>(ir: &'a mut CadIr, key: &str) -> &'a mut ListedContent {
    match &mut representations(ir, key)[0].content {
        Some(RepresentationContent::Listed(listed)) => listed,
        content => panic!("{content:?}"),
    }
}

fn representation(text: &str, content: Option<RepresentationContent>) -> Representation {
    Representation {
        content,
        ..Representation::new(name(text))
    }
}

fn with_simplified() -> CadIr {
    let mut ir = assembly();
    let body = cadmpeg_ir::test_support::design::body(&ir);
    representations(&mut ir, "part").push(representation("simplified", Some(listed(vec![body]))));
    ir
}

#[test]
fn an_external_definition_holds_no_bodies_occurrences_or_scope() {
    const RULE: &str = "products.external-definition-holds-bodies-occurrences-scope";
    let mut ir = assembly();
    ir.model.product_definitions.push(ProductDefinition::new(
        definition("unread"),
        Storage::External(ExternalDocument::path("unread.part")),
    ));
    assert!(found(&ir, RULE).is_empty());
    definition_mut(&mut ir, "unread")
        .occurrences
        .push(occurrence("b"));
    assert_eq!(found(&ir, RULE), error_on("unread", "definition"));

    let mut scoped = assembly();
    definition_mut(&mut scoped, "part").storage =
        Storage::External(ExternalDocument::path("part.part"));
    definition_mut(&mut scoped, "part").bodies.clear();
    assert_eq!(found(&scoped, RULE), error_on("part", "definition"));
}

#[test]
fn an_occurrence_names_a_representation_of_its_prototype() {
    const RULE: &str = "products.representation-no-representation";
    let mut ir = with_simplified();
    for shown in [named("simplified"), RepresentationRef::Full] {
        occurrence_mut(&mut ir, "b").representation = Some(shown);
        assert!(found(&ir, RULE).is_empty());
    }
    occurrence_mut(&mut ir, "b").representation = Some(named("light"));
    assert_eq!(found(&ir, RULE), error_on("b", "occurrence"));
    let mut marked = ir.clone();
    definition_mut(&mut marked, "part").unstated = Some(cadmpeg_ir::topology::Unstated::Members);
    assert!(found(&marked, RULE).is_empty());
    definition_mut(&mut ir, "part").representations = None;
    assert!(found(&ir, RULE).is_empty());
}

#[test]
fn a_nested_override_names_a_representation_of_the_prototype_its_path_reaches() {
    const RULE: &str = "products.representation-no-representation";
    let nested = |text: &str| NestedOverride {
        representation: Some(named(text)),
        ..NestedOverride::new(path(&["b"]))
    };
    let mut ir = with_simplified();
    occurrence_mut(&mut ir, "a")
        .overrides
        .push(nested("simplified"));
    assert!(found(&ir, RULE).is_empty());
    occurrence_mut(&mut ir, "a").overrides[0] = nested("full");
    assert_eq!(found(&ir, RULE), error_on("a", "occurrence"));
}

#[test]
fn a_default_representation_is_one_of_the_definitions() {
    const RULE: &str = "products.representation-no-representation";
    let with = |shown: RepresentationRef| {
        let mut ir = with_simplified();
        definition_mut(&mut ir, "part").default_representation = Some(shown);
        ir
    };
    for shown in [named("simplified"), RepresentationRef::Full] {
        assert!(found(&with(shown), RULE).is_empty());
    }
    let mut ir = with(named("light"));
    assert_eq!(found(&ir, RULE), error_on("part", "definition"));
    definition_mut(&mut ir, "part").unstated = Some(cadmpeg_ir::topology::Unstated::Members);
    assert!(found(&ir, RULE).is_empty());
}

#[test]
fn no_two_representations_of_a_definition_have_one_name() {
    const RULE: &str = "products.representations-definition-name";
    let mut ir = with_simplified();
    representations(&mut ir, "part").push(representation("light", None));
    assert!(found(&ir, RULE).is_empty());
    representations(&mut ir, "part").push(representation("simplified", None));
    assert_eq!(found(&ir, RULE), error_on("part", "definition"));
}

#[test]
fn a_representation_lists_bodies_and_occurrences_of_the_definition() {
    const BODY: &str = "products.representation-names-no-body-definition";
    const OCCURRENCE: &str = "products.representation-names-no-occurrence-definition";
    let mut ir = with_simplified();
    assert!(found(&ir, BODY).is_empty());
    let body = cadmpeg_ir::test_support::design::body(&ir);
    representations(&mut ir, "sub").push(representation("simplified", Some(listed(vec![body]))));
    assert_eq!(found(&ir, BODY), error_on("sub", "definition"));
    listed_mut(&mut ir, "sub").bodies.clear();
    listed_mut(&mut ir, "sub").occurrences.push(occurrence("b"));
    assert!(found(&ir, OCCURRENCE).is_empty());
    listed_mut(&mut ir, "sub").occurrences.push(occurrence("a"));
    assert_eq!(found(&ir, OCCURRENCE), error_on("sub", "definition"));
}

#[test]
fn a_representation_lists_a_body_that_a_stored_state_gives_the_definition() {
    use cadmpeg_ir::design::evaluation::{
        Evaluation, EvaluationStatus, StateBase, StateContent, StateDelta,
    };
    use cadmpeg_ir::design::refs::Evaluated;

    let other: BodyId = id("body", "other");
    let mut ir = with_simplified();
    listed_mut(&mut ir, "part").bodies.push(other.clone());
    assert!(
        !found(&ir, "products.representation-names-no-body-definition").is_empty()
            || !found(&ir, "referential_integrity.unresolved-typed-reference").is_empty()
    );
    let mut record = ir.geometry.bodies[0].clone();
    record.id = other.clone();
    let mut delta = StateDelta::default();
    delta.records.bodies.push(record);
    delta.owners.insert(other, Some(definition("part")));
    ir.design.evaluations.push(Evaluation {
        configuration: Some(id("configuration", "large")),
        content: Some(StateContent {
            base: StateBase::Empty,
            delta,
        }),
        ..Evaluation::new(
            id("evaluation", "large"),
            definition("part"),
            Evaluated::Tool(cadmpeg_ir::test_support::design::feature("extrude")),
            EvaluationStatus::Current,
        )
    });
    let assert_held = |ir: &CadIr| {
        assert!(found(ir, "products.representation-names-no-body-definition").is_empty());
        assert!(found(ir, "referential_integrity.unresolved-typed-reference").is_empty());
    };
    assert_held(&ir);

    // With no owner entry the body is the scope's definition's (§5.4).
    let other: BodyId = id("body", "other");
    let last = ir.design.evaluations.len() - 1;
    ir.design.evaluations[last]
        .content
        .as_mut()
        .unwrap()
        .delta
        .owners
        .clear();
    assert_held(&ir);

    let base = ir.design.evaluations[last].id.clone();
    let mut derived = ir.design.evaluations[last].clone();
    derived.id = id("evaluation", "derived");
    let mut entry = StateDelta::default();
    entry.owners.insert(other.clone(), Some(definition("sub")));
    derived.content = Some(StateContent {
        base: StateBase::Evaluation(base),
        delta: entry,
    });
    ir.design.evaluations.push(derived);
    listed_mut(&mut ir, "part")
        .bodies
        .retain(|body| *body != other);
    representations(&mut ir, "sub").push(representation("simplified", Some(listed(vec![other]))));
    assert_held(&ir);
    ir.design.evaluations.pop();
    assert_eq!(
        found(&ir, "products.representation-names-no-body-definition"),
        error_on("sub", "definition")
    );
}

#[test]
fn an_absent_listed_record_is_reported_once_under_its_products_rule() {
    let gone: BodyId = id("body", "gone");
    let mut ir = with_simplified();
    let listed = listed_mut(&mut ir, "part");
    listed.bodies.push(gone.clone());
    listed.occurrences.push(occurrence("gone"));
    let findings = crate::validate::validate_neutral(&ir).unwrap().findings;
    for (missing, rule) in [
        (
            gone.as_str(),
            "products.representation-names-no-body-definition",
        ),
        (
            occurrence("gone").as_str(),
            "products.representation-names-no-occurrence-definition",
        ),
    ] {
        let rules: Vec<_> = findings
            .iter()
            .filter(|finding| finding.missing.as_deref() == Some(missing))
            .map(|finding| finding.rule.as_str())
            .collect();
        assert_eq!(rules, [rule]);
    }
}

#[test]
fn an_override_is_checked_against_the_prototype_in_force() {
    const RULE: &str = "products.representation-no-representation";
    const ROW: &str = "design.configuration-reference-names-no-configuration-prototype";
    let entry = |prototype: Option<&str>, shown: &str| OccurrenceOverride {
        prototype: prototype.map(definition),
        representation: Some(named(shown)),
        ..OccurrenceOverride::default()
    };
    let mut ir = with_simplified();
    representations(&mut ir, "sub").push(representation("light", None));
    let mut derived = cadmpeg_ir::test_support::design::configuration("derived", Some("base"));
    derived
        .overrides
        .occurrences
        .insert(occurrence("b"), entry(None, "light"));
    ir.design.configurations.push(derived);
    assert_eq!(found(&ir, RULE), error_on("derived", "configuration"));
    ir.design.configurations[0]
        .overrides
        .occurrences
        .insert(occurrence("b"), entry(Some("sub"), "light"));
    assert!(found(&ir, RULE).is_empty());
    let last = ir.design.configurations.len() - 1;
    let overrides = &mut ir.design.configurations[last].overrides.occurrences;
    overrides.insert(occurrence("b"), entry(None, "simplified"));
    assert_eq!(found(&ir, RULE), error_on("derived", "configuration"));
    ir.design.configurations.remove(last);

    let mut arrangement = fixture::arrangement(
        "shown",
        cadmpeg_ir::design::configuration::ArrangementKind::Display,
    );
    let mut shown = entry(None, "light");
    shown.configuration = Some(ConfigurationRef::Local(id("configuration", "small")));
    arrangement
        .overrides
        .occurrences
        .insert(occurrence("b"), shown);
    ir.design.arrangements.push(arrangement);
    assert!(found(&ir, RULE).is_empty());
    assert!(found(&ir, ROW).is_empty());
}

fn with_members(unlisted: Option<MemberAction>, action: MemberAction) -> CadIr {
    let mut ir = assembly();
    representations(&mut ir, "sub").push(representation("simplified", None));
    representations(&mut ir, "assembly").push(representation(
        "rule",
        Some(RepresentationContent::Members(MemberRule {
            unlisted,
            members: vec![RepresentationMember {
                path: path(&["a"]),
                action,
            }],
            ..MemberRule::new()
        })),
    ));
    ir
}

fn rule_mut(ir: &mut CadIr) -> &mut MemberRule {
    match &mut representations(ir, "assembly")[0].content {
        Some(RepresentationContent::Members(rule)) => rule,
        content => panic!("{content:?}"),
    }
}

#[test]
fn an_unlisted_action_is_no_substitution() {
    const RULE: &str = "products.representation-applies-substitution-instances-no-member";
    let ir = with_members(Some(MemberAction::Exclude), MemberAction::Include);
    assert!(found(&ir, RULE).is_empty());
    let ir = with_members(
        Some(MemberAction::Substitute(name("simplified"))),
        MemberAction::Include,
    );
    assert_eq!(found(&ir, RULE), error_on("assembly", "definition"));
}

#[test]
fn member_paths_resolve_from_the_definition() {
    const RULE: &str = "design.occurrence-path-step-not-occurrence-previous";
    let ir = with_members(None, MemberAction::Include);
    assert!(found(&ir, RULE).is_empty());
    let mut ir = ir;
    rule_mut(&mut ir).members[0].path = path(&["b"]);
    assert_eq!(found(&ir, RULE), error_on("assembly", "definition"));
}

#[test]
fn a_substitute_names_a_representation_of_the_members_prototype() {
    const RULE: &str = "products.representation-no-representation";
    let ir = with_members(None, MemberAction::Substitute(name("simplified")));
    assert!(found(&ir, RULE).is_empty());
    let ir = with_members(None, MemberAction::Substitute(name("full")));
    assert_eq!(found(&ir, RULE), error_on("assembly", "definition"));
}

#[test]
fn no_two_members_of_a_rule_name_one_instance() {
    const RULE: &str = "products.representation-members-one-instance";
    let mut ir = with_members(None, MemberAction::Include);
    assert!(found(&ir, RULE).is_empty());
    let member = rule_mut(&mut ir).members[0].clone();
    rule_mut(&mut ir).members.push(member);
    assert_eq!(found(&ir, RULE), error_on("assembly", "definition"));
}

#[test]
fn a_replacement_names_other_occurrences_of_the_definition() {
    const NONE: &str = "products.representation-replaces-member-no-occurrence";
    const OWN: &str = "products.representation-replaces-member-member-own-path";
    const SHOWN: &str = "products.representation-replaces-member-unsuppressed-occurrence";
    let mut ir = with_members(None, MemberAction::ReplaceBy(vec![path(&["c"])]));
    definition_mut(&mut ir, "assembly")
        .occurrences
        .push(occurrence("c"));
    ir.model
        .occurrences
        .push(Occurrence::new(occurrence("c"), definition("part"), None));
    assert!(found(&ir, NONE).is_empty());
    assert!(found(&ir, OWN).is_empty());
    assert_eq!(found(&ir, SHOWN), error_on("assembly", "definition"));
    occurrence_mut(&mut ir, "c").suppressed = Some(true);
    assert!(found(&ir, SHOWN).is_empty());
    let ir = with_members(None, MemberAction::ReplaceBy(Vec::new()));
    assert_eq!(found(&ir, NONE), error_on("assembly", "definition"));
    let ir = with_members(None, MemberAction::ReplaceBy(vec![path(&["a"])]));
    assert_eq!(found(&ir, OWN), error_on("assembly", "definition"));
}

#[test]
fn representation_features_are_features_of_the_definitions_scope() {
    const RULE: &str = "products.representation-names-no-feature-definition-scope";
    let with = |key: &str| {
        let mut ir = with_simplified();
        listed_mut(&mut ir, "part")
            .features
            .push(cadmpeg_ir::test_support::design::feature(key));
        ir
    };
    assert!(found(&with("extrude"), RULE).is_empty());
    assert_eq!(found(&with("absent"), RULE), error_on("part", "definition"));
}

#[test]
fn representation_features_need_the_design_class() {
    let mut ir = CadIr::empty();
    let part = ProductDefinition::new(definition("part"), Storage::Embedded);
    ir.model.product_definitions.push(part);
    representations(&mut ir, "part").push(representation("datums", Some(listed(Vec::new()))));
    ir.set_scope(ContentScope::geometry());
    assert!(ir.scope_violations().is_empty());
    listed_mut(&mut ir, "part")
        .features
        .push(cadmpeg_ir::test_support::design::feature("plane"));
    assert_eq!(
        ir.scope_violations(),
        [cadmpeg_ir::document::ScopeViolation::Referenced {
            class: cadmpeg_core::decode::ArenaClass::Design,
            arena: cadmpeg_ir::document::ArenaName::parse("product_definitions").unwrap(),
        }]
    );
}

fn generated(count: usize, factory: impl Fn(usize) -> Option<usize>) -> CadIr {
    let key = |index: usize| definition(&format!("generated-{index:06}"));
    let mut ir = assembly();
    for index in 0..count {
        let mut member = ProductDefinition::new(key(index), Storage::Embedded);
        member.generated_from = factory(index).map(|factory| GeneratedFrom {
            definition: Some(key(factory)),
            ..GeneratedFrom::new()
        });
        ir.model.product_definitions.push(member);
    }
    ir
}

#[test]
fn a_return_through_other_definitions_is_one_error() {
    const RULE: &str = "products.definition-generated-itself";
    let pair = generated(2, |index| Some(1 - index));
    assert_eq!(
        found(&pair, RULE),
        error_on("generated-000000", "definition")
    );
    let tails = generated(6, |index| Some([1, 2, 3, 4, 2, 4][index]));
    assert_eq!(
        found(&tails, RULE),
        error_on("generated-000002", "definition")
    );
    let cycles = generated(4, |index| Some([1, 0, 3, 2][index]));
    assert_eq!(found(&cycles, RULE).len(), 2);
}

#[test]
fn a_long_chain_and_a_shared_factory_return_nowhere() {
    const RULE: &str = "products.definition-generated-itself";
    let shared = generated(4, |index| [None, Some(0), Some(0), Some(1)][index]);
    assert!(found(&shared, RULE).is_empty());
    let count = 20_000;
    let chain = generated(count, |index| (index + 1 < count).then_some(index + 1));
    assert!(found(&chain, RULE).is_empty());
}

#[test]
fn a_generated_members_configuration_is_one_of_the_factorys() {
    const ABSENT: &str = "design.configuration-reference-names-no-configuration-prototype";
    const LOCAL: &str = "design.configuration-reference-names-configuration-prototype-scope";
    let with = |definition: Option<ProductDefinitionId>, configuration| {
        let mut ir = assembly();
        definition_mut(&mut ir, "sub").generated_from = Some(GeneratedFrom {
            definition,
            configuration: Some(configuration),
            ..GeneratedFrom::new()
        });
        ir
    };
    let local = |key: &str| ConfigurationRef::Local(id("configuration", key));
    let row = |text: &str| ConfigurationRef::Named(name(text));
    let part = || Some(definition("part"));
    for ir in [
        with(part(), local("large")),
        with(part(), row("small")),
        with(None, row("large")),
    ] {
        assert!(found(&ir, ABSENT).is_empty());
        assert!(found(&ir, LOCAL).is_empty());
    }
    for ir in [with(part(), local("small")), with(None, local("large"))] {
        assert_eq!(found(&ir, ABSENT), error_on("sub", "definition"));
    }
    assert_eq!(
        found(&with(part(), row("large")), LOCAL),
        error_on("sub", "definition")
    );
}

#[test]
fn a_generated_member_states_its_factory_or_its_row() {
    const RULE: &str = "products.definition-generated-no-factory-no-row";
    let with = |factory: Option<&str>| {
        let mut ir = assembly();
        definition_mut(&mut ir, "sub").generated_from = Some(GeneratedFrom {
            definition: factory.map(definition),
            ..GeneratedFrom::new()
        });
        ir
    };
    assert!(found(&with(Some("part")), RULE).is_empty());
    let mut ir = with(None);
    assert_eq!(found(&ir, RULE), error_on("sub", "definition"));
    definition_mut(&mut ir, "sub").unstated = Some(cadmpeg_ir::topology::Unstated::Members);
    assert!(found(&ir, RULE).is_empty());
}

#[test]
fn instance_body_paths_resolve_from_the_owning_definition() {
    const RULE: &str = "design.occurrence-path-step-not-occurrence-previous";
    let with = |keys: &[&str]| {
        let mut ir = assembly();
        definition_mut(&mut ir, "assembly")
            .instance_bodies
            .push(InstanceBodies::new(path(keys)));
        ir
    };
    assert!(found(&with(&["a", "b"]), RULE).is_empty());
    assert_eq!(
        found(&with(&["b"]), RULE),
        error_on("assembly", "definition")
    );
}

#[test]
fn a_placement_with_a_singular_linear_part_is_a_warning() {
    const RULE: &str = "products.placement-linear-part-singular";
    let mut ir = assembly();
    occurrence_mut(&mut ir, "b").transform = Some(Transform::identity());
    assert!(found(&ir, RULE).is_empty());
    occurrence_mut(&mut ir, "b").transform = Transform::affine([
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 0.0, 0.0],
    ]);
    assert_eq!(
        found(&ir, RULE),
        [(Severity::Warning, Some(occurrence("b").as_str().to_owned()))]
    );
}

/// A nested override's path resolves from the overridden occurrence's
/// prototype and states no step configuration (§5.8, §5.11).
#[test]
fn a_nested_override_path_resolves_from_the_prototype_unconfigured() {
    let nested = |keys: &[&str]| NestedOverride::new(path(keys));
    let mut ir = assembly();
    occurrence_mut(&mut ir, "a").overrides.push(nested(&["b"]));
    for rule in [
        "design.occurrence-path-names-occurrence-after-native",
        "design.occurrence-path-names-occurrence-does-not",
        "design.occurrence-path-step-not-occurrence-previous",
        "design.path-states-step-configuration",
    ] {
        assert_eq!(found(&ir, rule), Vec::new());
    }

    let mut ir = assembly();
    occurrence_mut(&mut ir, "a").overrides.push(nested(&["a"]));
    assert_eq!(
        found(&ir, "design.occurrence-path-step-not-occurrence-previous"),
        error_on("a", "occurrence")
    );

    let mut ir = assembly();
    let mut configured = nested(&["b"]);
    configured.path.0[0].configuration = Some(ConfigurationRef::Local(id("configuration", "base")));
    occurrence_mut(&mut ir, "a").overrides.push(configured);
    assert_eq!(
        found(&ir, "design.path-states-step-configuration"),
        error_on("a", "occurrence")
    );
}

/// An instance-body path and a representation member's path state no step
/// configuration (§5.8).
#[test]
fn product_paths_state_no_step_configuration() {
    let mut ir = assembly();
    let body = cadmpeg_ir::test_support::design::body(&ir);
    let mut entry = path(&["a", "b"]);
    entry.0[1].configuration = Some(ConfigurationRef::Local(id("configuration", "base")));
    definition_mut(&mut ir, "assembly")
        .instance_bodies
        .push(InstanceBodies {
            bodies: vec![body],
            ..InstanceBodies::new(entry)
        });
    assert_eq!(
        found(&ir, "design.path-states-step-configuration"),
        error_on("assembly", "definition")
    );
}

#[test]
fn a_definition_unit_system_names_units_of_their_quantities() {
    use cadmpeg_ir::design::units::{UnitSymbol, UnitSystem};
    let mut ir = cadmpeg_ir::test_support::design::document();
    definition_mut(&mut ir, "part").units = Some(UnitSystem {
        angle: Some(UnitSymbol::Deg),
        mass: Some(UnitSymbol::Lb),
        time: Some(UnitSymbol::Min),
        ..UnitSystem::new(UnitSymbol::In)
    });
    assert!(found(&ir, "products.definition-unit-system-not-quantity").is_empty());

    definition_mut(&mut ir, "part").units = Some(UnitSystem {
        angle: Some(UnitSymbol::Mm),
        mass: Some(UnitSymbol::S),
        time: Some(UnitSymbol::Kg),
        ..UnitSystem::new(UnitSymbol::Deg)
    });
    let findings = crate::validate::validate_neutral(&ir).unwrap().findings;
    for (what, unit) in [
        ("length", "deg"),
        ("angle", "mm"),
        ("mass", "s"),
        ("time", "kg"),
    ] {
        let matched: Vec<_> = findings
            .iter()
            .filter(|finding| {
                finding.rule.as_str() == "products.definition-unit-system-not-quantity"
                    && finding.message.contains(&format!("`{unit}`"))
            })
            .map(|finding| (finding.severity, finding.entity.clone()))
            .collect();
        assert_eq!(matched, error_on("part", "definition"), "{what}");
    }
}

#[test]
fn the_first_of_two_evaluations_of_one_id_holds_the_listed_body() {
    use cadmpeg_ir::design::evaluation::{
        Evaluation, EvaluationStatus, StateBase, StateContent, StateDelta,
    };
    use cadmpeg_ir::design::refs::Evaluated;

    let other: BodyId = id("body", "other");
    let mut ir = with_simplified();
    listed_mut(&mut ir, "part").bodies.push(other.clone());
    let mut record = ir.geometry.bodies[0].clone();
    record.id = other.clone();
    let mut first = StateDelta::default();
    first.records.bodies.push(record);
    for delta in [first, StateDelta::default()] {
        ir.design.evaluations.push(Evaluation {
            content: Some(StateContent {
                base: StateBase::Empty,
                delta,
            }),
            ..Evaluation::new(
                id("evaluation", "large"),
                definition("part"),
                Evaluated::Tool(cadmpeg_ir::test_support::design::feature("extrude")),
                EvaluationStatus::Current,
            )
        });
    }
    assert!(ir
        .stored_listed_bodies()
        .contains(&(definition("part"), other)));
}
