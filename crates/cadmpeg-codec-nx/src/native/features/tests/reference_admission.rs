// SPDX-License-Identifier: Apache-2.0

use crate::native::features::construction_records::feature_delete_stand_ins;
use crate::native::features::construction_records::feature_skin_parameter_classes;
use crate::native::features::construction_records::feature_swp104_parameter_classes;
use crate::native::features::construction_records::skin_parameter_class;
use crate::native::features::construction_records::swp104_parameter_class;
use crate::native::features::feature_operation_labels;
use crate::test_support::type_definitions;
use cadmpeg_test_support::bytes::push_fields;

fn reference_container(
    label: &'static str,
    payload: Vec<u8>,
) -> crate::container::Container<'static> {
    let part = crate::test_support::test_om::composed_feature_history_payload_over_sort_scratch(
        &[(&[0xff; 4], label, payload)],
        &[],
    );
    crate::test_support::test_prt::ug_part_container(part)
}

#[test]
fn swp104_branch_names_its_parameter_class_by_operation() {
    let mut payload = vec![3, 0, 0, 1, 0];
    for _ in 0..4 {
        payload.extend([47, 164, 122, 225, 71, 174, 20, 123]);
    }
    push_fields(&mut payload, "04 01 02 f0 ff 00*5 ff 01 02 f1 01 00 00");
    let container = reference_container("SWP104", payload.clone());
    let labels = feature_operation_labels(&container).expect("SWP104 labels");
    let sweep = labels
        .iter()
        .find(|label| label.value == "SWP104")
        .expect("SWP104 label");
    let classes = feature_swp104_parameter_classes(&container).expect("SWP104 classes");
    assert_eq!(
        classes.into_iter().collect::<Vec<_>>(),
        [(sweep.id.clone(), "UGS::SWEEP_revolved_parms_mbf".to_owned())]
    );
    payload[37] = 1;
    let container = reference_container("SWP104", payload);
    assert!(feature_swp104_parameter_classes(&container)
        .expect("SWP104 classes")
        .is_empty());
}

#[test]
fn swp104_class_needs_the_profile_class_and_names_declared_once() {
    let index = |value| std::num::NonZeroU8::new(value).expect("one-based index");
    let classes = type_definitions(["UGS::SWEEP_swept_parms", "UGS::CM_profile"]);
    assert_eq!(
        swp104_parameter_class(&classes, index(1), index(2)),
        Some("UGS::SWEEP_swept_parms")
    );
    assert_eq!(swp104_parameter_class(&classes, index(1), index(1)), None);
    assert_eq!(swp104_parameter_class(&classes, index(3), index(2)), None);
    assert_eq!(swp104_parameter_class(&classes, index(1), index(3)), None);
    let shifted = type_definitions([
        "UGS::SWEEP_revolved_parms_mbf",
        "UGS::CM_profile",
        "UGS::SWEEP_swept_parms",
        "UGS::CM_profile",
    ]);
    assert_eq!(swp104_parameter_class(&shifted, index(1), index(2)), None);
    assert_eq!(swp104_parameter_class(&shifted, index(3), index(4)), None);
    let repeated = type_definitions([
        "UGS::SWEEP_swept_parms",
        "UGS::SWEEP_swept_parms",
        "UGS::CM_profile",
    ]);
    assert_eq!(swp104_parameter_class(&repeated, index(1), index(3)), None);
}

#[test]
fn skin_class_requires_names_declared_once() {
    let index = |value| std::num::NonZeroU8::new(value).expect("one-based index");
    let classes = type_definitions([
        "UGS::FF_SWEPT_PARMS",
        "UGS::FF_RULED_PARMS",
        "UGS::FF_BOUNDED_PLANE_PARMS",
    ]);
    assert_eq!(
        skin_parameter_class(&classes, index(1)),
        Some("UGS::FF_SWEPT_PARMS")
    );
    assert_eq!(
        skin_parameter_class(&classes, index(2)),
        Some("UGS::FF_RULED_PARMS")
    );
    assert_eq!(
        skin_parameter_class(&classes, index(3)),
        Some("UGS::FF_BOUNDED_PLANE_PARMS")
    );
    assert_eq!(skin_parameter_class(&classes, index(4)), None);

    let repeated = type_definitions(["UGS::FF_SWEPT_PARMS", "UGS::FF_SWEPT_PARMS"]);
    assert_eq!(skin_parameter_class(&repeated, index(1)), None);
    assert_eq!(skin_parameter_class(&repeated, index(2)), None);
}

#[test]
fn skin_record_names_its_parameter_class_by_operation() {
    let part = crate::test_support::test_om::composed_feature_history_payload_with_classes(
        &[
            (&[0xff; 4], "SKIN", vec![3, 0, 0, 1, 0]),
            (&[0xff; 4], "SKIN", vec![4, 0, 0, 1, 0]),
            (&[0xff; 4], "SKIN", vec![5, 0, 0, 1, 0]),
            (&[0xff; 4], "SKIN", vec![9, 0, 0, 1, 0]),
            (&[0xff; 4], "SKIN", vec![3, 0, 0, 0, 0]),
        ],
        &[
            "UGS::FF_SWEPT_PARMS",
            "UGS::FF_RULED_PARMS",
            "UGS::FF_BOUNDED_PLANE_PARMS",
        ],
        &[],
    );
    let container = crate::test_support::test_prt::ug_part_container(part);
    let labels = feature_operation_labels(&container).expect("SKIN labels");
    let classes = feature_skin_parameter_classes(&container).expect("SKIN classes");
    assert_eq!(
        classes.into_iter().collect::<Vec<_>>(),
        [
            (labels[0].id.clone(), "UGS::FF_SWEPT_PARMS".to_owned()),
            (labels[1].id.clone(), "UGS::FF_RULED_PARMS".to_owned()),
            (
                labels[2].id.clone(),
                "UGS::FF_BOUNDED_PLANE_PARMS".to_owned(),
            ),
        ]
    );
}

#[test]
fn the_stand_in_delete_has_the_stub_class_and_names_no_body() {
    let empty = vec![3, 0, 0, 1, 0, 1, 3, 0xff, 0xff, 0];
    let mut other_class = empty.clone();
    other_class[0] = 4;
    let mut open = empty.clone();
    open[9] = 1;
    let names_object = vec![3, 0, 0, 1, 0, 1, 3, 0xff, 0xf0, 7, 0];
    let names_body = [&empty[..], &[0x01, 0x02, 0x10, 0x41, 0xff]].concat();
    let part = crate::test_support::test_om::composed_feature_history_payload_with_classes(
        &[
            (&[0xff; 4], "DELETE", empty.clone()),
            (&[0xff; 4], "DELETE", other_class),
            (&[0xff; 4], "DELETE", names_object),
            (&[0xff; 4], "DELETE", open),
            (&[0xff; 4], "DELETE", names_body),
            (&[0xff; 4], "EXTRUDE", empty),
        ],
        &["UGS::CM_STUB_PARMS", "UGS::CM_profile"],
        &[],
    );
    let container = crate::test_support::test_prt::ug_part_container(part);
    let labels = feature_operation_labels(&container).expect("DELETE labels");
    assert_eq!(labels[0].value, "DELETE");
    let stand_ins = feature_delete_stand_ins(&container).expect("DELETE stand-ins");
    assert_eq!(
        stand_ins.into_iter().collect::<Vec<_>>(),
        [labels[0].id.clone(), labels[2].id.clone()]
    );
}
