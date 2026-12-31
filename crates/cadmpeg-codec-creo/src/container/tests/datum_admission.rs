// SPDX-License-Identifier: Apache-2.0
use super::whole_section;
use crate::feature::schema::SchemaClass;
use crate::test_support::datum_steps::{coordinate_entity, curve_group, plane_table, XY};

#[test]
fn feat_defs_dtm_and_act_entity_admit_only_their_stated_feature_and_class() {
    for (name, body, expected) in [
        (
            "FeatDefsDtm",
            plane_table(5, XY, &[(515, 0., None)]),
            vec![(1, 923), (5, 923)],
        ),
        ("ActEntity", coordinate_entity(XY), vec![(3, 979)]),
        ("ActEntity", curve_group(3), vec![(3, 949)]),
    ] {
        let sections = [whole_section(name, &body)];
        let owners = super::super::datum_feature_owners(&sections, &mut Vec::new());
        let expected = expected
            .into_iter()
            .map(|(feature, class)| (feature, SchemaClass::from(class)))
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(owners, expected);
        assert!(!owners.contains(&(7, SchemaClass::DatumPlane)));
        assert!(!owners.contains(&(3, SchemaClass::DatumPlane)));
    }
}

#[test]
fn act_entity_group_types_admit_only_the_row_classes_that_own_them() {
    // A class-949 datum sketch owns points and axes as well as curves; the row states the class.
    for (kind, classes) in [
        (1, &[931, 949][..]),
        (11, &[926, 949]),
        (18, &[979]),
        (41, &[949]),
        (42, &[]),
    ] {
        let body = [0xe2, 3, 0xf6, 0, 0xe3, 4, kind, 0xe2];
        let sections = [whole_section("ActEntity", &body)];
        let owners = super::super::datum_feature_owners(&sections, &mut Vec::new());
        let expected = classes
            .iter()
            .map(|class| (3, SchemaClass::from(*class)))
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(owners, expected);
    }
    for body in [
        vec![0xe2, 0, 0xf6, 0, 0xe3, 4, 18, 0xe2],
        vec![0xe2, 3, 0xf6],
    ] {
        let sections = [whole_section("ActEntity", &body)];
        assert!(super::super::datum_feature_owners(&sections, &mut Vec::new()).is_empty());
    }
}
