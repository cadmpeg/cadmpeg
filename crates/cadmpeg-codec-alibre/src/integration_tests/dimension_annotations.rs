// SPDX-License-Identifier: Apache-2.0
use super::assembly::{decode_with, Files};
use cadmpeg_ir::design::options::NativeOption;

fn check(bytes: &[u8], expected: usize) {
    let result = decode_with(bytes, &Files::corpus());
    let mut count = 0;
    for parameter in &result.ir().design.parameters {
        for (key, value) in &parameter.native_options {
            if key.as_str() != "alibre:dimension-placements" {
                continue;
            }
            assert!(parameter.owner.is_some());
            let NativeOption::List(annotations) = value else {
                panic!("annotation list")
            };
            for annotation in annotations {
                let NativeOption::List(values) = annotation else {
                    panic!("placement fields")
                };
                assert_eq!(values.len(), 4);
                assert!(matches!(values[0], NativeOption::Frame(_)));
                assert!(values[1..]
                    .iter()
                    .all(|value| matches!(value, NativeOption::Point(_))));
                count += 1;
            }
        }
    }
    assert_eq!(count, expected);
}

macro_rules! specimen {
    ($name:ident, $bytes:expr, $count:literal) => {
        #[test]
        fn $name() {
            check($bytes, $count);
        }
    };
}
specimen!(
    m01a,
    include_bytes!("../../../../corpus/alibre/M01a.AD_ASM"),
    1
);
specimen!(
    m02a,
    include_bytes!("../../../../corpus/alibre/M02a.AD_ASM"),
    2
);
specimen!(
    m02b,
    include_bytes!("../../../../corpus/alibre/M02b.AD_ASM"),
    2
);
specimen!(
    m03a,
    include_bytes!("../../../../corpus/alibre/M03a.AD_ASM"),
    1
);
specimen!(
    m03b,
    include_bytes!("../../../../corpus/alibre/M03b.AD_ASM"),
    1
);
specimen!(
    m04a,
    include_bytes!("../../../../corpus/alibre/M04a.AD_ASM"),
    1
);
specimen!(
    m04b,
    include_bytes!("../../../../corpus/alibre/M04b.AD_ASM"),
    1
);
specimen!(
    m05a,
    include_bytes!("../../../../corpus/alibre/M05a.AD_ASM"),
    1
);
specimen!(
    p01a,
    include_bytes!("../../../../corpus/alibre/P01a.AD_PRT"),
    1
);
specimen!(
    p03a,
    include_bytes!("../../../../corpus/alibre/P03a.AD_PRT"),
    1
);
specimen!(
    p04d,
    include_bytes!("../../../../corpus/alibre/P04d.AD_PRT"),
    1
);
specimen!(
    p04e,
    include_bytes!("../../../../corpus/alibre/P04e.AD_PRT"),
    1
);
specimen!(
    p10a,
    include_bytes!("../../../../corpus/alibre/P10a.AD_PRT"),
    0
);
specimen!(
    p10b,
    include_bytes!("../../../../corpus/alibre/P10b.AD_PRT"),
    0
);
specimen!(
    p16a,
    include_bytes!("../../../../corpus/alibre/P16a.AD_PRT"),
    1
);
specimen!(
    t01a,
    include_bytes!("../../../../corpus/alibre/T01a.AD_PRT"),
    1
);
specimen!(
    t02a,
    include_bytes!("../../../../corpus/alibre/T02a.AD_PRT"),
    1
);
specimen!(
    t03a,
    include_bytes!("../../../../corpus/alibre/T03a.AD_PRT"),
    3
);
specimen!(
    t03b,
    include_bytes!("../../../../corpus/alibre/T03b.AD_PRT"),
    3
);
specimen!(
    t04a,
    include_bytes!("../../../../corpus/alibre/T04a.AD_PRT"),
    3
);
specimen!(
    t04b,
    include_bytes!("../../../../corpus/alibre/T04b.AD_PRT"),
    3
);
specimen!(
    t05a,
    include_bytes!("../../../../corpus/alibre/T05a.AD_PRT"),
    2
);
specimen!(
    t05b,
    include_bytes!("../../../../corpus/alibre/T05b.AD_PRT"),
    2
);
specimen!(
    t05c,
    include_bytes!("../../../../corpus/alibre/T05c.AD_PRT"),
    2
);
specimen!(
    asm_box,
    include_bytes!("../../../../corpus/alibre/asm_box.AD_PRT"),
    1
);
specimen!(
    asm_cylinder,
    include_bytes!("../../../../corpus/alibre/asm_cylinder.AD_PRT"),
    1
);
specimen!(
    asm_nested,
    include_bytes!("../../../../corpus/alibre/asm_nested.AD_ASM"),
    3
);
specimen!(
    asm_repeat,
    include_bytes!("../../../../corpus/alibre/asm_repeat.AD_ASM"),
    2
);
specimen!(
    asm_rotated,
    include_bytes!("../../../../corpus/alibre/asm_rotated.AD_ASM"),
    2
);
specimen!(
    asm_two,
    include_bytes!("../../../../corpus/alibre/asm_two.AD_ASM"),
    2
);
specimen!(
    box_part,
    include_bytes!("../../../../corpus/alibre/box.AD_PRT"),
    1
);
specimen!(
    box_hole,
    include_bytes!("../../../../corpus/alibre/box_hole.AD_PRT"),
    1
);
specimen!(
    cone,
    include_bytes!("../../../../corpus/alibre/cone.AD_PRT"),
    0
);
specimen!(
    cylinder,
    include_bytes!("../../../../corpus/alibre/cylinder.AD_PRT"),
    1
);
specimen!(
    cylinder_fillet,
    include_bytes!("../../../../corpus/alibre/cylinder_fillet.AD_PRT"),
    1
);
specimen!(
    loft,
    include_bytes!("../../../../corpus/alibre/loft.AD_PRT"),
    0
);
specimen!(
    smp_box,
    include_bytes!("../../../../corpus/alibre/smp_box.AD_SMP"),
    1
);
specimen!(
    sub3,
    include_bytes!("../../../../corpus/alibre/sub3.AD_ASM"),
    2
);
specimen!(
    top_flex,
    include_bytes!("../../../../corpus/alibre/top_flex.AD_ASM"),
    2
);
specimen!(
    top_nested_hidden,
    include_bytes!("../../../../corpus/alibre/top_nested_hidden.AD_ASM"),
    2
);
specimen!(
    top_two_subs,
    include_bytes!("../../../../corpus/alibre/top_two_subs.AD_ASM"),
    2
);
specimen!(
    varfillet_forward,
    include_bytes!("../../../../corpus/alibre/varfillet_forward.AD_PRT"),
    1
);
specimen!(
    varfillet_reversed,
    include_bytes!("../../../../corpus/alibre/varfillet_reversed.AD_PRT"),
    1
);
specimen!(
    varfillet_revolve,
    include_bytes!("../../../../corpus/alibre/varfillet_revolve.AD_PRT"),
    0
);

#[test]
fn box_dimension_points_use_millimetres_in_the_annotation_plane() {
    let result = super::decode(super::BOX);
    let parameter = result
        .ir()
        .design
        .parameters
        .iter()
        .find(|parameter| {
            parameter
                .name
                .as_ref()
                .is_some_and(|name| name.as_str() == "D1")
        })
        .unwrap();
    let (_, NativeOption::List(annotations)) = parameter
        .native_options
        .iter()
        .find(|(key, _)| key.as_str() == "alibre:dimension-placements")
        .unwrap()
    else {
        panic!("dimension placements")
    };
    let NativeOption::List(values) = &annotations[0] else {
        panic!("placement")
    };
    for (value, expected) in values[1..]
        .iter()
        .zip([[0.0, 10.0], [10.0, 10.0], [5.0, 20.0]])
    {
        let NativeOption::Point(point) = value else {
            panic!("point")
        };
        let point = cadmpeg_core::serde_erase::json::to_value(point).unwrap();
        assert_eq!(
            point,
            cadmpeg_core::json!({"x": expected[0], "y": expected[1], "z": 0.0})
        );
    }
}
