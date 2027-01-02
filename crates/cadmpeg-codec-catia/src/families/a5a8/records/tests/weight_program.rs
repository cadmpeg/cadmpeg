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

struct MsbWordWriter {
    words: Vec<u64>,
    current: u64,
    bits_used: u8,
}

impl MsbWordWriter {
    fn new() -> Self {
        Self {
            words: Vec::new(),
            current: 0,
            bits_used: 0,
        }
    }

    fn write_bits(&mut self, value: u64, count: u8) {
        for bit_idx in (0..count).rev() {
            let bit = (value >> bit_idx) & 1;
            self.current = (self.current << 1) | bit;
            self.bits_used += 1;
            if self.bits_used == 64 {
                self.words.push(self.current);
                self.current = 0;
                self.bits_used = 0;
            }
        }
    }

    fn finish_bytes(mut self) -> Vec<u8> {
        if self.bits_used > 0 {
            self.current <<= 64 - self.bits_used;
            self.words.push(self.current);
        }
        let mut out = Vec::with_capacity(self.words.len() * 8);
        for word in self.words {
            out.extend_from_slice(&word.to_le_bytes());
        }
        out
    }
}

fn encode_packed_a5_surface(
    du: u8,
    uk: &[f64],
    dv: u8,
    vk: &[f64],
    grid: &[Vec<[f64; 3]>],
    weights: Option<&[f64]>,
    pad_nonzero: bool,
) -> Vec<u8> {
    let nu = grid.len();
    let nv = grid[0].len();
    let mut block = Vec::new();
    for c in grid[0][0] {
        block.extend_from_slice(&c.to_le_bytes());
    }
    for point in grid[0].iter().skip(1) {
        for c in point {
            block.extend_from_slice(&c.to_le_bytes());
        }
    }
    for row in grid.iter().skip(1) {
        for c in row[0] {
            block.extend_from_slice(&c.to_le_bytes());
        }
    }
    let mut writer = MsbWordWriter::new();
    for u in 1..nu {
        for v in 1..nv {
            for ((&a, &b), (&c, &val)) in grid[u - 1][v]
                .iter()
                .zip(&grid[u][v - 1])
                .zip(grid[u - 1][v - 1].iter().zip(&grid[u][v]))
            {
                let pred = b + (a - c);
                if pred.abs() < 1.0 {
                    writer.write_bits(val.to_bits(), 64);
                } else {
                    let pb = pred.to_bits();
                    let vb = val.to_bits();
                    if vb == pb {
                        writer.write_bits(0, 6);
                    } else {
                        let neg = vb < pb;
                        let mag = if neg { pb - vb } else { vb - pb };
                        let k = u8::try_from(64 - mag.leading_zeros()).expect("1..=63");
                        let low = mag & ((1_u64 << (k - 1)) - 1);
                        let field = ((u64::from(neg)) << (k - 1)) | low;
                        writer.write_bits(u64::from(k), 6);
                        writer.write_bits(field, k);
                    }
                }
            }
        }
    }
    if pad_nonzero {
        writer.write_bits(1, 1);
    }
    block.extend_from_slice(&writer.finish_bytes());

    let mut bytes = vec![0xa5, 0x03, 0x34, 0, 0, 0, 0, 0x05];
    bytes.extend([du * 4 + 1, u8::try_from(uk.len()).unwrap() * 4 + 1, 0x0c]);
    bytes.extend(uk.iter().flat_map(|k| k.to_le_bytes()));
    bytes.extend([dv * 4 + 1, u8::try_from(vk.len()).unwrap() * 4 + 1, 0x0c]);
    bytes.extend(vk.iter().flat_map(|k| k.to_le_bytes()));
    let blen = u32::try_from(block.len()).expect("block fits u32");
    bytes.extend_from_slice(&blen.to_le_bytes());
    bytes.extend_from_slice(&block);
    let mut flags = 0x02_u8;
    if weights.is_none() {
        flags |= 0x01;
    }
    if uk.len() > 2 {
        flags |= 0x20;
    }
    if vk.len() > 2 {
        flags |= 0x40;
    }
    bytes.extend([0x36, flags]);
    if uk.len() > 2 {
        bytes.push((u8::try_from(uk.len() - 1).unwrap()) * 4 + 1);
    }
    if vk.len() > 2 {
        bytes.push((u8::try_from(vk.len() - 1).unwrap()) * 4 + 1);
    }
    bytes.extend_from_slice(&0.5_f64.to_le_bytes());
    bytes.extend_from_slice(&1.0_f64.to_le_bytes());
    if let Some(ws) = weights {
        for w in ws {
            bytes.extend_from_slice(&w.to_le_bytes());
        }
    }
    let length = u32::try_from(bytes.len() - 8).expect("surface frame fits u32");
    bytes[3..7].copy_from_slice(&length.to_le_bytes());
    bytes
}

#[test]
fn packed_a5_surface_decodes_u_outer_signed_mag_and_rational_weights() {
    let grid = vec![
        vec![[2.0, 3.0, 0.2], [2.1, 3.2, 0.4], [2.2, 3.5, 0.9]],
        vec![[2.5, 3.1, 0.25], [2.6, 3.3, 0.5], [2.75, 3.6, 0.85]],
        vec![[3.0, 2.9, 0.3], [2.9, 3.4, 0.7], [3.2, 3.8, 1.1]],
        vec![[3.5, 2.8, 0.35], [3.6, 3.2, 0.65], [3.9, 3.5, 0.8]],
    ];
    let poly = encode_packed_a5_surface(3, &[0.0, 1.0], 2, &[0.0, 2.0], &grid, None, false);
    let mut refusal = crate::nurbs::LaneRefusals::new();
    let decoded = crate::test_support::with_service_context(|ctx| {
        super::super::a5_surfaces(ctx, &poly, &mut refusal)
    })
    .expect("packed poly decode");
    assert_eq!(decoded.len(), 1);
    assert!(refusal.take_notes().is_empty());
    let poles = decoded[0].geometry.pole_grid().points();
    for (u, row) in grid.iter().enumerate() {
        for (v, &expected) in row.iter().enumerate() {
            let p = poles[u][v].get();
            assert_eq!([p.x, p.y, p.z], expected);
        }
    }

    let weights = vec![1.0, 0.8, 1.0, 0.5, 0.4, 0.5, 0.5, 0.4, 0.5, 1.0, 0.8, 1.0];
    let rat = encode_packed_a5_surface(
        3,
        &[0.0, 1.0],
        1,
        &[0.0, 0.5, 1.0],
        &grid,
        Some(&weights),
        false,
    );
    let mut rat_refusal = crate::nurbs::LaneRefusals::new();
    let rat_decoded = crate::test_support::with_service_context(|ctx| {
        super::super::a5_surfaces(ctx, &rat, &mut rat_refusal)
    })
    .expect("packed rational decode");
    assert_eq!(rat_decoded.len(), 1);
    assert_eq!(
        rat_decoded[0]
            .geometry
            .pole_grid()
            .weights()
            .map(|rows| rows.concat()),
        Some(weights.clone())
    );

    let bad_pad = encode_packed_a5_surface(3, &[0.0, 1.0], 2, &[0.0, 2.0], &grid, None, true);
    let mut bad_refusal = crate::nurbs::LaneRefusals::new();
    assert!(crate::test_support::with_service_context(|ctx| {
        super::super::a5_surfaces(ctx, &bad_pad, &mut bad_refusal)
    })
    .expect("bad pad")
    .is_empty());

    let mut bad_weights = weights;
    bad_weights[4] = 0.0;
    let bad_rat = encode_packed_a5_surface(
        3,
        &[0.0, 1.0],
        1,
        &[0.0, 0.5, 1.0],
        &grid,
        Some(&bad_weights),
        false,
    );
    let mut bad_rat_refusal = crate::nurbs::LaneRefusals::new();
    assert!(crate::test_support::with_service_context(|ctx| {
        super::super::a5_surfaces(ctx, &bad_rat, &mut bad_rat_refusal)
    })
    .expect("bad weight")
    .is_empty());
}

#[test]
fn b2_packed_surface_decodes_and_b3_b4_circles_keep_wide_frame_tokens() {
    let grid = vec![
        vec![[2.0, 3.0, 0.2], [2.1, 3.2, 0.4]],
        vec![[2.4, 3.1, 0.1], [2.5, 3.3, 0.3]],
    ];
    let a5 = encode_packed_a5_surface(1, &[0.0, 1.0], 1, &[0.0, 1.0], &grid, None, false);
    let body = &a5[8..];
    assert!(body.len() < 255);
    let mut b2 = vec![
        0xb2,
        0x03,
        0x34,
        u8::try_from(body.len()).expect("len"),
        0x05,
    ];
    b2.extend_from_slice(body);
    let recs = crate::wire::records::consolidated_records(&b2);
    let mut refusal = crate::nurbs::LaneRefusals::new();
    let decoded = crate::test_support::with_service_context(|ctx| {
        super::super::b2_packed_surface_from_record(ctx, &b2, &recs[0], &mut refusal)
    })
    .expect("b2 decode ok")
    .expect("b2 packed surface");
    assert_eq!(decoded.geometry.u_count(), 2);
    assert_eq!(decoded.geometry.v_count(), 2);
    assert_eq!(decoded.geometry.pole_grid().points()[1][1].get().z, 0.3);

    let mut circle_bytes = vec![0xb4, 0x03, 0x19, 52, 0x08, 0x52, 0x04];
    circle_bytes.extend_from_slice(&[0x08, 0x42, 0x06]);
    for v in [15.6_f64, 28.75, 17.5, 0.0, 10.0] {
        circle_bytes.extend_from_slice(&v.to_le_bytes());
    }
    circle_bytes.push(0x01);
    circle_bytes.extend_from_slice(&0.0_f64.to_le_bytes());
    let crecs = crate::wire::records::consolidated_records(&circle_bytes);
    let mut cref = crate::nurbs::LaneRefusals::new();
    let circles = crate::families::b2::records::b2_circles_with_refusals(
        &circle_bytes,
        &crecs,
        Some(&mut cref),
    );
    assert_eq!(circles.len(), 1);
    assert!(cref.take_notes().is_empty());
}
