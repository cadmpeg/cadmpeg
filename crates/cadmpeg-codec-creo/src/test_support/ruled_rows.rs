// SPDX-License-Identifier: Apache-2.0

#[derive(Clone)]
pub(crate) enum Rail {
    Line {
        ends: [[f64; 3]; 2],
        flip: u8,
    },
    Arc {
        center: [f64; 3],
        radius: f64,
        ends: [[f64; 3]; 2],
        bounds: [Vec<u8>; 2],
        flip: u8,
    },
}

impl Rail {
    pub(crate) fn lower_line(flip: u8) -> Self {
        let mut ends = [[4.0, 0.0, 0.0], [0.0, 4.0, 0.0]];
        if flip == 0xf6 {
            ends.reverse();
        }
        Self::Line { ends, flip }
    }

    pub(crate) fn upper_arc() -> Self {
        Self::Arc {
            center: [0.0, 0.0, 6.0],
            radius: 2.0,
            ends: [[2.0, 0.0, 6.0], [0.0, 2.0, 6.0]],
            bounds: [vec![0x18], vec![0x12]],
            flip: 0x01,
        }
    }
}

fn field(out: &mut Vec<u8>, labelled: bool, kind: u8, name: &str) {
    if labelled {
        out.extend_from_slice(&[0xe0, kind]);
        out.extend_from_slice(name.as_bytes());
        out.push(0);
    }
}

fn scalar(out: &mut Vec<u8>, value: f64) {
    if value == 0.0 {
        out.push(0x18);
    } else {
        out.push(0xed);
        out.extend_from_slice(&value.to_be_bytes());
    }
}

fn point(out: &mut Vec<u8>, labelled: bool, name: &str, value: [f64; 3]) {
    field(out, labelled, 2, name);
    out.extend_from_slice(&[0xf8, 3]);
    for value in value {
        scalar(out, value);
    }
}

fn rail(out: &mut Vec<u8>, labelled: bool, number: usize, value: &Rail) {
    let (family, flip, ends) = match value {
        Rail::Line { ends, flip } => ("line", flip, ends),
        Rail::Arc { ends, flip, .. } => ("arc_z", flip, ends),
    };
    field(out, labelled, 0, &format!("curve_{number}({family})"));
    if labelled {
        out.extend_from_slice(&[0xf1, 0xe3]);
    }
    field(out, labelled, 1, "id");
    out.push(7);
    if matches!(value, Rail::Arc { .. }) {
        field(out, labelled, 1, "type");
        out.push(15);
    }
    field(out, labelled, 0, "gen_info");
    out.push(0xe2);
    field(out, labelled, 1, "flip");
    out.extend_from_slice(&[0xf1, *flip]);
    if let Rail::Arc { center, radius, .. } = value {
        point(out, labelled, "center", *center);
        field(out, labelled, 2, "radius");
        scalar(out, *radius);
    }
    let [first, second] = *ends;
    point(out, labelled, "end1", first);
    point(out, labelled, "end2", second);
    if let Rail::Arc {
        bounds: [start, end],
        ..
    } = value
    {
        field(out, labelled, 2, "t0");
        out.extend_from_slice(start);
        field(out, labelled, 2, "t1");
        out.extend_from_slice(end);
        field(out, labelled, 2, "z_vec");
        out.extend_from_slice(&[0xf8, 3, 0x18, 0x18, 0x0f]);
    }
}

pub(crate) fn surface_row(id: u8, labelled: bool, rails: &[Rail; 2]) -> Vec<u8> {
    let mut out = vec![id, 0x2a, 4, 1, 0, 0];
    if labelled {
        out.extend_from_slice(b"\xe0\x00srf_prim_ptr(ruled_srf)\x00\xe3");
    }
    field(&mut out, labelled, 2, "local_sys");
    if labelled {
        out.extend_from_slice(&[0xf9, 4, 3]);
    }
    out.extend_from_slice(&[0x0f, 0x18, 0xe5, 0x0f, 0x18, 0xe5, 0x0f, 0x18, 0xe5]);
    field(&mut out, labelled, 2, "height");
    out.extend_from_slice(&[0x18, 0xe3]);
    let [first, second] = rails;
    rail(&mut out, labelled, 1, first);
    out.push(0xe3);
    rail(&mut out, labelled, 2, second);
    out.push(0xe3);
    out
}
