// SPDX-License-Identifier: Apache-2.0
//! Datum faces of bodies outside the current model whose names a current face
//! carries too.

use cadmpeg_core::serde_erase::json;

use crate::brep::Brep;
use crate::records::sketch_links::PersistentSubentityTag;

const ORIGINAL: &str = "f3d:brep/a.smbh/brep:entity#4";
const COPY: &str = "f3d:brep/b.smbh/brep:entity#9";

/// The tag group of `family` that names `face` by the token 37 and `references`.
fn tag(family: &str, face: &str, selector: i64, references: &[i64]) -> PersistentSubentityTag {
    json::from_value(cadmpeg_core::json!({
        "id": format!("f3d:Design/BulkStream.dat:{family}-subentity-tag#1:{selector}"),
        "target": {"kind": "face", "value": face},
        "selector": selector,
        "token": "37",
        "design_references": references,
        "ordinal": 0,
    }))
    .expect("a tag group")
}

#[test]
fn a_past_name_with_another_discriminator_than_the_current_one_stays() {
    let past = |discriminator| PersistentSubentityTag {
        discriminator,
        ..tag("past", ORIGINAL, 2, &[75])
    };
    for (discriminator, stays) in [(0, false), (5, true)] {
        let mut brep = Brep {
            persistent_subentity_tags: vec![tag("persistent", COPY, 2, &[75])],
            ..Brep::default()
        };
        brep.add_past_tags(vec![past(discriminator)]);
        assert_eq!(brep.persistent_subentity_tags.len() == 2, stays);
        assert_eq!(brep.replaced_subentity_tags.is_empty(), stays);
    }
}
