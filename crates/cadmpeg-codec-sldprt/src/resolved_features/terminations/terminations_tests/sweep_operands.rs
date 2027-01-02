//! Owned sweep operand roles.

use super::super::{enrich_history_sweep_profiles, sweep_reference_paths, SweepReferencePath};
use super::{FeatureHistory, FeatureInputLane, FeatureInputName, ObjectId};
use crate::layout::identity_reference_header::MARKER_VALUE;
use crate::test_support::history::bare_lane;
use crate::test_support::history::history;
use crate::test_support::records::input_class;
use crate::test_support::records::input_name;
use crate::test_support::sweeps::put_component_reference;

use crate::test_support::history::classed_feature;

fn class(payload: &mut [u8], offset: usize, name: &str) -> usize {
    payload[offset..offset + 4].copy_from_slice(&[0xff, 0xff, 1, 0]);
    payload[offset + 4..offset + 6]
        .copy_from_slice(&u16::try_from(name.len()).unwrap().to_le_bytes());
    payload[offset + 6..offset + 6 + name.len()].copy_from_slice(name.as_bytes());
    offset + 6 + name.len()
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
    put_component_reference(&mut payload, section, 19, 0x1234_5678);
    let declaration = if direct { 600 } else { 16 };
    payload[declaration - 2..declaration].copy_from_slice(&0x8a9bu16.to_le_bytes());
    let direct_prefix = class(&mut payload, declaration, "moCompReferenceCurve_c");
    if direct {
        put_component_reference(&mut payload, direct_prefix, 11, 0x1234_5678);
    }
    if generated {
        let wrapper = 1000;
        payload[wrapper..wrapper + 2].copy_from_slice(&0x8a9bu16.to_le_bytes());
        payload[wrapper + 4..wrapper + 9].copy_from_slice(&[0x2b, 0x80, 2, 0, 0]);
        let marker = wrapper + 48;
        payload[marker - 12..marker - 8].copy_from_slice(&5u32.to_le_bytes());
        payload[marker - 8..marker - 4].copy_from_slice(&[4, 2, 0, 0]);
        payload[marker..marker + 16].copy_from_slice(&MARKER_VALUE);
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
    let class_record = |id: &str, offset, name: &str| input_class(id, "lane#7", offset, name);
    let name = |id: &str, source, offset| FeatureInputName {
        object_id: ObjectId::from_value(source),
        ..input_name(id, "lane#7", offset, id)
    };
    let lane = FeatureInputLane {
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
        ..bare_lane("lane#7")
    };
    let history = history(vec![
        classed_feature("prior", 11, None),
        classed_feature("section", 19, Some("moProfileFeature_c")),
        classed_feature(
            "sweep",
            31,
            Some(if solid {
                "moSweep_c"
            } else {
                "moSweepRefSurface_c"
            }),
        ),
        classed_feature("next", 99, None),
    ]);
    Input {
        history,
        lane,
        direct_prefix,
        section_prefix: section,
    }
}

fn enrich(input: &mut Input) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    enrich_history_sweep_profiles(
        std::slice::from_mut(&mut input.history),
        std::slice::from_ref(&input.lane),
        &crate::resolved_features::stream_votes::StreamVotes::default(),
    )
}

fn profile(input: &Input) -> Option<&str> {
    input.history.features[2]
        .properties
        .get("Profile")
        .map(String::as_str)
}

fn apply(input: &mut Input) -> Option<SweepReferencePath> {
    enrich(input);
    sweep_reference_paths(
        std::slice::from_ref(&input.history),
        std::slice::from_ref(&input.lane),
        &crate::resolved_features::stream_votes::StreamVotes::default(),
    )
    .remove("sweep")
}

#[test]
fn explicit_section_and_path_have_independent_roles() {
    let mut input = input(false, true, false);
    let raw = input.lane.native_payload.clone();
    let path = apply(&mut input).unwrap();
    assert_eq!(profile(&input), Some("section"));
    assert_eq!(
        path.native,
        "sldprt:feature-input:component-reference-curve:7:600"
    );
    assert_eq!(path.records, ["prior"]);
    assert_eq!(input.lane.native_payload, raw);
    assert!(!input.history.features[2].properties.contains_key("Path"));
}

#[test]
fn direct_and_generated_conflict_does_not_choose_a_path() {
    let mut input = input(false, true, true);
    assert!(apply(&mut input).is_none());
}

#[test]
fn self_and_future_sources_do_not_bind_a_producer() {
    for source in [31u32, 41] {
        let mut input = input(false, true, false);
        input
            .history
            .features
            .push(classed_feature("future", 41, None));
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

fn other_configuration(input: &Input) -> FeatureInputLane {
    let mut other = input.lane.clone();
    other.id = "lane#8".into();
    for name in &mut other.names {
        name.parent = other.id.clone();
    }
    for class in &mut other.classes {
        class.parent = other.id.clone();
    }
    other
}

#[test]
fn configurations_state_a_path_where_they_name_the_same_curves() {
    let input = input(false, false, true);
    let histories = std::slice::from_ref(&input.history);
    let mut other = other_configuration(&input);
    let agreed = sweep_reference_paths(
        histories,
        &[input.lane.clone(), other.clone()],
        &crate::resolved_features::stream_votes::StreamVotes::default(),
    );
    assert_eq!(agreed["sweep"].records, ["prior"]);
    let last_curve = 1048 + 18 + 3 * 20;
    other.native_payload[last_curve + 16..last_curve + 20].copy_from_slice(&8u32.to_le_bytes());
    let paths = sweep_reference_paths(
        histories,
        &[input.lane.clone(), other],
        &crate::resolved_features::stream_votes::StreamVotes::default(),
    );
    assert!(!paths.contains_key("sweep"));
}

#[test]
fn configuration_native_paths_do_not_become_a_global_choice() {
    let mut input = input(false, false, true);
    input
        .history
        .features
        .retain(|feature| feature.id != "prior");
    let other = other_configuration(&input);
    assert!(!sweep_reference_paths(
        std::slice::from_ref(&input.history),
        &[input.lane.clone(), other],
        &crate::resolved_features::stream_votes::StreamVotes::default()
    )
    .contains_key("sweep"));
    assert!(sweep_reference_paths(
        &[input.history],
        &[input.lane],
        &crate::resolved_features::stream_votes::StreamVotes::default()
    )
    .contains_key("sweep"));
}

#[test]
fn authored_section_is_not_replaced_by_lane_enrichment() {
    let mut input = input(false, true, false);
    input.history.features[2].properties.insert(
        cadmpeg_core::nonblank_literal!("Profile"),
        "authored-section".into(),
    );
    apply(&mut input);
    assert_eq!(profile(&input), Some("authored-section"));
}

/// `docs/formats/sldprt.md` §2: a cross-section whose component source record
/// holds a feature identifier at source +24 states its sketch, and the sweep
/// says that reading (open item DI-127).
#[test]
fn a_section_feature_identifier_states_the_sketch_and_the_loss() {
    let mut input = input(false, false, false);
    let prefix = input.section_prefix;
    identified_reference(&mut input.lane.native_payload, prefix, 19, 0x1f);
    let notes = enrich(&mut input);
    assert_eq!(profile(&input), Some("section"));
    assert!(notes
        .iter()
        .any(|note| note.code
            == crate::loss::SldprtLossCode::FeatureSweepSectionSourceAssumed.kind()));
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
    input.lane.native_payload[800..802].copy_from_slice(&0x80e1u16.to_le_bytes());
    let notes = enrich(&mut input);
    assert_eq!(profile(&input), Some("section"));
    assert!(notes.iter().any(|note| note.code
        == crate::loss::SldprtLossCode::FeatureSweepSectionDeclarationPreferred.kind()));
    assert!(!notes
        .iter()
        .any(|note| note.code
            == crate::loss::SldprtLossCode::FeatureSweepSectionSourceAssumed.kind()));
}

#[test]
fn two_lanes_with_same_unsourced_section_reference_keep_profile() {
    let mut input = input(false, false, false);
    let prefix = input.section_prefix;
    identified_reference(&mut input.lane.native_payload, prefix, 99, 0x1f);
    let other = other_configuration(&input);
    enrich_history_sweep_profiles(
        std::slice::from_mut(&mut input.history),
        &[input.lane.clone(), other],
        &crate::resolved_features::stream_votes::StreamVotes::default(),
    );
    assert!(
        profile(&input).is_some(),
        "two lanes with the same unsourced section reference must agree"
    );
}

/// Two configuration lanes hold one section reference that names no source
/// feature. Each lane spells it with its own key and offset, and the two
/// spellings state the same section.
#[test]
fn two_lanes_with_a_section_reference_without_a_source_keep_the_profile() {
    let mut input = input(false, false, false);
    // With its component reference cleared, the section names no source.
    let prefix = input.section_prefix;
    input.lane.native_payload[prefix..prefix + 140].fill(0);
    let mut alone = input.history.clone();
    enrich_history_sweep_profiles(
        std::slice::from_mut(&mut alone),
        std::slice::from_ref(&input.lane),
        &crate::resolved_features::stream_votes::StreamVotes::default(),
    );
    assert!(alone.features[2].properties["Profile"].contains("general-curve-ref"));
    let other = other_configuration(&input);
    enrich_history_sweep_profiles(
        std::slice::from_mut(&mut input.history),
        &[input.lane.clone(), other],
        &crate::resolved_features::stream_votes::StreamVotes::default(),
    );
    assert!(profile(&input).is_some());
}

/// Zero bytes from prefix +10 on, with a two-handle source record at each of
/// `records`: its offset from the prefix, its source and its reference word.
fn section_records(input: &mut Input, records: &[(usize, u32, u32)]) {
    let prefix = input.section_prefix;
    let payload = &mut input.lane.native_payload;
    payload[prefix + 10..prefix + 150].fill(0);
    for (offset, source, reference) in records {
        let at = prefix + offset;
        payload[at..at + 4].copy_from_slice(&source.to_le_bytes());
        payload[at + 4..at + 8].copy_from_slice(&0x0102_0304u32.to_le_bytes());
        payload[at + 24..at + 28].copy_from_slice(&reference.to_le_bytes());
        for handle in [32, 36] {
            payload[at + handle..at + handle + 4].copy_from_slice(&[0xc7, 0xcf, 0xff, 0xff]);
        }
    }
}

fn follows_version_word(input: &Input) -> bool {
    crate::resolved_features::selections::header_word_source_at(
        &input.lane.native_payload,
        input.section_prefix,
    )
}

#[test]
fn a_section_source_stands_at_its_place_or_after_a_version_word() {
    for (offset, version, versioned) in [(45, 0_u32, false), (85, 12_345, true), (85, 0, true)] {
        let mut input = input(false, false, false);
        section_records(&mut input, &[(offset, 19, u32::MAX)]);
        if versioned {
            let at = input.section_prefix + 81;
            input.lane.native_payload[at..at + 4].copy_from_slice(&version.to_le_bytes());
        }
        assert_eq!(follows_version_word(&input), versioned, "+{offset}");
        enrich(&mut input);
        assert_eq!(profile(&input), Some("section"), "+{offset}");
    }
}

#[test]
fn an_identified_section_source_stands_at_its_place_only() {
    for (offset, bound) in [(45, true), (85, false)] {
        let mut input = input(false, false, false);
        section_records(&mut input, &[(offset, 19, 0x1f)]);
        let schema = input.section_prefix + 17;
        input.lane.native_payload[schema..schema + 4].copy_from_slice(&4_321_u32.to_le_bytes());
        assert!(!follows_version_word(&input), "+{offset}");
        let notes = enrich(&mut input);
        assert_eq!(profile(&input) == Some("section"), bound, "+{offset}");
        let assumed = crate::loss::SldprtLossCode::FeatureSweepSectionSourceAssumed.kind();
        assert_eq!(notes.iter().any(|note| note.code == assumed), bound);
    }
}

#[test]
fn the_earlier_of_two_contradicting_section_sources_binds() {
    for (second, contradicting) in [(19, false), (11, true)] {
        let mut input = input(false, false, false);
        section_records(&mut input, &[(41, 19, 0), (85, second, 0)]);
        assert!(!follows_version_word(&input));
        let found = crate::resolved_features::selections::contradicting_sources_at(
            &input.lane.native_payload,
            input.section_prefix,
        );
        assert_eq!(found, contradicting);
        enrich(&mut input);
        assert_eq!(profile(&input), Some("section"));
    }
}

#[test]
fn an_incomplete_record_after_the_version_word_names_no_section() {
    let mut input = input(false, false, false);
    section_records(&mut input, &[(85, 19, 0)]);
    let handle = input.section_prefix + 85 + 36;
    input.lane.native_payload[handle] = 0;
    assert!(!follows_version_word(&input));
    enrich(&mut input);
    assert_ne!(profile(&input), Some("section"));
}
