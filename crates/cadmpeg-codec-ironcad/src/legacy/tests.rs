// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::decode::View;

use super::{
    brep_record_sats, embedded_shape_data_sats, fallback_brep_records, feature_records_in_range,
    is_legacy_public_access, is_legacy_shape_contents, parse_placement_transform,
    parse_public_access, parse_shape_contents, part_brep_offset, LegacyVersion, ACCESS_TAG_V11,
    ACCESS_TAG_V14, SC_VERSION_V11, SC_VERSION_V14_A, SC_VERSION_V14_B,
};

fn sat_text() -> Vec<u8> {
    b"500 0 1 0 \r\n7 Unknown 11 ACIS 5.0 NT 24 Wed May 05 23:15:13 1999 \r\n1 1e-006 1e-010 \r\nEnd-of-ACIS-data ".to_vec()
}

fn sat_record(streams: &[&[u8]]) -> Vec<u8> {
    let mut body = Vec::new();
    body.extend_from_slice(&1_u32.to_le_bytes());
    body.extend_from_slice(&1_u32.to_le_bytes());
    body.extend_from_slice(&u32::try_from(streams.len()).unwrap().to_le_bytes());
    for stream in streams {
        body.extend_from_slice(&u32::try_from(stream.len()).unwrap().to_le_bytes());
        body.extend_from_slice(stream);
    }
    let mut out = u32::try_from(body.len()).unwrap().to_le_bytes().to_vec();
    out.extend_from_slice(&body);
    out
}

fn access_leaf(tag: u16, id: u32, copy_path: &[u32]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&tag.to_le_bytes());
    out.extend_from_slice(&id.to_le_bytes());
    for &word in copy_path {
        out.extend_from_slice(&word.to_le_bytes());
    }
    out.extend_from_slice(&0_u32.to_le_bytes());
    out.extend_from_slice(&0_u32.to_le_bytes());
    out.extend_from_slice(&0_u32.to_le_bytes());
    out.resize(out.len() + if tag == ACCESS_TAG_V14 { 17 } else { 16 }, 0);
    out
}

fn access_branch(tag: u16, id: u32, children: &[Vec<u8>], prop_blocks: &[Vec<u8>]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&tag.to_le_bytes());
    out.extend_from_slice(&id.to_le_bytes());
    out.extend_from_slice(&0_u32.to_le_bytes());
    out.extend_from_slice(&1_u32.to_le_bytes());
    out.extend_from_slice(&u32::from(!prop_blocks.is_empty()).to_le_bytes());
    out.extend_from_slice(&u32::try_from(children.len()).unwrap().to_le_bytes());
    for child in children {
        out.extend_from_slice(child);
    }
    out.extend_from_slice(&u32::try_from(prop_blocks.len()).unwrap().to_le_bytes());
    for block in prop_blocks {
        out.extend_from_slice(&[0u8; 17]);
        out.extend_from_slice(&u32::try_from(block.len()).unwrap().to_le_bytes());
        out.extend_from_slice(block);
    }
    out.resize(out.len() + if tag == ACCESS_TAG_V14 { 17 } else { 16 }, 0);
    out
}

fn sc_item(kind: u16, flags: u16, sd_offset: u64) -> Vec<u8> {
    let mut out = Vec::with_capacity(24);
    out.extend_from_slice(&kind.to_le_bytes());
    out.extend_from_slice(&flags.to_le_bytes());
    out.extend_from_slice(&1_u32.to_le_bytes());
    out.extend_from_slice(&0_u32.to_le_bytes());
    out.extend_from_slice(&0_u32.to_le_bytes());
    out.extend_from_slice(&sd_offset.to_le_bytes());
    out
}

fn sc_end(sd_offset: u64) -> Vec<u8> {
    let mut out = vec![0u8; 16];
    out.extend_from_slice(&sd_offset.to_le_bytes());
    out
}

fn placement_block(slots: &[(u32, u16, Option<f64>)]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&0x4d_u32.to_le_bytes());
    out.extend_from_slice(&(-3_i32).to_le_bytes());
    out.extend_from_slice(&4_u32.to_le_bytes());
    out.extend_from_slice(&6_u32.to_le_bytes());
    out.extend_from_slice(&0_u32.to_le_bytes());
    out.extend_from_slice(&u32::try_from(slots.len()).unwrap().to_le_bytes());
    for &(slot, subtype, value) in slots {
        out.extend_from_slice(&0_u32.to_le_bytes());
        out.extend_from_slice(&slot.to_le_bytes());
        out.extend_from_slice(&1_u32.to_le_bytes());
        out.extend_from_slice(&0_u32.to_le_bytes());
        out.extend_from_slice(&subtype.to_le_bytes());
        out.extend_from_slice(&1_u16.to_le_bytes());
        match value {
            Some(v) => {
                out.extend_from_slice(&0_u16.to_le_bytes());
                out.extend_from_slice(&v.to_le_bytes());
            }
            None => {
                out.extend_from_slice(&0x1000_u16.to_le_bytes());
            }
        }
    }
    out
}

#[test]
fn legacy_public_access_parses_v14_and_v11_trees_and_ignores_stale_tail() {
    let leaf = access_leaf(ACCESS_TAG_V14, 1, &[]);
    let part = access_branch(ACCESS_TAG_V14, 43, &[leaf], &[vec![0u8; 16]]);
    let mut bytes = access_branch(ACCESS_TAG_V14, 0, &[part], &[]);
    bytes.extend_from_slice(&[0xfb, 0xff, 0x63, 0x00, 0x00, 0x00]);
    assert!(is_legacy_public_access(&bytes));
    let tree = parse_public_access(View::over_retained(&bytes)).unwrap();
    assert_eq!(tree.version, LegacyVersion::V14);
    let [part] = &tree.parts[..] else {
        panic!("one part: {:?}", tree.parts);
    };
    assert_eq!((part.id, part.children.len()), (43, 1));
    assert_eq!(
        (part.children[0].id, part.children[0].copy_path.len()),
        (1, 0)
    );

    let linked = access_leaf(ACCESS_TAG_V11, 2, &[9, 24, 1]);
    let part_a = access_branch(ACCESS_TAG_V11, 9, &[linked], &[vec![0u8; 16]]);
    let part_b = access_branch(ACCESS_TAG_V11, 10, &[], &[]);
    let v11 = access_branch(ACCESS_TAG_V11, 0, &[part_a, part_b], &[]);
    assert!(is_legacy_public_access(&v11));
    let tree = parse_public_access(View::over_retained(&v11)).unwrap();
    assert_eq!(tree.version, LegacyVersion::V11);
    let ids: Vec<u32> = tree.parts.iter().map(|part| part.id).collect();
    assert_eq!(ids, [9, 10]);
    assert_eq!(tree.parts[0].children[0].copy_path, [9, 24, 1]);
}

#[test]
fn legacy_shape_contents_extracts_parts_and_placement_spans() {
    let mut bytes = SC_VERSION_V14_B.to_le_bytes().to_vec();
    bytes.extend_from_slice(&[0u8; 12]);
    bytes.extend_from_slice(&sc_item(0x0c, 0x0014, 0x100));
    bytes.extend_from_slice(&sc_end(0x140));
    bytes.extend_from_slice(&11_u32.to_le_bytes());
    bytes.push(4);
    bytes.extend_from_slice(b"Gear");
    bytes.extend_from_slice(&0_u32.to_le_bytes());
    bytes.extend_from_slice(&sc_item(0x04, 0x057e, 0x200));
    bytes.extend_from_slice(&sc_end(0x280));
    assert!(is_legacy_shape_contents(&bytes));
    let sc = parse_shape_contents(View::over_retained(&bytes)).unwrap();
    assert_eq!(sc.version, LegacyVersion::V14);
    assert_eq!(sc.parts.len(), 1);
    assert_eq!(sc.parts[0].id, 11);
    assert_eq!(sc.parts[0].name, "Gear");
    assert_eq!(sc.parts[0].brep_span, 0x100..0x140);
    assert_eq!(sc.parts[0].placement_span, Some(0x200..0x280));

    assert!(is_legacy_shape_contents(&SC_VERSION_V11.to_le_bytes()));
    assert!(is_legacy_shape_contents(&SC_VERSION_V14_A.to_le_bytes()));
}

#[test]
fn placement_transform_decodes_translation_and_rodrigues_rotation() {
    let block = placement_block(&[
        (1, 1, Some(0.03)),
        (2, 1, Some(-0.02)),
        (3, 1, Some(0.01)),
        (4, 4, None),
        (5, 4, None),
        (6, 4, Some(1.0)),
        (7, 2, Some(std::f64::consts::FRAC_PI_6)),
    ]);
    let tf = parse_placement_transform(
        View::over_retained(&block),
        0..block.len(),
        LegacyVersion::V14,
    )
    .unwrap();
    let m = tf.affine_rows();
    assert!((m[0][3] - 30.0).abs() < 1e-9);
    assert!((m[1][3] + 20.0).abs() < 1e-9);
    assert!((m[2][3] - 10.0).abs() < 1e-9);
    assert!((m[0][0] - (3.0_f64).sqrt() / 2.0).abs() < 1e-9);
    assert!((m[0][1] + 0.5).abs() < 1e-9);
    assert!((m[1][0] - 0.5).abs() < 1e-9);

    let tf_cm = parse_placement_transform(
        View::over_retained(&block),
        0..block.len(),
        LegacyVersion::V11,
    )
    .unwrap();
    assert!((tf_cm.affine_rows()[0][3] - 0.3).abs() < 1e-9);
}

#[test]
fn brep_and_embedded_sat_records_parse_single_and_paired_streams() {
    let sat = sat_text();
    let mut brep = Vec::new();
    // 4-byte placeholder marker record
    brep.extend_from_slice(&4_u32.to_le_bytes());
    brep.extend_from_slice(&1_u32.to_le_bytes());
    let feat_off = brep.len();
    brep.extend_from_slice(&sat_record(&[&sat, &sat]));
    let part_off = brep.len();
    brep.extend_from_slice(&sat_record(&[&sat]));
    // Stale trailing bytes after active part
    brep.extend_from_slice(b"STALE_TRAILING_ASCII");

    let view = View::over_retained(&brep);
    let (end, sats) = brep_record_sats(view, part_off).unwrap();
    assert_eq!(sats.len(), 1);
    assert_eq!(sats[0].window(), sat.as_slice());

    let features = feature_records_in_range(view, end, &[part_off], &mut Vec::new());
    assert_eq!(features.len(), 2);
    assert!(feat_off < part_off);

    let walked = fallback_brep_records(view, &mut Vec::new());
    assert_eq!(walked.len(), 2);
    assert!(!walked[0].0);
    assert_eq!(walked[0].1.len(), 2);
    assert!(walked[1].0);
    assert_eq!(walked[1].1.len(), 1);

    let mut sd = vec![0u8; 12];
    sd.extend_from_slice(&1_u32.to_le_bytes());
    sd.extend_from_slice(&1_u32.to_le_bytes());
    sd.extend_from_slice(&u32::try_from(part_off).unwrap().to_le_bytes());
    assert_eq!(
        part_brep_offset(View::over_retained(&sd), &(12..24)),
        Some(part_off)
    );

    let mut sd_v11 = vec![0u8; 32];
    sd_v11.extend_from_slice(&1_u32.to_le_bytes());
    sd_v11.extend_from_slice(&1_u32.to_le_bytes());
    sd_v11.extend_from_slice(&u32::try_from(sat.len()).unwrap().to_le_bytes());
    sd_v11.extend_from_slice(&sat);
    sd_v11.extend_from_slice(&[0u8; 268]);
    let embedded =
        embedded_shape_data_sats(View::over_retained(&sd_v11), &(0..sd_v11.len())).unwrap();
    assert_eq!(embedded.len(), 1);
    assert_eq!(embedded[0].window(), sat.as_slice());
}

#[test]
fn brep_record_rejects_bogus_sat_count_and_truncated_input() {
    let mut bogus = Vec::new();
    bogus.extend_from_slice(&1_u32.to_le_bytes());
    bogus.extend_from_slice(&1_u32.to_le_bytes());
    bogus.extend_from_slice(&u32::MAX.to_le_bytes());
    assert!(brep_record_sats(View::over_retained(&bogus), 0).is_err());

    let mut frame = Vec::new();
    frame.extend_from_slice(&(u32::try_from(bogus.len()).unwrap()).to_le_bytes());
    frame.extend_from_slice(&bogus);
    for end in 0..frame.len() {
        assert!(brep_record_sats(View::over_retained(&frame[..end]), 0).is_err());
    }
}
