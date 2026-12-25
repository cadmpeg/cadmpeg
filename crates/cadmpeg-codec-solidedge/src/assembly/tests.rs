// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::products::{Occurrence, ProductDefinition, Storage};
use cadmpeg_ir::topology::Unstated;

use super::link_path;
use crate::layout::file_moniker;
use crate::test_support::decode;
use crate::test_support::{
    assembly_document, assembly_document_unprefixed, assembly_document_with_names,
    assembly_document_with_structure, assembly_document_with_table,
    assembly_document_with_visibility, break_stream, family_document, family_info, link_stream,
    member_table, member_table_of, mirror_document, structure_entry, structure_items,
    structure_node, structure_stream, visibility_stream, words_bytes, MemberSpec, MirrorSpec,
    OccurrenceSpec, RecordSpec, SiteSpec,
};

/// Agreement of a computed millimetre value with the hand-computed one.
const EPS_VALUE: f64 = 1e-9;

const ABSOLUTE: &str = "C:\\x\\a.par";
const RELATIVE: &str = "a.par";

fn codes(result: &DecodeResult) -> Vec<String> {
    result
        .report()
        .losses
        .iter()
        .map(|loss| loss.code.local_code().to_owned())
        .collect()
}

fn count(result: &DecodeResult, code: &str) -> usize {
    codes(result).iter().filter(|found| *found == code).count()
}

fn occurrences(result: &DecodeResult) -> &[Occurrence] {
    &result.ir().model.occurrences
}

fn definition<'a>(result: &'a DecodeResult, occurrence: &Occurrence) -> &'a ProductDefinition {
    result
        .ir()
        .model
        .product_definitions
        .iter()
        .find(|definition| definition.id == occurrence.prototype)
        .unwrap()
}

fn path<'a>(result: &'a DecodeResult, occurrence: &Occurrence) -> Option<&'a str> {
    match &definition(result, occurrence).storage {
        Storage::External(document) => document.path.as_ref().map(NonBlankString::as_str),
        other => panic!("expected an external definition, found {other:?}"),
    }
}

/// A part point `p` mapped by the occurrence's transform as a column vector.
fn place(occurrence: &Occurrence, p: [f64; 3]) -> [f64; 3] {
    let rows = occurrence.transform.unwrap().affine_rows();
    std::array::from_fn(|j| rows[j][0] * p[0] + rows[j][1] * p[1] + rows[j][2] * p[2] + rows[j][3])
}

fn near(found: [f64; 3], want: [f64; 3]) -> bool {
    found
        .iter()
        .zip(want)
        .all(|(a, b)| (a - b).abs() <= EPS_VALUE)
}

const SITE: u32 = 10;

fn site() -> SiteSpec<'static> {
    SiteSpec {
        id: SITE,
        links: Some([ABSOLUTE, RELATIVE]),
        long: [None, None],
    }
}

/// A document with one occurrence, object 20, of the site.
fn single(change: impl FnOnce(&mut OccurrenceSpec)) -> DecodeResult {
    let mut spec = OccurrenceSpec::at_identity(20, SITE);
    change(&mut spec);
    decode(assembly_document(&[20], &[spec], &[site()]))
}

#[test]
fn identity_occurrence_states_its_document() {
    let result = single(|_| {});
    let [occurrence] = occurrences(&result) else {
        panic!("one occurrence")
    };
    assert_eq!(occurrence.suppressed, None);
    assert_eq!(occurrence.visible, None);
    assert!(near(
        place(occurrence, [40.0, 5.0, -3.0]),
        [40.0, 5.0, -3.0]
    ));
    assert_eq!(path(&result, occurrence), Some(ABSOLUTE));
    let root = result
        .ir()
        .model
        .product_definitions
        .iter()
        .find(|definition| definition.is_root())
        .unwrap();
    assert_eq!(root.occurrences.len(), 1);
    assert_eq!(root.occurrences[0], occurrence.id);
    assert_eq!(count(&result, "assembly.visibility-unread"), 1);
    assert_eq!(count(&result, "assembly.occurrence-unread"), 0);
    assert_eq!(count(&result, "assembly.reference-unread"), 0);
    assert_eq!(count(&result, "feature.navigator-absent"), 0);
}

#[test]
fn translation_is_millimetres() {
    let result = single(|spec| spec.translation = [0.01, 0.02, 0.03]);
    let occurrence = &occurrences(&result)[0];
    assert!(near(place(occurrence, [0.0; 3]), [10.0, 20.0, 30.0]));
    assert!(near(place(occurrence, [1.0, 2.0, 3.0]), [11.0, 22.0, 33.0]));
}

#[test]
fn quarter_turn_about_z_maps_x_to_y() {
    let result = single(|spec| spec.rotation = [0.0, 1.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 1.0]);
    let occurrence = &occurrences(&result)[0];
    assert!(near(place(occurrence, [40.0, 0.0, 0.0]), [0.0, 40.0, 0.0]));
    assert!(near(place(occurrence, [0.0, 40.0, 0.0]), [-40.0, 0.0, 0.0]));
    assert!(near(place(occurrence, [0.0, 0.0, 7.0]), [0.0, 0.0, 7.0]));
}

#[test]
fn rotation_and_translation_combine() {
    let result = single(|spec| {
        spec.rotation = [0.0, 1.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 1.0];
        spec.translation = [0.1, 0.0, 0.0];
    });
    let occurrence = &occurrences(&result)[0];
    assert!(near(
        place(occurrence, [40.0, 0.0, 0.0]),
        [100.0, 40.0, 0.0]
    ));
}

#[test]
fn occurrences_of_one_site_share_a_definition() {
    let other = SiteSpec {
        id: 11,
        links: Some(["C:\\x\\b.par", "b.par"]),
        long: [None, None],
    };
    let result = decode(assembly_document(
        &[20, 21, 22],
        &[
            OccurrenceSpec::at_identity(20, SITE),
            OccurrenceSpec::at_identity(21, SITE),
            OccurrenceSpec::at_identity(22, 11),
        ],
        &[site(), other],
    ));
    let found = occurrences(&result);
    assert_eq!(found.len(), 3);
    assert_eq!(found[0].prototype, found[1].prototype);
    assert_ne!(found[0].prototype, found[2].prototype);
    // The root and one external definition per site.
    assert_eq!(result.ir().model.product_definitions.len(), 3);
    assert_eq!(path(&result, &found[2]), Some("C:\\x\\b.par"));
    assert_eq!(count(&result, "assembly.visibility-unread"), 1);
}

#[test]
fn suppressed_bit_is_the_state_word_bit_four() {
    for (state, _) in [(2, false), (6, true), (4, true), (0, false)] {
        let result = single(|spec| spec.state = state);
        assert_eq!(occurrences(&result)[0].suppressed, None);
    }
}

#[test]
fn state_word_states_no_suppression() {
    for state in [2, 4, 6, 0] {
        let result = single(|spec| spec.state = state);
        assert_eq!(occurrences(&result).len(), 1);
        assert_eq!(occurrences(&result)[0].suppressed, None);
    }
}

#[test]
fn a_rotation_within_the_limit_gives_a_rigid_placement() {
    // A made-up rotation with one entry off by `4e-8`.
    let result = single(|spec| {
        spec.rotation = [0.6, 0.8, 0.0, -0.800_000_04, 0.6, 0.0, 0.0, 0.0, 1.0];
    });
    let occurrence = &occurrences(&result)[0];
    assert!(occurrence.transform.unwrap().is_proper_rigid());
    let [x, y, z] = place(occurrence, [10.0, 0.0, 0.0]);
    assert!((x - 6.0).abs() < 1e-6 && (y - 8.0).abs() < 1e-6 && z.abs() < 1e-6);
}

#[test]
fn rotation_that_is_not_orthonormal_states_no_transform() {
    let result = single(|spec| spec.rotation = [2.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]);
    let [occurrence] = occurrences(&result) else {
        panic!("the occurrence stays")
    };
    assert_eq!(occurrence.transform, None);
    assert_eq!(count(&result, "assembly.occurrence-unread"), 1);
}

#[test]
fn reflection_states_no_transform() {
    let result = single(|spec| spec.rotation = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, -1.0]);
    assert_eq!(occurrences(&result)[0].transform, None);
    assert_eq!(count(&result, "assembly.occurrence-unread"), 1);
}

#[test]
fn trailing_word_other_than_one_states_no_transform() {
    let result = single(|spec| spec.unit = 2.0);
    assert_eq!(occurrences(&result)[0].transform, None);
    assert_eq!(count(&result, "assembly.occurrence-unread"), 1);
}

#[test]
fn missing_moniker_keeps_the_occurrence_without_a_path() {
    let bare = SiteSpec {
        id: SITE,
        links: None,
        long: [None, None],
    };
    let result = decode(assembly_document(
        &[20],
        &[OccurrenceSpec::at_identity(20, SITE)],
        &[bare],
    ));
    let [occurrence] = occurrences(&result) else {
        panic!("the occurrence stays")
    };
    assert_eq!(path(&result, occurrence), None);
    let mut definitions = result.ir().model.product_definitions.iter();
    let named = definitions.find(|definition| definition.id == occurrence.prototype);
    assert_eq!(named.unwrap().unstated, Some(Unstated::Members));
    assert!(occurrence.transform.is_some());
    assert_eq!(count(&result, "assembly.reference-unread"), 1);
}

#[test]
fn truncated_occurrence_is_not_transferred() {
    let mut cut = OccurrenceSpec::at_identity(20, SITE);
    cut.keep = Some(100);
    let result = decode(assembly_document(
        &[20, 21],
        &[cut, OccurrenceSpec::at_identity(21, SITE)],
        &[site()],
    ));
    assert_eq!(occurrences(&result).len(), 1);
    assert_eq!(count(&result, "assembly.occurrence-unread"), 1);
    assert_eq!(count(&result, "assembly.visibility-unread"), 1);
}

#[test]
fn unresolved_collection_uses_reference_objects() {
    let result = decode(assembly_document(
        &[22, 99],
        &[
            OccurrenceSpec::at_identity(20, SITE),
            OccurrenceSpec::at_identity(22, SITE),
        ],
        &[site()],
    ));
    assert_eq!(occurrences(&result).len(), 2);
    assert_eq!(occurrences(&result)[0].id, super::occurrence_id(20));
    assert_eq!(occurrences(&result)[1].id, super::occurrence_id(22));
    assert_eq!(count(&result, "assembly.occurrence-order-assumed"), 1);
    assert_eq!(count(&result, "assembly.occurrence-unread"), 0);
}

#[test]
fn collection_entries_state_the_occurrence_names_and_order() {
    let specs = [20, 21, 22].map(|id| OccurrenceSpec::at_identity(id, SITE));
    let listed: [(u32, Option<&[u8]>); 3] =
        [(22, Some(b"a.par:2")), (20, Some(b"a.par:1")), (21, None)];
    for form in [1, 3] {
        let result = decode(assembly_document_with_names(
            form,
            &listed,
            &specs,
            &[site()],
        ));
        let root = result
            .ir()
            .model
            .product_definitions
            .iter()
            .find(|definition| definition.is_root())
            .unwrap();
        let found: Vec<_> = root
            .occurrences
            .iter()
            .map(|id| {
                let occurrence = occurrences(&result)
                    .iter()
                    .find(|occurrence| occurrence.id == *id)
                    .unwrap();
                (id.clone(), occurrence.name.as_deref())
            })
            .collect();
        assert_eq!(
            found,
            [
                (super::occurrence_id(22), Some("a.par:2")),
                (super::occurrence_id(20), Some("a.par:1")),
                (super::occurrence_id(21), None),
            ],
            "form {form}"
        );
        assert_eq!(count(&result, "assembly.occurrence-order-assumed"), 0);
        assert_eq!(count(&result, "assembly.occurrence-name-unread"), 0);
        assert_eq!(count(&result, "assembly.collection-form-assumed"), 0);
    }
}

#[test]
fn an_object_listed_twice_keeps_the_name_of_its_first_entry() {
    let result = decode(assembly_document_with_names(
        3,
        &[(20, Some(b"a.par:1")), (20, Some(b"a.par:2"))],
        &[OccurrenceSpec::at_identity(20, SITE)],
        &[site()],
    ));
    let [occurrence] = occurrences(&result) else {
        panic!("one occurrence")
    };
    assert_eq!(occurrence.name.as_deref(), Some("a.par:1"));
    assert_eq!(count(&result, "assembly.occurrence-unread"), 1);
}

#[test]
fn an_unresolved_entry_keeps_the_names_of_the_other_entries() {
    let result = decode(assembly_document_with_names(
        3,
        &[(20, Some(b"a.par:1")), (99, Some(b"a.par:2"))],
        &[20, 21].map(|id| OccurrenceSpec::at_identity(id, SITE)),
        &[site()],
    ));
    let names: Vec<_> = occurrences(&result)
        .iter()
        .map(|occurrence| occurrence.name.as_deref())
        .collect();
    assert_eq!(names, [Some("a.par:1"), None]);
    assert_eq!(count(&result, "assembly.occurrence-order-assumed"), 1);
}

#[test]
fn an_unknown_collection_form_reads_as_form_three_with_an_assumption() {
    let result = decode(assembly_document_with_names(
        2,
        &[(20, Some(b"a.par:1"))],
        &[OccurrenceSpec::at_identity(20, SITE)],
        &[site()],
    ));
    let [occurrence] = occurrences(&result) else {
        panic!("one occurrence")
    };
    assert_eq!(occurrence.name.as_deref(), Some("a.par:1"));
    assert_eq!(count(&result, "assembly.collection-form-assumed"), 1);
    assert_eq!(count(&result, "assembly.occurrence-order-assumed"), 0);
}

#[test]
fn a_name_that_is_not_ascii_keeps_the_occurrence_without_a_name() {
    let result = decode(assembly_document_with_names(
        3,
        &[(20, Some(b"\xE9.par:1"))],
        &[OccurrenceSpec::at_identity(20, SITE)],
        &[site()],
    ));
    let [occurrence] = occurrences(&result) else {
        panic!("one occurrence")
    };
    assert_eq!(occurrence.name, None);
    assert_eq!(count(&result, "assembly.occurrence-name-unread"), 1);
}

#[test]
fn no_transferred_occurrence_states_no_design_scope() {
    let result = decode(assembly_document(&[99], &[], &[site()]));
    assert!(occurrences(&result).is_empty());
    assert!(result.ir().design.scopes.is_empty());
}

#[test]
fn site_that_is_not_a_site_object_is_not_transferred() {
    // Object 21 is an occurrence, not a site.
    let result = decode(assembly_document(
        &[20, 21],
        &[
            OccurrenceSpec::at_identity(20, 21),
            OccurrenceSpec::at_identity(21, SITE),
        ],
        &[site()],
    ));
    assert_eq!(occurrences(&result).len(), 1);
    assert_eq!(count(&result, "assembly.occurrence-unread"), 1);
}

const SHOWN: u32 = 0x4000_0001;
const HIDDEN: u32 = 0x4000_0003;

/// Two occurrences, objects 20 and 22, with the structure list `structure`.
fn pair(structure: Option<Vec<u8>>) -> DecodeResult {
    decode(assembly_document_with_structure(
        &[20, 22],
        &[
            OccurrenceSpec::at_identity(20, SITE),
            OccurrenceSpec::at_identity(22, SITE),
        ],
        &[site()],
        structure,
    ))
}

#[test]
fn structure_list_states_shown_hidden_and_suppressed() {
    let result = pair(Some(structure_stream(&[(SHOWN, 20), (HIDDEN, 22)])));
    let [first, second] = occurrences(&result) else {
        panic!("two occurrences")
    };
    assert_eq!((first.suppressed, first.visible), (Some(false), Some(true)));
    assert_eq!(
        (second.suppressed, second.visible),
        (Some(false), Some(false))
    );
    assert_eq!(count(&result, "assembly.visibility-unread"), 0);

    let result = pair(Some(structure_stream(&[(SHOWN, 20)])));
    let [first, second] = occurrences(&result) else {
        panic!("two occurrences")
    };
    assert_eq!((first.suppressed, first.visible), (Some(false), Some(true)));
    assert_eq!(second.suppressed, Some(true));
    assert_eq!(second.visible, None);
    assert_eq!(count(&result, "assembly.visibility-unread"), 0);
}

#[test]
fn structure_list_reads_nodes_and_property_lists() {
    // Occurrence 20 is a node of a subassembly with an entry that carries a
    // property list and a nested node; occurrence 22 is an entry that carries one.
    let node = structure_node(
        20,
        None,
        &[
            structure_entry(SHOWN, 7, Some(7)),
            structure_node(9, Some(3), &[structure_entry(SHOWN, 7, Some(2))]),
        ],
    );
    let stream = structure_items(&[node, structure_entry(HIDDEN, 22, Some(5))]);
    let result = pair(Some(stream));
    let [first, second] = occurrences(&result) else {
        panic!("two occurrences")
    };
    // A node states no flags, so it states no display state.
    assert_eq!((first.suppressed, first.visible), (Some(false), None));
    assert_eq!(
        (second.suppressed, second.visible),
        (Some(false), Some(false))
    );
    assert_eq!(count(&result, "assembly.visibility-unread"), 0);
}

#[test]
fn structure_list_with_a_truncated_node_states_nothing() {
    let node = structure_node(20, None, &[structure_entry(SHOWN, 7, Some(7))]);
    let mut stream = structure_items(&[node, structure_entry(SHOWN, 22, None)]);
    stream.truncate(stream.len() - 30);
    let result = pair(Some(stream));
    for occurrence in occurrences(&result) {
        assert_eq!(occurrence.suppressed, None);
    }
    assert_eq!(count(&result, "assembly.visibility-unread"), 1);
    // A member count the stream cannot hold is not read.
    let mut huge = structure_items(&[structure_node(20, None, &[])]);
    let at = huge.len() - 4;
    huge[at..].copy_from_slice(&u32::MAX.to_le_bytes());
    let result = pair(Some(huge));
    assert_eq!(count(&result, "assembly.visibility-unread"), 1);
}

#[test]
fn structure_list_of_the_wrong_length_states_nothing() {
    let mut stream = structure_stream(&[(SHOWN, 20), (SHOWN, 22)]);
    stream.pop();
    let result = pair(Some(stream));
    for occurrence in occurrences(&result) {
        assert_eq!((occurrence.suppressed, occurrence.visible), (None, None));
    }
    assert_eq!(count(&result, "assembly.visibility-unread"), 1);
}

#[test]
fn structure_list_naming_an_occurrence_twice_states_nothing() {
    let result = pair(Some(structure_stream(&[(SHOWN, 20), (HIDDEN, 20)])));
    for occurrence in occurrences(&result) {
        assert_eq!(occurrence.suppressed, None);
    }
    assert_eq!(count(&result, "assembly.visibility-unread"), 1);
}

#[test]
fn no_occurrence_adds_no_visibility_loss() {
    let result = decode(assembly_document(&[], &[], &[]));
    assert!(occurrences(&result).is_empty());
    assert_eq!(count(&result, "assembly.visibility-unread"), 0);
}

#[test]
fn document_without_a_collection_adds_nothing() {
    let result = decode(mirror_document(&MirrorSpec {
        count: 1,
        seeds: &[10],
        plane: None,
    }));
    assert!(occurrences(&result).is_empty());
    assert!(codes(&result)
        .iter()
        .all(|code| !code.starts_with("assembly.")));
}

fn member<'a>(name: &'a str, listed: &'a [u32], ids: &[u32]) -> MemberSpec<'a> {
    MemberSpec {
        name,
        listed,
        occurrences: ids
            .iter()
            .map(|&id| OccurrenceSpec::at_identity(id, SITE))
            .collect(),
    }
}

fn ids(result: &DecodeResult) -> Vec<String> {
    occurrences(result)
        .iter()
        .map(|occurrence| occurrence.id.to_string())
        .collect()
}

#[test]
fn family_places_the_occurrences_the_active_member_lists() {
    let members = [
        member("alpha", &[20], &[20, 21]),
        member("beta", &[20, 21], &[20]),
    ];
    let result = decode(family_document(
        family_info("alpha"),
        None,
        &members,
        &[site()],
    ));
    assert_eq!(ids(&result), ["solidedge:model:occurrence#20"]);
    assert_eq!(count(&result, "family.member-unread"), 0);
    let result = decode(family_document(
        family_info("BETA"),
        None,
        &members,
        &[site()],
    ));
    assert_eq!(ids(&result), ["solidedge:model:occurrence#20"]);
    let all = [member("alpha", &[20, 21], &[20, 21])];
    let result = decode(family_document(family_info("alpha"), None, &all, &[site()]));
    assert_eq!(occurrences(&result).len(), 2);
}

/// The notes of the occurrences on which the member record and the member
/// storage disagree.
fn mismatches(result: &DecodeResult) -> Vec<String> {
    cadmpeg_test_support::losses::charged_local(
        &result.report().losses,
        "family.occurrence-mismatch",
    )
    .into_iter()
    .map(str::to_owned)
    .collect()
}

#[test]
fn family_record_and_storage_that_agree_add_no_mismatch() {
    let members = [member("alpha", &[20, 21], &[20, 21])];
    let result = decode(family_document(
        family_info("alpha"),
        None,
        &members,
        &[site()],
    ));
    assert!(mismatches(&result).is_empty());
}

#[test]
fn stored_occurrence_the_member_record_does_not_list_is_named() {
    let members = [member("alpha", &[20], &[20, 21])];
    let result = decode(family_document(
        family_info("alpha"),
        None,
        &members,
        &[site()],
    ));
    assert_eq!(ids(&result), ["solidedge:model:occurrence#20"]);
    let notes = mismatches(&result);
    assert_eq!(notes.len(), 1);
    assert!(notes[0].contains("0x15"), "{notes:?}");
}

#[test]
fn listed_occurrence_the_member_storage_does_not_reference_is_named() {
    // The record lists 20 and 21; the storage holds 21 only.
    for (excluded, state) in [(&[20][..], "excludes"), (&[], "places")] {
        let table = member_table_of(&[RecordSpec {
            name: "alpha",
            excluded,
            listed: &[20, 21],
            word: 3,
        }]);
        let members = [member("alpha", &[20, 21], &[21])];
        let result = decode(family_document(
            family_info("alpha"),
            Some(table),
            &members,
            &[site()],
        ));
        assert_eq!(ids(&result), ["solidedge:model:occurrence#21"]);
        let notes = mismatches(&result);
        assert_eq!(notes.len(), 1);
        assert!(
            notes[0].contains("0x14") && notes[0].contains(state),
            "{notes:?}"
        );
    }
}

#[test]
fn family_without_a_member_record_keeps_every_occurrence() {
    let members = [member("alpha", &[20], &[20, 21])];
    let table = member_table(&[("other", &[20])]);
    let result = decode(family_document(
        family_info("alpha"),
        Some(table),
        &members,
        &[site()],
    ));
    assert_eq!(occurrences(&result).len(), 2);
    assert_eq!(count(&result, "family.member-unread"), 1);
}

#[test]
fn unreadable_family_streams_add_a_loss_and_keep_the_decode() {
    let members = [member("alpha", &[20], &[20, 21])];
    for (stream, placed) in [("FamilyInfo", 0), ("Family of Assemblies Members", 2)] {
        let file = family_document(family_info("alpha"), None, &members, &[site()]);
        let result = decode(break_stream(file, stream));
        assert_eq!(occurrences(&result).len(), placed, "{stream}");
        assert_eq!(count(&result, "family.member-unread"), 1, "{stream}");
    }
}

#[test]
fn family_member_whose_cluster_does_not_open_charges_its_sites() {
    let members = [member("alpha", &[20], &[20])];
    let file = family_document(family_info("alpha"), None, &members, &[site()]);
    let result = decode(break_stream(file, "PSMcluster0"));
    assert!(occurrences(&result).is_empty());
    assert_eq!(count(&result, "assembly.occurrence-unread"), 1);
}

#[test]
fn family_name_in_another_case_counts_the_sites_of_its_storage() {
    let members = [member("alpha", &[20], &[20])];
    let file = family_document(family_info("ALPHA"), None, &members, &[site()]);
    let result = decode(break_stream(file, "PSMcluster0"));
    assert_eq!(count(&result, "assembly.occurrence-unread"), 1);
}

#[test]
fn family_naming_no_member_storage_places_nothing() {
    let members = [member("alpha", &[20], &[20])];
    let result = decode(family_document(
        family_info("gone"),
        None,
        &members,
        &[site()],
    ));
    assert!(occurrences(&result).is_empty());
    assert_eq!(count(&result, "family.member-unread"), 1);
}

/// Occurrence identifiers of a family of four, in insertion order.
const FOUR: [u32; 4] = [20, 21, 22, 23];

/// The suppression of each occurrence of a family of four whose second member
/// excludes `excluded`, with the first record's last word `word`.
fn suppression(word: u32, excluded: &[u32]) -> Vec<Option<bool>> {
    let table = member_table_of(&[
        RecordSpec {
            name: "alpha",
            excluded: &[],
            listed: &FOUR,
            word,
        },
        RecordSpec {
            name: "beta",
            excluded,
            listed: &FOUR,
            word: 3,
        },
    ]);
    let members = [member("alpha", &FOUR, &FOUR)];
    let result = decode(family_document(
        family_info("alpha"),
        Some(table),
        &members,
        &[site()],
    ));
    assert_eq!(count(&result, "family.member-unread"), 0);
    occurrences(&result)
        .iter()
        .map(|occurrence| occurrence.suppressed)
        .collect()
}

#[test]
fn family_member_state_suppresses_the_excluded_occurrences_it_keeps() {
    // The family documents hold no structure list, so only an excluded
    // occurrence states its suppression.
    let off = None;
    let on = Some(true);
    // The first member is active: nothing is excluded.
    assert_eq!(suppression(3, &[21]), [off; 4]);
    // The second member is active.
    assert_eq!(suppression(1, &[]), [off; 4]);
    assert_eq!(suppression(1, &[20]), [on, off, off, off]);
    assert_eq!(suppression(1, &[23]), [off, off, off, on]);
    assert_eq!(suppression(1, &[21, 23]), [off, on, off, on]);
}

/// Four occurrences, objects 20 to 23, of the site, with a visibility table
/// that hides `hidden`.
fn four_with_visibility(hidden: &[u32]) -> DecodeResult {
    let specs: Vec<OccurrenceSpec> = (20..24)
        .map(|id| OccurrenceSpec::at_identity(id, SITE))
        .collect();
    decode(assembly_document_with_visibility(
        &[20, 21, 22, 23],
        &specs,
        &[site()],
        hidden,
    ))
}

fn visible_states(result: &DecodeResult) -> Vec<Option<bool>> {
    occurrences(result)
        .iter()
        .map(|occurrence| occurrence.visible)
        .collect()
}

#[test]
fn empty_visibility_table_states_every_occurrence_visible() {
    let result = four_with_visibility(&[]);
    assert_eq!(visible_states(&result), vec![Some(true); 4]);
    assert_eq!(count(&result, "assembly.visibility-unread"), 0);
}

#[test]
fn listed_objects_are_hidden() {
    for hidden in [&[20][..], &[20, 21], &[20, 21, 22], &[21, 23]] {
        let result = four_with_visibility(hidden);
        let want: Vec<Option<bool>> = (20..24).map(|id| Some(!hidden.contains(&id))).collect();
        assert_eq!(visible_states(&result), want);
        assert_eq!(count(&result, "assembly.visibility-unread"), 0);
    }
}

/// Occurrences 20 to 22 of the site with the visibility stream `words`.
fn three_with_visibility_words(words: &[u32]) -> DecodeResult {
    let specs = [20, 21, 22].map(|id| OccurrenceSpec::at_identity(id, SITE));
    decode(assembly_document_with_table(
        &[20, 21, 22],
        &specs,
        &[site()],
        Some(words_bytes(words)),
    ))
}

#[test]
fn a_visibility_record_without_the_hidden_flag_is_a_shown_occurrence() {
    // Two properties, then an entry with one more word, a hidden node with
    // one property and one member, and a hidden entry with two more words.
    let words = [
        2,
        0x9000_0000,
        0,
        0,
        2,
        0x24,
        4,
        1,
        0x25,
        4,
        0,
        3, //
        0x4000_0001,
        0,
        20,
        0x8000_000D, //
        0x9000_0002,
        0,
        21,
        1,
        0x24,
        4,
        1,
        1,
        0x4000_0002,
        0,
        20, //
        0x4008_0003,
        0,
        22,
        0x8000_0074,
        0x8000_0018, //
        0x155,
    ];
    let result = three_with_visibility_words(&words);
    assert_eq!(
        visible_states(&result),
        [Some(true), Some(false), Some(false)]
    );
    assert_eq!(count(&result, "assembly.visibility-unread"), 0);
    assert_eq!(count(&result, "assembly.visibility-form-assumed"), 0);
}

#[test]
fn a_placement_block_of_a_visibility_entry_is_stepped_over() {
    let block = |head: [u32; 2]| {
        let mut words = vec![2, 0x9000_0000, 0, 0, 0, 2, 0x4000_8000, 0, 20];
        words.extend(head);
        words.push(0x79);
        words.extend([0; 32]);
        words.extend([0x4000_0002, 0, 21]);
        three_with_visibility_words(&words)
    };
    let result = block([1, 1]);
    assert_eq!(
        visible_states(&result),
        [Some(true), Some(false), Some(true)]
    );
    let result = block([2, 1]);
    assert_eq!(visible_states(&result), [None; 3]);
    assert_eq!(count(&result, "assembly.visibility-unread"), 1);
}

#[test]
fn the_short_visibility_form_reads_with_an_assumption() {
    let words = [
        1,
        0x8000_0000,
        0,
        3, //
        0x4000_0001,
        20,
        3, //
        0x8000_0000,
        21,
        2,
        0x4000_0002,
        22,
        0x4000_0000,
        9, //
        0x4001_00C2,
        22,
    ];
    let result = three_with_visibility_words(&words);
    assert_eq!(
        visible_states(&result),
        [Some(true), Some(true), Some(false)]
    );
    assert_eq!(count(&result, "assembly.visibility-form-assumed"), 1);
    assert_eq!(count(&result, "assembly.visibility-unread"), 0);
}

#[test]
fn a_visibility_node_past_the_stream_states_no_visibility() {
    for words in [
        &[2, 0x9000_0000, 0, 0, u32::MAX][..],
        &[2, 0x9000_0000, 0, 0, 0, u32::MAX],
        &[2, 0x9000_0000, 0, 0, 0, 1, 0x4000_0001, 0, 20],
        &[2, 0x4000_0000, 0, 0, 0, 0],
        &[1, 0x8000_0000, 0, 1, 0x8000_0000, 20, 1],
    ] {
        let result = three_with_visibility_words(words);
        assert_eq!(visible_states(&result), [None; 3], "{words:x?}");
        assert_eq!(count(&result, "assembly.visibility-unread"), 1);
    }
}

#[test]
fn hidden_object_that_is_no_occurrence_changes_nothing() {
    let result = four_with_visibility(&[99]);
    assert_eq!(visible_states(&result), vec![Some(true); 4]);
}

#[test]
fn absent_visibility_table_states_no_visibility() {
    let result = single(|_| {});
    assert_eq!(occurrences(&result)[0].visible, None);
    assert_eq!(count(&result, "assembly.visibility-unread"), 1);
}

#[test]
fn visibility_table_shorter_than_its_count_states_no_visibility() {
    let mut table = visibility_stream(&[20, 21]);
    table.truncate(table.len() - 4);
    let result = decode(assembly_document_with_table(
        &[20],
        &[OccurrenceSpec::at_identity(20, SITE)],
        &[site()],
        Some(table),
    ));
    assert_eq!(occurrences(&result)[0].visible, None);
    assert_eq!(count(&result, "assembly.visibility-unread"), 1);
}

#[test]
fn visibility_table_without_a_count_states_no_visibility() {
    let result = decode(assembly_document_with_table(
        &[20],
        &[OccurrenceSpec::at_identity(20, SITE)],
        &[site()],
        Some(vec![0; 100]),
    ));
    assert_eq!(occurrences(&result)[0].visible, None);
    assert_eq!(count(&result, "assembly.visibility-unread"), 1);
}

#[test]
fn unicode_extension_states_the_long_path() {
    let long = SiteSpec {
        id: SITE,
        links: Some(["C:\\x\\LONGNA~1.PAR", "LONGNA~1.PAR"]),
        long: [Some("C:\\x\\long name.par"), Some("long name.par")],
    };
    let result = decode(assembly_document(
        &[20],
        &[OccurrenceSpec::at_identity(20, SITE)],
        &[long],
    ));
    let [occurrence] = occurrences(&result) else {
        panic!("one occurrence")
    };
    assert_eq!(path(&result, occurrence), Some("C:\\x\\long name.par"));
}

#[test]
fn moniker_without_extension_keeps_the_ansi_path() {
    let short = SiteSpec {
        id: SITE,
        links: Some(["C:\\x\\SHORT~1.PAR", "SHORT~1.PAR"]),
        long: [None, None],
    };
    let result = decode(assembly_document(
        &[20],
        &[OccurrenceSpec::at_identity(20, SITE)],
        &[short],
    ));
    let [occurrence] = occurrences(&result) else {
        panic!("one occurrence")
    };
    assert_eq!(path(&result, occurrence), Some("C:\\x\\SHORT~1.PAR"));
}

#[test]
fn relative_moniker_states_its_long_path() {
    let mut bytes = link_stream(
        ["C:\\x\\LONGNA~1.PAR", "LONGNA~1.PAR"],
        [Some("C:\\x\\long name.par"), Some("long name.par")],
    );
    // An absolute moniker that does not read leaves the relative one.
    bytes[12 + file_moniker::UP_LEVEL] = 7;
    assert_eq!(
        link_path(&bytes).map(|found| (found.path.as_str().to_owned(), found.short_assumed)),
        Some(("long name.par".to_owned(), false))
    );
}

#[test]
fn a_path_count_past_the_stream_reads_no_path() {
    // A moniker extension that claims a 2 GiB path in a 32-byte stream.
    use crate::layout::file_moniker_extension;
    let count: u32 = 0x8000_0000;
    let mut bytes = 0xDEAD_u16.to_le_bytes().to_vec();
    bytes.resize(2 + file_moniker_extension::LEN, 0);
    let base = 2;
    bytes[base + file_moniker_extension::SIZE..][..4].copy_from_slice(&(count + 6).to_le_bytes());
    bytes[base + file_moniker_extension::PATH_BYTES..][..4].copy_from_slice(&count.to_le_bytes());
    assert!(super::unicode_path(&bytes, 0).is_none());
}

#[test]
fn mirrored_occurrences_keep_proper_placements_about_each_axis() {
    let rotations = [
        [-0.6, 0.8, 0.0, 0.8, 0.6, 0.0, 0.0, 0.0, -1.0],
        [0.6, -0.8, 0.0, -0.8, -0.6, 0.0, 0.0, 0.0, -1.0],
        [0.6, 0.8, 0.0, -0.8, 0.6, 0.0, 0.0, 0.0, 1.0],
    ];
    let expected = [[-4.2, 11.6, 4.0], [4.2, -11.6, 4.0], [4.2, 11.6, -4.0]];
    for (axis, rotation) in rotations.into_iter().enumerate() {
        let result = single(|spec| {
            spec.rotation = rotation;
            spec.translation = [0.004, 0.008, 0.009];
            spec.translation[axis] = -spec.translation[axis];
        });
        let [occurrence] = occurrences(&result) else {
            panic!("one occurrence")
        };
        assert!(near(place(occurrence, [3.0, 2.0, 5.0]), expected[axis]));
        assert_eq!(count(&result, "assembly.occurrence-unread"), 0);
        assert_eq!(path(&result, occurrence), Some(ABSOLUTE));
    }
}

#[test]
fn sites_without_declared_occurrences_charge_a_warning() {
    let result = decode(assembly_document(&[], &[], &[site()]));
    assert!(occurrences(&result).is_empty());
    let losses: Vec<_> = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code.local_code() == "assembly.occurrence-unread")
        .collect();
    assert_eq!(losses.len(), 1);
    assert_eq!(losses[0].severity, cadmpeg_ir::report::Severity::Warning);
    assert!(losses[0].message.contains("1 site object(s)"));
}

#[test]
fn unresolved_collection_without_reference_objects_charges_the_assumption() {
    let result = decode(assembly_document(&[99, 100], &[], &[site()]));
    assert!(occurrences(&result).is_empty());
    assert_eq!(count(&result, "assembly.occurrence-unread"), 0);
    assert_eq!(count(&result, "assembly.occurrence-order-assumed"), 1);
}

#[test]
fn unprefixed_reference_and_site_classes_read_occurrences() {
    let result = decode(assembly_document_unprefixed(
        &[20],
        &[OccurrenceSpec::at_identity(20, SITE)],
        &[site()],
    ));
    let [occurrence] = occurrences(&result) else {
        panic!("one occurrence")
    };
    assert_eq!(path(&result, occurrence), Some(ABSOLUTE));
    assert!(near(place(occurrence, [1.0, 2.0, 3.0]), [1.0, 2.0, 3.0]));
    assert_eq!(count(&result, "assembly.occurrence-unread"), 0);
    assert_eq!(count(&result, "assembly.occurrence-order-assumed"), 0);
}

#[test]
fn earlier_tail_reads_site_and_placement_with_assumption() {
    let result = single(|spec| {
        spec.early_tail = true;
        spec.translation = [0.01, 0.02, 0.03];
        spec.rotation = [0.0, 1.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 1.0];
        spec.keep = Some(217);
    });
    let [occurrence] = occurrences(&result) else {
        panic!("one occurrence")
    };
    assert_eq!(path(&result, occurrence), Some(ABSOLUTE));
    assert!(near(
        place(occurrence, [40.0, 0.0, 0.0]),
        [10.0, 60.0, 30.0]
    ));
    assert_eq!(count(&result, "assembly.reference-tail-shifted"), 1);
    assert_eq!(count(&result, "assembly.occurrence-unread"), 0);
}

#[test]
fn missing_site_in_both_tails_keeps_occurrence_error() {
    let result = single(|spec| spec.site = 99);
    assert!(occurrences(&result).is_empty());
    assert_eq!(count(&result, "assembly.occurrence-unread"), 1);
    assert_eq!(count(&result, "assembly.reference-tail-shifted"), 0);
    assert!(result.report().losses.iter().any(|loss| loss
        .message
        .contains("the site object 0x63 is not in the cluster")));
}

#[test]
fn invalid_earlier_placement_keeps_occurrence_error() {
    let result = single(|spec| {
        spec.early_tail = true;
        spec.unit = 2.0;
    });
    assert!(occurrences(&result).is_empty());
    assert_eq!(count(&result, "assembly.occurrence-unread"), 1);
    assert_eq!(count(&result, "assembly.reference-tail-shifted"), 0);
}

#[test]
fn absent_space_map_with_site_storage_charges_loss() {
    let result = decode(crate::test_support::document(&[
        ("PSMcluster0", vec![0; 40]),
        ("PSMclustertable", crate::test_support::cluster_table(&[0])),
        (
            "JSite10/\u{1}Ole",
            link_stream([ABSOLUTE, RELATIVE], [None, None]),
        ),
    ]));
    assert!(occurrences(&result).is_empty());
    assert_eq!(count(&result, "assembly.occurrence-unread"), 1);
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.message.contains("PSMspacemap/0x00000000 is absent")));
}

#[test]
fn absent_space_map_without_assembly_evidence_stays_silent() {
    let result = decode(crate::test_support::document(&[(
        "PSMcluster0",
        vec![0; 40],
    )]));
    assert!(codes(&result)
        .iter()
        .all(|code| !code.starts_with("assembly.")));
}

#[test]
fn occurrence_grounding_states_are_transferred() {
    for (state, expected) in [
        (2, Some(true)),
        (1, Some(false)),
        (4, Some(false)),
        (8, None),
    ] {
        let result = single(|spec| spec.state = state);
        let occurrence = &occurrences(&result)[0];
        let scopes = &result.ir().design.scopes;
        assert_eq!(scopes.len(), 1);
        assert_eq!(scopes[0].occurrences[&occurrence.id].grounded, expected);
        assert_eq!(
            count(&result, "assembly.grounding-unread"),
            usize::from(expected.is_none())
        );
    }
}

#[test]
fn unread_assembly_storage_keeps_the_decode() {
    for name in ["0x00000000", "PSMtypetable"] {
        let bytes = assembly_document(&[20], &[OccurrenceSpec::at_identity(20, SITE)], &[site()]);
        let result = decode(break_stream(bytes, name));
        assert_eq!(count(&result, "assembly.storage-unread"), 1);
        assert!(occurrences(&result).is_empty());
        assert_eq!(count(&result, "feature.storage-unread"), 1);
    }
}

#[test]
fn compact_structure_entries_stay_in_step_with_and_without_properties() {
    // Leaf without extra words and without a property list (12 bytes).
    let mut plain = Vec::new();
    plain.extend_from_slice(&0x4000_0000_u32.to_le_bytes());
    plain.extend_from_slice(&0_u32.to_le_bytes());
    plain.extend_from_slice(&20_u32.to_le_bytes());
    // Leaf without extra words and with a property list (12 + 4 + 8 = 24 bytes).
    let mut with_props = Vec::new();
    with_props.extend_from_slice(&0x4000_0002_u32.to_le_bytes());
    with_props.extend_from_slice(&0x0001_0000_u32.to_le_bytes());
    with_props.extend_from_slice(&21_u32.to_le_bytes());
    with_props.extend_from_slice(&1_u32.to_le_bytes());
    with_props.extend_from_slice(&7_u32.to_le_bytes());
    with_props.extend_from_slice(&0_u32.to_le_bytes());
    // Node whose child has extra words (0x0040_0000) holding 0x8000_0080 at offset 12.
    let mut child = Vec::new();
    child.extend_from_slice(&0x4000_0041_u32.to_le_bytes());
    child.extend_from_slice(&0x0040_0000_u32.to_le_bytes());
    child.extend_from_slice(&20_u32.to_le_bytes());
    child.extend_from_slice(&0x8000_0080_u32.to_le_bytes());
    child.extend_from_slice(&1_u32.to_le_bytes());
    let node = structure_node(22, None, &[child]);
    let stream = structure_items(&[plain, with_props, node]);
    let specs = [20, 21, 22].map(|id| OccurrenceSpec::at_identity(id, SITE));
    let result = decode(assembly_document_with_structure(
        &[20, 21, 22],
        &specs,
        &[site()],
        Some(stream),
    ));
    let found = occurrences(&result);
    assert_eq!(found.len(), 3);
    assert_eq!(found[0].suppressed, Some(false));
    assert_eq!(found[0].visible, Some(true));
    assert_eq!(found[1].suppressed, Some(false));
    assert_eq!(found[1].visible, Some(false));
    assert_eq!(found[2].suppressed, Some(false));
    assert_eq!(found[2].visible, None);
    assert_eq!(count(&result, "assembly.visibility-unread"), 0);
}

#[test]
fn moniker_accepts_non_ascii_ansi_with_unicode_extension_and_unc_end_word() {
    use crate::layout::file_moniker_extension;
    let mut bytes = vec![0_u8; 12];
    bytes.extend_from_slice(&file_moniker::CLSID_VALUE);
    bytes.extend_from_slice(&0_u16.to_le_bytes());
    let ansi = b"C:\\dir\\pe\xe7a.par\0";
    bytes.extend_from_slice(&u32::try_from(ansi.len()).unwrap().to_le_bytes());
    bytes.extend_from_slice(ansi);
    bytes.extend_from_slice(&0xFFFF_u16.to_le_bytes());
    bytes.extend_from_slice(&0xDEAD_u16.to_le_bytes());
    bytes.extend_from_slice(&[0_u8; file_moniker_extension::SIZE]);
    let uni: Vec<u16> = "C:\\dir\\peça.par".encode_utf16().collect();
    let uni_bytes = u32::try_from(uni.len() * 2).unwrap();
    bytes.extend_from_slice(&(uni_bytes + 6).to_le_bytes());
    bytes.extend_from_slice(&uni_bytes.to_le_bytes());
    bytes.extend_from_slice(&3_u16.to_le_bytes());
    for unit in uni {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    assert_eq!(
        link_path(&bytes).map(|found| (found.path.as_str().to_owned(), found.short_assumed)),
        Some(("C:\\dir\\peça.par".to_owned(), false))
    );

    let mut unc = vec![0_u8; 12];
    unc.extend_from_slice(&file_moniker::CLSID_VALUE);
    unc.extend_from_slice(&0_u16.to_le_bytes());
    let unc_path = b"\\\\srv\\share\\a.par\0";
    unc.extend_from_slice(&u32::try_from(unc_path.len()).unwrap().to_le_bytes());
    unc.extend_from_slice(unc_path);
    unc.extend_from_slice(&11_u16.to_le_bytes());
    assert_eq!(
        link_path(&unc).map(|found| (found.path.as_str().to_owned(), found.short_assumed)),
        Some(("\\\\srv\\share\\a.par".to_owned(), false))
    );

    // Non-UNC paths require PATH_END (0xFFFF).
    let mut bad_end = vec![0_u8; 12];
    bad_end.extend_from_slice(&file_moniker::CLSID_VALUE);
    bad_end.extend_from_slice(&0_u16.to_le_bytes());
    let drive_path = b"C:\\dir\\a.par\0";
    bad_end.extend_from_slice(&u32::try_from(drive_path.len()).unwrap().to_le_bytes());
    bad_end.extend_from_slice(drive_path);
    bad_end.extend_from_slice(&5_u16.to_le_bytes());
    assert!(link_path(&bad_end).is_none());

    // A truncated or invalid 0xDEAD extension falls back to an ASCII ANSI path,
    // while a non-ASCII ANSI path with a broken extension stays refused.
    let make_moniker = |up_level: u16, ansi: &[u8], tail: &[u8]| {
        let mut out = Vec::new();
        out.extend_from_slice(&file_moniker::CLSID_VALUE);
        out.extend_from_slice(&up_level.to_le_bytes());
        out.extend_from_slice(&u32::try_from(ansi.len()).unwrap().to_le_bytes());
        out.extend_from_slice(ansi);
        out.extend_from_slice(&0xFFFF_u16.to_le_bytes());
        out.extend_from_slice(tail);
        out
    };
    let mut trunc_tail = 0xDEAD_u16.to_le_bytes().to_vec();
    trunc_tail.extend_from_slice(&[0_u8; file_moniker_extension::SIZE]);
    trunc_tail.extend_from_slice(&10_u32.to_le_bytes());
    let mut mismatch_tail = 0xDEAD_u16.to_le_bytes().to_vec();
    mismatch_tail.extend_from_slice(&[0_u8; file_moniker_extension::SIZE]);
    mismatch_tail.extend_from_slice(&10_u32.to_le_bytes());
    mismatch_tail.extend_from_slice(&2_u32.to_le_bytes());
    mismatch_tail.extend_from_slice(&3_u16.to_le_bytes());
    mismatch_tail.extend_from_slice(b"a\0");
    let mut size_trunc_tail = 0xDEAD_u16.to_le_bytes().to_vec();
    size_trunc_tail.extend_from_slice(&[0_u8; file_moniker_extension::SIZE]);
    size_trunc_tail.extend_from_slice(&[0_u8; 2]);
    let mut bad_utf16_tail = 0xDEAD_u16.to_le_bytes().to_vec();
    bad_utf16_tail.extend_from_slice(&[0_u8; file_moniker_extension::SIZE]);
    bad_utf16_tail.extend_from_slice(&8_u32.to_le_bytes());
    bad_utf16_tail.extend_from_slice(&2_u32.to_le_bytes());
    bad_utf16_tail.extend_from_slice(&3_u16.to_le_bytes());
    bad_utf16_tail.extend_from_slice(&0xD800_u16.to_le_bytes());

    let rel_drive = b"sub\\a.par\0";
    for (name, tail) in [
        ("truncated", trunc_tail.as_slice()),
        ("size mismatch", mismatch_tail.as_slice()),
        ("size word cut short", size_trunc_tail.as_slice()),
        ("invalid utf16", bad_utf16_tail.as_slice()),
    ] {
        let mut abs = vec![0_u8; 12];
        abs.extend_from_slice(&make_moniker(0, drive_path, tail));
        let abs_end = 12 + file_moniker::LEN + drive_path.len() + 2;
        let abs_parsed = super::moniker(&abs, 12, false).expect(name);
        assert_eq!(abs_parsed.path.as_str(), "C:\\dir\\a.par", "abs {name}");
        assert_eq!(abs_parsed.end, abs_end, "abs end {name}");
        assert!(abs_parsed.short_assumed, "abs flag {name}");
        assert_eq!(
            link_path(&abs).map(|found| (found.path.as_str().to_owned(), found.short_assumed)),
            Some(("C:\\dir\\a.par".to_owned(), true)),
            "abs {name}"
        );

        let mut rel_only = vec![0_u8; 12];
        let mut broken_abs = make_moniker(0, drive_path, &[]);
        broken_abs[file_moniker::UP_LEVEL] = 7;
        let rel_at = 12 + broken_abs.len();
        rel_only.extend_from_slice(&broken_abs);
        rel_only.extend_from_slice(&make_moniker(1, rel_drive, tail));
        let rel_end = rel_at + file_moniker::LEN + rel_drive.len() + 2;
        let rel_parsed = super::moniker(&rel_only, rel_at, true).expect(name);
        assert_eq!(rel_parsed.path.as_str(), "sub\\a.par", "rel {name}");
        assert_eq!(rel_parsed.end, rel_end, "rel end {name}");
        assert!(rel_parsed.short_assumed, "rel flag {name}");
        assert_eq!(
            link_path(&rel_only).map(|found| (found.path.as_str().to_owned(), found.short_assumed)),
            Some(("sub\\a.par".to_owned(), true)),
            "rel {name}"
        );
    }

    let mut non_ascii_broken = vec![0_u8; 12];
    non_ascii_broken.extend_from_slice(&make_moniker(0, ansi, &trunc_tail));
    assert!(link_path(&non_ascii_broken).is_none());

    // An assembly site with a broken 0xDEAD extension keeps the ANSI path and
    // charges assembly.reference-unread noting it may be the short form.
    let mut bad_link = vec![0_u8; 12];
    bad_link.extend_from_slice(&make_moniker(0, b"C:\\x\\SHORT~1.PAR\0", &trunc_tail));
    let mut streams = crate::test_support::assembly_with_embedded_files(
        &OccurrenceSpec::at_identity(20, SITE),
        60,
        &crate::test_support::BodyCopySpec {
            part: 21,
            reference: 22,
            node: 70,
            node_reference: 22,
        },
        None,
    );
    let site_stream = format!("JSite{SITE}/\u{1}Ole");
    if let Some((_, bytes)) = streams.iter_mut().find(|(path, _)| path == &site_stream) {
        *bytes = bad_link;
    }
    let decoded = decode(crate::test_support::document_of(&streams));
    let [occ] = occurrences(&decoded) else {
        panic!("one occurrence");
    };
    assert_eq!(path(&decoded, occ), Some("C:\\x\\SHORT~1.PAR"));
    assert!(decoded.report().losses.iter().any(|loss| {
        loss.code.local_code() == "assembly.reference-unread"
            && loss.message.contains("may be the short form")
    }));
}

#[test]
fn moniker_accepts_relative_up_level_above_one() {
    let mut bytes = link_stream(["C:\\x\\a.par", "sub\\a.par"], [None, None]);
    bytes[12 + file_moniker::UP_LEVEL] = 7;
    let rel_at = 12
        + bytes[12 + file_moniker::CLSID_VALUE.len()..]
            .windows(file_moniker::CLSID_VALUE.len())
            .position(|window| window == file_moniker::CLSID_VALUE)
            .unwrap()
        + file_moniker::CLSID_VALUE.len();
    bytes[rel_at + file_moniker::UP_LEVEL] = 2;
    assert_eq!(
        link_path(&bytes).map(|found| (found.path.as_str().to_owned(), found.short_assumed)),
        Some(("sub\\a.par".to_owned(), false))
    );
}

#[test]
fn non_assembly_cluster_with_sites_and_no_collection_adds_no_occurrence_warning() {
    use crate::test_support::{cluster_and_map, document, type_table, Object};
    let site_obj = Object {
        id: SITE,
        form: 0,
        flags: 0,
        body: vec![0_u8; 4],
    };
    let (cluster, map) = cluster_and_map(&[site_obj]);
    let types = type_table(&["CLSID_JSite"], &[u16::MAX]);
    let result = decode(document(&[
        ("PSMcluster0", cluster),
        ("PSMspacemap/0x00000000", map),
        ("PSMclustertable", crate::test_support::cluster_table(&[0])),
        ("PSMtypetable", types),
        (
            "JSite10/\u{1}Ole",
            link_stream([ABSOLUTE, RELATIVE], [None, None]),
        ),
    ]));
    assert!(occurrences(&result).is_empty());
    assert_eq!(count(&result, "assembly.occurrence-unread"), 0);

    let ref_site = Object {
        id: SITE,
        form: 0,
        flags: 0,
        body: vec![0_u8; 4],
    };
    let ref_obj = Object {
        id: 20,
        form: 1,
        flags: 0,
        body: vec![0_u8; 4],
    };
    let (cluster, map) = cluster_and_map(&[ref_site, ref_obj]);
    let types = type_table(
        &["CLSID_JSite", "CLSID_JAsmReference"],
        &[u16::MAX, u16::MAX],
    );
    let with_ref = decode(document(&[
        ("PSMcluster0", cluster),
        ("PSMspacemap/0x00000000", map),
        ("PSMclustertable", crate::test_support::cluster_table(&[0])),
        ("PSMtypetable", types),
        (
            "JSite10/\u{1}Ole",
            link_stream([ABSOLUTE, RELATIVE], [None, None]),
        ),
    ]));
    assert!(occurrences(&with_ref).is_empty());
    assert_eq!(count(&with_ref, "assembly.occurrence-unread"), 1);
}
