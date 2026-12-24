// SPDX-License-Identifier: Apache-2.0
//! A Component Insert whose occurrence a joint moved after the insertion.

use cadmpeg_ir::design::feature::FeatureOperation;

use super::decode;
use crate::loss::F3dLossCode;

const EPS_POSE_MM: f64 = 1.0e-9;

#[test]
fn component_insert_binds_the_occurrence_a_joint_moved() {
    let result = decode(
        include_bytes!("../../../../corpus/f3d/component_insert_moved_by_joint.f3z").to_vec(),
    );
    let ir = result.ir();
    // The native records the decoder keeps for the moved carrier validate.
    let findings = crate::test_support::with_decode_context(|ctx| {
        crate::validate::validate_native(ctx, ir).unwrap()
    });
    assert!(
        findings
            .iter()
            .all(|finding| finding.severity != cadmpeg_ir::report::Severity::Error),
        "{findings:#?}"
    );
    // The plate and three screws; the insert adds no unresolved occurrence of its own.
    assert_eq!(ir.model.occurrences.len(), 4);
    assert!(ir.model.occurrences.iter().all(|occurrence| occurrence
        .native_ref
        .as_ref()
        .is_some_and(|r| r.as_str().starts_with("f3d:xref:"))));
    assert!(result
        .report()
        .losses
        .iter()
        .all(|loss| loss.code != F3dLossCode::FeatureComponentInsertMembershipAssumed.kind()));
    let plate = ir
        .model
        .occurrences
        .iter()
        .find(|occurrence| {
            occurrence
                .native_ref
                .as_ref()
                .is_some_and(|id| id.as_str() == "f3d:xref:reference#1-occurrence-0")
        })
        .unwrap();
    let places = ir
        .design
        .features
        .iter()
        .filter_map(|feature| match &feature.definition.operation {
            FeatureOperation::Place(place) => Some((feature.name.as_deref(), place)),
            _ => None,
        })
        .collect::<Vec<_>>();
    let [(name, place)] = places.as_slice() else {
        panic!("one Place feature, found {}", places.len());
    };
    // The item is named after the occurrence that it inserts.
    assert_eq!(*name, Some("Component Insert f2sc-screws-plate:1"));
    assert_eq!(place.occurrence, plate.id);
    // The joint's pose, not the insertion matrix (5 mm along y): the plate's
    // corner at x = 1.0425 mm in its own design sits on the origin.
    let rows = plate.transform.unwrap().rows();
    assert!(
        (rows[0][3] + 1.042_546_720_383_512_6).abs() < EPS_POSE_MM,
        "{rows:?}"
    );
    assert!(
        rows[1][3].abs() < EPS_POSE_MM && rows[2][3].abs() < EPS_POSE_MM,
        "{rows:?}"
    );
    // The screws stay where their Screw features seat them.
    let mut screws = ir
        .model
        .occurrences
        .iter()
        .filter(|occurrence| occurrence.id != plate.id)
        .map(|occurrence| {
            let rows = occurrence.transform.unwrap().rows();
            [rows[0][3], rows[1][3], rows[2][3]]
        })
        .collect::<Vec<_>>();
    screws.sort_by(|a, b| a.partial_cmp(b).unwrap());
    for (got, want) in
        screws
            .iter()
            .zip([[10.0, 10.0, 10.0], [30.0, 30.0, 10.0], [50.0, 10.0, 10.0]])
    {
        for (g, w) in got.iter().zip(want) {
            assert!((g - w).abs() < EPS_POSE_MM, "{screws:?}");
        }
    }
}

/// A cut `Revolve` whose angle parameter is a wide frame with family
/// discriminator 2 reads as a revolve with its span.
#[test]
fn a_revolve_with_a_discriminator_2_angle_parameter_is_a_revolve() {
    let result = decode(
        include_bytes!("../../../../corpus/f3d/component_insert_moved_by_joint.f3z").to_vec(),
    );
    let revolve = result
        .ir()
        .design
        .features
        .iter()
        .find(|feature| {
            feature
                .name
                .as_ref()
                .is_some_and(|name| name.as_str() == "Revolve3")
        })
        .expect("the Revolve3 feature");
    let FeatureOperation::Revolve(revolve) = &revolve.definition.operation else {
        panic!("Revolve3 reads as a revolve");
    };
    assert!(revolve.span.is_some(), "the full-turn span");
    assert!(result.report().losses.iter().all(|loss| {
        loss.code != F3dLossCode::FeatureNativeValueOmitted.kind()
            || !loss.message.contains("Revolve3")
    }));
}
