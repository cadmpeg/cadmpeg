// SPDX-License-Identifier: Apache-2.0
//! Neutral-binary XT node sequences built record by record, with the identity
//! of every node chosen by the caller.
//!
//! [`XtNodes`] writes the base-13006 fixed records of `parasolid.md` §5.1 and
//! §6.1–§6.4 under an embedded-schema header: the first record of each type
//! carries the unchanged-schema byte `ff`. Lengths are metres; every
//! reference is a small XMT index.

use std::collections::BTreeSet;

use crate::xt::driver::MISSING_TOLERANCE;

/// The null XMT reference.
const NULL: u16 = 1;

/// The highest node type an embedded-schema header declares.
const MAXIMUM_NODE_TYPE: u16 = 250;

/// One embedded-schema node sequence under construction.
#[derive(Debug, Default, Clone)]
pub struct XtNodes {
    nodes: Vec<u8>,
    declared: BTreeSet<u8>,
    /// Offsets of the first-use definition bytes in `nodes`.
    definitions: Vec<usize>,
    last: usize,
}

/// One fixed record under construction.
struct Record {
    bytes: Vec<u8>,
}

impl Record {
    fn new(tag: u8, len: usize, xmt: u16) -> Self {
        let mut bytes = vec![0; len];
        bytes[1] = tag;
        bytes[2..4].copy_from_slice(&xmt.to_be_bytes());
        Self { bytes }
    }

    fn reference(mut self, at: usize, value: u16) -> Self {
        self.bytes[at..at + 2].copy_from_slice(&value.to_be_bytes());
        self
    }

    fn real(mut self, at: usize, value: f64) -> Self {
        self.bytes[at..at + 8].copy_from_slice(&value.to_be_bytes());
        self
    }

    fn vector(mut self, at: usize, value: [f64; 3]) -> Self {
        for (index, component) in value.into_iter().enumerate() {
            self = self.real(at + 8 * index, component);
        }
        self
    }

    fn byte(mut self, at: usize, value: u8) -> Self {
        self.bytes[at] = value;
        self
    }

    /// A geometry record whose five common-header references are null.
    fn geometry(tag: u8, len: usize, xmt: u16, forward: bool) -> Self {
        let mut record = Self::new(tag, len, xmt);
        for at in [8, 10, 12, 14, 16] {
            record = record.reference(at, NULL);
        }
        record.byte(18, if forward { b'+' } else { b'-' })
    }
}

impl XtNodes {
    /// An empty node sequence.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    fn push(&mut self, record: &Record) -> &mut Self {
        let tag = record.bytes[1];
        let start = self.nodes.len();
        if self.declared.insert(tag) {
            self.last = start + 1;
            self.nodes.extend_from_slice(&record.bytes[..2]);
            self.definitions.push(self.nodes.len());
            self.nodes.push(0xff);
            self.nodes.extend_from_slice(&record.bytes[2..]);
        } else {
            self.last = start;
            self.nodes.extend_from_slice(&record.bytes);
        }
        self
    }

    /// Set the byte at record offset `at`, past the node type, of the fixed
    /// record pushed last.
    pub fn byte_at(&mut self, at: usize, value: u8) -> &mut Self {
        self.nodes[self.last + at] = value;
        self
    }

    /// Set the common-header sense at `+18` of the fixed record pushed last:
    /// `+` when `forward`, else `-`.
    pub fn sense(&mut self, forward: bool) -> &mut Self {
        self.byte_at(18, if forward { b'+' } else { b'-' })
    }

    /// A BODY of `body_type` (`1` solid, `2` wire, `3` sheet, `6` general)
    /// whose shell chain starts at `shell` and region chain at `region`.
    pub fn body(&mut self, xmt: u16, body_type: u8, shell: u16, region: u16) -> &mut Self {
        self.body_with_resolution(xmt, body_type, shell, region, 1.0e-8)
    }

    /// The [`Self::body`] whose `res_linear` is `linear_resolution` metres.
    pub fn body_with_resolution(
        &mut self,
        xmt: u16,
        body_type: u8,
        shell: u16,
        region: u16,
        linear_resolution: f64,
    ) -> &mut Self {
        let mut record = Record::new(12, 61, xmt);
        for at in [8, 10, 12, 14, 16, 18, 36, 38, 40, 43, 49, 51, 53, 57, 59] {
            record = record.reference(at, NULL);
        }
        self.push(
            &record
                .real(20, 1000.0)
                .real(28, linear_resolution)
                .byte(42, 1)
                .byte(45, body_type)
                .reference(47, shell)
                .reference(55, region),
        )
    }

    /// A REGION of `body` holding `shell`, solid (`b'S'`) or void (`b'V'`),
    /// between `previous` and `next` in the body's region chain.
    pub fn region(
        &mut self,
        xmt: u16,
        body: u16,
        shell: u16,
        (previous, next): (u16, u16),
        kind: u8,
    ) -> &mut Self {
        self.push(
            &Record::new(19, 19, xmt)
                .reference(8, NULL)
                .reference(10, body)
                .reference(12, next)
                .reference(14, previous)
                .reference(16, shell)
                .byte(18, kind),
        )
    }

    /// A body-shape SHELL whose face chain starts at `first_face`.
    pub fn shell(&mut self, xmt: u16, body: u16, region: u16, first_face: u16) -> &mut Self {
        self.push(
            &Record::new(13, 24, xmt)
                .reference(8, NULL)
                .reference(10, body)
                .reference(12, NULL)
                .reference(14, first_face)
                .reference(16, NULL)
                .reference(18, NULL)
                .reference(20, region)
                .reference(22, NULL),
        )
    }

    /// A FACE in its shell's face chain, forward or reversed against its
    /// surface, whose attribute chain starts at `attributes`.
    #[allow(clippy::too_many_arguments)]
    pub fn face(
        &mut self,
        xmt: u16,
        shell: u16,
        first_loop: u16,
        surface: u16,
        forward: bool,
        (next_face, previous_face): (u16, u16),
        attributes: u16,
    ) -> &mut Self {
        let mut record = Record::new(14, 39, xmt)
            .reference(8, attributes)
            .real(10, MISSING_TOLERANCE)
            .reference(18, next_face)
            .reference(20, previous_face)
            .reference(22, first_loop)
            .reference(24, shell)
            .reference(26, surface)
            .byte(28, if forward { b'+' } else { b'-' });
        for at in [29, 31, 33, 35, 37] {
            record = record.reference(at, NULL);
        }
        self.push(&record)
    }

    /// A LOOP of `face` starting at `fin`.
    pub fn loop_(&mut self, xmt: u16, fin: u16, face: u16, next_loop: u16) -> &mut Self {
        self.push(
            &Record::new(15, 16, xmt)
                .reference(8, NULL)
                .reference(10, fin)
                .reference(12, face)
                .reference(14, next_loop),
        )
    }

    /// A FIN. `vertex` is the vertex at the FIN's end; `forward` states the
    /// FIN's sense against its edge.
    #[allow(clippy::too_many_arguments)]
    pub fn fin(
        &mut self,
        xmt: u16,
        owner: u16,
        forward_fin: u16,
        backward_fin: u16,
        vertex: u16,
        other_fin: u16,
        edge: u16,
        forward: bool,
    ) -> &mut Self {
        self.push(
            &Record::new(17, 23, xmt)
                .reference(4, NULL)
                .reference(6, owner)
                .reference(8, forward_fin)
                .reference(10, backward_fin)
                .reference(12, vertex)
                .reference(14, other_fin)
                .reference(16, edge)
                .reference(18, NULL)
                .reference(20, NULL)
                .byte(22, if forward { b'+' } else { b'-' }),
        )
    }

    /// An EDGE whose canonical FIN is `fin`, on `curve`.
    pub fn edge(&mut self, xmt: u16, fin: u16, curve: u16) -> &mut Self {
        let mut record = Record::new(16, 32, xmt)
            .reference(8, NULL)
            .real(10, MISSING_TOLERANCE)
            .reference(18, fin);
        for at in [20, 22, 26, 28, 30] {
            record = record.reference(at, NULL);
        }
        self.push(&record.reference(24, curve))
    }

    /// A tolerant EDGE whose canonical FIN is `fin`: its curve is null and its
    /// tolerance is `tolerance` metres.
    pub fn tolerant_edge(&mut self, xmt: u16, fin: u16, tolerance: f64) -> &mut Self {
        let mut record = Record::new(16, 32, xmt)
            .reference(8, NULL)
            .real(10, tolerance)
            .reference(18, fin);
        for at in [20, 22, 24, 26, 28, 30] {
            record = record.reference(at, NULL);
        }
        self.push(&record)
    }

    /// A VERTEX at `point`.
    pub fn vertex(&mut self, xmt: u16, fin: u16, point: u16) -> &mut Self {
        self.push(
            &Record::new(18, 28, xmt)
                .reference(8, NULL)
                .reference(10, fin)
                .reference(12, NULL)
                .reference(14, NULL)
                .reference(16, point)
                .real(18, MISSING_TOLERANCE)
                .reference(26, NULL),
        )
    }

    /// A POINT at `xyz` metres.
    pub fn point(&mut self, xmt: u16, xyz: [f64; 3]) -> &mut Self {
        self.push(
            &Record::new(29, 40, xmt)
                .reference(8, NULL)
                .reference(10, NULL)
                .reference(12, NULL)
                .reference(14, NULL)
                .vector(16, xyz),
        )
    }

    /// A PLANE.
    pub fn plane(
        &mut self,
        xmt: u16,
        origin: [f64; 3],
        normal: [f64; 3],
        x_axis: [f64; 3],
    ) -> &mut Self {
        self.push(
            &Record::geometry(50, 91, xmt, true)
                .vector(19, origin)
                .vector(43, normal)
                .vector(67, x_axis),
        )
    }

    /// A LINE.
    pub fn line(&mut self, xmt: u16, point: [f64; 3], direction: [f64; 3]) -> &mut Self {
        self.push(
            &Record::geometry(30, 67, xmt, true)
                .vector(19, point)
                .vector(43, direction),
        )
    }

    /// A CIRCLE.
    pub fn circle(
        &mut self,
        xmt: u16,
        center: [f64; 3],
        normal: [f64; 3],
        x_axis: [f64; 3],
        radius: f64,
    ) -> &mut Self {
        self.push(
            &Record::geometry(31, 99, xmt, true)
                .vector(19, center)
                .vector(43, normal)
                .vector(67, x_axis)
                .real(91, radius),
        )
    }

    /// An ELLIPSE.
    #[allow(clippy::too_many_arguments)]
    pub fn ellipse(
        &mut self,
        xmt: u16,
        center: [f64; 3],
        normal: [f64; 3],
        x_axis: [f64; 3],
        major: f64,
        minor: f64,
    ) -> &mut Self {
        self.push(
            &Record::geometry(32, 107, xmt, true)
                .vector(19, center)
                .vector(43, normal)
                .vector(67, x_axis)
                .real(91, major)
                .real(99, minor),
        )
    }

    /// A CYLINDER.
    pub fn cylinder(
        &mut self,
        xmt: u16,
        origin: [f64; 3],
        axis: [f64; 3],
        radius: f64,
        x_axis: [f64; 3],
    ) -> &mut Self {
        self.push(
            &Record::geometry(51, 99, xmt, true)
                .vector(19, origin)
                .vector(43, axis)
                .real(67, radius)
                .vector(75, x_axis),
        )
    }

    /// A CONE whose half-angle has sine `sin_half` and cosine `cos_half`.
    #[allow(clippy::too_many_arguments)]
    pub fn cone(
        &mut self,
        xmt: u16,
        origin: [f64; 3],
        axis: [f64; 3],
        radius: f64,
        sin_half: f64,
        cos_half: f64,
        x_axis: [f64; 3],
    ) -> &mut Self {
        self.push(
            &Record::geometry(52, 115, xmt, true)
                .vector(19, origin)
                .vector(43, axis)
                .real(67, radius)
                .real(75, sin_half)
                .real(83, cos_half)
                .vector(91, x_axis),
        )
    }

    /// A SPHERE.
    pub fn sphere(
        &mut self,
        xmt: u16,
        center: [f64; 3],
        radius: f64,
        axis: [f64; 3],
        x_axis: [f64; 3],
    ) -> &mut Self {
        self.push(
            &Record::geometry(53, 99, xmt, true)
                .vector(19, center)
                .real(43, radius)
                .vector(51, axis)
                .vector(75, x_axis),
        )
    }

    /// A TORUS.
    #[allow(clippy::too_many_arguments)]
    pub fn torus(
        &mut self,
        xmt: u16,
        center: [f64; 3],
        axis: [f64; 3],
        major: f64,
        minor: f64,
        x_axis: [f64; 3],
    ) -> &mut Self {
        self.push(
            &Record::geometry(54, 107, xmt, true)
                .vector(19, center)
                .vector(43, axis)
                .real(67, major)
                .real(75, minor)
                .vector(83, x_axis),
        )
    }

    /// A checked-valid `OFFSET_SURF` at signed `distance` metres from
    /// `support`, with a null scale.
    pub fn offset_surface(&mut self, xmt: u16, support: u16, distance: f64) -> &mut Self {
        self.push(
            &Record::geometry(60, 39, xmt, true)
                .byte(19, b'V')
                .reference(21, support)
                .real(23, distance)
                .real(31, MISSING_TOLERANCE),
        )
    }

    /// A `TRIMMED_CURVE` of `basis` from `points[0]` at parameter `parameters[0]`
    /// to `points[1]` at `parameters[1]`, in metres and basis units.
    pub fn trimmed_curve(
        &mut self,
        xmt: u16,
        basis: u16,
        points: [[f64; 3]; 2],
        parameters: [f64; 2],
    ) -> &mut Self {
        self.push(
            &Record::geometry(133, 85, xmt, true)
                .reference(19, basis)
                .vector(21, points[0])
                .vector(45, points[1])
                .real(69, parameters[0])
                .real(77, parameters[1]),
        )
    }

    /// An `SP_CURVE` of the two-dimensional `b_curve` on `surface`, with no
    /// original curve and a null tolerance.
    pub fn sp_curve(&mut self, xmt: u16, surface: u16, b_curve: u16) -> &mut Self {
        self.push(
            &Record::geometry(137, 33, xmt, true)
                .reference(19, surface)
                .reference(21, b_curve)
                .reference(23, NULL)
                .real(25, MISSING_TOLERANCE),
        )
    }

    /// An INTERSECTION of `surfaces` along `chart`, bounded by the limits
    /// `start` and `end`.
    pub fn intersection(
        &mut self,
        xmt: u16,
        surfaces: [u16; 2],
        chart: u16,
        (start, end): (u16, u16),
    ) -> &mut Self {
        self.push(
            &Record::geometry(38, 29, xmt, true)
                .reference(19, surfaces[0])
                .reference(21, surfaces[1])
                .reference(23, chart)
                .reference(25, start)
                .reference(27, end),
        )
    }

    /// A CHART of `points` in metres, its parameters starting at
    /// `base_parameter` and advancing by `base_scale` per metre of chord,
    /// within `chordal_error` metres, with null parameter errors.
    pub fn chart(
        &mut self,
        xmt: u16,
        (base_parameter, base_scale): (f64, f64),
        chordal_error: f64,
        points: &[[f64; 3]],
    ) -> &mut Self {
        let mut values = Vec::new();
        values.extend_from_slice(&base_parameter.to_be_bytes());
        values.extend_from_slice(&base_scale.to_be_bytes());
        values.extend_from_slice(&count_word(points.len()));
        values.extend_from_slice(&chordal_error.to_be_bytes());
        values.extend_from_slice(&0.0_f64.to_be_bytes());
        for _ in 0..2 {
            values.extend_from_slice(&MISSING_TOLERANCE.to_be_bytes());
        }
        for point in points {
            for coordinate in point {
                values.extend_from_slice(&coordinate.to_be_bytes());
            }
        }
        self.counted(40, xmt, points.len(), &values)
    }

    /// A LIMIT of `kind` at `point` metres.
    pub fn limit(&mut self, xmt: u16, kind: u8, point: [f64; 3]) -> &mut Self {
        let mut values = vec![kind];
        for coordinate in point {
            values.extend_from_slice(&coordinate.to_be_bytes());
        }
        self.counted(41, xmt, 1, &values)
    }

    /// A rolling-ball `BLEND_SURF` of `signed_radius` metres between
    /// `supports`, along `spine`, with unit thumb weights.
    pub fn blend_surface(
        &mut self,
        xmt: u16,
        supports: [u16; 2],
        spine: u16,
        signed_radius: f64,
    ) -> &mut Self {
        let mut record = Record::geometry(56, 66, xmt, true)
            .byte(19, b'R')
            .reference(20, supports[0])
            .reference(22, supports[1])
            .reference(24, spine)
            .real(26, signed_radius)
            .real(34, signed_radius)
            .real(42, 1.0)
            .real(50, 1.0);
        for at in [58, 60, 62, 64] {
            record = record.reference(at, NULL);
        }
        self.push(&record)
    }

    /// A blend boundary that names its blend carrier.
    pub fn blend_bound(&mut self, xmt: u16, blend: u16) -> &mut Self {
        self.push(&Record::geometry(59, 23, xmt, true).reference(21, blend))
    }

    /// A `SWEPT_SURF` that translates the curve `section` along the unit
    /// `sweep` direction, with a null scale.
    pub fn swept_surface(&mut self, xmt: u16, section: u16, sweep: [f64; 3]) -> &mut Self {
        self.push(
            &Record::geometry(67, 53, xmt, true)
                .reference(19, section)
                .vector(21, sweep)
                .real(45, MISSING_TOLERANCE),
        )
    }

    /// A full-revolution `SPUN_SURF` that revolves the curve `profile` about
    /// the unit `axis` through `base`, with null limits and a null scale.
    pub fn spun_surface(
        &mut self,
        xmt: u16,
        profile: u16,
        base: [f64; 3],
        axis: [f64; 3],
    ) -> &mut Self {
        let null = [MISSING_TOLERANCE; 3];
        self.push(
            &Record::geometry(68, 165, xmt, true)
                .reference(19, profile)
                .vector(21, base)
                .vector(45, axis)
                .vector(69, null)
                .vector(93, null)
                .real(117, MISSING_TOLERANCE)
                .real(125, MISSING_TOLERANCE)
                .vector(133, [1.0, 0.0, 0.0])
                .real(157, MISSING_TOLERANCE),
        )
    }

    /// A counted record: type, count, identity, then the values.
    fn counted(&mut self, tag: u8, xmt: u16, count: usize, values: &[u8]) -> &mut Self {
        let mut bytes = vec![0, tag];
        bytes.extend_from_slice(&count_word(count));
        bytes.extend_from_slice(&xmt.to_be_bytes());
        bytes.extend_from_slice(values);
        if self.declared.insert(tag) {
            self.definitions.push(self.nodes.len() + 2);
            bytes.insert(2, 0xff);
        }
        self.nodes.extend_from_slice(&bytes);
        self
    }

    fn reals(&mut self, tag: u8, xmt: u16, values: &[f64]) -> &mut Self {
        let bytes: Vec<u8> = values
            .iter()
            .flat_map(|value| value.to_be_bytes())
            .collect();
        self.counted(tag, xmt, values.len(), &bytes)
    }

    fn multiplicities(&mut self, xmt: u16, values: &[u16]) -> &mut Self {
        let bytes: Vec<u8> = values
            .iter()
            .flat_map(|value| value.to_be_bytes())
            .collect();
        self.counted(127, xmt, values.len(), &bytes)
    }

    /// A non-rational `B_CURVE` `wrapper` over `NURBS_CURVE` `descriptor`. The
    /// wrapper's `data` is null, so the control values resolve through the
    /// descriptor: they are at `descriptor + 1`, the multiplicities at
    /// `descriptor + 2`, and the knots at `descriptor + 3`. `knots` may hold
    /// slots past the distinct-knot count `multiplicities.len()`.
    pub fn nurbs_curve(
        &mut self,
        wrapper: u16,
        descriptor: u16,
        degree: u16,
        poles: &[[f64; 3]],
        knots: &[f64],
        multiplicities: &[u16],
    ) -> &mut Self {
        let values: Vec<f64> = poles.iter().flatten().copied().collect();
        self.curve_carrier(
            wrapper,
            descriptor,
            degree,
            (poles.len(), 3, false),
            &values,
            (knots, multiplicities),
        )
    }

    /// A non-rational two-dimensional `B_CURVE` `wrapper` over `NURBS_CURVE`
    /// `descriptor` whose control values are `(u, v)` points; the nodes take
    /// the indices of [`Self::nurbs_curve`].
    pub fn planar_nurbs_curve(
        &mut self,
        wrapper: u16,
        descriptor: u16,
        degree: u16,
        poles: &[[f64; 2]],
        knots: &[f64],
        multiplicities: &[u16],
    ) -> &mut Self {
        let values: Vec<f64> = poles.iter().flatten().copied().collect();
        self.curve_carrier(
            wrapper,
            descriptor,
            degree,
            (poles.len(), 2, false),
            &values,
            (knots, multiplicities),
        )
    }

    /// A rational `B_CURVE` `wrapper` over `NURBS_CURVE` `descriptor`. Each pole
    /// is a homogeneous `[w x, w y, w z, w]` control value; the nodes take the
    /// indices of [`Self::nurbs_curve`].
    pub fn rational_nurbs_curve(
        &mut self,
        wrapper: u16,
        descriptor: u16,
        degree: u16,
        poles: &[[f64; 4]],
        knots: &[f64],
        multiplicities: &[u16],
    ) -> &mut Self {
        let values: Vec<f64> = poles.iter().flatten().copied().collect();
        self.curve_carrier(
            wrapper,
            descriptor,
            degree,
            (poles.len(), 4, true),
            &values,
            (knots, multiplicities),
        )
    }

    /// The `B_CURVE` `wrapper`, its `NURBS_CURVE` `descriptor` for `poles`
    /// control values of `dimension` reals, `rational` or polynomial, and the
    /// control, multiplicity, and knot arrays.
    fn curve_carrier(
        &mut self,
        wrapper: u16,
        descriptor: u16,
        degree: u16,
        (poles, dimension, rational): (usize, u16, bool),
        values: &[f64],
        (knots, multiplicities): (&[f64], &[u16]),
    ) -> &mut Self {
        self.push(
            &Record::geometry(134, 23, wrapper, true)
                .reference(19, descriptor)
                .reference(21, NULL),
        );
        let mut record = Record::new(136, 27, descriptor)
            .reference(21, descriptor + 1)
            .reference(23, descriptor + 2)
            .reference(25, descriptor + 3);
        record.bytes[4..6].copy_from_slice(&degree.to_be_bytes());
        record.bytes[6..10].copy_from_slice(&count_word(poles));
        record.bytes[10..12].copy_from_slice(&dimension.to_be_bytes());
        record.bytes[12..16].copy_from_slice(&count_word(multiplicities.len()));
        record.bytes[16] = 2;
        record.bytes[19] = u8::from(rational);
        self.push(&record)
            .reals(45, descriptor + 1, values)
            .multiplicities(descriptor + 2, multiplicities)
            .reals(128, descriptor + 3, knots)
    }

    /// A non-rational `B_SURFACE` `wrapper` over `NURBS_SURF` `descriptor`. Its
    /// `poles` are `counts[0] × counts[1]` control points in stored order;
    /// the control values are at `descriptor + 1`, the U and V multiplicities
    /// at `descriptor + 2` and `+ 3`, and the U and V knots at `+ 4` and `+ 5`.
    /// A knot array may hold slots past its distinct-knot count.
    pub fn nurbs_surface(
        &mut self,
        wrapper: u16,
        descriptor: u16,
        (degrees, counts): ([u16; 2], [u32; 2]),
        poles: &[[f64; 3]],
        knots: [&[f64]; 2],
        multiplicities: [&[u16]; 2],
    ) -> &mut Self {
        let values: Vec<f64> = poles.iter().flatten().copied().collect();
        self.surface_carrier(
            wrapper,
            descriptor,
            (degrees, counts, false),
            &values,
            knots,
            multiplicities,
        )
    }

    /// A rational `B_SURFACE` `wrapper` over `NURBS_SURF` `descriptor`. Each pole
    /// is a homogeneous `[w x, w y, w z, w]` control value; the nodes take the
    /// indices of [`Self::nurbs_surface`].
    #[allow(clippy::too_many_arguments)]
    pub fn rational_nurbs_surface(
        &mut self,
        wrapper: u16,
        descriptor: u16,
        degrees: [u16; 2],
        counts: [u32; 2],
        poles: &[[f64; 4]],
        knots: [&[f64]; 2],
        multiplicities: [&[u16]; 2],
    ) -> &mut Self {
        let values: Vec<f64> = poles.iter().flatten().copied().collect();
        self.surface_carrier(
            wrapper,
            descriptor,
            (degrees, counts, true),
            &values,
            knots,
            multiplicities,
        )
    }

    /// The `B_SURFACE` `wrapper`, its `NURBS_SURF` `descriptor`, and the control,
    /// multiplicity, and knot arrays of a surface of `degrees` and `counts`,
    /// `rational` or polynomial.
    fn surface_carrier(
        &mut self,
        wrapper: u16,
        descriptor: u16,
        (degrees, counts, rational): ([u16; 2], [u32; 2], bool),
        values: &[f64],
        knots: [&[f64]; 2],
        multiplicities: [&[u16]; 2],
    ) -> &mut Self {
        self.push(
            &Record::geometry(124, 23, wrapper, true)
                .reference(19, descriptor)
                .reference(21, NULL),
        );
        let mut record = Record::new(126, 44, descriptor)
            .reference(34, descriptor + 1)
            .reference(36, descriptor + 2)
            .reference(38, descriptor + 3)
            .reference(40, descriptor + 4)
            .reference(42, descriptor + 5);
        record.bytes[6..8].copy_from_slice(&degrees[0].to_be_bytes());
        record.bytes[8..10].copy_from_slice(&degrees[1].to_be_bytes());
        record.bytes[10..14].copy_from_slice(&counts[0].to_be_bytes());
        record.bytes[14..18].copy_from_slice(&counts[1].to_be_bytes());
        record.bytes[18] = 2;
        record.bytes[19] = 2;
        record.bytes[20..24].copy_from_slice(&count_word(multiplicities[0].len()));
        record.bytes[24..28].copy_from_slice(&count_word(multiplicities[1].len()));
        record.bytes[28] = u8::from(rational);
        record.bytes[32..34].copy_from_slice(&(if rational { 4_u16 } else { 3 }).to_be_bytes());
        self.push(&record);
        self.reals(45, descriptor + 1, values)
            .multiplicities(descriptor + 2, multiplicities[0])
            .multiplicities(descriptor + 3, multiplicities[1])
            .reals(128, descriptor + 4, knots[0])
            .reals(128, descriptor + 5, knots[1])
    }

    /// Append one complete record `bytes` that starts with its two-byte node
    /// type. The first record of a type takes the unchanged-schema byte.
    pub fn record(&mut self, bytes: &[u8]) -> &mut Self {
        self.push(&Record {
            bytes: bytes.to_vec(),
        })
    }

    /// Append raw bytes, such as a record this builder does not state.
    pub fn raw(&mut self, bytes: &[u8]) -> &mut Self {
        self.nodes.extend_from_slice(bytes);
        self
    }

    /// The nodes and their terminator in the form of a stream that embeds no
    /// schema, without the first-use definition bytes.
    #[must_use]
    pub fn plain_nodes(&self) -> Vec<u8> {
        let mut out: Vec<u8> = self
            .nodes
            .iter()
            .enumerate()
            .filter(|(at, _)| !self.definitions.contains(at))
            .map(|(_, byte)| *byte)
            .collect();
        out.extend_from_slice(&[0, 1, 0, 1]);
        out
    }

    /// The embedded-schema header tail, the nodes, and the terminator: the
    /// bytes that follow a stream's schema token.
    #[must_use]
    pub fn stream_body(&self) -> Vec<u8> {
        let mut out = MAXIMUM_NODE_TYPE.to_be_bytes().to_vec();
        out.extend_from_slice(&0_u32.to_be_bytes());
        out.extend_from_slice(&self.nodes);
        out.extend_from_slice(&[0, 1, 0, 1]);
        out
    }
}

/// A lane count as its big-endian `u32` word.
fn count_word(len: usize) -> [u8; 4] {
    u32::try_from(len).unwrap_or(u32::MAX).to_be_bytes()
}
