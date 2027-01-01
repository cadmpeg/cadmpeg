// SPDX-License-Identifier: Apache-2.0
//! The colour that a marked arrangement leaves open (§5.11, Unstated values).

use super::*;
use crate::design::configuration::{
    AppearancePrecedence, ArrangementAppearance, InstanceAppearance,
};
use crate::design::evaluation::EvaluationStatus;
use crate::design::ids::ArrangementId;
use crate::queries::{DisplayQueries, EditError, Standing, Unsettled};
use crate::topology::Unstated;

const BOUND: f64 = 0.2;

/// The cube inside occurrence 2 of occurrence 1, with a binding of the colour
/// [`BOUND`] on occurrence 2. Arrangement `key` of the definition that holds
/// occurrence 2 shows that occurrence in the colour `key / 10`.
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
    let bound = InstanceTarget::new(AppearanceTarget::Occurrence(occurrence(2)));
    document
        .model
        .appearance_bindings
        .push(binding(1, bound, 1));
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

fn mark(document: &mut CadIr, key: u32) {
    let marked: ArrangementId = id("arrangement", key);
    let mut arrangements = document.design.arrangements.iter_mut();
    let held = arrangements.find(|held| held.id == marked).unwrap();
    held.unstated = Some(Unstated::Members);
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

/// The colour of a face of the cube at its instance, and the arrangement that
/// leaves it open.
fn shown(document: &CadIr) -> (Option<Color>, Option<ArrangementId>) {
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
        Standing::Open {
            held,
            reason: Unsettled::Arrangement(marked),
        } => {
            assert_eq!(
                refused,
                Err(EditError::Unstated(marked.as_str().to_owned()))
            );
            (held, Some(marked.clone()))
        }
        Standing::Open { reason, .. } => panic!("open by {reason:?}"),
    }
}

#[test]
fn a_held_colour_leaves_out_the_marked_arrangement() {
    for put_in_force in [uses, in_scope] {
        let mut document = document(&[5]);
        put_in_force(&mut document, 5);
        assert_eq!(shown(&document), (Some(color(0.5)), None));
        mark(&mut document, 5);
        let marked = Some(id("arrangement", 5));
        assert_eq!(shown(&document), (Some(color(BOUND)), marked));
    }
}

#[test]
fn a_held_colour_keeps_the_arrangement_of_another_kind_beside_the_marked_one() {
    for put_in_force in [uses, in_scope] {
        let mut document = document(&[5, 7]);
        document.design.arrangements[0].kind = Some(ArrangementKind::Positional);
        mark(&mut document, 5);
        put_in_force(&mut document, 5);
        in_scope(&mut document, 7);
        let marked = Some(id("arrangement", 5));
        assert_eq!(shown(&document), (Some(color(0.7)), marked));
    }
}

#[test]
fn what_a_marked_arrangement_replaces_states_no_held_colour() {
    let mut document = document(&[5, 7]);
    in_scope(&mut document, 7);
    uses(&mut document, 5);
    mark(&mut document, 5);
    let marked = Some(id("arrangement", 5));
    assert_eq!(shown(&document), (Some(color(BOUND)), marked));
}

#[test]
fn a_held_colour_follows_no_choice_of_a_marked_arrangement() {
    let mut document = document(&[5]);
    let mut above = arrangement(1, 1, Overrides::default());
    above.nested.push(NestedArrangement {
        path: path(&[1]),
        arrangement: ArrangementRef::Local(id("arrangement", 5)),
    });
    document.design.arrangements.push(above);
    let root = &mut document.design.scopes[0];
    root.active_arrangements.insert(id("arrangement", 1));
    assert_eq!(shown(&document), (Some(color(0.5)), None));
    mark(&mut document, 1);
    let marked = Some(id("arrangement", 1));
    assert_eq!(shown(&document), (Some(color(BOUND)), marked));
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
    document.model.appearance_bindings.clear();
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
    let marked = Some(id("arrangement", 5));
    document.model.appearance_bindings.push(current);
    assert_eq!(shown(&document), (Some(color(BOUND)), marked.clone()));
    document.model.appearance_bindings = vec![other];
    assert_eq!(shown(&document), (None, marked));
}
