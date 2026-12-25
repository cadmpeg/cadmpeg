// SPDX-License-Identifier: Apache-2.0
use super::{pcurve_admission_note, PcurveAdmission};

/// Relations the warning names.
const NAMED: usize = 8;

fn admissions(count: usize) -> Vec<PcurveAdmission> {
    (0..cadmpeg_core::decode::u64_from_index(count))
        .map(|index| PcurveAdmission {
            curve: index,
            surface: 100 + index,
            coedge_use: 200 + index,
        })
        .collect()
}

/// The warning names the first `NAMED` relations in
/// decode order and gives the number of relations it does not name.
#[test]
fn admission_warning_names_the_bounded_exemplars_and_counts_the_rest() {
    let extra = 4;
    let note = { pcurve_admission_note(&admissions(NAMED + extra)) }
        .expect("warning fits policy");
    let message = note.message.as_str();

    assert!(
        message.contains(&format!(
            "admits {} pcurve relation(s)",
            NAMED + extra
        )),
        "{message}"
    );
    for index in 0..cadmpeg_core::decode::u64_from_index(NAMED) {
        assert!(
            message.contains(&format!(
                "curve #{index} on surface #{} at coedge use #{}",
                100 + index,
                200 + index
            )),
            "{message}"
        );
    }
    for index in cadmpeg_core::decode::u64_from_index(NAMED)
        ..cadmpeg_core::decode::u64_from_index(NAMED + extra)
    {
        assert!(
            !message.contains(&format!("curve #{index} on surface")),
            "{message}"
        );
    }
    assert!(
        message.ends_with(&format!(", and {extra} more")),
        "{message}"
    );
}

/// A count at the exemplar bound names every relation and counts no remainder.
#[test]
fn admission_warning_at_the_exemplar_bound_names_every_relation() {
    let note = { pcurve_admission_note(&admissions(NAMED)) }
        .expect("warning fits policy");
    let message = note.message.as_str();

    assert!(
        message.contains(&format!(
            "admits {NAMED} pcurve relation(s)"
        )),
        "{message}"
    );
    assert!(
        message.ends_with(&format!(
            "curve #{} on surface #{} at coedge use #{}",
            NAMED - 1,
            100 + NAMED - 1,
            200 + NAMED - 1
        )),
        "{message}"
    );
}

/// A document with no admitted relation reports no admission warning.
#[test]
fn no_admitted_relation_reports_no_admission_warning() {
    assert!(pcurve_admission_note(&[]).is_none());
}

#[test]
fn pcurve_warning_retains_exact_text_without_intermediate_buffers() {
    let note = pcurve_admission_note(&admissions(1)).expect("warning fits");
    assert_eq!(note.message, "a finite endpoint and locus witness admits 1 pcurve relation(s); global model-space point-set equality and direction are unproved: curve #0 on surface #100 at coedge use #200");
}
