use super::*;
use crate::carchive::rules::sketch::{compact_mirror_plane, compact_mirror_plane_follows};
use crate::layout::compact_mirror_plane_tail as tail;
use crate::test_support::carchive::compact_mirror_plane_tail;
use crate::test_support::carchive::read_with;

fn read(bytes: &[u8], version: Option<u32>) -> Option<(V, usize)> {
    read_with(bytes, version, |reader| {
        if !compact_mirror_plane_follows(reader) {
            assert_eq!(reader.p, 0);
            return None;
        }
        Some((compact_mirror_plane(reader).expect("plane"), reader.p))
    })
}

#[test]
fn compact_mirror_plane_reads_the_point_normal_and_exact_boundary() {
    let mut bytes = compact_mirror_plane_tail();
    assert_eq!(bytes.len(), tail::LEN);
    bytes.extend([0x17, 0x80]);
    let (plane, end) = read(&bytes, Some(9000)).expect("compact plane");
    assert_eq!(end, tail::LEN);
    assert_eq!(
        plane,
        V::List([0.25_f64, 0.5, 0.75, 0.0, 0.0, 1.0].map(V::from).to_vec())
    );
}

#[test]
fn compact_mirror_plane_requires_its_version_and_complete_fixed_fields() {
    let bytes = compact_mirror_plane_tail();
    for version in [None, Some(8000), Some(10000), Some(12000)] {
        assert!(read(&bytes, version).is_none());
    }
    for offset in [
        0,
        2,
        6,
        8,
        tail::SENTINELS,
        tail::RESERVED,
        tail::FRAME_FLAG,
        tail::TRAILER,
    ] {
        let mut changed = bytes.clone();
        changed[offset] ^= 1;
        assert!(read(&changed, Some(9000)).is_none(), "offset {offset}");
    }
    let mut changed = bytes.clone();
    changed[tail::SCALE..tail::SCALE + 8].copy_from_slice(&2.0_f64.to_le_bytes());
    assert!(read(&changed, Some(9000)).is_none());
    for length in 0..tail::LEN {
        assert!(read(&bytes[..length], Some(9000)).is_none());
    }
}

#[test]
fn compact_mirror_plane_component_keeps_its_feature_identifier_and_timestamp() {
    let bytes = crate::test_support::carchive::compact_mirror_plane_component();
    read_with(&bytes, Some(9000), |reader| {
        let plane = crate::carchive::rules::sketch::comprefplane(reader).expect("component");
        assert_eq!(reader.p, bytes.len());
        assert_eq!(plane.get("fid"), &V::from(101_u32));
        assert_eq!(plane.get("ts"), &V::from(303_u32));
        assert_eq!(
            plane.get("mirror"),
            &V::List([0.25_f64, 0.5, 0.75, 0.0, 0.0, 1.0].map(V::from).to_vec())
        );
    });
}
