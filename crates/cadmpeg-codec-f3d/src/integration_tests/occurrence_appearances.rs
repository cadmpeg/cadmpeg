// SPDX-License-Identifier: Apache-2.0
//! The body instances that show an appearance set on an occurrence.
//!
//! The design places module `200` twice, at `401` and `404`, and the module
//! places component `300`, which holds the body, twice, at `402` and `403`.

use cadmpeg_ir::appearance::AppearanceTarget;
use cadmpeg_ir::design::configuration::AppearancePrecedence;
use cadmpeg_ir::design::selection::StepRef;
use cadmpeg_test_support::EditableDecodeResult;

use super::decode;
use crate::test_support::component_design::BodyMapForm;
use crate::test_support::occurrence_appearance_fixture::{
    f3d_with_occurrence_appearances, BodyRecord, BodyRecordForm, Record, StoredPath,
};
use cadmpeg_f3d_native::records::presentation::{
    APPEARANCE_LIBRARY_ID, PHYSICAL_MATERIAL_LIBRARY_ID,
};

const RED: &str = "11111111-2222-3333-4444-555555555555";
const BLUE: &str = "00000000-2222-3333-4444-555555555555";
const GREEN: &str = "33333333-2222-3333-4444-555555555555";
const USER_LIBRARY: &str = "9A127FB1-0000-4000-8000-000000000000";
const NATIVE: &str = "appearance.occurrence-appearance-native";
const ASSUMED: &str = "appearance.occurrence-appearance-assumed";

fn design(own: Option<BodyRecord>, appearances: &[Record]) -> EditableDecodeResult {
    design_with_body_map(BodyMapForm::Modern, own, appearances)
}

fn design_with_body_map(
    map: BodyMapForm,
    own: Option<BodyRecord>,
    appearances: &[Record],
) -> EditableDecodeResult {
    let result = decode(f3d_with_occurrence_appearances(map, own, appearances));
    let validation =
        cadmpeg_check::validate::validate_neutral(result.ir()).expect("validate the design");
    assert!(validation.is_ok(), "{validation:#?}");
    result
}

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

/// The record of the body names it through the body map that selects it, in
/// each form of the map. Its visual token names a decoded appearance.
#[test]
fn an_appearance_of_a_body_holds_over_that_of_an_occurrence_in_each_body_map_form() {
    // The record of the second occurrence decodes the appearance of the body.
    let appearances = [Record::set(&[401], RED), Record::set(&[404], BLUE)];
    for map in [BodyMapForm::Modern, BodyMapForm::Snapshot] {
        let design = |own| design_with_body_map(map, own, &appearances);
        let shown = [
            at(&["401", "402"], RED),
            at(&["401", "403"], RED),
            at(&["404", "402"], BLUE),
            at(&["404", "403"], BLUE),
        ];
        assert_eq!(bound(&design(None)), shown, "{map:?}");
        let own = design(Some(BodyRecord {
            material: "PrismMaterial-018",
            visual: BLUE,
            library: APPEARANCE_LIBRARY_ID,
            form: BodyRecordForm::Entry,
        }));
        assert_eq!(bound(&own), [at(&[], BLUE)], "{map:?}");
        assert_eq!(count_losses(&own, "material.body-appearance-unread"), 0);
        assert_eq!(count_losses(&own, ASSUMED), 0, "{map:?}");
    }
}

/// No decoded appearance has the visual token of the body. That the record
/// names the body is assumed for the pair of a snapshot map, and the body then
/// shows the appearance of the occurrence.
#[test]
fn an_undecoded_appearance_of_a_body_yields_to_an_occurrence_in_a_snapshot_map_alone() {
    let shown = [at(&["401", "402"], RED), at(&["401", "403"], RED)];
    // Another library id marks an appearance of the body under an assumption.
    for library in [APPEARANCE_LIBRARY_ID, USER_LIBRARY] {
        let design = |map| {
            let own = BodyRecord {
                material: "PrismMaterial-018",
                visual: BLUE,
                library,
                form: BodyRecordForm::Strings,
            };
            design_with_body_map(map, Some(own), &[Record::set(&[401], RED)])
        };
        let snapshot = design(BodyMapForm::Snapshot);
        assert_eq!(bound(&snapshot), shown, "{library}");
        assert_eq!(count_losses(&snapshot, ASSUMED), 1, "{library}");
        let modern = design(BodyMapForm::Modern);
        assert!(bound(&modern).is_empty(), "{library}");
        for result in [&snapshot, &modern] {
            let unread = count_losses(result, "material.body-appearance-unread");
            assert_eq!(unread, 1, "{library}");
        }
    }
}

/// A material assignment without a decoded appearance states the identifiers of
/// its record. That statement is no appearance to hold over an occurrence.
#[test]
fn an_undecoded_assignment_of_a_snapshot_map_yields_to_an_occurrence() {
    let own = BodyRecord {
        material: "PrismMaterial-018",
        visual: BLUE,
        library: APPEARANCE_LIBRARY_ID,
        form: BodyRecordForm::Named,
    };
    let identifiers = at(&[], BLUE);
    let shown = vec![
        identifiers.clone(),
        at(&["401", "402"], RED),
        at(&["401", "403"], RED),
    ];
    for (map, expected, charged) in [
        (BodyMapForm::Snapshot, shown, 1),
        (BodyMapForm::Modern, vec![identifiers], 0),
    ] {
        let result = design_with_body_map(map, Some(own), &[Record::set(&[401], RED)]);
        assert_eq!(bound(&result), expected, "{map:?}");
        assert_eq!(count_losses(&result, ASSUMED), charged, "{map:?}");
        let unread = count_losses(&result, "material.body-appearance-unread");
        assert_eq!(unread, charged, "{map:?}");
    }
}

/// The preset of a material assignment that two different appearances have
/// selects none of them. The assignment then states no appearance to hold over
/// an occurrence, and one loss names it.
#[test]
fn an_assignment_whose_preset_two_appearances_have_yields_to_an_occurrence() {
    let own = BodyRecord {
        material: "PrismMaterial-018",
        visual: BLUE,
        library: APPEARANCE_LIBRARY_ID,
        form: BodyRecordForm::NamedWithPreset,
    };
    let records = [Record::set(&[401], RED), Record::set(&[404], GREEN)];
    let identifiers = at(&[], BLUE);
    let shown = vec![
        identifiers.clone(),
        at(&["401", "402"], RED),
        at(&["401", "403"], RED),
        at(&["404", "402"], GREEN),
        at(&["404", "403"], GREEN),
    ];
    for (map, expected, assumed) in [
        (BodyMapForm::Snapshot, shown, 1),
        (BodyMapForm::Modern, vec![identifiers], 0),
    ] {
        let result = design_with_body_map(map, Some(own), &records);
        assert_eq!(bound(&result), expected, "{map:?}");
        assert_eq!(count_losses(&result, ASSUMED), assumed, "{map:?}");
        let unread = count_losses(&result, "material.body-appearance-unread");
        assert_eq!(unread, 1, "{map:?}");
    }
}

#[test]
fn a_body_with_an_appearance_of_the_material_library_charges_the_assumption() {
    for material in ["PrismMaterial-018", "Acrylic black mat"] {
        for map in [BodyMapForm::Modern, BodyMapForm::Snapshot] {
            let own = BodyRecord {
                material,
                visual: BLUE,
                library: PHYSICAL_MATERIAL_LIBRARY_ID,
                form: BodyRecordForm::Strings,
            };
            let result = design_with_body_map(map, Some(own), &[Record::set(&[401], RED)]);
            let shown = [at(&["401", "402"], RED), at(&["401", "403"], RED)];
            assert_eq!(bound(&result), shown, "{material} {map:?}");
            assert_eq!(count_losses(&result, ASSUMED), 1, "{material} {map:?}");
            assert_eq!(native_losses(&result), 0, "{material} {map:?}");
        }
    }
}

#[test]
fn an_unread_occurrence_appearance_charges_a_loss() {
    let set = Record::set(&[401], RED);
    let unread = [
        Record::set(&[], RED),
        Record {
            library: USER_LIBRARY,
            ..set.clone()
        },
        Record {
            component: 900,
            ..set.clone()
        },
        Record::set(&[401, 404], RED),
        Record::set(&[401, 404], RED).stored(StoredPath::Numbers),
        Record::set(&[409], RED),
    ];
    for record in unread {
        let result = design(None, &[record]);
        assert!(bound(&result).is_empty());
        assert_eq!(native_losses(&result), 1);
    }
}
