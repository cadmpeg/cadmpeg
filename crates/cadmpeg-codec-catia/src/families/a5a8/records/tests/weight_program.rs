// SPDX-License-Identifier: Apache-2.0

use super::*;

#[test]
fn rational_rows_combine_partial_mirrors_leading_repeats_and_row_copies() {
    let mut bytes = vec![0x05, 0x05, 0x00, 0x02, 0x00];
    bytes.extend([1.0, 0.7, 1.3, 0.9].into_iter().flat_map(le_f64));
    bytes.push(0x02);
    bytes.extend([0x01, 0x02, 0x00]);
    bytes.extend(
        [1.1, 0.8, 1.2, 0.6, 1.4, 0.95, 1.05]
            .into_iter()
            .flat_map(le_f64),
    );
    let program_end = bytes.len();
    bytes.extend([0xaa, 0xbb]);
    let mut at = 0;
    let weights = super::super::a5_weights(&bytes, &mut at, 3, 8, bytes.len())
        .expect("bounded rational row program");
    assert_eq!(at, program_end);
    let values = weights
        .values
        .into_iter()
        .map(cadmpeg_ir::scalar::NonZeroReal::get)
        .collect::<Vec<_>>();
    assert_eq!(
        values,
        vec![
            1.0, 1.0, 1.0, 1.3, 0.9, 1.0, 0.7, 1.0, 1.0, 1.0, 1.0, 1.3, 0.9, 1.0, 0.7, 1.0, 1.1,
            1.2, 0.6, 0.95, 1.05, 1.4, 1.2, 0.8,
        ]
    );
    assert!(!weights.inferred);
}

#[test]
fn rational_rows_decode_literal_zero_command_and_row_copies() {
    let mut bytes = vec![0x00];
    bytes.extend([1.0, 0.8, 1.2, 0.9, 1.1, 1.0].into_iter().flat_map(le_f64));
    bytes.push(0x02);
    let mut at = 0;
    let weights = super::super::a5_weights(&bytes, &mut at, 2, 6, bytes.len())
        .expect("literal zero row and copy");
    assert_eq!(at, bytes.len());
    assert!(!weights.inferred);
    let values = weights
        .values
        .into_iter()
        .map(cadmpeg_ir::scalar::NonZeroReal::get)
        .collect::<Vec<_>>();
    assert_eq!(
        values,
        vec![1.0, 0.8, 1.2, 0.9, 1.1, 1.0, 1.0, 0.8, 1.2, 0.9, 1.1, 1.0]
    );
}

#[test]
fn rational_rows_retain_literal_middle_columns_and_unused_mirror_bits() {
    for mirror in [0x0003u16, 0xffff] {
        let mut bytes = vec![0x01];
        bytes.extend(mirror.to_le_bytes());
        bytes.extend([0.8, 1.2, 1.0].into_iter().flat_map(le_f64));
        let mut at = 0;
        let weights = super::super::a5_weights(&bytes, &mut at, 1, 5, bytes.len())
            .expect("bounded rational row program");
        assert_eq!(
            weights
                .values
                .into_iter()
                .map(cadmpeg_ir::scalar::NonZeroReal::get)
                .collect::<Vec<_>>(),
            vec![0.8, 1.2, 1.0, 1.2, 0.8]
        );
        assert_eq!(at, bytes.len());
    }
}

#[test]
fn rational_rows_bound_commands_repeats_and_literal_reads() {
    for bytes in [
        vec![0x02],
        vec![0x03],
        vec![0x05, 0, 0],
        vec![0x05, 0, 0, 4, 0],
    ] {
        assert!(super::super::a5_weights(&bytes, &mut 0, 1, 4, bytes.len()).is_none());
    }
    for value in [0.0, f64::NAN, f64::INFINITY] {
        let mut bytes = vec![0x05, 0, 0, 3, 0];
        bytes.extend(le_f64(value));
        assert!(super::super::a5_weights(&bytes, &mut 0, 1, 4, bytes.len()).is_none());
    }
    let mut bytes = vec![0x05, 0, 0, 3, 0];
    bytes.extend(le_f64(1.2));
    assert!(super::super::a5_weights(&bytes, &mut 0, 1, 4, bytes.len() - 1).is_none());
    assert!(super::super::a5_weights(&bytes, &mut 0, 1, 4, 3).is_none());
}

#[test]
fn rational_rows_preserve_legacy_symmetric_modes_for_even_and_odd_widths() {
    for mode in [3_u16, 7] {
        for columns in 1_u16..=40 {
            let cols = usize::from(columns);
            let seeds = (1..=columns.div_ceil(2)).map(f64::from).collect::<Vec<_>>();
            let mut bytes = vec![0x01];
            bytes.extend(mode.to_le_bytes());
            bytes.extend(seeds.iter().flat_map(|value| value.to_le_bytes()));
            let program_end = bytes.len();
            bytes.extend([0xaa, 0xbb]);
            let expected = seeds
                .iter()
                .copied()
                .chain(seeds[..cols / 2].iter().rev().copied())
                .collect::<Vec<_>>();
            let mut at = 0;
            let actual = super::super::a5_weights(&bytes, &mut at, 1, cols, bytes.len())
                .expect("complete legacy symmetric row");
            assert_eq!(
                actual
                    .values
                    .into_iter()
                    .map(cadmpeg_ir::scalar::NonZeroReal::get)
                    .collect::<Vec<_>>(),
                expected
            );
            assert_eq!(at, program_end, "mode {mode}, width {columns}");
            assert!(super::super::a5_weights(&bytes, &mut 0, 1, cols, program_end - 1).is_none());
        }
    }
}

#[test]
fn rational_rows_keep_legacy_mode_when_followed_by_a_copied_row() {
    let mut bytes = vec![0x01, 0x03, 0x00];
    bytes.extend([0.8, 1.2, 1.0].into_iter().flat_map(le_f64));
    bytes.push(0x02);
    let mut at = 0;
    let actual =
        super::super::a5_weights(&bytes, &mut at, 2, 6, bytes.len()).expect("legacy row and copy");
    assert_eq!(
        actual
            .values
            .into_iter()
            .map(cadmpeg_ir::scalar::NonZeroReal::get)
            .collect::<Vec<_>>(),
        vec![0.8, 1.2, 1.0, 1.0, 1.2, 0.8, 0.8, 1.2, 1.0, 1.0, 1.2, 0.8]
    );
    assert_eq!(at, bytes.len());
}

fn surface_with_six_weight_columns(program: &[u8]) -> Vec<u8> {
    let mut bytes = vec![0xa5, 0x03, 0x34, 0, 0, 0, 0, 0];
    for degree in [0x05, 0x15] {
        bytes.extend([degree, 0x09, 0x0c]);
        bytes.extend([0.0, 1.0].into_iter().flat_map(le_f64));
    }
    bytes.push(0x05);
    for u in [0.0, 1.0] {
        for v in [0.0, 1.0, 2.0, 3.0, 4.0, 5.0] {
            bytes.extend([u, v, 0.0].into_iter().flat_map(le_f64));
        }
    }
    bytes.extend(program);
    bytes.extend(a5_surface_tail());
    let length = u32::try_from(bytes.len() - 8).expect("short surface frame");
    bytes[3..7].copy_from_slice(&length.to_le_bytes());
    bytes
}

#[test]
fn exact_weight_programs_emit_without_inferred_assumption() {
    let mut literal = vec![0x00];
    literal.extend([1.0, 0.8, 0.6, 0.9, 1.2, 1.0].into_iter().flat_map(le_f64));
    literal.push(0x02);
    let mut partial = vec![0x01, 0x01, 0x00];
    partial.extend([1.0, 0.8, 0.6, 0.9, 1.2].into_iter().flat_map(le_f64));
    partial.push(0x02);
    let mut repeated = vec![0x05, 0x00, 0x00, 0x05, 0x00];
    repeated.extend(le_f64(1.0));
    repeated.push(0x02);
    for program in [literal, partial, repeated] {
        let bytes = surface_with_six_weight_columns(&program);
        let mut refusal = crate::nurbs::LaneRefusals::new();
        let surfaces = super::super::a5_surfaces(&bytes, &mut refusal).expect("surface decode");
        assert_eq!(surfaces.len(), 1);
        assert_eq!(
            (
                surfaces[0].geometry.u_count(),
                surfaces[0].geometry.v_count()
            ),
            (2, 6)
        );
        assert!(refusal.take_notes().is_empty());
    }
}

#[test]
fn established_weight_readings_emit_without_the_extended_assumption() {
    for control in [3_u16, 7] {
        let mut program = vec![0x01];
        program.extend(control.to_le_bytes());
        program.extend([1.0, 0.8, 0.6].into_iter().flat_map(le_f64));
        program.push(0x02);
        let bytes = surface_with_six_weight_columns(&program);
        let mut refusal = crate::nurbs::LaneRefusals::new();
        let surfaces = super::super::a5_surfaces(&bytes, &mut refusal).expect("legacy surface");
        assert_eq!(surfaces.len(), 1);
        assert!(refusal.take_notes().is_empty());
    }
}

#[test]
fn refused_surface_does_not_claim_emitted_inferred_weights() {
    let mut program = vec![0x01, 0x01, 0x00];
    program.extend([1.0, 0.8, 0.6, 0.9, 1.2].into_iter().flat_map(le_f64));
    program.push(0x02);
    let mut bytes = surface_with_six_weight_columns(&program);
    bytes.pop();
    let length = u32::try_from(bytes.len() - 8).expect("short surface frame");
    bytes[3..7].copy_from_slice(&length.to_le_bytes());
    let mut refusal = crate::nurbs::LaneRefusals::new();
    assert!(super::super::a5_surfaces(&bytes, &mut refusal)
        .expect("refused surface")
        .is_empty());
    assert!(refusal.take_notes().is_empty());
}

#[test]
fn owned_surface_suffix_reads_independent_axis_continuations() {
    for suffix in [
        vec![0x0d, 0x00, 0x05, 0x00, 0x07, 0x07],
        vec![0x05, 0x01, 0x09, 0x05, 0x01, 0x05, 0x07, 0x07],
        vec![0x04, 0x40, 0x01, 0x04, 0x41, 0x09, 0x00, 0x07, 0x07],
    ] {
        let mut tail = a5_surface_tail();
        tail.truncate(crate::layout::surface_terminal_span_tail::SUFFIX);
        tail.extend(&suffix);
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
fn owned_rational_surface_reads_repeated_rows_and_both_axis_continuations() {
    let mut bytes = a5_rational_surface_stream();
    let program = bytes
        .windows(3)
        .position(|part| part == [0x01, 0x07, 0x00])
        .unwrap();
    bytes.splice(program..program + 3, [0x05, 0x00, 0x00, 0x01, 0x00]);
    bytes.truncate(bytes.len() - 6);
    bytes.extend([0x05, 0x01, 0x09, 0x05, 0x01, 0x05, 0x07, 0x07]);
    let payload_len = u32::try_from(bytes.len() - 8).unwrap();
    bytes[3..7].copy_from_slice(&payload_len.to_le_bytes());
    let records = crate::wire::records::consolidated_records(&bytes);
    let surfaces = super::super::a5_owned_surfaces_from_records(
        &bytes,
        &records,
        &mut crate::nurbs::LaneRefusals::new(),
    )
    .unwrap();
    assert_eq!(surfaces.len(), 1);
    assert_eq!(
        surfaces[0]
            .geometry
            .pole_grid()
            .weights()
            .map(|rows| rows.concat()),
        Some(vec![2.0; 4])
    );
}
