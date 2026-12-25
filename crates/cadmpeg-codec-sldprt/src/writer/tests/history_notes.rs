// SPDX-License-Identifier: Apache-2.0
//! Notes of the Keywords history beside the PMI of a SWIFT block: each is kept
//! and charged by the stream that holds it.

use cadmpeg_test_support::ids::mint;
use std::io::Cursor;

use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::pmi::{PmiAnnotation, PmiDefinition, Presentation, PresentationForm};
use cadmpeg_ir::report::export::WritePath;
use cadmpeg_ir::report::loss::LossNote;

use crate::test_support::container::{make_block, native_envelope_fixture, sldprt_with_body};
use crate::test_support::parasolid::triangle_body;
use crate::test_support::swift::{note_and_swift_fixture, NOTE_KEYWORDS};
use crate::SldprtCodec;

const NOTE: &str = "sldprt:history:note#";
const DIMENSION: &str = "sldprt:model:pmi#A8";

fn decoded(source: &[u8]) -> cadmpeg_test_support::EditableDecodeResult {
    SldprtCodec
        .decode(
            &mut Cursor::new(native_envelope_fixture(source)),
            &DecodeOptions::default(),
        )
        .unwrap()
        .into()
}

/// The PMI charges of a write of `source` after `edit`, and the PMI a decode
/// of the written file states.
fn written(
    source: &[u8],
    edit: impl FnOnce(&mut Vec<PmiAnnotation>),
) -> (Vec<(String, String)>, Vec<PmiAnnotation>) {
    let mut decoded = decoded(source);
    edit(&mut decoded.ir_mut().model.pmi);
    // A PMI edit alone, or none, must not decide whether the part is replayed.
    decoded.ir_mut().geometry.bodies[0].name = Some("Renamed".into());
    let plan = SldprtCodec
        .plan(EncodeInput::new(
            decoded.ir(),
            Some(decoded.source_fidelity()),
        ))
        .unwrap();
    assert!(
        matches!(plan.report().write_path(), WritePath::Patched { .. }),
        "{:?}",
        plan.report().write_path()
    );
    let charges = charges(&plan.report().losses);
    let mut bytes = Vec::new();
    plan.write_to(&mut bytes).unwrap();
    let reread = SldprtCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap();
    (charges, reread.ir().model.pmi.clone())
}

fn charges(losses: &[LossNote]) -> Vec<(String, String)> {
    losses
        .iter()
        .map(|loss| (loss.code.local_code().to_owned(), loss.message.clone()))
        .filter(|(code, _)| code == "writer.pmi-omitted" || code == "edit.dropped")
        .collect()
}

/// What `pmi` states, without the identity a note takes from its place in the
/// file.
fn shown(pmi: &[PmiAnnotation]) -> Vec<(Option<&str>, &PmiDefinition)> {
    pmi.iter()
        .map(|pmi| (pmi.name.as_deref(), &pmi.definition))
        .collect()
}

fn presentation(note: &mut PmiAnnotation) -> &mut Presentation {
    let PmiDefinition::Presentation(presentation) = &mut note.definition else {
        panic!("a presentation");
    };
    presentation
}

/// Asserts that `charges` is one charge of `code` that names `named` and not
/// `unnamed`.
fn assert_names(charges: &[(String, String)], code: &str, named: &str, unnamed: &str) {
    let [(charged, message)] = charges else {
        panic!("one charge: {charges:?}");
    };
    assert_eq!(charged, code);
    assert!(message.contains(named), "{message}");
    assert!(!message.contains(unnamed), "{message}");
}

#[test]
fn a_history_note_is_a_presentation_without_a_placement() {
    let decoded = decoded(&note_and_swift_fixture());
    let [note, dimension] = &decoded.ir().model.pmi[..] else {
        panic!("a note and a dimension");
    };
    assert_eq!(dimension.id.as_str(), DIMENSION);
    let mut note = note.clone();
    let native_ref = note
        .native_ref
        .as_ref()
        .map(cadmpeg_ir::ids::Identity::as_str)
        .unwrap();
    let key = native_ref.strip_prefix("sldprt:history:feature#").unwrap();
    assert_eq!(note.id.as_str(), format!("{NOTE}{key}"));
    assert_eq!(note.name.as_deref(), Some("Note1"));
    assert_eq!(presentation(&mut note).form, Some(PresentationForm::Note));
    assert_eq!(
        presentation(&mut note).text.as_deref(),
        Some("REMOVE ALL BURRS")
    );
    assert_eq!(presentation(&mut note).placement, None);
    let report = cadmpeg_ir::validate::validate_neutral(decoded.ir()).unwrap();
    assert!(
        !report
            .findings
            .iter()
            .any(|finding| finding.entity.as_deref() == Some(note.id.as_str())),
        "{:?}",
        report.findings
    );
}

#[test]
fn unedited_notes_and_swift_pmi_are_kept_and_not_charged() {
    for source in [note_and_swift_fixture(), note_fixture()] {
        let before = decoded(&source).ir().model.pmi.clone();
        let (charges, after) = written(&source, |_| {});
        assert!(charges.is_empty(), "{charges:?}");
        assert_eq!(shown(&after), shown(&before));
    }
}

fn note_fixture() -> Vec<u8> {
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(0x42, "swXmlContents/KeyWords", NOTE_KEYWORDS));
    source
}

#[test]
fn an_edited_note_is_named_and_the_swift_block_is_not() {
    let before = decoded(&note_and_swift_fixture()).ir().model.pmi.clone();
    let (charges, after) = written(&note_and_swift_fixture(), |pmi| {
        presentation(&mut pmi[0]).text = Some("BREAK ALL EDGES".into());
    });
    assert_names(&charges, "edit.dropped", NOTE, DIMENSION);
    assert_eq!(shown(&after), shown(&before));
}

#[test]
fn a_removed_note_is_named_and_the_swift_block_is_not() {
    let (charges, after) = written(&note_and_swift_fixture(), |pmi| {
        pmi.remove(0);
    });
    assert_names(&charges, "edit.dropped", NOTE, DIMENSION);
    assert_eq!(after.len(), 2);
}

#[test]
fn edited_swift_pmi_is_named_and_the_note_is_not() {
    let edits: [fn(&mut Vec<PmiAnnotation>); 2] = [
        |pmi| pmi[1].name = Some("Edited".into()),
        |pmi| pmi[1].visible = Some(false),
    ];
    for edit in edits {
        let (charges, _) = written(&note_and_swift_fixture(), edit);
        assert_names(&charges, "edit.dropped", DIMENSION, NOTE);
    }
    let (charges, _) = written(&note_and_swift_fixture(), |pmi| {
        pmi.remove(1);
    });
    assert_names(&charges, "edit.dropped", "SWIFT PMI", NOTE);
}

#[test]
fn an_added_note_is_omitted_by_name() {
    for source in [note_and_swift_fixture(), note_fixture()] {
        let before = decoded(&source).ir().model.pmi.clone();
        let (charges, after) = written(&source, |pmi| {
            let mut added = pmi[0].clone();
            added.id = mint::<cadmpeg_ir::ids::PmiId>("user:model:pmi#added");
            added.native_ref = None;
            pmi.push(added);
        });
        assert_names(&charges, "writer.pmi-omitted", "user:model:pmi#added", NOTE);
        assert_eq!(shown(&after), shown(&before));
    }
}

#[test]
fn a_write_without_the_source_omits_the_notes_and_the_swift_pmi() {
    let decoded = decoded(&note_and_swift_fixture());
    let plan = SldprtCodec
        .plan(EncodeInput::new(decoded.ir(), None))
        .unwrap();
    let [(code, message)] = &charges(&plan.report().losses)[..] else {
        panic!("one charge: {:?}", plan.report().losses);
    };
    assert_eq!(code, "writer.pmi-omitted");
    assert!(
        message.contains(NOTE) && message.contains(DIMENSION),
        "{message}"
    );
}
