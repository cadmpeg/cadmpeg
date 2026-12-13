use super::{final_factors, lane_scales};
use crate::carchive::reader::ScaleTail;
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

fn lane(bytes: Vec<u8>) -> crate::records::FeatureInputLane {
    let mut lane = crate::test_support::hops::EdgeLane::new().lane();
    lane.native_payload = bytes.into();
    lane.classes = vec![class("moExtrusion_c", 3), class("moScale_c", 10)];
    lane.names = vec![name("Boss", 5), name("Scale1", 20)];
    lane
}

#[test]
fn a_lane_takes_the_walked_factors_before_the_factors_at_the_stream_end() {
    let lane = lane(stream([0.5, 2.0, 0.5], &[]));
    assert_eq!(
        lane_scales(Vec::new(), &lane, &mut Vec::new()),
        vec![("Scale1".to_owned(), [0.5, 2.0, 0.5])]
    );
    let walked = ScaleTail {
        name: Some("Scale1".into()),
        factors: [3.0; 3],
    };
    assert_eq!(
        lane_scales(vec![walked], &lane, &mut Vec::new()),
        vec![("Scale1".to_owned(), [3.0; 3])]
    );
}

#[test]
fn a_lane_without_a_scale_at_its_end_gives_no_factors() {
    let mut lane = lane(stream([0.5, 2.0, 0.5], &[]));
    lane.classes[1] = class("moExtrusion_c", 10);
    assert_eq!(lane_scales(Vec::new(), &lane, &mut Vec::new()), Vec::new());
}

#[test]
fn duplicate_walked_names_drop_factors_without_tail_recovery() {
    for count in [2, 3] {
        let lane = lane(stream([0.5, 2.0, 0.5], &[]));
        let walked = (0..count)
            .map(|index| ScaleTail {
                name: Some("Scale1".into()),
                factors: [f64::from(index + 1); 3],
            })
            .collect();
        let mut losses = Vec::new();
        assert!(lane_scales(walked, &lane, &mut losses).is_empty());
        assert_eq!(losses.len(), 1);
        assert_eq!(
            losses[0],
            crate::loss::SldprtLossCode::FeatureScaleNameDuplicate.note(format!(
                "Scale name \"Scale1\" occurs on {count} walked scale objects; factors are unread."
            ))
        );
    }
}

#[test]
fn scale_factors_require_one_history_feature_of_the_name() {
    use crate::test_support::datums::{history, plane_record};
    for duplicate in [false, true] {
        let mut scale = plane_record("Scale1", 1, 0, None);
        scale.input_class = Some("moScale_c".into());
        let mut features = vec![scale];
        if duplicate {
            features.push(plane_record("Scale1", 2, 1, None));
        }
        let mut histories = vec![history(features)];
        let lane = lane(Vec::new());
        let walked = vec![ScaleTail {
            name: Some("Scale1".into()),
            factors: [3.0; 3],
        }];
        let mut losses = Vec::new();
        super::store_scales(lane_scales(walked, &lane, &mut losses), &mut histories);
        assert!(losses.is_empty());
        for feature in &histories[0].features {
            assert_eq!(
                feature.properties.get("ScaleFactors").map(String::as_str),
                if duplicate { None } else { Some("3,3,3") }
            );
        }
    }
}
