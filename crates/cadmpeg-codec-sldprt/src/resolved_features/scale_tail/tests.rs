use super::{final_scale, lane_scales};
use crate::carchive::reader::{Scale, ScaleCenter, ScaleTail};
use crate::loss::SldprtLossCode;
use crate::records::{FeatureInputClass, FeatureInputName};
use cadmpeg_ir::report::loss::LossNote;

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
    Scale {
        factors,
        center,
        bodies: None,
    }
}

/// A scale whose body list is read from references that repeat one tag pair.
fn scaled_bodies(factors: [f64; 3], center: ScaleCenter, bodies: &[u32]) -> Scale {
    Scale {
        factors,
        center,
        bodies: Some(bodies.to_vec()),
    }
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
        lane_scales(Vec::new(), &lane, &mut Vec::new()),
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
        lane_scales(vec![walked], &lane, &mut Vec::new()),
        vec![("Scale1".to_owned(), scaled([3.0; 3], ScaleCenter::Origin))]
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

const MARKER: &[u8] = &[0xff, 0xff, 0x01, 0x00];
const NAME_TOKEN: u16 = 0x8087;
const SCALE_TAG: u16 = 0x8011;
const MARK_TAG: u16 = 0x8022;
const FILLET_TAG: u16 = 0x8044;
const BODY_TAG: u16 = 0x8033;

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

    /// One class declaration. A configuration declares each class once.
    fn declare(&mut self, class_name: &str) {
        self.class(class_name, None);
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
        self.named(feature);
    }

    fn tag(&mut self, token: u16) {
        self.payload.extend_from_slice(&token.to_le_bytes());
    }

    fn named(&mut self, feature: &str) {
        let marker = self.payload.len();
        self.payload.extend_from_slice(&NAME_TOKEN.to_le_bytes());
        self.payload.extend_from_slice(&[0xff, 0xfe, 0xff]);
        let units = u8::try_from(feature.encode_utf16().count()).unwrap();
        self.payload.push(units);
        for unit in feature.encode_utf16() {
            self.payload.extend_from_slice(&unit.to_le_bytes());
        }
        self.names
            .push(name(feature, u64::try_from(marker).unwrap()));
    }

    fn scale_decl(&mut self, feature: &str) {
        self.declare("moScale_c");
        self.named(feature);
    }

    fn scale_tag(&mut self, feature: &str) {
        self.tag(SCALE_TAG);
        self.named(feature);
    }

    fn mark(&mut self) {
        self.tag(MARK_TAG);
    }

    fn fillet(&mut self, feature: &str) {
        self.tag(FILLET_TAG);
        self.named(feature);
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

    fn identifier_list(&mut self, identifiers: &[u32], gap: usize) {
        self.payload
            .extend_from_slice(&u32::try_from(identifiers.len()).unwrap().to_le_bytes());
        for identifier in identifiers {
            self.payload.extend_from_slice(&identifier.to_le_bytes());
        }
        self.payload.extend_from_slice(&u32::MAX.to_le_bytes());
        self.payload.extend(vec![0u8; gap]);
    }

    fn tagged_body(&mut self, identifiers: &[u32], gap: usize) {
        self.tag(BODY_TAG);
        self.identifier_list(identifiers, gap);
    }

    fn tokens(&mut self) {
        self.payload.extend_from_slice(&0x8001u16.to_le_bytes());
        self.payload.extend_from_slice(&0x8002u16.to_le_bytes());
    }

    /// Nineteen-byte identity head. The class tags need not be the scale record's tags.
    fn identity_head(&mut self, body_tag: u16, child_tag: u16, id: u32) {
        self.tag(body_tag);
        self.tag(child_tag);
        self.payload.extend_from_slice(&2u32.to_le_bytes());
        self.payload.extend_from_slice(&[0, 0, 0]);
        self.payload.extend_from_slice(&id.to_le_bytes());
        self.payload.extend_from_slice(&id.to_le_bytes());
    }

    /// One scale-body reference: the head, 28 zero bytes, and sixteen `ff` bytes.
    fn body_reference(&mut self, body_tag: u16, child_tag: u16, id: u32) {
        self.identity_head(body_tag, child_tag, id);
        self.payload.extend(vec![0u8; 28]);
        self.payload.extend(vec![0xffu8; 16]);
    }

    fn lane(self) -> crate::records::FeatureInputLane {
        let mut lane = crate::test_support::hops::EdgeLane::new().lane();
        lane.native_payload = self.payload.into();
        lane.classes = self.classes;
        lane.names = self.names;
        lane
    }
}

/// The classes a configuration declares once, before any scale object.
fn laid_out() -> Interval {
    let mut interval = Interval::new();
    interval.declare("moNodeName_c");
    interval.declare("moPMarkRecord_c");
    interval.declare("Fillet_c");
    interval.declare("moCompSolidBody_c");
    interval
}

fn read_interval(interval: Interval) -> Vec<(String, Scale)> {
    let (scales, losses) = read_losses(interval);
    assert!(losses.is_empty(), "{losses:?}");
    scales
}

fn read_losses(interval: Interval) -> (Vec<(String, Scale)>, Vec<LossNote>) {
    let mut losses = Vec::new();
    let scales = lane_scales(Vec::new(), &interval.lane(), &mut losses);
    (scales, losses)
}

/// Assert that `losses` is the one note of `code` that names each of `facts`.
fn assert_note(losses: &[LossNote], code: SldprtLossCode, facts: &[&str]) {
    let [note] = losses else {
        panic!("{code:?}: {losses:?}");
    };
    assert_eq!(note.code, code.kind(), "{note:?}");
    for fact in facts {
        assert!(note.message.contains(fact), "{note:?} names no {fact}");
    }
}

#[test]
fn a_zero_body_identifier_list_before_the_next_object_gives_its_factors() {
    let mut interval = laid_out();
    interval.scale_decl("Scale1");
    interval.mark();
    interval.tail(1, [2.5; 3], 0, 0);
    interval.identifier_list(&[100_001, 100_002], 8);
    interval.fillet("Round1");
    assert_eq!(
        read_interval(interval),
        vec![("Scale1".to_owned(), scaled([2.5; 3], ScaleCenter::Centroid))]
    );
}

#[test]
fn a_scale_that_ends_at_its_body_count_gives_its_factors() {
    let mut interval = laid_out();
    interval.scale_decl("Scale1");
    interval.mark();
    interval.tail(1, [2.5; 3], 0, 0);
    assert_eq!(
        read_interval(interval),
        vec![("Scale1".to_owned(), scaled([2.5; 3], ScaleCenter::Centroid))]
    );
}

#[test]
fn an_empty_identifier_list_at_the_stream_end_gives_its_factors() {
    let mut interval = laid_out();
    interval.scale_decl("Scale1");
    interval.mark();
    interval.tail(1, [0.5; 3], 0, 0);
    interval.payload.extend_from_slice(&0u32.to_le_bytes());
    assert_eq!(
        read_interval(interval),
        vec![("Scale1".to_owned(), scaled([0.5; 3], ScaleCenter::Centroid))]
    );
}

#[test]
fn a_class_tag_without_a_scale_declaration_is_not_a_scale() {
    let mut interval = Interval::new();
    interval.declare("moNodeName_c");
    interval.declare("Fillet_c");
    interval.tag(SCALE_TAG);
    interval.named("Round1");
    interval.mark();
    interval.tail(1, [2.5; 3], 0, 0);
    assert!(read_interval(interval).is_empty());
}

#[test]
fn an_unequal_factor_tag_is_not_a_second_scale() {
    let mut interval = laid_out();
    interval.scale_decl("Scale1");
    interval.mark();
    interval.tail(1, [2.5; 3], 0, 0);
    interval.scale_tag("Scale2");
    interval.mark();
    interval.tail(1, [2.0, 3.0, 4.0], 0, 0);
    assert_eq!(
        read_interval(interval),
        vec![("Scale1".to_owned(), scaled([2.5; 3], ScaleCenter::Centroid))]
    );
}

#[test]
fn a_tiny_uniform_tag_is_not_a_second_scale() {
    let mut interval = laid_out();
    interval.scale_decl("Scale1");
    interval.mark();
    interval.tail(1, [2.5; 3], 0, 0);
    interval.scale_tag("Scale2");
    interval.mark();
    interval.tail(1, [1e-8; 3], 0, 0);
    assert_eq!(
        read_interval(interval),
        vec![("Scale1".to_owned(), scaled([2.5; 3], ScaleCenter::Centroid))]
    );
}

#[test]
fn a_second_scale_is_a_class_tag() {
    let mut interval = laid_out();
    interval.scale_decl("Scale1");
    interval.mark();
    interval.tail(1, [2.5; 3], 0, 0);
    interval.identifier_list(&[100_001], 8);
    interval.scale_tag("Scale2");
    interval.mark();
    interval.tail(1, [4.0; 3], 1, 0);
    interval.identifier_list(&[7], 12);
    let (scales, losses) = read_losses(interval);
    assert_eq!(
        scales,
        vec![
            ("Scale1".to_owned(), scaled([2.5; 3], ScaleCenter::Centroid)),
            ("Scale2".to_owned(), scaled([4.0; 3], ScaleCenter::Origin)),
        ]
    );
    assert_note(&losses, SldprtLossCode::FeatureScaleTagAssumed, &["Scale2"]);
}

#[test]
fn tagged_bodies_give_the_scale_factors() {
    let mut interval = laid_out();
    interval.scale_decl("Scale1");
    interval.mark();
    interval.tail(1, [5.0; 3], 0, 2);
    interval.tagged_body(&[11], 8);
    interval.tagged_body(&[22, 33], 8);
    interval.fillet("Round1");
    assert_eq!(
        read_interval(interval),
        vec![("Scale1".to_owned(), scaled([5.0; 3], ScaleCenter::Centroid))]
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
        read_interval(interval),
        vec![("Scale1".to_owned(), scaled([5.0; 3], ScaleCenter::Origin))]
    );
}

#[test]
fn an_in_place_body_class_matches_the_body_count() {
    let mut interval = laid_out();
    interval.scale_decl("Scale1");
    interval.mark();
    interval.tail(1, [5.0; 3], 0, 1);
    interval.declare("moCompSurfaceBody_c");
    interval.fillet("Round1");
    assert_eq!(
        read_interval(interval),
        vec![("Scale1".to_owned(), scaled([5.0; 3], ScaleCenter::Centroid))]
    );
}

#[test]
fn an_unreadable_body_list_charges_a_loss_and_stores_nothing() {
    let mut interval = laid_out();
    interval.scale_decl("Scale1");
    interval.mark();
    interval.tail(1, [1.0; 3], 0, 2);
    interval.tokens();
    interval.payload.extend_from_slice(&[0; 16]);
    interval.fillet("Round1");
    let (scales, losses) = read_losses(interval);
    assert!(scales.is_empty());
    assert_note(
        &losses,
        SldprtLossCode::FeatureScaleBodiesUnread,
        &["Scale1"],
    );
}

#[test]
fn a_short_gap_after_a_zero_body_count_charges_a_loss() {
    let mut interval = laid_out();
    interval.scale_decl("Scale1");
    interval.mark();
    interval.tail(1, [1.0; 3], 0, 0);
    interval.payload.extend_from_slice(&[1, 0, 0, 0]);
    interval.fillet("Round1");
    let (scales, losses) = read_losses(interval);
    assert!(scales.is_empty());
    assert_note(
        &losses,
        SldprtLossCode::FeatureScaleBodiesUnread,
        &["Scale1"],
    );
}

#[test]
fn two_accepted_tails_in_one_interval_charge_an_ambiguous_interval() {
    let mut interval = laid_out();
    interval.scale_decl("Scale1");
    interval.mark();
    interval.tail(1, [16.5; 3], 0, 2);
    interval.declare("moCompSurfaceBody_c");
    interval.tail(1, [0.33; 3], 0, 1);
    interval.declare("moCompAtomBody_c");
    interval.fillet("Round1");
    let (scales, losses) = read_losses(interval);
    assert!(scales.is_empty());
    assert_note(
        &losses,
        SldprtLossCode::FeatureScaleIntervalAmbiguous,
        &["\"Scale1\"", "holds 2 accepted tails", "states no factors"],
    );
}

#[test]
fn an_interval_of_several_tails_still_gives_the_factors_at_the_stream_end() {
    let mut interval = laid_out();
    interval.identity_head(0x802d, 0x802b, 103);
    interval.identity_head(0x8045, 0x802c, 104);
    interval.scale_decl("Scale1");
    interval.mark();
    interval.tail(1, [2.0; 3], 0, 1);
    interval.body_reference(0x8272, 0x802b, 103);
    interval.tail(1, [3.0; 3], 0, 1);
    interval.body_reference(0x8273, 0x802c, 104);
    interval.tail(1, [7.0; 3], 0, 0);
    interval.payload.extend_from_slice(&1u32.to_le_bytes());
    interval.payload.extend_from_slice(&9u32.to_le_bytes());
    let (scales, losses) = read_losses(interval);
    assert_eq!(
        scales,
        vec![("Scale1".to_owned(), scaled([7.0; 3], ScaleCenter::Centroid))]
    );
    assert_note(
        &losses,
        SldprtLossCode::FeatureScaleIntervalAmbiguous,
        &["\"Scale1\"", "holds 3 accepted tails", "states no factors"],
    );
}

#[test]
fn an_in_place_body_class_list_counts_in_offset_order() {
    let mut interval = laid_out();
    interval.scale_decl("Scale1");
    interval.mark();
    interval.tail(1, [5.0; 3], 0, 2);
    interval.declare("moCompSurfaceBody_c");
    interval.declare("moCompAtomBody_c");
    interval.fillet("Round1");
    let mut lane = interval.lane();
    let expected = vec![("Scale1".to_owned(), scaled([5.0; 3], ScaleCenter::Centroid))];
    let mut losses = Vec::new();
    assert_eq!(lane_scales(Vec::new(), &lane, &mut losses), expected);
    assert!(losses.is_empty(), "{losses:?}");
    lane.classes.reverse();
    assert_eq!(lane_scales(Vec::new(), &lane, &mut Vec::new()), expected);
}

#[test]
fn a_subnormal_factor_is_not_a_scale_tail() {
    let mut interval = laid_out();
    interval.scale_decl("Scale1");
    interval.mark();
    interval.tail(1, [f64::from_bits(1); 3], 0, 0);
    interval.fillet("Round1");
    assert!(read_interval(interval).is_empty());
}

#[test]
fn a_lead_word_of_zero_loses_to_a_lead_word_of_one() {
    let mut interval = laid_out();
    interval.scale_decl("Scale1");
    interval.mark();
    interval.tail(0, [3.0; 3], 0, 1);
    interval.declare("moCompSurfaceBody_c");
    interval.declare("moExtrusion_c");
    interval.tail(1, [4.0; 3], 0, 1);
    interval.declare("moCompAtomBody_c");
    assert_eq!(
        read_interval(interval),
        vec![("Scale1".to_owned(), scaled([4.0; 3], ScaleCenter::Centroid))]
    );
}

#[test]
fn a_lead_word_of_one_with_an_unread_list_does_not_keep_a_lead_word_of_zero() {
    let mut interval = laid_out();
    interval.scale_decl("Scale1");
    interval.mark();
    interval.tail(0, [3.0; 3], 0, 1);
    interval.declare("moCompSurfaceBody_c");
    interval.tail(1, [4.0; 3], 0, 1);
    interval.tokens();
    interval.payload.extend_from_slice(&[0; 8]);
    let (scales, losses) = read_losses(interval);
    assert!(scales.is_empty());
    assert_note(
        &losses,
        SldprtLossCode::FeatureScaleBodiesUnread,
        &["Scale1"],
    );
}

#[test]
fn an_unread_body_list_blocks_the_factors_at_the_stream_end() {
    let mut interval = laid_out();
    interval.scale_decl("Scale1");
    interval.mark();
    interval.tail(1, [9.0; 3], 0, 1);
    interval.tokens();
    for factor in [2.0f64; 3] {
        interval.payload.extend_from_slice(&factor.to_le_bytes());
    }
    interval.payload.extend_from_slice(&0u32.to_le_bytes());
    interval.payload.extend_from_slice(&0u16.to_le_bytes());
    interval.payload.extend_from_slice(&0u16.to_le_bytes());
    interval.payload.extend_from_slice(&0u32.to_le_bytes());
    let (scales, losses) = read_losses(interval);
    assert!(scales.is_empty());
    assert_note(
        &losses,
        SldprtLossCode::FeatureScaleBodiesUnread,
        &["Scale1"],
    );
}

#[test]
fn walked_factors_win_over_an_unread_body_list() {
    let mut interval = laid_out();
    interval.scale_decl("Scale1");
    interval.mark();
    interval.tail(1, [2.5; 3], 0, 1);
    interval.tokens();
    interval.payload.extend_from_slice(&[0; 8]);
    let lane = interval.lane();
    let walked = vec![ScaleTail {
        name: Some("Scale1".into()),
        scale: scaled([3.0; 3], ScaleCenter::Origin),
    }];
    let mut losses = Vec::new();
    assert_eq!(
        lane_scales(walked, &lane, &mut losses),
        vec![("Scale1".to_owned(), scaled([3.0; 3], ScaleCenter::Origin))]
    );
    assert!(losses.is_empty(), "{losses:?}");
}

#[test]
fn a_tagged_reference_whose_identity_occurs_earlier_gives_the_factors() {
    let mut interval = laid_out();
    interval.identity_head(0x802d, 0x802b, 103);
    interval.scale_decl("Scale1");
    interval.mark();
    interval.tail(1, [2.0; 3], 0, 1);
    interval.body_reference(0x8272, 0x802b, 103);
    interval.fillet("Round1");
    let (scales, losses) = read_losses(interval);
    assert_eq!(
        scales,
        vec![(
            "Scale1".to_owned(),
            scaled_bodies([2.0; 3], ScaleCenter::Centroid, &[103])
        )]
    );
    assert_note(
        &losses,
        SldprtLossCode::FeatureScaleBodiesAssumed,
        &["Scale1"],
    );
}

#[test]
fn a_tagged_reference_without_an_earlier_identity_charges_a_loss() {
    let mut interval = laid_out();
    interval.scale_decl("Scale1");
    interval.mark();
    interval.tail(1, [2.0; 3], 0, 1);
    interval.body_reference(0x8272, 0x802b, 103);
    interval.fillet("Round1");
    let (scales, losses) = read_losses(interval);
    assert!(scales.is_empty());
    assert_note(
        &losses,
        SldprtLossCode::FeatureScaleBodiesUnread,
        &["Scale1"],
    );
}

#[test]
fn two_tagged_references_match_a_body_count_of_two() {
    let mut interval = laid_out();
    interval.identity_head(0x802d, 0x802b, 101);
    interval.identity_head(0x8045, 0x802b, 102);
    interval.scale_decl("Scale1");
    interval.mark();
    interval.tail(1, [3.0; 3], 0, 2);
    interval.body_reference(0x830e, 0x8083, 101);
    interval
        .payload
        .extend_from_slice(&[0x11, 0x22, 0x33, 0x44]);
    interval.body_reference(0x830e, 0x8083, 102);
    interval.fillet("Round1");
    let (scales, losses) = read_losses(interval);
    assert_eq!(
        scales,
        vec![(
            "Scale1".to_owned(),
            scaled_bodies([3.0; 3], ScaleCenter::Centroid, &[101, 102])
        )]
    );
    assert_note(
        &losses,
        SldprtLossCode::FeatureScaleBodiesAssumed,
        &["Scale1"],
    );
}

#[test]
fn an_extra_tagged_reference_charges_a_loss() {
    let mut interval = laid_out();
    interval.identity_head(0x802d, 0x802b, 101);
    interval.identity_head(0x802d, 0x802b, 102);
    interval.scale_decl("Scale1");
    interval.mark();
    interval.tail(1, [3.0; 3], 0, 1);
    interval.body_reference(0x830e, 0x8083, 101);
    interval.body_reference(0x830e, 0x8083, 102);
    interval.fillet("Round1");
    let (scales, losses) = read_losses(interval);
    assert!(scales.is_empty());
    assert_note(
        &losses,
        SldprtLossCode::FeatureScaleBodiesUnread,
        &["Scale1"],
    );
}

#[test]
fn a_body_count_of_two_with_one_earlier_identity_charges_a_loss() {
    let mut interval = laid_out();
    interval.identity_head(0x802d, 0x802b, 101);
    interval.scale_decl("Scale1");
    interval.mark();
    interval.tail(1, [3.0; 3], 0, 2);
    interval.body_reference(0x830e, 0x8083, 101);
    interval.body_reference(0x830e, 0x8083, 102);
    interval.fillet("Round1");
    let (scales, losses) = read_losses(interval);
    assert!(scales.is_empty());
    assert_note(
        &losses,
        SldprtLossCode::FeatureScaleBodiesUnread,
        &["Scale1"],
    );
}

#[test]
fn two_tagged_references_with_one_identity_charge_a_loss() {
    let mut interval = laid_out();
    interval.identity_head(0x802d, 0x802b, 103);
    interval.scale_decl("Scale1");
    interval.mark();
    interval.tail(1, [3.0; 3], 0, 2);
    interval.body_reference(0x830e, 0x8083, 103);
    interval
        .payload
        .extend_from_slice(&[0x11, 0x22, 0x33, 0x44]);
    interval.body_reference(0x830e, 0x8083, 103);
    interval.fillet("Round1");
    let (scales, losses) = read_losses(interval);
    assert!(scales.is_empty());
    assert_note(
        &losses,
        SldprtLossCode::FeatureScaleBodiesUnread,
        &["Scale1"],
    );
}

#[test]
fn an_identity_head_after_the_tail_charges_a_loss() {
    let mut interval = laid_out();
    interval.scale_decl("Scale1");
    interval.mark();
    interval.tail(1, [2.0; 3], 0, 1);
    interval.body_reference(0x8272, 0x802b, 103);
    interval.identity_head(0x802d, 0x802b, 103);
    interval.fillet("Round1");
    let (scales, losses) = read_losses(interval);
    assert!(scales.is_empty());
    assert_note(
        &losses,
        SldprtLossCode::FeatureScaleBodiesUnread,
        &["Scale1"],
    );
}

#[test]
fn an_identity_of_all_ones_charges_a_loss() {
    let mut interval = laid_out();
    interval.identity_head(0x802d, 0x802b, u32::MAX);
    interval.scale_decl("Scale1");
    interval.mark();
    interval.tail(1, [2.0; 3], 0, 1);
    interval.body_reference(0x8272, 0x802b, u32::MAX);
    interval.fillet("Round1");
    let (scales, losses) = read_losses(interval);
    assert!(scales.is_empty());
    assert_note(
        &losses,
        SldprtLossCode::FeatureScaleBodiesUnread,
        &["Scale1"],
    );
}

#[test]
fn stored_body_identities_are_written_to_the_history_feature() {
    use crate::test_support::datums::{history, plane_record};
    let mut interval = laid_out();
    interval.identity_head(0x802d, 0x802b, 101);
    interval.identity_head(0x8045, 0x802b, 102);
    interval.scale_decl("Scale1");
    interval.mark();
    interval.tail(1, [3.0; 3], 0, 2);
    interval.body_reference(0x830e, 0x8083, 101);
    interval
        .payload
        .extend_from_slice(&[0x11, 0x22, 0x33, 0x44]);
    interval.body_reference(0x830e, 0x8083, 102);
    interval.fillet("Round1");
    let mut scale = plane_record("Scale1", 1, 0, None);
    scale.input_class = Some("moScale_c".into());
    let mut histories = vec![history(vec![scale])];
    let mut losses = Vec::new();
    super::store_scales(
        lane_scales(Vec::new(), &interval.lane(), &mut losses),
        &mut histories,
    );
    assert_note(
        &losses,
        SldprtLossCode::FeatureScaleBodiesAssumed,
        &["Scale1"],
    );
    assert_eq!(
        histories[0].features[0]
            .properties
            .get("ScaleBodyIds")
            .map(String::as_str),
        Some("101,102")
    );
}
