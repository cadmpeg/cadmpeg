// SPDX-License-Identifier: Apache-2.0

use super::*;

/// An extrusion whose profile groups list `groups`. The operand at 101 selects
/// a region of one sketch, and the operand at 102 a region of another. The
/// member at 121 is a body face. `read` lists the operands whose regions are
/// read. Returns the two sketches.
fn separate(groups: &[(u32, &[u32])], read: &[u32]) -> (Document, [SketchId; 2]) {
    let mut document = length(over_face(DISTANCE, UP, false), "AlongDistance", 8.0);
    let first = add_sketch(&mut document);
    let mut placement = document.records.design_sketch_placements[0].clone();
    placement.id = format!("{STREAM}:placement#43");
    placement.entity_id = "0_43".to_owned().try_into().unwrap();
    placement.record_index = 43;
    let second = crate::record_ids::neutral_sketch_id(&placement);
    document.records.design_sketch_placements.push(placement);
    let mut sketch = document.sketches.records[0].clone();
    sketch.id = second.clone();
    document.sketches.records.push(sketch);
    let mut entity = document.sketches.entities[0].clone();
    entity.id = SketchEntityId::mint("f3d:model:sketch-entity#edge").unwrap();
    entity.sketch = second.clone();
    document.sketches.entities.push(entity);

    let selection = cadmpeg_core::json!({
        "record_index": 11, "byte_offset": 0, "class_tag": "301", "region_count_offset": 0,
        "regions": [], "companion_class_tag": "302", "companion_byte_offset": 0
    });
    let scope = &mut document.records.design_parameter_scopes[0];
    let stored = scope.extrude_mut().unwrap();
    let mut operand = stored.extrude_profile.take().unwrap();
    operand.region_selection = Some(json::from_value(selection).unwrap());
    let mut other = operand.clone();
    other.record_index = 102;
    other.scope_reference_ordinal = 1;
    other.entity_id = "0_43".to_owned().try_into().unwrap();
    stored.extrude_native_profiles = Some(vec![operand, other]);
    scope.profile_regions = [(101, &first, "rim"), (102, &second, "edge")]
        .into_iter()
        .filter(|(record, _, _)| read.contains(record))
        .map(|(record, sketch, curve)| {
            json::from_value(cadmpeg_core::json!({
                "record_index": record,
                "selected": {"sketch": sketch, "regions": [{
                    "outer": [{"entity": format!("f3d:model:sketch-entity#{curve}")}], "holes": []
                }]}
            }))
            .unwrap()
        })
        .collect();
    document.records.design_construction_operand_groups = (0..)
        .zip(groups)
        .map(|(ordinal, (record, members))| {
            group(ordinal, *record, members, DesignOperandRole::PROFILE)
        })
        .collect();
    (document, [first, second])
}

/// What each pick of the profile of `stated` is: the sketch of a region, or
/// `None` for the body face.
fn sources(stated: &Stated) -> Vec<Option<SketchId>> {
    picks(&extrude(stated).profile)
        .iter()
        .map(|pick| match &pick.target {
            PickTarget::SketchRegion { sketch, .. } => Some(sketch.clone()),
            PickTarget::Native { within: None } if pick.witness.is_some() => None,
            target => panic!("expected a region or a face, got {target:?}"),
        })
        .collect()
}

/// A body face beside the operands of two sketches leaves their regions in the
/// profile, and is a source of its own at its place in the member order.
#[test]
fn a_face_beside_the_regions_of_two_sketches_is_named_in_member_order() {
    let place = |record: u32, sketches: &[SketchId; 2]| match record {
        101 => Some(sketches[0].clone()),
        102 => Some(sketches[1].clone()),
        _ => None,
    };
    for members in [[101, 102, 121], [101, 121, 102], [121, 101, 102]] {
        let (document, sketches) = separate(&[(100, &members)], &[101, 102]);
        let stated = document.stated();
        let expected = members.map(|record| place(record, &sketches));
        assert_eq!(sources(&stated), expected);
        assert!(stated.complete(), "{:?}", stated.losses);
    }
    let (document, [first, second]) =
        separate(&[(100, &[101, 102, 110]), (110, &[121])], &[101, 102]);
    assert_eq!(
        sources(&document.stated()),
        [Some(first), Some(second), None]
    );
}

/// An operand whose regions are not read keeps a pick within its sketch, and
/// the regions of the other operand stay.
#[test]
fn an_unread_operand_beside_the_regions_of_another_sketch_is_a_part_of_its_sketch() {
    let (document, [first, second]) = separate(&[(100, &[101, 102])], &[101]);
    let stated = document.stated();
    let [region, unread] = picks(&extrude(&stated).profile) else {
        panic!("expected two picks")
    };
    assert!(matches!(&region.target, PickTarget::SketchRegion { sketch, .. } if *sketch == first));
    let within = Some(NativeOwner::Sketch(second));
    assert_eq!(unread.target, PickTarget::Native { within });
}
