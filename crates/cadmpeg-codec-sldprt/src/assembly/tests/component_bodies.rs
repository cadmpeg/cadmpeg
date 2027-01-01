// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::codec::{Codec as _, DecodeOptions, DecodeResult};
use cadmpeg_ir::design::selection::{OccurrencePath, PathStep, StepRef};
use cadmpeg_ir::ids::{BodyId, OccurrenceId};
use cadmpeg_ir::products::ProductDefinition;

use super::{reference, tree_with, IDENTITY, SHIFTED_X, SHIFTED_X_10};
use crate::loss::SldprtLossCode;
use crate::test_support::container::{make_block, outer_header, sldprt_with_body};
use crate::test_support::parasolid::{
    parasolid_with_body, tilted_triangle_body, triangle_body, BODY_SCHEMA, PARTITION_DESCRIPTION,
};

const FIRST: &str = "Config-0_caBodyPartition_00000000000000a1";
const SECOND: &str = "Config-0_caBodyPartition_00000000000000b2";
const OTHER_CONFIGURATION: &str = "Config-1_caBodyPartition_00000000000000c3";

fn element(path: &str, names: &[&str]) -> String {
    let names = names
        .iter()
        .flat_map(|name| ["[", *name, "]"])
        .collect::<String>();
    format!(
        r#"<swUserComponent swReference="{path}" swBodyStreamNames="{names}" swBodyXform="{SHIFTED_X_10}" swValue="7"/>"#
    )
}

fn listed(elements: &[String]) -> String {
    format!(
        "<swUserComponentList>{}</swUserComponentList>",
        elements.concat()
    )
}

/// A root model that places two instances of one part.
fn two_pins(elements: &[String]) -> String {
    let references = [
        reference("4", "8", IDENTITY),
        reference("7", "8", SHIFTED_X),
        listed(elements),
    ];
    tree_with(&references.concat(), "")
}

/// A root model that places a sub-assembly twice, with one part in it.
fn nested_pin(elements: &[String]) -> String {
    let sub = |id: &str, number: &str| {
        format!(
            r#"<swReference id="{id}" swName="Sub" swReferenceNumber="{number}" swModelRef="5" swTransform="{IDENTITY}"/>"#
        )
    };
    let references = [sub("20", "1"), sub("21", "2"), listed(elements)];
    let model = format!(
        r#"<swModel id="5" swFileRef="6">{}</swModel>"#,
        reference("14", "8", SHIFTED_X)
    );
    tree_with(&references.concat(), &model)
}

fn partition(body: &[u8]) -> Vec<u8> {
    parasolid_with_body(PARTITION_DESCRIPTION, BODY_SCHEMA, body)
}

fn decode(tree: &str, sections: &[(&str, Vec<u8>)]) -> DecodeResult {
    decode_beside(tree, sections, &[])
}

/// Decodes a document with the `Attachments` sections `sections` and the
/// sections `others`, whose names hold their folders.
fn decode_beside(
    tree: &str,
    sections: &[(&str, Vec<u8>)],
    others: &[(&str, Vec<u8>)],
) -> DecodeResult {
    let mut source = outer_header();
    source.extend(make_block(
        0x42,
        "swXmlContents/COMPINSTANCETREE",
        tree.as_bytes(),
    ));
    for (name, payload) in sections {
        source.extend(make_block(0x20, &format!("Attachments/{name}"), payload));
    }
    for (name, payload) in others {
        source.extend(make_block(0x20, name, payload));
    }
    let decoded = crate::SldprtCodec
        .decode(&mut std::io::Cursor::new(source), &DecodeOptions::default())
        .expect("decode");
    let validation =
        cadmpeg_check::validate::validate_neutral(decoded.ir()).expect("validate the model");
    assert!(validation.is_ok(), "{:#?}", validation.findings);
    decoded
}

fn root(decoded: &DecodeResult) -> &ProductDefinition {
    decoded
        .ir()
        .model
        .product_definitions
        .iter()
        .find(|definition| definition.is_root())
        .expect("a root definition")
}

fn path(occurrences: &[&str]) -> OccurrencePath {
    let steps = occurrences.iter().map(|id| {
        PathStep::new(StepRef::Occurrence(
            OccurrenceId::mint(format!("sldprt:assembly:occurrence#{id}")).expect("an identity"),
        ))
    });
    OccurrencePath(steps.collect())
}

fn stated(decoded: &DecodeResult) -> Vec<(OccurrencePath, Vec<BodyId>)> {
    root(decoded)
        .instance_bodies
        .iter()
        .map(|entry| (entry.occurrence.clone(), entry.bodies.clone()))
        .collect()
}

fn body_ids(decoded: &DecodeResult) -> Vec<BodyId> {
    let bodies = &decoded.ir().geometry.bodies;
    bodies.iter().map(|body| body.id.clone()).collect()
}

fn has(decoded: &DecodeResult, code: SldprtLossCode) -> bool {
    let kind = code.kind();
    let losses = &decoded.report().losses;
    losses.iter().any(|loss| loss.code == kind)
}

#[track_caller]
fn assert_left_out(decoded: &DecodeResult) {
    assert!(stated(decoded).is_empty());
    assert!(body_ids(decoded).is_empty());
    assert!(root(decoded).bodies.is_empty());
    assert!(has(decoded, SldprtLossCode::AssemblyCutComponentsNotPlaced));
}

#[test]
fn a_cut_part_shows_the_bodies_of_its_section_and_the_root_owns_none() {
    let tree = tree_with(
        &[
            reference("4", "8", IDENTITY),
            listed(&[element("Pin-4@Default", &[FIRST])]),
        ]
        .concat(),
        "",
    );
    let decoded = decode(&tree, &[(FIRST, partition(&triangle_body()))]);
    let bodies = body_ids(&decoded);
    assert_eq!(bodies.len(), 1);
    assert_eq!(stated(&decoded), [(path(&["4"]), bodies)]);
    assert!(root(&decoded).bodies.is_empty());
    assert!(has(
        &decoded,
        SldprtLossCode::AssemblyComponentSurfaceBodiesUnstated
    ));
    assert!(!has(
        &decoded,
        SldprtLossCode::AssemblyCutComponentsNotPlaced
    ));
}

#[test]
fn the_other_instance_of_a_cut_part_keeps_the_bodies_of_the_part() {
    let tree = two_pins(&[element("Pin-7@Default", &[FIRST])]);
    let decoded = decode(&tree, &[(FIRST, partition(&triangle_body()))]);
    assert_eq!(stated(&decoded), [(path(&["7"]), body_ids(&decoded))]);
}

#[test]
fn two_cut_instances_of_one_part_show_their_own_bodies() {
    let tree = two_pins(&[
        element("Pin-7@Default", &[SECOND]),
        element("Pin-4@Default", &[FIRST]),
    ]);
    let decoded = decode(
        &tree,
        &[
            (FIRST, partition(&triangle_body())),
            (SECOND, partition(&tilted_triangle_body())),
        ],
    );
    let stated = stated(&decoded);
    let [(first, first_bodies), (second, second_bodies)] = stated.as_slice() else {
        panic!("two changed components")
    };
    assert_eq!([first, second], [&path(&["4"]), &path(&["7"])]);
    assert_eq!([first_bodies.len(), second_bodies.len()], [1, 1]);
    assert_ne!(first_bodies, second_bodies);
    assert_eq!(body_ids(&decoded).len(), 2);
}

#[test]
fn a_cut_part_in_one_of_two_equal_sub_assemblies_is_named_by_its_full_path() {
    let tree = nested_pin(&[element("Sub-2@Default/Pin-14@Sub", &[FIRST])]);
    let decoded = decode(&tree, &[(FIRST, partition(&triangle_body()))]);
    assert_eq!(
        stated(&decoded),
        [(path(&["21", "14"]), body_ids(&decoded))]
    );
}

#[test]
fn an_element_whose_section_the_document_does_not_hold_is_no_loss() {
    let tree = two_pins(&[
        element("Pin-4@Default", &[FIRST]),
        element("Pin-7@Default", &[SECOND]),
    ]);
    let decoded = decode(&tree, &[(FIRST, partition(&triangle_body()))]);
    assert_eq!(stated(&decoded), [(path(&["4"]), body_ids(&decoded))]);
    assert!(!has(
        &decoded,
        SldprtLossCode::AssemblyCutComponentsNotPlaced
    ));
    let without = decode(&tree, &[]);
    assert!(stated(&without).is_empty());
    assert!(!has(
        &without,
        SldprtLossCode::AssemblyCutComponentsNotPlaced
    ));
}

#[test]
fn a_section_that_no_element_names_is_left_out() {
    let tree = two_pins(&[element("Pin-4@Default", &[SECOND])]);
    assert_left_out(&decode(&tree, &[(FIRST, partition(&triangle_body()))]));
}

#[test]
fn a_section_of_an_inactive_configuration_is_left_out_as_a_configuration() {
    let tree = two_pins(&[element("Pin-4@Default", &[FIRST])]);
    let decoded = decode(
        &tree,
        &[
            (FIRST, partition(&triangle_body())),
            (OTHER_CONFIGURATION, partition(&tilted_triangle_body())),
        ],
    );
    let bodies = body_ids(&decoded);
    assert_eq!(bodies.len(), 1);
    assert_eq!(stated(&decoded), [(path(&["4"]), bodies)]);
    assert!(has(
        &decoded,
        SldprtLossCode::AssemblyConfigurationsNotTransferred
    ));
    assert!(!has(
        &decoded,
        SldprtLossCode::AssemblyCutComponentsNotPlaced
    ));
}

#[test]
fn a_path_that_does_not_lead_to_one_placed_part_is_not_guessed() {
    for component in ["Pin-9@Default", "Pin-4", "Pin-4@Default/Pin-4@Default", ""] {
        assert_left_out(&decode(
            &two_pins(&[element(component, &[FIRST])]),
            &[(FIRST, partition(&triangle_body()))],
        ));
    }
    assert_left_out(&decode(
        &nested_pin(&[element("Sub-1@Default", &[FIRST])]),
        &[(FIRST, partition(&triangle_body()))],
    ));
}

#[test]
fn a_section_that_two_elements_name_is_left_out() {
    let tree = two_pins(&[
        element("Pin-4@Default", &[FIRST]),
        element("Pin-7@Default", &[FIRST]),
    ]);
    assert_left_out(&decode(&tree, &[(FIRST, partition(&triangle_body()))]));
}

#[test]
fn two_sections_of_one_component_are_left_out() {
    let sections = [
        (FIRST, partition(&triangle_body())),
        (SECOND, partition(&tilted_triangle_body())),
    ];
    for elements in [
        vec![element("Pin-4@Default", &[FIRST, SECOND])],
        vec![
            element("Pin-4@Default", &[FIRST]),
            element("Pin-4@Default", &[SECOND]),
        ],
    ] {
        assert_left_out(&decode(&two_pins(&elements), &sections));
    }
}

#[test]
fn a_component_that_names_a_section_in_another_form_is_left_out() {
    let sections = [(FIRST, partition(&triangle_body()))];
    for elements in [
        vec![element("Pin-4@Default", &[FIRST, "Config-0_Other"])],
        vec![
            element("Pin-4@Default", &[FIRST]),
            element("Pin-4@Default", &["Config-0_Other"]),
        ],
    ] {
        assert_left_out(&decode(&two_pins(&elements), &sections));
    }
    // The other instance is not concerned.
    let elements = [
        element("Pin-4@Default", &[FIRST]),
        element("Pin-7@Default", &["Config-0_Other"]),
    ];
    let decoded = decode(&two_pins(&elements), &sections);
    assert_eq!(stated(&decoded), [(path(&["4"]), body_ids(&decoded))]);
    assert_eq!(body_ids(&decoded).len(), 1);
}

#[test]
fn sections_that_share_a_name_are_left_out_where_their_contents_differ() {
    let tree = two_pins(&[element("Pin-4@Default", &[FIRST])]);
    let same = decode(
        &tree,
        &[
            (FIRST, partition(&triangle_body())),
            (FIRST, partition(&triangle_body())),
        ],
    );
    assert_eq!(stated(&same), [(path(&["4"]), body_ids(&same))]);
    assert_eq!(body_ids(&same).len(), 1);
    assert_left_out(&decode(
        &tree,
        &[
            (FIRST, partition(&triangle_body())),
            (FIRST, partition(&tilted_triangle_body())),
        ],
    ));
}

#[test]
fn a_section_without_a_decoded_body_leaves_the_component_its_part() {
    let tree = two_pins(&[element("Pin-4@Default", &[FIRST])]);
    assert_left_out(&decode(&tree, &[(FIRST, b"no stream".to_vec())]));
}

#[test]
fn a_document_that_places_no_component_leaves_the_sections_out() {
    let tree = tree_with(&listed(&[element("Pin-4@Default", &[FIRST])]), "");
    assert_left_out(&decode(&tree, &[(FIRST, partition(&triangle_body()))]));
}

#[test]
fn a_section_of_another_name_form_is_reported_beside_a_joined_one() {
    let tree = two_pins(&[element("Pin-4@Default", &[FIRST])]);
    let sections = [
        (FIRST, partition(&triangle_body())),
        (
            "Config-0_caBodyPartition_1",
            partition(&tilted_triangle_body()),
        ),
    ];
    let decoded = decode(&tree, &sections);
    assert_eq!(stated(&decoded), [(path(&["4"]), body_ids(&decoded))]);
    assert_eq!(body_ids(&decoded).len(), 1);
    assert!(has(
        &decoded,
        SldprtLossCode::AssemblyCutComponentsNotPlaced
    ));
}

#[test]
fn a_component_whose_other_section_is_left_out_keeps_the_bodies_of_its_part() {
    let tree = two_pins(&[element("Pin-4@Default", &[FIRST, SECOND])]);
    assert_left_out(&decode(
        &tree,
        &[
            (FIRST, partition(&triangle_body())),
            (FIRST, partition(&tilted_triangle_body())),
            (SECOND, partition(&triangle_body())),
        ],
    ));
    let tree = two_pins(&[
        element("Pin-4@Default", &[FIRST, SECOND]),
        element("Pin-7@Default", &[FIRST]),
    ]);
    assert_left_out(&decode(
        &tree,
        &[
            (FIRST, partition(&triangle_body())),
            (SECOND, partition(&tilted_triangle_body())),
        ],
    ));
}

#[test]
fn a_component_that_names_a_second_section_the_document_does_not_hold_is_left_out() {
    let tree = two_pins(&[element("Pin-4@Default", &[FIRST, SECOND])]);
    assert_left_out(&decode(&tree, &[(SECOND, partition(&triangle_body()))]));
}

#[test]
fn a_component_whose_only_section_the_document_does_not_hold_is_unchanged() {
    let tree = two_pins(&[
        element("Pin-4@Default", &[FIRST]),
        element("Pin-7@Default", &[SECOND]),
    ]);
    let decoded = decode(&tree, &[(FIRST, partition(&triangle_body()))]);
    assert_eq!(stated(&decoded), [(path(&["4"]), body_ids(&decoded))]);
    assert!(!has(
        &decoded,
        SldprtLossCode::AssemblyCutComponentsNotPlaced
    ));
}

#[test]
fn a_component_that_places_an_assembly_file_is_not_a_part() {
    let models =
        r#"<swFile id="14" swPath="C:\work\Kit.SLDASM"/><swModel id="13" swFileRef="14"/>"#;
    let references = [
        reference("4", "13", IDENTITY),
        listed(&[element("Pin-4@Default", &[FIRST])]),
    ];
    assert_left_out(&decode(
        &tree_with(&references.concat(), models),
        &[(FIRST, partition(&triangle_body()))],
    ));
}

#[test]
fn a_body_of_the_document_stays_with_the_root_beside_a_changed_component() {
    let tree = two_pins(&[element("Pin-4@Default", &[FIRST])]);
    let decoded = decode_beside(
        &tree,
        &[(FIRST, partition(&tilted_triangle_body()))],
        &[("Contents/Config-0-Partition", partition(&triangle_body()))],
    );
    let own = &root(&decoded).bodies;
    let stated = stated(&decoded);
    let [(component, changed)] = stated.as_slice() else {
        panic!("one changed component")
    };
    assert_eq!(*component, path(&["4"]));
    assert_eq!([own.len(), changed.len()], [1, 1]);
    assert_ne!(own, changed);
    assert_eq!(body_ids(&decoded).len(), 2);
}

#[test]
fn a_changed_virtual_component_keeps_the_bodies_of_its_document_in_its_definition() {
    let references = [
        format!(
            r#"<swReference id="11" swName="Box^Top" swReferenceNumber="1" swModelRef="13" swIsVirtualComponent="YES" swTransform="{IDENTITY}"/>"#
        ),
        listed(&[element("Box^Top-1@Default", &[FIRST])]),
    ];
    let decoded = decode_beside(
        &tree_with(&references.concat(), r#"<swModel id="13"/>"#),
        &[(FIRST, partition(&tilted_triangle_body()))],
        &[("VirtualComp/Box-sldprt", sldprt_with_body(&triangle_body()))],
    );
    let definitions = &decoded.ir().model.product_definitions;
    let part = definitions
        .iter()
        .find(|definition| definition.id.as_str() == "sldprt:assembly:model#13")
        .expect("the virtual part");
    let stated = stated(&decoded);
    let [(component, changed)] = stated.as_slice() else {
        panic!("one changed component")
    };
    assert_eq!(*component, path(&["11"]));
    assert_eq!([part.bodies.len(), changed.len()], [1, 1]);
    assert_ne!(part.bodies, *changed);
    assert!(root(&decoded).bodies.is_empty());
}

#[test]
fn the_manifest_tells_which_configuration_is_active() {
    const MANIFEST: &[u8] = br#"<?xml version="1.0"?><swSolidWorks xmlns="http://www.solidworks.com/sw2003/schema"><swModel id="model-0" swConfigurationName="First" swConfigurationId="0"/><swModel id="model-1" swConfigurationName="Second" swConfigurationId="1"/><swConfigurationList><swConfiguration swName="First" swID="0" swModelRef="model-0" swMostRecentConfiguration="NO" swConfigurationNeedsUpdate="NO"/><swConfiguration swName="Second" swID="1" swModelRef="model-1" swMostRecentConfiguration="YES" swConfigurationNeedsUpdate="NO"/></swConfigurationList></swSolidWorks>"#;
    let tree = two_pins(&[
        element("Pin-4@Default", &[FIRST]),
        element("Pin-7@Default", &[OTHER_CONFIGURATION]),
    ]);
    let sections = [
        (FIRST, partition(&triangle_body())),
        (OTHER_CONFIGURATION, partition(&tilted_triangle_body())),
    ];
    let decoded = decode_beside(
        &tree,
        &sections,
        &[("Contents/Features", MANIFEST.to_vec())],
    );
    assert_eq!(stated(&decoded), [(path(&["7"]), body_ids(&decoded))]);
    assert_eq!(body_ids(&decoded).len(), 1);
    assert!(has(
        &decoded,
        SldprtLossCode::AssemblyConfigurationsNotTransferred
    ));
    // Without the manifest, the list names two configurations.
    assert_left_out(&decode(&tree, &sections));
}

#[test]
fn a_mate_list_does_not_tell_which_configuration_the_components_name() {
    let tree = two_pins(&[element("Pin-4@Default", &[OTHER_CONFIGURATION])]);
    let decoded = decode_beside(
        &tree,
        &[(OTHER_CONFIGURATION, partition(&triangle_body()))],
        &[("Contents/Config-0-MatesList", b"moMateGroup_c".to_vec())],
    );
    assert_eq!(stated(&decoded), [(path(&["4"]), body_ids(&decoded))]);
    assert_eq!(body_ids(&decoded).len(), 1);
}
