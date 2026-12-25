// SPDX-License-Identifier: Apache-2.0
//! The body instances that show an appearance set on an occurrence.
//!
//! The design places module `200` twice, at `401` and `404`, and the module
//! places component `300`, which holds the body, twice, at `402` and `403`.

use cadmpeg_ir::appearance::{AppearancePrecedence, AppearanceTarget};
use cadmpeg_ir::design::selection::StepRef;
use cadmpeg_test_support::EditableDecodeResult;

use super::decode;
use crate::records::presentation::PHYSICAL_MATERIAL_LIBRARY_ID;
use crate::test_support::occurrence_appearance_fixture::{
    f3d_with_occurrence_appearances, BodyRecord, Record, StoredPath,
};

const RED: &str = "11111111-2222-3333-4444-555555555555";
const BLUE: &str = "00000000-2222-3333-4444-555555555555";
/// The library of an appearance that a user stores.
const USER_LIBRARY: &str = "9A127FB1-0000-4000-8000-000000000000";
const NATIVE: &str = "appearance.occurrence-appearance-native";
const ASSUMED: &str = "appearance.occurrence-appearance-assumed";

fn design(own: Option<BodyRecord>, appearances: &[Record]) -> EditableDecodeResult {
    let result = decode(f3d_with_occurrence_appearances(own, appearances));
    let validation = cadmpeg_ir::validate_neutral(result.ir()).expect("validate the design");
    assert!(validation.is_ok(), "{validation:#?}");
    result
}

/// Each binding of the body: the last characters of the occurrence keys of
/// its path, and its visual token.
fn bound(result: &EditableDecodeResult) -> Vec<(Vec<String>, String)> {
    let model = &result.ir().model;
    let mut bound = model
        .appearance_bindings
        .iter()
        .map(|binding| {
            assert!(matches!(binding.target.entity, AppearanceTarget::Body(_)));
            assert_eq!(
                binding.precedence,
                binding
                    .target
                    .path
                    .as_ref()
                    .map(|_| AppearancePrecedence::Nearest)
            );
            let path = binding.target.path.iter().flat_map(|path| &path.0);
            let path = path
                .map(|step| {
                    let StepRef::Occurrence(id) = &step.occurrence else {
                        panic!("an occurrence of the document")
                    };
                    let id = id.as_str();
                    id[id.len() - 3..].to_owned()
                })
                .collect();
            let visual = model
                .appearances
                .iter()
                .find(|appearance| appearance.id == binding.appearance)
                .and_then(|appearance| appearance.visual_guid.clone())
                .expect("a bound appearance with a visual token");
            (path, visual)
        })
        .collect::<Vec<_>>();
    bound.sort();
    bound
}

fn at(path: &[&str], visual: &str) -> (Vec<String>, String) {
    (
        path.iter().map(|&step| step.to_owned()).collect(),
        visual.to_owned(),
    )
}

fn count_losses(result: &EditableDecodeResult, code: &str) -> usize {
    let losses = &result.report().losses;
    losses
        .iter()
        .filter(|loss| loss.code.local_code() == code)
        .count()
}

fn native_losses(result: &EditableDecodeResult) -> usize {
    count_losses(result, NATIVE)
}

#[test]
fn an_occurrence_appearance_applies_to_its_instance() {
    for stored in [
        StoredPath::References,
        StoredPath::ReferencesAndNumbers,
        StoredPath::Numbers,
    ] {
        let result = design(None, &[Record::set(&[401, 402], RED).stored(stored)]);
        assert_eq!(bound(&result), [at(&["401", "402"], RED)]);
        assert_eq!(result.ir().geometry.bodies[0].color, None);
        let shared = crate::loss::F3dLossCode::InstanceReferenceShared.kind();
        let losses = &result.report().losses;
        assert!(losses.iter().all(|loss| loss.code != shared));
        assert_eq!(native_losses(&result), 0);
        assert_eq!(count_losses(&result, ASSUMED), 0);
    }
}

/// The root component is above every occurrence. Its record names it, with or
/// without its instance record.
#[test]
fn an_appearance_of_the_root_component_reaches_every_instance() {
    for beside in [None, Some(400)] {
        let root = Record {
            component: 100,
            beside,
            ..Record::set(&[], RED)
        };
        let result = design(None, std::slice::from_ref(&root));
        assert_eq!(bound(&result), [at(&[], RED)]);
        assert_eq!(native_losses(&result), 0);
        assert_eq!(count_losses(&result, ASSUMED), 0);

        let result = design(None, &[root, Record::set(&[401], BLUE)]);
        assert_eq!(
            bound(&result),
            [
                at(&["401", "402"], BLUE),
                at(&["401", "403"], BLUE),
                at(&["404", "402"], RED),
                at(&["404", "403"], RED),
            ]
        );
        assert_eq!(native_losses(&result), 0);
        assert_eq!(count_losses(&result, ASSUMED), 1);
    }
}

#[test]
fn the_nearest_occurrence_gives_the_appearance() {
    let outer = Record::set(&[401], BLUE);
    let inner = Record::set(&[401, 403], RED);
    for records in [[outer.clone(), inner.clone()], [inner, outer]] {
        let result = design(None, &records);
        assert_eq!(
            bound(&result),
            [at(&["401", "402"], BLUE), at(&["401", "403"], RED)]
        );
        assert_eq!(native_losses(&result), 0);
    }
}

/// The physical-material library id does not say whether the appearance of a
/// body is that of its material or set on it.
#[test]
fn a_body_with_an_appearance_of_the_material_library_charges_the_assumption() {
    // A user library can store a name in place of a numbered material.
    for material in ["PrismMaterial-018", "Acrylic black mat"] {
        let own = BodyRecord {
            material,
            visual: BLUE,
            library: PHYSICAL_MATERIAL_LIBRARY_ID,
        };
        let result = design(Some(own), &[Record::set(&[401], RED)]);
        let shown = [at(&["401", "402"], RED), at(&["401", "403"], RED)];
        assert_eq!(bound(&result), shown, "{material}");
        assert_eq!(count_losses(&result, ASSUMED), 1, "{material}");
        assert_eq!(native_losses(&result), 0, "{material}");
    }
}

#[test]
fn an_unread_occurrence_appearance_charges_a_loss() {
    let set = Record::set(&[401], RED);
    let unread = [
        // An appearance of a component that is not the root component.
        Record::set(&[], RED),
        Record {
            library: USER_LIBRARY,
            ..set.clone()
        },
        // A member that is neither an occurrence nor a component.
        Record {
            component: 900,
            ..set.clone()
        },
        // Occurrences that form no path.
        Record::set(&[401, 404], RED),
        Record::set(&[401, 404], RED).stored(StoredPath::Numbers),
        // No occurrence of the design.
        Record::set(&[409], RED),
    ];
    for record in unread {
        let result = design(None, &[record]);
        assert!(bound(&result).is_empty());
        assert_eq!(native_losses(&result), 1);
    }
}
