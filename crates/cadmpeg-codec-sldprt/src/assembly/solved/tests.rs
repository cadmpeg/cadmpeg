// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::decode::test_support::service_decode_context;
use cadmpeg_ir::transform::Transform;

use super::super::tests::{display_record, TURN_Z};
use super::DisplayPlacements;

fn read(payload: &[u8]) -> DisplayPlacements {
    DisplayPlacements::read(&service_decode_context(), payload).expect("read")
}

fn path(names: &[&str]) -> Vec<String> {
    names.iter().map(ToString::to_string).collect()
}

#[test]
fn a_record_states_a_column_rotation_and_a_translation_in_metres() {
    let records = read(&display_record(
        "Sub-1@Top/Pin-2@Sub",
        Some(TURN_Z),
        [0.001, 0.002, 0.003],
    ));
    let expected = Transform::affine([
        [0.0, -1.0, 0.0, 1.0],
        [1.0, 0.0, 0.0, 2.0],
        [0.0, 0.0, 1.0, 3.0],
    ]);
    assert_eq!(records.get(&path(&["Sub-1", "Pin-2"])), expected);
}

#[test]
fn a_record_without_a_rotation_has_the_identity_rotation() {
    let records = read(&display_record("Pin-2@Top", None, [0.0, 0.0, 0.0]));
    assert_eq!(records.get(&path(&["Pin-2"])), Some(Transform::identity()));
}

#[test]
fn a_class_declaration_opens_a_record() {
    let record = display_record("Pin-2@Top", None, [0.0, 0.0, 0.0]);
    let declared = [b"uoTempAssemblySHDData_c".as_slice(), &record[2..]].concat();
    assert!(read(&declared).get(&path(&["Pin-2"])).is_some());
}

#[test]
fn bytes_that_are_not_an_instance_record_place_nothing() {
    let record = display_record("Pin-2@Top", None, [0.0, 0.0, 0.0]);
    let end = record.len();
    let untagged = [&[0x39, 0x00], &record[2..]].concat();
    let mut unknown_flag = record.clone();
    unknown_flag[end - 33] = 2;
    let mut scaled = record.clone();
    scaled[end - 8..].copy_from_slice(&2.0_f64.to_le_bytes());
    let reflected = display_record(
        "Pin-2@Top",
        Some([[-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]),
        [0.0, 0.0, 0.0],
    );
    let truncated = record[..end - 1].to_vec();
    for payload in [untagged, unknown_flag, scaled, reflected, truncated] {
        assert!(read(&payload).records.is_empty(), "{payload:02x?}");
    }
    for name in ["Pin-2", "@Top", "Pin-2@", "Sub-1@Top/Pin-2"] {
        let payload = display_record(name, None, [0.0, 0.0, 0.0]);
        assert!(read(&payload).records.is_empty(), "{name}");
    }
}

#[test]
fn an_instance_with_two_records_has_no_placement() {
    let record = display_record("Pin-2@Top", None, [0.0, 0.0, 0.0]);
    assert_eq!(
        read(&[record.clone(), record].concat()).get(&path(&["Pin-2"])),
        None
    );
}

#[test]
fn cycle_back_to_ancestor_with_later_flexible_child_still_holds_flexible() {
    let xml = r#"<COMPINSTANCETREE>
        <MODEL id="root" swType="2">
            <REFERENCE id="1" swModelRef="A" />
            <REFERENCE id="2" swModelRef="B" />
        </MODEL>
        <MODEL id="A" swType="2">
            <REFERENCE id="3" swModelRef="B" />
            <REFERENCE id="4" swModelRef="F" swFlexible="YES" />
        </MODEL>
        <MODEL id="B" swType="2">
            <REFERENCE id="5" swModelRef="A" />
        </MODEL>
        <MODEL id="F" swType="1" />
    </COMPINSTANCETREE>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let models = doc
        .descendants()
        .filter(|node| node.has_tag_name("MODEL"))
        .map(|node| {
            let id = node.attribute("id").unwrap();
            let references = node
                .children()
                .filter(|child| child.has_tag_name("REFERENCE"))
                .collect();
            (
                id,
                super::super::Model {
                    file: None,
                    configuration: None,
                    configuration_id: None,
                    references,
                },
            )
        })
        .collect();
    let files = std::collections::BTreeMap::new();
    let virtual_sections = std::collections::BTreeMap::new();
    let ctx = service_decode_context();
    let mut tally = super::super::Tally::default();
    let mut native = crate::assembly::NativeAssembly::default();
    let walk = super::super::Walk {
        ctx: &ctx,
        files: &files,
        models: &models,
        virtual_sections: &virtual_sections,
        holder_stem: None,
        definitions: std::collections::BTreeSet::new(),
        expanded: std::collections::BTreeSet::new(),
        occurrences: std::collections::BTreeSet::new(),
        claimed: std::collections::BTreeSet::new(),
        given_up: Vec::new(),
        subassemblies: Vec::new(),
        virtual_models: std::collections::BTreeSet::new(),
        tally: &mut tally,
        native: &mut native,
    };
    let display = DisplayPlacements::default();
    let mut solver = super::Solver {
        ctx: &ctx,
        walk: &walk,
        display: &display,
        holds_flexible: std::collections::BTreeMap::new(),
        models: std::collections::BTreeSet::new(),
        path: Vec::new(),
        unsolved: std::collections::BTreeSet::new(),
    };
    assert!(solver.holds_flexible("A"));
    assert!(solver.holds_flexible("B"));
}
