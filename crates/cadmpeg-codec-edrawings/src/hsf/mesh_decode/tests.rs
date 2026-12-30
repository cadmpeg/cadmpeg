// SPDX-License-Identifier: Apache-2.0
//! Unit tests for shell decoding.

use std::f64::consts::PI;

use super::{decode_faces, decode_normals, decode_points, transform_normal};
use crate::hsf::shape::{append_shell_data, determinant, MeshData, ShellError};
use crate::hsf::walk::{Faces, Normals, Points, Shell};

fn f32_bytes(values: &[f32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

fn u16_bytes(values: &[u16]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

fn u32_bytes(values: &[u32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

/// Packs `samples` MSB-first into little-endian 32-bit words with `bits` width.
fn pack_msb_u32(samples: &[u32], bits: u8) -> Vec<u8> {
    let total_bits = samples.len() * usize::from(bits);
    let word_count = total_bits.div_ceil(32);
    let mut words = vec![0_u32; word_count];
    for (i, &value) in samples.iter().enumerate() {
        let pos = i * usize::from(bits);
        let word_idx = pos / 32;
        let offset = u32::try_from(pos % 32).unwrap();
        let b = u32::from(bits);
        let mask = (1_u32 << b) - 1;
        let v = value & mask;
        if offset + b <= 32 {
            words[word_idx] |= v << (32 - offset - b);
        } else {
            let tail = offset + b - 32;
            words[word_idx] |= v >> tail;
            words[word_idx + 1] |= v << (32 - tail);
        }
    }
    u32_bytes(&words)
}

fn encode_polar(normal: [f64; 3], bits: u8) -> [u32; 2] {
    let [nx, ny, nz] = normal;
    let len = (nx * nx + ny * ny + nz * nz).sqrt();
    let (ux, uy, uz) = (nx / len, ny / len, nz / len);
    let theta = uz.atan2(ux);
    let phi = uy.clamp(-1.0, 1.0).acos();
    let max = f64::from((1_u32 << u32::from(bits)) - 1);
    let quantize = |angle: f64, lo: f64, hi: f64| -> u32 {
        let unit = ((angle - lo) / (hi - lo)).clamp(0.0, 1.0);
        let rounded = (unit * max).round();
        let mut code = 0_u32;
        while f64::from(code) + 0.5 < rounded {
            code += 1;
        }
        code
    };
    [quantize(theta, -PI, PI), quantize(phi, 0.0, PI)]
}

#[test]
fn points_decode_raw_and_reject_quantized_or_truncated() {
    let raw = f32_bytes(&[1.0, 2.0, 3.0, -4.0, 5.5, 0.25]);
    assert_eq!(
        decode_points(2, Points::Raw(&raw)),
        Ok(vec![[1.0, 2.0, 3.0], [-4.0, 5.5, 0.25]])
    );
    assert_eq!(decode_points(3, Points::Raw(&raw)), Err(ShellError::Points));
    assert_eq!(
        decode_points(1, Points::Quantized),
        Err(ShellError::QuantizedPoints)
    );
    assert!(ShellError::QuantizedPoints.text().contains("quantized"));
}

#[test]
fn faces_decode_8_16_and_32_bit_strips_and_empty_lists() {
    let lim = 100;
    assert_eq!(
        decode_faces(
            2,
            Faces::List {
                width: 8,
                values: &[]
            },
            lim
        ),
        Ok(Vec::new())
    );
    assert_eq!(
        decode_faces(
            256,
            Faces::List {
                width: 8,
                values: &[4, 0, 1, 254, 255, 2, 0, 1],
            },
            lim
        ),
        Ok(vec![[0, 1, 254], [254, 1, 255]])
    );
    let list16 = u16_bytes(&[4, 0, 1, 256, 257]);
    assert_eq!(
        decode_faces(
            300,
            Faces::List {
                width: 16,
                values: &list16,
            },
            lim
        ),
        Ok(vec![[0, 1, 256], [256, 1, 257]])
    );
    let list32 = u32_bytes(&[5, 70_000, 70_001, 70_002, 70_003, 70_004]);
    assert_eq!(
        decode_faces(
            70_005,
            Faces::List {
                width: 32,
                values: &list32,
            },
            lim
        ),
        Ok(vec![
            [70_000, 70_001, 70_002],
            [70_002, 70_001, 70_003],
            [70_002, 70_003, 70_004],
        ])
    );
}

#[test]
fn faces_reject_connectivity_bad_width_alignment_bounds_and_limit() {
    assert_eq!(
        decode_faces(3, Faces::Connectivity, 10),
        Err(ShellError::ConnectivityStream)
    );
    assert!(ShellError::ConnectivityStream
        .text()
        .contains("connectivity"));
    assert_eq!(
        decode_faces(
            3,
            Faces::List {
                width: 24,
                values: &[3, 0, 1, 2]
            },
            10
        ),
        Err(ShellError::FaceList)
    );
    assert_eq!(
        decode_faces(
            3,
            Faces::List {
                width: 16,
                values: &[3, 0, 1]
            },
            10
        ),
        Err(ShellError::FaceList)
    );
    assert_eq!(
        decode_faces(
            3,
            Faces::List {
                width: 32,
                values: &[3, 0, 1]
            },
            10
        ),
        Err(ShellError::FaceList)
    );
    assert_eq!(
        decode_faces(
            3,
            Faces::List {
                width: 8,
                values: &[3, 0, 1, 3]
            },
            10
        ),
        Err(ShellError::Index)
    );
    assert_eq!(
        decode_faces(
            4,
            Faces::List {
                width: 8,
                values: &[4, 0, 1, 2, 3]
            },
            1
        ),
        Err(ShellError::TooLarge)
    );
}

#[test]
fn normals_decode_raw_f32_and_quantized_polar() {
    let raw = f32_bytes(&[1.0, 0.0, 0.0, 0.0, 1.0, 0.0]);
    assert_eq!(
        decode_normals(
            2,
            Normals {
                scheme: 0,
                bits: 0,
                values: &raw,
            }
        ),
        Ok(vec![[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]])
    );
    assert_eq!(
        decode_normals(
            3,
            Normals {
                scheme: 0,
                bits: 0,
                values: &raw,
            }
        ),
        Err(ShellError::Normals)
    );
    let nonfinite = f32_bytes(&[f32::NAN, 0.0, 1.0]);
    assert_eq!(
        decode_normals(
            1,
            Normals {
                scheme: 0,
                bits: 0,
                values: &nonfinite,
            }
        ),
        Err(ShellError::Normals)
    );
    let expected = [
        [1.0, 0.0, 0.0],
        [-1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [0.0, -1.0, 0.0],
        [0.0, 0.0, 1.0],
        [0.0, 0.0, -1.0],
        [0.6, 0.8, 0.0],
        [-0.3, 0.5, 0.812_403_84],
    ];
    for bits in [10_u8, 12_u8, 16_u8] {
        let mut codes = Vec::new();
        for &n in &expected {
            codes.extend(encode_polar(n, bits));
        }
        let packed = pack_msb_u32(&codes, bits);
        let decoded = decode_normals(
            u32::try_from(expected.len()).unwrap(),
            Normals {
                scheme: 7,
                bits,
                values: &packed,
            },
        )
        .unwrap();
        assert_eq!(decoded.len(), expected.len());
        for (a, b) in decoded.iter().zip(expected) {
            let dot = a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
            assert!(dot > 0.999, "bits={bits} dot={dot} got={a:?} want={b:?}");
        }
    }
    assert_eq!(
        decode_normals(
            1,
            Normals {
                scheme: 7,
                bits: 12,
                values: &[0; 8],
            }
        ),
        Err(ShellError::Normals)
    );
    assert_eq!(
        decode_normals(
            1,
            Normals {
                scheme: 7,
                bits: 1,
                values: &[0; 4],
            }
        ),
        Err(ShellError::UnsupportedNormals)
    );
    assert_eq!(
        decode_normals(
            1,
            Normals {
                scheme: 3,
                bits: 8,
                values: &[0; 4],
            }
        ),
        Err(ShellError::UnsupportedNormals)
    );
}

#[test]
fn quantized_helpers_reject_out_of_range_bit_widths_and_span_words() {
    use super::{dequantize_code, read_quantized_code};

    assert_eq!(read_quantized_code(&[0xff; 8], 0, 0, 2), None);
    assert_eq!(read_quantized_code(&[0xff; 8], 0, 1, 2), None);
    assert_eq!(read_quantized_code(&[0xff; 8], 0, 32, 2), None);
    assert_eq!(dequantize_code(0, 0, 0.0, 1.0), None);
    assert_eq!(dequantize_code(1, 0, 0.0, 1.0), None);
    assert_eq!(dequantize_code(4, 2, 0.0, 1.0), None);
    assert_eq!(dequantize_code(1, 32, 0.0, 1.0), None);
    assert_eq!(read_quantized_code(&[0xff; 8], 1, 31, 2), Some(0x7fff_ffff));
}

#[test]
fn append_shell_data_transforms_normals_and_clears_when_missing() {
    let raw_pts = f32_bytes(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0]);
    let raw_norms = f32_bytes(&[0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0]);
    let with_normals = Shell {
        vertex_count: 3,
        points: Points::Raw(&raw_pts),
        faces: Faces::List {
            width: 8,
            values: &[3, 0, 1, 2],
        },
        normals: Some(Normals {
            scheme: 0,
            bits: 0,
            values: &raw_norms,
        }),
    };
    let scale_x = [2.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0];
    let mirrored_z = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, -1.0, 0.0, 0.0, 0.0];
    assert!(determinant(&mirrored_z) < 0.0);
    let mut mesh = MeshData::default();
    append_shell_data(
        &with_normals,
        Some(&scale_x),
        crate::hsf::structure::column_transform(&mirrored_z, 1.0),
        crate::hsf::shape::MILLIMETRES_PER_METRE,
        (100, 100),
        &mut mesh,
    )
    .unwrap();
    let normals = mesh.normals.as_ref().unwrap();
    assert_eq!(normals.len(), 3);
    assert!((normals[0][2] + 1.0).abs() < 1e-12);
    assert_eq!(mesh.triangles, [[0, 2, 1]]);
    let n_scaled = transform_normal(&scale_x, [1.0, 1.0, 0.0], false);
    assert!((n_scaled[0] - (1.0 / 5.0_f64.sqrt())).abs() < 1e-12);
    assert!((n_scaled[1] - (2.0 / 5.0_f64.sqrt())).abs() < 1e-12);

    let without_normals = Shell {
        normals: None,
        ..with_normals
    };
    append_shell_data(
        &without_normals,
        None,
        None,
        crate::hsf::shape::MILLIMETRES_PER_METRE,
        (100, 100),
        &mut mesh,
    )
    .unwrap();
    assert!(mesh.normals.is_none());
    assert_eq!(mesh.positions.len(), 6);
}

#[test]
fn append_shell_data_keeps_geometry_when_normals_fail() {
    let raw_pts = f32_bytes(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0]);
    let raw_norms = f32_bytes(&[0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0]);
    let valid_normals = Shell {
        vertex_count: 3,
        points: Points::Raw(&raw_pts),
        faces: Faces::List {
            width: 8,
            values: &[3, 0, 1, 2],
        },
        normals: Some(Normals {
            scheme: 0,
            bits: 0,
            values: &raw_norms,
        }),
    };
    let bad_scheme = Shell {
        normals: Some(Normals {
            scheme: 5,
            bits: 8,
            values: &[0; 4],
        }),
        ..valid_normals
    };
    let bad_length = Shell {
        normals: Some(Normals {
            scheme: 0,
            bits: 0,
            values: &[0; 8],
        }),
        ..valid_normals
    };
    let mut mesh = MeshData::default();
    append_shell_data(
        &bad_scheme,
        None,
        None,
        crate::hsf::shape::MILLIMETRES_PER_METRE,
        (100, 100),
        &mut mesh,
    )
    .unwrap();
    assert_eq!(mesh.positions.len(), 3);
    assert_eq!(mesh.triangles, [[0, 1, 2]]);
    assert!(mesh.normals.is_none());
    assert_eq!(mesh.dropped_normal_shells, 1);
    assert_eq!(
        mesh.dropped_normals_error,
        Some(ShellError::UnsupportedNormals)
    );

    append_shell_data(
        &valid_normals,
        None,
        None,
        crate::hsf::shape::MILLIMETRES_PER_METRE,
        (100, 100),
        &mut mesh,
    )
    .unwrap();
    assert!(mesh.normals.is_none());
    assert_eq!(mesh.positions.len(), 6);

    append_shell_data(
        &bad_length,
        None,
        None,
        crate::hsf::shape::MILLIMETRES_PER_METRE,
        (100, 100),
        &mut mesh,
    )
    .unwrap();
    assert_eq!(mesh.positions.len(), 9);
    assert!(mesh.normals.is_none());
    assert_eq!(mesh.dropped_normal_shells, 2);
    assert_eq!(
        mesh.dropped_normals_error,
        Some(ShellError::UnsupportedNormals)
    );
}
