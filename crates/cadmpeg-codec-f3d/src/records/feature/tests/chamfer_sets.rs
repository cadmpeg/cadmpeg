// SPDX-License-Identifier: Apache-2.0
use crate::records::feature::chamfer_set::DesignChamferSetList;
use cadmpeg_core::serde_erase::json;

fn wire(entry_keys: &[u64], sets: &serde_json::Value) -> serde_json::Value {
    cadmpeg_core::json!({"corner_type": "miter", "flag": true, "entry_keys": entry_keys, "sets": sets})
}

fn set() -> serde_json::Value {
    cadmpeg_core::json!({
        "record_index": 290,
        "byte_offset": 34500,
        "frame_length": 93,
        "group_record_index": 283,
        "spec": {"kind": "distance_angle", "distance_owner_record_index": 292, "angle_owner_record_index": 295},
        "auxiliary_record_index": 297,
        "entry_count": 1,
        "tangent_chain": true,
        "no_result": false,
        "rolled_back": false
    })
}

#[test]
fn chamfer_set_list_round_trips_and_refuses_empty_runs_and_unknown_keys() {
    let value = wire(&[1, 5, 70], &cadmpeg_core::json!([set()]));
    let list: DesignChamferSetList = json::from_value(value.clone()).unwrap();
    assert_eq!(list.entry_keys, [1, 5, 70]);
    assert_eq!(list.entry_count(), Some(3));
    assert_eq!(json::to_value(&list).unwrap(), value);
    assert!(
        json::from_value::<DesignChamferSetList>(wire(&[1], &cadmpeg_core::json!([]))).is_err()
    );
    for keys in [&[][..], &[0][..], &[2, 2][..], &[5, 1][..]] {
        assert!(
            json::from_value::<DesignChamferSetList>(wire(keys, &cadmpeg_core::json!([set()])))
                .is_err(),
            "{keys:?}"
        );
    }
    let mut extra = set();
    extra["distance"] = cadmpeg_core::json!(1.0);
    assert!(
        json::from_value::<DesignChamferSetList>(wire(&[1], &cadmpeg_core::json!([extra])))
            .is_err()
    );
}

#[test]
fn distance_reversal_round_trips_and_can_be_absent_but_not_null() {
    for reversed in [None, Some(false), Some(true)] {
        let mut value = set();
        if let Some(reversed) = reversed {
            value["distance_reversed"] = cadmpeg_core::json!(reversed);
        }
        let value = wire(&[1], &cadmpeg_core::json!([value]));
        let list: DesignChamferSetList = json::from_value(value.clone()).unwrap();
        assert_eq!(list.sets[0].distance_reversed, reversed);
        assert_eq!(json::to_value(&list).unwrap(), value);
    }
    for key in ["distance_reversed", "group_record_index"] {
        let mut value = set();
        value["face_group_record_index"] = cadmpeg_core::json!(284);
        value[key] = serde_json::Value::Null;
        let value = wire(&[1], &cadmpeg_core::json!([value]));
        assert!(json::from_value::<DesignChamferSetList>(value).is_err());
    }
}

#[test]
fn a_chamfer_set_names_a_group_and_has_entries_unless_the_run_is_empty() {
    let mut empty = set();
    empty["entry_count"] = cadmpeg_core::json!(0);
    let mut faces = set();
    faces.as_object_mut().unwrap().remove("group_record_index");
    let bare = faces.clone();
    faces["face_group_record_index"] = cadmpeg_core::json!(284);
    for (keys, set, admitted) in [
        (&[][..], &empty, true),
        (&[1][..], &empty, false),
        (&[1][..], &faces, true),
        (&[1][..], &bare, false),
    ] {
        let value = wire(keys, &cadmpeg_core::json!([set]));
        assert_eq!(
            json::from_value::<DesignChamferSetList>(value).is_ok(),
            admitted,
            "{keys:?} {set}"
        );
    }
}
