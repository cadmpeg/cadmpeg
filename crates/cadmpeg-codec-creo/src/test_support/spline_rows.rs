// SPDX-License-Identifier: Apache-2.0

fn scalars(values: impl IntoIterator<Item = f64>) -> Vec<u8> {
    values
        .into_iter()
        .flat_map(|v| std::iter::once(0xed).chain(v.to_be_bytes()))
        .collect()
}

fn patch(u: &[f64], v: &[f64]) -> [Vec<f64>; 6] {
    [
        u.iter()
            .flat_map(|u| v.iter().flat_map(move |v| [*u, *v, 0.0]))
            .collect(),
        [1.0, 0.0, 0.0].repeat(2 * v.len()),
        [0.0, 1.0, 0.0].repeat(2 * u.len()),
        vec![0.0; 12],
        u.to_vec(),
        v.to_vec(),
    ]
}

pub(crate) fn body(named: bool, stated: [bool; 6], u: &[f64], v: &[f64]) -> Vec<u8> {
    body_with_arrays(named, stated, patch(u, v))
}

pub(crate) fn body_with_arrays(named: bool, stated: [bool; 6], arrays: [Vec<f64>; 6]) -> Vec<u8> {
    let mut bytes = scalars([0.0, 0.0, 1.0, 1.0, -0.1, -0.1, -0.1, 1.1, 1.1, 1.1]);
    if named {
        bytes.extend(b"\xe0\x00srf_prim_ptr(splsrf)\0\xe3\xe0\x01tan_cond\0\xf8\x02");
    } else {
        bytes.push(0xe3);
    }
    bytes.extend([0, 0xe4]);
    for (index, ((name, values), stated)) in [
        "i_points",
        "end_u_tangts",
        "end_v_tangts",
        "end_uv_deriv",
        "u_params",
        "v_params",
    ]
    .iter()
    .zip(arrays)
    .zip(stated)
    .enumerate()
    {
        let vector = index < 4;
        if named {
            bytes.extend([0xe0, if vector { 2 } else { 1 }]);
            bytes.extend(name.as_bytes());
            bytes.push(0);
        }
        if named || stated {
            let marker = if vector {
                if named {
                    0xf9
                } else {
                    0xfc
                }
            } else {
                0xf8
            };
            let extent =
                u8::try_from(values.len() / if vector { 3 } else { 1 }).expect("small array");
            bytes.extend([marker, extent]);
            if named && vector {
                bytes.push(3);
            }
        }
        bytes.extend(scalars(values));
    }
    if named {
        bytes.extend([0xf1, 0xf7, 4]);
    }
    bytes.push(0xe3);
    bytes
}
