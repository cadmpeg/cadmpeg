// SPDX-License-Identifier: Apache-2.0

/// One `tab_cyl` row with a control-point directrix. The default row sweeps the
/// arch `(0, 0)`, `(0, 4)`, `(8, 4)`, `(8, 0)` from `v = -5` to `v = 2`. Its frame
/// puts local y on model -z and the sweep on model y.
#[derive(Clone)]
pub(crate) struct TabCylRow {
    pub(crate) named: [bool; 2],
    pub(crate) color: bool,
    pub(crate) ranges: [f64; 4],
    pub(crate) corners: [[f64; 3]; 2],
    pub(crate) local_system: [f64; 12],
    pub(crate) flip: u8,
    pub(crate) params: [u8; 4],
    pub(crate) count: Vec<u8>,
    pub(crate) points: [[f64; 3]; 4],
    pub(crate) repeated_reference: u8,
    pub(crate) after_points: Vec<u8>,
}

impl Default for TabCylRow {
    fn default() -> Self {
        Self {
            named: [false; 2],
            color: false,
            ranges: [0.0, -5.0, 1.0, 2.0],
            corners: [[10.0, 15.0, 27.0], [18.0, 22.0, 30.0]],
            local_system: [
                1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, -1.0, 0.0, 10.0, 20.0, 30.0,
            ],
            flip: 1,
            params: [0x18, 0xe6, 0x0f, 0xe6],
            count: vec![4],
            points: [
                [0.0, 0.0, 0.0],
                [0.0, 4.0, 0.0],
                [8.0, 4.0, 0.0],
                [8.0, 0.0, 0.0],
            ],
            repeated_reference: 42,
            after_points: Vec::new(),
        }
    }
}

pub(crate) fn scalars(values: impl IntoIterator<Item = f64>) -> Vec<u8> {
    values
        .into_iter()
        .flat_map(|value| std::iter::once(0xed).chain(value.to_be_bytes()))
        .collect()
}

impl TabCylRow {
    pub(crate) fn body(&self) -> Vec<u8> {
        let [surface, curve] = self.named;
        let label = |named: bool, text: &[u8]| if named { text.to_vec() } else { Vec::new() };
        let [first, rest @ ..] = self.points;
        let mut bytes = scalars(
            self.ranges
                .into_iter()
                .chain(self.corners.into_iter().flatten()),
        );
        bytes.extend(label(surface, b"\xe0\x00srf_prim_ptr(tab_cyl)\0"));
        bytes.push(0xe3);
        bytes.extend(label(surface, b"\xe0\x02local_sys\0\xf9\x04\x03"));
        bytes.extend(scalars(self.local_system));
        bytes.extend(label(curve, b"\xe0\x00curve(b_spline)\0"));
        bytes.push(0xe3);
        bytes.extend(label(curve, b"\xe0\x01id\0"));
        bytes.push(0x7b);
        bytes.extend(label(curve, b"\xe0\x01type\0"));
        bytes.push(19);
        bytes.extend(label(curve, b"\xe0\x00gen_info\0"));
        bytes.push(0xe2);
        if self.color {
            bytes.extend(label(curve, b"\xe0\x01color\0"));
            bytes.push(10);
        }
        bytes.extend(label(curve, b"\xe0\x01flip\0\xf1"));
        bytes.push(self.flip);
        bytes.extend(label(curve, b"\xe0\x01tan_cond\0"));
        bytes.push(0);
        bytes.extend(label(curve, b"\xe0\x01degree\0"));
        bytes.push(3);
        bytes.extend(label(curve, b"\xe0\x02params\0\xf8\x08"));
        bytes.extend(self.params);
        bytes.extend(label(curve, b"\xe0\x00c_pnts\0"));
        bytes.push(0xf8);
        bytes.extend(&self.count);
        bytes.extend([0xf7, 42, 0xfb, 0xe2]);
        if curve {
            bytes.extend(b"\xe0\x02dum_array\0\xf8\x03");
        } else {
            bytes.extend([0xf7, 43]);
        }
        bytes.extend(scalars(first));
        bytes.extend([0xf1, 0xf7, self.repeated_reference]);
        for point in rest {
            bytes.push(0xe2);
            bytes.extend(scalars(point));
        }
        bytes.extend(&self.after_points);
        if curve {
            bytes.extend(b"\xe0\x01max_deg_fast_eval\0\xf2\xf6\xf2\xf7\x0e");
        } else {
            bytes.extend([0xf2, 0xf7, 44, 0xf6]);
        }
        bytes.push(0xe3);
        bytes
    }
}
