// SPDX-License-Identifier: Apache-2.0
//! Part 10, Products (§8.1): each rule broken once by an invented document,
//! and the document that obeys it.

use crate::design::refs::ConfigurationRef;
use crate::design::selection::{OccurrencePath, PathStep, StepRef};
use crate::document::CadIr;
use crate::ids::{OccurrenceId, ProductDefinitionId};
use crate::products::{
    ExternalDocument, InstanceBodies, NestedOverride, Occurrence, ProductDefinition, Storage,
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
