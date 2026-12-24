// SPDX-License-Identifier: Apache-2.0
//! The appearance that a body keeps beside the appearance records of its
//! faces and features.

use cadmpeg_ir::appearance::AppearanceTarget;
use cadmpeg_test_support::EditableDecodeResult;

use super::decode;
use crate::records::presentation::{APPEARANCE_LIBRARY_ID, PHYSICAL_MATERIAL_LIBRARY_ID};
use crate::test_support::appearance_fixture::{
    f3d_with_a_node_guid_after_the_material, f3d_with_appearance_record,
    f3d_with_appearance_record_and_assets, f3d_with_body_entry, f3d_with_body_libraries,
    f3d_with_body_visual, f3d_with_body_visual_and_assets, f3d_with_material_appearance,
    f3d_with_painted_face, f3d_with_unnamed_body, FaceEntry, MaterialAppearance, UnnamedBody,
    BODY_VISUAL, BROWSER_NODE, EARLIER_BODY_PRESENTATION, FEATURE_APPEARANCE,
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

/// A face entry of form 1 can store a colour, and the default one is assumed to
/// state none.
#[test]
fn a_default_colour_that_an_entry_stores_is_assumed_in_other_versions() {
    let entry = FaceEntry {
        form: 1,
        selector: "PrismOpaque",
        ..FaceEntry::new(OTHER_VISUAL)
    };
    for (version, assumed) in [(13, 2), (16, 0), (17, 2), (18, 0)] {
        let bytes = f3d_with_painted_face(&synthetic_geometry_smbh(), &entry, version);
        let result = decode(bytes);
        assert_eq!(count_losses(&result, ASSUMED), assumed, "version {version}");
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
        (17, after_flag(CONTAINER), 0),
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

/// The appearances of the body, and the counts of the unread, the version, and
/// the owner losses.
fn unnamed_body(stated: UnnamedBody<'_>) -> (Vec<String>, usize, usize, usize) {
    let bytes = f3d_with_unnamed_body(&synthetic_geometry_smbh(), stated);
    let owner = count_losses(
        &decode(bytes.clone()),
        "material.body-appearance-owner-assumed",
    );
    let (shown, unread, version) = body_appearance(bytes);
    (shown, unread, version, owner)
}

const UNNAMED: UnnamedBody<'_> = UnnamedBody {
    library: APPEARANCE_LIBRARY_ID,
    version: 18,
    guid: true,
    nodes: &[],
    node_type: BROWSER_NODE,
    other: None,
};
const LIBRARIES: [&str; 2] = [APPEARANCE_LIBRARY_ID, PHYSICAL_MATERIAL_LIBRARY_ID];

/// The body-map pair with the index of the record names the body when no
/// browser node has the GUID of the record.
#[test]
fn a_body_record_without_a_browser_node_states_the_appearance_of_its_body() {
    let bound = || vec![BODY_VISUAL.to_owned()];
    for library in LIBRARIES {
        for (version, expected) in [
            (15, (bound(), 0, 0, 1)),
            (17, (bound(), 0, 1, 1)),
            (18, (bound(), 0, 0, 1)),
            (20, (Vec::new(), 1, 0, 0)),
        ] {
            for guid in [false, true] {
                let stated = UnnamedBody {
                    library,
                    version,
                    guid,
                    ..UNNAMED
                };
                assert_eq!(unnamed_body(stated), expected, "{library} {version} {guid}");
            }
        }
    }
}

#[test]
fn a_current_body_record_without_a_guid_stays_unread() {
    for library in LIBRARIES {
        let stated = UnnamedBody {
            library,
            version: 19,
            guid: false,
            ..UNNAMED
        };
        assert_eq!(unnamed_body(stated), (Vec::new(), 1, 0, 0), "{library}");
    }
}

/// The scene node of the record names the body. The browser node of the body
/// stores `0` in the byte after the hidden flag.
#[test]
fn a_current_body_record_with_a_node_of_the_other_form_states_its_appearance() {
    for library in LIBRARIES {
        let stated = UnnamedBody {
            library,
            version: 19,
            nodes: &[(0, 985)],
            ..UNNAMED
        };
        let bound = vec![BODY_VISUAL.to_owned()];
        assert_eq!(unnamed_body(stated), (bound, 0, 0, 0), "{library}");
    }
}

#[test]
fn the_material_record_of_a_body_confirms_the_equal_token_of_a_second_record() {
    for (visual, assumed) in [(OTHER_VISUAL, 1), (BODY_VISUAL, 0)] {
        let stated = UnnamedBody {
            library: PHYSICAL_MATERIAL_LIBRARY_ID,
            nodes: &[(1, 985)],
            other: Some((visual, true)),
            ..UNNAMED
        };
        let result = decode(f3d_with_unnamed_body(&synthetic_geometry_smbh(), stated));
        let owners = count_losses(&result, "material.body-appearance-owner-assumed");
        assert_eq!(owners, assumed, "{visual}");
    }
}

/// The body map adds nothing to a record that names its body, so the two
/// records are overrides of one rank.
#[test]
fn a_record_that_names_its_body_is_no_fallback_for_a_second_record() {
    let stated = UnnamedBody {
        nodes: &[(1, 985)],
        other: Some((OTHER_VISUAL, true)),
        ..UNNAMED
    };
    let result = decode(f3d_with_unnamed_body(&synthetic_geometry_smbh(), stated));
    for (code, charged) in [
        ("appearance.body-override-superseded", 1),
        ("appearance.body-override-precedence-assumed", 0),
    ] {
        assert_eq!(count_losses(&result, code), charged, "{code}");
    }
}

/// A browser node with the GUID of the record names another body, and several
/// such nodes name no single one.
#[test]
fn a_body_record_with_the_browser_node_of_another_body_states_no_appearance() {
    for library in LIBRARIES {
        for nodes in [
            &[(1, 1)][..],
            &[(1, 1), (1, 2)],
            &[(0, 1)],
            &[(0, 985), (0, 1)],
        ] {
            let stated = UnnamedBody {
                library,
                nodes,
                ..UNNAMED
            };
            assert_eq!(
                unnamed_body(stated),
                (Vec::new(), 1, 0, 0),
                "{library} {nodes:?}"
            );
        }
    }
}

/// A reference with a zero target names no body.
#[test]
fn a_browser_node_of_the_body_or_of_no_body_agrees_with_the_body_map() {
    for library in LIBRARIES {
        for nodes in [&[(0, 985)][..], &[(0, 0)], &[(1, 0)]] {
            let stated = UnnamedBody {
                library,
                nodes,
                ..UNNAMED
            };
            let bound = vec![BODY_VISUAL.to_owned()];
            assert_eq!(
                unnamed_body(stated),
                (bound, 0, 0, 1),
                "{library} {nodes:?}"
            );
        }
    }
}

/// A scope stores the GUID, a zero byte, a form byte, the reference count `1`,
/// and a marked reference to the body-presentation record. It is no browser
/// node, so the body map joins the record.
#[test]
fn a_scope_with_the_guid_of_a_record_is_no_browser_node() {
    for library in LIBRARIES {
        let stated = UnnamedBody {
            library,
            nodes: &[(1, (985 << 32) | 0x0100_0000)],
            node_type: FEATURE_APPEARANCE,
            ..UNNAMED
        };
        let bound = vec![BODY_VISUAL.to_owned()];
        assert_eq!(unnamed_body(stated), (bound, 0, 0, 1), "{library}");
    }
}

/// No registered browser node has the GUID, and the members of one follow it in
/// another record. The owner header and the scene node of a record of type
/// version `19` name its body, whatever the GUID names.
#[test]
fn a_guid_with_the_members_of_a_browser_node_names_a_body_by_assumption() {
    for library in LIBRARIES {
        let bound = || vec![BODY_VISUAL.to_owned()];
        for (version, own, other) in [
            (18, (bound(), 0, 0, 1), (Vec::new(), 1, 0, 0)),
            (19, (bound(), 0, 0, 0), (bound(), 0, 0, 0)),
            (20, (bound(), 0, 1, 1), (Vec::new(), 1, 0, 0)),
        ] {
            for (entity, expected) in [(985, own), (1, other)] {
                let stated = UnnamedBody {
                    library,
                    version,
                    nodes: &[(1, entity)],
                    node_type: FEATURE_APPEARANCE,
                    ..UNNAMED
                };
                assert_eq!(
                    unnamed_body(stated),
                    expected,
                    "{library} {version} {entity}"
                );
            }
        }
    }
}

/// The body takes the appearance from the record of another body before its
/// own, and its own when that one is not decoded.
#[test]
fn a_record_that_names_the_body_precedes_one_without_a_browser_node() {
    for library in LIBRARIES {
        for (other, asset, shown, unread, owner, replaced) in [
            (OTHER_VISUAL, true, OTHER_VISUAL, 0, 1, 1),
            (OTHER_VISUAL, false, BODY_VISUAL, 1, 1, 0),
            (BODY_VISUAL, true, BODY_VISUAL, 0, 1, 0),
        ] {
            let stated = UnnamedBody {
                library,
                other: Some((other, asset)),
                ..UNNAMED
            };
            let bytes = f3d_with_unnamed_body(&synthetic_geometry_smbh(), stated);
            let result = decode(bytes.clone());
            assert_eq!(
                body_appearance(bytes),
                (vec![shown.to_owned()], unread, 0),
                "{library} {other} {asset}"
            );
            for (code, charged) in [
                ("material.body-appearance-owner-assumed", owner),
                ("appearance.body-override-precedence-assumed", replaced),
            ] {
                assert_eq!(
                    count_losses(&result, code),
                    charged,
                    "{code} {library} {other} {asset}"
                );
            }
        }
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

/// The token names no appearance, and two appearances have its preset. The
/// body states the name of the preset when they differ.
#[test]
fn a_body_whose_preset_several_appearances_have_takes_one_or_charges_a_loss() {
    for library in [APPEARANCE_LIBRARY_ID, PHYSICAL_MATERIAL_LIBRARY_ID] {
        for (other_color, expected) in [
            (BLUE, (vec![None], 1, 0)),
            (RED, (vec![Some(RED[0])], 0, 1)),
        ] {
            let bytes = f3d_with_body_visual_and_assets(
                &synthetic_geometry_smbh(),
                LOWER,
                library,
                &[(OTHER_VISUAL, RED), (BODY_VISUAL, other_color)],
            );
            assert_eq!(shown_colors(bytes), expected, "{library}, {other_color:?}");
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

/// A second record names an appearance that the design does not hold. The body
/// keeps its own, and a loss names the one that it does not take.
#[test]
fn a_second_appearance_without_an_asset_is_not_dropped_silently() {
    let bytes = f3d_with_appearance_record_and_assets(
        &synthetic_geometry_smbh(),
        EARLIER_BODY_PRESENTATION,
        OTHER_VISUAL,
        &[(BODY_VISUAL, RED)],
    );
    assert_eq!(shown_colors(bytes), (vec![Some(RED[0])], 1, 0));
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

/// The GUID of each of these nodes, and of a record of another type with the
/// members of a node, is no visual token.
#[test]
fn a_node_guid_after_the_material_is_no_unread_token() {
    for (node_type, nodes, unread) in [
        (BROWSER_NODE, &[][..], 1),
        (BROWSER_NODE, &[(1, 0)], 0),
        (BROWSER_NODE, &[(0, 985)], 0),
        (FEATURE_APPEARANCE, &[(1, 985)], 0),
    ] {
        let smbh = synthetic_geometry_smbh();
        let bytes = f3d_with_a_node_guid_after_the_material(&smbh, node_type, nodes);
        let (bound, charged, _) = body_appearance(bytes);
        assert_eq!((bound, charged), (Vec::new(), unread), "{nodes:?}");
    }
}
