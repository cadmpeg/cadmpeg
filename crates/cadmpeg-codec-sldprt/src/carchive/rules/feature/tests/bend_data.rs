use crate::carchive::reader::Reader;
use crate::carchive::rules::feature::bend_data::{line_tail, singlebenddata};
use crate::carchive::rules::feature::next_object_within;
use crate::carchive::rules::feature::M12345;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use std::collections::HashMap;

/// The declaration of `moSingleBendData_c`.
fn declaration() -> Vec<u8> {
    let name = b"moSingleBendData_c";
    let mut bytes = vec![0xff, 0xff, 1, 0];
    bytes.extend(u16::try_from(name.len()).expect("name").to_le_bytes());
    bytes.extend(name);
    bytes
}

/// A bend element's radius and flag.
fn element(radius: f64, flag: u32) -> Vec<u8> {
    let mut bytes = radius.to_le_bytes().to_vec();
    bytes.extend(flag.to_le_bytes());
    bytes
}

fn with_reader<T>(bytes: &[u8], f: impl FnOnce(&mut Reader<'_>) -> T) -> T {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, bytes, 0, HashMap::new(), 0, None);
    f(&mut reader)
}

#[test]
fn a_bend_element_reads_its_radius_and_flag() {
    for (radius, flag) in [(-1.0, 1), (0.002, 0)] {
        let bytes = element(radius, flag);
        let (value, end) = with_reader(&bytes, |r| (singlebenddata(r), r.p));
        let value = value.expect("bend data");
        assert_eq!(value.get("radius").as_f64(), Some(radius));
        assert_eq!(end, bytes.len());
    }
}

#[test]
fn a_bend_element_refuses_a_flag_above_one() {
    let bytes = element(-1.0, 2);
    assert!(with_reader(&bytes, singlebenddata).is_err());
}

#[test]
fn the_next_object_search_stops_at_a_bend_element_declaration() {
    let mut bytes = 0.5_f64.to_le_bytes().to_vec();
    bytes.extend([0, 0, 0, 0, 2, 0, 0, 0]);
    let at = bytes.len();
    bytes.extend(declaration());
    bytes.extend(element(-1.0, 1));
    bytes.resize(bytes.len() + 16, 0);
    let found = with_reader(&bytes, |r| next_object_within(r, 0, bytes.len()));
    assert_eq!(found, Ok(Some(at)));
}

/// A line reference's tail: `lead` bytes, the -12345 run, u32 `0`, version `0x4a38`, twelve zero
/// bytes, i32 `-1`, eight zero bytes, `values` and five zero bytes, then a declaration.
fn line(lead: &[u8], values: &[f64; 7]) -> (Vec<u8>, usize) {
    let mut bytes = lead.to_vec();
    bytes.extend(M12345);
    bytes.extend([0; 4]);
    bytes.extend(0x4a38_u32.to_le_bytes());
    bytes.extend([0; 12]);
    bytes.extend([0xff; 4]);
    bytes.extend([0; 8]);
    for v in values {
        bytes.extend(v.to_le_bytes());
    }
    bytes.extend([0; 5]);
    let end = bytes.len();
    bytes.extend(declaration());
    bytes.extend(element(-1.0, 1));
    (bytes, end)
}

#[test]
fn a_line_tail_reads_its_values_whatever_their_bytes() {
    let mut lead = vec![0; 62];
    lead.extend([1, 0, 0, 0, 0, 0, 0, 0, 0xe1, 0, 0, 0]);
    lead.extend([0; 12]);
    // The first value opens with the bytes of a class tag.
    let first = f64::from_le_bytes([0x24, 0x80, 0xf2, 0x96, 0xc0, 0xb1, 0xaa, 0x3f]);
    let values = [first, -0.239, 0.017, 0.405, -0.391, 0.061, -0.918];
    let (bytes, end) = line(&lead, &values);
    let (tail, at) = with_reader(&bytes, |r| (line_tail(r), r.p));
    let tail = tail.expect("line tail").expect("layout");
    assert_eq!(at, end);
    assert_eq!(tail.get("version").as_int(), Some(0x4a38));
    assert_eq!(tail.get("values").as_list().map(<[_]>::len), Some(7));
}

#[test]
fn a_line_tail_is_absent_without_its_layout() {
    let (mut bytes, _) = line(&[0; 8], &[0.0; 7]);
    let ffs = bytes.iter().position(|&b| b == 0xff).expect("ffs");
    bytes[ffs] = 0;
    let (tail, at) = with_reader(&bytes, |r| (line_tail(r), r.p));
    assert_eq!(tail, Ok(None));
    assert_eq!(at, 0);
}

#[test]
fn a_mirrored_part_bounds_only_its_bends_tails() {
    let bytes = [0; 8];
    with_reader(&bytes, |r| {
        assert!(crate::carchive::rules::feature::bend_data::bounds_tail(
            r,
            "moSolidToSheetMetal_c"
        ));
        assert!(!crate::carchive::rules::feature::bend_data::bounds_tail(
            r,
            "moMirrorStock_c"
        ));
    });
}

#[test]
fn a_mirrored_part_bounds_a_bends_tail_after_the_bend_opened_nested_objects() {
    let bytes = [0; 8];
    with_reader(&bytes, |r| {
        r.open.push(("moMirrorStock_c".into(), 0));
        r.open.push(("moOneBend_c".into(), 0));
        for class in ["moOneBend_c", "moNodeName_c"] {
            r.trace.push(crate::carchive::reader::Trace {
                class: class.into(),
                body: 0,
                at: 0,
            });
        }
        assert!(crate::carchive::rules::feature::bend_data::bounds_tail(
            r,
            "moMirrorStock_c"
        ));
    });
}

#[test]
fn a_bend_without_a_feature_component_has_no_lead_unless_a_display_follows() {
    let mut bytes = Vec::new();
    bytes.extend(1_u32.to_le_bytes());
    bytes.resize(40, 0);
    with_reader(&bytes, |r| {
        let lead = crate::carchive::rules::feature::bend_data::null_feature_lead(
            r,
            &crate::carchive::reader::Ptr::Null,
        );
        assert_eq!(lead, Ok(None));
    });
}
