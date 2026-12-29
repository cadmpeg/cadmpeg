// SPDX-License-Identifier: Apache-2.0

pub(crate) const RGB: [f64; 3] = [1.0, 0.75, 0.5];
pub(crate) const SHADING: [f64; 6] = [0.1, 0.9, 0.5, 0.2, 0.0, 0.0];
const NAMES: [&str; 6] = [
    "ambient",
    "diffuse",
    "specular",
    "spec_coef",
    "transmission",
    "reflection",
];

pub(crate) fn real(bytes: &mut Vec<u8>, value: f64) {
    bytes.push(0xed);
    bytes.extend(value.to_be_bytes());
}

fn label(bytes: &mut Vec<u8>, kind: u8, name: &str) {
    bytes.extend([0xe0, kind]);
    bytes.extend(name.as_bytes());
    bytes.push(0);
}

fn components(bytes: &mut Vec<u8>, named: bool, display: bool) {
    for (name, value) in NAMES.into_iter().zip(SHADING).take(5) {
        if named {
            label(bytes, 2, name);
        }
        real(bytes, value);
    }
    if display {
        bytes.extend(b"\xe0\x01threshold\0\x00\xe0\x01gl_ind\0\x01");
    }
    if named {
        label(bytes, 2, "highlight");
        bytes.extend(b"\xf8\x03");
    }
    bytes.extend(b"\x0f\xe5");
    if named {
        label(bytes, 2, "reflection");
    }
    real(bytes, *SHADING.last().unwrap());
}

pub(crate) fn colors(rows: &[[f64; 3]]) -> Vec<u8> {
    let mut bytes = b"\xe0\x00color_tab\0\xf8".to_vec();
    bytes.push(u8::try_from(rows.len()).unwrap());
    bytes.extend(b"\xf7\x0a\xfb");
    for (index, rgb) in rows.iter().enumerate() {
        if index == 1 {
            bytes.extend(b"\xf1\xf7\x0a");
        }
        bytes.push(0xe2);
        if index == 0 {
            label(&mut bytes, 2, "color_rgb");
            bytes.extend(b"\xf8\x03");
        }
        for value in rgb {
            real(&mut bytes, *value);
        }
        components(&mut bytes, index == 0, false);
        for name in ["bump", "decal", "texture"] {
            if index == 0 {
                label(&mut bytes, 0, name);
            }
            bytes.push(0xe1);
        }
    }
    bytes
}

pub(crate) fn elements(rows: &[(Option<u8>, [u8; 2])]) -> Vec<u8> {
    let mut bytes = b"\xe0\x00element_colors\0\xf2\xf8".to_vec();
    bytes.push(u8::try_from(rows.len()).unwrap());
    bytes.extend(b"\xf7\x16\xfb");
    for (index, (owner, pair)) in rows.iter().enumerate() {
        if index != 0 {
            bytes.extend(b"\xf3\xf7\x16");
        }
        bytes.push(0xe2);
        if index == 0 {
            label(&mut bytes, 1, "element_id");
        }
        bytes.push(owner.unwrap_or(0xf6));
        if index == 0 {
            label(&mut bytes, 1, "color_inds");
            bytes.extend(b"\xf8\x02");
        }
        bytes.extend(pair);
        if index == 0 {
            label(&mut bytes, 0, "surf_pl");
        }
        bytes.extend(b"\xf8\x02\xf7\x19\xfb\xe2");
        if index == 0 {
            label(&mut bytes, 0, "surfprop_ptr");
        } else {
            bytes.extend(b"\xf7\x1a");
        }
        bytes.extend(b"\xe1\xf1\xf7\x19\xe2\xe1");
    }
    bytes
}

pub(crate) fn display(rgb: [f64; 3], name: &str) -> Vec<u8> {
    let mut bytes = b"\xe0\x00ref_color_table\0\xe2\xe0\x00ref_color_arr\0\xf8\x01\xf7\x02\xfb\xe2\xe0\x02maximum\0\xf8\x03".to_vec();
    for value in rgb {
        real(&mut bytes, value);
    }
    components(&mut bytes, true, true);
    label(&mut bytes, 2, "bump_height");
    real(&mut bytes, 0.0);
    bytes.extend(b"\xe0\x03bump\0\xe1\xe0\x02decal_intensity\0");
    real(&mut bytes, 0.0);
    bytes.extend(b"\xe0\x03decal\0\xe1\xe0\x03texture\0\xe1\xe0\x0aname\0ref_color7\0\xe0\x01attribute\0\xf8\x02\x00\xe4\xe0\x00surfprop_ptr\0\xe1\xe0\x0alabel\0");
    bytes.extend(name.as_bytes());
    bytes.extend(b"\0\xe0\x0adescription\0\xe1\xe0\x0akeywords\0\xe1\xf3");
    bytes
}
