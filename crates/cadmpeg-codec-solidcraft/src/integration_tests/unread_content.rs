// SPDX-License-Identifier: Apache-2.0
//! The marks of retained records whose content no neutral record states.

use std::collections::BTreeSet;
use std::io::Cursor;

use cadmpeg_core::decode::{ArenaClass, DecodeDepth};
use cadmpeg_core::json;
use cadmpeg_ir::codec::{Codec, DecodeOptions, DecodeResult};

use crate::test_support::{box_document, container};
use crate::SolidcraftCodec;

fn decoded(bytes: &[u8], depth: DecodeDepth) -> DecodeResult {
    let options = DecodeOptions {
        demand: depth.into(),
        ..DecodeOptions::default()
    };
    SolidcraftCodec
        .decode(&mut Cursor::new(bytes), &options)
        .unwrap()
}

/// The classes that the retained record whose id ends with `name` is marked
/// with.
fn marks(result: &DecodeResult, name: &str) -> BTreeSet<ArenaClass> {
    result
        .source_fidelity()
        .retained_records()
        .iter()
        .find(|(id, _)| id.as_str().ends_with(name))
        .unwrap_or_else(|| panic!("a record for {name}"))
        .1
        .untyped()
        .clone()
}

#[test]
fn each_undecoded_member_and_section_is_marked_and_a_read_document_is_not() {
    let mut document = box_document("solidcraft/57");
    document["configs"] = json!([{"name": "Long"}]);
    let bytes = container(
        &document,
        &[
            ("cache/thumbnail.png", b"\x89PNG"),
            ("plugins/io.example/x", b"data"),
        ],
    );
    let result = decoded(&bytes, DecodeDepth::Design);
    let both: BTreeSet<_> = [ArenaClass::Model, ArenaClass::Design].into();
    assert_eq!(marks(&result, "document.json"), BTreeSet::new());
    assert_eq!(marks(&result, "container.json"), BTreeSet::new());
    assert_eq!(marks(&result, "appearances"), BTreeSet::new());
    assert_eq!(marks(&result, "configs"), both);
    assert_eq!(marks(&result, "thumbnail.png"), [ArenaClass::Model].into());
    assert_eq!(
        marks(
            &result,
            cadmpeg_ir::ids::IdentityKey::encode_segment("plugins/io.example/x").as_str()
        ),
        both
    );
    assert_eq!(result.source_fidelity().unrepresented(), both);
}

#[test]
fn a_document_read_below_design_depth_holds_its_design_unread() {
    let bytes = serde_json::to_vec(&box_document("solidcraft/57")).unwrap();
    let whole = decoded(&bytes, DecodeDepth::Design);
    assert_eq!(whole.source_fidelity().unrepresented(), BTreeSet::new());
    let geometry = decoded(&bytes, DecodeDepth::Geometry);
    assert_eq!(
        geometry.source_fidelity().unrepresented(),
        [ArenaClass::Design].into()
    );
}
