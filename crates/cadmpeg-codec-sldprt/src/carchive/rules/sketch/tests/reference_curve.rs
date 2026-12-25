use crate::test_support::carchive::declaration;
use crate::test_support::carchive::read_with;

use crate::carchive::reader::{Ptr, Res, Stop};
use crate::carchive::rules::feature::M12345;

const VERSION: u32 = 16000;

fn reference_curve(feature: u32, flag: u8, body: &[u8], ending: &[u8]) -> Vec<u8> {
    let mut bytes = declaration("moCompReferenceCurve_c");
    bytes.extend(declaration("moUnitComponent_c"));
    bytes.extend([2, 0, 0, 0]);
    bytes.extend([0; 39]);
    bytes.extend([0xff; 16]);
    bytes.extend([0; 20]);
    bytes.extend(feature.to_le_bytes());
    bytes.extend(1234_u32.to_le_bytes());
    bytes.extend(M12345);
    bytes.extend([0; 4]);
    bytes.extend(VERSION.to_le_bytes());
    bytes.extend([0; 6]);
    bytes.extend(1.0_f64.to_le_bytes());
    bytes.push(flag);
    bytes.extend(body);
    bytes.extend(ending);
    bytes
}

fn ending() -> Vec<u8> {
    let mut bytes = vec![0xff; 8];
    bytes.extend([0; 6]);
    bytes
}

fn read(bytes: &[u8]) -> (Res<Ptr>, usize) {
    read_with(bytes, Some(VERSION), |reader| {
        let result = reader.ptr(None);
        (result, reader.p)
    })
}

#[test]
fn a_reference_curve_with_flag_zero_has_no_body() {
    for feature in [7, 312] {
        let bytes = reference_curve(feature, 0, &[], &ending());
        let (result, end) = read(&bytes);
        assert!(result.is_ok(), "{result:?}");
        assert_eq!(end, bytes.len());
    }
}

#[test]
fn a_flag_of_one_and_a_byte_of_one_before_the_ff_bytes_have_no_body() {
    for feature in [7, 312] {
        let bytes = reference_curve(feature, 1, &[1], &ending());
        let (result, end) = read(&bytes);
        assert!(result.is_ok(), "{result:?}");
        assert_eq!(end, bytes.len());
    }
}

#[test]
fn a_flag_of_one_and_a_byte_of_one_need_the_eight_ff_bytes() {
    let mut short = vec![0xff; 7];
    short.extend([0; 7]);
    let bytes = reference_curve(7, 1, &[1], &short);
    assert!(matches!(read(&bytes).0, Err(Stop::Bad(_))));
}

#[test]
fn a_flag_of_one_and_another_byte_is_a_body() {
    for second in [2, 0x7f] {
        let bytes = reference_curve(7, 1, &[second], &ending());
        assert!(matches!(read(&bytes).0, Err(Stop::Bad(_))), "{second}");
    }
}
