//! Tests for the `scalars` module.

use crate::sole::sole;
use crate::test_support::history::bare_feature;
use crate::test_support::history::history;
use crate::test_support::records::feature_lane;
use crate::test_support::records::input_name;
use cadmpeg_core::mfc_string::MARKER as STRING_MARKER;

#[test]
fn indexed_feature_names_preserve_precedence_and_ambiguity() {
    use super::FeatureObjectNames;
    use crate::records::{FeatureInputName, ObjectId};

    let mut names = (0u32..5)
        .map(|index| FeatureInputName {
            ordinal: index,
            object_id: ObjectId::from_value(index + 1),
            ..input_name(
                &format!("name#{index}"),
                "lane",
                u64::from(index),
                &format!("F{index}"),
            )
        })
        .collect::<Vec<_>>();
    names.push(names[0].clone());
    let indexed = FeatureObjectNames::new(&names);
    assert!(indexed.get(Some(1), "F1").is_none());
    assert!(indexed.get(None, "F0").is_none());
    assert_eq!(indexed.get(Some(1001), "F1").unwrap().id, "name#1");
    // Two objects with one number are told apart by their names.
    let mut shared = names.clone();
    shared[2].object_id = shared[1].object_id;
    let indexed_shared = FeatureObjectNames::new(&shared);
    assert_eq!(indexed_shared.get(Some(2), "F2").unwrap().id, "name#2");
    assert_eq!(indexed_shared.get(Some(2), "F1").unwrap().id, "name#1");
    assert!(indexed_shared.get(Some(2), "F4").is_none());
    for index in 1u32..5 {
        let name = indexed.get(Some(index + 1), "F0").unwrap();
        assert_eq!(name.id, format!("name#{index}"));
    }
}

#[test]
fn indexed_feature_objects_match_the_linear_scans() {
    use super::FeatureObjects;
    use crate::records::{
        Feature, FeatureHistory, FeatureInputLane, FeatureInputName, FeatureSource, ObjectId,
    };
    fn feature_object_name<'a>(
        feature: &Feature,
        lane: &'a FeatureInputLane,
    ) -> Option<&'a FeatureInputName> {
        if let Some(source_id) = feature.source_value() {
            let mut matches = lane
                .names
                .iter()
                .filter(|name| name.object_id.and_then(ObjectId::value) == Some(source_id));
            if let Some(first) = matches.next() {
                let others = matches.collect::<Vec<_>>();
                if others.is_empty() {
                    return Some(first);
                }
                return sole(
                    std::iter::once(first)
                        .chain(others)
                        .filter(|name| name.value == feature.name),
                );
            }
        }
        sole(lane.names.iter().filter(|name| name.value == feature.name))
    }

    const PAYLOAD_LEN: usize = 2_100;
    let mut state = 0x2545_f491_u64;
    let mut next = |bound: u64| {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        u32::try_from((state >> 33) % bound).unwrap()
    };
    let lane = FeatureInputLane {
        names: (0u32..400)
            .map(|index| {
                let offset = u64::from(next(2_000));
                let object_id = if next(4) == 0 {
                    None
                } else {
                    ObjectId::from_value(next(600))
                };
                let value = format!("F{}", next(400));
                FeatureInputName {
                    ordinal: index,
                    object_id,
                    ..input_name(&format!("name#{index}"), "lane", offset, &value)
                }
            })
            .collect(),
        ..feature_lane("lane", vec![0; PAYLOAD_LEN])
    };
    let mut features = (0u32..300)
        .map(|index| Feature {
            source_id: match next(4) {
                0 => None,
                1 => Some(FeatureSource::Reserved),
                _ => FeatureSource::from_value(next(800)),
            },
            ordinal: index,
            name: format!("F{}", next(500)),
            ..bare_feature(&format!("feature#{index}"))
        })
        .collect::<Vec<_>>();
    let history = |id: &str, features| FeatureHistory {
        id: id.into(),
        ..history(features)
    };
    let second = features.split_off(150);
    let histories = [history("first", features), history("second", second)];

    let objects = FeatureObjects::new(&histories, &lane);
    let mut found = 0;
    let mut shared = 0;
    for feature in histories.iter().flat_map(|history| &history.features) {
        let linear = feature_object_name(feature, &lane);
        assert_eq!(objects.names().of(feature), linear);
        let Some(name) = linear else {
            assert_eq!(objects.span(feature), None);
            continue;
        };
        found += 1;
        let starts = histories
            .iter()
            .flat_map(|history| &history.features)
            .filter_map(|feature| feature_object_name(feature, &lane))
            .map(|name| usize::try_from(name.offset).unwrap())
            .collect::<Vec<_>>();
        let start = usize::try_from(name.offset).unwrap();
        shared += usize::from(starts.iter().filter(|other| **other == start).count() > 1);
        let end = starts
            .iter()
            .copied()
            .filter(|other| *other > start)
            .min()
            .unwrap_or(PAYLOAD_LEN);
        assert_eq!(objects.span(feature), Some(start..end));
        assert_eq!(
            objects.before(start).len(),
            starts.iter().filter(|other| **other < start).count()
        );
        assert_eq!(
            objects.after(start).len(),
            starts.iter().filter(|other| **other > start).count()
        );
    }
    assert!(found > 0 && found < 300 && shared > 0);
    let mut owned = histories
        .iter()
        .flat_map(|history| &history.features)
        .filter_map(|feature| Some((objects.interval(feature)?, feature.id.as_str())))
        .filter(|((start, end), _)| *end != Some(*start))
        .collect::<Vec<_>>();
    owned.sort_unstable();
    let intervals = objects
        .intervals()
        .map(|(start, end, feature)| ((start, end), feature.id.as_str()));
    assert!(owned.into_iter().eq(intervals));
}

/// A parameter that stands outside a feature object ends with a zero byte before the next named
/// object.
#[test]
fn a_parameter_without_a_trailer_is_loose() {
    use crate::resolved_features::{NAME_MARKER, SCALAR_HEADER};

    let name = [0x05, 0x80, 0xff, 0xfe, 0xff, 1, b'A', 0];
    let named = |zero: u8, class: &[u8]| [&[zero][..], class, &name].concat();
    let declared = [&[0xff, 0xff, 1, 0, 3, 0][..], b"moA"].concat();
    for (end, expected) in [
        (named(0, &[0x86, 0xe4]), true),
        (named(0, &declared), true),
        (named(1, &[0x86, 0xe4]), false),
        // The trailer of a dimension of a feature, and that of one with a tolerance.
        (vec![0, 0, 0, 0xc3, 0, 0, 0, 0, 0], false),
        (vec![0, 0x86, 0xe4, 1, 0, 0, 0, 0, 0], false),
    ] {
        let mut payload = NAME_MARKER.to_vec();
        payload.push(2);
        payload.extend("D8".encode_utf16().flat_map(u16::to_le_bytes));
        payload.extend(SCALAR_HEADER);
        payload.extend(0.01_f64.to_le_bytes());
        payload.extend(end);
        let name = input_name("name", "lane", 0, "D8");
        assert_eq!(super::is_loose(&payload, &name), expected);
    }
}

/// A dimension sets the bit `10` of the flag byte of its header or leaves it clear. The value
/// stands at the same place. No other bit of that byte is known.
#[test]
fn a_scalar_whose_header_has_the_variant_bit_holds_its_value() {
    use super::named_scalars;

    let read = |flags: u8| {
        let mut payload = crate::resolved_features::NAME_MARKER.to_vec();
        payload.push(10);
        payload.extend("BossHeight".encode_utf16().flat_map(u16::to_le_bytes));
        let mut header = *crate::resolved_features::SCALAR_HEADER;
        header[7] = flags;
        payload.extend_from_slice(&header);
        payload.extend(0.00946_f64.to_le_bytes());
        payload.extend([0; 3]);
        payload.extend(3698_u32.to_le_bytes());
        payload.resize(payload.len() + 40, 0);
        let names = [input_name("name#0", "lane", 0, "BossHeight")];
        let scalars = named_scalars(&payload, "lane", &names).unwrap();
        let values = scalars
            .iter()
            .map(|scalar| (scalar.value, scalar.object_id));
        values
            .map(|(value, object)| (value.map(cadmpeg_ir::scalar::FiniteReal::get), object))
            .collect::<Vec<_>>()
    };
    assert_eq!(read(0x40), [(Some(0.00946), Some(3698))]);
    assert_eq!(read(0x50), [(Some(0.00946), Some(3698))]);
    assert!(read(0x60).is_empty());
}

/// A string parameter holds a counted string where a dimension holds its f64.
#[test]
fn a_string_parameter_is_no_named_scalar() {
    use crate::resolved_features::{NAME_MARKER, SCALAR_HEADER};

    let empty = [&STRING_MARKER[..], &[0, 0x40, 0xea, 0x04, 0x80]].concat();
    for (value, scalars) in [(empty, 0), (0.01_f64.to_le_bytes().to_vec(), 1)] {
        let mut payload = NAME_MARKER.to_vec();
        payload.push(1);
        payload.extend([b'A', 0]);
        payload.extend(SCALAR_HEADER);
        payload.extend(value);
        payload.extend([0; 40]);
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let names = crate::resolved_features::names::object_names(&ctx, &payload, "lane#1");
        let read = super::named_scalars(&payload, "lane#1", &names.unwrap()).unwrap();
        assert_eq!(read.len(), scalars);
    }
}

#[test]
fn a_repeated_sketch_object_is_the_last_of_its_number_and_name() {
    use super::FeatureObjectNames;
    use crate::records::{Feature, FeatureInputName, FeatureSource, ObjectId};

    let name = |offset: u32, id, text: &str| FeatureInputName {
        ordinal: offset,
        object_id: ObjectId::from_value(id),
        ..input_name(&format!("name#{offset}"), "lane", u64::from(offset), text)
    };
    let names = [
        name(10, 7, "Box"),
        name(20, 7, "Fillet"),
        name(30, 7, "Box"),
        name(40, 7, "Fillet"),
        name(50, 8, "Alone"),
    ];
    let indexed = FeatureObjectNames::new(&names);
    let feature = |source: &str, text: &str, class: &str| Feature {
        source_id: FeatureSource::try_from(source).ok(),
        name: text.into(),
        input_class: Some(class.into()),
        ..bare_feature("feature#1")
    };
    let offset = |feature: &Feature| indexed.of_sketch(feature).map(|name| name.offset);
    let profile = "moProfileFeature_c";
    assert_eq!(offset(&feature("7", "Box", profile)), Some(30));
    assert_eq!(offset(&feature("8", "Alone", profile)), Some(50));
    assert_eq!(offset(&feature("7", "Fillet", "Fillet_c")), None);
    assert_eq!(offset(&feature("7", "Other", profile)), None);
}
