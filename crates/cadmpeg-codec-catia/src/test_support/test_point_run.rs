// SPDX-License-Identifier: Apache-2.0
//! Point-run stores of closed cylinders with their display triangles.
//!
//! The cylinder has radius 10, height 4, and the axis `+z`. Two generator lines
//! divide its side into a `+y` face and a `-y` face.

use crate::layout::analytic_surface_cylinder as cylinder_row;
use crate::layout::analytic_surface_plane as plane_row;
use crate::layout::freeform_surface_core as freeform_row;

/// Corner names of the display mesh: `A` at `+x`, `N` at `+y`, `B` at `-x`,
/// `S` at `-y`; `0` at the bottom, `1` at the top.
const A0: u8 = 0;
const N0: u8 = 1;
const B0: u8 = 2;
const S0: u8 = 3;
const A1: u8 = 4;
const N1: u8 = 5;
const B1: u8 = 6;
const S1: u8 = 7;

/// Face rows: bottom, top, `+y` side, `-y` side.
pub(crate) const FACE_COUNT: usize = 4;
/// The chord of a quarter turn leaves the circle by less than this value.
pub(crate) const SAG: f32 = 3.0;

/// The curve body of one edge support row.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Support {
    Line,
    /// Center height of a radius-10 circle.
    Circle(f32),
    Spline,
}

/// One cylinder store. Each field can be changed before `streams`.
pub(crate) struct CylinderStore {
    pub(crate) origin: [f32; 3],
    pub(crate) edges: Vec<(Vec<u8>, Support)>,
    pub(crate) vertices: Vec<u8>,
    /// Another value than 10 makes the side a cone.
    pub(crate) top_radius: f32,
    /// The `+y` side face stores a freeform core.
    pub(crate) freeform_side: bool,
}

impl CylinderStore {
    /// The `N0` corner is a vertex, so two edges of the bottom circle store
    /// their ends only.
    pub(crate) fn new(origin: [f32; 3]) -> Self {
        Self {
            origin,
            edges: vec![
                (vec![A0, N0], Support::Circle(0.0)),
                (vec![N0, B0], Support::Circle(0.0)),
                (vec![B0, S0, A0], Support::Circle(0.0)),
                (vec![A1, N1, B1], Support::Circle(4.0)),
                (vec![B1, S1, A1], Support::Circle(4.0)),
                (vec![A0, A1], Support::Line),
                (vec![B0, B1], Support::Line),
            ],
            vertices: vec![A0, N0, B0, A1, B1],
            top_radius: 10.0,
            freeform_side: false,
        }
    }

    fn point(&self, corner: u8) -> [f32; 3] {
        let z = if corner < 4 { 0.0 } else { 4.0 };
        let radius = self.radius_at(z);
        let [x, y] = match corner % 4 {
            0 => [radius, 0.0],
            1 => [0.0, radius],
            2 => [-radius, 0.0],
            _ => [0.0, -radius],
        };
        self.at([x, y, z])
    }

    fn radius_at(&self, height: f32) -> f32 {
        if height > 0.0 {
            self.top_radius
        } else {
            10.0
        }
    }

    fn at(&self, [x, y, z]: [f32; 3]) -> [f32; 3] {
        [self.origin[0] + x, self.origin[1] + y, self.origin[2] + z]
    }

    /// The main data stream and the surface stream of `stores`, in order.
    pub(crate) fn streams(stores: &[Self]) -> (Vec<u8>, Vec<u8>) {
        let mut main = Vec::new();
        let mut surfaces = Vec::new();
        for store in stores {
            store.append_main(&mut main);
            store.append_surfaces(&mut surfaces);
        }
        (main, surfaces)
    }

    fn append_main(&self, main: &mut Vec<u8>) {
        main.extend([0xff, 0xff, 0x02, 0x00, 0x01, 8, 8, 0, 0, 0, 1]);
        for corner in A0..=S1 {
            le(&self.point(corner), main);
        }
        le(&[SAG], main);
        main.extend([0x00, 0x04, 0x02, 0x0a, 4]);
        for fan in [
            vec![A0, S0, B0, N0],
            vec![A1, N1, B1, S1],
            vec![N0, B0, B1, N1, A1, A0],
            vec![S0, A0, A1, S1, B1, B0],
        ] {
            let count = u8::try_from(fan.len()).expect("fan length");
            main.extend([0x01, 0x44, 1, 0xff, count, 0, 0, 0, count]);
            main.extend(fan);
        }
        for _ in 0..FACE_COUNT {
            main.extend([0x30, 0x04, 0x04, 0xff, 0x01, 0x02, 0x03, 0x04]);
        }
        main.extend([0x01, 0x01, u8::try_from(self.edges.len()).expect("rows")]);
        for (run, _) in &self.edges {
            main.extend([0x03, u8::try_from(run.len()).expect("samples"), 0x01]);
            for corner in run {
                le(&self.point(*corner), main);
            }
        }
        main.extend([0x10, 0x24, 0x04, 0xff, 0xff, 0x00, 0x00, 0x00]);
        main.extend([0x01, 0x06, u8::try_from(self.vertices.len()).expect("rows")]);
        for corner in &self.vertices {
            main.extend([0x05, 0x08, 0x01]);
            le(&self.point(*corner), main);
        }
    }

    fn append_surfaces(&self, surfaces: &mut Vec<u8>) {
        surfaces.extend(self.plane(1, 0.0, 0xff));
        surfaces.extend(self.plane(2, 4.0, 0x01));
        surfaces.extend(if self.freeform_side {
            self.freeform(3)
        } else {
            self.side(3, 5.0)
        });
        surfaces.extend(self.side(4, -5.0));
        for (index, (_, support)) in self.edges.iter().enumerate() {
            surfaces.push(0x52);
            surfaces.extend(tag(10 + index));
            match support {
                Support::Line => surfaces.extend([0x02, 0x00, 0x33, 0x36]),
                Support::Circle(height) => {
                    surfaces.extend([0x12, 0x00, 0x33, 0x37]);
                    be(&self.at([0.0, 0.0, *height]), surfaces);
                    be(&[self.radius_at(*height)], surfaces);
                }
                Support::Spline => surfaces.extend([0x00, 0x00]),
            }
        }
        for index in 0..self.vertices.len() {
            surfaces.push(0x54);
            surfaces.extend(tag(100 + index));
            surfaces.extend([0x00, 0x00]);
        }
    }

    fn bounds(&self, center: [f32; 3], half: [f32; 3]) -> Vec<u8> {
        let center = self.at(center);
        let mut bytes = Vec::new();
        le(&center, &mut bytes);
        le(&half, &mut bytes);
        le(&center, &mut bytes);
        le(&[20.0], &mut bytes);
        bytes
    }

    fn plane(&self, name: usize, height: f32, sense: u8) -> Vec<u8> {
        let mut row = tag(name).to_vec();
        row.extend([0x02, 0x00, 0x33, 0x32]);
        row.extend(self.bounds([0.0, 0.0, height], [10.0, 10.0, 0.0]));
        row.push(sense);
        assert_eq!(row.len(), plane_row::LEN);
        row
    }

    /// A cylinder row, or a cone row without a half-angle.
    fn side(&self, name: usize, y: f32) -> Vec<u8> {
        let mut row = tag(name).to_vec();
        let (kind, last) = if self.top_radius == 10.0 {
            (0x33, 10.0)
        } else {
            (0x34, 360.0)
        };
        row.extend([0x1a, 0x00, 0x33, kind]);
        be(&self.at([0.0, 0.0, 0.0]), &mut row);
        be(&[0.0, 0.0, last], &mut row);
        row.extend(self.bounds([0.0, y, 2.0], [10.0, 5.0, 2.0]));
        row.push(0x01);
        assert_eq!(row.len(), cylinder_row::LEN);
        row
    }

    fn freeform(&self, name: usize) -> Vec<u8> {
        let mut row = tag(name).to_vec();
        row.extend([0x00, 0x00]);
        row.extend(self.bounds([0.0, 5.0, 2.0], [10.0, 5.0, 2.0]));
        row.push(0x01);
        assert_eq!(row.len(), freeform_row::LEN);
        row
    }
}

fn tag(value: usize) -> [u8; 4] {
    u32::try_from(value).expect("tag").to_le_bytes()
}

fn le(values: &[f32], out: &mut Vec<u8>) {
    out.extend(values.iter().flat_map(|value| value.to_le_bytes()));
}

fn be(values: &[f32], out: &mut Vec<u8>) {
    out.extend(values.iter().flat_map(|value| value.to_be_bytes()));
}
