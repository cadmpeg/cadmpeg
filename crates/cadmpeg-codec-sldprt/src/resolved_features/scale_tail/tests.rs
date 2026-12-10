use super::final_factors;
use crate::records::{FeatureInputClass, FeatureInputName};

fn class(name: &str, offset: u64) -> FeatureInputClass {
    FeatureInputClass {
        id: format!("class-{offset}"),
        parent: "lane".into(),
        ordinal: 0,
        offset,
        name: name.into(),
    }
}

fn name(value: &str, offset: u64) -> FeatureInputName {
    FeatureInputName {
        id: format!("name-{offset}"),
        parent: "lane".into(),
        ordinal: 0,
        offset,
        object_id: None,
        value: value.into(),
    }
}

/// A stream of `lead` zero bytes and the tail of a scale with `identifiers`.
fn stream(factors: [f64; 3], identifiers: &[u32]) -> Vec<u8> {
    let mut bytes = vec![0; 40];
    for factor in factors {
        bytes.extend(factor.to_le_bytes());
    }
    bytes.extend([0; 8]);
    bytes.extend(u32::try_from(identifiers.len()).unwrap().to_le_bytes());
    for identifier in identifiers {
        bytes.extend(identifier.to_le_bytes());
    }
    bytes
}

fn read(bytes: &[u8]) -> Option<[f64; 3]> {
    final_factors(
        bytes,
        &[class("moExtrusion_c", 3), class("moScale_c", 10)],
        &[name("Boss", 5), name("Scale1", 20)],
        "Scale1",
    )
}

#[test]
fn a_scale_that_ends_the_stream_gives_its_factors_for_each_identifier_count() {
    for identifiers in [&[][..], &[100_001], &[100_001, 100_002, 100_003]] {
        let bytes = stream([0.5, 2.0, 0.5], identifiers);
        assert_eq!(read(&bytes), Some([0.5, 2.0, 0.5]), "{identifiers:?}");
    }
}

#[test]
fn a_tail_with_a_nonzero_field_gives_no_factors() {
    let bytes = stream([0.5, 2.0, 0.5], &[]);
    for at in [40 + 24, 40 + 28, 40 + 30, 40 + 32] {
        let mut bytes = bytes.clone();
        bytes[at] = 1;
        assert_eq!(read(&bytes), None, "{at}");
    }
}

#[test]
fn a_zero_or_a_nonfinite_factor_gives_no_factors() {
    for factors in [
        [0.5, 0.0, 0.5],
        [0.5, f64::NAN, 0.5],
        [f64::INFINITY, 1.0, 1.0],
    ] {
        assert_eq!(read(&stream(factors, &[])), None, "{factors:?}");
    }
}

#[test]
fn a_scale_that_is_not_the_last_object_gives_no_factors() {
    let bytes = stream([0.5, 2.0, 0.5], &[]);
    let classes = [class("moScale_c", 10), class("moExtrusion_c", 30)];
    let names = [name("Scale1", 20), name("Boss", 35)];
    assert_eq!(final_factors(&bytes, &classes, &names, "Scale1"), None);
    let classes = [class("moScale_c", 10)];
    let names = [name("Scale1", 20), name("Boss", 35)];
    assert_eq!(final_factors(&bytes, &classes, &names, "Scale1"), None);
    assert_eq!(final_factors(&bytes, &classes, &names[..1], "Other"), None);
}

#[test]
fn a_stream_shorter_than_the_tail_gives_no_factors() {
    assert_eq!(read(&[0; 20]), None);
    assert_eq!(read(&[]), None);
}
