// SPDX-License-Identifier: Apache-2.0
//! The tools and the kept or removed pieces of a `ByTools` split.

use cadmpeg_core::text::NonBlankString;

use super::{
    assert_finding, assert_no_finding_containing, entity, feature, id, named, pick, split_by_tools,
    with,
};
use crate::design::feature::FeatureOperation;
use crate::design::names::{CodecId, NameKind, NativeName};
use crate::design::ops::body::{Kept, SplitMode, SplitTool};
use crate::design::refs::EntityRef;
use crate::design::selection::{Fragment, PickDomain, PickTarget, Picked};
use crate::document::CadIr;

fn split_by(tools: Vec<Picked>) -> FeatureOperation {
    let FeatureOperation::Split(mut split) =
        split_by_tools(Some(named(vec![entity(NameKind::Body, 1)])))
    else {
        panic!("split_by_tools builds a split");
    };
    if let SplitMode::ByTools {
        tools: SplitTool::Geometry { tools: picks, .. },
        ..
    } = &mut split.mode
    {
        *picks = named(tools);
    }
    FeatureOperation::Split(split)
}

#[test]
fn a_geometry_split_tool_is_not_one_datum_pick_alone() {
    let message = "SplitTool::Geometry picks one datum or principal entity alone";
    let datum = || {
        pick(PickTarget::Datum {
            feature: feature("plane"),
            part: None,
        })
    };
    assert_finding(&with(split_by(vec![datum()])), message);
    assert_no_finding_containing(
        &with(split_by(vec![datum(), entity(NameKind::Face, 2)])),
        message,
    );
    assert_no_finding_containing(&with(split_by(vec![entity(NameKind::Face, 2)])), message);
}

/// A split that removes `pieces`.
fn removing(pieces: Vec<Picked>) -> CadIr {
    let FeatureOperation::Split(mut split) =
        split_by_tools(Some(named(vec![entity(NameKind::Body, 1)])))
    else {
        panic!("split_by_tools builds a split");
    };
    if let SplitMode::ByTools { kept, .. } = &mut split.mode {
        *kept = Some(Kept::Pieces {
            keep: None,
            remove: Some(Box::new(named(pieces))),
        });
    }
    with(FeatureOperation::Split(split))
}

fn piece(of: Picked, index: u32, count: u32) -> Picked {
    Picked {
        domain: Some(PickDomain::Fragment(Fragment::of(index, count))),
        ..of
    }
}

const PIECES: &str = "piece picks of one entity in one list";

#[test]
fn the_pieces_of_each_face_share_the_count_of_that_face() {
    let face = |index| entity(NameKind::Face, index);
    let (two, three) = (piece(face(1), 1, 2), piece(face(2), 0, 3));
    let last = piece(face(2), 2, 3);
    assert_no_finding_containing(
        &removing(vec![two.clone(), three.clone(), last.clone()]),
        PIECES,
    );
    assert_finding(&removing(vec![two, three, piece(face(2), 1, 2)]), PIECES);
    assert_finding(&removing(vec![last, piece(face(1), 2, 2)]), PIECES);
}

/// Each native pick has the name of its piece, and `resolved` names the face.
#[test]
fn native_pieces_of_one_resolved_face_share_one_count() {
    let native = |name: &str, face: &str, index, count| {
        let of = Picked {
            native: Some(NativeName::text(
                CodecId::new("test").unwrap(),
                NonBlankString::new(name).unwrap(),
            )),
            resolved: Some(vec![EntityRef::Face(id("face", face))]),
            ..pick(PickTarget::Native { within: None })
        };
        piece(of, index, count)
    };
    let (two, three) = (native("200", "a", 0, 2), native("201", "b", 0, 3));
    assert_no_finding_containing(
        &removing(vec![two.clone(), three.clone(), native("202", "b", 2, 3)]),
        PIECES,
    );
    assert_finding(
        &removing(vec![two, three, native("202", "b", 1, 2)]),
        PIECES,
    );
}
