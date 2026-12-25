// SPDX-License-Identifier: Apache-2.0
//! The appearance that a body keeps beside the appearance records of its
//! faces and features.

use cadmpeg_ir::appearance::AppearanceTarget;
use cadmpeg_test_support::EditableDecodeResult;

use super::decode;
use crate::records::presentation::{APPEARANCE_LIBRARY_ID, PHYSICAL_MATERIAL_LIBRARY_ID};
use crate::test_support::appearance_fixture::{
    f3d_with_appearance_record_and_assets, f3d_with_body_entry, f3d_with_body_visual,
    f3d_with_body_visual_and_assets, f3d_with_painted_face, FaceEntry, BODY_VISUAL,
    EARLIER_BODY_PRESENTATION,
};
use crate::test_support::push_reference_u64;
use crate::test_support::smbh_geometry_fixture::synthetic_geometry_smbh;

const OTHER_VISUAL: &str = "00000000-2222-3333-4444-555555555555";
const ASSUMED: &str = "material.body-presentation-version-assumed";

/// The visual tokens of the appearances that `bytes` binds to bodies.
fn body_visuals(bytes: Vec<u8>) -> Vec<String> {
    let result = decode(bytes);
    let model = &result.ir().model;
    let visual = |token: &str| {
        model
            .appearances
            .iter()
            .any(|appearance| appearance.visual_guid.as_deref() == Some(token))
    };
    assert!(visual(BODY_VISUAL) && visual(OTHER_VISUAL));
    model
        .appearance_bindings
        .iter()
        .filter(|binding| matches!(binding.target.entity, AppearanceTarget::Body(_)))
        .map(|binding| {
            model
                .appearances
                .iter()
                .find(|appearance| appearance.id == binding.appearance)
                .and_then(|appearance| appearance.visual_guid.clone())
                .expect("a bound appearance with a visual token")
        })
        .collect()
}

#[test]
fn a_painted_face_leaves_the_appearance_of_its_body() {
    // The appearance of the body is settled for versions 15, 16, 18, and 19.
    // The face entry states that it has no colour of its own.
    for (version, assumed) in [
        (13, 1),
        (15, 0),
        (16, 0),
        (17, 1),
        (18, 0),
        (19, 0),
        (20, 1),
    ] {
        let bytes = f3d_with_painted_face(
            &synthetic_geometry_smbh(),
            &FaceEntry::new(OTHER_VISUAL),
            version,
        );
        let result = decode(bytes.clone());
        assert_eq!(count_losses(&result, ASSUMED), assumed, "version {version}");
        assert_eq!(body_visuals(bytes), [BODY_VISUAL], "version {version}");
    }
}

fn count_losses(result: &EditableDecodeResult, code: &str) -> usize {
    let losses = &result.report().losses;
    losses
        .iter()
        .filter(|loss| loss.code.local_code() == code)
        .count()
}

fn body_appearance(bytes: Vec<u8>) -> (Vec<String>, usize, usize) {
    let result = decode(bytes);
    let unread = count_losses(&result, "material.body-appearance-unread");
    let assumed = count_losses(&result, ASSUMED);
    let model = &result.ir().model;
    let bound = model
        .appearance_bindings
        .iter()
        .filter(|binding| matches!(binding.target.entity, AppearanceTarget::Body(_)))
        .filter_map(|binding| {
            let mut appearances = model.appearances.iter();
            appearances
                .find(|appearance| appearance.id == binding.appearance)?
                .visual_guid
                .clone()
        })
        .collect();
    (bound, unread, assumed)
}

#[test]
fn a_body_entry_that_leads_to_the_end_of_its_record_states_the_appearance_of_the_body() {
    /// The Body container of the generated design, and a record of another type.
    const CONTAINER: u64 = 7;
    const SCENE_NODE: u64 = 986;
    let after_flag = |container: u64| {
        let mut tail = vec![1, 0, 0, 0, 0];
        push_reference_u64(&mut tail, container);
        tail
    };
    let after_reference = |container: u64| {
        let mut tail = vec![0];
        push_reference_u64(&mut tail, container);
        tail
    };
    let longer = [after_flag(CONTAINER), vec![0]].concat();
    for (version, tail, assumed) in [
        (10, after_reference(CONTAINER), 0),
        (12, after_reference(CONTAINER), 0),
        (15, after_flag(CONTAINER), 0),
        (17, after_flag(CONTAINER), 0),
        (19, after_flag(CONTAINER), 0),
        // The members of another version.
        (12, after_flag(CONTAINER), 1),
        (17, after_reference(CONTAINER), 1),
        (17, after_flag(SCENE_NODE), 1),
        (17, longer, 1),
        (17, Vec::new(), 1),
        (20, after_flag(CONTAINER), 1),
    ] {
        for library in [APPEARANCE_LIBRARY_ID, PHYSICAL_MATERIAL_LIBRARY_ID] {
            let bytes = f3d_with_body_entry(&synthetic_geometry_smbh(), version, library, &tail);
            assert_eq!(
                body_appearance(bytes),
                (vec![BODY_VISUAL.to_owned()], 0, assumed),
                "version {version}, {} bytes, {library}",
                tail.len()
            );
        }
        // The library of another entry has no settled meaning.
        for library in [
            "9A127FB1-0000-4000-8000-000000000000",
            "user/a/library.adsklib",
        ] {
            let bytes = f3d_with_body_entry(&synthetic_geometry_smbh(), version, library, &tail);
            let expected = if assumed == 0 {
                (vec![BODY_VISUAL.to_owned()], 0, 0)
            } else {
                (Vec::new(), 1, 0)
            };
            assert_eq!(
                body_appearance(bytes),
                expected,
                "version {version}, {} bytes, {library}",
                tail.len()
            );
        }
    }
}

/// A token of 25 suffixes has more than 256 code units.
#[test]
fn a_body_reads_a_visual_token_of_every_length() {
    for library in [APPEARANCE_LIBRARY_ID, PHYSICAL_MATERIAL_LIBRARY_ID] {
        for suffixes in [0, 1, 24, 25, 250] {
            let visual = format!("{BODY_VISUAL}{}", "_Post2015".repeat(suffixes));
            let bytes = f3d_with_body_visual(&synthetic_geometry_smbh(), &visual, library);
            assert_eq!(
                body_appearance(bytes),
                (vec![visual], 0, 0),
                "{suffixes} suffixes, {library}"
            );
        }
    }
}

const LOWER: &str = "abcdef01-2222-3333-4444-555555555555";
const UPPER: &str = "ABCDEF01-2222-3333-4444-555555555555";
/// The letter case of neither [`LOWER`] nor [`UPPER`].
const MIXED: &str = "Abcdef01-2222-3333-4444-555555555555";
const RED: [f64; 4] = [0.75, 0.25, 0.25, 1.0];
const BLUE: [f64; 4] = [0.25, 0.25, 0.75, 1.0];

/// The colours of the appearances bound to bodies, the number of losses for an
/// appearance that a body does not state, and that of the losses for an
/// assumed choice of one of several appearances.
fn shown_colors(bytes: Vec<u8>) -> (Vec<Option<f64>>, usize, usize) {
    let result = decode(bytes);
    let unread = count_losses(&result, "material.body-appearance-unread");
    let assumed = count_losses(&result, "appearance.visual-token-assumed");
    let model = &result.ir().model;
    let bindings = model.appearance_bindings.iter();
    let reds = bindings
        .filter(|binding| matches!(binding.target.entity, AppearanceTarget::Body(_)))
        .map(|binding| {
            let mut appearances = model.appearances.iter();
            appearances
                .find(|appearance| appearance.id == binding.appearance)
                .and_then(|appearance| appearance.base_color)
                .map(cadmpeg_ir::topology::Color::r)
        })
        .collect();
    (reds, unread, assumed)
}

/// Several appearances whose tokens differ in letter case yield to the one
/// with the letter case of the record, and then to the first one when all show
/// the same. Others select none, and a loss says so.
#[test]
fn a_body_whose_visual_token_several_appearances_have_takes_one_or_charges_a_loss() {
    for library in [APPEARANCE_LIBRARY_ID, PHYSICAL_MATERIAL_LIBRARY_ID] {
        for suffixes in [0, 25] {
            let token = |guid: &str| format!("{guid}{}", "_Post2015".repeat(suffixes));
            let (lower, upper) = (token(LOWER), token(UPPER));
            for (visual, other_color, expected) in [
                (LOWER, BLUE, (vec![Some(RED[0])], 0, 1)),
                (UPPER, BLUE, (vec![Some(BLUE[0])], 0, 1)),
                (MIXED, BLUE, (Vec::new(), 1, 0)),
                (MIXED, RED, (vec![Some(RED[0])], 0, 1)),
            ] {
                let bytes = f3d_with_body_visual_and_assets(
                    &synthetic_geometry_smbh(),
                    &token(visual),
                    library,
                    &[(&lower, RED), (&upper, other_color)],
                );
                assert_eq!(
                    shown_colors(bytes),
                    expected,
                    "{suffixes} suffixes, {library}, {visual}, {other_color:?}"
                );
            }
        }
    }
}

/// A second record gives the body an appearance beside that of its own record.
/// The body keeps its own when the token of the second one selects none, and
/// a loss names the appearance that it does not take.
#[test]
fn a_second_appearance_that_several_assets_have_is_not_dropped_silently() {
    const OWN: [f64; 4] = [0.5, 0.5, 0.5, 1.0];
    for (visual, other_color, expected) in [
        (MIXED, BLUE, (vec![Some(OWN[0])], 1, 0)),
        (MIXED, RED, (vec![Some(RED[0])], 0, 1)),
        (LOWER, BLUE, (vec![Some(RED[0])], 0, 1)),
        (UPPER, BLUE, (vec![Some(BLUE[0])], 0, 1)),
    ] {
        let bytes = f3d_with_appearance_record_and_assets(
            &synthetic_geometry_smbh(),
            EARLIER_BODY_PRESENTATION,
            visual,
            &[(BODY_VISUAL, OWN), (LOWER, RED), (UPPER, other_color)],
        );
        assert_eq!(shown_colors(bytes), expected, "{visual}, {other_color:?}");
    }
}
