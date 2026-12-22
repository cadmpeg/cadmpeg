// SPDX-License-Identifier: Apache-2.0
//! The bodies that a Boolean target list names.

use super::*;

#[test]
fn a_target_list_names_every_member_or_no_body() {
    let bodies = [8, 9].map(|ordinal| {
        test_property(
            ordinal,
            PmDcFeaturePropertyKind::SurfaceBody {
                body: reference(30),
            },
        )
    });
    let other = test_property(
        10,
        PmDcFeaturePropertyKind::Boolean {
            name: String::new(),
            name_value: 0,
            value: false,
        },
    );
    let feature = test_feature(100, 27, &[(26, 7)]);
    let names = |members: &[u32]| {
        let mut properties = bodies.to_vec();
        properties.push(other.clone());
        properties.push(test_property(
            7,
            PmDcFeaturePropertyKind::References {
                family: PmDcFeatureReferenceFamily::ObjectCollection,
                items: reference_list(members),
            },
        ));
        let index = test_projection_index(&properties, &[], &[], &[], &[], &[], &[], &[]);
        crate::feature::extrusion::target_bodies(&feature, Some(26), &index)
            .grouped_names()
            .map(|(_, names)| names.to_vec())
    };
    let [first, second] = &bodies;
    assert_eq!(names(&[9, 10]), Some(vec![first.id(), second.id()]));

    for (case, members) in [("not a body", [9, 11]), ("missing", [9, 21])] {
        assert_eq!(names(&members), None, "{case}");
    }
}
