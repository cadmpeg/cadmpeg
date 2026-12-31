// SPDX-License-Identifier: Apache-2.0

use super::allfeatur_row;

pub(crate) const XY: [f64; 12] = [1., 0., 0., 0., 1., 0., 0., 0., 1., 0., 0., 0.];

/// A feature row of a datum class, with the header that a stored row has.
pub(crate) fn datum_row(feature: u8, class: u32) -> Vec<u8> {
    let mut row = allfeatur_row(feature, [0xeb, 0x04], class, &[]);
    row.splice(
        3..10,
        [
            0x00,
            if class == 949 { 0x08 } else { 0x10 },
            0x01,
            0x00,
            0xe5,
        ],
    );
    row
}

/// An active-entity group whose first entity is a named composite curve.
pub(crate) fn curve_group(feature: u8) -> Vec<u8> {
    let mut b = vec![0xe2, feature, 0xf6, 0x00];
    b.extend(b"\xe0\x00entity_ptr(compcrv)\0\xe3\xe0\x01id\0\x04\xe0\x01type\0\x29\xe0\x00gen_info\0\xe2");
    b
}

/// A positional coordinate-system group of feature 3.
pub(crate) fn positional_coordinate_entity(values: [f64; 12]) -> Vec<u8> {
    let mut b = b"\xe2\x03\xf6\x00\xf7\x23\xe3\x04\x12\xe2\x18\xf7\x28\xf6\xf6\x18".to_vec();
    scalars(&mut b, &values);
    b.extend(b"\x10\x00\x03\xe3\x22CS1\0");
    b
}

pub(crate) fn coordinate_entity(values: [f64; 12]) -> Vec<u8> {
    let mut b=b"\xe2\x03\xf6\x00\xe0\x00entity_ptr(coord_sys)\0\xe3\xe0\x01id\0\x04\xe0\x01type\0\x12\xe0\x00gen_info\0\xe2\xe0\x01color\0\x18\xe0\x01sys_type\0\xf1\xf6\xe0\x01ref_csys_type\0\xf6\xe0\x02radius\0\x18\xe0\x02local_sys\0\xf9\x04\x03".to_vec();
    scalars(&mut b, &values);
    b.extend(b"\xe0\x02length\0\x10\xe0\x01disp_flags\0\x00\xe0\x01feat_id\0\x03");
    b
}

fn number(b: &mut Vec<u8>, n: u32) {
    if n < 128 {
        b.push(u8::try_from(n).unwrap());
    } else {
        b.extend([
            0x80 | u8::try_from(n >> 8).unwrap(),
            u8::try_from(n & 255).unwrap(),
        ]);
    }
}
pub(crate) fn scalars(b: &mut Vec<u8>, values: &[f64]) {
    for value in values {
        b.push(0xed);
        b.extend(value.to_be_bytes());
    }
}
pub(crate) fn named_table(values: [f64; 12], kind: u32) -> Vec<u8> {
    let mut b = b"\xe0\x00feat_defs_923\0\xf8\x01\xf7\x02\xfb\xe3\xe0\x01id\0\x01\xe0\x01symbol_key\0\xf6\xe0\x01model_type\0\x02\xe0\x00group_info_ptr\0\xe1\xe0\x00place_rec_ptr\0\xe3\xe0\x02local_sys\0\xf9\x04\x03".to_vec();
    scalars(&mut b, &values);
    b.extend(b"\xe0\x01own_ref_id\0\xf6\xe0\x01orient\0\x00\xe0\x00place_instruction_ptrs\0\xf8\x01\xf7\x0b\xfb\xe3\xe0\x01type\0");
    number(&mut b, kind);
    b.extend(b"\xe0\x02offset\0\x18\xe0\x01dim_id\0\xf6\xe0\x01ref_id\0\xf6\xe0\x01geometry1_id\0\xf6\xe0\x01geometry2_id\0\x02\xe0\x01memb_num1\0\x00\xe0\x01memb_num2\0\x00\xe0\x01attr\0\xf8\x01\x00\xe0\x00plin_info_arr\0\xf8\x01\xf7\x15\xfb\xe3\xe0\x01type\0\x06\xe0\x00data(plin_info_ui_step)\0\xe3\xe0\x01attr\0\x00\xe0\x00trf_arr\0\xf8\x01\xf7\x1f\xfb\xe3\xe0\x01type\0\x0b\xe0\x01key\0\xf6\xe0\x01idx\0\x00\xe0\x02transf\0\xf9\x04\x03");
    scalars(&mut b, &values);
    b
}

pub(crate) fn positional_table(
    class: u32,
    values: [f64; 12],
    inputs: &[(u32, f64, Option<u32>)],
) -> Vec<u8> {
    let mut b = named_table(XY, 515);
    b.extend(b"\xe0\x00feat_defs_");
    b.extend(class.to_string().bytes());
    b.push(0);
    b.extend(b"\xf8\x01\xf7\x45\xfb\xe3\xf7\x03\x03\xf6\x02\xe1\xe3");
    definition_body(&mut b, class, values, inputs);
    b
}

fn definition_body(
    b: &mut Vec<u8>,
    class: u32,
    values: [f64; 12],
    inputs: &[(u32, f64, Option<u32>)],
) {
    scalars(b, &values);
    b.extend(b"\xf6\x00\xf8");
    number(b, u32::try_from(inputs.len()).unwrap());
    b.extend(b"\xf7\x0b\xfb\xe3\xf7\x0c");
    for (n, (kind, value, parent)) in inputs.iter().enumerate() {
        if n > 0 {
            b.push(0xe3);
        }
        number(b, *kind);
        scalars(b, &[*value]);
        b.extend(b"\xf6\xf6");
        match parent {
            Some(parent) => number(b, *parent),
            None => b.push(0xf6),
        }
        b.extend(b"\x04\x00\x00\x00");
        if *kind == 803 {
            b.extend(b"\x18\xe4");
        } else {
            b.extend(b"\xf8\x00");
        }
    }
    b.extend(b"\xf8\x01\xf7\x1f\xfb\xe3\xf7\x20");
    number(
        b,
        match class {
            923 => 11,
            931 => 7,
            _ => 8,
        },
    );
    b.extend(b"\xf6\x00");
    scalars(b, &values);
}

/// The class-923 table with its named first plane and one positional plane.
pub(crate) fn plane_table(
    feature: u8,
    values: [f64; 12],
    inputs: &[(u32, f64, Option<u32>)],
) -> Vec<u8> {
    let mut b = named_table(XY, 515);
    let count = b"\xe0\x00feat_defs_923\0\xf8".len();
    b[count] = 2;
    b.extend([0xe3, feature, 0xf6, 0x02, 0xe1, 0xe3]);
    definition_body(&mut b, 923, values, inputs);
    b
}
