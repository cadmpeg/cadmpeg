use super::{final_scale, lane_scales};
use crate::carchive::reader::{Scale, ScaleCenter, ScaleTail};
use crate::loss::SldprtLossCode;
use crate::records::{FeatureInputClass, FeatureInputName};
use crate::test_support::records::input_class;
use crate::test_support::records::input_name;

fn class(name: &str, offset: u64) -> FeatureInputClass {
    input_class(&format!("class-{offset}"), "lane", offset, name)
}

fn name(value: &str, offset: u64) -> FeatureInputName {
    input_name(&format!("name-{offset}"), "lane", offset, value)
}

/// Forty zero bytes and the tail of a scale with `identifiers` whose center
/// word is `0`.
fn stream(factors: [f64; 3], identifiers: &[u32]) -> Vec<u8> {
    centered(factors, 0, identifiers)
}

/// Forty zero bytes and the tail of a scale with the center word `center` and
/// `identifiers`.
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
            scale: scaled([3.0; 3], ScaleCenter::Origin),
        }];
        let mut losses = Vec::new();
        super::store_scales(lane_scales(walked, &lane, &mut losses), &mut histories);
        assert!(losses.is_empty());
        for feature in &histories[0].features {
            assert_eq!(
                feature.properties.get("ScaleFactors").map(String::as_str),
                if duplicate { None } else { Some("3,3,3") }
            );
            assert_eq!(
                feature.properties.get("ScaleCenter").map(String::as_str),
                if duplicate { None } else { Some("Origin") }
            );
        }
    }
}
