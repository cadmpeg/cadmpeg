// SPDX-License-Identifier: Apache-2.0

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::pmi::{PmiDefinition, PresentationForm};

use crate::loss::CreoLossCode;

#[test]
fn a_note_without_neutral_attributes_reads_its_complete_notes_row() {
    let elements=b"\xe0\x00annot_elems\0\xf2\xf8\x01\xf7\x05\xfb\xe3\xe0\x00AE_Header\0\xe2\xe0\x00AE_Item\0\xe2\xe0\x01AE_Id\0\x07\xe0\x01AE_Type\0\x03\xe0\x01AE_Attr\0\xf1\xf8\x02\x00\xe4\xe0\x00AE_Annot\0\xe2\xe0\x01Annot_Id\0\x00\xe0\x01Annot_Type\0\x44\xe0\x00AE_Appl\0\xe2\xe0\x01Appl_Id\0\xf6\xe0\x01Appl_Type\0\xf6\xe0\x00AE_Owner\0\xe2\xe0\x01Owner_Type\0\x03\xe0\x01Owner_Id\0\x01\xe0\x01Owner_Sub_Id\0\x01\xe0\x00AE_GenInfo\0\xe2\xe0\x00AE_trf\0\xe1\xf2\xf7\x05\xe3";
    let note=b"\xe0\x00notes\0\xf8\x01\xf7\x02\xfb\xe3\xe2\xe2Note_0\0\x01\x0f\x00\xe4\xe2\x18\xf6\xf8\x01\xf7\x0b\xfb\xe2\xf8\x01\xf7\x0c\xfb\xe2\x12WHOLE NOTE\0\x10\xe2\x10\x10\xe3\x00\xe3\x0b\x00\xf6\x18\xe5\x00\xe4\xe4\xe4\x00\xf3";
    for (valid, ambiguous) in [(true, false), (false, false), (true, true)] {
        let mut elements = elements.to_vec();
        if ambiguous {
            let count = elements
                .iter()
                .position(|byte| *byte == 0xf8)
                .expect("element header")
                .checked_add(1)
                .expect("count offset");
            *elements.get_mut(count).expect("element count") = 2;
            elements.extend_from_slice(
                b"\xe2\xe2\x08\x03\x00\xe4\xe2\x00\x44\xe2\xf6\xf6\xe2\x03\x01\x01\xe2\xe1",
            );
        }
        let mut note = note.to_vec();
        if !valid {
            let position = note
                .windows(2)
                .position(|bytes| bytes == b"\xe2\x12")
                .expect("text type")
                .checked_add(1)
                .expect("offset");
            *note.get_mut(position).expect("text type") = 0x11;
        }
        let source =
            crate::test_support::build_prt("notes", &[("BasFullData", elements), ("Notes", note)]);
        let result = crate::CreoCodec
            .decode(&mut Cursor::new(source), &DecodeOptions::default())
            .expect("synthetic Notes decode");
        let pmi = result
            .ir()
            .model
            .pmi
            .iter()
            .find(|item| item.id.as_str() == "creo:annotation:pmi#3:7");
        if valid && !ambiguous {
            let PmiDefinition::Presentation(shown) = &pmi.expect("note").definition else {
                panic!("note presentation")
            };
            assert_eq!(shown.text.as_deref(), Some("WHOLE NOTE"));
            assert_eq!(shown.form, Some(PresentationForm::Note));
            assert!(!result.report().losses.iter().any(|loss| loss.code
                == CreoLossCode::PmiNoteTargetUnresolved.kind()
                || loss.code == CreoLossCode::PmiNoteTextUnresolved.kind()));
        } else {
            assert!(pmi.is_none());
            assert!(result
                .report()
                .losses
                .iter()
                .any(|loss| loss.code == CreoLossCode::PmiNoteTextUnresolved.kind()));
        }
        if ambiguous {
            assert!(result
                .report()
                .losses
                .iter()
                .any(|loss| loss.code == CreoLossCode::PmiNoteOwnerUnresolved.kind()));
        }
    }
}

#[test]
fn symbols_keep_their_names_and_charge_unread_definition_geometry() {
    let elements=b"\xe0\x00annot_elems\0\xf8\x01\xf7\x05\xfb\xe3\xe0\x00AE_Header\0\xe2\xe0\x00AE_Item\0\xe2\xe0\x01AE_Id\0\x07\xe0\x01AE_Type\0\x03\xe0\x01AE_Attr\0\xf8\x02\x00\xe4\xe0\x00AE_Annot\0\xe2\xe0\x01Annot_Id\0\x00\xe0\x01Annot_Type\0\x4c\xe0\x00AE_trf\0\xe1\xf2\xf7\x05\xe3";
    let prefix=b"\xe0\x00attributes\0\xf4\x05\xf8\x02\xf7\x1b\xfb\xe3\xe0\x0aname\0PART_NUMBER\0\xe0\x00value\0\xe2\xe0\x01type\0\x33\xe0\x0avalue(s_val)\0PART\0\xe0\x01ref_id\0\xf1\xf6\xe0\x01ref_type\0\x02\xe0\x0aref_name\0\xe1\xe0\x0aunit\0\xe1\xe0\x01designated\0\x01\xf1\xf7\x1b";
    for (name, valid) in [(b"DETAIL_CIRCLE".as_slice(), true), (b"", false)] {
        let mut neutral = prefix.to_vec();
        neutral.extend_from_slice(b"\xe3PTC_SYMBOL_NAME\0\xe2\x33");
        neutral.extend_from_slice(name);
        neutral.extend_from_slice(b"\0\x07\x03\xe1\xe1\x00");
        let source = crate::test_support::build_prt(
            "symbol",
            &[("BasFullData", elements.to_vec()), ("NeuPrtSld", neutral)],
        );
        let result = crate::CreoCodec
            .decode(&mut Cursor::new(source), &DecodeOptions::default())
            .expect("symbol decode");
        let symbol = result
            .ir()
            .model
            .pmi
            .iter()
            .find(|item| item.id.as_str() == "creo:annotation:pmi#3:7");
        assert_eq!(symbol.is_some(), valid);
        if let Some(symbol) = symbol {
            let PmiDefinition::Presentation(shown) = &symbol.definition else {
                panic!("symbol")
            };
            assert_eq!(shown.form, Some(PresentationForm::Symbol));
            assert!(symbol.native_options.contains_key("creo:symbol_name"));
        }
        assert!(result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == CreoLossCode::PmiSymbolUnresolved.kind()));
    }
}

#[test]
fn unselected_note_rows_of_each_type_share_one_loss() {
    let row = |kind| {
        let mut row = b"\xe3\xe2\xe2Note_0\0".to_vec();
        row.push(kind);
        row.extend_from_slice(b"\x0f\x00\xe4\xe2\x18\xf6\xf8\x01\xf7\x0b\xfb\xe2\xf8\x01\xf7\x0c\xfb\xe2\x12WHOLE NOTE\0\x10\xe2\x10\x10\xe3\x00\xe3\x0b\x00\xf6\x18\xe5\x00\xe4\xe4\xe4\x00");
        row
    };
    for kinds in [&[1][..], &[2], &[1, 2]] {
        let count = u8::try_from(kinds.len()).expect("few notes");
        let mut notes = b"\xe0\x00notes\0\xf8".to_vec();
        notes.extend_from_slice(&[count, 0xf7, 0x02, 0xfb]);
        for kind in kinds {
            notes.extend(row(*kind));
        }
        notes.push(0xf3);
        let source = crate::test_support::build_prt("unselected-note", &[("Notes", notes)]);
        let result = crate::CreoCodec
            .decode(&mut Cursor::new(source), &DecodeOptions::default())
            .expect("unselected note decode");
        assert!(result.ir().model.pmi.is_empty());
        let reported: Vec<_> = result
            .report()
            .losses
            .iter()
            .filter(|loss| loss.code == CreoLossCode::PmiNoteOwnerUnresolved.kind())
            .collect();
        let [loss] = reported.as_slice() else {
            panic!("one loss for all unselected notes")
        };
        for (slot, kind) in kinds.iter().enumerate() {
            assert!(loss.message.contains(&format!("{slot} (type {kind})")));
        }
    }
}
