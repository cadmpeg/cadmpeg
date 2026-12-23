// SPDX-License-Identifier: Apache-2.0
//! The grounding that a design states for its component occurrences.

use std::collections::BTreeMap;

use cadmpeg_ir::design::feature::{FeatureOperation, TimelineMarker};
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::selection::{Anchor, PickContext, PickTarget, Picks, StepRef};
use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::CadIr;

use crate::records::feature::assembly_features::DesignComponentOccurrence;
use crate::test_support::assembly_fixture::{f3d_with_identity_xrefs, f3z_archive, XREF_ROLE};
use crate::test_support::body_map_fixture::f3d_with_breps_and_design;
use crate::test_support::empty_attribute_occurrences::{
    grounded_local_component_design, Grounding,
};
use crate::test_support::native_fixture::f3d_native;
use crate::test_support::occurrence_pin::{
    f3d_with_pin_into_linked_design, Pin, PinState, LINKED_OCCURRENCE_KEY,
};

const NEW_COMPONENT: &str = "54F9ACE8-B5B8-4A6E-B582-64F629511DE4";
const PIN_LOSS: &str = "f3d/assembly.occurrence-pin-native";
const PIN_STATE_LOSS: &str = "f3d/assembly.occurrence-pin-state-assumed";
const PIN_FRAME_LOSS: &str = "f3d/assembly.occurrence-pin-frame-native";
const PIN: &str = "21E03EC1-0E53-406D-A852-6D088D4D1E95";

fn document(state: Grounding) -> Vec<u8> {
    let (bulk, meta) = grounded_local_component_design(state);
    f3d_with_breps_and_design(
        &[(
            "BREP.module.smbh",
            &crate::test_support::smbh_geometry_fixture::synthetic_geometry_smbh(),
        )],
        &bulk,
        &meta,
    )
}

/// The stated grounding of the occurrence of each record 401 to 404, and the
/// loss codes.
fn grounding(state: Grounding) -> (BTreeMap<u32, Option<bool>>, Vec<String>) {
    let result = super::decode(document(state));
    super::assert_valid(&result);
    let ir = result.ir();
    assert_eq!(ir.model.occurrences.len(), 4);
    let [scope] = ir.design.scopes.as_slice() else {
        panic!("one design scope: {:#?}", ir.design.scopes)
    };
    let stated = (401..=404)
        .map(|record| {
            let mut occurrences = ir
                .model
                .occurrences
                .iter()
                .filter(|occurrence| occurrence.id.as_str().contains(&format!("{record:012}")));
            let occurrence = occurrences.next().expect("the occurrence of a record");
            assert!(occurrences.next().is_none(), "one occurrence of {record}");
            let design = scope.occurrences.get(&occurrence.id);
            (record, design.and_then(|design| design.grounded))
        })
        .collect();
    let losses = result
        .report()
        .losses
        .iter()
        .map(|loss| loss.code.to_string())
        .collect();
    (stated, losses)
}

#[test]
fn an_occurrence_states_whether_it_is_grounded_to_its_parent() {
    for to_parent in [&[][..], &[401, 403], &[402], &[401, 402, 403, 404]] {
        let (stated, losses) = grounding(Grounding {
            to_parent,
            item_type: NEW_COMPONENT,
            pin: None,
        });
        for (record, grounded) in stated {
            assert_eq!(grounded, Some(to_parent.contains(&record)), "{record}");
        }
        assert!(!losses.iter().any(|code| code == PIN_LOSS));
    }
}

/// A pin fixes an occurrence that is not grounded to its parent.
#[test]
fn a_pin_leaves_the_other_occurrences_unstated() {
    let (stated, losses) = grounding(Grounding {
        to_parent: &[401],
        item_type: PIN,
        pin: None,
    });
    assert_eq!(
        stated,
        BTreeMap::from([(401, Some(true)), (402, None), (403, None), (404, None)])
    );
    assert_eq!(losses.iter().filter(|code| *code == PIN_LOSS).count(), 1);
}

/// The occurrence path that the one pin of `ir` states; `None` where it states
/// no occurrence.
fn pinned(ir: &CadIr) -> Option<Vec<StepRef>> {
    let mut pins =
        ir.design
            .features
            .iter()
            .filter_map(|feature| match &feature.definition.operation {
                FeatureOperation::Native {
                    marker: Some(TimelineMarker::Grounding),
                    native_options,
                    ..
                } => Some(native_options),
                _ => None,
            });
    let options = pins.next().expect("the pin");
    assert!(pins.next().is_none(), "one pin");
    let (key, option) = options.iter().next()?;
    assert_eq!(key.as_str(), "f3d:occurrence");
    assert_eq!(options.len(), 1);
    let NativeOption::Selection(selection) = option else {
        panic!("a selection: {option:?}")
    };
    assert_eq!(selection.at, Anchor::Input);
    let Picks::Named(picks) = &selection.picks else {
        panic!("a named pick: {selection:?}")
    };
    let [pick] = picks.as_slice() else {
        panic!("one pick: {picks:?}")
    };
    assert_eq!(pick.target, PickTarget::Component);
    let Some(PickContext::Occurrence(path)) = &pick.context else {
        panic!("an occurrence: {pick:?}")
    };
    Some(path.0.iter().map(|step| step.occurrence.clone()).collect())
}

fn names(step: Option<&StepRef>, record: u32) -> bool {
    let named = |id: &OccurrenceId| id.as_str().contains(&format!("{record:012}"));
    matches!(step, Some(StepRef::Occurrence(id)) if named(id))
}

/// A pin grounds the occurrence it names, in the root component or in another
/// one, and leaves the grounding of the others. Occurrences 401 and 404 place
/// the component that holds 402 and 403.
#[test]
fn a_pin_grounds_the_occurrence_it_names() {
    const FIRST: &[&str] = &["00000000-0000-4000-8001-000000000404"];
    // The first key picks the placement. A path that starts at the nested
    // occurrence states none.
    const IN_401: &[&str] = &[
        "00000000-0000-4000-8001-000000000401",
        "00000000-0000-4000-8001-000000000403",
    ];
    const IN_404: &[&str] = &[
        "00000000-0000-4000-8001-000000000404",
        "00000000-0000-4000-8001-000000000403",
    ];
    const NESTED: &[&str] = &["00000000-0000-4000-8001-000000000403"];
    // An occurrence below another one is grounded in another frame than that
    // of its parent, unless it is grounded to its parent too.
    for (keys, record, steps, to_parent, frame_losses) in [
        (FIRST, 404, &[404][..], &[401][..], 0),
        (IN_401, 403, &[401, 403], &[401], 1),
        (IN_404, 403, &[404, 403], &[401], 1),
        (IN_404, 403, &[404, 403], &[401, 403], 0),
        (NESTED, 403, &[], &[401], 1),
        (NESTED, 403, &[], &[401, 403], 0),
    ] {
        let state = Grounding {
            to_parent,
            item_type: PIN,
            pin: Some(Pin {
                keys,
                state: PinState::Active,
            }),
        };
        let (stated, losses) = grounding(state);
        let expected = (401..=404).map(|at| (at, Some(at == 401 || at == record)));
        assert_eq!(stated, expected.collect::<BTreeMap<_, _>>());
        for loss in [PIN_LOSS, PIN_STATE_LOSS] {
            assert!(!losses.iter().any(|code| code == loss), "{loss}");
        }
        let charged = losses.iter().filter(|code| *code == PIN_FRAME_LOSS);
        assert_eq!(charged.count(), frame_losses, "{keys:?}");
        let result = super::decode(document(state));
        let path = pinned(result.ir()).expect("the pinned occurrence");
        if steps.is_empty() {
            assert!(matches!(path.as_slice(), [StepRef::Native(_)]), "{path:?}");
            continue;
        }
        assert_eq!(path.len(), steps.len(), "{path:?}");
        for (step, record) in path.iter().zip(steps) {
            assert!(names(Some(step), *record), "{path:?}");
        }
    }
}

/// A pin on an occurrence inside a linked design states its target, and the
/// grounding that the linked design states stays. A pin in force is charged.
#[test]
fn a_pin_into_a_linked_design_is_charged() {
    const INNER: &[&str] = &[
        LINKED_OCCURRENCE_KEY,
        "00000000-0000-4000-8001-000000000404",
    ];
    const UNKNOWN: &[&str] = &[
        LINKED_OCCURRENCE_KEY,
        "00000000-0000-4000-8001-000000000777",
    ];
    let linked = document(Grounding {
        to_parent: &[401],
        item_type: NEW_COMPONENT,
        pin: None,
    });
    for (keys, state, charged) in [
        (INNER, PinState::Active, 1),
        (INNER, PinState::Suppressed, 0),
        (UNKNOWN, PinState::Active, 1),
    ] {
        let root = f3d_with_pin_into_linked_design("linked.f3d", Pin { keys, state });
        let archive = f3z_archive("root.f3d", &[("root.f3d", &root), ("linked.f3d", &linked)]);
        let result = super::decode(archive);
        super::assert_valid(&result);
        let ir = result.ir();
        let path = pinned(ir).expect("the pinned occurrence");
        let [StepRef::Occurrence(_), inner] = path.as_slice() else {
            panic!("a path into the linked design: {path:?}")
        };
        if keys == INNER {
            assert!(names(Some(inner), 404), "{path:?}");
        } else {
            assert!(matches!(inner, StepRef::Native(_)), "{path:?}");
        }
        let mut occurrences = ir
            .design
            .scopes
            .iter()
            .flat_map(|scope| &scope.occurrences)
            .filter(|(id, _)| id.as_str().contains("000000000404"));
        let (_, design) = occurrences.next().expect("the occurrence of a record");
        assert_eq!(design.grounded, Some(false));
        assert!(occurrences.next().is_none());
        let losses = result
            .report()
            .losses
            .iter()
            .filter(|loss| loss.code.to_string().contains("occurrence-pin"))
            .collect::<Vec<_>>();
        assert_eq!(losses.len(), charged, "{losses:#?}");
        let pin = ir
            .design
            .features
            .iter()
            .find(|feature| {
                matches!(
                    &feature.definition.operation,
                    FeatureOperation::Native {
                        marker: Some(TimelineMarker::Grounding),
                        ..
                    }
                )
            })
            .expect("the pin");
        for loss in losses {
            assert_eq!(loss.code.to_string(), PIN_LOSS);
            assert!(loss.message.ends_with(pin.id.as_str()), "{}", loss.message);
        }
    }
}

/// A suppressed or rolled-back pin keeps its occurrence and grounds nothing.
#[test]
fn a_pin_that_is_not_in_force_grounds_nothing() {
    for pin_state in [PinState::Suppressed, PinState::RolledBack] {
        let state = Grounding {
            to_parent: &[401],
            item_type: PIN,
            pin: Some(Pin {
                keys: &["00000000-0000-4000-8001-000000000404"],
                state: pin_state,
            }),
        };
        let (stated, losses) = grounding(state);
        let expected = (401..=404).map(|at| (at, Some(at == 401)));
        assert_eq!(stated, expected.collect::<BTreeMap<_, _>>());
        let charged = |loss: &str| losses.iter().filter(|code| *code == loss).count();
        assert_eq!((charged(PIN_LOSS), charged(PIN_STATE_LOSS)), (0, 0));
        let result = super::decode(document(state));
        let path = pinned(result.ir()).expect("the pinned occurrence");
        assert!(names(path.last(), 404), "{path:?}");
    }
}

/// A pin without an item tail is read as one that is in force.
#[test]
fn a_pin_without_a_read_state_is_assumed_in_force() {
    let (stated, losses) = grounding(Grounding {
        to_parent: &[401],
        item_type: PIN,
        pin: Some(Pin {
            keys: &["00000000-0000-4000-8001-000000000404"],
            state: PinState::Unread,
        }),
    });
    let expected = (401..=404).map(|at| (at, Some(at == 401 || at == 404)));
    assert_eq!(stated, expected.collect::<BTreeMap<_, _>>());
    let charged = |loss: &str| losses.iter().filter(|code| *code == loss).count();
    assert_eq!((charged(PIN_LOSS), charged(PIN_STATE_LOSS)), (0, 1));
}

/// The feature of a pin keeps the keys of an occurrence that the document does
/// not hold.
#[test]
fn a_pin_on_an_unknown_occurrence_leaves_the_others_unstated() {
    for keys in [
        &["00000000-0000-4000-8001-000000000777"][..],
        &[
            "00000000-0000-4000-8001-000000000404",
            "00000000-0000-4000-8001-000000000777",
        ],
    ] {
        let state = Grounding {
            to_parent: &[401],
            item_type: PIN,
            pin: Some(Pin {
                keys,
                state: PinState::Active,
            }),
        };
        let (stated, losses) = grounding(state);
        assert_eq!(
            stated,
            BTreeMap::from([(401, Some(true)), (402, None), (403, None), (404, None)])
        );
        assert_eq!(losses.iter().filter(|code| *code == PIN_LOSS).count(), 1);
        let result = super::decode(document(state));
        let path = pinned(result.ir()).expect("the keys of the pin");
        assert_eq!(path.len(), keys.len());
        assert!(path.iter().all(|step| matches!(step, StepRef::Native(_))));
    }
}

/// A pin fixes an occurrence of its own document, so the other members of an
/// archive keep their stated grounding.
#[test]
fn a_pin_leaves_the_occurrences_of_another_archive_member_stated() {
    let free = document(Grounding {
        to_parent: &[402],
        item_type: NEW_COMPONENT,
        pin: None,
    });
    let pinned = document(Grounding {
        to_parent: &[401],
        item_type: PIN,
        pin: None,
    });
    let root = f3d_with_identity_xrefs(
        "assembly-design",
        "root.f3d",
        &[
            ("free.f3d", XREF_ROLE),
            ("pinned.f3d", "aaaabbbb-cccc-dddd-eeee-ffff00002222"),
        ],
    );
    let result = super::decode(f3z_archive(
        "root.f3d",
        &[
            ("root.f3d", &root),
            ("free.f3d", &free),
            ("pinned.f3d", &pinned),
        ],
    ));
    super::assert_valid(&result);
    let ir = result.ir();
    let stated = |member: &str| {
        (401..=404)
            .map(|record| {
                let occurrences = ir
                    .model
                    .occurrences
                    .iter()
                    .map(|occurrence| &occurrence.id)
                    .filter(|id| {
                        id.as_str().starts_with(&format!("f3d:{member}@"))
                            && id.as_str().contains(&format!("{record:012}"))
                    })
                    .collect::<Vec<_>>();
                assert!(
                    !occurrences.is_empty(),
                    "no occurrence of {member} {record}"
                );
                let mut grounded = occurrences
                    .iter()
                    .map(|id| {
                        ir.design
                            .scopes
                            .iter()
                            .find_map(|scope| scope.occurrences.get(*id))
                            .and_then(|design| design.grounded)
                    })
                    .collect::<Vec<_>>();
                grounded.dedup();
                let [grounded] = grounded[..] else {
                    panic!("one grounding of {member} {record}: {grounded:?}")
                };
                (record, grounded)
            })
            .collect::<BTreeMap<_, _>>()
    };
    assert_eq!(
        stated("free.f3d"),
        BTreeMap::from([
            (401, Some(false)),
            (402, Some(true)),
            (403, Some(false)),
            (404, Some(false))
        ])
    );
    assert_eq!(
        stated("pinned.f3d"),
        BTreeMap::from([(401, Some(true)), (402, None), (403, None), (404, None)])
    );
    let losses = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code.to_string() == PIN_LOSS)
        .collect::<Vec<_>>();
    let [loss] = losses[..] else {
        panic!("one pin loss: {losses:#?}")
    };
    assert!(
        loss.message.starts_with("1 pin feature(s)") && loss.message.contains("; 3 occurrence(s)"),
        "{}",
        loss.message
    );
}

/// The saves differ in the grounding of one occurrence. `isGroundToParent` is
/// the first prefix byte of a leading-flag frame. A pin leaves it, and names
/// the occurrence it fixes.
#[test]
fn a_leading_flag_occurrence_of_a_save_states_its_grounding() {
    for (bytes, expected, pin) in [
        (
            &include_bytes!("../../../../corpus/f3d/occurrence_ground_default.f3d")[..],
            [Some(true), Some(false)],
            None,
        ),
        (
            &include_bytes!("../../../../corpus/f3d/occurrence_ground_first_off.f3d")[..],
            [Some(false), Some(false)],
            None,
        ),
        (
            &include_bytes!("../../../../corpus/f3d/occurrence_ground_second_on.f3d")[..],
            [Some(true), Some(true)],
            None,
        ),
        (
            &include_bytes!("../../../../corpus/f3d/occurrence_ground_pinned.f3d")[..],
            [Some(true), Some(false)],
            Some("A"),
        ),
        (
            &include_bytes!("../../../../corpus/f3d/occurrence_ground_pin_suppressed.f3d")[..],
            [Some(false), Some(false)],
            Some("B"),
        ),
    ] {
        let result = super::decode(bytes.to_vec());
        super::assert_valid(&result);
        let ir = result.ir();
        let carriers = f3d_native(ir).design_component_occurrences;
        assert_eq!(carriers.len(), 2);
        assert!(carriers
            .iter()
            .all(DesignComponentOccurrence::is_leading_flag));
        let [scope] = ir.design.scopes.as_slice() else {
            panic!("one design scope: {:#?}", ir.design.scopes)
        };
        let stated = ["A", "B"].map(|component| {
            let definition = ir
                .model
                .product_definitions
                .iter()
                .find(|definition| definition.source_name.as_deref() == Some(component))
                .expect("the component of the save");
            let mut occurrences = ir
                .model
                .occurrences
                .iter()
                .filter(|occurrence| occurrence.prototype == definition.id);
            let occurrence = occurrences.next().expect("the occurrence of the component");
            assert!(
                occurrences.next().is_none(),
                "one occurrence of {component}"
            );
            let design = scope.occurrences.get(&occurrence.id);
            design.and_then(|design| design.grounded)
        });
        assert_eq!(stated, expected);
        if let Some(component) = pin {
            let path = pinned(ir).expect("the pinned occurrence");
            let [StepRef::Occurrence(target)] = path.as_slice() else {
                panic!("an occurrence of the root component: {path:?}")
            };
            let mut occurrences = ir.model.occurrences.iter();
            let target = occurrences.find(|occurrence| occurrence.id == *target);
            let prototype = &target.expect("the pinned occurrence").prototype;
            let mut definitions = ir.model.product_definitions.iter();
            let definition = definitions.find(|definition| definition.id == *prototype);
            assert_eq!(definition.unwrap().source_name.as_deref(), Some(component));
        }
        let mut losses = result
            .report()
            .losses
            .iter()
            .map(|loss| loss.code.to_string());
        assert!(!losses.any(|code| [PIN_LOSS, PIN_STATE_LOSS, PIN_FRAME_LOSS].contains(&&*code)));
    }
}

/// Two pins of a save fix an occurrence of the root component and one inside
/// `S:1`, and another occurrence inside `S:1` is grounded to its parent. The
/// pin inside `S:1` holds against the whole design.
#[test]
fn a_nested_pin_of_a_save_names_the_frame_it_does_not_state() {
    let bytes = include_bytes!("../../../../corpus/f3d/occurrence_ground_pin_nested.f3d");
    let result = super::decode(bytes.to_vec());
    super::assert_valid(&result);
    let ir = result.ir();
    let [scope] = ir.design.scopes.as_slice() else {
        panic!("one design scope: {:#?}", ir.design.scopes)
    };
    let stated = ir
        .model
        .occurrences
        .iter()
        .map(|occurrence| {
            let mut definitions = ir.model.product_definitions.iter();
            let component = definitions
                .find(|definition| definition.id == occurrence.prototype)
                .and_then(|definition| definition.source_name.as_deref())
                .expect("the component of the occurrence");
            let design = scope.occurrences.get(&occurrence.id);
            (component, design.and_then(|design| design.grounded))
        })
        .collect::<BTreeMap<_, _>>();
    assert_eq!(
        stated,
        BTreeMap::from([
            ("A", Some(true)),
            ("P", Some(true)),
            ("Q", Some(true)),
            ("S", Some(false)),
        ])
    );
    let losses = result.report().losses.iter();
    let codes = losses
        .map(|loss| loss.code.to_string())
        .filter(|code| code.contains("occurrence-pin"))
        .collect::<Vec<_>>();
    assert_eq!(codes, [PIN_FRAME_LOSS]);
}

/// `isGroundToParent` is also the first prefix byte of an attributed frame.
/// Fusion grounds the first component and the first component inside it.
#[test]
fn an_attributed_frame_states_the_grounding_of_its_occurrence() {
    let result = super::decode(
        include_bytes!("../../../../corpus/f3d/joint_record_freedom_lanes.f3d").to_vec(),
    );
    super::assert_valid(&result);
    let ir = result.ir();
    let carriers = f3d_native(ir).design_component_occurrences;
    assert!(!carriers
        .iter()
        .any(DesignComponentOccurrence::is_leading_flag));
    let [scope] = ir.design.scopes.as_slice() else {
        panic!("one design scope: {:#?}", ir.design.scopes)
    };
    let inside = |id: &ProductDefinitionId| {
        let definitions = &ir.model.product_definitions;
        let definition = definitions.iter().find(|definition| definition.id == *id);
        &definition.expect("the component").occurrences
    };
    let [outer] = inside(&scope.definition).as_slice() else {
        panic!("one occurrence in the root component")
    };
    let placed = ir
        .model
        .occurrences
        .iter()
        .find(|placed| placed.id == *outer);
    let nested = inside(&placed.expect("the first occurrence").prototype);
    assert_eq!(nested.len(), 10);
    let stated = std::iter::once(outer).chain(nested).map(|id| {
        let design = scope.occurrences.get(id);
        design.and_then(|design| design.grounded)
    });
    let expected = (0..11).map(|at| Some(at < 2));
    assert_eq!(stated.collect::<Vec<_>>(), expected.collect::<Vec<_>>());
}
