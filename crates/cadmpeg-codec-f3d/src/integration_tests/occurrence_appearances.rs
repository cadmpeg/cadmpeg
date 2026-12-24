// SPDX-License-Identifier: Apache-2.0
//! The body instances that show an appearance set on an occurrence.
//!
//! The design places module `200` twice, at `401` and `404`, and the module
//! places component `300`, which holds the body, twice, at `402` and `403`.

use cadmpeg_ir::appearance::{AppearancePrecedence, AppearanceTarget};
use cadmpeg_ir::design::selection::StepRef;
use cadmpeg_test_support::appearance::shown_color;
use cadmpeg_test_support::EditableDecodeResult;

use super::decode;
use crate::records::presentation::{
    APPEARANCE_LIBRARY_ID, MODERN_APPEARANCE_LIBRARY_IDS, PHYSICAL_MATERIAL_LIBRARY_ID,
};
use crate::test_support::component_design::BodyMapForm;
use crate::test_support::occurrence_appearance_fixture::{
    f3d_with_occurrence_appearances, f3d_without_body_with_occurrence_appearance, BodyRecord,
    Record, StoredPath, EXTERNAL_OCCURRENCE,
};

const RED: &str = "11111111-2222-3333-4444-555555555555";
const BLUE: &str = "00000000-2222-3333-4444-555555555555";
/// The library of an appearance that a user stores.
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

/// The path of a record binds its appearance. That an occurrence beside the
/// path has no effect is assumed.
#[test]
fn an_occurrence_beside_the_path_charges_the_assumption() {
    for stored in [StoredPath::References, StoredPath::ReferencesAndNumbers] {
        let record = Record {
            beside: Some(403),
            ..Record::set(&[401, 402], RED).stored(stored)
        };
        let result = design(None, &[record]);
        assert_eq!(bound(&result), [at(&["401", "402"], RED)]);
        assert_eq!(native_losses(&result), 0);
        assert_eq!(count_losses(&result, ASSUMED), 1);
    }
}

/// The members of a record can include the instance record of the root
/// component, which is in no path.
#[test]
fn the_root_instance_among_the_members_has_no_effect() {
    for stored in [
        StoredPath::References,
        StoredPath::ReferencesAndNumbers,
        StoredPath::Numbers,
    ] {
        let record = Record {
            beside: Some(400),
            ..Record::set(&[401, 402], RED).stored(stored)
        };
        let result = design(None, &[record]);
        assert_eq!(bound(&result), [at(&["401", "402"], RED)]);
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

/// That a nearer appearance holds over the one of the root component is
/// assumed, also when the nearer one is not read.
#[test]
fn a_nearer_appearance_than_the_one_of_the_root_component_charges_the_assumption() {
    let root = Record {
        component: 100,
        ..Record::set(&[], RED)
    };
    let own = BodyRecord {
        material: "PrismMaterial-018",
        visual: BLUE,
        library: APPEARANCE_LIBRARY_ID,
        named: false,
    };
    let result = design(Some(own), std::slice::from_ref(&root));
    assert!(bound(&result).iter().all(|(_, visual)| visual != RED));
    assert_eq!(native_losses(&result), 0);
    assert_eq!(count_losses(&result, ASSUMED), 1);

    let unread = Record {
        library: USER_LIBRARY,
        ..Record::set(&[401], BLUE)
    };
    let result = design(None, &[root, unread]);
    assert_eq!(
        bound(&result),
        [at(&["404", "402"], RED), at(&["404", "403"], RED)]
    );
    assert_eq!(native_losses(&result), 1);
    assert_eq!(count_losses(&result, ASSUMED), 1);
}

#[test]
fn a_record_of_another_type_version_charges_the_assumption() {
    for version in [1, 3] {
        let record = Record {
            version,
            ..Record::set(&[401, 402], RED)
        };
        let result = design(None, &[record]);
        assert_eq!(bound(&result), [at(&["401", "402"], RED)]);
        assert_eq!(native_losses(&result), 0);
        assert_eq!(count_losses(&result, ASSUMED), 1);
    }
}

#[test]
fn an_occurrence_appearance_reaches_the_bodies_of_nested_components() {
    let result = design(None, &[Record::set(&[404], RED)]);
    assert_eq!(
        bound(&result),
        [at(&["404", "402"], RED), at(&["404", "403"], RED)]
    );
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

/// A token of 25 suffixes has more than 256 code units.
#[test]
fn a_nearer_appearance_with_a_long_visual_token_hides_the_outer_one() {
    for suffixes in [24, 25, 180] {
        let long: &str = format!("{RED}{}", "_Post2015".repeat(suffixes)).leak();
        let nearer = Record::set(&[401, 402], long);
        let result = design(None, &[Record::set(&[401], BLUE), nearer]);
        assert_eq!(
            bound(&result),
            [at(&["401", "402"], long), at(&["401", "403"], BLUE)],
            "{suffixes} suffixes"
        );
        assert_eq!(native_losses(&result), 0);
    }
}

#[test]
fn a_body_with_one_appearance_in_every_instance_states_it_without_a_path() {
    let result = design(None, &[Record::set(&[401], RED), Record::set(&[404], RED)]);
    assert_eq!(bound(&result), [at(&[], RED)]);
    let ir = result.ir();
    let color = ir.model.appearances[0].base_color;
    assert!(color.is_some());
    assert_eq!(shown_color(ir, &ir.geometry.bodies[0].id), color);
}

#[test]
fn the_appearance_of_a_body_holds_in_every_instance() {
    // That another library id marks an appearance of the body is assumed.
    for (library, assumed) in [
        (APPEARANCE_LIBRARY_ID, 0),
        (MODERN_APPEARANCE_LIBRARY_IDS[0], 1),
        (USER_LIBRARY, 1),
    ] {
        let result = design(
            Some(BodyRecord {
                material: "PrismMaterial-018",
                visual: BLUE,
                library,
                named: false,
            }),
            &[Record::set(&[401], RED)],
        );
        assert!(bound(&result).iter().all(|(_, visual)| visual != RED));
        assert_eq!(native_losses(&result), 0);
        assert_eq!(count_losses(&result, ASSUMED), assumed);
        assert_eq!(count_losses(&result, "material.body-appearance-unread"), 1);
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
            named: false,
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
                named: false,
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
        named: true,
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

/// The physical-material library id does not say whether the appearance of a
/// body is that of its material or set on it.
#[test]
fn a_body_with_an_appearance_of_the_material_library_charges_the_assumption() {
    // A user library can store a name in place of a numbered material.
    for material in ["PrismMaterial-018", "Acrylic black mat"] {
        for map in [BodyMapForm::Modern, BodyMapForm::Snapshot] {
            let own = BodyRecord {
                material,
                visual: BLUE,
                library: PHYSICAL_MATERIAL_LIBRARY_ID,
                named: false,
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
fn an_unread_nearer_appearance_hides_the_outer_one() {
    let nearer = Record {
        library: USER_LIBRARY,
        ..Record::set(&[401, 402], RED)
    };
    let result = design(None, &[Record::set(&[401], BLUE), nearer]);
    assert_eq!(bound(&result), [at(&["401", "403"], BLUE)]);
    assert_eq!(native_losses(&result), 1);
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

/// A design without a body of its own can set an appearance on an occurrence
/// of a component of another document. The charge does not depend on whether
/// the design holds the appearance.
#[test]
fn an_appearance_on_an_external_component_of_a_design_without_a_body_charges_a_loss() {
    for asset in [false, true] {
        for (library, native, assumed) in [
            (APPEARANCE_LIBRARY_ID, 1, 0),
            (PHYSICAL_MATERIAL_LIBRARY_ID, 0, 1),
        ] {
            let record = Record {
                library,
                ..Record::set(&[EXTERNAL_OCCURRENCE], RED)
            };
            let result = decode(f3d_without_body_with_occurrence_appearance(&record, asset));
            assert_eq!(result.ir().model.appearances.len(), usize::from(asset));
            assert!(bound(&result).is_empty());
            assert_eq!(native_losses(&result), native, "{library}, {asset}");
            assert_eq!(
                count_losses(&result, ASSUMED),
                assumed,
                "{library}, {asset}"
            );
        }
    }
}

#[test]
fn an_occurrence_that_shows_the_material_charges_the_assumption() {
    let record = Record {
        library: PHYSICAL_MATERIAL_LIBRARY_ID,
        ..Record::set(&[401], RED)
    };
    let result = design(None, &[record]);
    assert!(bound(&result).is_empty());
    assert_eq!(native_losses(&result), 0);
    assert_eq!(count_losses(&result, ASSUMED), 1);
}
