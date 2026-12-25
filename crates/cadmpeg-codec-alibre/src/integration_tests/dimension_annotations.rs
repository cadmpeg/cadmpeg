// SPDX-License-Identifier: Apache-2.0
use cadmpeg_ir::design::options::NativeOption;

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
