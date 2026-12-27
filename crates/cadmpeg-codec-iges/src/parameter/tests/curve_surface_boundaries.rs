use super::assert_unambiguous_association;
use super::by_sequence;
use super::integer_parameter_record;
use super::reports_ambiguous_boundary;
use crate::parameter::analyze_trailing_pointer_groups_for_global_table;
use crate::parameter::entity_primary_end;
use crate::test_support::decode;
use crate::test_support::directory_target;
use crate::test_support::test_owned::{owned_test_file, OwnedTestEntity};

#[test]
fn multiple_valid_trailing_pointer_group_boundaries_are_ambiguous() {
    let association = directory_target(1, 402);
    let directory = by_sequence([&association]);
    let record = integer_parameter_record(1, &[116, 0, 0, 2, 1, 1, 0]);

    let analysis = analyze_trailing_pointer_groups_for_global_table(
        &record,
        &directory,
        crate::global::GlobalTable::V5Later,
    );
    assert_eq!(
        analysis.candidate_count(&record, entity_primary_end(&record, &directory)),
        2
    );
    assert_eq!(analysis.valid_candidate_count(), 2);
    assert!(analysis.pointer_groups().is_none());
}

#[test]
fn decode_uses_type116_boundary_without_assigning_malformed_groups() {
    let result = decode(owned_test_file(&[
        OwnedTestEntity::new(116, 0, "BAD", "00000000", "116,4,3,3,3,3,0;"),
        OwnedTestEntity::new(402, 0, "ASSOC", "00000000", "402;"),
    ]));

    assert_eq!(result.ir().geometry.points.len(), 1);
    assert!(!reports_ambiguous_boundary(&result));

    let source = result.ir().native.namespace_any("iges").unwrap().arenas()["entities"]
        .iter()
        .find(|record| record.id() == "iges:entity:directory#1")
        .unwrap();
    assert!(source.fields().unwrap()["association_links"]
        .as_array()
        .unwrap()
        .is_empty());
    assert!(source.fields().unwrap()["property_links"]
        .as_array()
        .unwrap()
        .is_empty());
    assert_eq!(
        crate::test_support::native_parameters(&result, source)
            .as_array()
            .unwrap()
            .len(),
        7
    );
}

#[test]
fn decode_uses_type116_entity_boundary_for_explicit_and_omitted_display_pointer() {
    for parameters in ["116,1,2,3,0,1,1,0;", "116,1,2,3,,1,1,0;"] {
        let result = decode(owned_test_file(&[
            OwnedTestEntity::new(402, 7, "GROUP", "00000000", "402,1,3;"),
            OwnedTestEntity::new(116, 0, "POINT", "00000000", parameters),
        ]));

        assert_unambiguous_association(
            &result,
            "iges:entity:directory#3",
            "iges:entity:directory#1",
        );
    }
}

#[test]
fn decode_uses_type402_entity_boundary_for_group_forms() {
    for form in [1_i64, 7, 14, 15] {
        let result = decode(owned_test_file(&[
            OwnedTestEntity::new(402, form, "GROUP", "00000000", "402,2,3,5,1,7,0;"),
            OwnedTestEntity::new(116, 0, "MEMBER1", "00000000", "116,0,0,0,0,1,1,0;"),
            OwnedTestEntity::new(402, 7, "MEMBER2", "00000000", "402,1,3,1,1,0;"),
            OwnedTestEntity::new(402, 7, "ASSOC", "00000000", "402,1,5;"),
        ]));

        assert!(
            result.report().losses.is_empty(),
            "Form {form}: {:#?}",
            result.report().losses
        );
        let native = result.ir().native.namespace_any("iges").unwrap();
        let source = native.arenas()["entities"]
            .iter()
            .find(|record| record.id() == "iges:entity:directory#1")
            .unwrap();
        assert_eq!(
            source.fields().unwrap()["association_links"]
                .as_array()
                .unwrap(),
            &[cadmpeg_core::json!("iges:entity:directory#7")]
        );
        let group = native.arenas()["groups"]
            .iter()
            .find(|record| record.fields().unwrap()["source_entity"] == "iges:entity:directory#1")
            .unwrap();
        assert_eq!(group.fields().unwrap()["declared_member_count"], 2);
        assert_eq!(
            group.fields().unwrap()["members"].as_array().unwrap(),
            &[
                cadmpeg_core::json!("iges:entity:directory#3"),
                cadmpeg_core::json!("iges:entity:directory#5"),
            ]
        );
        assert_eq!(group.fields().unwrap()["ordered"], matches!(form, 14 | 15));
        assert_eq!(
            group.fields().unwrap()["back_pointers_required"],
            matches!(form, 1 | 14)
        );
    }
}
