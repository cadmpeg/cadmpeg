use super::{final_scale, lane_scales, parse_tail};
use crate::carchive::reader::{Scale, ScaleTail};
use crate::loss::SldprtLossCode;
use crate::records::{FeatureInputClass, FeatureInputName};
use crate::stored::ScaleCenter;
use crate::test_support::records::input_class;
use crate::test_support::records::input_name;

fn class(name: &str, offset: u64) -> FeatureInputClass {
    input_class(&format!("class-{offset}"), "lane", offset, name)
}

fn name(value: &str, offset: u64) -> FeatureInputName {
    input_name(&format!("name-{offset}"), "lane", offset, value)
}

fn stream(factors: [f64; 3], identifiers: &[u32]) -> Vec<u8> {
    centered(factors, 0, identifiers)
}

fn centered(factors: [f64; 3], center: u32, identifiers: &[u32]) -> Vec<u8> {
    let mut bytes = vec![0; 40];
    for factor in factors {
        bytes.extend(factor.to_le_bytes());
    }
    bytes.extend(center.to_le_bytes());
    bytes.extend([0; 4]);
    bytes.extend(u32::try_from(identifiers.len()).unwrap().to_le_bytes());
    for identifier in identifiers {
        bytes.extend(identifier.to_le_bytes());
    }
    bytes
}

fn read(bytes: &[u8]) -> Option<Scale> {
    final_scale(
        bytes,
        &[class("moExtrusion_c", 3), class("moScale_c", 10)],
        &[name("Boss", 5), name("Scale1", 20)],
        "Scale1",
    )
}

fn scaled(factors: [f64; 3], center: ScaleCenter) -> Scale {
    Scale {
        factors,
        center,
        bodies: None,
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

fn lane(bytes: Vec<u8>) -> crate::records::FeatureInputLane {
    let mut lane = crate::test_support::hops::EdgeLane::new().lane();
    lane.native_payload = bytes.into();
    lane.classes = vec![class("moExtrusion_c", 3), class("moScale_c", 10)];
    lane.names = vec![name("Boss", 5), name("Scale1", 20)];
    lane
}

#[test]
fn duplicate_walked_names_drop_factors_without_tail_recovery() {
    for count in [2, 3] {
        let lane = lane(stream([0.5, 2.0, 0.5], &[]));
        let walked = (0..count)
            .map(|index| ScaleTail {
                name: Some("Scale1".into()),
                scale: scaled([f64::from(index + 1); 3], ScaleCenter::Centroid),
            })
            .collect();
        let mut losses = Vec::new();
        assert!(lane_scales(walked, &lane, &mut losses).is_empty());
        assert_eq!(losses.len(), 1);
        assert_eq!(
            losses[0],
            SldprtLossCode::FeatureScaleNameDuplicate.note(format!(
                "Scale name \"Scale1\" occurs on {count} walked scale objects; factors and center are unread."
            ))
        );
    }
}

#[test]
fn scale_factors_require_one_history_feature_of_the_name() {
    use crate::test_support::datums::plane_record;
    use crate::test_support::history::history;
    let record = |source: u32, class: Option<&str>| {
        let mut record = plane_record("Scale1", source, source, None);
        record.input_class = class.map(str::to_owned);
        record
    };
    for (second, stated) in [
        (None, [true, false]),
        (Some(None), [true, false]),
        (Some(Some("moScale_c")), [false, false]),
    ] {
        let mut features = vec![record(1, Some("moScale_c"))];
        features.extend(second.map(|class| record(2, class)));
        let mut histories = vec![history(features)];
        let lane = lane(Vec::new());
        let walked = vec![ScaleTail {
            name: Some("Scale1".into()),
            scale: scaled([3.0; 3], ScaleCenter::Origin),
        }];
        let mut losses = Vec::new();
        let scales = lane_scales(walked, &lane, &mut losses);
        super::store_scales(
            [(&lane, scales)].into_iter(),
            None,
            &mut histories,
            &mut losses,
        );
        let refused = !stated.contains(&true);
        let duplicate = SldprtLossCode::FeatureScaleNameDuplicate.kind();
        let codes = losses.iter().map(|loss| &loss.code).collect::<Vec<_>>();
        assert_eq!(codes, vec![&duplicate; usize::from(refused)]);
        for (feature, stated) in histories[0].features.iter().zip(stated) {
            assert_eq!(
                feature.properties.get("ScaleFactors").map(String::as_str),
                stated.then_some("3,3,3")
            );
            assert_eq!(
                feature.properties.get("ScaleCenter").map(String::as_str),
                stated.then_some("Origin")
            );
        }
    }
}

#[test]
fn the_stream_of_the_active_configuration_states_the_scale() {
    use crate::test_support::datums::plane_record;
    use crate::test_support::history::history;
    let stream = |slot: &str| crate::records::FeatureInputLane {
        id: format!("lane-{slot}"),
        configuration: Some(slot.into()),
        ..lane(Vec::new())
    };
    let lanes = ["0", "1"].map(stream);
    for (active, stated, assumed) in [
        (Some(0), "2,2,2", false),
        (Some(1), "3,3,3", false),
        (None, "2,2,2", true),
    ] {
        let mut histories = vec![history(vec![plane_record("Scale1", 1, 0, None)])];
        let mut losses = Vec::new();
        let scales = [2.0, 3.0].map(|factor| {
            vec![(
                "Scale1".to_owned(),
                scaled([factor; 3], ScaleCenter::Origin),
            )]
        });
        super::store_scales(
            lanes.iter().zip(scales),
            active,
            &mut histories,
            &mut losses,
        );
        let properties = &histories[0].features[0].properties;
        assert_eq!(
            properties.get("ScaleFactors").map(String::as_str),
            Some(stated)
        );
        let codes = losses.iter().map(|loss| &loss.code).collect::<Vec<_>>();
        let assumption = SldprtLossCode::FeatureStreamReadingAssumed.kind();
        assert_eq!(codes, vec![&assumption; usize::from(assumed)]);
    }
}

#[test]
fn both_readers_of_a_tail_take_a_negative_factor() {
    let bytes = stream([-0.5; 3], &[]);
    assert_eq!(read(&bytes), Some(scaled([-0.5; 3], ScaleCenter::Centroid)));
    let tail = parse_tail(&bytes, 36).expect("the same tail inside a stream");
    assert_eq!(tail.factors, [-0.5; 3]);
}
