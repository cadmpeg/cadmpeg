// SPDX-License-Identifier: Apache-2.0
//! The regions of profile members whose reference the design lost.

use super::*;
use crate::design_v11::body::tests::records;
use crate::design_v11::exactness::MarkOwner;
use cadmpeg_f3d_native::records::feature::extrude::cap_profile::DesignExtrudeLostMembers;

/// An Extrude that selects one region of a Sketch. The stored step shows a
/// circle for the lost member 102.
fn beside_a_region() -> (Document, SketchId) {
    let mut document = length(over_face(DISTANCE, UP, false), "AlongDistance", 8.0);
    let sketch = add_sketch(&mut document);
    let scope = &mut document.records.design_parameter_scopes[0];
    let extrude = scope.extrude_mut().unwrap();
    extrude.extrude_profile = None;
    let lost: DesignExtrudeLostMembers = json::from_value(cadmpeg_core::json!({
        "shown": {
            "origin": {"x": 0.0, "y": 0.0, "z": 4.0},
            "normal": {"x": 0.0, "y": 0.0, "z": 1.0},
            "u_axis": {"x": 1.0, "y": 0.0, "z": 0.0},
            "regions": [{"outer": [{"curve": {
                "kind": "circle", "value": {"center": {"u": 6.0, "v": 1.0}, "radius": 2.0}
            }}]}]
        },
        "record_indices": [102]
    }))
    .unwrap();
    extrude.extrude_lost_members = Some(Box::new(lost));
    let region: DesignSelectedProfile = json::from_value(cadmpeg_core::json!({
        "kind": "regions",
        "value": {
            "sketch": sketch,
            "regions": [{"outer": [{"entity": "f3d:model:sketch-entity#rim"}], "holes": []}]
        }
    }))
    .unwrap();
    scope.swept_selection = Some(DesignSweptSelection {
        profile: Some(region),
        ..DesignSweptSelection::default()
    });
    document.records.design_construction_operand_groups =
        vec![group(0, 100, &[101, 102], DesignOperandRole::PROFILE)];
    (document, sketch)
}

fn profile_exactness(stated: &Stated) -> Vec<Exactness> {
    stated
        .marks
        .iter()
        .filter(|mark| {
            matches!(mark.owner, MarkOwner::Feature(_)) && mark.field.ends_with("value.profile")
        })
        .map(|mark| mark.exactness)
        .collect()
}

#[test]
fn the_region_of_a_lost_member_follows_the_regions_of_the_others() {
    let (mut document, sketch) = beside_a_region();
    let scope = &document.records.design_parameter_scopes[0];
    let owned = crate::record_ids::neutral_cap_sketch_id(scope);
    let owner = crate::record_ids::neutral_feature_id(scope);
    let (held, entities) = cap_sketch::owned(scope, &owner).unwrap();
    assert_eq!(held.id, owned);

    let stated = document.stated();
    let [region, lost] = picks(&extrude(&stated).profile) else {
        panic!("expected two picks")
    };
    assert!(matches!(&region.target, PickTarget::SketchRegion { sketch: of, .. } if *of == sketch));
    let PickTarget::SketchRegion { sketch: of, region } = &lost.target else {
        panic!("expected a region: {lost:?}")
    };
    assert_eq!(*of, owned);
    let curves = region.outer.iter().map(|usage| &usage.entity);
    assert!(curves.eq(entities.iter().map(|entity| &entity.id)));
    assert!(region.holes.is_empty());
    assert_eq!(records(std::slice::from_ref(lost)), [102]);
    assert_eq!(profile_exactness(&stated), [Exactness::Inferred]);

    let scope = &mut document.records.design_parameter_scopes[0];
    scope.extrude_mut().unwrap().extrude_lost_members = None;
    let stated = document.stated();
    assert_eq!(picks(&extrude(&stated).profile).len(), 1);
    assert_eq!(profile_exactness(&stated), [Exactness::Derived]);
}
