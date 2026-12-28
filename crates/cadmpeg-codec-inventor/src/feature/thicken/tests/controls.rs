// SPDX-License-Identifier: Apache-2.0
use super::*;

fn fixture() -> Operands {
    let mut f = Operands::new();
    f.source.edit(|p| p.save_version_major = 20);
    f.set_slot(6, PmDcReference::from_packed(0));
    f.change_slot(16, |p| {
        let PmDcFeaturePropertyKind::Boolean { value, .. } = p else {
            panic!("flag")
        };
        *value = false;
    });
    f
}

#[test]
fn controlled_thicken_transfers_direction_boolean_and_selection_distance() {
    for (negative, symmetric, direction) in [(false, false, 0), (true, false, 1), (false, true, 2)]
    {
        for op in [1, 2, 3] {
            let mut f = fixture();
            for (slot, flag) in [(2, negative), (3, symmetric)] {
                f.change_slot(slot, |p| {
                    let PmDcFeaturePropertyKind::Boolean { value, .. } = p else {
                        panic!("flag")
                    };
                    *value = flag;
                });
            }
            f.change_slot(1, |p| {
                let PmDcFeaturePropertyKind::Enumeration { value, .. } = p else {
                    panic!("operation")
                };
                *value = op;
            });
            let Operation::Thicken {
                thickness,
                controls,
                ..
            } = f.raw_operation().expect("typed")
            else {
                panic!("thicken")
            };
            assert_eq!(thickness.get(), 4.0);
            assert_eq!(controls, Some((direction, op)));
        }
    }
}

#[test]
fn surface_output_uses_the_direct_body_and_signed_selection_distance() {
    for (negative, expected) in [(false, 4.0), (true, -4.0)] {
        let mut f = fixture();
        f.change_slot(1, |p| {
            let PmDcFeaturePropertyKind::Enumeration { value, .. } = p else {
                panic!("operation")
            };
            *value = 5;
        });
        f.change_slot(2, |p| {
            let PmDcFeaturePropertyKind::Boolean { value, .. } = p else {
                panic!("flag")
            };
            *value = negative;
        });
        let body = f
            .properties
            .iter()
            .find(|p| matches!(p.kind, PmDcFeaturePropertyKind::SurfaceBody { .. }))
            .expect("result");
        f.set_slot(
            11,
            PmDcReference::from_packed(body.identity.record_ordinal + 1),
        );
        f.set_slot(15, PmDcReference::from_packed(0));
        let Operation::OffsetFaces { distance, .. } = f.raw_operation().expect("surface offset")
        else {
            panic!("offset")
        };
        assert_eq!(distance.get(), expected);
    }
}

#[test]
fn slot_six_form_admits_part_operation_two_as_cut() {
    let mut f = Operands::new();
    f.change_slot(1, |p| {
        let PmDcFeaturePropertyKind::Enumeration { value, .. } = p else {
            panic!("operation")
        };
        *value = 2;
    });
    f.change_slot(2, |p| {
        let PmDcFeaturePropertyKind::Boolean { value, .. } = p else {
            panic!("flag")
        };
        *value = true;
    });
    let Operation::Thicken {
        thickness,
        controls,
        ..
    } = f.raw_operation().expect("cutting thicken")
    else {
        panic!("thicken")
    };
    assert_eq!(thickness.get(), 4.0);
    assert_eq!(controls, Some((0, 2)));
}

#[test]
fn controlled_thicken_rejects_empty_or_null_face_collection() {
    let mut empty = fixture();
    let selection_ordinal = empty.source.properties.references()[0]
        .record_ordinal()
        .expect("selection list");
    let selection_items = match &empty
        .properties
        .iter()
        .find(|p| p.identity.record_ordinal == selection_ordinal)
        .expect("selection list")
        .kind
    {
        PmDcFeaturePropertyKind::References { items, .. } => items.references()[0],
        _ => panic!("selection list"),
    };
    let wrapper_ordinal = selection_items.record_ordinal().expect("wrapper");
    let faces_ref = match &empty
        .properties
        .iter()
        .find(|p| p.identity.record_ordinal == wrapper_ordinal)
        .expect("wrapper")
        .kind
    {
        PmDcFeaturePropertyKind::ThickenSelection { faces, .. } => *faces,
        _ => panic!("wrapper"),
    };
    let faces_ordinal = faces_ref.record_ordinal().expect("faces");
    empty
        .properties
        .iter_mut()
        .find(|p| p.identity.record_ordinal == faces_ordinal)
        .expect("faces")
        .edit(|p| {
            let PmDcFeaturePropertyKind::References { items, .. } = &mut p.kind else {
                panic!("face collection")
            };
            *items = crate::pmdc::PmDcReferenceList::new(2, items.metadata().cloned(), Vec::new())
                .expect("empty face collection");
        });
    assert_eq!(empty.raw_operation().err(), Some(NativeReason::Slot(0)));

    let mut null = fixture();
    null.properties
        .iter_mut()
        .find(|p| p.identity.record_ordinal == wrapper_ordinal)
        .expect("wrapper")
        .edit(|p| {
            let PmDcFeaturePropertyKind::ThickenSelection { faces, .. } = &mut p.kind else {
                panic!("wrapper")
            };
            *faces = PmDcReference::from_packed(0);
        });
    assert_eq!(null.raw_operation().err(), Some(NativeReason::Slot(0)));
}

#[test]
fn controlled_thicken_rejects_mismatched_cached_length_and_control() {
    let mut bad_length = fixture();
    let parameter = bad_length.dimensions[0].parameter;
    bad_length
        .parameters
        .iter_mut()
        .find(|p| Some(p.identity.record_ordinal) == parameter.record_ordinal())
        .expect("dimension parameter")
        .edit(|p| p.model_value = cadmpeg_ir::scalar::FiniteReal::new(0.9).expect("scalar"));
    assert_eq!(
        bad_length.raw_operation().err(),
        Some(NativeReason::Slot(9))
    );

    let mut bad_control = fixture();
    let control = bad_control.source.properties.references()[12];
    bad_control
        .parameters
        .iter_mut()
        .find(|p| Some(p.identity.record_ordinal) == control.record_ordinal())
        .expect("control parameter")
        .edit(|p| p.model_value = cadmpeg_ir::scalar::FiniteReal::new(99.0).expect("scalar"));
    assert_eq!(
        bad_control.raw_operation().err(),
        Some(NativeReason::Slot(12))
    );
}
