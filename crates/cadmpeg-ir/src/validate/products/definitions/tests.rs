// SPDX-License-Identifier: Apache-2.0
//! Part 10, Products (§8.1): each rule broken once by an invented document,
//! and the document that obeys it.

use cadmpeg_core::decode::ContentScope;
use cadmpeg_core::text::NonBlankString;

use crate::design::configuration::OccurrenceOverride;
use crate::design::refs::ConfigurationRef;
use crate::design::selection::{OccurrencePath, PathStep, StepRef};
use crate::document::CadIr;
use crate::ids::{BodyId, OccurrenceId, ProductDefinitionId};
use crate::products::{
    ExternalDocument, GeneratedFrom, InstanceBodies, ListedContent, MemberAction, MemberRule,
    NestedOverride, Occurrence, ProductDefinition, Representation, RepresentationContent,
    RepresentationMember, RepresentationRef, Storage,
};
use crate::report::Severity;
use crate::transform::Transform;
use crate::validate::design::fixture::{self, id};
use crate::validate::validate_neutral;

fn occurrence(key: &str) -> OccurrenceId {
    id("occurrence", key)
}

fn definition(key: &str) -> ProductDefinitionId {
    id("definition", key)
}

fn path(keys: &[&str]) -> OccurrencePath {
    OccurrencePath(
        keys.iter()
            .map(|key| PathStep {
                occurrence: StepRef::Occurrence(occurrence(key)),
                configuration: None,
            })
            .collect(),
    )
}

/// The design fixture's part, placed by occurrence `b` in definition `sub`,
/// which occurrence `a` places in definition `assembly`.
fn assembly() -> CadIr {
    let mut ir = fixture::document();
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

/// The severity and entity of each finding whose message holds `fragment`.
fn found(ir: &CadIr, fragment: &str) -> Vec<(Severity, Option<String>)> {
    validate_neutral(ir, Vec::new())
        .unwrap()
        .findings
        .into_iter()
        .filter(|finding| finding.message.contains(fragment))
        .map(|finding| (finding.severity, finding.entity))
        .collect()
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
        features: Vec::new(),
        occurrences: Vec::new(),
    })
}

/// The representations of the definition `key`, which states them.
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
        name: name(text),
        content,
        native_ref: None,
    }
}

/// The part with a representation named `simplified`.
fn with_simplified() -> CadIr {
    let mut ir = assembly();
    let body = fixture::body(&ir);
    representations(&mut ir, "part").push(representation("simplified", Some(listed(vec![body]))));
    ir
}

#[test]
fn an_external_definition_holds_no_bodies_occurrences_or_scope() {
    const FRAGMENT: &str = "an External definition holds";
    let mut ir = assembly();
    ir.model.product_definitions.push(ProductDefinition::new(
        definition("unread"),
        Storage::External(ExternalDocument::path("unread.part")),
    ));
    assert!(found(&ir, FRAGMENT).is_empty());
    definition_mut(&mut ir, "unread")
        .occurrences
        .push(occurrence("b"));
    assert_eq!(found(&ir, FRAGMENT), error_on("unread", "definition"));

    let mut scoped = assembly();
    definition_mut(&mut scoped, "part").storage =
        Storage::External(ExternalDocument::path("part.part"));
    definition_mut(&mut scoped, "part").bodies.clear();
    assert_eq!(found(&scoped, FRAGMENT), error_on("part", "definition"));
}

#[test]
fn an_occurrence_names_a_representation_of_its_prototype() {
    const FRAGMENT: &str = "is no representation of";
    let mut ir = with_simplified();
    for shown in [named("simplified"), RepresentationRef::Full] {
        occurrence_mut(&mut ir, "b").representation = Some(shown);
        assert!(found(&ir, FRAGMENT).is_empty());
    }
    occurrence_mut(&mut ir, "b").representation = Some(named("light"));
    assert_eq!(found(&ir, FRAGMENT), error_on("b", "occurrence"));
    let mut marked = ir.clone();
    definition_mut(&mut marked, "part").unstated = Some(crate::topology::Unstated::Members);
    assert!(found(&marked, FRAGMENT).is_empty());
    definition_mut(&mut ir, "part").representations = None;
    assert!(found(&ir, FRAGMENT).is_empty());
}

#[test]
fn a_nested_override_names_a_representation_of_the_prototype_its_path_reaches() {
    const FRAGMENT: &str = "is no representation of";
    let nested = |text: &str| NestedOverride {
        path: path(&["b"]),
        transform: None,
        suppressed: None,
        visible: None,
        representation: Some(named(text)),
    };
    let mut ir = with_simplified();
    occurrence_mut(&mut ir, "a")
        .overrides
        .push(nested("simplified"));
    assert!(found(&ir, FRAGMENT).is_empty());
    occurrence_mut(&mut ir, "a").overrides[0] = nested("full");
    assert_eq!(found(&ir, FRAGMENT), error_on("a", "occurrence"));
}

#[test]
fn a_configuration_override_names_a_representation_of_its_prototype() {
    const FRAGMENT: &str = "is no representation of";
    let with = |text: &str| {
        let mut ir = with_simplified();
        ir.design.configurations[0].overrides.occurrences.insert(
            occurrence("b"),
            OccurrenceOverride {
                representation: Some(named(text)),
                ..OccurrenceOverride::default()
            },
        );
        ir
    };
    assert!(found(&with("simplified"), FRAGMENT).is_empty());
    assert_eq!(
        found(&with("full"), FRAGMENT),
        error_on("base", "configuration")
    );
}

#[test]
fn a_default_representation_is_one_of_the_definitions() {
    const FRAGMENT: &str = "is no representation of";
    let with = |shown: RepresentationRef| {
        let mut ir = with_simplified();
        definition_mut(&mut ir, "part").default_representation = Some(shown);
        ir
    };
    for shown in [named("simplified"), RepresentationRef::Full] {
        assert!(found(&with(shown), FRAGMENT).is_empty());
    }
    let mut ir = with(named("light"));
    assert_eq!(found(&ir, FRAGMENT), error_on("part", "definition"));
    definition_mut(&mut ir, "part").unstated = Some(crate::topology::Unstated::Members);
    assert!(found(&ir, FRAGMENT).is_empty());
}

#[test]
fn no_two_representations_of_a_definition_have_one_name() {
    const FRAGMENT: &str = "two representations of the definition are named";
    let mut ir = with_simplified();
    representations(&mut ir, "part").push(representation("light", None));
    assert!(found(&ir, FRAGMENT).is_empty());
    representations(&mut ir, "part").push(representation("simplified", None));
    assert_eq!(found(&ir, FRAGMENT), error_on("part", "definition"));
}

#[test]
fn a_representation_lists_bodies_and_occurrences_of_the_definition() {
    const BODY: &str = "which is no body of the definition";
    const OCCURRENCE: &str = "which is no occurrence of the definition";
    let mut ir = with_simplified();
    assert!(found(&ir, BODY).is_empty());
    let body = fixture::body(&ir);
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
    use crate::design::evaluation::{
        Evaluation, EvaluationStatus, StateBase, StateContent, StateDelta,
    };
    use crate::design::refs::Evaluated;

    const FRAGMENT: &str = "test:design:body#other";
    let other: BodyId = id("body", "other");
    let mut ir = with_simplified();
    listed_mut(&mut ir, "part").bodies.push(other.clone());
    assert!(!found(&ir, FRAGMENT).is_empty());
    let mut record = ir.geometry.bodies[0].clone();
    record.id = other.clone();
    let mut delta = StateDelta::default();
    delta.records.bodies.push(record);
    delta.owners.insert(other, Some(definition("part")));
    ir.design.evaluations.push(Evaluation {
        id: id("evaluation", "large"),
        scope: definition("part"),
        configuration: Some(id("configuration", "large")),
        of: Evaluated::Tool(fixture::feature("extrude")),
        status: EvaluationStatus::Current,
        content: Some(StateContent {
            base: StateBase::Empty,
            delta,
        }),
        native_ref: None,
    });
    let assert_held = |ir: &CadIr| {
        assert!(found(ir, "representation `simplified` names").is_empty());
        assert!(found(ir, "unresolved typed reference test:design:body#other").is_empty());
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

    // A state based on it holds the body too, and the entry of the nearest
    // layer decides.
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
        found(&ir, "representation `simplified` names"),
        error_on("sub", "definition")
    );
}

#[test]
fn an_override_is_checked_against_the_prototype_in_force() {
    const FRAGMENT: &str = "is no representation of";
    const ROW: &str = "names no configuration of the prototype's scope";
    let entry = |prototype: Option<&str>, shown: &str| OccurrenceOverride {
        prototype: prototype.map(definition),
        representation: Some(named(shown)),
        ..OccurrenceOverride::default()
    };
    let mut ir = with_simplified();
    representations(&mut ir, "sub").push(representation("light", None));
    let mut derived = fixture::configuration("derived", Some("base"));
    derived
        .overrides
        .occurrences
        .insert(occurrence("b"), entry(None, "light"));
    ir.design.configurations.push(derived);
    assert_eq!(found(&ir, FRAGMENT), error_on("derived", "configuration"));
    ir.design.configurations[0]
        .overrides
        .occurrences
        .insert(occurrence("b"), entry(Some("sub"), "light"));
    assert!(found(&ir, FRAGMENT).is_empty());
    let last = ir.design.configurations.len() - 1;
    let overrides = &mut ir.design.configurations[last].overrides.occurrences;
    overrides.insert(occurrence("b"), entry(None, "simplified"));
    assert_eq!(found(&ir, FRAGMENT), error_on("derived", "configuration"));
    ir.design.configurations.remove(last);

    // Which configuration is in force with an arrangement is not stated.
    let mut arrangement = fixture::arrangement(
        "shown",
        crate::design::configuration::ArrangementKind::Display,
    );
    let mut shown = entry(None, "light");
    shown.configuration = Some(ConfigurationRef::Local(id("configuration", "small")));
    arrangement
        .overrides
        .occurrences
        .insert(occurrence("b"), shown);
    ir.design.arrangements.push(arrangement);
    assert!(found(&ir, FRAGMENT).is_empty());
    assert!(found(&ir, ROW).is_empty());
}

/// The assembly with a member rule over instance `a`, and the sub-assembly
/// with a representation named `simplified`.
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
    const FRAGMENT: &str = "applies a substitution to the instances no member names";
    let ir = with_members(Some(MemberAction::Exclude), MemberAction::Include);
    assert!(found(&ir, FRAGMENT).is_empty());
    let ir = with_members(
        Some(MemberAction::Substitute(name("simplified"))),
        MemberAction::Include,
    );
    assert_eq!(found(&ir, FRAGMENT), error_on("assembly", "definition"));
}

#[test]
fn member_paths_resolve_from_the_definition() {
    const FRAGMENT: &str = "is not an occurrence of the previous step's prototype";
    let ir = with_members(None, MemberAction::Include);
    assert!(found(&ir, FRAGMENT).is_empty());
    let mut ir = ir;
    rule_mut(&mut ir).members[0].path = path(&["b"]);
    assert_eq!(found(&ir, FRAGMENT), error_on("assembly", "definition"));
}

#[test]
fn a_substitute_names_a_representation_of_the_members_prototype() {
    const FRAGMENT: &str = "is no representation of";
    let ir = with_members(None, MemberAction::Substitute(name("simplified")));
    assert!(found(&ir, FRAGMENT).is_empty());
    let ir = with_members(None, MemberAction::Substitute(name("full")));
    assert_eq!(found(&ir, FRAGMENT), error_on("assembly", "definition"));
}

#[test]
fn no_two_members_of_a_rule_name_one_instance() {
    const FRAGMENT: &str = "name one instance";
    let mut ir = with_members(None, MemberAction::Include);
    assert!(found(&ir, FRAGMENT).is_empty());
    let member = rule_mut(&mut ir).members[0].clone();
    rule_mut(&mut ir).members.push(member);
    assert_eq!(found(&ir, FRAGMENT), error_on("assembly", "definition"));
}

#[test]
fn a_replacement_names_other_occurrences_of_the_definition() {
    const NONE: &str = "replaces a member by no occurrence";
    const OWN: &str = "replaces a member by a member's own path";
    const SHOWN: &str = "which is not suppressed";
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
    const FRAGMENT: &str = "which is no feature of the definition's scope";
    let with = |key: &str| {
        let mut ir = with_simplified();
        listed_mut(&mut ir, "part")
            .features
            .push(fixture::feature(key));
        ir
    };
    assert!(found(&with("extrude"), FRAGMENT).is_empty());
    assert_eq!(
        found(&with("absent"), FRAGMENT),
        error_on("part", "definition")
    );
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
        .push(fixture::feature("plane"));
    assert_eq!(
        ir.scope_violations(),
        [crate::document::ScopeViolation::Referenced {
            class: cadmpeg_core::decode::ArenaClass::Design,
            arena: crate::document::ArenaName::parse("product_definitions").unwrap(),
        }]
    );
}

#[test]
fn a_definition_is_generated_from_another_definition() {
    const FRAGMENT: &str = "generated from itself";
    let with = |factory: &str| {
        let mut ir = assembly();
        definition_mut(&mut ir, "sub").generated_from = Some(GeneratedFrom {
            definition: Some(definition(factory)),
            configuration: Some(ConfigurationRef::Named(name("base"))),
        });
        ir
    };
    assert!(found(&with("part"), FRAGMENT).is_empty());
    assert_eq!(found(&with("sub"), FRAGMENT), error_on("sub", "definition"));
}

/// The fixture with definitions `generated-<i>`, each generated from the one
/// of the index `factory` gives it.
fn generated(count: usize, factory: impl Fn(usize) -> Option<usize>) -> CadIr {
    let key = |index: usize| definition(&format!("generated-{index:06}"));
    let mut ir = assembly();
    for index in 0..count {
        let mut member = ProductDefinition::new(key(index), Storage::Embedded);
        member.generated_from = factory(index).map(|factory| GeneratedFrom {
            definition: Some(key(factory)),
            configuration: None,
        });
        ir.model.product_definitions.push(member);
    }
    ir
}

#[test]
fn a_return_through_other_definitions_is_one_error() {
    const FRAGMENT: &str = "generated from itself";
    let pair = generated(2, |index| Some(1 - index));
    assert_eq!(
        found(&pair, FRAGMENT),
        error_on("generated-000000", "definition")
    );
    // 0 and 1 lead into the cycle of 2, 3, and 4. 5 leads into it later.
    let tails = generated(6, |index| Some([1, 2, 3, 4, 2, 4][index]));
    assert_eq!(
        found(&tails, FRAGMENT),
        error_on("generated-000002", "definition")
    );
    let cycles = generated(4, |index| Some([1, 0, 3, 2][index]));
    assert_eq!(found(&cycles, FRAGMENT).len(), 2);
}

#[test]
fn a_long_chain_and_a_shared_factory_return_nowhere() {
    const FRAGMENT: &str = "generated from itself";
    let shared = generated(4, |index| [None, Some(0), Some(0), Some(1)][index]);
    assert!(found(&shared, FRAGMENT).is_empty());
    // Each definition's chain is walked once, so a chain of `count` takes
    // `count` steps and not their square.
    let count = 20_000;
    let chain = generated(count, |index| (index + 1 < count).then_some(index + 1));
    assert!(found(&chain, FRAGMENT).is_empty());
}

#[test]
fn a_factory_the_document_does_not_hold_is_reported() {
    let mut ir = assembly();
    definition_mut(&mut ir, "sub").generated_from = Some(GeneratedFrom {
        definition: Some(definition("absent")),
        configuration: Some(ConfigurationRef::Named(name("base"))),
    });
    assert_eq!(
        found(
            &ir,
            "unresolved typed reference test:design:definition#absent"
        ),
        error_on("sub", "definition")
    );
}

#[test]
fn a_generated_members_configuration_is_one_of_the_factorys() {
    const ABSENT: &str = "names no configuration of the prototype's scope";
    const LOCAL: &str = "it is `local`";
    let with = |definition: Option<ProductDefinitionId>, configuration| {
        let mut ir = assembly();
        definition_mut(&mut ir, "sub").generated_from = Some(GeneratedFrom {
            definition,
            configuration: Some(configuration),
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
    const FRAGMENT: &str = "states neither it nor the row";
    let with = |factory: Option<&str>| {
        let mut ir = assembly();
        definition_mut(&mut ir, "sub").generated_from = Some(GeneratedFrom {
            definition: factory.map(definition),
            configuration: None,
        });
        ir
    };
    assert!(found(&with(Some("part")), FRAGMENT).is_empty());
    let mut ir = with(None);
    assert_eq!(found(&ir, FRAGMENT), error_on("sub", "definition"));
    definition_mut(&mut ir, "sub").unstated = Some(crate::topology::Unstated::Members);
    assert!(found(&ir, FRAGMENT).is_empty());
}

#[test]
fn instance_body_paths_resolve_from_the_owning_definition() {
    const FRAGMENT: &str = "is not an occurrence of the previous step's prototype";
    let with = |keys: &[&str]| {
        let mut ir = assembly();
        definition_mut(&mut ir, "assembly")
            .instance_bodies
            .push(InstanceBodies {
                occurrence: path(keys),
                bodies: Vec::new(),
            });
        ir
    };
    assert!(found(&with(&["a", "b"]), FRAGMENT).is_empty());
    assert_eq!(
        found(&with(&["b"]), FRAGMENT),
        error_on("assembly", "definition")
    );
}

#[test]
fn a_placement_with_a_singular_linear_part_is_a_warning() {
    const FRAGMENT: &str = "a placement's linear part is singular";
    let mut ir = assembly();
    occurrence_mut(&mut ir, "b").transform = Some(Transform::identity());
    assert!(found(&ir, FRAGMENT).is_empty());
    occurrence_mut(&mut ir, "b").transform = Transform::affine([
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 0.0, 0.0],
    ]);
    assert_eq!(
        found(&ir, FRAGMENT),
        [(Severity::Warning, Some(occurrence("b").as_str().to_owned()))]
    );
}

/// A nested override's path resolves from the overridden occurrence's
/// prototype and states no step configuration (§5.8, §5.11).
#[test]
fn a_nested_override_path_resolves_from_the_prototype_unconfigured() {
    let nested = |keys: &[&str]| NestedOverride {
        path: path(keys),
        transform: None,
        suppressed: None,
        visible: None,
        representation: None,
    };
    let mut ir = assembly();
    occurrence_mut(&mut ir, "a").overrides.push(nested(&["b"]));
    assert_eq!(found(&ir, "occurrence path"), Vec::new());
    assert_eq!(found(&ir, "step configuration"), Vec::new());

    let mut ir = assembly();
    occurrence_mut(&mut ir, "a").overrides.push(nested(&["a"]));
    assert_eq!(
        found(&ir, "is not an occurrence of the previous step's prototype"),
        error_on("a", "occurrence")
    );

    let mut ir = assembly();
    let mut configured = nested(&["b"]);
    configured.path.0[0].configuration = Some(ConfigurationRef::Local(id("configuration", "base")));
    occurrence_mut(&mut ir, "a").overrides.push(configured);
    assert_eq!(
        found(&ir, "a nested override's path states a step configuration"),
        error_on("a", "occurrence")
    );
}

/// An instance-body path and a representation member's path state no step
/// configuration (§5.8).
#[test]
fn product_paths_state_no_step_configuration() {
    let mut ir = assembly();
    let body = fixture::body(&ir);
    let mut entry = path(&["a", "b"]);
    entry.0[1].configuration = Some(ConfigurationRef::Local(id("configuration", "base")));
    definition_mut(&mut ir, "assembly")
        .instance_bodies
        .push(InstanceBodies {
            occurrence: entry,
            bodies: vec![body],
        });
    assert_eq!(
        found(&ir, "an instance-body path states a step configuration"),
        error_on("assembly", "definition")
    );
}

#[test]
fn a_definition_unit_system_names_units_of_their_quantities() {
    use crate::design::units::{UnitSymbol, UnitSystem};
    let mut ir = fixture::document();
    definition_mut(&mut ir, "part").units = Some(UnitSystem {
        length: UnitSymbol::In,
        angle: Some(UnitSymbol::Deg),
        mass: Some(UnitSymbol::Lb),
        time: Some(UnitSymbol::Min),
    });
    assert!(found(&ir, "unit `").is_empty());

    definition_mut(&mut ir, "part").units = Some(UnitSystem {
        length: UnitSymbol::Deg,
        angle: Some(UnitSymbol::Mm),
        mass: Some(UnitSymbol::S),
        time: Some(UnitSymbol::Kg),
    });
    for (what, unit) in [
        ("length", "deg"),
        ("angle", "mm"),
        ("mass", "s"),
        ("time", "kg"),
    ] {
        assert_eq!(
            found(
                &ir,
                &format!("the definition's {what} unit `{unit}` is no {what} unit")
            ),
            error_on("part", "definition"),
        );
    }
}
