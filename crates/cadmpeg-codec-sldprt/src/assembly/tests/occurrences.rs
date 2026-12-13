// SPDX-License-Identifier: Apache-2.0

use super::{
    assert_structure_given_up, charges, codes, ctx, is_local, occurrence, owned, placed, prototype,
    reference, tree, tree_with, unresolved, IDENTITY,
};
use crate::assembly::{placement, project};
use crate::loss::SldprtLossCode;
use cadmpeg_ir::products::{ExternalDocument, Storage};

#[test]
fn a_sub_assembly_placed_twice_states_its_children_once() {
    let projection = project(&ctx(), &tree()).expect("project");
    let ids: Vec<&str> = projection
        .occurrences()
        .iter()
        .map(|occurrence| occurrence.id.as_str())
        .collect();
    assert_eq!(
        ids,
        [
            "sldprt:assembly:occurrence#4",
            "sldprt:assembly:occurrence#14",
            "sldprt:assembly:occurrence#7",
            "sldprt:assembly:occurrence#10",
            "sldprt:assembly:occurrence#11",
        ]
    );
    let definitions = projection.definitions();
    assert_eq!(definitions[0].id.as_str(), "sldprt:assembly:model#2");
    assert!(definitions[0].is_root());
    assert_eq!(definitions[1].id.as_str(), "sldprt:assembly:model#5");
    assert_eq!(definitions[1].source_name.as_deref(), Some("Sub"));
    // The pin's document and the virtual part are not read.
    assert_eq!(definitions.len(), 4);
    assert!(
        definitions[2..]
            .iter()
            .all(|row| !is_local(row)
                || row.unstated == Some(cadmpeg_ir::topology::Unstated::Members))
    );
    assert_eq!(
        owned(&projection, "sldprt:assembly:model#2"),
        [
            "sldprt:assembly:occurrence#4",
            "sldprt:assembly:occurrence#7",
            "sldprt:assembly:occurrence#10",
            "sldprt:assembly:occurrence#11",
        ]
    );
    assert_eq!(
        owned(&projection, "sldprt:assembly:model#5"),
        ["sldprt:assembly:occurrence#14"]
    );
    let nested = occurrence(&projection, "sldprt:assembly:occurrence#14");
    assert_eq!(nested.name.as_deref(), Some("Pin-1"));
}

#[test]
fn a_leaf_part_is_an_external_document_in_its_configuration() {
    let projection = project(&ctx(), &tree()).expect("project");
    assert_eq!(
        prototype(&projection, "sldprt:assembly:occurrence#14").storage,
        Storage::External(ExternalDocument::path(r"C:\work\Pin.SLDPRT").with_object("Long"))
    );
}

#[test]
fn a_suppressed_instance_is_kept_with_its_placement_and_state() {
    let projection = project(&ctx(), &tree()).expect("project");
    let suppressed = occurrence(&projection, "sldprt:assembly:occurrence#10");
    assert_eq!(suppressed.suppressed, Some(true));
    assert_eq!(suppressed.name.as_deref(), Some("Pin-2"));
    assert_eq!(suppressed.transform, placement(IDENTITY));
    assert_eq!(
        prototype(&projection, "sldprt:assembly:occurrence#10").storage,
        Storage::External(ExternalDocument::path(r"C:\work\Pin.SLDPRT").with_object("Long"))
    );
    assert_eq!(
        occurrence(&projection, "sldprt:assembly:occurrence#4").suppressed,
        Some(false)
    );
}

#[test]
fn a_sub_assembly_suppressed_everywhere_keeps_its_instances() {
    let text = tree()
        .replace(
            r#"swName="Sub" swReferenceNumber="1" swModelRef="5" swSuppressed="NO""#,
            r#"swName="Sub" swReferenceNumber="1" swModelRef="5" swSuppressed="YES""#,
        )
        .replace(
            r#"swName="Sub" swReferenceNumber="2" swModelRef="5" swSuppressed="NO""#,
            r#"swName="Sub" swReferenceNumber="2" swModelRef="5" swSuppressed="YES""#,
        );
    let projection = project(&ctx(), &text).expect("project");
    for id in [
        "sldprt:assembly:occurrence#4",
        "sldprt:assembly:occurrence#7",
    ] {
        assert_eq!(occurrence(&projection, id).suppressed, Some(true));
        assert_eq!(
            occurrence(&projection, id).prototype.as_str(),
            "sldprt:assembly:model#5"
        );
    }
    assert_eq!(
        owned(&projection, "sldprt:assembly:model#5"),
        ["sldprt:assembly:occurrence#14"]
    );
    // The instance inside keeps the state the tree gives it; its parent
    // holds it out of the product.
    assert_eq!(
        occurrence(&projection, "sldprt:assembly:occurrence#14").suppressed,
        Some(false)
    );
}

#[test]
fn virtual_hidden_and_inactive_states_are_reported() {
    let projection = project(&ctx(), &tree()).expect("project");
    assert!(projection
        .occurrences()
        .iter()
        .all(|occurrence| occurrence.id.as_str() != "sldprt:assembly:occurrence#16"));
    let virtual_part = occurrence(&projection, "sldprt:assembly:occurrence#11");
    assert_eq!(
        prototype(&projection, "sldprt:assembly:occurrence#11").storage,
        unresolved()
    );
    assert_eq!(
        prototype(&projection, "sldprt:assembly:occurrence#11").unstated,
        Some(cadmpeg_ir::topology::Unstated::Members)
    );
    assert_eq!(virtual_part.visible, Some(false));
    let mut expected = vec![
        SldprtLossCode::AssemblyConfigurationsNotTransferred,
        SldprtLossCode::AssemblyDocumentLinkNative,
        SldprtLossCode::AssemblyComponentsExternal,
        SldprtLossCode::AssemblyVirtualComponentsNotTransferred,
    ]
    .into_iter()
    .map(|code| code.kind().local_code().to_string())
    .collect::<Vec<_>>();
    let mut found = codes(&projection);
    expected.sort();
    found.sort();
    assert_eq!(found, expected);
}

#[test]
fn an_instance_keeps_its_bill_of_materials_exclusion_and_visibility() {
    let stated = |id: &str, exclusion: &str| {
        format!(
            r#"<swReference id="{id}" swName="Pin" swReferenceNumber="{id}" swModelRef="8" swHidden="NO"{exclusion} swTransform="{IDENTITY}"/>"#
        )
    };
    let references = [
        stated("4", r#" swExcludeFromBOM="YES""#),
        stated("5", r#" swExcludeFromBOM="NO""#),
        stated("7", ""),
    ]
    .concat();
    let projection = project(&ctx(), &tree_with(&references, "")).expect("project");
    for (id, excluded) in [("4", Some(true)), ("5", Some(false)), ("7", None)] {
        let placed = occurrence(&projection, &format!("sldprt:assembly:occurrence#{id}"));
        assert_eq!(placed.excluded_from_bom, excluded, "instance {id}");
        assert_eq!(placed.visible, Some(true), "instance {id}");
    }
}

#[test]
fn a_tree_without_one_active_configuration_transfers_nothing() {
    let text = tree().replace(
        r#"swMostRecentConfiguration="YES""#,
        r#"swMostRecentConfiguration="NO""#,
    );
    let projection = project(&ctx(), &text).expect("project");
    assert!(projection.occurrences().is_empty());
    assert_eq!(
        codes(&projection),
        [cadmpeg_ir::unknown::part::record_undecoded_kind()
            .local_code()
            .to_string()]
    );
}

#[test]
fn a_reference_to_an_undefined_model_is_omitted_and_reported() {
    let text = tree().replace(r#"swModelRef="5" swSuppressed="NO" swHidden="NO" swIsVirtualComponent="NO" swTransform="0 1"#, r#"swModelRef="99" swSuppressed="NO" swHidden="NO" swIsVirtualComponent="NO" swTransform="0 1"#);
    let projection = project(&ctx(), &text).expect("project");
    assert!(projection
        .occurrences()
        .iter()
        .all(|occurrence| !occurrence.id.as_str().ends_with("#7")));
    assert!(codes(&projection).contains(
        &cadmpeg_ir::unknown::part::record_unreadable_kind()
            .local_code()
            .to_string()
    ));
}

#[test]
fn an_invalid_or_repeated_reference_is_omitted_and_reported() {
    let references = [
        reference("4", "8", IDENTITY),
        reference("4", "8", IDENTITY),
        reference("5", "8", "1 0 0"),
        reference("6", "8", "2 0 0 0 0 1 0 0 0 0 1 0 0 0 0 1"),
        reference("a b", "8", IDENTITY),
        r#"<swReference swName="Pin" swModelRef="8"/>"#.to_owned(),
    ]
    .concat();
    let projection = project(&ctx(), &tree_with(&references, "")).expect("project");
    assert_eq!(projection.occurrences().len(), 1);
    for id in [
        "sldprt:assembly:occurrence#5",
        "sldprt:assembly:occurrence#6",
    ] {
        assert_eq!(charges(&projection, id).len(), 1, "{id}");
    }
    let unresolved = projection
        .losses()
        .iter()
        .filter(|loss| loss.code == SldprtLossCode::AssemblyPlacementUnresolved.kind())
        .map(|loss| loss.message.as_str())
        .collect::<Vec<_>>();
    assert!(unresolved
        .iter()
        .any(|message| message.starts_with("2 component instance(s) have no valid identity")));
    assert!(unresolved
        .iter()
        .any(|message| message.starts_with("1 component instance(s) repeat")));
}

#[test]
fn a_reference_cycle_is_omitted_and_reported() {
    let models = format!(
        r#"<swModel id="5" swFileRef="6">{}</swModel>"#,
        reference("7", "5", IDENTITY)
    );
    let projection =
        project(&ctx(), &tree_with(&reference("4", "5", IDENTITY), &models)).expect("project");
    assert_eq!(projection.occurrences().len(), 1);
    assert!(codes(&projection).contains(
        &cadmpeg_ir::unknown::part::record_unreadable_kind()
            .local_code()
            .to_string()
    ));
}

#[test]
fn a_deep_sub_assembly_chain_is_refused_by_the_nesting_limit() {
    let depth = cadmpeg_core::decode::ResourceLimits::service().max_recursion_depth + 1;
    let mut models = String::new();
    for level in 0..depth {
        let next = reference(&format!("r{level}"), &format!("m{}", level + 1), IDENTITY);
        std::fmt::Write::write_fmt(
            &mut models,
            format_args!(r#"<swModel id="m{level}" swFileRef="6">{next}</swModel>"#),
        )
        .expect("write to a string");
    }
    let text = tree_with(&reference("r", "m0", IDENTITY), &models);
    let error = project(&ctx(), &text).expect_err("the nesting limit refuses the chain");
    assert!(matches!(error, cadmpeg_core::CodecError::ResourceLimit(_)));
}

#[test]
fn an_assembly_document_type_without_instances_is_a_local_definition() {
    let models = r#"<swModel id="5" swFileRef="6"/>"#;
    let projection =
        project(&ctx(), &tree_with(&reference("4", "5", IDENTITY), models)).expect("project");
    assert!(is_local(prototype(
        &projection,
        "sldprt:assembly:occurrence#4"
    )));
}

#[test]
fn a_model_without_a_document_type_that_places_instances_is_a_sub_assembly() {
    let models = format!(
        r#"<swModel id="5">{}</swModel>"#,
        reference("7", "8", IDENTITY)
    );
    let projection =
        project(&ctx(), &tree_with(&reference("4", "5", IDENTITY), &models)).expect("project");
    assert!(is_local(prototype(
        &projection,
        "sldprt:assembly:occurrence#4"
    )));
}

#[test]
fn a_given_up_occurrence_id_is_not_placed_by_a_later_instance() {
    let references = [reference("4", "8", "1 0 0"), reference("4", "8", IDENTITY)].concat();
    let projection = project(&ctx(), &tree_with(&references, "")).expect("project");
    assert!(!placed(&projection, "sldprt:assembly:occurrence#4"));
    assert_eq!(
        charges(&projection, "sldprt:assembly:occurrence#4").len(),
        1
    );
}

#[test]
fn an_omitted_sub_assembly_instance_keeps_the_instances_its_model_places() {
    let models = format!(
        r#"<swModel id="5" swFileRef="6">{}</swModel>"#,
        reference("7", "8", IDENTITY)
    );
    let projection =
        project(&ctx(), &tree_with(&reference("4", "5", "1 0 0"), &models)).expect("project");
    assert!(!placed(&projection, "sldprt:assembly:occurrence#4"));
    assert_eq!(
        charges(&projection, "sldprt:assembly:occurrence#4").len(),
        1
    );
    assert!(placed(&projection, "sldprt:assembly:occurrence#7"));
    assert_eq!(
        owned(&projection, "sldprt:assembly:model#5"),
        ["sldprt:assembly:occurrence#7"]
    );
}

#[test]
fn an_instance_that_closes_a_cycle_is_given_up_by_its_occurrence_id() {
    let models = format!(
        r#"<swModel id="5" swFileRef="6">{}</swModel>"#,
        reference("7", "5", IDENTITY)
    );
    let projection =
        project(&ctx(), &tree_with(&reference("4", "5", IDENTITY), &models)).expect("project");
    assert!(placed(&projection, "sldprt:assembly:occurrence#4"));
    assert!(!placed(&projection, "sldprt:assembly:occurrence#7"));
    assert_eq!(
        charges(&projection, "sldprt:assembly:occurrence#7").len(),
        1
    );
}

#[test]
fn an_instance_without_an_identity_or_with_a_repeated_one_charges_no_record() {
    let references = [
        reference("4", "8", IDENTITY),
        reference("4", "8", IDENTITY),
        reference("a b", "8", IDENTITY),
        r#"<swReference swName="Pin" swModelRef="8"/>"#.to_owned(),
    ]
    .concat();
    let projection = project(&ctx(), &tree_with(&references, "")).expect("project");
    assert_eq!(projection.occurrences().len(), 1);
    assert!(projection
        .losses()
        .iter()
        .all(|loss| loss.code != cadmpeg_ir::unknown::part::record_unreadable_kind()));
}

#[test]
fn an_active_model_whose_id_is_not_a_decimal_is_given_up_as_unreadable() {
    let text = tree_with("", "")
        .replace(r#"<swModel id="2""#, r#"<swModel id="2#2""#)
        .replace(r#"swModelRef="2""#, r#"swModelRef="2#2""#);
    let projection = project(&ctx(), &text).expect("project");
    assert_structure_given_up(
        &projection,
        "The active configuration's model `2#2` has no valid identity. No occurrence is \
         transferred.",
        &[crate::assembly::TREE_SECTION],
        cadmpeg_ir::unknown::part::Cause::Unreadable,
    );
}
