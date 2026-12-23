// SPDX-License-Identifier: Apache-2.0
//! The appearance that a body keeps beside the appearance records of its
//! faces and features.

use cadmpeg_ir::appearance::AppearanceTarget;
use cadmpeg_test_support::EditableDecodeResult;

use super::decode;
use crate::records::presentation::{APPEARANCE_LIBRARY_ID, PHYSICAL_MATERIAL_LIBRARY_ID};
use crate::test_support::appearance_fixture::{
    f3d_with_appearance_record, f3d_with_body_libraries, f3d_with_material_appearance,
    f3d_with_painted_face, f3d_with_unnamed_body, MaterialAppearance, UnnamedBody, BODY_VISUAL,
    EARLIER_BODY_PRESENTATION, FEATURE_APPEARANCE,
};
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
    // The appearance of the body is settled for versions 15, 16, 18, and 19,
    // and the default colour of the face entry for 18 and 19.
    for (version, assumed) in [
        (13, 2),
        (15, 1),
        (16, 1),
        (17, 2),
        (18, 0),
        (19, 0),
        (20, 2),
    ] {
        let bytes = f3d_with_painted_face(&synthetic_geometry_smbh(), OTHER_VISUAL, version);
        let result = decode(bytes.clone());
        assert_eq!(count_losses(&result, ASSUMED), assumed, "version {version}");
        assert_eq!(body_visuals(bytes), [BODY_VISUAL], "version {version}");
    }
}

#[test]
fn a_feature_appearance_leaves_the_appearance_of_the_body() {
    let bytes =
        f3d_with_appearance_record(&synthetic_geometry_smbh(), FEATURE_APPEARANCE, OTHER_VISUAL);
    assert_eq!(body_visuals(bytes), [BODY_VISUAL]);
}

fn count_losses(result: &EditableDecodeResult, code: &str) -> usize {
    let losses = &result.report().losses;
    losses
        .iter()
        .filter(|loss| loss.code.local_code() == code)
        .count()
}

/// The visual tokens of the body bindings, the number of losses for a body
/// whose record stores a visual token that the body does not state, and that
/// of the losses for an assumed meaning of the record.
fn material_appearance(stated: MaterialAppearance) -> (Vec<String>, usize, usize) {
    body_appearance(f3d_with_material_appearance(
        &synthetic_geometry_smbh(),
        stated,
    ))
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
fn an_earlier_body_record_states_the_appearance_of_the_material() {
    for (version, assumed) in [(15, 0), (16, 0), (17, 1), (18, 0), (20, 1)] {
        let stated = MaterialAppearance {
            names_body: true,
            asset: true,
            version,
        };
        let bound = vec![BODY_VISUAL.to_owned()];
        assert_eq!(
            material_appearance(stated),
            (bound, 0, assumed),
            "version {version}"
        );
    }
}

#[test]
fn an_unread_appearance_of_a_body_charges_a_loss() {
    for names_body in [false, true] {
        let stated = MaterialAppearance {
            names_body,
            asset: false,
            version: 18,
        };
        assert_eq!(material_appearance(stated), (Vec::new(), 1, 0));
    }
}

fn unnamed_body(stated: UnnamedBody<'_>) -> (Vec<String>, usize, usize) {
    body_appearance(f3d_with_unnamed_body(&synthetic_geometry_smbh(), stated))
}

/// The body-map pair with the index of the record names the body when no
/// browser node has the GUID of the record.
#[test]
fn a_body_record_without_a_browser_node_states_the_appearance_of_its_body() {
    let bound = || vec![BODY_VISUAL.to_owned()];
    for library in [APPEARANCE_LIBRARY_ID, PHYSICAL_MATERIAL_LIBRARY_ID] {
        for (version, expected) in [
            (15, (bound(), 0, 0)),
            (17, (bound(), 0, 1)),
            (18, (bound(), 0, 0)),
            (20, (Vec::new(), 1, 0)),
        ] {
            let stated = UnnamedBody {
                library,
                version,
                nodes: &[],
                other: None,
            };
            assert_eq!(unnamed_body(stated), expected, "{library} {version}");
        }
    }
}

/// A browser node with the GUID of the record names another body, and several
/// such nodes name no single one.
#[test]
fn a_body_record_with_the_browser_node_of_another_body_states_no_appearance() {
    for library in [APPEARANCE_LIBRARY_ID, PHYSICAL_MATERIAL_LIBRARY_ID] {
        for nodes in [&[1][..], &[1, 2]] {
            let stated = UnnamedBody {
                library,
                version: 18,
                nodes,
                other: None,
            };
            assert_eq!(unnamed_body(stated), (Vec::new(), 1, 0), "{nodes:?}");
        }
    }
}

#[test]
fn a_record_that_names_the_body_precedes_one_without_a_browser_node() {
    let stated = UnnamedBody {
        library: APPEARANCE_LIBRARY_ID,
        version: 18,
        nodes: &[],
        other: Some(OTHER_VISUAL),
    };
    let bytes = f3d_with_unnamed_body(&synthetic_geometry_smbh(), stated);
    let result = decode(bytes.clone());
    assert_eq!(
        body_appearance(bytes),
        (vec![OTHER_VISUAL.to_owned()], 0, 0)
    );
    for (code, charged) in [
        ("material.body-appearance-owner-assumed", 1),
        ("appearance.body-override-superseded", 0),
    ] {
        assert_eq!(count_losses(&result, code), charged, "{code}");
    }
}

/// The library of the physical material does not change what the library after
/// the visual token states. A visual token of a user library is not read.
#[test]
fn a_body_reads_its_appearance_beside_a_material_of_a_user_library() {
    const USER: &str = "9A127FB1-0000-4000-8000-000000000000";
    let bound = (vec![BODY_VISUAL.to_owned()], 0, 0);
    let unread = (Vec::new(), 1, 0);
    let numbered = "PrismMaterial-018";
    // A user library can store a name in place of a numbered token.
    let named = "Acrylic black mat";
    for (physical, visual, expected) in [
        ((USER, numbered), APPEARANCE_LIBRARY_ID, &bound),
        ((USER, named), APPEARANCE_LIBRARY_ID, &bound),
        ((PHYSICAL_MATERIAL_LIBRARY_ID, numbered), USER, &unread),
        ((USER, numbered), USER, &unread),
        ((USER, named), USER, &unread),
    ] {
        let bytes = f3d_with_body_libraries(&synthetic_geometry_smbh(), physical, visual);
        assert_eq!(&body_appearance(bytes), expected, "{physical:?} {visual}");
    }
}

/// The record of another body can name a body through its browser node. That
/// the body shows the appearance is assumed, unless its own record gives it.
#[test]
fn an_appearance_from_the_record_of_another_body_charges_the_assumption() {
    for (visual, assumed) in [(OTHER_VISUAL, 1), (BODY_VISUAL, 0)] {
        let bytes = f3d_with_appearance_record(
            &synthetic_geometry_smbh(),
            EARLIER_BODY_PRESENTATION,
            visual,
        );
        let owners = count_losses(
            &decode(bytes.clone()),
            "material.body-appearance-owner-assumed",
        );
        assert_eq!(owners, assumed, "{visual}");
        assert_eq!(body_appearance(bytes).0, [visual]);
    }
}
