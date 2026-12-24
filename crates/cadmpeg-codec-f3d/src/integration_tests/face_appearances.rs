// SPDX-License-Identifier: Apache-2.0
//! The appearance that a face takes from an entry of a body-presentation
//! record.

use cadmpeg_ir::appearance::AppearanceTarget;
use cadmpeg_test_support::appearance::stated_color;

use super::decode;
use crate::records::presentation::PHYSICAL_MATERIAL_LIBRARY_ID;
use crate::test_support::appearance_fixture::{
    f3d_with_face_entries, f3d_with_face_entries_of_two_bodies, f3d_with_painted_face, FaceEntry,
    FACE_GUID,
};
use crate::test_support::smbh_geometry_fixture::synthetic_geometry_with_face_material_smbh;

const VISUAL: &str = "00000000-2222-3333-4444-555555555555";
const PROTEIN_ASSET_MANAGER: &str = "2C54F6D6-5C2B-4C4A-89A2-2AB486EF152D";
/// The colour of the generated appearance.
const SHOWN: [f32; 3] = [0.1, 0.2, 0.3];

const PLAIN: FaceEntry = FaceEntry::new(VISUAL);
const PLAIN_EDITED: FaceEntry = FaceEntry {
    selector: "PrismOpaque",
    ..PLAIN
};
const PLAIN_COLORED: FaceEntry = FaceEntry {
    form: 1,
    color: SHOWN,
    ..PLAIN_EDITED
};
const TYPED: FaceEntry = typed(PLAIN);
const TYPED_EDITED: FaceEntry = typed(PLAIN_EDITED);
const TYPED_COLORED: FaceEntry = typed(PLAIN_COLORED);

const fn typed(entry: FaceEntry) -> FaceEntry {
    FaceEntry {
        type_guid: Some(PROTEIN_ASSET_MANAGER),
        ..entry
    }
}

#[derive(Debug, PartialEq)]
enum Reading {
    /// The face takes the appearance and its colour.
    Shown,
    /// As `Shown`, with a loss that names the assumption.
    Assumed,
    /// The face states nothing, and a loss says so.
    Unread,
}

/// What the generated face states for `entry` in a record of type version
/// `version`.
fn reading(entry: &FaceEntry, version: u32) -> Reading {
    let result = decode(f3d_with_painted_face(
        &synthetic_geometry_with_face_material_smbh(FACE_GUID),
        entry,
        version,
    ));
    let ir = result.ir();
    let losses = |code: &str, text: &str| {
        let losses = &result.report().losses;
        losses
            .iter()
            .filter(|loss| loss.code.local_code() == code && loss.message.contains(text))
            .count()
    };
    let assumed = losses("material.body-presentation-version-assumed", "(DR-4320)");
    let unread = losses("material.face-appearance-unread", "1 face(s)");
    let [face] = ir.geometry.faces.as_slice() else {
        panic!("one generated face")
    };
    let bound = ir.model.appearance_bindings.iter().any(|binding| {
        matches!(&binding.target.entity, AppearanceTarget::Face(target) if *target == face.id)
            && ir.model.appearances.iter().any(|appearance| {
                appearance.id == binding.appearance
                    && appearance.visual_guid.as_deref() == Some(entry.visual)
            })
    });
    let color = stated_color(ir, &face.id);
    let shown = color.is_some_and(|color| {
        [color.r(), color.g(), color.b()]
            .into_iter()
            .zip(SHOWN)
            .all(|(stated, shown)| (stated - f64::from(shown)).abs() < 1.0e-6)
    });
    match (bound, shown, assumed, unread) {
        (true, true, 0, 0) => Reading::Shown,
        (true, true, 1, 0) => Reading::Assumed,
        (false, false, 0, 1) => {
            assert_eq!(color, None);
            Reading::Unread
        }
        other => panic!("binding, colour, assumed, unread: {other:?}"),
    }
}

#[test]
fn an_entry_with_a_type_guid_paints_its_face_in_versions_15_to_17() {
    let user_library = FaceEntry {
        library: "9A127FB1-0000-4000-8000-000000000000",
        ..TYPED
    };
    for (version, entry, expected) in [
        (15, TYPED, Reading::Shown),
        (16, TYPED, Reading::Shown),
        (17, TYPED, Reading::Assumed),
        (15, user_library, Reading::Shown),
        (16, user_library, Reading::Shown),
        (17, user_library, Reading::Assumed),
        (15, TYPED_EDITED, Reading::Assumed),
        (16, TYPED_EDITED, Reading::Shown),
        (17, TYPED_EDITED, Reading::Assumed),
        (15, TYPED_COLORED, Reading::Assumed),
        (16, TYPED_COLORED, Reading::Assumed),
        (17, TYPED_COLORED, Reading::Assumed),
    ] {
        assert_eq!(
            reading(&entry, version),
            expected,
            "version {version}, form {}, {}",
            entry.form,
            entry.selector
        );
    }
}

#[test]
fn an_entry_with_a_type_guid_in_another_version_is_charged() {
    for version in [13, 14, 18, 19, 20] {
        for entry in [TYPED, TYPED_COLORED] {
            assert_eq!(
                reading(&entry, version),
                Reading::Unread,
                "version {version}"
            );
        }
    }
}

/// The colour of an entry whose reading is assumed confirms its appearance.
#[test]
fn an_entry_with_another_colour_than_its_appearance_is_charged() {
    let entry = FaceEntry {
        color: [0.1, 0.2, 0.4],
        ..TYPED_COLORED
    };
    for version in [15, 16, 17] {
        assert_eq!(
            reading(&entry, version),
            Reading::Unread,
            "version {version}"
        );
    }
}

#[test]
fn an_entry_without_a_type_guid_reads_its_library_and_selector() {
    let user_library = FaceEntry {
        library: "9A127FB1-0000-4000-8000-000000000000",
        ..PLAIN
    };
    let material_library = FaceEntry {
        library: PHYSICAL_MATERIAL_LIBRARY_ID,
        ..PLAIN
    };
    let library_path = FaceEntry {
        library: "user/a/library.adsklib",
        ..PLAIN
    };
    let user_library_edited = FaceEntry {
        selector: "A name",
        ..user_library
    };
    let user_library_with_color = FaceEntry {
        color: SHOWN,
        ..user_library
    };
    let user_library_form = FaceEntry {
        form: 1,
        ..user_library
    };
    let edited_with_color = FaceEntry {
        color: SHOWN,
        ..PLAIN_EDITED
    };
    let other_form = FaceEntry { form: 2, ..PLAIN };
    let other_end = FaceEntry {
        end: [0.0, 2.0],
        ..PLAIN
    };
    for (entry, expected) in [
        (PLAIN, Reading::Shown),
        (PLAIN_COLORED, Reading::Shown),
        (PLAIN_EDITED, Reading::Shown),
        (edited_with_color, Reading::Assumed),
        (user_library, Reading::Shown),
        (library_path, Reading::Shown),
        (user_library_edited, Reading::Shown),
        (material_library, Reading::Shown),
        (user_library_with_color, Reading::Unread),
        (user_library_form, Reading::Unread),
        (other_form, Reading::Unread),
        (other_end, Reading::Unread),
    ] {
        assert_eq!(
            reading(&entry, 19),
            expected,
            "form {}, {}, {}",
            entry.form,
            entry.library,
            entry.selector
        );
    }
}

/// A token of 25 suffixes has more than 256 code units.
#[test]
fn an_entry_reads_a_visual_token_of_every_length() {
    for suffixes in [24, 25, 180] {
        let visual: &str = format!("{VISUAL}{}", "_Post2015".repeat(suffixes)).leak();
        for entry in [PLAIN, PLAIN_COLORED] {
            let entry = FaceEntry { visual, ..entry };
            assert_eq!(reading(&entry, 18), Reading::Shown, "{suffixes} suffixes");
        }
    }
}

/// The unread entry can name another appearance than the one that is stated.
#[test]
fn a_face_with_a_read_and_an_unread_entry_states_the_read_one_and_a_loss() {
    let unread = FaceEntry { form: 2, ..PLAIN };
    let result = decode(f3d_with_face_entries(
        &synthetic_geometry_with_face_material_smbh(FACE_GUID),
        &[PLAIN, unread],
        19,
    ));
    let bindings = &result.ir().model.appearance_bindings;
    let faces = bindings
        .iter()
        .filter(|binding| matches!(binding.target.entity, AppearanceTarget::Face(_)));
    assert_eq!(faces.count(), 1);
    let losses = &result.report().losses;
    let unread = losses
        .iter()
        .filter(|loss| loss.code.local_code() == "material.face-appearance-unread")
        .collect::<Vec<_>>();
    let [loss] = unread.as_slice() else {
        panic!("one loss: {unread:?}")
    };
    assert!(loss.message.contains("1 of them take"), "{}", loss.message);
}

/// Copied bodies share the GUIDs of their faces, and each record gives the
/// appearance of the faces of its body.
#[test]
fn a_face_takes_the_entry_in_the_record_of_its_body() {
    const OTHER: &str = "22222222-2222-3333-4444-555555555555";
    for (own, other) in [(VISUAL, OTHER), (OTHER, VISUAL)] {
        let result = decode(f3d_with_face_entries_of_two_bodies(
            &synthetic_geometry_with_face_material_smbh(FACE_GUID),
            &[FaceEntry::new(own)],
            &[FaceEntry::new(other)],
            19,
        ));
        let model = &result.ir().model;
        let shown = model
            .appearance_bindings
            .iter()
            .filter(|binding| matches!(binding.target.entity, AppearanceTarget::Face(_)))
            .map(|binding| {
                model
                    .appearances
                    .iter()
                    .find(|appearance| appearance.id == binding.appearance)
                    .and_then(|appearance| appearance.visual_guid.as_deref())
            })
            .collect::<Vec<_>>();
        assert_eq!(shown, [Some(own)]);
        let losses = &result.report().losses;
        let ambiguous = losses
            .iter()
            .filter(|loss| loss.code.local_code() == "material.face-appearance-ambiguous");
        assert_eq!(ambiguous.count(), 1);
    }
}

/// The visual token and the colour of the generated face, and the messages of
/// its ambiguous appearance.
fn painted(archive: Vec<u8>) -> (Option<String>, Option<[f64; 3]>, Vec<String>) {
    let result = decode(archive);
    let ir = result.ir();
    let visual = ir.model.appearance_bindings.iter().find_map(|binding| {
        matches!(binding.target.entity, AppearanceTarget::Face(_)).then(|| {
            let mut appearances = ir.model.appearances.iter();
            appearances
                .find(|appearance| appearance.id == binding.appearance)
                .and_then(|appearance| appearance.visual_guid.clone())
        })?
    });
    let color =
        stated_color(ir, &ir.geometry.faces[0].id).map(|color| [color.r(), color.g(), color.b()]);
    let losses = result.report().losses.iter();
    let losses = losses
        .filter(|loss| loss.code.local_code() == "material.face-appearance-ambiguous")
        .map(|loss| loss.message.clone())
        .collect();
    (visual, color, losses)
}

const REPAINTED: &str = "22222222-2222-3333-4444-555555555555";
/// A colour that the asset of its appearance does not have.
const OTHER_COLOR: [f32; 3] = [0.5, 0.25, 0.75];
const REPAINTED_PLAIN: FaceEntry = FaceEntry {
    visual: REPAINTED,
    color: OTHER_COLOR,
    ..PLAIN_COLORED
};

fn close(color: Option<[f64; 3]>, expected: [f32; 3]) -> bool {
    color.is_some_and(|color| {
        let mut pairs = color.into_iter().zip(expected);
        pairs.all(|(stated, stored)| (stated - f64::from(stored)).abs() < 1.0e-6)
    })
}

/// A copied body with one face painted again stores two colours for one GUID.
#[test]
fn a_copied_body_with_a_repainted_face_decodes_in_every_version() {
    let geometry = synthetic_geometry_with_face_material_smbh(FACE_GUID);
    for version in [15, 16, 17, 18, 19] {
        let first = if version < 18 {
            TYPED_COLORED
        } else {
            PLAIN_COLORED
        };
        for (own, other) in [(first, REPAINTED_PLAIN), (REPAINTED_PLAIN, first)] {
            let archive = f3d_with_face_entries_of_two_bodies(&geometry, &[own], &[other], version);
            let (visual, color, losses) = painted(archive);
            assert_eq!(visual.as_deref(), Some(own.visual), "version {version}");
            assert!(close(color, own.color), "version {version}: {color:?}");
            assert_eq!(losses.len(), 1, "{losses:?}");
        }
    }
}

/// The entry of the plain form holds when the record of the body has none.
#[test]
fn a_face_without_an_entry_in_the_record_of_its_body_keeps_the_plain_one() {
    let geometry = synthetic_geometry_with_face_material_smbh(FACE_GUID);
    for version in [15, 16, 17] {
        for others in [
            [TYPED_COLORED, REPAINTED_PLAIN],
            [REPAINTED_PLAIN, TYPED_COLORED],
        ] {
            let archive = f3d_with_face_entries_of_two_bodies(&geometry, &[], &others, version);
            let (visual, color, losses) = painted(archive);
            assert_eq!(visual.as_deref(), Some(REPAINTED), "version {version}");
            assert!(close(color, OTHER_COLOR), "version {version}: {color:?}");
            assert_eq!(losses.len(), 1, "{losses:?}");
        }
    }
}

#[test]
fn two_entries_of_one_record_with_other_colours_charge_a_loss() {
    let geometry = synthetic_geometry_with_face_material_smbh(FACE_GUID);
    let archive = f3d_with_face_entries(&geometry, &[PLAIN_COLORED, REPAINTED_PLAIN], 19);
    let (visual, color, losses) = painted(archive);
    assert_eq!((visual, color), (None, None));
    assert_eq!(losses.len(), 2, "{losses:?}");
}
