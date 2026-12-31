// SPDX-License-Identifier: Apache-2.0

use super::*;

#[track_caller]
fn read_weights(bytes: &[u8], rows: usize, columns: usize, end: usize) -> (Vec<f64>, bool, usize) {
    let mut at = 0;
    let weights = crate::test_support::with_service_context(|ctx| {
        super::super::a5_weights(ctx, bytes, &mut at, rows, columns, end)
    })
    .expect("weight allocation")
    .expect("decode the weight program");
    let values = weights
        .values
        .into_iter()
        .map(cadmpeg_ir::scalar::NonZeroReal::get)
        .collect();
    (values, weights.inferred, at)
}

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
    let (values, inferred, at) = read_weights(&bytes, 3, 8, bytes.len());
    assert_eq!(at, program_end);
    assert_eq!(
        values,
        vec![
            1.0, 1.0, 1.0, 1.3, 0.9, 1.0, 0.7, 1.0, 1.0, 1.0, 1.0, 1.3, 0.9, 1.0, 0.7, 1.0, 1.1,
            1.2, 0.6, 0.95, 1.05, 1.4, 1.2, 0.8,
        ]
    );
    assert!(inferred);
}

#[test]
fn only_a_row_control_without_a_stated_meaning_charges_the_assumption() {
    let mut literal = vec![0x00];
    literal.extend([1.0, 0.8, 0.6, 0.9, 1.2, 1.0].into_iter().flat_map(le_f64));
    literal.push(0x02);
    let mut partial = vec![0x01, 0x01, 0x00];
    partial.extend([1.0, 0.8, 0.6, 0.9, 1.2].into_iter().flat_map(le_f64));
    partial.push(0x02);
    let mut repeated = vec![0x05, 0x00, 0x00, 0x05, 0x00];
    repeated.extend(le_f64(1.0));
    repeated.push(0x02);
    for (program, assumed) in [(literal, false), (partial, true), (repeated, true)] {
        let bytes = surface_with_six_weight_columns(&program);
        let mut refusal = crate::nurbs::LaneRefusals::new();
        let surfaces = crate::test_support::with_service_context(|ctx| {
            super::super::a5_surfaces(ctx, &bytes, &mut refusal)
        })
        .expect("surface decode");
        assert_eq!(surfaces.len(), 1);
        assert_eq!(
            (
                surfaces[0].geometry.u_count(),
                surfaces[0].geometry.v_count()
            ),
            (2, 6)
        );
        let codes = refusal
            .take_notes()
            .into_iter()
            .map(|note| note.code)
            .collect::<Vec<_>>();
        let assumption = crate::loss::CatiaLossCode::GeometrySurfaceWeightsInferred.kind();
        assert_eq!(
            codes,
            assumed
                .then_some(assumption)
                .into_iter()
                .collect::<Vec<_>>()
        );
    }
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
fn direct_positive_weight_grid_retains_each_weight_and_charges_the_grid_loss() {
    let weights = [0x11, 0x13, 0x17, 0x19].map(|tag| {
        let mut bytes = 1.0f64.to_le_bytes();
        bytes[0] = tag;
        f64::from_le_bytes(bytes)
    });
    let bytes = rational_surface_with_weight_bytes(
        &weights.into_iter().flat_map(le_f64).collect::<Vec<_>>(),
    );
    let mut refusal = crate::nurbs::LaneRefusals::new();
    let surfaces = crate::test_support::with_service_context(|ctx| {
        super::super::a5_surfaces(ctx, &bytes, &mut refusal)
    })
    .expect("direct weight grid");
    assert_eq!(surfaces.len(), 1);
    assert_eq!(
        surfaces[0]
            .geometry
            .pole_grid()
            .weights()
            .map(|rows| rows.concat()),
        Some(weights.to_vec())
    );
    let code = crate::loss::CatiaLossCode::GeometrySurfaceWeightGridInferred
        .note("")
        .code;
    let notes = refusal.take_notes();
    assert!(notes.iter().any(|note| note.code == code));
    assert_eq!(notes.len(), 1);

    let mut prefixed = vec![0x00];
    prefixed.extend(weights.into_iter().flat_map(le_f64));
    let prefixed = rational_surface_with_weight_bytes(&prefixed);
    let mut prefixed_refusal = crate::nurbs::LaneRefusals::new();
    let prefixed_surfaces = crate::test_support::with_service_context(|ctx| {
        super::super::a5_surfaces(ctx, &prefixed, &mut prefixed_refusal)
    })
    .expect("command-00 weight grid");
    assert_eq!(
        prefixed_surfaces[0]
            .geometry
            .pole_grid()
            .weights()
            .map(|rows| rows.concat()),
        Some(weights.to_vec())
    );
    assert!(prefixed_refusal.take_notes().is_empty());
}

#[test]
fn direct_nonpositive_weight_refuses_the_surface_with_a_loss() {
    for bad in [0.0, -1.5] {
        let mut weights = [1.25, bad, 1.5, 1.75]
            .into_iter()
            .flat_map(le_f64)
            .collect::<Vec<_>>();
        weights[0] = 0x11;
        let bytes = rational_surface_with_weight_bytes(&weights);
        let mut refusal = crate::nurbs::LaneRefusals::new();
        assert!(crate::test_support::with_service_context(|ctx| {
            super::super::a5_surfaces(ctx, &bytes, &mut refusal)
        })
        .expect("refused weight grid")
        .is_empty());
        assert!(
            refusal.holds(super::super::A5_NURBS_SURFACE_PART, 0),
            "refused mode 0x05 weight program must record a give-up"
        );
    }
}

fn rational_surface_with_weight_bytes(weights: &[u8]) -> Vec<u8> {
    let mut bytes = a5_surface_stream();
    bytes[46] = 0x05;
    let tail = bytes.split_off(143);
    bytes.extend_from_slice(weights);
    bytes.extend(tail);
    let payload_len = u32::try_from(bytes.len() - 8).expect("surface frame fits u32");
    bytes[3..7].copy_from_slice(&payload_len.to_le_bytes());
    bytes
}
