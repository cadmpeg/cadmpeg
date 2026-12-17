use super::{final_scale, lane_scales};
use crate::carchive::reader::{Scale, ScaleCenter, ScaleTail};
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
    Scale { factors, center }
}

#[test]
fn a_scale_that_ends_the_stream_gives_its_factors_for_each_identifier_count() {
    for identifiers in [&[][..], &[100_001], &[100_001, 100_002, 100_003]] {
        let bytes = stream([0.5, 2.0, 0.5], identifiers);
        assert_eq!(
            read(&bytes),
            Some(scaled([0.5, 2.0, 0.5], ScaleCenter::Centroid)),
            "{identifiers:?}"
        );
    }
}

#[test]
fn the_center_word_states_the_centroid_or_the_origin() {
    for (word, center) in [(0, ScaleCenter::Centroid), (1, ScaleCenter::Origin)] {
        let bytes = centered([2.0; 3], word, &[100_001]);
        assert_eq!(read(&bytes), Some(scaled([2.0; 3], center)), "{word}");
    }
    assert_eq!(read(&centered([2.0; 3], 2, &[100_001])), None);
}

#[test]
fn a_tail_with_a_nonzero_field_gives_no_factors() {
    let bytes = stream([0.5, 2.0, 0.5], &[]);
    for at in [40 + 28, 40 + 30, 40 + 32] {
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
    assert_eq!(final_scale(&bytes, &classes, &names, "Scale1"), None);
    let classes = [class("moScale_c", 10)];
    let names = [name("Scale1", 20), name("Boss", 35)];
    assert_eq!(final_scale(&bytes, &classes, &names, "Scale1"), None);
    assert_eq!(final_scale(&bytes, &classes, &names[..1], "Other"), None);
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
        lane_scales(Vec::new(), &lane, 0, &mut Vec::new()),
        vec![(
            "Scale1".to_owned(),
            scaled([0.5, 2.0, 0.5], ScaleCenter::Centroid)
        )]
    );
    let walked = ScaleTail {
        name: Some("Scale1".into()),
        scale: scaled([3.0; 3], ScaleCenter::Origin),
    };
    assert_eq!(
        lane_scales(vec![walked], &lane, 0, &mut Vec::new()),
        vec![("Scale1".to_owned(), scaled([3.0; 3], ScaleCenter::Origin))]
    );
}

#[test]
fn a_lane_without_a_scale_at_its_end_gives_no_factors() {
    let mut lane = lane(stream([0.5, 2.0, 0.5], &[]));
    lane.classes[1] = class("moExtrusion_c", 10);
    assert_eq!(
        lane_scales(Vec::new(), &lane, 0, &mut Vec::new()),
        Vec::new()
    );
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
        assert!(lane_scales(walked, &lane, 0, &mut losses).is_empty());
        assert_eq!(losses.len(), 1);
        assert_eq!(
            losses[0],
            crate::loss::SldprtLossCode::FeatureScaleNameDuplicate.note(format!(
                "Scale name \"Scale1\" occurs on {count} walked scale objects; factors and center are unread."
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
            scale: scaled([3.0; 3], ScaleCenter::Origin),
        }];
        let mut losses = Vec::new();
        super::store_scales(lane_scales(walked, &lane, 0, &mut losses), &mut histories);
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

const MARKER: &[u8] = &[0xff, 0xff, 0x01, 0x00];

struct Interval {
    payload: Vec<u8>,
    classes: Vec<FeatureInputClass>,
    names: Vec<FeatureInputName>,
}

impl Interval {
    fn new() -> Self {
        Self {
            payload: Vec::new(),
            classes: Vec::new(),
            names: Vec::new(),
        }
    }

    fn class(&mut self, class_name: &str, feature: Option<&str>) {
        let at = self.payload.len();
        self.payload.extend_from_slice(MARKER);
        self.payload
            .extend(u16::try_from(class_name.len()).unwrap().to_le_bytes());
        self.payload.extend_from_slice(class_name.as_bytes());
        self.classes
            .push(class(class_name, u64::try_from(at).unwrap()));
        let Some(feature) = feature else {
            return;
        };
        let marker = self.payload.len();
        self.payload.extend_from_slice(&0x8087u16.to_le_bytes());
        self.payload.extend_from_slice(&[0xff, 0xfe, 0xff]);
        let units = u8::try_from(feature.encode_utf16().count()).unwrap();
        self.payload.push(units);
        for unit in feature.encode_utf16() {
            self.payload.extend_from_slice(&unit.to_le_bytes());
        }
        self.names
            .push(name(feature, u64::try_from(marker).unwrap()));
    }

    fn tail(&mut self, lead: u32, factors: [f64; 3], center: u32, bodies: u16) {
        self.payload.extend_from_slice(&lead.to_le_bytes());
        for factor in factors {
            self.payload.extend_from_slice(&factor.to_le_bytes());
        }
        self.payload.extend_from_slice(&center.to_le_bytes());
        self.payload.extend_from_slice(&0u16.to_le_bytes());
        self.payload.extend_from_slice(&bodies.to_le_bytes());
    }

    fn tokens(&mut self) {
        self.payload.extend_from_slice(&0x8001u16.to_le_bytes());
        self.payload.extend_from_slice(&0x8002u16.to_le_bytes());
    }

    fn lane(self) -> crate::records::FeatureInputLane {
        let mut lane = crate::test_support::hops::EdgeLane::new().lane();
        lane.native_payload = self.payload.into();
        lane.classes = self.classes;
        lane.names = self.names;
        lane
    }
}

fn read_interval(interval: Interval, part_bodies: usize) -> Vec<(String, Scale)> {
    lane_scales(Vec::new(), &interval.lane(), part_bodies, &mut Vec::new())
}

#[test]
fn a_scale_before_the_next_feature_gives_its_factors() {
    let mut interval = Interval::new();
    interval.class("moScale_c", Some("Scale1"));
    interval.payload.extend_from_slice(&[0; 40]);
    interval.tail(1, [2.5; 3], 0, 0);
    interval.class("Fillet_c", Some("Round1"));
    assert_eq!(
        read_interval(interval, 0),
        vec![("Scale1".to_owned(), scaled([2.5; 3], ScaleCenter::Centroid))]
    );
}

#[test]
fn a_child_class_does_not_end_the_scale_interval() {
    let mut interval = Interval::new();
    interval.class("moScale_c", Some("Scale1"));
    interval.class("moPerBodyChooserData_c", None);
    interval.class("moBBoxCenterData_c", None);
    interval.tail(1, [5.0; 3], 1, 0);
    interval.class("Fillet_c", Some("Round1"));
    assert_eq!(
        read_interval(interval, 0),
        vec![("Scale1".to_owned(), scaled([5.0; 3], ScaleCenter::Origin))]
    );
}

#[test]
fn an_in_place_body_class_matches_the_body_count() {
    let mut interval = Interval::new();
    interval.class("moScale_c", Some("Scale1"));
    interval.tail(1, [5.0; 3], 0, 1);
    interval.class("moCompSolidBody_c", None);
    assert_eq!(
        read_interval(interval, 0),
        vec![("Scale1".to_owned(), scaled([5.0; 3], ScaleCenter::Centroid))]
    );
}

#[test]
fn an_unreadable_body_list_is_kept_only_within_the_part_body_count() {
    let build = |bodies: u16| {
        let mut interval = Interval::new();
        interval.class("moScale_c", Some("Scale1"));
        interval.tail(1, [1.0; 3], 0, bodies);
        interval.tokens();
        interval.payload.extend_from_slice(&[0; 16]);
        interval.class("Fillet_c", Some("Round1"));
        interval
    };
    assert_eq!(
        read_interval(build(2), 2),
        vec![("Scale1".to_owned(), scaled([1.0; 3], ScaleCenter::Centroid))]
    );
    assert!(read_interval(build(2), 1).is_empty());
    assert!(read_interval(build(24), 2).is_empty());
    assert_eq!(
        read_interval(build(24), 24),
        vec![("Scale1".to_owned(), scaled([1.0; 3], ScaleCenter::Centroid))]
    );
}

#[test]
fn two_tails_in_one_interval_give_no_factors() {
    let mut interval = Interval::new();
    interval.class("moScale_c", Some("Scale1"));
    interval.tail(1, [16.5; 3], 0, 1);
    interval.tokens();
    interval.payload.extend_from_slice(&[0; 8]);
    interval.tail(1, [0.33; 3], 0, 1);
    interval.tokens();
    interval.payload.extend_from_slice(&[0; 8]);
    assert!(read_interval(interval, 4).is_empty());
}

#[test]
fn a_subnormal_factor_is_not_a_scale_tail() {
    let mut interval = Interval::new();
    interval.class("moScale_c", Some("Scale1"));
    interval.tail(1, [f64::from_bits(1); 3], 0, 0);
    interval.class("Fillet_c", Some("Round1"));
    assert!(read_interval(interval, 1).is_empty());
}

#[test]
fn a_lead_word_of_zero_loses_to_a_lead_word_of_one() {
    let mut interval = Interval::new();
    interval.class("moScale_c", Some("Scale1"));
    interval.tail(0, [3.0; 3], 0, 1);
    interval.tokens();
    interval.payload.extend_from_slice(&[0; 8]);
    interval.tail(1, [4.0; 3], 0, 1);
    interval.tokens();
    interval.payload.extend_from_slice(&[0; 8]);
    interval.class("Fillet_c", Some("Round1"));
    assert_eq!(
        read_interval(interval, 2),
        vec![("Scale1".to_owned(), scaled([4.0; 3], ScaleCenter::Centroid))]
    );
}

#[test]
fn walked_factors_win_over_the_interval() {
    let mut interval = Interval::new();
    interval.class("moScale_c", Some("Scale1"));
    interval.tail(1, [2.5; 3], 0, 0);
    let lane = interval.lane();
    let walked = vec![ScaleTail {
        name: Some("Scale1".into()),
        scale: scaled([3.0; 3], ScaleCenter::Origin),
    }];
    assert_eq!(
        lane_scales(walked, &lane, 1, &mut Vec::new()),
        vec![("Scale1".to_owned(), scaled([3.0; 3], ScaleCenter::Origin))]
    );
}
