// SPDX-License-Identifier: Apache-2.0

use super::*;
use cadmpeg_f3d_native::records::topology::sketch_profile::DesignSketchProfileOperandDraft;

const STREAM: &str = "f3d:Design/BulkStream.dat";

/// The operand at `record` that selects a region of the sketch `suffix`.
fn operand(record: u32, suffix: u32) -> DesignSketchProfileOperand {
    let selection = cadmpeg_core::json!({
        "record_index": 11, "byte_offset": 0, "class_tag": "301", "region_count_offset": 0,
        "regions": [], "companion_class_tag": "302", "companion_byte_offset": 0
    });
    DesignSketchProfileOperand::try_new(DesignSketchProfileOperandDraft {
        sketch_absent: false,
        text_record_index: None,
        selection_unread: false,
        scope_reference_ordinal: record - 101,
        record_index: record,
        byte_offset: 300,
        class_tag: "308".to_owned().try_into().unwrap(),
        asset_id: "e72ed0d8-58b4-4b8e-800d-5eaeea9c0c4b"
            .to_owned()
            .try_into()
            .unwrap(),
        asset_id_offset: 330,
        entity_id: format!("0_{suffix}").try_into().unwrap(),
        entity_reference_offset: 420,
        compact_tail_flags: None,
        region_selection: Some(cadmpeg_core::serde_erase::json::from_value(selection).unwrap()),
        paired_class_tag: "259".to_owned().try_into().unwrap(),
        paired_byte_offset: 520,
    })
    .unwrap()
}

/// The losses of an Extrude whose profile group lists `members`. Its operands
/// are 101 on one sketch and 102 on another, and `read` lists the operands
/// whose regions the profile binder resolved.
fn losses(members: &[u32], read: &[u32]) -> Vec<(String, String)> {
    let mut extrude = scope();
    extrude.extrude_mut().unwrap().extrude_native_profiles =
        Some(vec![operand(101, 1), operand(102, 2)]);
    let first = sketch(1);
    let mut second = sketch(1);
    second.id = SketchId::mint("f3d:model:sketch#2").unwrap();
    let profiles = [(101, &first), (102, &second)]
        .into_iter()
        .filter(|(record, _)| read.contains(record))
        .map(|(record, sketch)| {
            let region = SketchProfileRegion::loops(0, Vec::new()).unwrap();
            let profile = PlanarProfileRef::sketch_regions(sketch.id.clone(), vec![region]);
            ((STREAM.to_owned(), record), profile.unwrap())
        })
        .collect();
    let groups = [
        group(
            80,
            90,
            members,
            DesignConstructionOperandRole::ExtrudeProfile,
        ),
        group(80, 95, &[96], DesignConstructionOperandRole::ExtrudeProfile),
    ];
    let mut scopes = [extrude];
    let losses = bind_operand_regions(
        &mut scopes,
        &OperandSources {
            groups: &groups[..if members.contains(&95) { 2 } else { 1 }],
            faces: &[],
            profiles: &profiles,
            loft_sections: &HashMap::new(),
            placements: &[],
            curves: &[],
            sketches: &[first, second],
            spatial_sketches: &[],
            entities: &[],
            trimmed: &TrimmedRegions::within(1.0e-6),
            linear_tolerance: 1.0e-6,
            work: &ProfileGeometryWork::new(),
        },
    );
    assert_eq!(scopes[0].profile_regions.len(), read.len());
    losses
        .into_iter()
        .map(|loss| (loss.code.local_code().to_owned(), loss.message))
        .collect()
}

#[test]
fn the_losses_of_operands_on_two_sketches_state_what_the_profile_holds() {
    let union = "feature.extrude-profile-group-union-assumed";
    let native = "feature.extrude-profile-group-native";
    let together = "the regions of 2 of its 2 Sketch-profile operands together";
    let further = "states 1 further member(s) beside its 2 Sketch-profile operands";
    for (members, read, expected) in [
        (&[101, 102][..], &[101, 102][..], &[(union, together)][..]),
        (
            &[101, 102, 121],
            &[101, 102],
            &[(union, together), (native, further)],
        ),
        (
            &[101, 102, 95],
            &[101, 102],
            &[(union, together), (native, further)],
        ),
        (&[101, 102], &[101], &[(native, "keeps 1 of its 2")]),
        (&[101, 102], &[], &[(native, "keeps 2 of its 2")]),
        (
            &[101, 102, 121],
            &[102],
            &[(native, "keeps 1 of its 2"), (native, further)],
        ),
    ] {
        let losses = losses(members, read);
        assert_eq!(losses.len(), expected.len(), "{losses:?}");
        for ((code, message), (expected, text)) in losses.iter().zip(expected) {
            assert_eq!(code, expected);
            assert!(message.contains(text), "{message}");
        }
    }
}

#[test]
fn an_operand_whose_regions_are_read_reports_its_assumed_tail_flags() {
    let operands = [101, 102].map(|record| {
        let mut operand = operand(record, record - 100);
        operand.compact_tail_flags = Some([true, false]);
        operand
    });
    let bound = [DesignProfileRegions {
        record_index: 101,
        selected: DesignSelectedRegions {
            sketch: SketchId::mint("f3d:model:sketch#1").unwrap(),
            regions: Vec::new(),
        },
    }];
    let feature = FeatureId::mint("f3d:model:feature#80").unwrap();
    let losses = separate_profile_losses(&feature, &operands, &bound, 0);
    let flags = losses
        .iter()
        .filter(|loss| loss.code == F3dLossCode::FeatureSketchProfileFlagsAssumed.kind())
        .collect::<Vec<_>>();
    let [loss] = flags.as_slice() else {
        panic!("one operand is read: {losses:?}");
    };
    assert!(loss.message.contains("operand record 101 "), "{loss:?}");
}
