// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeMap;

use cadmpeg_ir::appearance::Appearance;
use cadmpeg_ir::ids::AppearanceId;
use cadmpeg_ir::topology::Color;

use super::{AppearanceIndex, Selection};
use crate::records::identity::{DesignEntityId, RecordedValue};
use crate::records::references::{DesignMaterialAssignment, DesignVisualToken};

const BASE: &str = "abcdef01-2222-3333-4444-555555555555";
const UPPER: &str = "ABCDEF01-2222-3333-4444-555555555555";
const MIXED: &str = "Abcdef01-2222-3333-4444-555555555555";
const REVISED: &str = "abcdef01-2222-3333-4444-555555555555_Post2015";
const UNKNOWN: &str = "99999999-2222-3333-4444-555555555555";
const PRESET: &str = "Prism-017";

fn appearance(key: &str, token: &str, red: f64) -> Appearance {
    Appearance {
        id: AppearanceId::mint(format!("f3d:test:appearance#{key}")).expect("identity grammar"),
        name: Some(PRESET.into()),
        asset_guid: Some(token.into()),
        library_id: None,
        visual_guid: Some(token.into()),
        physical_token: None,
        schema: None,
        category: None,
        base_color: Color::new(red, 0.25, 0.25, 1.0),
        properties: BTreeMap::new(),
        textures: Vec::new(),
    }
}

fn token(value: &str) -> DesignVisualToken {
    value.to_owned().try_into().expect("visual token")
}

fn assignment(visual: &str, preset: &str) -> DesignMaterialAssignment {
    DesignMaterialAssignment {
        id: "f3d:design:material-assignment#1".into(),
        asm_body_key: 7,
        asm_body_key_offset: 25,
        entity_suffix_offset: 33,
        entity_id: DesignEntityId::try_from("0_100".to_owned()).expect("valid entity ID"),
        entity_id_offset: 500,
        visual_guid: token(visual),
        visual_guid_offset: 600,
        physical_token: None,
        visual_preset: Some(RecordedValue {
            value: preset.into(),
            offset: 0,
        }),
    }
}

#[test]
fn complete_visual_token_selects_one_revision_record() {
    let appearances = [
        appearance("base", BASE, 1.0),
        appearance("revised", REVISED, 0.5),
    ];
    let index = AppearanceIndex::new(&appearances);
    assert_eq!(
        index.token(&appearances, &token(REVISED)),
        Selection::One(&appearances[1])
    );
    assert_eq!(
        index.token(&appearances, &token(UNKNOWN)),
        Selection::Absent
    );
}

/// One appearance has the token in every letter case. Of several, the one with
/// the letter case of the token holds, and then the first one when all show
/// the same.
#[test]
fn the_letter_case_selects_among_several_appearances() {
    let one = [appearance("lower", BASE, 1.0)];
    let index = AppearanceIndex::new(&one);
    assert_eq!(index.token(&one, &token(UPPER)), Selection::One(&one[0]));

    for red in [1.0, 0.5] {
        let two = [
            appearance("lower", BASE, 1.0),
            appearance("upper", UPPER, red),
        ];
        let index = AppearanceIndex::new(&two);
        let selected = |visual: &str| index.token(&two, &token(visual));
        assert_eq!(selected(BASE), Selection::Assumed(&two[0]));
        assert_eq!(selected(UPPER), Selection::Assumed(&two[1]));
        let neither = if red < 1.0 {
            Selection::Several
        } else {
            Selection::Assumed(&two[0])
        };
        assert_eq!(selected(MIXED), neither);
        assert!(index.shares_token(MIXED));
    }
}

/// Two appearances with one token in one letter case are not told apart by it.
#[test]
fn equal_tokens_of_appearances_that_differ_select_none() {
    let two = [
        appearance("first", BASE, 1.0),
        appearance("second", BASE, 0.5),
    ];
    let index = AppearanceIndex::new(&two);
    assert_eq!(index.token(&two, &token(BASE)), Selection::Several);
}

/// The preset selects when no appearance has the token.
#[test]
fn a_preset_selects_one_appearance_or_the_first_of_equal_ones() {
    for (red, expected) in [(1.0, true), (0.5, false)] {
        let mut two = [
            appearance("first", BASE, 1.0),
            appearance("second", REVISED, red),
        ];
        // The physical token comes from another assignment.
        two[1].physical_token = Some("PrismMaterial-018".into());
        let index = AppearanceIndex::new(&two);
        let selected = index.assignment(&two, &assignment(UNKNOWN, PRESET));
        let first = Selection::Assumed(&two[0]);
        assert_eq!(selected, if expected { first } else { Selection::Several });
        assert_eq!(
            index.assignment(&two, &assignment(REVISED, PRESET)),
            Selection::One(&two[1])
        );
        assert_eq!(
            index.assignment(&two, &assignment(UNKNOWN, "Prism-018")),
            Selection::Absent
        );
    }
}
