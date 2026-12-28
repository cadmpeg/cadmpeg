// SPDX-License-Identifier: Apache-2.0
//! Material assignments whose visual token has no decoded appearance.
//!
//! The assignment gives an appearance with the identifiers of the token and no
//! look. A face or an occurrence with the token charges a loss, and the
//! appearance hides no decoded one.

use cadmpeg_ir::appearance::AppearanceTarget;
use cadmpeg_test_support::appearance::shown_color;
use cadmpeg_test_support::EditableDecodeResult;

use super::decode;
use crate::test_support::appearance_fixture::{FaceEntry, FACE_GUID};
use crate::test_support::component_design::BodyMapForm;
use crate::test_support::occurrence_appearance_fixture::{
    f3d_with_occurrence_appearances_and_assets, BodyRecord, BodyRecordForm, Record,
};
use crate::test_support::smbh_geometry_fixture::synthetic_geometry_with_face_material_smbh;
use cadmpeg_f3d_native::records::presentation::APPEARANCE_LIBRARY_ID;

const DECODED: &str = "11111111-2222-3333-4444-555555555555";
const UNDECODED: &str = "00000000-2222-3333-4444-555555555555";
const MAPS: [BodyMapForm; 2] = [BodyMapForm::Modern, BodyMapForm::Snapshot];

/// The assignment of [`UNDECODED`] to the body.
const ASSIGNED: BodyRecord = BodyRecord {
    material: "PrismMaterial-018",
    visual: UNDECODED,
    library: APPEARANCE_LIBRARY_ID,
    form: BodyRecordForm::Named,
};

fn design(
    map: BodyMapForm,
    faces: &[FaceEntry],
    occurrences: &[Record],
    assets: &[&str],
) -> EditableDecodeResult {
    decode(f3d_with_occurrence_appearances_and_assets(
        map,
        Some((ASSIGNED, faces)),
        occurrences,
        assets,
        &synthetic_geometry_with_face_material_smbh(FACE_GUID),
    ))
}

fn losses(result: &EditableDecodeResult, code: &str) -> usize {
    let losses = result.report().losses.iter();
    losses.filter(|loss| loss.code.local_code() == code).count()
}

fn face_tokens(result: &EditableDecodeResult) -> Vec<Option<&str>> {
    let model = &result.ir().model;
    model
        .appearance_bindings
        .iter()
        .filter(|binding| matches!(binding.target.entity, AppearanceTarget::Face(_)))
        .map(|binding| {
            let mut appearances = model.appearances.iter();
            appearances
                .find(|appearance| appearance.id == binding.appearance)
                .and_then(|appearance| appearance.visual_guid.as_deref())
        })
        .collect()
}

/// Both occurrences of the module that holds the body show one colour, so the
/// body shows it in each instance.
#[test]
fn a_face_with_an_undecoded_token_shows_the_colour_of_its_body() {
    let everywhere = [Record::set(&[401], DECODED), Record::set(&[404], DECODED)];
    let one = [Record::set(&[401], DECODED)];
    for (occurrences, whole) in [(&everywhere[..], true), (&one[..], false)] {
        let result = design(
            BodyMapForm::Snapshot,
            &[FaceEntry::new(UNDECODED)],
            occurrences,
            &[DECODED],
        );
        assert_eq!(losses(&result, "material.face-appearance-unresolved"), 1);
        assert!(face_tokens(&result).is_empty(), "{whole}");
        let face = &result.ir().geometry.faces[0].id;
        assert_eq!(shown_color(result.ir(), face).is_some(), whole);
    }
}

#[test]
fn a_face_with_an_undecoded_token_keeps_its_identifiers_where_they_hide_no_colour() {
    let painted = FaceEntry {
        form: 1,
        selector: "PrismOpaque",
        color: [0.1, 0.2, 0.3],
        ..FaceEntry::new(UNDECODED)
    };
    let everywhere = [Record::set(&[401], DECODED), Record::set(&[404], DECODED)];
    for (map, face, occurrences) in [
        (BodyMapForm::Modern, FaceEntry::new(UNDECODED), &[][..]),
        (BodyMapForm::Snapshot, FaceEntry::new(UNDECODED), &[][..]),
        (BodyMapForm::Modern, FaceEntry::new(UNDECODED), &everywhere),
        (BodyMapForm::Snapshot, painted, &everywhere),
    ] {
        let result = design(map, &[face], occurrences, &[DECODED]);
        assert_eq!(face_tokens(&result), [Some(UNDECODED)], "{map:?}");
        assert_eq!(losses(&result, "material.face-appearance-unresolved"), 1);
    }
}

#[test]
fn an_occurrence_with_the_undecoded_token_of_its_body_is_native() {
    for map in MAPS {
        let result = design(map, &[], &[Record::set(&[401], UNDECODED)], &[]);
        let native = losses(&result, "appearance.occurrence-appearance-native");
        assert_eq!(native, 1, "{map:?}");
        let assumed = losses(&result, "appearance.occurrence-appearance-assumed");
        assert_eq!(assumed, 0, "{map:?}");
        let model = &result.ir().model;
        let [identifiers] = model.appearances.as_slice() else {
            panic!("the identifiers of the token alone")
        };
        assert_eq!(identifiers.visual_guid.as_deref(), Some(UNDECODED));
        assert!(!model.appearance_bindings.is_empty(), "{map:?}");
    }
}

#[test]
fn a_design_without_geometry_counts_no_undecoded_appearance() {
    for (assets, counted) in [(&[][..], None), (&[DECODED][..], Some("1 Protein"))] {
        for map in MAPS {
            let result = decode(f3d_with_occurrence_appearances_and_assets(
                map,
                Some((ASSIGNED, &[])),
                &[],
                assets,
                &[0; 64],
            ));
            assert!(result.ir().geometry.bodies.is_empty());
            let mut losses = result.report().losses.iter();
            let loss = losses
                .find(|loss| loss.code.local_code() == "material.not-transferred")
                .expect("the materials are not transferred");
            assert_eq!(
                loss.message.contains("were decoded"),
                counted.is_some(),
                "{}",
                loss.message
            );
            assert!(loss.message.starts_with(counted.unwrap_or("Materials")));
        }
    }
}
