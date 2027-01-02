// SPDX-License-Identifier: Apache-2.0
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::units::Tolerances;

use super::*;

const OM_SECTION_PREFIX: [u8; 8] = [0xff, 0xff, 0xff, 0xff, 0x00, 0x00, 0x00, 0x00];

fn encode_om_f64(value: f64) -> Vec<u8> {
    if value == 0.0 {
        return vec![if value.is_sign_negative() { 0x80 } else { 0x00 }];
    }
    let raw = (value * 4.0).to_be_bytes();
    let mut out = vec![raw[0].wrapping_sub(0x10)];
    out.extend_from_slice(&raw[1..8]);
    out
}

fn encode_om_f32_top(value: f64) -> Vec<u8> {
    let raw = (value * 4.0).to_be_bytes();
    let mut out = vec![raw[0].wrapping_add(0x10)];
    out.extend_from_slice(&raw[1..4]);
    out
}

fn encode_matrix(refcount: &[u8], u: [f64; 3], v: [f64; 3]) -> Vec<u8> {
    let mut out = vec![0x00, 0x38, 0x01, 0x03];
    out.extend_from_slice(refcount);
    for scalar in u.into_iter().chain(v) {
        out.extend_from_slice(&encode_om_f64(scalar));
    }
    out
}

fn build_model_section(objects: &[(u32, Vec<u8>)], extra_offset: bool) -> Vec<u8> {
    let mut section = Vec::new();
    section.extend_from_slice(&OM_SECTION_PREFIX);
    section.extend_from_slice(&[0, 0, 0, 0]); // payload_len patched at end
    section.extend_from_slice(b"OM\x01\x01");
    // Pad header area slightly before objects.
    section.extend_from_slice(&[0xaa; 16]);

    let mut offsets = Vec::new();
    for (_, obj) in objects {
        let rel = u32::try_from(section.len() - OBJECT_BASE).unwrap();
        offsets.push(rel);
        section.extend_from_slice(obj);
    }
    let end_rel = u32::try_from(section.len() - OBJECT_BASE).unwrap();
    offsets.push(end_rel);
    if extra_offset {
        offsets.push(end_rel);
    }

    // Index table: 00 00 00 00, offsets, count, ids.
    section.extend_from_slice(&0u32.to_le_bytes());
    for off in offsets {
        section.extend_from_slice(&off.to_le_bytes());
    }
    section.extend_from_slice(&u32::try_from(objects.len()).unwrap().to_le_bytes());
    for (oid, _) in objects {
        section.extend_from_slice(&oid.to_le_bytes());
    }
    // 16-byte section trailer ending with c0 d1 f1 ed.
    section.extend_from_slice(&[0x11; 12]);
    section.extend_from_slice(&OM_SECTION_TAIL_MAGIC);

    let payload_len = u32::try_from(section.len() - 16).unwrap();
    section[8..12].copy_from_slice(&payload_len.to_be_bytes());
    section
}

#[test]
fn om_scalar_decodes_constants_four_byte_and_eight_byte_forms() {
    let cases: &[(Vec<u8>, f64)] = &[
        (vec![0x00], 0.0),
        (vec![0x80], -0.0),
        (vec![0x01], 1.0),
        (vec![0x81], -1.0),
        (vec![0x02], 2.0),
        (vec![0x82], -2.0),
        (vec![0x03], 0.5),
        (vec![0x83], -0.5),
        (vec![0x04], 0.25),
        (vec![0x84], -0.25),
    ];
    for (bytes, expected) in cases {
        let mut at = 0;
        let value = read_om_scalar(bytes, &mut at).unwrap();
        assert_eq!(at, 1);
        assert_eq!(value.to_bits(), expected.to_bits());
    }

    for &sample in &[12.5, -37.25, 0.125, 1_234.567_89, -std::f64::consts::PI] {
        let buf = encode_om_f64(sample);
        let mut at = 0;
        let value = read_om_scalar(&buf, &mut at).unwrap();
        assert_eq!(at, 8);
        assert!((value - sample).abs() < 1e-12);
    }

    // The third byte of these values is zero, and so are the bytes that repeat it.
    for &sample in &[8.0, -16.0, 128.0, -0.75] {
        let buf = encode_om_f32_top(sample);
        let mut at = 0;
        let value = read_om_scalar(&buf, &mut at).unwrap();
        assert_eq!(at, 4);
        assert_eq!(value.to_bits(), f64::to_bits(sample));
    }

    // Bytes two to six of the binary64 repeat the third byte of the atom.
    for (bytes, expected) in [
        ([0x4f, 0xf9, 0x99, 0x9a], 0.4),
        ([0x4f, 0xf6, 0x66, 0x66], 0.35),
        ([0x50, 0x13, 0x33, 0x33], 1.2),
        ([0x4f, 0xb9, 0x99, 0x9a], 0.025),
        ([0x50, 0x25, 0x33, 0x33], 2.65),
        ([0xcf, 0xf9, 0x99, 0x9a], -0.4),
    ] {
        let mut at = 0;
        let value = read_om_scalar(&bytes, &mut at).unwrap();
        assert_eq!(at, 4);
        assert_eq!(value.to_bits(), f64::to_bits(expected));
    }

    // Refusal cases: unknown lead byte, truncated 4-byte/8-byte, NaN/Inf.
    for bad in [
        vec![],
        vec![0x05],
        vec![0x99],
        vec![0x30, 0x00, 0x00],
        vec![0x50, 0x00],
        vec![0x6f, 0xf0, 0x00, 0x00], // would shift to 0x7f f0 => Inf
    ] {
        let mut at = 0;
        assert_eq!(read_om_scalar(&bad, &mut at), None);
    }
}

/// A literal expression states its value as text and as a scalar.
#[test]
fn corpus_scalars_state_the_text_of_their_expressions() {
    let part = include_bytes!("../../../../../corpus/nist-pmi/nx/nist_ctc_03_asme1_nx1980_rc.prt");
    for (offset, text) in [
        (719_602, ".4"),
        (719_644, ".35"),
        (721_915, "1.2"),
        (722_604, ".025"),
        (724_592, ".6"),
        (724_942, "2.65"),
    ] {
        assert!(find(&part[offset - 28..offset], text.as_bytes()).is_some());
        let mut at = offset;
        let value = read_om_scalar(part, &mut at).expect("a scalar");
        assert_eq!(at, offset + 4);
        assert_eq!(value.to_bits(), text.parse::<f64>().unwrap().to_bits());
    }
}

#[test]
fn model_ref_decodes_null_relative_and_absolute_encodings() {
    let mut at = 0;
    assert_eq!(read_model_ref(&[0xff], &mut at, 100), Some(ModelRef::Null));
    assert_eq!(at, 1);

    at = 0;
    assert_eq!(
        read_model_ref(&[0x45], &mut at, 100),
        Some(ModelRef::Index(105))
    );
    assert_eq!(at, 1);

    at = 0;
    assert_eq!(
        read_model_ref(&[0x3a], &mut at, 100),
        Some(ModelRef::Index(94))
    );
    assert_eq!(at, 1);

    // The lowest relative form.
    at = 0;
    assert_eq!(
        read_model_ref(&[0x00], &mut at, 100),
        Some(ModelRef::Index(36))
    );
    assert_eq!(at, 1);

    // Relative underflow is refused.
    at = 0;
    assert_eq!(read_model_ref(&[0x01], &mut at, 5), None);

    // 2-byte absolute: 0x80..0x8f.
    at = 0;
    assert_eq!(
        read_model_ref(&[0x82, 0x34], &mut at, 10),
        Some(ModelRef::Index(0x234))
    );
    assert_eq!(at, 2);

    // 3-byte absolute: 0x90 hi lo, 0xa0..0xaf hi lo.
    at = 0;
    assert_eq!(
        read_model_ref(&[0x90, 0x1d, 0x36], &mut at, 10),
        Some(ModelRef::Index(0x1d36))
    );
    assert_eq!(at, 3);

    at = 0;
    assert_eq!(
        read_model_ref(&[0xa1, 0x02, 0x03], &mut at, 10),
        Some(ModelRef::Index(0x1_0203))
    );
    assert_eq!(at, 3);
}

#[test]
fn ext_link_table_parses_wide_oids_and_two_byte_timestamps() {
    let mut section = vec![0x99; 24]; // prefix payload
                                      // Row 0: 1-byte oid=4, 1-byte t1=1, t2=2
    section.extend_from_slice(&[0x05, 0x01, 0x05, 0x01, 0x02, 0x4e]);
    // Row 1: 2-byte oid=0x0123, 2-byte t1=0x0105, 1-byte t2=0x10
    section.extend_from_slice(&[0x05, 0x02, 0x81, 0x23, 0x81, 0x05, 0x10, 0x4e]);
    // Row 2: 3-byte oid=0x010203, 1-byte t1=0x04, 2-byte t2=0x0201
    section.extend_from_slice(&[0x05, 0x01, 0xa1, 0x02, 0x03, 0x04, 0x82, 0x01, 0x4e]);
    // Row 3: 4-byte oid=0x01020304, 2-byte t1=0x0080, 2-byte t2=0x0081
    section.extend_from_slice(&[
        0x05, 0x01, 0xc1, 0x02, 0x03, 0x04, 0x80, 0x80, 0x80, 0x81, 0x4e,
    ]);
    // 16-byte OM section trailer
    section.extend_from_slice(&[0x00; 12]);
    section.extend_from_slice(&OM_SECTION_TAIL_MAGIC);

    let table = ExtLinkTable::parse(&section).expect("ext link table");
    assert_eq!(table.len(), 4);
    assert_eq!(
        table.get(0),
        Some(ExtLink {
            section_kind: 1,
            object_id: 4
        })
    );
    assert_eq!(
        table.get(1),
        Some(ExtLink {
            section_kind: 2,
            object_id: 0x0123
        })
    );
    assert_eq!(
        table.get(2),
        Some(ExtLink {
            section_kind: 1,
            object_id: 0x01_0203
        })
    );
    assert_eq!(
        table.get(3),
        Some(ExtLink {
            section_kind: 1,
            object_id: 0x0102_0304
        })
    );
    assert_eq!(table.get(4), None);
}

#[test]
fn the_one_byte_object_id_of_a_link_row_is_stored_plus_one() {
    let table = |ids: [&[u8]; 2]| {
        let mut section = vec![0x99; 24];
        for id in ids {
            section.extend_from_slice(&[0x05, 0x02]);
            section.extend_from_slice(id);
            section.extend_from_slice(&[0x01, 0x02, 0x4e]);
        }
        ExtLinkTable::parse(&section)
    };
    let ids = table([&[0x7f], &[0x80, 0x7f]]).expect("ext link table");
    assert_eq!(ids.get(0).map(|link| link.object_id), Some(126));
    assert_eq!(ids.get(1).map(|link| link.object_id), Some(127));
    assert_eq!(table([&[0x7f], &[0x00]]), None);
}

#[test]
fn ext_link_table_decodes_0x90_three_byte_word_object_id() {
    let mut section = vec![0x99; 24];
    section.extend_from_slice(&[0x05, 0x02, 0x90, 0x12, 0x34, 0x03, 0x04, 0x4e]);
    section.extend_from_slice(&[0x05, 0x01, 0x05, 0x01, 0x02, 0x4e]);
    section.extend_from_slice(&[0x00; 12]);
    section.extend_from_slice(&OM_SECTION_TAIL_MAGIC);

    let table = ExtLinkTable::parse(&section).expect("ext link table with 0x90 word oid");
    assert_eq!(table.len(), 2);
    assert_eq!(
        table.get(0),
        Some(ExtLink {
            section_kind: 2,
            object_id: 0x1234,
        })
    );
    assert_eq!(
        table.get(1),
        Some(ExtLink {
            section_kind: 1,
            object_id: 4,
        })
    );
}

#[test]
fn ext_link_table_rejects_section_kind_above_two() {
    let mut section = vec![0x99; 24];
    section.extend_from_slice(&[0x05, 0x03, 0x10, 0x01, 0x01, 0x4e]);
    section.extend_from_slice(&[0x05, 0x01, 0x11, 0x01, 0x01, 0x4e]);
    section.extend_from_slice(&[0x00; 12]);
    section.extend_from_slice(&OM_SECTION_TAIL_MAGIC);

    assert_eq!(ExtLinkTable::parse(&section), None);
}

#[test]
fn scan_om_sections_accepts_compact_terminal_and_nonzero_header_word() {
    let body = b"OM\x01\x01payload12345";
    let mut nonzero = vec![0xff, 0xff, 0xff, 0xff, 0x01, 0x00, 0x00, 0x00];
    nonzero.extend_from_slice(&u32::try_from(body.len() - 4).unwrap().to_be_bytes());
    nonzero.extend_from_slice(body);
    let found_nonzero = scan_om_sections(&nonzero, 100);
    assert_eq!(found_nonzero.len(), 1);
    assert_eq!(found_nonzero[0].file_offset, 100);
    assert_eq!(found_nonzero[0].bytes, nonzero.as_slice());

    let mut compact = vec![0xff, 0xff, 0xff, 0xff, 0x00, 0x00, 0x00, 0x00];
    compact.extend_from_slice(&u32::try_from(body.len()).unwrap().to_be_bytes());
    compact.extend_from_slice(body);
    let found_compact = scan_om_sections(&compact, 200);
    assert_eq!(found_compact.len(), 1);
    assert_eq!(found_compact[0].file_offset, 200);
    assert_eq!(found_compact[0].bytes, compact.as_slice());
}

#[test]
fn matrix_parser_accepts_prefixed_and_two_byte_refcount_and_rejects_non_orthonormal() {
    let mut prefixed = vec![0x50];
    prefixed.extend_from_slice(&encode_matrix(
        &[0x80, 0x90],
        [0.0, 1.0, 0.0],
        [0.0, 0.0, 1.0],
    ));
    let [u, v, w] = parse_matrix(&prefixed).expect("valid prefixed matrix");
    assert!((u.y - 1.0).abs() < 1e-12);
    assert!((v.z - 1.0).abs() < 1e-12);
    assert!((w.x - 1.0).abs() < 1e-12);

    let non_ortho = encode_matrix(&[0x02], [1.0, 0.0, 0.0], [0.5, 0.866_025_4, 0.0]);
    assert!(parse_matrix(&non_ortho).is_none());

    let non_unit = encode_matrix(&[0x02], [2.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
    assert!(parse_matrix(&non_unit).is_none());
}

#[test]
fn datum_axis_plane_and_point_decoders_enforce_geometry_invariants() {
    let tolerances = Tolerances::default();
    let mut axis_obj = vec![0x06, 0x00];
    axis_obj.extend_from_slice(&DATUM_AXIS_MARKER);
    // Stored as (start, end) followed by 80 c4: start=(1,2,3), end=(1,30.575,3) -> dir=(0,1,0).
    for s in [1.0, 2.0, 3.0, 1.0, 30.575, 3.0] {
        axis_obj.extend_from_slice(&encode_om_f64(s));
    }
    axis_obj.extend_from_slice(&DATUM_AXIS_SUFFIX);
    let axis = parse_datum_axis(&axis_obj, 1.0, &tolerances).expect("datum axis");
    assert_eq!(axis.origin.get(), Point3::new(1.0, 2.0, 3.0));
    assert!((Vector3::from(axis.direction).y - 1.0).abs() < 1e-12);

    // Without 80 c4 suffix (e.g., 07-tagged datum plane), parse_datum_axis refuses.
    let mut plane_07_no_suffix = vec![0x06, 0x00];
    plane_07_no_suffix.extend_from_slice(&DATUM_AXIS_MARKER);
    for s in [0.0, 0.0, 0.0, 0.0, 0.0, 1.0] {
        plane_07_no_suffix.extend_from_slice(&encode_om_f64(s));
    }
    assert!(parse_datum_axis(&plane_07_no_suffix, 1.0, &tolerances).is_none());

    // Model section with matrix at idx 0, valid DatumPlane at idx 1, mismatched DatumPlane at idx 2, Point at idx 3.
    let mat_xy = encode_matrix(&[0x02], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
    let mut good_plane = vec![0x06, 0x00];
    good_plane.extend_from_slice(&SKETCH_MATRIX_MARKER);
    good_plane.push(0x3f); // relative -1 => idx 0
    good_plane.extend_from_slice(&DATUM_PLANE_MARKER);
    for s in [0.0, 0.0, 5.0, 0.0, 0.0, 1.0] {
        good_plane.extend_from_slice(&encode_om_f64(s));
    }

    let mut bad_plane = vec![0x06, 0x00];
    bad_plane.extend_from_slice(&SKETCH_MATRIX_MARKER);
    bad_plane.push(0x3e); // relative -2 => idx 0 (x_axis = (1,0,0), not perp to normal (1,0,0))
    bad_plane.extend_from_slice(&DATUM_PLANE_MARKER);
    for s in [0.0, 0.0, 5.0, 1.0, 0.0, 0.0] {
        bad_plane.extend_from_slice(&encode_om_f64(s));
    }

    let mut point_obj = vec![
        0x03, 0x01, 0x04, 0x01, 0xc0, 0x45, 0x04, 0x80, 0x86, 0x01, 0x00, 0x03,
    ];
    for s in [4.0, -5.0, 6.5] {
        point_obj.extend_from_slice(&encode_om_f64(s));
    }

    let bytes = build_model_section(
        &[
            (10, mat_xy),
            (20, good_plane),
            (30, bad_plane),
            (40, point_obj),
        ],
        true,
    );
    let spans = scan_om_sections(&bytes, 100);
    assert_eq!(spans.len(), 1);
    let table = ModelObjectTable::parse(spans[0]).expect("model table");
    assert_eq!(table.len(), 4);
    assert_eq!(table.index_by_oid(20), Some(1));

    let plane = parse_datum_plane(&table, 1, 1.0, &tolerances).expect("valid datum plane");
    assert_eq!(plane.origin.get(), Point3::new(0.0, 0.0, 5.0));
    assert!((Vector3::from(plane.normal).z - 1.0).abs() < 1e-12);
    assert!((Vector3::from(plane.x_axis).x - 1.0).abs() < 1e-12);

    assert!(parse_datum_plane(&table, 2, 1.0, &tolerances).is_none());

    let (pt_bytes, _) = table.object(table.index_by_oid(40).unwrap()).unwrap();
    let pt = parse_model_point(pt_bytes, 1.0).expect("point");
    assert_eq!(pt.get(), Point3::new(4.0, -5.0, 6.5));
}

#[test]
fn sketch_projection_decodes_plane_curves_handles_flipped_arc_and_refuses_off_plane() {
    let tolerances = Tolerances::default();
    // Sketch plane: origin=(0, 0, 10), u=(1,0,0), v=(0,1,0), w=(0,0,1).
    let sketch_mat = encode_matrix(&[0x03], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
    // Flipped arc matrix: u_a=(1,0,0), v_a=(0,-1,0) => w_a=(0,0,-1) (opposite to sketch normal!).
    let flipped_mat = encode_matrix(&[0x02], [1.0, 0.0, 0.0], [0.0, -1.0, 0.0]);

    let make_line = |p1: [f64; 3], p2: [f64; 3]| {
        let mut obj = vec![
            0x06, 0x00, 0x04, 0x01, 0x04, 0x01, 0xc0, 0x45, 0x04, 0x04, 0x80, 0x86, 0x02, 0x00,
            0x03, 0x00,
        ];
        for s in p1.into_iter().chain(p2) {
            obj.extend_from_slice(&encode_om_f64(s));
        }
        obj
    };

    let make_arc = |center_local: [f64; 3], r: f64, a0: f64, a1: f64, mat_ref: u8| {
        let mut obj = vec![
            0x06, 0x00, 0x06, 0x01, 0x04, 0x01, 0xc0, 0x45, 0x04, 0x04, 0x80, 0x86, 0x02, 0x00,
            0x03, 0x00,
        ];
        for s in center_local.into_iter().chain([r, a0, a1]) {
            obj.extend_from_slice(&encode_om_f64(s));
        }
        obj.push(mat_ref);
        obj
    };

    // Indices:
    // 0: sketch_mat
    // 1: flipped_mat
    // 2: ref line (must be excluded via SKETCH_REF_ENTITIES_MARKER)
    // 3: valid planar line (0,0,10)->(20,0,10)
    // 4: full circle at (5,5,10) r=3 using sketch_mat (0 - 4 = -4 => 0x3c)
    // 5: flipped arc at world (10,2,10) => in flipped_mat: cx=10, cy=-2, cz=-10, r=4, a0=0, a1=pi/2, mat_ref = 1 - 5 = -4 => 0x3c
    //    In world: t=0 -> (14, 2, 10), t=pi/4 -> (10+2*sqrt2, 2-2*sqrt2, 10), t=pi/2 -> (10, -2, 10)
    //    In sketch 2D (CCW): start = -pi/2, end = 0, midpoint at -pi/4!
    // 6: off-plane line at z=15 (must be rejected)
    // 7: degenerate zero-length line (must be rejected)
    // 8: planar point at (3, 4, 10)
    // 9: CS2_permanent_cs
    // 10: SKETCH_new_sketch ("SKETCH_000", ref -> idx 9 via 0x3f)
    let ref_line = make_line([0.0, 0.0, 10.0], [1.0, 0.0, 10.0]);
    let good_line = make_line([0.0, 0.0, 10.0], [20.0, 0.0, 10.0]);
    let full_circle = make_arc([5.0, 5.0, 10.0], 3.0, 0.0, std::f64::consts::TAU, 0x3c);
    let flipped_arc = make_arc(
        [10.0, -2.0, -10.0],
        4.0,
        0.0,
        std::f64::consts::FRAC_PI_2,
        0x3c,
    );
    let off_plane_line = make_line([0.0, 0.0, 15.0], [10.0, 0.0, 15.0]);
    let zero_line = make_line([1.0, 1.0, 10.0], [1.0, 1.0, 10.0]);
    let mut point_obj = vec![
        0x03, 0x01, 0x04, 0x01, 0xc0, 0x45, 0x04, 0x7d, 0x01, 0x00, 0x01,
    ];
    for s in [3.0, 4.0, 10.0] {
        point_obj.extend_from_slice(&encode_om_f64(s));
    }

    let mut permanent_cs = vec![0x06, 0x00];
    permanent_cs.extend_from_slice(&SKETCH_MATRIX_MARKER);
    permanent_cs.push(0x37); // 9 - 9 = 0 => 0x40 - 9 = 0x37
    permanent_cs.extend_from_slice(&SKETCH_REF_ENTITIES_MARKER);
    permanent_cs.push(0x02); // count = 2 => 1 ref (idx 2 = 9 - 7 => 0x39)
    permanent_cs.push(0x39);
    permanent_cs.extend_from_slice(&SKETCH_GEOM_ENTITIES_MARKER);
    permanent_cs.push(0x08); // count = 8 => 7 refs: 2, 3, 4, 5, 6, 7, 8
    permanent_cs.extend_from_slice(&[0x39, 0x3a, 0x3b, 0x3c, 0x3d, 0x3e, 0x3f]);
    permanent_cs.extend_from_slice(&SKETCH_ORIGIN_MARKER);
    for s in [0.0, 0.0, 10.0] {
        permanent_cs.extend_from_slice(&encode_om_f64(s));
    }

    let mut new_sketch = vec![0x06, 0x00, 0x03, 0x0c];
    new_sketch.extend_from_slice(b"SKETCH_000\0");
    new_sketch.extend_from_slice(&SKETCH_PERMANENT_CS_MARKER);
    new_sketch.push(0x3f); // 10 - 1 = 9

    let bytes = build_model_section(
        &[
            (100, sketch_mat),
            (101, flipped_mat),
            (102, ref_line),
            (103, good_line),
            (104, full_circle),
            (105, flipped_arc),
            (106, off_plane_line),
            (107, zero_line),
            (108, point_obj),
            (109, permanent_cs),
            (110, new_sketch),
        ],
        false,
    );
    let spans = scan_om_sections(&bytes, 0);
    let table = ModelObjectTable::parse(spans[0]).expect("table");
    let resolved =
        parse_sketch_from_new_sketch(&table, 10, 1.0, &tolerances).expect("resolved sketch");

    assert_eq!(resolved.name.as_deref(), Some("SKETCH_000"));
    assert_eq!(resolved.plane.origin.get(), Point3::new(0.0, 0.0, 10.0));
    assert_eq!(resolved.entities.len(), 4);
    assert_eq!(resolved.entities[0].object_id, 103);
    assert_eq!(resolved.entities[1].object_id, 104);
    assert_eq!(resolved.entities[2].object_id, 105);
    assert_eq!(resolved.entities[3].object_id, 108);

    match &resolved.entities[0].curve {
        PlanarCurve::Line { start, end } => {
            assert_eq!(start.get(), Point2 { u: 0.0, v: 0.0 });
            assert_eq!(end.get(), Point2 { u: 20.0, v: 0.0 });
        }
        other => panic!("expected line, got {other:?}"),
    }
    match &resolved.entities[1].curve {
        PlanarCurve::Circle { center, radius } => {
            assert_eq!(center.get(), Point2 { u: 5.0, v: 5.0 });
            assert!((radius.get() - 3.0).abs() < 1e-12);
        }
        other => panic!("expected circle, got {other:?}"),
    }
    match &resolved.entities[2].curve {
        PlanarCurve::Arc {
            center,
            radius,
            start,
            end,
        } => {
            assert_eq!(center.get(), Point2 { u: 10.0, v: 2.0 });
            assert!((radius.get() - 4.0).abs() < 1e-12);
            // Flipped normal reverses parameter order so IR arc stays CCW: -pi/2 -> 0.
            assert!((start.get() - (-std::f64::consts::FRAC_PI_2)).abs() < 1e-12);
            assert!(end.get().abs() < 1e-12);
            let mid = Point2 {
                u: 10.0 + 4.0 * (-std::f64::consts::FRAC_PI_4).portable_sin_cos().1,
                v: 2.0 + 4.0 * (-std::f64::consts::FRAC_PI_4).portable_sin_cos().0,
            };
            assert!(resolved.entities[2].curve.passes_through(mid, 1e-9));
        }
        other => panic!("expected arc, got {other:?}"),
    }
    match &resolved.entities[3].curve {
        PlanarCurve::Point(pt) => assert_eq!(pt.get(), Point2 { u: 3.0, v: 4.0 }),
        other => panic!("expected point, got {other:?}"),
    }
}

#[test]
fn datum_and_point_feature_reference_extractors_validate_framing() {
    let mut extract = vec![0x11];
    extract.extend_from_slice(&EXTRACT_DATUM_HEAD);
    extract.extend_from_slice(&[0x01, 0xff, 0x2e]);
    extract.extend_from_slice(&[0x00; 8]);
    extract.extend_from_slice(&[0x03, 0x02, 0x00, 0x00]);
    extract.extend_from_slice(&[0xf0, 0x2a]);
    extract.extend_from_slice(&EXTRACT_DATUM_SUFFIX);
    assert_eq!(extract_datum_reference_index(&extract), Some(0x2a));
    assert_eq!(extract_datum_reference_index(&extract[..30]), None);

    let mut extract_short = vec![0x11];
    extract_short.extend_from_slice(&EXTRACT_DATUM_HEAD);
    extract_short.extend_from_slice(&[0x00, 0xff, 0x3b]);
    extract_short.extend_from_slice(&[0x00; 8]);
    extract_short.extend_from_slice(&[0x00, 0x00]);
    extract_short.extend_from_slice(&[0xf1, 0x01, 0x12]);
    extract_short.extend_from_slice(&EXTRACT_DATUM_SUFFIX);
    assert_eq!(extract_datum_reference_index(&extract_short), Some(0x0112));

    let mut point = vec![0x72];
    point.extend_from_slice(&POINT_FEATURE_PREFIX);
    point.extend_from_slice(&[0xf1, 0x01, 0x23]);
    point.extend_from_slice(&POINT_FEATURE_SUFFIX);
    assert_eq!(point_feature_reference_index(&point), Some(0x0123));
    assert_eq!(point_feature_reference_index(&point[..12]), None);

    let common = [
        0x00, 0x00, 0xf1, 0x02, 0x10, 0x00, 0xc0, 0x1f, 0xff, 0xfd, 0x01, 0x00, 0x00,
    ];
    assert_eq!(common_frame_datum_reference_index(&common), Some(0x0210));
    let common_short = [
        0x00, 0xf0, 0x19, 0x00, 0xc0, 0x1f, 0xff, 0xff, 0x01, 0x00, 0x00,
    ];
    assert_eq!(
        common_frame_datum_reference_index(&common_short),
        Some(0x19)
    );
    let common_alt = [
        0x01, 0xa1, 0xff, 0xfd, 0x00, 0x00, 0xf0, 0x3a, 0x04, 0xa1, 0xff, 0xfd, 0x01, 0x00, 0x00,
    ];
    assert_eq!(common_frame_datum_reference_index(&common_alt), Some(0x3a));
    assert_eq!(common_frame_datum_reference_index(&[0x00; 12]), None);
}

#[test]
fn csys_direction_axis_spline_and_section_sketch_refs_decode_and_refuse_invalid() {
    let tolerances = Tolerances::default();

    // UGS::DIRR and UGS::AXIS
    let mut dir_obj = vec![0x00];
    dir_obj.extend_from_slice(&DIRECTION_VECTOR_MARKER);
    dir_obj.extend_from_slice(&[0x40, 0x00, 0x00, 0x01, 0x01, 0x00, 0x03]);
    for s in [0.0, 0.0, 1.0] {
        dir_obj.extend_from_slice(&encode_om_f64(s));
    }
    let dir = parse_direction_vector(&dir_obj).expect("unit direction");
    assert!((Vector3::from(dir).z - 1.0).abs() < 1e-12);

    let mut non_unit_dir = vec![0x00];
    non_unit_dir.extend_from_slice(&DIRECTION_VECTOR_MARKER);
    non_unit_dir.extend_from_slice(&[0x40, 0x00, 0x00, 0x01, 0x01, 0x00, 0x03]);
    for s in [2.0, 0.0, 0.0] {
        non_unit_dir.extend_from_slice(&encode_om_f64(s));
    }
    assert!(parse_direction_vector(&non_unit_dir).is_none());

    let mut axis_obj = vec![0x00];
    axis_obj.extend_from_slice(&AXIS_OBJECT_MARKER);
    axis_obj.extend_from_slice(&[0x40, 0x00, 0x00, 0x01, 0x01, 0x00, 0x01]);
    for s in [1.0, 2.0, 3.0, 0.0, 1.0, 0.0] {
        axis_obj.extend_from_slice(&encode_om_f64(s));
    }
    let axis = parse_axis_object(&axis_obj, 1.0).expect("axis object");
    assert_eq!(axis.origin.get(), Point3::new(1.0, 2.0, 3.0));
    assert!((Vector3::from(axis.direction).y - 1.0).abs() < 1e-12);

    // UGS::CSYS (idx 1 -> mat idx 0 via 0x3f)
    let mat = encode_matrix(&[0x02], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
    let mut csys = vec![0x06, 0x00];
    csys.extend_from_slice(&SKETCH_MATRIX_MARKER);
    csys.push(0x3f);
    csys.extend_from_slice(&DATUM_CSYS_ORIGIN_MARKER);
    for s in [10.0, -20.0, 30.0] {
        csys.extend_from_slice(&encode_om_f64(s));
    }

    // Polynomial quadratic B-spline on z=0: 3 poles, order 3, 6 knots [0,0,0,1,1,1].
    let mut spline = vec![0x00];
    spline.extend_from_slice(&SPLINE_HEADER_MARKER);
    spline.extend_from_slice(&[0x04, 4, 4, 5]); // num_poles+1=4, order+1=4, form=5
    spline.extend_from_slice(&SPLINE_KNOTS_MARKER);
    spline.push(7); // knot_count+1 = 7
    for k in [0.0, 0.0, 0.0, 1.0, 1.0, 1.0] {
        spline.extend_from_slice(&encode_om_f64(k));
    }
    spline.extend_from_slice(&SPLINE_POLES_MARKER);
    spline.push(13); // 3*4 + 1 = 13
    for p in [0.0, 0.0, 0.0, 1.0, 5.0, 10.0, 0.0, 1.0, 10.0, 0.0, 0.0, 1.0] {
        spline.extend_from_slice(&encode_om_f64(p));
    }

    // Rational spline (weight 2.0) must be refused.
    let mut bad_spline = vec![0x00];
    bad_spline.extend_from_slice(&SPLINE_HEADER_MARKER);
    bad_spline.extend_from_slice(&[0x04, 4, 4, 5]);
    bad_spline.extend_from_slice(&SPLINE_KNOTS_MARKER);
    bad_spline.push(7);
    for k in [0.0, 0.0, 0.0, 1.0, 1.0, 1.0] {
        bad_spline.extend_from_slice(&encode_om_f64(k));
    }
    bad_spline.extend_from_slice(&SPLINE_POLES_MARKER);
    bad_spline.push(13);
    for p in [0.0, 0.0, 0.0, 1.0, 5.0, 10.0, 0.0, 2.0, 10.0, 0.0, 0.0, 1.0] {
        bad_spline.extend_from_slice(&encode_om_f64(p));
    }

    // Section chain (idx 4): 2 rows (Format 1 referencing idx 2 & 3, Format 2 referencing idx 2).
    let mut chain = vec![0x00];
    chain.extend_from_slice(&SECTION_HEADER_MARKER);
    chain.extend_from_slice(&[0x01, 0x03]); // 2 rows
                                            // Row 0 (Format 1): rule=0, vtx=0, src1=idx2 (0x80 0x02), src2=idx3 (0x80 0x03), out=0, tail=03 00 00 01 00
    chain.extend_from_slice(&[
        0x80, 0x00, 0x80, 0x00, 0x80, 0x02, 0x80, 0x03, 0x80, 0x00, 0x03, 0x00, 0x00, 0x01, 0x00,
    ]);
    // Row 1 (Format 2): rule=0, src=idx2 (0x80 0x02), ff, ff, out=0, tail=03 00
    chain.extend_from_slice(&[0x80, 0x00, 0x80, 0x02, 0xff, 0xff, 0x80, 0x00, 0x03, 0x00]);

    // Section object (idx 5): references chain idx 4 (`0x80 0x04`).
    let mut section_obj = vec![0x5d];
    section_obj.extend_from_slice(&SECTION_HEADER_MARKER);
    section_obj.extend_from_slice(&[0x01, 0x01, 0x03, 0x02]); // 4 om scalars
    section_obj.extend_from_slice(&[0x01, 0x01, 0x02, 0x80, 0x04]);

    // Smart collector (idx 6): direct owner ref to idx 1 (`0x80 0x01`).
    let mut collector = vec![0x00];
    collector.extend_from_slice(&COLLECTOR_SKETCH_OWNER_MARKER);
    collector.extend_from_slice(&[0x80, 0x01]);

    let bytes = build_model_section(
        &[
            (10, mat),
            (20, csys),
            (30, spline),
            (40, bad_spline),
            (50, chain),
            (60, section_obj),
            (70, collector),
        ],
        false,
    );
    let spans = scan_om_sections(&bytes, 0);
    let table = ModelObjectTable::parse(spans[0]).expect("model table");

    let frame = parse_datum_csys_object(&table, 1, 1.0, &tolerances).expect("csys frame");
    assert_eq!(frame.origin.get(), Point3::new(10.0, -20.0, 30.0));
    assert!((Vector3::from(frame.z_axis).z - 1.0).abs() < 1e-12);

    let (spline_bytes, _) = table.object(2).unwrap();
    let parsed_spline = parse_model_spline(spline_bytes, 1.0).expect("polynomial spline");
    assert_eq!(parsed_spline.degree, 2);
    assert_eq!(parsed_spline.poles.len(), 3);
    assert!(parse_model_spline(table.object(3).unwrap().0, 1.0).is_none());

    assert_eq!(parse_section_sketch_refs(&table, 5), vec![30, 40, 30]);
    assert_eq!(parse_section_sketch_refs(&table, 6), vec![20]);
}

#[test]
fn polynomial_spline_accepts_two_byte_compact_pole_count() {
    // 260 poles encoded as a two-byte number (0x81, 0x04), order 4 (one-byte 5),
    // open form 5, 264 knots (0x81, 0x08), 1040 homogeneous coords (0x84, 0x10).
    let num_poles = 260usize;
    let order = 4usize;
    let knot_count = num_poles + order;
    let coord_count = num_poles * 4;
    let mut spline = vec![0x00];
    spline.extend_from_slice(&SPLINE_HEADER_MARKER);
    spline.extend_from_slice(&[0x04, 0x81, 0x04, 5, 5]);
    spline.extend_from_slice(&SPLINE_KNOTS_MARKER);
    spline.extend_from_slice(&[0x81, 0x08]);
    for i in 0..knot_count {
        let t = if i < order {
            0.0
        } else if i >= num_poles {
            1.0
        } else {
            f64::from(u32::try_from(i - order + 1).unwrap())
                / f64::from(u32::try_from(num_poles - order + 1).unwrap())
        };
        spline.extend_from_slice(&encode_om_f64(t));
    }
    spline.extend_from_slice(&SPLINE_POLES_MARKER);
    spline.extend_from_slice(&[0x84, 0x10]);
    assert_eq!(coord_count, 0x0410);
    for i in 0..num_poles {
        let x = f64::from(u32::try_from(i).unwrap());
        for v in [x, 0.0, 0.0, 1.0] {
            spline.extend_from_slice(&encode_om_f64(v));
        }
    }
    let parsed = parse_model_spline(&spline, 1.0).expect("two-byte pole count spline");
    assert_eq!(parsed.degree, 3);
    assert_eq!(parsed.poles.len(), num_poles);
    assert_eq!(parsed.knots.len(), knot_count);

    // Mismatched knot count must still be refused.
    let mut bad_knots = spline.clone();
    let kp = find(&bad_knots, &SPLINE_KNOTS_MARKER).unwrap() + SPLINE_KNOTS_MARKER.len();
    bad_knots[kp + 1] = 0x07;
    assert!(parse_model_spline(&bad_knots, 1.0).is_none());

    // Mismatched pole count header must still be refused.
    let mut bad_poles = spline;
    let hp = find(&bad_poles, &SPLINE_HEADER_MARKER).unwrap() + 6;
    bad_poles[hp] = 0x03;
    assert!(parse_model_spline(&bad_poles, 1.0).is_none());
}

#[test]
fn a_chain_row_is_not_the_interval_of_the_row_before_it() {
    // The references of the second row also read as two scalars and a zero.
    let row = |source: u8, curve: u8| {
        [
            0x80, 0xbd, 0x80, source, 0xff, 0xff, 0x80, curve, 0x03, 0x00,
        ]
    };
    let mut chain = vec![0x00];
    chain.extend_from_slice(&SECTION_HEADER_MARKER);
    chain.extend_from_slice(&[0x01, 0x04]);
    chain.extend_from_slice(&row(0x02, 0x05));
    chain.extend_from_slice(&row(0x03, 0x06));
    chain.extend_from_slice(&[0x01, 0x02, 0x00]); // the interval of the second row
    chain.extend_from_slice(&row(0x04, 0x07));
    let mut section = vec![0x5d];
    section.extend_from_slice(&SECTION_HEADER_MARKER);
    section.extend_from_slice(&[0x01, 0x01, 0x03, 0x02, 0x01, 0x01, 0x02, 0x80, 0x00]);
    let objects = [vec![0x41; 8], section]
        .into_iter()
        .chain((2..8).map(|_| vec![0x41; 8]));
    let mut objects = objects
        .zip(10..)
        .map(|(object, id)| (id, object))
        .collect::<Vec<_>>();
    objects[0].1 = chain;
    let bytes = build_model_section(&objects, false);
    let spans = scan_om_sections(&bytes, 0);
    let table = ModelObjectTable::parse(spans[0]).expect("model table");
    let rows = section_chain_rows(&table, 1);
    assert_eq!(
        rows,
        [(12, 15), (13, 16), (14, 17)].map(|(source, curve)| ChainRow {
            curve: Some(curve),
            source: ChainSource::Curve(Some(source)),
        })
    );
}

#[test]
fn ellipse_periodic_spline_included_arc_direction_v2_and_empty_sketch_decode() {
    use cadmpeg_ir::design::ops::sketch::PlanarCurve;

    let tolerances = Tolerances::default();

    // Direction vector with 0x02 at byte +10 (alternate header flag).
    let mut dir_v2 = vec![0x00];
    dir_v2.extend_from_slice(&DIRECTION_VECTOR_MARKER);
    dir_v2.extend_from_slice(&[0x40, 0x00, 0x00, 0x02, 0x01, 0x00, 0x03]);
    for s in [0.0, 1.0, 0.0] {
        dir_v2.extend_from_slice(&encode_om_f64(s));
    }
    let dir = parse_direction_vector(&dir_v2).expect("v2 unit direction");
    assert!((Vector3::from(dir).y - 1.0).abs() < 1e-12);

    // Included-curve arc with compact u15 attr >= 0x80 (`06 01 80 82 01 c0 ...`).
    let mat = encode_matrix(&[0x02], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
    let mut inc_arc = vec![0x06, 0x01, 0x80, 0x82, 0x01, 0xc0, 0x00, 0x00, 0x01, 0x01];
    inc_arc.extend_from_slice(&[0x00, 0x01, 0x00]);
    for s in [1.0, 2.0, 0.0, 5.0, 0.0, std::f64::consts::TAU] {
        inc_arc.extend_from_slice(&encode_om_f64(s));
    }
    inc_arc.push(0x3f); // mat at idx 0 relative to idx 1

    // Full ellipse (idx 2 -> mat idx 0 via 0x3e): a=6, b=3, center=(1,2,0), angles 0..2pi.
    // Field order after ELLIPSE_DATA_MARKER:
    // `(start_angle, end_angle, cz, sx, sy, ex, ey, cx, cy, semi_major, semi_minor, sin_rot, cos_rot)`.
    let build_ellipse =
        |mat_rel: u8, a: f64, b: f64, t0: f64, t1: f64, end_override: Option<[f64; 2]>| {
            let mut el = vec![0x06, 0x00];
            el.extend_from_slice(&SKETCH_MATRIX_MARKER);
            el.push(mat_rel);
            el.extend_from_slice(&ELLIPSE_DATA_MARKER);
            let p0 = [1.0 + a * t0.cos(), 2.0 + b * t0.sin()];
            let p1 = end_override.unwrap_or([1.0 + a * t1.cos(), 2.0 + b * t1.sin()]);
            let scalars = [
                t0, t1, 0.0, p0[0], p0[1], p1[0], p1[1], 1.0, 2.0, a, b, 0.0, 1.0,
            ];
            for s in scalars {
                el.extend_from_slice(&encode_om_f64(s));
            }
            el
        };
    let full_ellipse = build_ellipse(0x3e, 6.0, 3.0, 0.0, std::f64::consts::TAU, None);
    // Partial ellipse with a < b (semi_major < semi_minor -> reordered + rotated).
    let partial_swapped = build_ellipse(0x3d, 2.0, 5.0, 0.0, std::f64::consts::FRAC_PI_2, None);
    // Invalid ellipse whose stored endpoint does not lie on the curve must be refused.
    let bad_ellipse = build_ellipse(
        0x3c,
        6.0,
        3.0,
        0.0,
        std::f64::consts::FRAC_PI_2,
        Some([99.0, 0.0]),
    );

    // Periodic polynomial spline (form = 0x08).
    let mut per_spline = vec![0x00];
    per_spline.extend_from_slice(&SPLINE_HEADER_MARKER);
    per_spline.extend_from_slice(&[0x04, 5, 4, 8]); // 4 poles, order 3, form 8
    per_spline.extend_from_slice(&SPLINE_KNOTS_MARKER);
    per_spline.push(8); // 7 knots
    for k in [0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0] {
        per_spline.extend_from_slice(&encode_om_f64(k));
    }
    per_spline.extend_from_slice(&SPLINE_POLES_MARKER);
    per_spline.push(17); // 4*4 + 1
    for p in [
        0.0, 0.0, 0.0, 1.0, 5.0, 0.0, 0.0, 1.0, 5.0, 5.0, 0.0, 1.0, 0.0, 5.0, 0.0, 1.0,
    ] {
        per_spline.extend_from_slice(&encode_om_f64(p));
    }

    // Section chain (idx 6) with non-0x45 header byte (0x40) and Format 2 row carrying two OM parameter bounds after `03 00`.
    let mut chain = vec![0x00];
    chain.extend_from_slice(&SECTION_HEADER_PREFIX);
    chain.push(0x40);
    chain.extend_from_slice(&SECTION_HEADER_SUFFIX);
    chain.extend_from_slice(&[0x01, 0x02]);
    chain.extend_from_slice(&[
        0x80, 0x00, 0x80, 0x01, 0xff, 0xff, 0x80, 0x00, 0x03, 0x00, 0x00, 0x01,
    ]);
    // Section object (idx 7) with header byte 0x40 referencing chain idx 6.
    let mut sec_obj = vec![0x5d];
    sec_obj.extend_from_slice(&SECTION_HEADER_PREFIX);
    sec_obj.push(0x40);
    sec_obj.extend_from_slice(&SECTION_HEADER_SUFFIX);
    sec_obj.extend_from_slice(&[0x01, 0x01, 0x03, 0x02, 0x01, 0x01, 0x02, 0x80, 0x06]);

    let bytes = build_model_section(
        &[
            (10, mat),
            (20, inc_arc),
            (30, full_ellipse),
            (40, partial_swapped),
            (50, bad_ellipse),
            (60, per_spline),
            (70, chain),
            (80, sec_obj),
        ],
        false,
    );
    let spans = scan_om_sections(&bytes, 0);
    let table = ModelObjectTable::parse(spans[0]).expect("model table");

    // Included-curve arc decodes cleanly.
    let arc = parse_model_arc(&table, 1, table.object(1).unwrap().0, 1.0).expect("included arc");
    assert!((arc.radius - 5.0).abs() < 1e-12);

    let origin = Point3::new(0.0, 0.0, 0.0);
    let basis = [
        Vector3::new(1.0, 0.0, 0.0),
        Vector3::new(0.0, 1.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
    ];
    let el_full =
        parse_model_ellipse(&table, 2, table.object(2).unwrap().0, 1.0).expect("full ellipse");
    let proj_full = project_ellipse(el_full, origin, basis, tolerances.linear.get())
        .expect("projected full ellipse");
    assert!(matches!(
        proj_full,
        PlanarCurve::Ellipse { range: None, .. }
    ));

    let el_swap =
        parse_model_ellipse(&table, 3, table.object(3).unwrap().0, 1.0).expect("swapped ellipse");
    let proj_swap = project_ellipse(el_swap, origin, basis, tolerances.linear.get())
        .expect("projected swapped ellipse");
    match proj_swap {
        PlanarCurve::Ellipse {
            radii,
            range: Some(_),
            ..
        } => {
            assert!(radii[0].get() >= radii[1].get());
            assert!((radii[0].get() - 5.0).abs() < 1e-9);
            assert!((radii[1].get() - 2.0).abs() < 1e-9);
        }
        other => panic!("expected partial ellipse, got {other:?}"),
    }

    assert!(parse_model_ellipse(&table, 4, table.object(4).unwrap().0, 1.0).is_none());

    let parsed_per = parse_model_spline(table.object(5).unwrap().0, 1.0).expect("periodic spline");
    assert_eq!(parsed_per.degree, 2);
    assert_eq!(parsed_per.poles.len(), 4);

    assert_eq!(parse_section_sketch_refs(&table, 7), vec![20]);
}

#[test]
fn expression_table_reads_direct_literal_and_evaluated_tail_scalars() {
    // Build a minimal expression section with two named expressions:
    // oid 100: direct numeric formula `04 04 "12" 00 ...` (after name)
    // oid 101: named expression with evaluated OM scalar tail `ff 00 0a 00*10 11 05 01 01 01 00 <om_f64(6.0)>`
    let mut e100 = vec![0x04, 0x04, b'p', b'1', 0x00, 0x04, 0x04, b'1', b'2', 0x00];
    e100.push(0xff);
    let mut e101 = vec![0x04, 0x04, b'p', b'2', 0x00, 0x06, 0x01, 0xff, 0x00, 0x0a];
    e101.extend_from_slice(&[0x00; 10]);
    e101.extend_from_slice(&[0x11, 0x05, 0x01, 0x01, 0x01, 0x00]);
    e101.extend_from_slice(&encode_om_f64(6.0));
    e101.push(0xff);

    let mut sec = Vec::new();
    sec.extend_from_slice(&OM_SECTION_PREFIX);
    sec.extend_from_slice(&[0, 0, 0, 0]);
    sec.extend_from_slice(b"OM\x01\x01");
    sec.extend_from_slice(b"UGS::EXP_expression\x00");
    let objs = [(100u32, e100), (101u32, e101)];
    let mut offs = Vec::new();
    for (_, o) in &objs {
        offs.push(u32::try_from(sec.len() - OBJECT_BASE).unwrap());
        sec.extend_from_slice(&[0x01, 0x01]);
        sec.extend_from_slice(o);
    }
    sec.extend_from_slice(&0u32.to_le_bytes());
    for off in offs {
        sec.extend_from_slice(&off.to_le_bytes());
    }
    sec.extend_from_slice(&u32::try_from(objs.len()).unwrap().to_le_bytes());
    for (oid, _) in &objs {
        sec.extend_from_slice(&oid.to_le_bytes());
    }
    let plen = u32::try_from(sec.len() - 16).unwrap();
    sec[8..12].copy_from_slice(&plen.to_be_bytes());

    let table = ExpressionObjectTable::parse(OmSectionSpan {
        file_offset: 0,
        bytes: &sec,
    })
    .expect("expression table");
    assert_eq!(
        table.named_expression_scalar(table.index_by_oid(100).unwrap()),
        Some(12.0)
    );
    assert!(
        (table
            .named_expression_scalar(table.index_by_oid(101).unwrap())
            .unwrap()
            - 6.0)
            .abs()
            < 1e-12
    );
    assert_eq!(table.index_by_oid(999), None);
    assert_eq!(table.named_expression_scalar(99), None);
}

#[test]
fn expression_object_bytes_do_not_overlap_next_object() {
    let e0 = vec![
        0x04, 0x04, b'p', b'1', 0x00, 0x04, 0x04, b'1', b'2', 0x00, 0xff,
    ];
    let e1 = vec![
        0x04, 0x04, b'p', b'2', 0x00, 0x04, 0x04, b'3', b'4', 0x00, 0xff,
    ];
    let mut sec = Vec::new();
    sec.extend_from_slice(&OM_SECTION_PREFIX);
    sec.extend_from_slice(&[0, 0, 0, 0]);
    sec.extend_from_slice(b"OM\x01\x01");
    sec.extend_from_slice(b"UGS::EXP_expression\x00");
    let objs = [(100u32, e0.clone()), (101u32, e1.clone())];
    let mut offs = Vec::new();
    for (_, o) in &objs {
        offs.push(u32::try_from(sec.len() - OBJECT_BASE).unwrap());
        sec.extend_from_slice(&[0x01, 0x01]);
        sec.extend_from_slice(o);
    }
    sec.extend_from_slice(&0u32.to_le_bytes());
    for off in offs {
        sec.extend_from_slice(&off.to_le_bytes());
    }
    sec.extend_from_slice(&u32::try_from(objs.len()).unwrap().to_le_bytes());
    for (oid, _) in &objs {
        sec.extend_from_slice(&oid.to_le_bytes());
    }
    let plen = u32::try_from(sec.len() - 16).unwrap();
    sec[8..12].copy_from_slice(&plen.to_be_bytes());

    let table = ExpressionObjectTable::parse(OmSectionSpan {
        file_offset: 0,
        bytes: &sec,
    })
    .expect("expression table");
    let b0 = table.object_bytes(0).expect("object 0");
    let b1 = table.object_bytes(1).expect("object 1");
    assert_eq!(b0, e0.as_slice());
    assert!(b1.starts_with(e1.as_slice()));
}

#[test]
fn fixed_object_table_handles_boundary_crossing_monotone_run() {
    let mut sec = vec![0u8; 32];
    sec.extend_from_slice(&0u32.to_le_bytes());
    for v in [1u32, 1, 0x100, 0x100] {
        sec.extend_from_slice(&v.to_le_bytes());
    }
    for _ in 0..20_000 {
        sec.extend_from_slice(&0x10000u32.to_le_bytes());
    }
    sec.extend_from_slice(&999_999u32.to_le_bytes());
    assert!(ModelObjectTable::parse(OmSectionSpan {
        file_offset: 0,
        bytes: &sec,
    })
    .is_none());
}

#[test]
fn polynomial_spline_accepts_forms_3_and_7_with_unit_weights() {
    // Form 3 (clamped piecewise-polynomial quadratic): 3 poles, order 3, 6 knots.
    let mut form3 = vec![0x00];
    form3.extend_from_slice(&SPLINE_HEADER_MARKER);
    form3.extend_from_slice(&[0x04, 4, 4, 3]);
    form3.extend_from_slice(&SPLINE_KNOTS_MARKER);
    form3.push(7);
    for k in [0.0, 0.0, 0.0, 1.0, 1.0, 1.0] {
        form3.extend_from_slice(&encode_om_f64(k));
    }
    form3.extend_from_slice(&SPLINE_POLES_MARKER);
    form3.push(13);
    for p in [0.0, 0.0, 0.0, 1.0, 5.0, 10.0, 0.0, 1.0, 10.0, 0.0, 0.0, 1.0] {
        form3.extend_from_slice(&encode_om_f64(p));
    }
    let s3 = parse_model_spline(&form3, 1.0).expect("form 3 polynomial spline");
    assert_eq!(s3.degree, 2);
    assert_eq!(s3.poles.len(), 3);

    // Form 7 (piecewise-linear): 3 poles, order 2, 5 knots.
    let mut form7 = vec![0x00];
    form7.extend_from_slice(&SPLINE_HEADER_MARKER);
    form7.extend_from_slice(&[0x04, 4, 3, 7]);
    form7.extend_from_slice(&SPLINE_KNOTS_MARKER);
    form7.push(6);
    for k in [0.0, 0.0, 0.5, 1.0, 1.0] {
        form7.extend_from_slice(&encode_om_f64(k));
    }
    form7.extend_from_slice(&SPLINE_POLES_MARKER);
    form7.push(13);
    for p in [0.0, 0.0, 0.0, 1.0, 5.0, 5.0, 0.0, 1.0, 10.0, 0.0, 0.0, 1.0] {
        form7.extend_from_slice(&encode_om_f64(p));
    }
    let s7 = parse_model_spline(&form7, 1.0).expect("form 7 piecewise-linear spline");
    assert_eq!(s7.degree, 1);
    assert_eq!(s7.poles.len(), 3);

    // Non-unit weight on form 3 must still be refused.
    let mut bad_form3 = vec![0x00];
    bad_form3.extend_from_slice(&SPLINE_HEADER_MARKER);
    bad_form3.extend_from_slice(&[0x04, 4, 4, 3]);
    bad_form3.extend_from_slice(&SPLINE_KNOTS_MARKER);
    bad_form3.push(7);
    for k in [0.0, 0.0, 0.0, 1.0, 1.0, 1.0] {
        bad_form3.extend_from_slice(&encode_om_f64(k));
    }
    bad_form3.extend_from_slice(&SPLINE_POLES_MARKER);
    bad_form3.push(13);
    for p in [0.0, 0.0, 0.0, 1.0, 5.0, 10.0, 0.0, 2.0, 10.0, 0.0, 0.0, 1.0] {
        bad_form3.extend_from_slice(&encode_om_f64(p));
    }
    assert!(parse_model_spline(&bad_form3, 1.0).is_none());

    // Unsupported form 4 must still be refused.
    let mut bad_form = form3;
    bad_form[8] = 4;
    assert!(parse_model_spline(&bad_form, 1.0).is_none());
}

#[test]
fn off_plane_external_reference_entities_are_excluded_without_charging_unprojected() {
    let mat_bytes = encode_matrix(&[0x01], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
    let make_line = |attr: u8, flag: u8, z: f64| {
        let mut obj = vec![
            0x04, 0x01, attr, 0x01, 0xc0, 0x45, flag, 0x00, 0x80, 0x86, 0x02,
        ];
        obj.extend_from_slice(&[0x00, 0x01, 0x00]);
        for s in [0.0, 0.0, z, 10.0, 0.0, z] {
            obj.extend_from_slice(&encode_om_f64(s));
        }
        obj
    };
    let make_point = |attr: u8, flag: u8, z: f64| {
        let mut obj = vec![
            0x03, 0x01, attr, 0x01, 0xc0, 0x45, flag, 0x00, 0x80, 0x86, 0x02,
        ];
        obj.extend_from_slice(&[0x00, 0x01]);
        for s in [1.0, 2.0, z] {
            obj.extend_from_slice(&encode_om_f64(s));
        }
        obj
    };
    let make_arc = |attr: u8, flag: u8, z: f64| {
        let mut obj = vec![
            0x06, 0x01, attr, 0x01, 0xc0, 0x43, flag, 0x00, 0x80, 0x86, 0x02,
        ];
        obj.extend_from_slice(&[0x00, 0x01, 0x00]);
        for s in [0.0, 0.0, z, 5.0, 0.0, std::f64::consts::FRAC_PI_2] {
            obj.extend_from_slice(&encode_om_f64(s));
        }
        // Relative reference back to matrix at index 0 from index 3.
        obj.push(0x40 - 3);
        obj
    };

    let section = build_model_section(
        &[
            (10, mat_bytes),
            (11, make_line(0x03, 0x10, 12.0)),
            (12, make_point(0x03, 0x10, -8.0)),
            (13, make_arc(0x03, 0x10, 5.0)),
            (14, make_line(0x03, 0x10, 0.0)),
            (15, make_line(0x04, 0x04, 12.0)),
            (16, make_line(0x03, 0x04, 12.0)),
        ],
        false,
    );
    let table = ModelObjectTable::parse(OmSectionSpan {
        file_offset: 0,
        bytes: &section,
    })
    .expect("model table");
    let space = SketchFrame {
        origin: Point3::new(0.0, 0.0, 0.0),
        basis: [
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
        ],
        linear_tol: 1.0e-6,
        plane_tol: 1.0e-2,
        length_scale: 1.0,
    };

    // Off-plane external references (`attr = 03`, `flag = 10`) are excluded.
    for idx in [1, 2, 3] {
        assert!(matches!(
            project_entity_to_plane(&table, idx, table.object(idx).unwrap().0, &space),
            SketchProjection::ExcludedExternalRef
        ));
    }
    // In-plane external reference entities still project.
    assert!(matches!(
        project_entity_to_plane(&table, 4, table.object(4).unwrap().0, &space),
        SketchProjection::Projected(PlanarCurve::Line { .. })
    ));
    // Non-external-ref off-plane entities (`attr = 04` or `flag = 04`) remain unprojected.
    for idx in [5, 6] {
        assert!(matches!(
            project_entity_to_plane(&table, idx, table.object(idx).unwrap().0, &space),
            SketchProjection::Unprojected
        ));
    }
}

#[test]
fn an_object_starts_with_its_save_numbers() {
    let name = [0x04, 0x04, b'p', b'1', 0x00, 0xff];
    let mut constant = CONST_SCALAR_EXPR_PREFIX.to_vec();
    constant.extend([0x41, 0x01, 0x02, 0xff]);
    // One byte holds the number plus one, and two bytes hold 127 and more.
    for saves in [
        &[0x01, 0x7f][..],
        &[0x01, 0x80, 0x7f],
        &[0x80, 0x82, 0x80, 0xc8],
    ] {
        let mut section = [&OM_SECTION_PREFIX[..], &[0; 4], b"OM\x01\x01"].concat();
        section.extend(b"UGS::EXP_expression\x00");
        let mut places = Vec::new();
        for fields in [&name[..], &constant] {
            places.push(u32::try_from(section.len() - OBJECT_BASE).unwrap());
            section.extend([saves, fields].concat());
        }
        section.extend([0; 4]);
        for word in places.into_iter().chain([2, 100, 101]) {
            section.extend(word.to_le_bytes());
        }
        let table = ExpressionObjectTable::parse(OmSectionSpan {
            file_offset: 0,
            bytes: &section,
        })
        .unwrap();
        assert_eq!(table.expression_name(0), Some("p1"), "{saves:02x?}");
        assert_eq!(table.constant_scalar(1), Some(2.0), "{saves:02x?}");
    }
}

#[test]
fn a_section_header_follows_the_longest_save_numbers_and_link() {
    let head = [0xc0, 0x10, 0x00, 0xc0, 0x10, 0x01, 0xa1, 0x00, 0x00];
    let object = [&head[..], &SECTION_HEADER_MARKER].concat();
    let mut at = 0;
    assert_eq!(read_saves(&object, &mut at), Some([0x1000, 0x1001]));
    assert_eq!(
        read_model_ref(&object, &mut at, 0),
        Some(ModelRef::Index(0x1_0000))
    );
    assert_eq!(find_section_header(&object), Some(at));
}

#[test]
fn an_object_behind_the_last_object_id_is_reached_by_its_place() {
    let section = build_model_section(&[(10, vec![0x0a; 3]), (20, vec![0x0b; 4])], true);
    // The table then states two IDs for three objects.
    let table = ModelObjectTable::parse(scan_om_sections(&section, 0)[0]).unwrap();
    assert_eq!(table.object(1).unwrap().0, [0x0b; 4]);
    assert_eq!(
        (table.object(2).unwrap().0.len(), table.object_id(2)),
        (0, None)
    );
    assert!(table.object(3).is_none());
}

#[test]
fn a_section_with_view_caches_has_any_number_of_objects_without_an_id() {
    // Two objects with IDs, and `caches` objects behind them.
    let table = |class: &[u8], caches: u8| {
        let mut section = [
            &OM_SECTION_PREFIX[..],
            &[0; 4],
            b"OM\x01\x01",
            class,
            &[0xaa; 16],
        ]
        .concat();
        let mut places = Vec::new();
        for object in 0..2 + caches {
            places.push(u32::try_from(section.len() - OBJECT_BASE).unwrap());
            section.extend([0x0a, object]);
        }
        section.extend([0; 4]);
        for word in places.into_iter().chain([2, 10, 20]) {
            section.extend(word.to_le_bytes());
        }
        let span = OmSectionSpan {
            file_offset: 0,
            bytes: &section,
        };
        let mut table = ModelObjectTable::parse(span)?;
        assert_eq!((table.object_id(0), table.index_by_oid(10)), (None, None));
        table.set_first_cache(1);
        assert_eq!(
            (table.object_id(0), table.index_by_oid(10)),
            (Some(10), Some(0))
        );
        assert_eq!((table.object_id(1), table.index_by_oid(20)), (None, None));
        table.object(3).map(|(bytes, _)| bytes.to_vec())
    };
    for caches in [3, 8, 40] {
        assert_eq!(table(VIEW_CACHE_CLASS, caches), Some(vec![0x0a, 3]));
        assert_eq!(table(b"UGS::MATRIX", caches), None);
    }
}

#[test]
fn a_sketch_reads_each_of_128_entities_and_a_name_of_130_letters() {
    let mut line = vec![
        0x06, 0x00, 0x04, 0x01, 0x04, 0x01, 0xc0, 0x45, 0x04, 0x04, 0x80, 0x86, 0x02, 0x00, 0x03,
        0x00,
    ];
    for value in [0.0, 0.0, 0.0, 20.0, 0.0, 0.0] {
        line.extend(encode_om_f64(value));
    }
    let mut sketch = vec![0x06, 0x00];
    sketch.extend(SKETCH_MATRIX_MARKER);
    sketch.push(0x3e);
    sketch.extend(SKETCH_GEOM_ENTITIES_MARKER);
    sketch.extend([0x80, 0x80]);
    sketch.extend([0xff; 127]);
    sketch.push(0x3f);
    sketch.extend(SKETCH_ORIGIN_MARKER);
    for _ in 0..3 {
        sketch.extend(encode_om_f64(0.0));
    }
    let mut frame = vec![0x06, 0x00, 0x03, 0x80, 0x83];
    frame.extend([b'S'; 130]);
    frame.push(0);
    frame.extend(SKETCH_PERMANENT_CS_MARKER);
    frame.push(0x3f);
    let section = build_model_section(
        &[
            (
                100,
                encode_matrix(&[0x03], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
            ),
            (101, line),
            (102, sketch),
            (103, frame),
        ],
        false,
    );
    let table = ModelObjectTable::parse(scan_om_sections(&section, 0)[0]).unwrap();
    let sketch = parse_sketch_from_new_sketch(&table, 3, 1.0, &Tolerances::default()).unwrap();
    assert_eq!(sketch.entities.len(), 1);
    assert_eq!(sketch.name, Some("S".repeat(130)));
}
