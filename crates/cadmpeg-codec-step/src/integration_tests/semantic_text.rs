// SPDX-License-Identifier: Apache-2.0
//! The notes that the NIST MBE PMI STEP specimens in `corpus/nist-pmi/step`
//! state as semantic text.

use std::collections::BTreeMap;

use cadmpeg_ir::pmi::{PmiAnnotation, PmiDefinition, PmiTarget};
use cadmpeg_ir::CadIr;

use super::nist_pmi_conformance::decode_specimen;
use crate::loss::StepLossCode;
use crate::test_support::assert_valid;
use crate::test_support::exchange::{decode_source, written_step};
use crate::StepSchema;

const CTC_01: &str = "nist_ctc_01_asme1_ap242-e1.stp";
const CTC_02: &str = "nist_ctc_02_asme1_ap242-e2.stp";
const CTC_04: &str = "nist_ctc_04_asme1_ap242-e1.stp";
const FTC_06: &str = "nist_ftc_06_asme1_ap242-e2.stp";
const FTC_07: &str = "nist_ftc_07_asme1_ap242-e2.stp";
const FTC_10: &str = "nist_ftc_10_asme1_ap242-e2.stp";

/// The property of each short note, its text, and the number and kind of its
/// targets.
type Short = (u64, &'static str, usize, &'static str);

/// The notes of a specimen: the short ones, and the general note by its
/// property, its number of lines, and its last line that is not empty.
struct Notes {
    specimen: &'static str,
    short: &'static [Short],
    general: Option<(u64, usize, &'static str)>,
    dimensions: usize,
}

const NOTES: [Notes; 6] = [
    Notes {
        specimen: CTC_01,
        short: &[(4340, "B", 1, "edge"), (4341, "A", 1, "edge")],
        general: None,
        dimensions: 0,
    },
    Notes {
        specimen: CTC_02,
        short: &[(22229, "#{diameter}85", 2, "face")],
        general: Some((22163, 14, "      DIMENSIONING AND TOLERANCING.")),
        dimensions: 0,
    },
    Notes {
        specimen: CTC_04,
        short: &[
            (20358, "A", 1, "face"),
            (20386, "\u{2334}", 8, "face"),
            (20414, "C", 2, "face"),
            (20442, "B", 2, "face"),
        ],
        general: None,
        dimensions: 0,
    },
    Notes {
        specimen: FTC_06,
        short: &[
            (9730, "2X 1.00 : 3.00 #{conical-taper}", 4, "face"),
            (9774, "4X INDIVIDUALLY", 6, "face"),
            (9776, " ", 4, "face"),
            (9778, "#{counterbore}", 4, "face"),
            (9788, "#{counterbore}", 8, "face"),
            (9816, "#{slope}1.00 : 2.00", 1, "face"),
        ],
        general: Some((9870, 22, "5. UNITS: INCHES.")),
        dimensions: 0,
    },
    Notes {
        specimen: FTC_07,
        short: &[
            (16280, "F1.2", 1, "face"),
            (16308, "F1.1", 1, "face"),
            (16337, "2 SURFACES\nF1.1 AND F1.2", 2, "face"),
            (16366, "4 COPLANAR\nSURFACES", 4, "face"),
            (16395, "D", 1, "product"),
            (16423, "\u{f055}", 6, "face"),
            (16453, "4 COPLANAR SURFACES\nSIM REQT", 4, "face"),
            (16482, "\u{2334}", 8, "face"),
            (16512, "INNER AND OUTER RADII\nOF ENTIRE GROOVE", 32, "face"),
        ],
        general: Some((16253, 33, "6. UNITS: INCHES")),
        dimensions: 5,
    },
    Notes {
        specimen: FTC_10,
        short: &[
            (20787, "4", 16, "face"),
            (20824, "4X R0.15 MAX", 4, "edge"),
            (20844, "F65", 1, "face"),
            (20899, "4X R0.2\nMAX", 8, "edge"),
            (20920, "3 COPLANAR\nSURFACES", 3, "face"),
            (20940, "INDICATED AREA", 2, "face"),
            (20960, "4", 2, "face"),
            (20980, "4", 2, "face"),
            (21000, "4", 2, "face"),
            (21020, "4", 6, "face"),
            (21040, "INDICATED AREA", 2, "face"),
            (21060, "F81", 1, "face"),
        ],
        general: Some((20768, 34, "6. UNITS: MILLIMETERS")),
        dimensions: 5,
    },
];

fn text(annotation: &PmiAnnotation) -> Option<&str> {
    match &annotation.definition {
        PmiDefinition::Note { text } => Some(text),
        _ => None,
    }
}

fn kind(target: &PmiTarget) -> &'static str {
    match target {
        PmiTarget::Face { .. } => "face",
        PmiTarget::Edge { .. } => "edge",
        PmiTarget::Product { .. } => "product",
        PmiTarget::Unresolved { .. } => "unresolved",
        other => panic!("{other:?}"),
    }
}

/// The presentations that depict `note`, by name.
fn drawn<'a>(ir: &'a CadIr, note: &PmiAnnotation) -> Vec<&'a PmiAnnotation> {
    let annotations = ir.model.pmi.iter();
    annotations
        .filter(|annotation| match &annotation.definition {
            PmiDefinition::Presentation(presentation) => presentation.semantics.contains(&note.id),
            _ => false,
        })
        .collect()
}

/// Each note by its text, name, targets and the names of its presentations,
/// with the number of notes that agree in all of them.
fn stated(ir: &CadIr) -> BTreeMap<(String, String), usize> {
    let mut notes = BTreeMap::new();
    for note in &ir.model.pmi {
        if let Some(text) = text(note) {
            let targets = note.targets.iter().map(|target| kind(&target.entity));
            let drawn = drawn(ir, note).into_iter().map(|row| row.name.clone());
            let rest = format!(
                "{:?} {:?} {:?}",
                note.name,
                targets.collect::<Vec<_>>(),
                drawn.collect::<Vec<_>>()
            );
            *notes.entry((text.to_owned(), rest)).or_default() += 1;
        }
    }
    notes
}

#[test]
fn each_specimen_states_its_notes_on_their_targets_with_their_presentations() {
    for specimen in &NOTES {
        let name = specimen.specimen;
        let ir = decode_specimen(name).ir();
        let notes = ir.model.pmi.iter().filter(|row| text(row).is_some());
        let notes = notes
            .map(|note| {
                let (_, property) = note.id.as_str().rsplit_once('#').expect("instance");
                (property.parse::<u64>().expect("instance"), note)
            })
            .collect::<BTreeMap<_, _>>();
        let general = usize::from(specimen.general.is_some());
        assert_eq!(notes.len(), specimen.short.len() + general, "{name}");
        for (property, expected, count, target) in specimen.short {
            let note = notes[property];
            assert_eq!(text(note), Some(*expected), "{name} #{property}");
            let kinds = note.targets.iter().map(|target| kind(&target.entity));
            assert_eq!(
                kinds.collect::<Vec<_>>(),
                vec![*target; *count],
                "{name} #{property}"
            );
        }
        if let Some((property, lines, last)) = specimen.general {
            let text = text(notes[&property]).expect("text");
            assert!(text.starts_with("NOTES (UNLESS OTHERWISE SPECIFIED):\n"));
            assert_eq!(text.split('\n').count(), lines, "{name}");
            assert_eq!(text.trim_end_matches('\n').rsplit('\n').next(), Some(last));
        }
        for (property, note) in &notes {
            assert_eq!(drawn(ir, note).len(), 1, "{name} #{property}");
        }
    }
}

#[test]
fn each_dimension_that_a_specimen_states_as_text_is_charged() {
    for specimen in &NOTES {
        let losses = &decode_specimen(specimen.specimen).report().losses;
        let of = |code: StepLossCode| {
            let losses = losses.iter().filter(move |loss| loss.code == code.kind());
            losses.map(|loss| loss.message.as_str()).collect::<Vec<_>>()
        };
        let dimensions = of(StepLossCode::PmiDimensionTextUnread);
        assert_eq!(dimensions.len(), specimen.dimensions);
        for index in 1..=specimen.dimensions {
            let label = format!("'Oriented Linear Dimension.{index}'");
            let named = dimensions.iter().filter(|text| text.contains(&label));
            assert_eq!(named.count(), 1, "{label}: {dimensions:?}");
        }
        assert_eq!(of(StepLossCode::PmiNoteUnread), [""; 0]);
    }
}

#[test]
fn a_general_note_keeps_its_lines_in_the_order_of_the_file() {
    let ir = decode_specimen(FTC_10).ir();
    let mut notes = ir.model.pmi.iter().filter_map(text);
    let note = notes.find(|text| text.contains('\n') && text.starts_with("NOTES"));
    let lines = note
        .expect("a general note")
        .split('\n')
        .collect::<Vec<_>>();
    assert_eq!(lines.len(), 34);
    let starts = lines.iter().enumerate();
    let starts = starts.filter(|(_, line)| line.starts_with(|first: char| first.is_ascii_digit()));
    let starts = starts.map(|(index, line)| (index, &line[..2]));
    assert_eq!(
        starts.collect::<Vec<_>>(),
        [
            (2, "1."),
            (6, "2."),
            (16, "3."),
            (24, "4."),
            (30, "5."),
            (33, "6.")
        ]
    );
}

#[test]
fn the_presentation_of_a_note_is_its_callout() {
    let ir = decode_specimen(FTC_10).ir();
    let mut annotations = ir.model.pmi.iter();
    let note = annotations.find(|row| text(row) == Some("4X R0.15 MAX"));
    let [callout] = drawn(ir, note.expect("the note"))[..] else {
        panic!("one presentation");
    };
    assert_eq!(callout.id.as_str(), "step:presentation:pmi#20832");
}

#[test]
fn the_notes_of_each_specimen_read_back_from_ap242() {
    for specimen in &NOTES {
        let source = decode_specimen(specimen.specimen).ir();
        let (written, report) = written_step(source, StepSchema::Ap242Edition3);
        let dropped = report.losses.iter();
        let dropped = dropped.filter(|loss| {
            loss.code == StepLossCode::PmiAnnotationNotWritten.kind()
                && loss.message.contains("note")
        });
        assert_eq!(dropped.count(), 0, "{}", specimen.specimen);
        let back = decode_source(written);
        assert_valid(back.ir());
        assert_eq!(stated(back.ir()), stated(source), "{}", specimen.specimen);
    }
}

#[test]
fn ap214_charges_each_note_of_a_specimen() {
    for specimen in &NOTES {
        let source = decode_specimen(specimen.specimen).ir();
        let (_, report) = written_step(source, StepSchema::Ap214);
        for note in source.model.pmi.iter().filter(|row| text(row).is_some()) {
            let named = report.losses.iter().filter(|loss| {
                loss.code == StepLossCode::PmiAnnotationNotWritten.kind()
                    && loss.message.contains(&format!("{} ", note.id))
            });
            assert_eq!(named.count(), 1, "{} {}", specimen.specimen, note.id);
        }
    }
}
