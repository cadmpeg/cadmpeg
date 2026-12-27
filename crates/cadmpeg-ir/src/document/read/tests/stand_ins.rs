// SPDX-License-Identifier: Apache-2.0
//! What a read keeps of a document when it cannot read one of its records
//! (§3.3): each test states what it loses and what it marks, and the rest is
//! the input's.

use super::{codes, read};
use crate::design::ops::sketch::{SketchConstraint, SketchEntity};
use crate::document::read::{ReadFailure, ReadOptions};
use crate::give_up::stand_in;
use crate::report::strictness::Strictness;
use crate::test_support::stand_ins::{fixture, record, Break};
use crate::CadIr;
use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;
use serde_json::Value;

/// A read under `--no-salvage` refuses damage, and accepts what a later
/// release adds (§3.4).
#[test]
fn a_strict_read_accepts_what_a_later_release_adds() {
    let strict = ReadOptions {
        strictness: Strictness {
            pinned: true,
            ..Strictness::default()
        },
        ..ReadOptions::default()
    };
    for (arena, key, path) in [
        ("design.features", "#extrude", "definition.operation.value"),
        ("design.containers", "#nested", "kind"),
        ("geometry.bodies", ":other:body#0", "kind"),
        ("geometry.points", ":point#0", "position"),
    ] {
        for how in Break::ALL {
            let mut broken = fixture();
            let Some(code) = how.apply(record(&mut broken, arena, key), path) else {
                continue;
            };
            let read = CadIr::read(broken.to_string().as_bytes(), &strict);
            if code == "decode/record.undecoded" {
                assert_eq!(codes(&read.unwrap().report), [code], "{arena}");
            } else {
                assert!(
                    matches!(read, Err(ReadFailure::StrictRejected { .. })),
                    "{arena}"
                );
            }
        }
    }
    let mut later = fixture();
    let expected = read(later.to_string().as_bytes()).document;
    for home in ["geometry", "model", "design"] {
        later[home]["later_arena"] = json!([{"id": "test:later:record#1"}]);
    }
    later["later_member"] = json!(1);
    let read = CadIr::read(later.to_string().as_bytes(), &strict).unwrap();
    assert_eq!(read.document, expected);
    assert_eq!(codes(&read.report), ["read/member.ignored"; 4]);
}

#[test]
fn the_stand_ins_of_the_spatial_types_read_as_their_types() {
    use crate::design::ops::sketch::Spatial;

    let id = json!("test:design:record#1");
    let stated = |value: &Value| stand_in::Stated::Value(value.clone());
    let record = |arena| stand_in::stand_in(arena, &mut |_| stated(&id)).unwrap();
    json::from_value::<SketchEntity<Spatial>>(record("design.spatial_sketch_entities")).unwrap();
    json::from_value::<SketchConstraint<Spatial>>(record("design.spatial_sketch_constraints"))
        .unwrap();
}
