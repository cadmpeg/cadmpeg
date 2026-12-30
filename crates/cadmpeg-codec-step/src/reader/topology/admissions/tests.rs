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

#[test]
fn admission_warning_names_the_bounded_exemplars_and_counts_the_rest() {
    let extra = 4;
    let note = { pcurve_admission_note(&admissions(NAMED + extra)) }.expect("warning fits policy");
    let message = note.message.as_str();

    assert!(
        message.contains(&format!("admits {} pcurve relation(s)", NAMED + extra)),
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
