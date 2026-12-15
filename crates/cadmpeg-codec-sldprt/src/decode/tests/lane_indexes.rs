//! Lane name and unclassed feature indexes match their scans.

use crate::brep::feature_source::FeatureSourceId;
use crate::records::{Feature, FeatureInputName, FeatureSource, ObjectId};
use std::collections::BTreeMap;

fn feature(ordinal: u32, source: Option<u32>, input_class: Option<String>) -> Feature {
    Feature {
        id: format!("synthetic:feature#{ordinal}"),
        parent: "history".into(),
        xml_tag: "Feature".into(),
        tree_parent: None,
        source_id: source
            .map(|source| FeatureSource::Id(FeatureSourceId::try_from(source).unwrap())),
        ordinal,
        name: format!("Feature{ordinal}"),
        kind: "Extrude".into(),
        input_class,
        suppressed: false,
        parameters: BTreeMap::new(),
        dimension_properties: BTreeMap::new(),
        properties: BTreeMap::new(),
        text: None,
        content: Vec::new(),
    }
}

#[test]
fn lane_indexes_match_the_name_and_feature_scans() {
    let mut state = 0x2545_f491_u64;
    let mut next = |bound: u64| {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        u32::try_from((state >> 33) % bound).unwrap()
    };
    for _ in 0..64 {
        let names = (0..next(40))
            .map(|ordinal| FeatureInputName {
                id: format!("name-{ordinal}"),
                parent: "lane".into(),
                ordinal,
                offset: u64::from(next(30)),
                object_id: ObjectId::from_value(next(5)),
                value: format!("Feature{ordinal}"),
            })
            .collect::<Vec<_>>();
        let by_offset = super::super::names_by_offset(&names);
        for offset in 0..32 {
            let scanned = names.iter().find(|name| name.offset == offset);
            assert_eq!(
                by_offset.get(&offset).map(|name| std::ptr::from_ref(*name)),
                scanned.map(std::ptr::from_ref)
            );
        }

        let features = (0..next(40))
            .map(|ordinal| {
                let source = next(6);
                feature(
                    ordinal,
                    (source > 0).then_some(source),
                    (next(3) == 0).then(|| "class".to_owned()),
                )
            })
            .collect::<Vec<_>>();
        let by_source = super::super::unclassed_features_by_source(&features);
        for source in 0..7 {
            let scanned = features
                .iter()
                .filter(|feature| {
                    feature.source_value() == Some(source) && feature.input_class.is_none()
                })
                .map(std::ptr::from_ref)
                .collect::<Vec<_>>();
            let indexed = by_source
                .get(&source)
                .into_iter()
                .flatten()
                .map(|feature| std::ptr::from_ref(*feature))
                .collect::<Vec<_>>();
            assert_eq!(indexed, scanned);
        }
    }
}

#[test]
fn native_appearance_index_matches_linear_scan() {
    use cadmpeg_ir::annotations::Annotations;
    use cadmpeg_ir::document::CadIr;
    use cadmpeg_ir::topology::Color;
    use cadmpeg_ir::StreamName;

    let mut ir = CadIr::empty();
    let mut annotations = Annotations::default();
    let mut index = super::super::DisplayAppearanceIndex::from_ir(&ir);

    let definitions = [
        crate::appearance::AppearanceDefinition {
            name: "Steel".to_owned(),
            color: Color::from_rgba8(120, 130, 140, 255),
            packed_hex: "78828cff".to_owned(),
            source_name: StreamName::try_from("DisplayLists".to_owned()).unwrap(),
            record_offset: 16,
        },
        crate::appearance::AppearanceDefinition {
            name: "Steel".to_owned(),
            color: Color::from_rgba8(120, 130, 140, 255),
            packed_hex: "78828cff".to_owned(),
            source_name: StreamName::try_from("VisualStates".to_owned()).unwrap(),
            record_offset: 32,
        },
        crate::appearance::AppearanceDefinition {
            name: "Steel".to_owned(),
            color: Color::from_rgba8(200, 10, 10, 255),
            packed_hex: "c80a0aff".to_owned(),
            source_name: StreamName::try_from("VisualStates".to_owned()).unwrap(),
            record_offset: 48,
        },
    ];

    let mut indexed_ids = Vec::new();
    for (ord, def) in definitions.iter().enumerate() {
        let origin = if ord == 0 {
            super::super::ScopedAppearanceOrigin::DisplayList
        } else {
            super::super::ScopedAppearanceOrigin::VisualState
        };
        indexed_ids.push(
            super::super::ensure_display_appearance(
                &mut ir,
                def,
                ord,
                &mut annotations,
                origin,
                &mut index,
            )
            .unwrap(),
        );
    }

    assert_eq!(indexed_ids[0], indexed_ids[1]);
    assert_ne!(indexed_ids[0], indexed_ids[2]);
    assert_eq!(ir.model.appearances.len(), 2);

    for (def, got_id) in definitions.iter().zip(&indexed_ids) {
        let linear = ir
            .model
            .appearances
            .iter()
            .find(|a| {
                a.name.as_deref() == Some(def.name.as_str()) && a.base_color == Some(def.color)
            })
            .unwrap();
        assert_eq!(&linear.id, got_id);
    }
}
