use crate::families::b2::records::b2_plane_carriers;

fn stream(selector: u8, values: &[f64], width: u8, flag: u8) -> Vec<u8> {
    let payload_len = u8::try_from(2 + 8 * values.len()).expect("bounded fixture lane");
    let mut bytes = vec![0xb1 + width, flag, 0x27, payload_len, 0x05];
    bytes.extend(std::iter::repeat_n(0, usize::from(width - 1)));
    bytes.extend([0xb4, selector]);
    for value in values {
        bytes.extend(value.to_le_bytes());
    }
    bytes
}

#[test]
fn plane_layouts_require_unit_directions_and_ordered_parameter_rectangles() {
    for (selector, values) in [
        (0xec, vec![10.0, 20.0, 5.0, -2.0, -2.0, 3.0]),
        (0xdc, vec![10.0, 20.0, -2.0, 5.0, 3.0, -2.0]),
        (0xe4, vec![10.0, 20.0, 2.0, -2.0, 5.0, -2.0, 3.0]),
        (0xd4, vec![10.0, 20.0, 0.0, -2.0, 5.0, -2.0, 3.0]),
        (0xc4, vec![10.0, 20.0, 1.0, 1.0, -2.0, 5.0, -2.0, 3.0]),
        (0xe4, vec![10.0, 20.0, 1.0, 0.0, -2.0, 5.0, -2.0, 3.0]),
        (0xd8, vec![10.0, 20.0, 30.0, 5.0, -2.0, -2.0, 3.0]),
        (0xd8, vec![10.0, 20.0, 30.0, -2.0, 5.0, 3.0, -2.0]),
        (0xd8, vec![10.0, 20.0, 30.0, -2.0, 5.0, -2.0]),
        (0xd8, vec![10.0, 20.0, 30.0, 0.0, -2.0, 5.0, -2.0, 3.0]),
        (0xd8, vec![10.0, 20.0, 30.0, f64::NAN, 5.0, -2.0, 3.0]),
    ] {
        assert!(b2_plane_carriers(&stream(selector, &values, 1, 3)).is_empty());
    }
}
