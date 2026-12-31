// SPDX-License-Identifier: Apache-2.0

use super::*;

fn attribute(text: &[u8]) -> Attribute<'_> {
    Attribute {
        name: NOTE_TEXT,
        value: Value::Text(text),
        owner: Some(7),
        negative_owner: false,
        owner_type: Some(219),
        unit: b"",
        offset: 17,
        end: 18,
    }
}

fn row(text: &str, dimensions: Vec<u32>) -> NoteRow {
    NoteRow {
        kind: 1,
        source_offset: 25,
        text: text.to_owned(),
        dimensions,
        unread_dimensions: false,
        leader: NoteLeader::Absent,
    }
}

#[test]
fn whole_rows_replace_truncated_attributes_but_disagreement_keeps_the_attribute() {
    let stored = attribute(b"A");
    let mut losses = Vec::new();
    let read = read_note(
        Some(&stored),
        Some(&row("A", Vec::new())),
        "219:7",
        &mut losses,
    )
    .expect("whole row");
    assert_eq!(read.text.as_deref(), Some("A"));
    assert_eq!(read.source, ("Notes", 25));
    assert!(losses.is_empty());
    let read = read_note(
        Some(&stored),
        Some(&row("B", Vec::new())),
        "219:7",
        &mut losses,
    )
    .expect("attribute fallback");
    assert_eq!(read.text.as_deref(), Some("A"));
    assert_eq!(read.source, ("NeuPrtSld", 17));
    assert!(losses
        .iter()
        .any(|note| note.code == CreoLossCode::PmiNoteTextUnresolved.kind()));
    let prefix = "N".repeat(ATTRIBUTE_TEXT_LIMIT);
    let attribute = attribute(prefix.as_bytes());
    let whole = format!("{prefix}\nSECOND LINE");
    let read = read_note(
        Some(&attribute),
        Some(&row(&whole, Vec::new())),
        "219:7",
        &mut Vec::new(),
    )
    .expect("full text");
    assert_eq!(read.text.as_deref(), Some(whole.as_str()));
    let mut losses = Vec::new();
    read_note(Some(&attribute), None, "219:7", &mut losses).expect("partial text retained");
    assert!(losses
        .iter()
        .any(|note| note.code == CreoLossCode::PmiNoteTextUnresolved.kind()));
}

#[test]
fn formatting_marks_and_rendered_dimension_references_require_agreement() {
    assert_eq!(
        attribute_text("{0:↧}@[2X@]".as_bytes())
            .expect("formatted text")
            .content,
        "↧2X"
    );
    let bad = attribute_text(b"{x:content}").expect("stored text retained");
    assert_eq!(bad.content, "{x:content}");
    assert!(!bad.formatted);
    assert!(attribute_text(b"\xff").is_none());
    let attr = attribute_text(b"4X &ad11 X &ad12").expect("value references");
    assert!(agrees(&attr, &row("4X .03 X .03", vec![11, 12])));
    assert!(!agrees(&attr, &row("4X .03 X .03", vec![12, 11])));
    assert!(!agrees(&attr, &row("2X .03 X .03", vec![11, 12])));
}

#[test]
fn only_surface_to_face_resolution_charges_a_note_target_assumption() {
    let mut ir = CadIr::empty();
    let mut losses = Vec::new();
    assert!(note_target(NoteLeader::Absent, &ir, "219:7", &mut losses).is_empty());
    assert!(losses.is_empty());
    let edge = EdgeId::try_from("creo:visibgeom:edge#1007").expect("edge");
    ir.geometry.edges.push(cadmpeg_ir::topology::Edge::new(
        edge.clone(),
        cadmpeg_ir::topology::EdgeCarrier::Free,
    ));
    assert_eq!(
        note_target(
            NoteLeader::Attached {
                reference_type: 1,
                id: 1007
            },
            &ir,
            "219:7",
            &mut losses
        ),
        [PmiTarget::Edge { edge }]
    );
    assert!(!losses
        .iter()
        .any(|note| note.code == CreoLossCode::PmiNoteTargetInferred.kind()));
    assert!(note_target(
        NoteLeader::Attached {
            reference_type: 1,
            id: 1011
        },
        &ir,
        "219:7",
        &mut Vec::new()
    )
    .is_empty());
    assert!(note_target(
        NoteLeader::Attached {
            reference_type: 0x25,
            id: 8
        },
        &ir,
        "219:7",
        &mut losses
    )
    .is_empty());
    assert!(!losses
        .iter()
        .any(|note| note.code == CreoLossCode::PmiNoteTargetInferred.kind()));
    ir.geometry
        .surfaces
        .push(super::super::targets::tests::cylinder_surface(
            "creo:visibgeom:surface#8",
            0.0,
        ));
    super::super::targets::tests::visible_face(&mut ir, "8", "creo:visibgeom:surface#8");
    assert_eq!(
        note_target(
            NoteLeader::Attached {
                reference_type: 0x25,
                id: 8
            },
            &ir,
            "219:7",
            &mut losses
        )
        .len(),
        1
    );
    assert!(losses
        .iter()
        .any(|note| note.code == CreoLossCode::PmiNoteTargetInferred.kind()));
    assert!(note_target(
        NoteLeader::Attached {
            reference_type: 0x16,
            id: 8
        },
        &ir,
        "219:7",
        &mut Vec::new()
    )
    .is_empty());
}

#[test]
fn agreement_preserves_word_boundaries_and_requires_readable_dimension_owners() {
    let text = attribute_text(b"FIRST SECOND").expect("attribute");
    assert!(agrees(&text, &row("FIRST\nSECOND", Vec::new())));
    assert!(!agrees(&text, &row("FIRSTSECOND", Vec::new())));
    let text = attribute_text(b"SIZE &ad11").expect("dimension attribute");
    let mut displayed = row("SIZE 3", vec![11]);
    assert!(agrees(&text, &displayed));
    displayed.unread_dimensions = true;
    assert!(!agrees(&text, &displayed));
}

#[test]
fn prefix_based_text_agreement_charges_only_the_assumed_path() {
    let prefix = "N".repeat(ATTRIBUTE_TEXT_LIMIT);
    for (stored, displayed, assumed) in [
        ("WHOLE", "WHOLE".to_owned(), false),
        (prefix.as_str(), format!("{prefix} CONTINUED"), true),
        ("SIZE &ad11", "SIZE 3".to_owned(), true),
    ] {
        let attribute = attribute(stored.as_bytes());
        let mut losses = Vec::new();
        let reading = read_note(
            Some(&attribute),
            Some(&row(&displayed, vec![11])),
            "219:7",
            &mut losses,
        )
        .expect("note");
        assert_eq!(reading.text.as_deref(), Some(displayed.as_str()));
        assert_eq!(
            losses
                .iter()
                .any(|loss| loss.code == CreoLossCode::PmiNoteTextAssumed.kind()),
            assumed
        );
    }
    let mut losses = Vec::new();
    let attribute = attribute(b"WHOLE");
    let reading = read_note(
        Some(&attribute),
        Some(&row("OTHER", Vec::new())),
        "219:7",
        &mut losses,
    )
    .expect("attribute fallback");
    assert_eq!(reading.text.as_deref(), Some("WHOLE"));
    assert!(!losses
        .iter()
        .any(|loss| loss.code == CreoLossCode::PmiNoteTextAssumed.kind()));
}
