// SPDX-License-Identifier: Apache-2.0
//! The grounding that a design states for its component occurrences.

use std::collections::BTreeMap;

use cadmpeg_ir::ids::ProductDefinitionId;

use crate::records::feature::assembly_features::DesignComponentOccurrence;
use crate::test_support::assembly_fixture::{f3d_with_identity_xrefs, f3z_archive, XREF_ROLE};
use crate::test_support::body_map_fixture::f3d_with_breps_and_design;
use crate::test_support::empty_attribute_occurrences::{
    grounded_local_component_design, Grounding,
};
use crate::test_support::native_fixture::f3d_native;

const NEW_COMPONENT: &str = "54F9ACE8-B5B8-4A6E-B582-64F629511DE4";
const PIN_LOSS: &str = "f3d/assembly.occurrence-pin-native";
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
    });
    assert_eq!(
        stated,
        BTreeMap::from([(401, Some(true)), (402, None), (403, None), (404, None)])
    );
    assert_eq!(losses.iter().filter(|code| *code == PIN_LOSS).count(), 1);
}

/// A pin fixes an occurrence of its own document, so the other members of an
/// archive keep their stated grounding.
#[test]
fn a_pin_leaves_the_occurrences_of_another_archive_member_stated() {
    let free = document(Grounding {
        to_parent: &[402],
        item_type: NEW_COMPONENT,
    });
    let pinned = document(Grounding {
        to_parent: &[401],
        item_type: PIN,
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
/// the first prefix byte of a leading-flag frame, and a pin leaves it.
#[test]
fn a_leading_flag_occurrence_of_a_save_states_its_grounding() {
    for (bytes, expected, pin_losses) in [
        (
            &include_bytes!("../../../../corpus/f3d/occurrence_ground_default.f3d")[..],
            [Some(true), Some(false)],
            0,
        ),
        (
            &include_bytes!("../../../../corpus/f3d/occurrence_ground_first_off.f3d")[..],
            [Some(false), Some(false)],
            0,
        ),
        (
            &include_bytes!("../../../../corpus/f3d/occurrence_ground_second_on.f3d")[..],
            [Some(true), Some(true)],
            0,
        ),
        (
            &include_bytes!("../../../../corpus/f3d/occurrence_ground_pinned.f3d")[..],
            [Some(true), None],
            1,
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
        let losses = result.report().losses.iter();
        assert_eq!(
            losses
                .filter(|loss| loss.code.to_string() == PIN_LOSS)
                .count(),
            pin_losses
        );
    }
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
