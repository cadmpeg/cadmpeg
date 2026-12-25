// SPDX-License-Identifier: Apache-2.0
//! The thin-wall block of a scope that stores an opaque distance word.

use super::*;
use crate::records::feature::extrude::{DesignExtrudeOpaqueDistanceWord, DesignExtrudeWall};
use crate::records::feature::scope::DesignScopePayloadMut;
use crate::test_support::typed_reference_scopes::{parse, typed_scope_frame};

const ASSUMED: F3dLossCode = F3dLossCode::FeatureExtrudeOpaqueDistanceWordAssumed;
const UNPARSED: F3dLossCode = F3dLossCode::FeatureExtrudeWallBlockUnparsed;
const OWNER: u32 = 20;

/// A one-sided distance with an opaque word and the wall block `thin`.
fn opaque(thin: Option<bool>) -> DesignExtrudeScope {
    opaque_form(DISTANCE, thin)
}

fn opaque_form(form: Form, thin: Option<bool>) -> DesignExtrudeScope {
    let mut stored = stored(form);
    let Some(DesignExtrudePrologue::ReferenceAware {
        opaque_distance_word,
        ..
    }) = &mut stored.extrude_prologue
    else {
        panic!("reference-aware prologue")
    };
    *opaque_distance_word = Some(DesignExtrudeOpaqueDistanceWord {
        value: std::num::NonZeroU32::MIN,
        byte_offset: 7,
    });
    stored.extrude_walls = thin.map(|thin| {
        let side = |owner| DesignExtrudeWall {
            location: DesignExtrudeWallLocation::Center,
            location_offset: 0,
            owner,
        };
        DesignExtrudeWalls {
            thin,
            thin_offset: 0,
            sides: [side(thin.then_some(OWNER)), side(None)],
        }
    });
    stored
}

fn block_notes(stated: &Stated) -> usize {
    stated
        .losses
        .iter()
        .filter(|loss| loss.code == ASSUMED.kind() && loss.message.contains("thin-wall block"))
        .count()
}

#[test]
fn a_thin_wall_behind_an_opaque_word_is_stated_and_charged() {
    let document = length(with(extrusion(opaque(Some(true)))), "AlongDistance", 8.0);
    let stated = wall(document, "Side1WallThickness", OWNER, 1.0).stated();
    assert_eq!(
        body(&stated),
        Some(&BodyForm::Thin(ThinWall::new(Thickness::Symmetric(
            parameter(1)
        ))))
    );
    assert_eq!(block_notes(&stated), 1);
    assert!(!charged(&stated, UNPARSED));
}

/// The word of a symmetric distance is the target option of a side without a
/// target. It states nothing, and the fields after it keep their places.
#[test]
fn an_opaque_word_of_a_symmetric_distance_is_not_charged() {
    let symmetric = to(DesignExtrudeExtent::SymmetricDistance);
    for thin in [Some(true), Some(false)] {
        let document = length(
            with(extrusion(opaque_form(symmetric, thin))),
            "AlongDistance",
            8.0,
        );
        let stated = wall(document, "Side1WallThickness", OWNER, 1.0).stated();
        assert!(!charged(&stated, ASSUMED), "{thin:?}");
        assert!(!charged(&stated, UNPARSED), "{thin:?}");
    }
    let unread = length(
        with(extrusion(opaque_form(symmetric, None))),
        "AlongDistance",
        8.0,
    );
    assert!(charged(&unread.stated(), UNPARSED));
}

#[test]
fn a_block_without_a_thin_wall_behind_an_opaque_word_adds_no_loss() {
    let document = length(with(extrusion(opaque(Some(false)))), "AlongDistance", 8.0);
    let stated = document.stated();
    assert!(charged(&stated, ASSUMED));
    assert_eq!(block_notes(&stated), 0);
    assert!(!charged(&stated, UNPARSED));
}

#[test]
fn an_unread_block_behind_an_opaque_word_is_charged() {
    let document = length(with(extrusion(opaque(None))), "AlongDistance", 8.0);
    assert!(charged(&document.stated(), UNPARSED));
    let without_word = length(with(extrusion(stored(DISTANCE))), "AlongDistance", 8.0);
    assert!(!charged(&without_word.stated(), UNPARSED));
}

/// The profile-group count takes the place of the block in type versions 5
/// and 6.
#[test]
fn an_early_scope_with_an_opaque_word_charges_no_block() {
    for (version, unread) in [(5, false), (6, false), (8, true)] {
        let mut document = length(with(extrusion(opaque(None))), "AlongDistance", 8.0);
        let scope = crate::design_v11::body::tests::SCOPE;
        document.records.design_types = vec![design_type_row(
            EXTRUDE_TYPE_GUID,
            version,
            "Fusion",
            &[scope],
        )];
        let stated = document.stated();
        assert!(charged(&stated, ASSUMED));
        assert_eq!(charged(&stated, UNPARSED), unread, "version {version}");
    }
}

/// A typed-reference scope stores no thin-wall block.
#[test]
fn a_typed_scope_with_an_opaque_word_charges_no_block() {
    let mut scope = parse(&typed_scope_frame(5, "Extrude")).expect("a typed scope");
    assert!(scope.has_typed_references());
    scope.id = format!("{STREAM}:design-parameter-scope#0");
    let DesignScopePayloadMut::Extrude(slot) = scope.payload_mut() else {
        panic!("an Extrude scope")
    };
    *slot = Some(opaque(None));
    let stated = Document::new([scope]).stated();
    assert!(charged(&stated, ASSUMED));
    assert!(!charged(&stated, UNPARSED));
}
