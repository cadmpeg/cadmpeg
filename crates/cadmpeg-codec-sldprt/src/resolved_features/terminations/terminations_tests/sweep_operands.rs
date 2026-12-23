//! Owned sweep operand roles.

use super::super::{
    enrich_history_sweep_profiles, sweep_reference_paths, SweepReferencePath,
    COMPACT_EDGE_VECTOR_MARKER,
};
use super::{Feature, FeatureHistory, FeatureInputLane, FeatureInputName, FeatureSource, ObjectId};
use std::collections::BTreeMap;

fn native(id: &str, source: u32, class: Option<&str>) -> Feature {
    Feature {
        id: id.into(),
        parent: "history".into(),
        xml_tag: "Feature".into(),
        tree_parent: None,
        source_id: FeatureSource::from_value(source),
        ordinal: source,
        name: id.into(),
        kind: "Feature".into(),
        input_class: class.map(Into::into),
        suppressed: false,
        parameters: BTreeMap::new(),
        dimension_properties: BTreeMap::new(),
        properties: BTreeMap::new(),
        text: None,
        content: Vec::new(),
    }
}

fn class(payload: &mut [u8], offset: usize, name: &str) -> usize {
    payload[offset..offset + 4].copy_from_slice(&[0xff, 0xff, 1, 0]);
    payload[offset + 4..offset + 6]
        .copy_from_slice(&u16::try_from(name.len()).unwrap().to_le_bytes());
    payload[offset + 6..offset + 6 + name.len()].copy_from_slice(name.as_bytes());
    offset + 6 + name.len()
}

fn reference(payload: &mut [u8], prefix: usize, source: u32) {
    payload[prefix..prefix + 10].copy_from_slice(&[0x2b, 0x80, 2, 0, 0, 0, 0, 0, 0, 0]);
    payload[prefix + 45..prefix + 61].fill(0xff);
    let at = prefix + 81;
    payload[at..at + 4].copy_from_slice(&source.to_le_bytes());
    payload[at + 4..at + 8].copy_from_slice(&0x1234_5678u32.to_le_bytes());
    payload[at + 16..at + 20].copy_from_slice(&0x65u32.to_le_bytes());
    payload[at + 24..at + 28].fill(0xff);
    for offset in [32, 36, 40] {
        payload[at + offset..at + offset + 4].copy_from_slice(&[0xc7, 0xcf, 0xff, 0xff]);
    }
    payload[at + 48..at + 52].copy_from_slice(&[0xf8, 0x2a, 0, 0]);
}

/// A sweep cross-section child prefix of the feature-identifier form: seven
/// zero bytes at prefix +10, a schema word at prefix +17, zero bytes at
/// prefix +21 through prefix +44, and a source record at prefix +45 whose
/// reference word holds `identifier`.
fn identified_reference(payload: &mut [u8], prefix: usize, source: u32, identifier: u32) {
    payload[prefix..prefix + 10].copy_from_slice(&[0x2b, 0x80, 2, 0, 0, 0, 0, 0, 0, 0]);
    payload[prefix + 10..prefix + 45].fill(0);
    payload[prefix + 17..prefix + 21].copy_from_slice(&10018u32.to_le_bytes());
    let at = prefix + 45;
    payload[at..at + 52].fill(0);
    payload[at..at + 4].copy_from_slice(&source.to_le_bytes());
    payload[at + 4..at + 8].copy_from_slice(&0x1234_5678u32.to_le_bytes());
    payload[at + 16..at + 20].copy_from_slice(&0x65u32.to_le_bytes());
    payload[at + 24..at + 28].copy_from_slice(&identifier.to_le_bytes());
    for offset in [32, 36] {
        payload[at + offset..at + offset + 4].copy_from_slice(&[0xc7, 0xcf, 0xff, 0xff]);
    }
    payload[at + 44..at + 48].copy_from_slice(&[0xf8, 0x2a, 0, 0]);
}

struct Input {
    history: FeatureHistory,
    lane: FeatureInputLane,
    direct_prefix: usize,
    section_prefix: usize,
}

fn input(solid: bool, direct: bool, generated: bool) -> Input {
    let mut payload = vec![0; 1600];
    let general = class(&mut payload, 100, "moGeneralCurveRef_w");
    let section = class(&mut payload, general, "moCompProfile_c");
    reference(&mut payload, section, 19);
    let declaration = if direct { 600 } else { 16 };
    payload[declaration - 2..declaration].copy_from_slice(&0x8a9bu16.to_le_bytes());
    let direct_prefix = class(&mut payload, declaration, "moCompReferenceCurve_c");
    if direct {
        reference(&mut payload, direct_prefix, 11);
    }
    if generated {
        let wrapper = 1000;
        payload[wrapper..wrapper + 2].copy_from_slice(&0x8a9bu16.to_le_bytes());
        payload[wrapper + 4..wrapper + 9].copy_from_slice(&[0x2b, 0x80, 2, 0, 0]);
        let marker = wrapper + 48;
        payload[marker - 12..marker - 8].copy_from_slice(&5u32.to_le_bytes());
        payload[marker - 8..marker - 4].copy_from_slice(&[4, 2, 0, 0]);
        payload[marker..marker + 16].copy_from_slice(&COMPACT_EDGE_VECTOR_MARKER);
        for index in 0..4 {
            let at = marker + 18 + index * 20;
            payload[at..at + 2]
                .copy_from_slice(&(0x100 + u16::try_from(index).unwrap()).to_le_bytes());
            payload[at + 4..at + 8].copy_from_slice(&0x4050_6070u32.to_le_bytes());
            payload[at + 8..at + 12].copy_from_slice(&11u32.to_le_bytes());
            payload[at + 12..at + 16].copy_from_slice(&0x1122_3344u32.to_le_bytes());
            payload[at + 16..at + 20].copy_from_slice(&7u32.to_le_bytes());
        }
        let end = marker + 18 + 80;
        payload[end + 8..end + 12].copy_from_slice(&[0xf8, 0x2a, 0, 0]);
    }
    let class_record = |id: &str, offset, name: &str| crate::records::FeatureInputClass {
        id: id.into(),
        parent: "lane#7".into(),
        ordinal: 0,
        offset,
        name: name.into(),
    };
    let name = |id: &str, source, offset| FeatureInputName {
        id: id.into(),
        parent: "lane#7".into(),
        ordinal: 0,
        offset,
        object_id: ObjectId::from_value(source),
        value: id.into(),
    };
    let lane = FeatureInputLane {
        id: "lane#7".into(),
        configuration: None,
        native_payload: payload.into(),
        classes: vec![
            class_record("general", 100, "moGeneralCurveRef_w"),
            class_record(
                "component",
                u64::try_from(declaration).unwrap(),
                "moCompReferenceCurve_c",
            ),
        ],
        names: vec![
            name("prior", 11, 0),
            name("section", 19, 32),
            name("sweep", 31, 64),
            name("next", 99, 1500),
        ],
        scalars: Vec::new(),
        relation_bindings: Vec::new(),
        relation_instances: Vec::new(),
        body_selections: Vec::new(),
        edge_selections: Vec::new(),
        surface_selections: Vec::new(),
        generated_surface_identities: Vec::new(),
        references: Vec::new(),
        sketch_entities: Vec::new(),
    };
    let history = FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::new(),
        content: Vec::new(),
        configurations: Vec::new(),
        features: vec![
            native("prior", 11, None),
            native("section", 19, Some("moProfileFeature_c")),
            native(
                "sweep",
                31,
                Some(if solid {
                    "moSweep_c"
                } else {
                    "moSweepRefSurface_c"
                }),
            ),
            native("next", 99, None),
        ],
    };
    Input {
        history,
        lane,
        direct_prefix,
        section_prefix: section,
    }
}

fn apply(input: &mut Input) -> Option<SweepReferencePath> {
    enrich_history_sweep_profiles(
        std::slice::from_mut(&mut input.history),
        std::slice::from_ref(&input.lane),
    );
    sweep_reference_paths(
        std::slice::from_ref(&input.history),
        std::slice::from_ref(&input.lane),
    )
    .remove("sweep")
}

#[test]
fn explicit_section_and_path_have_independent_roles() {
    let mut input = input(false, true, false);
    let raw = input.lane.native_payload.clone();
    let path = apply(&mut input).unwrap();
    assert_eq!(
        input.history.features[2]
            .properties
            .get("Profile")
            .map(String::as_str),
        Some("section")
    );
    assert_eq!(
        path.native,
        "sldprt:feature-input:component-reference-curve:7:600"
    );
    assert_eq!(path.records, ["prior"]);
    assert_eq!(input.lane.native_payload, raw);
    assert!(!input.history.features[2].properties.contains_key("Path"));
}

#[test]
fn generated_path_keeps_distinct_instances_in_native_bytes() {
    let mut input = input(false, false, true);
    let raw = input.lane.native_payload.clone();
    let path = apply(&mut input).unwrap();
    assert_eq!(
        input.history.features[2]
            .properties
            .get("Profile")
            .map(String::as_str),
        Some("section")
    );
    assert_eq!(
        path.native,
        "sldprt:feature-input:component-reference-curve:7:1000"
    );
    assert_eq!(input.lane.native_payload, raw);
    for index in 0..4 {
        let at = 1048 + 18 + index * 20;
        assert_eq!(
            &input.lane.native_payload[at..at + 2],
            &(0x100 + u16::try_from(index).unwrap()).to_le_bytes()
        );
    }
}

#[test]
fn direct_and_generated_conflict_does_not_choose_a_path() {
    let mut input = input(false, true, true);
    assert!(apply(&mut input).is_none());
}

#[test]
fn unsupported_solid_child_retains_identity_without_producer_binding() {
    for class in ["moSweep_c", "moSweepCut_c"] {
        let mut input = input(true, true, false);
        input.history.features[2].input_class = Some(class.into());
        let prefix = input.direct_prefix;
        input.lane.native_payload[prefix..prefix + 2].copy_from_slice(&0x0d9bu16.to_le_bytes());
        let path = apply(&mut input).unwrap();
        assert_eq!(
            path.native,
            "sldprt:feature-input:component-reference-curve:7:600"
        );
        assert!(path.records.is_empty());
    }
}

#[test]
fn self_and_future_sources_do_not_bind_a_producer() {
    for source in [31u32, 41] {
        let mut input = input(false, true, false);
        input.history.features.push(native("future", 41, None));
        let at = input.direct_prefix + 81;
        input.lane.native_payload[at..at + 4].copy_from_slice(&source.to_le_bytes());
        let path = apply(&mut input).unwrap();
        assert!(path.records.is_empty());
        assert_eq!(
            path.native,
            "sldprt:feature-input:component-reference-curve:7:600"
        );
    }
}

#[test]
fn configuration_native_paths_do_not_become_a_global_choice() {
    let input = input(false, false, true);
    let mut other = input.lane.clone();
    other.id = "lane#8".into();
    for name in &mut other.names {
        name.parent = other.id.clone();
    }
    for class in &mut other.classes {
        class.parent = other.id.clone();
    }
    let mut missing = other.clone();
    missing.names.retain(|name| name.value != "sweep");
    let mut history = input.history.clone();
    enrich_history_sweep_profiles(
        std::slice::from_mut(&mut history),
        &[input.lane.clone(), missing],
    );
    assert!(!history.features[2].properties.contains_key("Profile"));
    assert!(!sweep_reference_paths(
        std::slice::from_ref(&input.history),
        &[input.lane.clone(), other]
    )
    .contains_key("sweep"));
    assert!(sweep_reference_paths(&[input.history], &[input.lane]).contains_key("sweep"));
}

#[test]
fn duplicate_producer_identity_retains_only_the_record() {
    let mut input = input(false, true, false);
    input.history.features.push(native("duplicate", 11, None));
    let path = apply(&mut input).unwrap();
    assert!(path.records.is_empty());
    assert_eq!(
        path.native,
        "sldprt:feature-input:component-reference-curve:7:600"
    );
}

#[test]
fn duplicate_general_records_do_not_select_a_neighboring_section() {
    let mut input = input(false, true, false);
    let parent = class(&mut input.lane.native_payload, 350, "moGeneralCurveRef_w");
    let prefix = class(&mut input.lane.native_payload, parent, "moCompProfile_c");
    reference(&mut input.lane.native_payload, prefix, 19);
    let mut extra = input.lane.classes[0].clone();
    extra.id = "second-general".into();
    extra.offset = 350;
    input.lane.classes.push(extra);
    apply(&mut input);
    assert!(!input.history.features[2].properties.contains_key("Profile"));
}

#[test]
fn a_reference_cannot_read_its_suffix_from_the_next_owner() {
    let mut input = input(false, true, false);
    input.lane.names[3].offset = u64::try_from(input.direct_prefix + 90).unwrap();
    let path = apply(&mut input).unwrap();
    assert!(path.records.is_empty());
    assert_eq!(
        path.native,
        "sldprt:feature-input:component-reference-curve:7:600"
    );
}

#[test]
fn authored_section_is_not_replaced_by_lane_enrichment() {
    let mut input = input(false, true, false);
    input.history.features[2].properties.insert(
        cadmpeg_core::nonblank_literal!("Profile"),
        "authored-section".into(),
    );
    apply(&mut input);
    assert_eq!(
        input.history.features[2]
            .properties
            .get("Profile")
            .map(String::as_str),
        Some("authored-section")
    );
}

#[test]
fn general_curve_after_wire_contact_supplies_no_cross_section() {
    let mut input = input(true, false, false);
    input.lane.native_payload.copy_within(100..300, 400);
    input.lane.native_payload[100..400].fill(0);
    input.lane.classes[0].offset = 400;
    let body = class(&mut input.lane.native_payload, 100, "moWireContact_c");
    input.lane.native_payload[body + 16..body + 24].copy_from_slice(&1.0f64.to_le_bytes());
    input.lane.native_payload[body + 28..body + 32].copy_from_slice(&1u32.to_le_bytes());
    input.lane.native_payload[body + 32..body + 36].copy_from_slice(&(-1i32).to_le_bytes());
    input.lane.native_payload[body + 36..body + 38].copy_from_slice(&2u16.to_le_bytes());
    input.lane.native_payload[body + 54..body + 62].copy_from_slice(&(-1.0f64).to_le_bytes());
    let mut contact = input.lane.classes[0].clone();
    contact.id = "contact".into();
    contact.offset = 100;
    contact.name = "moWireContact_c".into();
    input.lane.classes.push(contact);
    enrich_history_sweep_profiles(
        std::slice::from_mut(&mut input.history),
        std::slice::from_ref(&input.lane),
    );
    assert!(!input.history.features[2].properties.contains_key("Profile"));
}

/// `docs/formats/sldprt.md` §2: a cross-section whose component source record
/// holds a feature identifier at source +24 states its sketch, and the sweep
/// says that reading (open item DI-127).
#[test]
fn a_section_feature_identifier_states_the_sketch_and_the_loss() {
    let mut input = input(false, false, false);
    let prefix = input.section_prefix;
    identified_reference(&mut input.lane.native_payload, prefix, 19, 0x1f);
    let notes = enrich_history_sweep_profiles(
        std::slice::from_mut(&mut input.history),
        std::slice::from_ref(&input.lane),
    );
    assert_eq!(
        input.history.features[2]
            .properties
            .get("Profile")
            .map(String::as_str),
        Some("section")
    );
    assert!(notes
        .iter()
        .any(|note| note.code
            == crate::loss::SldprtLossCode::FeatureSweepSectionSourceAssumed.kind()));
}

/// The stated reference words read the same section without the loss.
#[test]
fn a_stated_section_reference_word_states_no_loss() {
    for reference in [0u32, u32::MAX] {
        let mut input = input(false, false, false);
        let prefix = input.section_prefix;
        identified_reference(&mut input.lane.native_payload, prefix, 19, reference);
        let notes = enrich_history_sweep_profiles(
            std::slice::from_mut(&mut input.history),
            std::slice::from_ref(&input.lane),
        );
        assert_eq!(
            input.history.features[2]
                .properties
                .get("Profile")
                .map(String::as_str),
            Some("section"),
            "{reference}"
        );
        assert!(!notes.iter().any(|note| note.code
            == crate::loss::SldprtLossCode::FeatureSweepSectionSourceAssumed.kind()));
    }
}

/// `docs/formats/sldprt.md` §2: an extended cross-section child whose complete
/// source record follows a u32 header word names its sketch, and a record that
/// is not complete there names none.
#[test]
fn a_section_source_after_a_header_word_states_the_sketch() {
    for (stamp, profile) in [
        (0x1234_5678u32, "section"),
        (0, "sldprt:feature-input:general-curve-ref:7:146"),
    ] {
        let mut input = input(true, false, false);
        let prefix = input.section_prefix;
        assert_eq!(prefix, 146);
        input
            .lane
            .native_payload
            .copy_within(prefix + 81..prefix + 133, prefix + 85);
        input.lane.native_payload[prefix + 81..prefix + 85]
            .copy_from_slice(&17000u32.to_le_bytes());
        input.lane.native_payload[prefix + 89..prefix + 93].copy_from_slice(&stamp.to_le_bytes());
        enrich_history_sweep_profiles(
            std::slice::from_mut(&mut input.history),
            std::slice::from_ref(&input.lane),
        );
        assert_eq!(
            input.history.features[2]
                .properties
                .get("Profile")
                .map(String::as_str),
            Some(profile)
        );
    }
}

/// A sweep object that declares a component profile and also stores a section
/// candidate that states no class at another offset: `sldprt.md` §2 states that
/// the declaration decides the cross-section, and no stored record states which
/// of the two is the section, so the sweep says that it preferred the
/// declaration.
#[test]
fn a_declared_section_is_preferred_over_a_classless_candidate_and_charges_it() {
    let mut input = input(false, false, false);
    identified_reference(&mut input.lane.native_payload, 800, 21, 0x1f);
    // The class token of the candidate, which no compact child prefix carries:
    // the record of the candidate states the source.
    input.lane.native_payload[800..802].copy_from_slice(&0x80e1u16.to_le_bytes());
    let notes = enrich_history_sweep_profiles(
        std::slice::from_mut(&mut input.history),
        std::slice::from_ref(&input.lane),
    );
    assert_eq!(
        input.history.features[2]
            .properties
            .get("Profile")
            .map(String::as_str),
        Some("section")
    );
    assert!(notes.iter().any(|note| note.code
        == crate::loss::SldprtLossCode::FeatureSweepSectionDeclarationPreferred.kind()));
    assert!(!notes
        .iter()
        .any(|note| note.code
            == crate::loss::SldprtLossCode::FeatureSweepSectionSourceAssumed.kind()));
}

/// A sweep object that declares a component profile and stores a compact child
/// prefix at another offset: that form states no source, so no section
/// candidate stands beside the declaration and the sweep charges no choice.
#[test]
fn a_declared_section_beside_a_compact_child_prefix_charges_no_choice() {
    let mut input = input(false, false, false);
    input.lane.native_payload[1006..1016].copy_from_slice(&[0x2b, 0x80, 2, 0, 0, 0, 0, 0, 0, 0]);
    let notes = enrich_history_sweep_profiles(
        std::slice::from_mut(&mut input.history),
        std::slice::from_ref(&input.lane),
    );
    assert_eq!(
        input.history.features[2]
            .properties
            .get("Profile")
            .map(String::as_str),
        Some("section")
    );
    assert!(!notes.iter().any(|note| note.code
        == crate::loss::SldprtLossCode::FeatureSweepSectionDeclarationPreferred.kind()));
}

/// The same declaration where no classless candidate stands: the cross-section
/// is the declared one and the sweep charges nothing.
#[test]
fn a_declared_section_alone_charges_no_choice() {
    let mut input = input(false, false, false);
    let notes = enrich_history_sweep_profiles(
        std::slice::from_mut(&mut input.history),
        std::slice::from_ref(&input.lane),
    );
    assert_eq!(
        input.history.features[2]
            .properties
            .get("Profile")
            .map(String::as_str),
        Some("section")
    );
    assert!(!notes.iter().any(|note| note.code
        == crate::loss::SldprtLossCode::FeatureSweepSectionDeclarationPreferred.kind()));
}

/// A sweep object that states no class for its cross-section child: the child
/// prefix of the feature-identifier form stands before the wire contact body.
fn classless_section(token: u16, prefix: usize, body: usize) -> Input {
    let mut input = input(false, false, false);
    input
        .lane
        .classes
        .retain(|class| class.name != "moGeneralCurveRef_w");
    input.lane.native_payload = vec![0u8; 1600].into();
    identified_reference(&mut input.lane.native_payload, prefix, 19, 0x1f);
    input.lane.native_payload[prefix..prefix + 2].copy_from_slice(&token.to_le_bytes());
    input.lane.native_payload[body + 28..body + 32].copy_from_slice(&1u32.to_le_bytes());
    input.lane.native_payload[body + 32..body + 36].copy_from_slice(&(-1i32).to_le_bytes());
    input.lane.native_payload[body + 36..body + 38].copy_from_slice(&2u16.to_le_bytes());
    input
}

#[test]
fn a_classless_section_prefix_states_the_sketch_and_the_loss() {
    let mut input = classless_section(0x80e1, 300, 900);
    let notes = enrich_history_sweep_profiles(
        std::slice::from_mut(&mut input.history),
        std::slice::from_ref(&input.lane),
    );
    assert_eq!(
        input.history.features[2]
            .properties
            .get("Profile")
            .map(String::as_str),
        Some("section")
    );
    assert!(notes
        .iter()
        .any(|note| note.code
            == crate::loss::SldprtLossCode::FeatureSweepSectionSourceAssumed.kind()));
}

#[test]
fn a_section_prefix_after_the_wire_contact_body_states_no_section() {
    let mut input = classless_section(0x80e1, 900, 300);
    enrich_history_sweep_profiles(
        std::slice::from_mut(&mut input.history),
        std::slice::from_ref(&input.lane),
    );
    assert!(!input.history.features[2].properties.contains_key("Profile"));
}

#[test]
fn a_compact_child_prefix_states_no_classless_section() {
    let mut input = classless_section(0x802b, 300, 900);
    enrich_history_sweep_profiles(
        std::slice::from_mut(&mut input.history),
        std::slice::from_ref(&input.lane),
    );
    assert_eq!(
        input.history.features[2]
            .properties
            .get("Profile")
            .map(String::as_str),
        Some("sldprt:feature-input:general-curve-ref:7:294")
    );
}
