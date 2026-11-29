// SPDX-License-Identifier: Apache-2.0
//! Losses for edits to sketches the native writer cannot restate.

use cadmpeg_ir::design::construction::InputReference;
use cadmpeg_ir::design::ops::sketch::SketchPlane;
use cadmpeg_ir::design::selection::Anchor;

use super::sketch::{make_unordered, scoped_sketches, timeline_less_sketches};
use super::write;

#[test]
fn unwritten_sketches_are_named_when_model_arenas_are_held() {
    let (source, _) = scoped_sketches();
    let (_, mut ir) = write(&source);
    make_unordered(&mut ir);
    assert!(ir.model.omitted_arenas_held());
    let (report, decoded) = write(&ir);
    for sketch in &ir.design.sketches {
        let written = decoded
            .design
            .sketches
            .iter()
            .any(|item| item.id == sketch.id);
        let named = report
            .losses
            .iter()
            .any(|loss| loss.message.contains(sketch.id.as_str()));
        assert_eq!(named, !written, "{}: {:#?}", sketch.id, report.losses);
    }
}

#[test]
fn unwritten_sketch_anchor_edit_is_reported() {
    let mut ir = timeline_less_sketches();
    let sketch = ir.design.sketches.first_mut().expect("a sketch");
    let SketchPlane::Placed(plane) = &mut sketch.plane else {
        panic!("placed sketch")
    };
    let Some(InputReference::Picks(selection)) = &mut plane.inputs[0].reference else {
        panic!("a selection")
    };
    assert_eq!(selection.at, Anchor::Input);
    selection.at = Anchor::Current;
    let id = sketch.id.clone();
    let (report, _) = write(&ir);
    assert!(
        report
            .losses
            .iter()
            .any(|loss| loss.code.local_code() == "edit.dropped"
                && loss.message.contains(id.as_str())),
        "{id}: {:#?}",
        report.losses
    );
}

#[test]
fn unwritten_sketch_owner_edit_is_reported() {
    let mut ir = timeline_less_sketches();
    let old_owner = ir.design.sketches[0].owner.clone();
    let new_owner = ir
        .design
        .features
        .iter()
        .find(|feature| feature.id != old_owner)
        .expect("another feature")
        .id
        .clone();
    let sketch = &mut ir.design.sketches[0];
    sketch.owner = new_owner;
    let id = sketch.id.clone();
    let (report, _) = write(&ir);
    assert!(
        report
            .losses
            .iter()
            .any(|loss| loss.code.local_code() == "edit.dropped"
                && loss.message.contains(id.as_str())),
        "{id}: {:#?}",
        report.losses
    );
}
