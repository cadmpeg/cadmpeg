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
fn controlled_thicken_keeps_blending_and_unknown_boolean_values_native() {
    for slot in [4, 7, 10, 16, 17] {
        let mut f = fixture();
        f.change_slot(slot, |p| {
            let PmDcFeaturePropertyKind::Boolean { value, .. } = p else {
                panic!("flag")
            };
            *value = true;
        });
        let operation = f.raw_operation().expect("typed controls");
        assert!(operation.marks_unstated());
        let options = crate::feature::source_options::controls(&operation, &f.source, |ordinal| {
            f.properties
                .iter()
                .find(|p| p.identity.record_ordinal == ordinal)
        });
        assert!(matches!(
            options.get(format!("inventor:property_{slot}_boolean").as_str()),
            Some(cadmpeg_ir::design::options::NativeOption::Bool(
                cadmpeg_ir::design::dimension::Dimension::Literal(true)
            ))
        ));
        assert!(matches!(operation, Operation::Thicken { .. }));
    }
}

#[test]
fn controlled_thicken_requires_the_dimension_parameter_join() {
    let mut f = fixture();
    f.dimensions[0].edit(|d| d.parameter = PmDcReference::from_packed(0));
    assert!(matches!(f.raw_operation(), Err(NativeReason::Slot(9))));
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
