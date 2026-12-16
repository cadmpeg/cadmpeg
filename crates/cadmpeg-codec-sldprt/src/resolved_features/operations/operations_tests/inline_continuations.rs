//! Inline extrusion continuation framing.

use super::{feature_inline_operation, feature_inline_operation_fields, trailer_lane};
use cadmpeg_ir::design::options::BooleanOp as Stated;

fn continuation(family: u16, operation: u8) -> Vec<u8> {
    let mut bytes = vec![0; 40];
    bytes[4..6].copy_from_slice(&family.to_le_bytes());
    bytes[6] = operation;
    bytes[7] = 0xc0;
    bytes[8..12].copy_from_slice(&7u32.to_le_bytes());
    bytes[16..18].copy_from_slice(&9u16.to_le_bytes());
    bytes[18..20].copy_from_slice(&1u16.to_le_bytes());
    bytes[20..22].copy_from_slice(&13u16.to_le_bytes());
    bytes[34..36].copy_from_slice(&17u16.to_le_bytes());
    bytes
}

#[test]
fn complete_continuations_preserve_family_scoped_join_and_cut() {
    for (family, operation, expected) in [
        (0x0140, 0, Some(Stated::Join)),
        (0x01ca, 0, Some(Stated::Cut)),
        (0x01ca, 2, Some(Stated::Cut)),
        (0x0140, 2, None),
        (0x0000, 0, None),
    ] {
        let bytes = continuation(family, operation);
        let (lane, name) = trailer_lane(7, &bytes);
        assert_eq!(feature_inline_operation(&lane, &name), expected);
    }
}

#[test]
fn continuation_identity_padding_marker_and_owner_are_required() {
    let bytes = continuation(0x01ca, 0);
    let (lane, name) = trailer_lane(7, &bytes);
    let start = 10;
    for length in 0..bytes.len() {
        let mut short = lane.clone();
        short.native_payload.truncate(start + length);
        assert_eq!(feature_inline_operation_fields(&short, &name), None);
    }
    let marker = 22;
    let final_token = 34;
    for offset in [8, 12, 18, marker, final_token + 2] {
        let mut bad = lane.clone();
        bad.native_payload[start + offset] ^= 2;
        assert_eq!(feature_inline_operation_fields(&bad, &name), None);
    }
    let mut bad = lane.clone();
    bad.native_payload[start + final_token..start + final_token + 2].fill(0);
    assert_eq!(feature_inline_operation_fields(&bad, &name), None);
}

#[test]
fn compact_join_retains_the_cut_thin_class_guard() {
    use crate::resolved_features::scalars::FeatureObjectNames;

    let (lane, _) = trailer_lane(7, &continuation(0x0140, 0));
    let feature = native_feature(Some("moCutThin_c"));
    assert!(super::super::ambiguous_thin_join_operation(
        &feature,
        &[(&lane, FeatureObjectNames::new(&lane.names))]
    ));
}

#[test]
fn compact_continuation_requires_a_short_non_null_reference() {
    for reference in [0u16, 0x7fff, 0xffff] {
        let mut bytes = continuation(0x01ca, 0);
        bytes[20..22].copy_from_slice(&reference.to_le_bytes());
        let (lane, name) = trailer_lane(7, &bytes);
        assert_eq!(feature_inline_operation_fields(&lane, &name), None);
    }
}

fn native_feature(class: Option<&str>) -> crate::records::Feature {
    use crate::records::{Feature, FeatureSource};
    use std::collections::BTreeMap;

    Feature {
        id: "native".into(),
        parent: "history".into(),
        xml_tag: "Feature".into(),
        tree_parent: None,
        source_id: FeatureSource::from_value(7),
        ordinal: 0,
        name: "F".into(),
        kind: "Extrude".into(),
        input_class: class.map(str::to_owned),
        suppressed: false,
        parameters: BTreeMap::new(),
        dimension_properties: BTreeMap::new(),
        properties: BTreeMap::new(),
        text: None,
        content: Vec::new(),
    }
}

#[test]
fn compact_join_requires_a_declared_ordinary_class_for_a_nonzero_continuation() {
    use crate::records::FeatureInputClass;
    use crate::resolved_features::scalars::FeatureObjectNames;

    let project = |class: Option<&str>, bytes: &[u8], declared, default_join| {
        let (mut lane, _) = trailer_lane(7, bytes);
        if let Some(class) = class.filter(|_| declared) {
            let mut declaration = vec![0xff, 0xff, 1, 0];
            declaration.extend(
                u16::try_from(class.len())
                    .expect("short synthetic class")
                    .to_le_bytes(),
            );
            declaration.extend(class.as_bytes());
            let name_offset = 2 + u64::try_from(declaration.len()).expect("short declaration");
            let mut payload = vec![0; 2];
            payload.extend(declaration);
            payload.extend(&lane.native_payload[2..]);
            lane.native_payload = payload.into();
            lane.names[0].offset = name_offset;
            lane.classes.push(FeatureInputClass {
                id: "class".into(),
                parent: "lane".into(),
                ordinal: 0,
                offset: 2,
                name: class.into(),
            });
        }
        let mut native = native_feature(class);
        native.xml_tag = "Extrusion".into();
        native.kind = "Extrusion".into();
        if default_join {
            native
                .parameters
                .insert(cadmpeg_core::nonblank_literal!("D1"), "2".into());
            native
                .content
                .push(crate::records::FeatureContent::Dimension("D1".into()));
        }
        let names = FeatureObjectNames::new(&lane.names);
        super::super::lane_operation(&native, &[(&lane, names)], None, default_join)
            .map(|(operation, _)| operation)
            .or(default_join.then_some(Stated::Join))
    };
    let mut bytes = continuation(0x0140, 0);
    for class in ["moExtrusion_c", "moICE_c", "moBossThin_c"] {
        assert_eq!(
            project(Some(class), &bytes, true, false),
            Some(Stated::Join)
        );
    }
    for class in [None, Some("moCutThin_c"), Some("moExtruRefSurface_c")] {
        assert_eq!(project(class, &bytes, true, false), None);
    }
    assert_eq!(project(Some("moICE_c"), &bytes, false, false), None);
    for operation in [0, 2] {
        let mut cut = continuation(0x01ca, operation);
        assert_eq!(project(None, &cut, false, true), Some(Stated::Join));
        cut[16..18].fill(0);
        assert_eq!(project(None, &cut, false, true), Some(Stated::Cut));
    }
    bytes[16..18].fill(0);
    assert_eq!(project(None, &bytes, false, false), Some(Stated::Join));
}

#[test]
fn a_lane_that_states_the_operation_keeps_it_stated_beside_a_form_code_one_lane() {
    use crate::resolved_features::scalars::FeatureObjectNames;

    let coded_lane = |code: u32| {
        let (mut lane, _) = trailer_lane(7, &[0; 40]);
        let mut payload = vec![0; 4];
        payload.extend(code.to_le_bytes());
        payload.extend(0x8d9a_u16.to_le_bytes());
        payload.extend(&lane.native_payload[2..]);
        lane.native_payload = payload.into();
        lane.names[0].offset = 10;
        lane
    };
    let native = native_feature(Some("moICE_c"));
    for (codes, expected) in [
        ([1, 10], Some((Stated::Cut, false))),
        ([1, 1], Some((Stated::Cut, true))),
    ] {
        let lanes = codes.map(coded_lane);
        let named = lanes
            .iter()
            .map(|lane| (lane, FeatureObjectNames::new(&lane.names)))
            .collect::<Vec<_>>();
        assert_eq!(
            super::super::lane_operation(&native, &named, None, false),
            expected,
            "{codes:?}"
        );
    }
}
