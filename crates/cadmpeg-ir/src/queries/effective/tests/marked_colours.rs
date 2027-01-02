// SPDX-License-Identifier: Apache-2.0
//! What a marked record leaves open, and the value that it states (§5.11,
//! Unstated values).

use super::*;
use crate::design::configuration::{
    AppearancePrecedence, ArrangementAppearance, InstanceAppearance,
};
use crate::design::evaluation::EvaluationStatus;
use crate::design::ids::ArrangementId;
use crate::queries::{DisplayQueries, EditError, Placement, Standing, Unsettled};
use crate::topology::Unstated;

const BOUND: f64 = 0.2;

/// The cube inside occurrence 2 of occurrence 1. Arrangement `key` of the
/// definition that holds occurrence 2 shows that occurrence in the colour
/// `key / 10`, with precedence over what the cube states.
fn document(arrangements: &[u32]) -> CadIr {
    let mut document = cube();
    document.geometry.bodies[0].color = None;
    for face in &mut document.geometry.faces {
        face.color = None;
    }
    document
        .model
        .appearances
        .push(appearance(1, Some(color(BOUND))));
    for &key in arrangements {
        let shown = color(f64::from(key) / 10.0);
        document
            .model
            .appearances
            .push(appearance(key, Some(shown)));
        document.design.arrangements.push(Arrangement {
            kind: Some(ArrangementKind::Display),
            appearances: vec![ArrangementAppearance {
                appearance: Some(InstanceAppearance {
                    appearance: id("appearance", key),
                    precedence: AppearancePrecedence::Outer,
                }),
                ..ArrangementAppearance::new(path(&[2]))
            }],
            ..arrangement(key, 2, Overrides::default())
        });
    }
    document
}

fn held(document: &mut CadIr, key: u32) -> &mut Arrangement {
    let wanted: ArrangementId = id("arrangement", key);
    let mut arrangements = document.design.arrangements.iter_mut();
    arrangements.find(|held| held.id == wanted).unwrap()
}

fn mark(document: &mut CadIr, key: u32) {
    held(document, key).unstated = Some(Unstated::Members);
}

fn record(key: &str) -> String {
    format!("test:effective:{key}")
}

/// Binds the colour [`BOUND`] to `target`.
fn bind(
    document: &mut CadIr,
    target: InstanceTarget<AppearanceTarget>,
    precedence: Option<AppearancePrecedence>,
) {
    let bound = AppearanceBinding {
        precedence,
        ..binding(1, target, 1)
    };
    document.model.appearance_bindings.push(bound);
}

fn bind_occurrence(document: &mut CadIr, key: u32, precedence: Option<AppearancePrecedence>) {
    let target = InstanceTarget::new(AppearanceTarget::Occurrence(occurrence(key)));
    bind(document, target, precedence);
}

fn uses(document: &mut CadIr, key: u32) {
    document.design.scopes[0].occurrences.insert(
        occurrence(1),
        OccurrenceDesign {
            arrangements: vec![ArrangementRef::Local(id("arrangement", key))],
            ..OccurrenceDesign::new()
        },
    );
}

fn in_scope(document: &mut CadIr, key: u32) {
    let scope = &mut document.design.scopes[1];
    scope.active_arrangements.insert(id("arrangement", key));
}

fn named_above(document: &mut CadIr, key: u32) {
    let mut above = arrangement(1, 1, Overrides::default());
    above.nested.push(NestedArrangement {
        path: path(&[1]),
        arrangement: ArrangementRef::Local(id("arrangement", key)),
    });
    document.design.arrangements.push(above);
    let root = &mut document.design.scopes[0];
    root.active_arrangements.insert(id("arrangement", 1));
}

fn in_configuration(document: &mut CadIr, key: u32) {
    let named = &mut document.design.configurations[1].active_arrangements;
    named.insert(id("arrangement", key));
}

fn in_parent_configuration(document: &mut CadIr, key: u32) {
    let configurations = &mut document.design.configurations;
    configurations[1].parent = Some(configuration(22));
    let named = &mut configurations[2].active_arrangements;
    named.insert(id("arrangement", key));
}

/// Puts an arrangement of the inner definition in force.
type Way = fn(&mut CadIr, u32);

/// The ways in which an arrangement of the inner definition comes into force.
const WAYS: [Way; 5] = [
    uses,
    named_above,
    in_scope,
    in_configuration,
    in_parent_configuration,
];

fn mark_scope(document: &mut CadIr) {
    document.design.scopes[1].unstated = Some(Unstated::Members);
}

fn mark_configuration(document: &mut CadIr) {
    document.design.configurations[1].unstated = Some(Unstated::Members);
}

fn mark_parent_configuration(document: &mut CadIr) {
    document.design.configurations[2].unstated = Some(Unstated::Members);
}

/// A way of [`WAYS`], what marks a record beside the arrangement there, and the
/// id of that record.
type MarkedWay = (Way, fn(&mut CadIr), &'static str);

const MARKED: [MarkedWay; 5] = [
    (in_scope, mark_scope, "product-definition#2"),
    (in_configuration, mark_scope, "product-definition#2"),
    (in_configuration, mark_configuration, "configuration#21"),
    (
        in_parent_configuration,
        mark_configuration,
        "configuration#21",
    ),
    (
        in_parent_configuration,
        mark_parent_configuration,
        "configuration#22",
    ),
];

/// The colour of a face of the cube at its instance, and the record that
/// leaves it open.
fn shown(document: &CadIr) -> (Option<Color>, Option<String>) {
    let target = InstanceTarget {
        entity: AppearanceTarget::Face(document.geometry.faces[0].id.clone()),
        path: Some(path(&[1, 2])),
        state: None,
    };
    let display = DisplayQueries::of(document);
    let shown = display.color(&target).unwrap();
    let refused = document.effective_display_color(&target);
    match shown {
        Standing::Settled(color) => {
            assert_eq!(refused.unwrap(), color);
            (color, None)
        }
        Standing::Open { held, reason } => {
            let marked = reason.record().to_owned();
            assert_eq!(refused, Err(EditError::Unstated(marked.clone())));
            (held, Some(marked))
        }
    }
}

/// Which statement holds, the colour that the arrangement sets on occurrence 2
/// or [`BOUND`], follows §4: first for an arrangement colour of precedence
/// `Outer`, then for one of precedence `Nearest`.
#[test]
fn a_marked_arrangement_states_its_colour_in_the_order_of_precedence() {
    use AppearancePrecedence::{Nearest, Outer};
    type Source = (&'static str, fn(&mut CadIr), [f64; 2]);
    const SET: f64 = 0.5;
    let sources: [Source; 8] = [
        ("nothing", |_| {}, [SET, SET]),
        (
            "the face",
            |document| document.geometry.faces[0].color = Some(color(BOUND)),
            [SET, BOUND],
        ),
        (
            "the body",
            |document| document.geometry.bodies[0].color = Some(color(BOUND)),
            [SET, BOUND],
        ),
        (
            "the occurrence",
            |document| bind_occurrence(document, 2, None),
            [SET, SET],
        ),
        (
            "the occurrence, outer",
            |document| bind_occurrence(document, 2, Some(Outer)),
            [SET, SET],
        ),
        (
            "the occurrence above",
            |document| bind_occurrence(document, 1, None),
            [SET, SET],
        ),
        (
            "the occurrence above, outer",
            |document| bind_occurrence(document, 1, Some(Outer)),
            [BOUND, BOUND],
        ),
        (
            "the face at its instance",
            |document| {
                let face = document.geometry.faces[0].id.clone();
                let target = InstanceTarget {
                    path: Some(path(&[1, 2])),
                    ..InstanceTarget::new(AppearanceTarget::Face(face))
                };
                bind(document, target, None);
            },
            [BOUND, BOUND],
        ),
    ];
    for (way, put_in_force) in WAYS.into_iter().enumerate() {
        for (source, state, expected) in sources {
            for (precedence, expected) in [Outer, Nearest].into_iter().zip(expected) {
                let mut document = document(&[5]);
                let entry = &mut held(&mut document, 5).appearances[0];
                entry.appearance.as_mut().unwrap().precedence = precedence;
                put_in_force(&mut document, 5);
                state(&mut document);
                let case = format!("way {way}, {source}, {precedence:?}");
                let expected = Some(color(expected));
                assert_eq!(shown(&document), (expected, None), "{case}");
                mark(&mut document, 5);
                let marked = Some(record("arrangement#5"));
                assert_eq!(shown(&document), (expected, marked), "{case}");
            }
        }
    }
}

#[test]
fn a_marked_arrangement_that_states_no_colour_leaves_the_others() {
    for put_in_force in WAYS {
        let mut document = document(&[5]);
        held(&mut document, 5).appearances.clear();
        put_in_force(&mut document, 5);
        mark(&mut document, 5);
        let marked = Some(record("arrangement#5"));
        assert_eq!(shown(&document), (None, marked.clone()));
        bind_occurrence(&mut document, 2, None);
        assert_eq!(shown(&document), (Some(color(BOUND)), marked));
    }
}

#[test]
fn a_held_colour_keeps_the_arrangement_of_another_kind_beside_the_marked_one() {
    for put_in_force in WAYS {
        let mut document = document(&[5, 7]);
        document.design.arrangements[0].kind = Some(ArrangementKind::Positional);
        mark(&mut document, 5);
        put_in_force(&mut document, 5);
        in_scope(&mut document, 7);
        let marked = Some(record("arrangement#5"));
        assert_eq!(shown(&document), (Some(color(0.7)), marked));
    }
}

#[test]
fn what_a_marked_arrangement_replaces_states_no_held_colour() {
    for put_in_force in [uses, named_above] {
        let mut document = document(&[5, 7]);
        held(&mut document, 5).appearances.clear();
        in_scope(&mut document, 7);
        put_in_force(&mut document, 5);
        mark(&mut document, 5);
        let marked = Some(record("arrangement#5"));
        assert_eq!(shown(&document), (None, marked));
    }
}

#[test]
fn a_held_colour_follows_the_choice_of_a_marked_arrangement() {
    let mut document = document(&[5]);
    named_above(&mut document, 5);
    assert_eq!(shown(&document), (Some(color(0.5)), None));
    mark(&mut document, 1);
    let marked = Some(record("arrangement#1"));
    assert_eq!(shown(&document), (Some(color(0.5)), marked));
}

#[test]
fn a_colour_has_no_held_value_where_a_configuration_does_not_resolve() {
    let mut document = document(&[5]);
    uses(&mut document, 5);
    mark(&mut document, 5);
    document.design.scopes[1].active_configuration = Some(configuration(99));
    let target = InstanceTarget {
        entity: AppearanceTarget::Face(document.geometry.faces[0].id.clone()),
        path: Some(path(&[1, 2])),
        state: None,
    };
    assert_eq!(
        DisplayQueries::of(&document).color(&target),
        Err(EditError::UnknownConfiguration(configuration(99)))
    );
}

/// Normalization leaves the state that a target names below a marked
/// arrangement, also where it is the current one.
#[test]
fn a_held_colour_reads_a_binding_that_names_the_current_state() {
    let mut document = document(&[5]);
    held(&mut document, 5).appearances.clear();
    uses(&mut document, 5);
    mark(&mut document, 5);
    let at = Position::After(Member::Feature(id("feature", 1)));
    document.design.scopes[1]
        .current
        .push(CurrentState::new(at.clone(), EvaluationStatus::Current));
    let bound = |active| InstanceTarget {
        entity: AppearanceTarget::Face(document.geometry.faces[0].id.clone()),
        path: Some(path(&[1, 2])),
        state: Some(StateRef {
            configuration: Some(configuration(active)),
            ..StateRef::new(Evaluated::State(at.clone()))
        }),
    };
    let [current, other] = [21, 22].map(|active| binding(2, bound(active), 1));
    let marked = Some(record("arrangement#5"));
    document.model.appearance_bindings.push(current);
    assert_eq!(shown(&document), (Some(color(BOUND)), marked.clone()));
    document.model.appearance_bindings = vec![other];
    assert_eq!(shown(&document), (None, marked));
}

/// The colour and the placement that an arrangement states hold also where the
/// scope or the configuration that puts it in force is marked, or the scope
/// beside that configuration.
#[test]
fn a_marked_scope_or_configuration_states_the_arrangements_it_names() {
    use AppearancePrecedence::{Nearest, Outer};
    for (way, (put_in_force, mark, marked)) in MARKED.into_iter().enumerate() {
        for (precedence, expected) in [(Outer, 0.5), (Nearest, BOUND)] {
            let mut document = document(&[5]);
            document.geometry.faces[0].color = Some(color(BOUND));
            let entry = held(&mut document, 5);
            entry.overrides = moves_occurrence_2(7.0, None);
            let shown_by = entry.appearances[0].appearance.as_mut().unwrap();
            shown_by.precedence = precedence;
            put_in_force(&mut document, 5);
            let case = format!("way {way}, {precedence:?}");
            let expected = Some(color(expected));
            assert_eq!(shown(&document), (expected, None), "{case}");
            assert_eq!(placed(&document), (7.0, None), "{case}");
            mark(&mut document);
            let marked = Some(record(marked));
            assert_eq!(shown(&document), (expected, marked.clone()), "{case}");
            assert_eq!(placed(&document), (7.0, marked), "{case}");
        }
    }
}

/// The y of occurrence 2 inside occurrence 1, and the record that leaves it
/// open.
fn placed(document: &CadIr) -> (f64, Option<String>) {
    let path = [occurrence(1), occurrence(2)];
    let named = document.current_instance(&[&path[0], &path[1]]).unwrap();
    let reason = named
        .shown
        .reason()
        .map(|reason| reason.record().to_owned());
    let placements = named.shown.or_as_held().placements;
    let Some(Placement::At(at)) = placements.last() else {
        panic!("a placement")
    };
    (translation(*at)[1], reason)
}

/// A configuration that the document does not hold, or that is its own
/// ancestor, is damage and no mark: what it and its scope put in force is not
/// known. An arrangement that the occurrence uses does not depend on it.
#[test]
fn a_configuration_that_does_not_resolve_states_no_held_value() {
    type Damage = (fn(&mut CadIr), fn(&ConfigurationId) -> Unsettled<'_>, u32);
    let damages: [Damage; 3] = [
        (
            |document| document.design.scopes[1].active_configuration = Some(configuration(99)),
            |id| Unsettled::UnknownConfiguration(id),
            99,
        ),
        (
            |document| document.design.configurations[1].parent = Some(configuration(99)),
            |id| Unsettled::UnknownConfiguration(id),
            99,
        ),
        (
            |document| document.design.configurations[1].parent = Some(configuration(21)),
            |id| Unsettled::ConfigurationCycle(id),
            21,
        ),
    ];
    for (damage, reason, named) in damages {
        let cases: [(Way, f64); 2] = [(in_scope, 1.0), (uses, 7.0)];
        for (put_in_force, expected) in cases {
            let mut document = document(&[5]);
            held(&mut document, 5).overrides = moves_occurrence_2(7.0, None);
            *configured(&mut document, 21) = moves_occurrence_2(9.0, None);
            put_in_force(&mut document, 5);
            damage(&mut document);
            let named = configuration(named);
            let path = [occurrence(1), occurrence(2)];
            let instance = document.current_instance(&[&path[0], &path[1]]).unwrap();
            assert_eq!(instance.shown.reason(), Some(reason(&named)));
            let (y, _) = placed(&document);
            assert!((y - expected).abs() < f64::EPSILON, "{named}: {y}");
        }
    }
}
