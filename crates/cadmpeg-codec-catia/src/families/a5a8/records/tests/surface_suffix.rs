// SPDX-License-Identifier: Apache-2.0

use super::*;
use cadmpeg_ir::report::loss::LossNote;

/// The default surface tail with its parameter block replaced.
fn tail_with_parameters(parameters: [f64; 8]) -> Vec<u8> {
    use crate::layout::surface_terminal_span_tail as layout;
    let mut tail = a5_surface_tail();
    let values = parameters
        .into_iter()
        .flat_map(f64::to_le_bytes)
        .collect::<Vec<_>>();
    tail[layout::PARAMETERS..layout::FLAGS].copy_from_slice(&values);
    tail
}

fn replace_suffix(tail: &mut Vec<u8>, suffix: &[u8]) {
    tail.truncate(crate::layout::surface_terminal_span_tail::SUFFIX);
    tail.extend(suffix);
}

#[track_caller]
fn read_owned_surfaces(bytes: &[u8]) -> (Vec<FreeformSurface>, Vec<LossNote>) {
    let records = crate::wire::records::consolidated_records(bytes);
    let mut refusal = crate::nurbs::LaneRefusals::new();
    let surfaces = super::super::a5_owned_surfaces_from_records(bytes, &records, &mut refusal)
        .expect("read the owned surfaces");
    (surfaces, refusal.take_notes())
}

/// Losses of the one surface, with unit knots, whose tail holds these parameters and suffix.
#[track_caller]
fn unit_surface_notes(parameters: [f64; 8], suffix: &[u8], descending: bool) -> Vec<LossNote> {
    let mut tail = tail_with_parameters(parameters);
    if descending {
        tail[1] = 0x0d;
    }
    replace_suffix(&mut tail, suffix);
    let (surfaces, notes) = read_owned_surfaces(&a5_surface_stream_with_tail(&tail));
    assert_eq!(surfaces.len(), 1);
    assert_eq!(
        surfaces[0].geometry.u_knots().as_slice(),
        &[0.0, 0.0, 1.0, 1.0]
    );
    assert_eq!(
        surfaces[0].geometry.v_knots().as_slice(),
        &[0.0, 0.0, 1.0, 1.0]
    );
    notes
}

#[test]
fn owned_surface_suffix_reads_independent_axis_continuations() {
    for suffix in [
        vec![0x0d, 0x00, 0x05, 0x00, 0x07, 0x07],
        vec![0x05, 0x01, 0x09, 0x05, 0x01, 0x05, 0x07, 0x07],
        vec![0x04, 0x40, 0x01, 0x04, 0x41, 0x09, 0x00, 0x07, 0x07],
    ] {
        let mut tail = a5_surface_tail();
        replace_suffix(&mut tail, &suffix);
        assert_eq!(
            super::super::parse_surface_tail(&tail, 0, tail.len(), true),
            Some(tail.len())
        );
        tail.pop();
        assert_eq!(
            super::super::parse_surface_tail(&tail, 0, tail.len(), true),
            None
        );
    }
    for suffix in [
        vec![0x05, 0x02, 0x09, 0x05, 0x01, 0x05, 0x07, 0x07],
        vec![0x05, 0x01, 0x09, 0x05, 0x01, 0x04, 0x07, 0x07],
        vec![0x05, 0x00, 0x09, 0x00, 0x07, 0x07, 0x00],
    ] {
        assert!(super::super::owned_surface_suffix(&suffix).is_none());
    }
}

#[test]
fn owned_surface_reports_fixed_tail_parameters_outside_the_neutral_carrier() {
    let cases = [
        (
            [0.2_f64, 0.8, 0.0, 1.0, 1.0, 0.0, 1.0, 0.0],
            vec![0x01, 0, 0x01, 0, 0x07, 0x07],
            false,
        ),
        (
            [0.0, 1.0, 0.0, 1.0, 2.0, 3.0, 1.0, 0.0],
            vec![0x01, 0, 0x01, 0, 0x07, 0x07],
            false,
        ),
    ];
    for (parameters, suffix, descending) in cases {
        let notes = unit_surface_notes(parameters, &suffix, descending);
        assert_eq!(notes.len(), 1);
        assert_eq!(
            notes[0].code.local_code(),
            "geometry.surface-parameters-not-transferred"
        );
        assert!(notes[0].message.contains("Surface record at offset 0"));
        assert!(notes[0]
            .message
            .contains(&format!("local U limits {:?}", &parameters[..2])));
        assert!(notes[0]
            .message
            .contains(&format!("affine map coefficients {:?}", &parameters[4..])));
    }
}

#[test]
fn owned_surface_keeps_full_domain_identity_parameters_without_a_loss() {
    let (surfaces, notes) = read_owned_surfaces(&a5_surface_stream());
    assert_eq!(surfaces.len(), 1);
    assert!(notes.is_empty());

    // A 1-ULP IEEE-754 rounding residual on unit affine scales (0.9999999999999999)
    // is still an identity parameter map.
    let near_one = 1.0_f64 - f64::EPSILON * 0.5;
    let near_id = tail_with_parameters([0.0, 1.0, 0.0, 1.0, near_one, 0.0, near_one, 0.0]);
    let (near_surfaces, near_notes) = read_owned_surfaces(&a5_surface_stream_with_tail(&near_id));
    assert_eq!(near_surfaces.len(), 1);
    assert!(near_notes.is_empty());
}

#[test]
fn owned_surface_keeps_shifted_terminal_span_identity_parameters_without_a_loss() {
    let mut bytes = a5_surface_stream();
    // Shift distinct U knots from [0.0, 1.0] to [10.0, 11.0]; the tail keeps
    // local terminal-span limits [0.0, 1.0] with identity affine map.
    let u0_offset = bytes
        .windows(8)
        .position(|w| w == 0.0_f64.to_le_bytes())
        .expect("u0 knot");
    bytes[u0_offset..u0_offset + 8].copy_from_slice(&10.0_f64.to_le_bytes());
    bytes[u0_offset + 8..u0_offset + 16].copy_from_slice(&11.0_f64.to_le_bytes());
    let (surfaces, notes) = read_owned_surfaces(&bytes);
    assert_eq!(surfaces.len(), 1);
    assert_eq!(
        surfaces[0].geometry.u_knots().as_slice(),
        &[10.0, 10.0, 11.0, 11.0]
    );
    assert!(notes.is_empty());

    // Genuine trimmed sub-domain inside the terminal span still reports a loss.
    let trimmed = tail_with_parameters([0.2, 0.8, 0.0, 1.0, 1.0, 0.0, 1.0, 0.0]);
    let (_, trimmed_notes) = read_owned_surfaces(&a5_surface_stream_with_tail(&trimmed));
    assert_eq!(trimmed_notes.len(), 1);
}

#[test]
fn new_tail_forms_retain_the_surface_and_report_untransferred_chart_changes() {
    for (parameters, suffix, descending) in [
        (
            [3.0_f64, 1.0, 0.0, 1.0, 1.0, 0.0, 1.0, 0.0],
            vec![0x01, 0, 0x09, 0x01, 0x05, 0x07, 0x07],
            true,
        ),
        (
            [0.2, 0.8, 0.0, 1.0, 1.0, 0.0, 1.0, 0.0],
            vec![0x04, 0x40, 0x01, 0x04, 0x41, 0x09, 0x00, 0x07, 0x07],
            false,
        ),
        (
            [0.0, 1.0, 0.0, 1.0, 2.0, 3.0, 1.0, 0.0],
            vec![0x04, 0x40, 0x01, 0x04, 0x41, 0x09, 0x00, 0x07, 0x07],
            false,
        ),
    ] {
        let notes = unit_surface_notes(parameters, &suffix, descending);
        assert_eq!(notes.len(), 2);
        for code in [
            "geometry.surface-parameters-not-transferred",
            "geometry.surface-extrapolation-not-transferred",
        ] {
            assert_eq!(
                notes
                    .iter()
                    .filter(|note| note.code.local_code() == code)
                    .count(),
                1
            );
        }
    }
}

#[test]
fn owned_surface_reports_nonzero_extrapolation_descriptors_and_flags() {
    use crate::layout::surface_terminal_span_tail as layout;
    for (suffix, flags, expected) in [
        (
            vec![0x05, 0x01, 0x09, 0x05, 0x00, 0x07, 0x07],
            [1, 1, 1],
            "[(1, Some(2)), (1, None)]",
        ),
        (
            vec![0x04, 0x40, 0x01, 0x04, 0x41, 0x09, 0x00, 0x07, 0x07],
            [1, 1, 1],
            "[(64, Some(65)), (2, None)]",
        ),
        (
            vec![0x01, 0, 0x01, 0, 0x07, 0x07],
            [5, 5, 1],
            "flags [5, 5, 1]",
        ),
    ] {
        let mut tail = a5_surface_tail();
        tail[layout::FLAGS..layout::CONTINUATION].copy_from_slice(&flags);
        replace_suffix(&mut tail, &suffix);
        let (surfaces, notes) = read_owned_surfaces(&a5_surface_stream_with_tail(&tail));
        assert_eq!(surfaces.len(), 1);
        assert_eq!(notes.len(), 1);
        assert_eq!(
            notes[0].code.local_code(),
            "geometry.surface-extrapolation-not-transferred"
        );
        assert!(notes[0].message.contains(expected), "{}", notes[0].message);
    }
}
