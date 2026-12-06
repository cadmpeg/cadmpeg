// SPDX-License-Identifier: Apache-2.0
//! Values of base-body objects read by the archive walk.

use cadmpeg_core::text::NonBlankString;

use crate::carchive::reader::BaseBody;
use crate::records::FeatureHistory;

pub(crate) fn enrich(
    histories: &mut [FeatureHistory],
    bodies: &[BaseBody],
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) {
    let mut counts = std::collections::BTreeMap::new();
    for feature in histories.iter().flat_map(|history| &history.features) {
        *counts.entry(feature.name.clone()).or_insert(0_usize) += 1;
    }
    for feature in histories
        .iter_mut()
        .flat_map(|history| &mut history.features)
    {
        if counts.get(&feature.name) != Some(&1)
            || !(feature.input_class.as_deref() == Some("moBaseBody_c")
                || (feature.input_class.is_none()
                    && feature.kind.trim().eq_ignore_ascii_case("Imported")))
        {
            continue;
        }
        let mut matching = bodies.iter().filter(|body| body.name == feature.name);
        let Some(body) = matching.next() else {
            continue;
        };
        let mut assumed = body.assumed;
        let mut tail_unread = body.tail_unread;
        if matching.any(|other| {
            assumed |= other.assumed;
            tail_unread |= other.tail_unread;
            other.properties != body.properties
        }) || body
            .properties
            .keys()
            .any(|key| feature.properties.contains_key(key.as_str()))
        {
            continue;
        }
        if assumed {
            losses.push(crate::loss::SldprtLossCode::FeatureImportedHeadLayoutAssumed.note(format!(
                "feature {}: imported head fields use expected field classes or a checked short-tail boundary without a reconciled archive header.", feature.id)));
        }
        if tail_unread {
            losses.push(
                crate::loss::SldprtLossCode::FeatureImportedTailUnread.note(format!(
                    "feature {}: fields after its imported head remain in native input bytes.",
                    feature.id
                )),
            );
        }
        for (key, value) in &body.properties {
            if let Some(key) = NonBlankString::new(key.clone()) {
                feature.properties.insert(key, value.clone());
            }
        }
    }
}

pub(crate) fn recover(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    histories: &[FeatureHistory],
    lanes: &[crate::records::FeatureInputLane],
    bodies: &mut Vec<BaseBody>,
    version: Option<u32>,
) -> Result<(), cadmpeg_core::CodecError> {
    use super::scalars::{FeatureObjectNames, FeatureObjectStarts};
    use crate::layout::mfc_new_class_header;
    use cadmpeg_core::decode::u64_from_index;

    let features = histories
        .iter()
        .flat_map(|history| &history.features)
        .collect::<Vec<_>>();
    for feature in &features {
        let base = feature.input_class.as_deref() == Some("moBaseBody_c");
        if !(base
            || (feature.input_class.is_none()
                && feature.kind.trim().eq_ignore_ascii_case("Imported")))
            || features
                .iter()
                .filter(|other| other.name == feature.name)
                .count()
                != 1
            || bodies.iter().any(|body| body.name == feature.name)
        {
            continue;
        }
        for lane in lanes {
            let names = FeatureObjectNames::new(&lane.names);
            let Some(name) = names.of(feature).filter(|name| name.value == feature.name) else {
                continue;
            };
            let direct = lane.classes.iter().any(|class| {
                class.name == "moBaseBody_c"
                    && class
                        .offset
                        .checked_add(u64_from_index(mfc_new_class_header::LEN + class.name.len()))
                        == Some(name.offset)
            });
            let Some(offset) = usize::try_from(name.offset).ok() else {
                continue;
            };
            if !(direct
                || base
                    && super::operations::repeated_class_token(&lane.native_payload, offset)
                        .is_some_and(super::is_class_token))
            {
                continue;
            }
            let end = FeatureObjectStarts::new(histories, &names)
                .end(name.offset, lane.native_payload.len());
            if let Some(body) = crate::carchive::recover_base_body(
                ctx,
                &lane.native_payload[..end],
                offset,
                &feature.name,
                version,
            )? {
                bodies.push(body);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::records::Feature;

    fn history() -> Vec<FeatureHistory> {
        vec![FeatureHistory {
            id: "history".into(),
            part_name: None,
            properties: BTreeMap::new(),
            content: Vec::new(),
            configurations: Vec::new(),
            features: vec![Feature {
                id: "base".into(),
                parent: "history".into(),
                xml_tag: "Feature".into(),
                tree_parent: None,
                source_id: None,
                ordinal: 0,
                name: "Base".into(),
                kind: "Imported".into(),
                input_class: Some("moBaseBody_c".into()),
                suppressed: false,
                parameters: BTreeMap::new(),
                dimension_properties: BTreeMap::new(),
                properties: BTreeMap::new(),
                text: None,
                content: Vec::new(),
            }],
        }]
    }

    fn body(word: &str) -> BaseBody {
        BaseBody {
            name: "Base".into(),
            assumed: false,
            tail_unread: false,
            properties: [("BaseBodyTrailerWord".into(), word.into())].into(),
        }
    }

    #[test]
    fn agreed_values_reach_native_properties() {
        let mut histories = history();
        enrich(&mut histories, &[body("7"), body("7")], &mut Vec::new());
        assert_eq!(
            histories[0].features[0].properties["BaseBodyTrailerWord"],
            "7"
        );
    }

    #[test]
    fn conflicting_configuration_values_remain_in_their_lanes() {
        let mut histories = history();
        enrich(&mut histories, &[body("7"), body("8")], &mut Vec::new());
        assert!(histories[0].features[0].properties.is_empty());
    }

    #[test]
    fn duplicate_names_do_not_select_a_history() {
        let mut histories = history();
        let mut other = histories[0].clone();
        other.id = "other-history".into();
        other.features[0].id = "other-base".into();
        other.features[0].parent = other.id.clone();
        histories.push(other);
        enrich(&mut histories, &[body("7")], &mut Vec::new());
        assert!(histories
            .iter()
            .all(|history| history.features[0].properties.is_empty()));
    }
    #[test]
    fn existing_properties_survive_binding() {
        let mut histories = history();
        histories[0].features[0].properties.insert(
            NonBlankString::new("BaseBodyTrailerWord").unwrap(),
            "9".into(),
        );
        enrich(&mut histories, &[body("7")], &mut Vec::new());
        assert_eq!(
            histories[0].features[0].properties["BaseBodyTrailerWord"],
            "9"
        );
    }
    #[test]
    fn agreeing_fields_keep_all_read_assumptions() {
        let mut histories = history();
        let mut partial = body("7");
        partial.assumed = true;
        partial.tail_unread = true;
        let mut losses = Vec::new();
        enrich(&mut histories, &[body("7"), partial], &mut losses);
        assert_eq!(
            histories[0].features[0].properties["BaseBodyTrailerWord"],
            "7"
        );
        assert_eq!(losses.len(), 2);
        assert!(
            losses
                .iter()
                .any(|loss| loss.code
                    == crate::loss::SldprtLossCode::FeatureImportedTailUnread.kind())
        );
    }

    #[test]
    fn an_unclassified_imported_kind_keeps_an_assumed_named_head() {
        let mut histories = history();
        histories[0].features[0].input_class = None;
        let mut reading = body("7");
        reading.assumed = true;
        let mut losses = Vec::new();
        enrich(&mut histories, &[reading], &mut losses);
        assert_eq!(
            histories[0].features[0].properties["BaseBodyTrailerWord"],
            "7"
        );
        assert_eq!(losses.len(), 1);
        assert_eq!(
            losses[0].code,
            crate::loss::SldprtLossCode::FeatureImportedHeadLayoutAssumed.kind()
        );
    }
}
