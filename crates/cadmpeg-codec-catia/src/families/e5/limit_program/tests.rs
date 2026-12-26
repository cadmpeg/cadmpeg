// SPDX-License-Identifier: Apache-2.0
use super::{CurveLimits, SurfaceLimits};
use cadmpeg_core::decode::View;

fn curve_bytes() -> Vec<u8> {
    let mut bytes = Vec::new();
    for arc in [2_u16, 9] {
        bytes.extend_from_slice(&arc.to_le_bytes());
    }
    for bits in [
        0x8000_0000_0000_0000_u64,
        0x7ff8_0000_0000_0042,
        2.0_f64.to_bits(),
        f64::INFINITY.to_bits(),
    ] {
        bytes.extend_from_slice(&bits.to_le_bytes());
    }
    bytes.push(7);
    bytes
}

fn surface_bytes() -> Vec<u8> {
    let mut bytes = Vec::new();
    for patch in [3_u16, 5, 7, 11] {
        bytes.extend_from_slice(&patch.to_le_bytes());
    }
    for bits in 1_u64..=8 {
        bytes.extend_from_slice(&bits.to_le_bytes());
    }
    for flag in [13_u16, 17, 19] {
        bytes.extend_from_slice(&flag.to_le_bytes());
    }
    for bits in 21_u64..=28 {
        bytes.extend_from_slice(&bits.to_le_bytes());
    }
    bytes.extend_from_slice(&[31, 37, 41, 43, 47, 53]);
    bytes
}

#[test]
fn program_readers_require_exact_trailers() {
    let mut curve = curve_bytes();
    let mut surface = surface_bytes();
    assert_eq!(curve.len(), CurveLimits::LEN);
    assert_eq!(surface.len(), SurfaceLimits::LEN);
    for length in 0..curve.len() {
        assert!(CurveLimits::read(&mut View::over_retained(&curve[..length])).is_none());
    }
    for length in 0..surface.len() {
        let read = SurfaceLimits::read(&mut View::over_retained(&surface[..length]));
        assert_eq!(read.is_some(), length == SurfaceLimits::LEN - 6);
    }
    curve.push(0);
    surface.push(0);
    assert!(CurveLimits::read(&mut View::over_retained(&curve)).is_none());
    assert!(SurfaceLimits::read(&mut View::over_retained(&surface)).is_none());
}

#[test]
fn a_surface_suffix_stores_one_descriptor_per_axis() {
    let mut fixed = surface_bytes();
    fixed.truncate(SurfaceLimits::LEN - 6);
    let read = |suffix: &[u8]| {
        let mut bytes = fixed.clone();
        bytes.extend_from_slice(suffix);
        SurfaceLimits::read(&mut View::over_retained(&bytes)).map(|limits| limits.suffix_controls)
    };
    for suffix in [
        &[][..],
        &[2, 0, 0, 2, 0, 0],
        &[1, 0, 0, 3, 0, 1, 1, 0],
        &[1, 0, 1, 3, 0, 2, 0, 0],
        &[1, 0, 1, 3, 0, 2, 0, 1, 4, 0],
    ] {
        let controls = read(suffix).expect("complete descriptors");
        assert!(controls.iter().map(|control| &control.0).eq(suffix));
    }
    assert!(read(&[1, 0, 0]).is_none());
    assert!(read(&[1, 0, 0, 3, 0, 0, 1, 0]).is_none());
    assert!(read(&[1, 0, 2, 3, 0, 0, 1, 0]).is_none());
}
