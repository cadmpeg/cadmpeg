// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::design::refs::ConfigurationRef;
use cadmpeg_ir::products::{Occurrence, Storage};
use cadmpeg_ir::unknown::part::record_unreadable_kind;
use cadmpeg_test_support::EditableDecodeResult;

use super::assembly::{decode, loss_messages};
use crate::loss::CreoLossCode;
use crate::test_support::legacy_assembly::{
    body, compress, monolithic, plain, sectioned, Component, QUARTER_TURN,
};

const TURNED: Component<'static> = Component {
    id: 9,
    kind: 1,
    name: "SUBASM",
    frame: QUARTER_TURN,
    ..Component::BRACKET
};

fn occurrences(result: &EditableDecodeResult) -> &[Occurrence] {
    &result.ir().model.occurrences
}

fn prototype(result: &EditableDecodeResult, occurrence: &Occurrence) -> String {
    let definition = result
        .ir()
        .model
        .product_definitions
        .iter()
        .find(|definition| definition.id == occurrence.prototype)
        .expect("prototype");
    let Storage::External(document) = &definition.storage else {
        panic!("external prototype: {:?}", definition.storage);
    };
    document
        .object
        .as_ref()
        .expect("model name")
        .as_str()
        .to_owned()
}

fn assert_two_placed_components(result: &EditableDecodeResult) {
    let [bracket, turned] = occurrences(result) else {
        panic!("two occurrences: {:?}", occurrences(result));
    };
    assert_eq!(bracket.id.as_str(), "creo:model:occurrence#member-5");
    assert_eq!(prototype(result, bracket), "BRACKET");
    assert_eq!(bracket.suppressed, Some(false));
    assert_eq!(turned.id.as_str(), "creo:model:occurrence#member-9");
    assert_eq!(prototype(result, turned), "SUBASM");
    assert_eq!(
        turned.transform.expect("placed").affine_rows(),
        [
            [0.0, -1.0, 0.0, 2.0],
            [1.0, 0.0, 0.0, 3.0],
            [0.0, 0.0, 1.0, 4.0]
        ]
    );
    let root = result
        .ir()
        .model
        .product_definitions
        .iter()
        .find(|definition| definition.is_root())
        .expect("root definition");
    assert_eq!(root.label.as_deref(), Some("FRAME"));
    assert_eq!(root.occurrences.len(), 2);
    assert!(loss_messages(result, CreoLossCode::AssemblyMemberTableUnread).is_empty());
    assert_eq!(
        loss_messages(result, CreoLossCode::AssemblyComponentsExternal).len(),
        1
    );
    assert_eq!(
        loss_messages(result, CreoLossCode::AssemblyConstraintsNotTransferred).len(),
        1
    );
    let validation =
        cadmpeg_check::validate::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "{validation:#?}");
}

#[test]
fn component_features_place_external_children_under_the_root() {
    let body = body(&[Component::BRACKET, TURNED]);
    assert_two_placed_components(&decode(plain(&body)));
}

#[test]
fn a_compressed_body_decodes_as_its_expansion() {
    let body = body(&[Component::BRACKET, TURNED]);
    assert_two_placed_components(&decode(monolithic(&body)));
    let section = compress(format!("#AllFeatur\n{body}").as_bytes());
    let text = b"#BasicText\n".to_vec();
    assert_two_placed_components(&decode(sectioned(&[
        ("BasicText", text),
        ("AllFeatur", section),
    ])));
}

#[test]
fn a_compressed_section_under_another_header_is_given_up() {
    let section = compress(format!("#VisibGeom\n{}", body(&[TURNED])).as_bytes());
    let result = decode(sectioned(&[("AllFeatur", section)]));
    assert!(occurrences(&result).is_empty());
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == record_unreadable_kind()));
    assert_eq!(
        loss_messages(&result, CreoLossCode::AssemblyMemberTableUnread).len(),
        1
    );
}

#[test]
fn a_damaged_monolithic_body_is_given_up() {
    let mut bytes = monolithic("");
    let flags = bytes
        .windows(3)
        .position(|window| window == [0x1f, 0x9d, 0x90])
        .expect("stream header")
        + 2;
    bytes[flags] = 0x88;
    let result = decode(bytes);
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == record_unreadable_kind()));
}

#[test]
fn a_family_instance_references_its_generic_model() {
    let instance = Component {
        name: "BRACKET_LONG<BRACKET>",
        ..TURNED
    };
    let result = decode(plain(&body(&[instance])));
    let [occurrence] = occurrences(&result) else {
        panic!("one occurrence");
    };
    assert_eq!(prototype(&result, occurrence), "BRACKET");
    let configurations = result
        .ir()
        .design
        .scopes
        .iter()
        .filter_map(|scope| scope.occurrences.get(&occurrence.id))
        .map(|design| design.configuration.clone())
        .collect::<Vec<_>>();
    assert!(
        matches!(
            configurations.as_slice(),
            [Some(ConfigurationRef::Named(name))] if name.as_str() == "BRACKET_LONG"
        ),
        "{configurations:?}"
    );
    assert!(loss_messages(&result, CreoLossCode::AssemblyConfigurationNameAssumed).is_empty());
}

#[test]
fn an_instance_of_an_instance_keeps_an_unresolved_prototype() {
    let instance = Component {
        name: "SHORT<LONG<BRACKET>>",
        ..TURNED
    };
    let result = decode(plain(&body(&[instance])));
    assert_eq!(occurrences(&result).len(), 1);
    assert_eq!(
        loss_messages(&result, CreoLossCode::AssemblyMemberReferenceUnresolved).len(),
        1
    );
}

#[test]
fn a_component_without_the_active_bit_is_suppressed() {
    let suppressed = Component {
        attributes: 4096,
        ..TURNED
    };
    let result = decode(plain(&body(&[suppressed])));
    assert_eq!(occurrences(&result)[0].suppressed, Some(true));
}

#[test]
fn an_unplaced_component_keeps_its_occurrence_without_a_placement() {
    let unplaced = Component {
        placed: 0,
        ..TURNED
    };
    let result = decode(plain(&body(&[Component::BRACKET, unplaced])));
    assert!(occurrences(&result)[0].transform.is_some());
    assert!(occurrences(&result)[1].transform.is_none());
    let [message] = &loss_messages(&result, CreoLossCode::AssemblyMemberTableUnread)[..] else {
        panic!("one loss");
    };
    assert!(
        message.ends_with("creo:model:occurrence#member-9"),
        "{message}"
    );
}

#[test]
fn a_component_record_that_does_not_read_reports_its_feature() {
    let text = body(&[Component::BRACKET, TURNED]);
    for (stored, damaged) in [
        ("4 13 SUBASM\n", ""),
        ("4 12 1\n", ""),
        ("2 4 9\n", ""),
        ("2 4 9\n", "2 4 -9\n"),
        ("3 14 1\n", ""),
        ("3 14 1\n", "3 14 1\n3 14 0\n"),
        ("3 7 1000\n", "3 7 923\n"),
        (QUARTER_TURN, "$0,BFF,0,3FF"),
    ] {
        let at = text.rfind(stored).expect("stored row");
        let mut changed = text.clone();
        changed.replace_range(at..at + stored.len(), damaged);
        let result = decode(plain(&changed));
        assert_eq!(occurrences(&result).len(), 1, "{stored:?} -> {damaged:?}");
        assert_eq!(
            loss_messages(&result, CreoLossCode::AssemblyMemberTableUnread).len(),
            1,
            "{stored:?} -> {damaged:?}"
        );
    }
}

#[test]
fn a_mirrored_component_frame_places_its_occurrence() {
    let mirrored = Component {
        frame: "$BFF,0,0,0,3FF,0,0,0,3FF,0,0,0",
        ..TURNED
    };
    let result = decode(plain(&body(&[mirrored])));
    let [occurrence] = occurrences(&result) else {
        panic!("one occurrence: {:?}", occurrences(&result));
    };
    assert_eq!(
        occurrence.transform.expect("placed").affine_rows(),
        [
            [-1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0]
        ]
    );
}

#[test]
fn a_component_frame_that_is_not_rigid_gives_up_its_occurrence() {
    let flat = Component {
        frame: "$0,0,0,0,3FF,0,0,0,3FF,0,0,0",
        ..TURNED
    };
    let result = decode(plain(&body(&[flat])));
    assert!(occurrences(&result).is_empty());
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == record_unreadable_kind()
            && loss.message.contains("creo:model:occurrence#member-9")));
}

#[test]
fn a_feature_list_without_components_reports_no_assembly_loss() {
    let result = decode(plain(&body(&[])));
    assert!(occurrences(&result).is_empty());
    assert!(result
        .report()
        .losses
        .iter()
        .all(|loss| !loss.code.local_code().starts_with("assembly.")));
}
