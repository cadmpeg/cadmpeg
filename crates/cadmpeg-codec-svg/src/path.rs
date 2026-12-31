// SPDX-License-Identifier: Apache-2.0
//! Full W3C SVG 1.1 / 2.0 `<path d="...">` and `<polyline>`/`<polygon>` `points` parsers.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::f64::consts::{PI, TAU};

use cadmpeg_core::decode::WorkBudget;
use cadmpeg_ir::math::portable::Portable;

use crate::units::{is_svg_whitespace, split_number_prefix};

/// Maximum geometric segments emitted from a single `<path>` element.
// resource-cap: MAX_PATH_SEGMENTS = 2
const MAX_PATH_SEGMENTS: usize = 65_536;

/// Maximum coordinate pairs parsed from a single `points` attribute.
// resource-cap: MAX_POLY_POINTS = 2
const MAX_POLY_POINTS: usize = 65_536;

/// Minimum endpoint distance for an elliptical arc before treating it as zero-length.
const ARC_ENDPOINT_EPS: f64 = 1e-12;

/// One geometric curve segment decoded from a `<path>` element in local SVG coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum PathSegment {
    Line {
        start: [f64; 2],
        end: [f64; 2],
    },
    Quadratic {
        p0: [f64; 2],
        p1: [f64; 2],
        p2: [f64; 2],
    },
    Cubic {
        p0: [f64; 2],
        p1: [f64; 2],
        p2: [f64; 2],
        p3: [f64; 2],
    },
    EllipticalArc {
        center: [f64; 2],
        rx: f64,
        ry: f64,
        x_axis_rotation_rad: f64,
        theta1: f64,
        delta_theta: f64,
    },
}

/// One subpath within a `<path>` element.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PathSubpath {
    pub(crate) segments: Vec<PathSegment>,
    pub(crate) closed: bool,
}

/// Result of parsing an SVG `<path d="...">` string.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct ParsedPath {
    pub(crate) subpaths: Vec<PathSubpath>,
    pub(crate) malformed: bool,
    pub(crate) capped: bool,
}

/// Parses a W3C SVG `<path d="...">` attribute into geometric subpaths.
///
/// Supports every SVG 1.1 / 2.0 path command (`M/m`, `L/l`, `H/h`, `V/v`, `C/c`,
/// `S/s`, `Q/q`, `T/t`, `A/a`, `Z/z`), implicit repeated commands, packed
/// numeric tokens, compact single-character arc flags (`0`/`1`), smooth control
/// point reflection, and W3C Appendix F.6 endpoint-to-center arc conversion.
pub(crate) fn parse_path_data(raw: &str, work: &WorkBudget) -> ParsedPath {
    let mut out = ParsedPath::default();
    let mut scanner = PathScanner::new(raw);

    let mut current = [0.0_f64, 0.0_f64];
    let mut subpath_start = [0.0_f64, 0.0_f64];
    let mut active_subpath: Option<PathSubpath> = None;
    let mut last_cubic_ctrl: Option<[f64; 2]> = None;
    let mut last_quad_ctrl: Option<[f64; 2]> = None;
    let mut total_segments = 0usize;
    let mut saw_moveto = false;

    while let Some(cmd) = scanner.next_command() {
        if !work.charge() {
            out.capped = true;
            break;
        }
        // Per W3C SVG 1.1 §8.3.2, a path data string must begin with M/m.
        if !saw_moveto && !matches!(cmd, b'M' | b'm') {
            out.malformed = true;
            break;
        }

        match cmd {
            b'M' | b'm' => {
                let relative = cmd == b'm';
                let mut first_pair = true;
                loop {
                    if !first_pair && !scanner.peek_starts_number() {
                        break;
                    }
                    let Some((x, y)) = scanner.next_pair() else {
                        out.malformed = true;
                        break;
                    };
                    if !work.charge() || total_segments >= MAX_PATH_SEGMENTS {
                        out.capped = true;
                        break;
                    }
                    let next = if relative && (saw_moveto || !first_pair) {
                        [current[0] + x, current[1] + y]
                    } else if relative && first_pair {
                        // First `m` in a path is absolute from `(0, 0)`, i.e. `(x, y)`.
                        [x, y]
                    } else {
                        [x, y]
                    };
                    if first_pair {
                        flush_subpath(&mut active_subpath, &mut out.subpaths);
                        saw_moveto = true;
                        current = next;
                        subpath_start = next;
                        active_subpath = Some(PathSubpath {
                            segments: Vec::new(),
                            closed: false,
                        });
                        first_pair = false;
                    } else {
                        if let Some(sp) = active_subpath.as_mut() {
                            sp.segments.push(PathSegment::Line {
                                start: current,
                                end: next,
                            });
                            if let Some(next_total) = total_segments.checked_add(1) {
                                total_segments = next_total;
                            }
                        }
                        current = next;
                    }
                    last_cubic_ctrl = None;
                    last_quad_ctrl = None;
                }
            }
            b'L' | b'l' => {
                let relative = cmd == b'l';
                let mut parsed_any = false;
                while !parsed_any || scanner.peek_starts_number() {
                    let Some((x, y)) = scanner.next_pair() else {
                        out.malformed = true;
                        break;
                    };
                    if !work.charge() || total_segments >= MAX_PATH_SEGMENTS {
                        out.capped = true;
                        break;
                    }
                    let next = if relative {
                        [current[0] + x, current[1] + y]
                    } else {
                        [x, y]
                    };
                    ensure_subpath(&mut active_subpath, subpath_start);
                    if let Some(sp) = active_subpath.as_mut() {
                        sp.segments.push(PathSegment::Line {
                            start: current,
                            end: next,
                        });
                        if let Some(next_total) = total_segments.checked_add(1) {
                            total_segments = next_total;
                        }
                    }
                    current = next;
                    last_cubic_ctrl = None;
                    last_quad_ctrl = None;
                    parsed_any = true;
                }
            }
            b'H' | b'h' => {
                let relative = cmd == b'h';
                let mut parsed_any = false;
                while !parsed_any || scanner.peek_starts_number() {
                    let Some(x) = scanner.next_number() else {
                        out.malformed = true;
                        break;
                    };
                    if !work.charge() || total_segments >= MAX_PATH_SEGMENTS {
                        out.capped = true;
                        break;
                    }
                    let next = [if relative { current[0] + x } else { x }, current[1]];
                    ensure_subpath(&mut active_subpath, subpath_start);
                    if let Some(sp) = active_subpath.as_mut() {
                        sp.segments.push(PathSegment::Line {
                            start: current,
                            end: next,
                        });
                        if let Some(next_total) = total_segments.checked_add(1) {
                            total_segments = next_total;
                        }
                    }
                    current = next;
                    last_cubic_ctrl = None;
                    last_quad_ctrl = None;
                    parsed_any = true;
                }
            }
            b'V' | b'v' => {
                let relative = cmd == b'v';
                let mut parsed_any = false;
                while !parsed_any || scanner.peek_starts_number() {
                    let Some(y) = scanner.next_number() else {
                        out.malformed = true;
                        break;
                    };
                    if !work.charge() || total_segments >= MAX_PATH_SEGMENTS {
                        out.capped = true;
                        break;
                    }
                    let next = [current[0], if relative { current[1] + y } else { y }];
                    ensure_subpath(&mut active_subpath, subpath_start);
                    if let Some(sp) = active_subpath.as_mut() {
                        sp.segments.push(PathSegment::Line {
                            start: current,
                            end: next,
                        });
                        if let Some(next_total) = total_segments.checked_add(1) {
                            total_segments = next_total;
                        }
                    }
                    current = next;
                    last_cubic_ctrl = None;
                    last_quad_ctrl = None;
                    parsed_any = true;
                }
            }
            b'C' | b'c' => {
                let relative = cmd == b'c';
                let mut parsed_any = false;
                while !parsed_any || scanner.peek_starts_number() {
                    let (Some((x1, y1)), Some((x2, y2)), Some((x, y))) = (
                        scanner.next_pair(),
                        scanner.next_pair(),
                        scanner.next_pair(),
                    ) else {
                        out.malformed = true;
                        break;
                    };
                    if !work.charge() || total_segments >= MAX_PATH_SEGMENTS {
                        out.capped = true;
                        break;
                    }
                    let (p1, p2, p3) = if relative {
                        (
                            [current[0] + x1, current[1] + y1],
                            [current[0] + x2, current[1] + y2],
                            [current[0] + x, current[1] + y],
                        )
                    } else {
                        ([x1, y1], [x2, y2], [x, y])
                    };
                    ensure_subpath(&mut active_subpath, subpath_start);
                    if let Some(sp) = active_subpath.as_mut() {
                        sp.segments.push(PathSegment::Cubic {
                            p0: current,
                            p1,
                            p2,
                            p3,
                        });
                        if let Some(next_total) = total_segments.checked_add(1) {
                            total_segments = next_total;
                        }
                    }
                    current = p3;
                    last_cubic_ctrl = Some(p2);
                    last_quad_ctrl = None;
                    parsed_any = true;
                }
            }
            b'S' | b's' => {
                let relative = cmd == b's';
                let mut parsed_any = false;
                while !parsed_any || scanner.peek_starts_number() {
                    let (Some((x2, y2)), Some((x, y))) = (scanner.next_pair(), scanner.next_pair())
                    else {
                        out.malformed = true;
                        break;
                    };
                    if !work.charge() || total_segments >= MAX_PATH_SEGMENTS {
                        out.capped = true;
                        break;
                    }
                    let p1 = reflect_control(current, last_cubic_ctrl);
                    let (p2, p3) = if relative {
                        (
                            [current[0] + x2, current[1] + y2],
                            [current[0] + x, current[1] + y],
                        )
                    } else {
                        ([x2, y2], [x, y])
                    };
                    ensure_subpath(&mut active_subpath, subpath_start);
                    if let Some(sp) = active_subpath.as_mut() {
                        sp.segments.push(PathSegment::Cubic {
                            p0: current,
                            p1,
                            p2,
                            p3,
                        });
                        if let Some(next_total) = total_segments.checked_add(1) {
                            total_segments = next_total;
                        }
                    }
                    current = p3;
                    last_cubic_ctrl = Some(p2);
                    last_quad_ctrl = None;
                    parsed_any = true;
                }
            }
            b'Q' | b'q' => {
                let relative = cmd == b'q';
                let mut parsed_any = false;
                while !parsed_any || scanner.peek_starts_number() {
                    let (Some((x1, y1)), Some((x, y))) = (scanner.next_pair(), scanner.next_pair())
                    else {
                        out.malformed = true;
                        break;
                    };
                    if !work.charge() || total_segments >= MAX_PATH_SEGMENTS {
                        out.capped = true;
                        break;
                    }
                    let (p1, p2) = if relative {
                        (
                            [current[0] + x1, current[1] + y1],
                            [current[0] + x, current[1] + y],
                        )
                    } else {
                        ([x1, y1], [x, y])
                    };
                    ensure_subpath(&mut active_subpath, subpath_start);
                    if let Some(sp) = active_subpath.as_mut() {
                        sp.segments.push(PathSegment::Quadratic {
                            p0: current,
                            p1,
                            p2,
                        });
                        if let Some(next_total) = total_segments.checked_add(1) {
                            total_segments = next_total;
                        }
                    }
                    current = p2;
                    last_quad_ctrl = Some(p1);
                    last_cubic_ctrl = None;
                    parsed_any = true;
                }
            }
            b'T' | b't' => {
                let relative = cmd == b't';
                let mut parsed_any = false;
                while !parsed_any || scanner.peek_starts_number() {
                    let Some((x, y)) = scanner.next_pair() else {
                        out.malformed = true;
                        break;
                    };
                    if !work.charge() || total_segments >= MAX_PATH_SEGMENTS {
                        out.capped = true;
                        break;
                    }
                    let p1 = reflect_control(current, last_quad_ctrl);
                    let p2 = if relative {
                        [current[0] + x, current[1] + y]
                    } else {
                        [x, y]
                    };
                    ensure_subpath(&mut active_subpath, subpath_start);
                    if let Some(sp) = active_subpath.as_mut() {
                        sp.segments.push(PathSegment::Quadratic {
                            p0: current,
                            p1,
                            p2,
                        });
                        if let Some(next_total) = total_segments.checked_add(1) {
                            total_segments = next_total;
                        }
                    }
                    current = p2;
                    last_quad_ctrl = Some(p1);
                    last_cubic_ctrl = None;
                    parsed_any = true;
                }
            }
            b'A' | b'a' => {
                let relative = cmd == b'a';
                let mut parsed_any = false;
                while !parsed_any || scanner.peek_starts_number() {
                    let (
                        Some(rx),
                        Some(ry),
                        Some(x_rot_deg),
                        Some(large_arc),
                        Some(sweep),
                        Some((x, y)),
                    ) = (
                        scanner.next_number(),
                        scanner.next_number(),
                        scanner.next_number(),
                        scanner.next_flag(),
                        scanner.next_flag(),
                        scanner.next_pair(),
                    )
                    else {
                        out.malformed = true;
                        break;
                    };
                    if !work.charge() || total_segments >= MAX_PATH_SEGMENTS {
                        out.capped = true;
                        break;
                    }
                    let next = if relative {
                        [current[0] + x, current[1] + y]
                    } else {
                        [x, y]
                    };
                    ensure_subpath(&mut active_subpath, subpath_start);
                    if let Some(segment) =
                        endpoint_to_center_arc(current, next, rx, ry, x_rot_deg, large_arc, sweep)
                    {
                        if let Some(sp) = active_subpath.as_mut() {
                            sp.segments.push(segment);
                            if let Some(next_total) = total_segments.checked_add(1) {
                                total_segments = next_total;
                            }
                        }
                    }
                    current = next;
                    last_cubic_ctrl = None;
                    last_quad_ctrl = None;
                    parsed_any = true;
                }
            }
            b'Z' | b'z' => {
                if let Some(mut sp) = active_subpath.take() {
                    let dx = subpath_start[0] - current[0];
                    let dy = subpath_start[1] - current[1];
                    if dx.portable_hypot(dy) > ARC_ENDPOINT_EPS {
                        if total_segments < MAX_PATH_SEGMENTS {
                            sp.segments.push(PathSegment::Line {
                                start: current,
                                end: subpath_start,
                            });
                            if let Some(next_total) = total_segments.checked_add(1) {
                                total_segments = next_total;
                            }
                        } else {
                            out.capped = true;
                        }
                    }
                    sp.closed = true;
                    if !sp.segments.is_empty() {
                        out.subpaths.push(sp);
                    }
                }
                current = subpath_start;
                last_cubic_ctrl = None;
                last_quad_ctrl = None;
            }
            _ => {
                out.malformed = true;
                break;
            }
        }

        if out.malformed || out.capped {
            break;
        }
    }

    if !out.capped && !scanner.is_exhausted() {
        out.malformed = true;
    }
    flush_subpath(&mut active_subpath, &mut out.subpaths);
    out
}

fn ensure_subpath(active: &mut Option<PathSubpath>, _start: [f64; 2]) {
    if active.is_none() {
        *active = Some(PathSubpath {
            segments: Vec::new(),
            closed: false,
        });
    }
}

fn flush_subpath(active: &mut Option<PathSubpath>, out: &mut Vec<PathSubpath>) {
    if let Some(sp) = active.take() {
        if !sp.segments.is_empty() {
            out.push(sp);
        }
    }
}

fn reflect_control(current: [f64; 2], previous: Option<[f64; 2]>) -> [f64; 2] {
    match previous {
        Some(ctrl) => [2.0 * current[0] - ctrl[0], 2.0 * current[1] - ctrl[1]],
        None => current,
    }
}

/// Converts W3C SVG endpoint-parameterized elliptical arc to center form
/// per W3C SVG 1.1 Appendix F.6.5 and F.6.6.
pub(crate) fn endpoint_to_center_arc(
    p1: [f64; 2],
    p2: [f64; 2],
    rx_raw: f64,
    ry_raw: f64,
    x_axis_rotation_deg: f64,
    large_arc: bool,
    sweep: bool,
) -> Option<PathSegment> {
    let dx_end = p2[0] - p1[0];
    let dy_end = p2[1] - p1[1];
    if dx_end.portable_hypot(dy_end) <= ARC_ENDPOINT_EPS {
        return None;
    }
    let mut rx = rx_raw.abs();
    let mut ry = ry_raw.abs();
    if rx <= ARC_ENDPOINT_EPS || ry <= ARC_ENDPOINT_EPS {
        return Some(PathSegment::Line { start: p1, end: p2 });
    }

    let phi = x_axis_rotation_deg.to_radians();
    let (sin_phi, cos_phi) = phi.portable_sin_cos();

    // Step 1: Compute (x1', y1') in rotated midpoint frame.
    let mid_dx = 0.5 * (p1[0] - p2[0]);
    let mid_dy = 0.5 * (p1[1] - p2[1]);
    let x1p = cos_phi * mid_dx + sin_phi * mid_dy;
    let y1p = -sin_phi * mid_dx + cos_phi * mid_dy;

    // F.6.6 Step 3: Ensure radii are large enough.
    let x1p_sq = x1p * x1p;
    let y1p_sq = y1p * y1p;
    let mut rx_sq = rx * rx;
    let mut ry_sq = ry * ry;
    let lambda = x1p_sq / rx_sq + y1p_sq / ry_sq;
    if lambda > 1.0 {
        let scale = lambda.sqrt();
        rx *= scale;
        ry *= scale;
        rx_sq = rx * rx;
        ry_sq = ry * ry;
    }

    // Step 2: Compute center (cx', cy') in rotated frame.
    let num = (rx_sq * ry_sq - rx_sq * y1p_sq - ry_sq * x1p_sq).max(0.0);
    let den = rx_sq * y1p_sq + ry_sq * x1p_sq;
    if den <= 0.0 || !den.is_finite() {
        return Some(PathSegment::Line { start: p1, end: p2 });
    }
    let sign = if large_arc == sweep { -1.0 } else { 1.0 };
    let coef = sign * (num / den).sqrt();
    let cxp = coef * (rx * y1p / ry);
    let cyp = coef * (-(ry * x1p / rx));

    // Step 3: Compute center (cx, cy) in original frame.
    let mid_x = 0.5 * (p1[0] + p2[0]);
    let mid_y = 0.5 * (p1[1] + p2[1]);
    let cx = cos_phi * cxp - sin_phi * cyp + mid_x;
    let cy = sin_phi * cxp + cos_phi * cyp + mid_y;

    // Step 4: Compute theta1 and delta_theta.
    let ux = (x1p - cxp) / rx;
    let uy = (y1p - cyp) / ry;
    let vx = (-x1p - cxp) / rx;
    let vy = (-y1p - cyp) / ry;

    let theta1 = angle_between([1.0, 0.0], [ux, uy]);
    let mut delta_theta = angle_between([ux, uy], [vx, vy]);
    if !sweep && delta_theta > 0.0 {
        delta_theta -= TAU;
    } else if sweep && delta_theta < 0.0 {
        delta_theta += TAU;
    }

    if !cx.is_finite() || !cy.is_finite() || !theta1.is_finite() || !delta_theta.is_finite() {
        return Some(PathSegment::Line { start: p1, end: p2 });
    }

    Some(PathSegment::EllipticalArc {
        center: [cx, cy],
        rx,
        ry,
        x_axis_rotation_rad: phi,
        theta1,
        delta_theta,
    })
}

fn angle_between(u: [f64; 2], v: [f64; 2]) -> f64 {
    let dot = u[0] * v[0] + u[1] * v[1];
    let cross = u[0] * v[1] - u[1] * v[0];
    let denom = u[0].portable_hypot(u[1]) * v[0].portable_hypot(v[1]);
    if denom <= 0.0 {
        return 0.0;
    }
    let cos_val = (dot / denom).clamp(-1.0, 1.0);
    let angle = cos_val.portable_acos();
    if cross < 0.0 {
        -angle
    } else if cross == 0.0 && dot < 0.0 {
        PI
    } else {
        angle
    }
}

/// Parses an SVG `<polyline>` or `<polygon>` `points` attribute into coordinate pairs.
/// Returns `(points, malformed, capped)`.
pub(crate) fn parse_points_list(raw: &str, work: &WorkBudget) -> (Vec<[f64; 2]>, bool, bool) {
    let mut scanner = PathScanner::new(raw);
    let mut points = Vec::new();
    let mut malformed = false;
    let mut capped = false;

    loop {
        scanner.skip_wsp_and_optional_comma();
        if scanner.is_exhausted() {
            break;
        }
        if !work.charge() || points.len() >= MAX_POLY_POINTS {
            capped = true;
            break;
        }
        let Some(x) = scanner.next_number() else {
            malformed = true;
            break;
        };
        let Some(y) = scanner.next_number() else {
            malformed = true;
            break;
        };
        points.push([x, y]);
    }
    (points, malformed, capped)
}

struct PathScanner<'a> {
    rest: &'a str,
}

impl<'a> PathScanner<'a> {
    fn new(input: &'a str) -> Self {
        Self { rest: input }
    }

    fn is_exhausted(&self) -> bool {
        self.rest.trim_start_matches(is_svg_whitespace).is_empty()
    }

    fn skip_wsp(&mut self) {
        self.rest = self.rest.trim_start_matches(is_svg_whitespace);
    }

    fn skip_wsp_and_optional_comma(&mut self) {
        self.skip_wsp();
        if let Some(after) = self.rest.strip_prefix(',') {
            self.rest = after.trim_start_matches(is_svg_whitespace);
        }
    }

    fn next_command(&mut self) -> Option<u8> {
        self.skip_wsp();
        let first = *self.rest.as_bytes().first()?;
        if first.is_ascii_alphabetic() {
            self.rest = self.rest.get(1..)?;
            Some(first)
        } else {
            None
        }
    }

    fn peek_starts_number(&self) -> bool {
        let mut s = self.rest.trim_start_matches(is_svg_whitespace);
        if let Some(after) = s.strip_prefix(',') {
            s = after.trim_start_matches(is_svg_whitespace);
        }
        matches!(s.as_bytes().first(), Some(b'+' | b'-' | b'.' | b'0'..=b'9'))
    }

    fn next_number(&mut self) -> Option<f64> {
        self.skip_wsp_and_optional_comma();
        let (num_str, tail) = split_number_prefix(self.rest)?;
        let value: f64 = num_str.parse().ok()?;
        if !value.is_finite() {
            return None;
        }
        self.rest = tail;
        Some(value)
    }

    fn next_pair(&mut self) -> Option<(f64, f64)> {
        let x = self.next_number()?;
        let y = self.next_number()?;
        Some((x, y))
    }

    fn next_flag(&mut self) -> Option<bool> {
        self.skip_wsp_and_optional_comma();
        let first = *self.rest.as_bytes().first()?;
        match first {
            b'0' => {
                self.rest = self.rest.get(1..)?;
                Some(false)
            }
            b'1' => {
                self.rest = self.rest.get(1..)?;
                Some(true)
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::f64::consts::FRAC_PI_2;

    use cadmpeg_core::decode::WorkBudget;
    use cadmpeg_ir::math::portable::Portable;

    use super::{parse_path_data, parse_points_list, PathSegment};

    const EPS: f64 = 1e-9;

    #[test]
    fn parses_all_path_commands_implicit_repeats_and_compact_arc_flags() {
        let work = WorkBudget::new(10_000);
        // Exercises M with implicit L, H/h, V/v, C/S, Q/T, compact A flags ("01" glued to x), Z.
        let d = "M0,0 10,0 h5 v10 H20 V20 C20,30 30,30 30,20 S40,10 40,20 Q45,25 50,20 T60,20 A10 10 0 0170 30 Z";
        let parsed = parse_path_data(d, &work);
        assert!(!parsed.malformed, "{parsed:?}");
        assert!(!parsed.capped);
        assert_eq!(parsed.subpaths.len(), 1);
        let sp = &parsed.subpaths[0];
        assert!(sp.closed);
        // Segments: implicit L, h, v, H, V, C, S, Q, T, A, closing Z line = 11 segments
        assert_eq!(sp.segments.len(), 11, "{:#?}", sp.segments);
        assert!(matches!(sp.segments[0], PathSegment::Line { .. }));
        assert!(matches!(sp.segments[5], PathSegment::Cubic { .. }));
        assert!(
            matches!(sp.segments[6], PathSegment::Cubic { p1, .. } if (p1[0] - 30.0).abs() < EPS && (p1[1] - 10.0).abs() < EPS)
        );
        assert!(matches!(sp.segments[7], PathSegment::Quadratic { .. }));
        assert!(
            matches!(sp.segments[8], PathSegment::Quadratic { p1, .. } if (p1[0] - 55.0).abs() < EPS && (p1[1] - 15.0).abs() < EPS)
        );
        let PathSegment::EllipticalArc {
            center,
            rx,
            ry,
            theta1,
            delta_theta,
            ..
        } = sp.segments[9]
        else {
            panic!("expected elliptical arc at index 9");
        };
        // Quarter-circle from (60,20) to (70,30) with r=10, large_arc=0, sweep=1:
        // center is (60, 30), theta1 = -pi/2, delta_theta = +pi/2.
        assert!((center[0] - 60.0).abs() < EPS, "{center:?}");
        assert!((center[1] - 30.0).abs() < EPS, "{center:?}");
        assert!((rx - 10.0).abs() < EPS && (ry - 10.0).abs() < EPS);
        assert!((theta1 + FRAC_PI_2).abs() < EPS, "theta1={theta1}");
        assert!((delta_theta - FRAC_PI_2).abs() < EPS, "delta={delta_theta}");
        let (s1, c1) = (theta1 + delta_theta).portable_sin_cos();
        assert!((center[0] + rx * c1 - 70.0).abs() < EPS);
        assert!((center[1] + ry * s1 - 30.0).abs() < EPS);
    }

    #[test]
    fn handles_packed_numbers_and_out_of_range_arc_radii() {
        let work = WorkBudget::new(10_000);
        // Packed decimals "1.5.5" => 1.5, 0.5; packed signs "10-20" => 10, -20.
        let parsed = parse_path_data("M1.5.5 L10-20 A1 1 0 0 1 20-20", &work);
        assert!(!parsed.malformed);
        assert_eq!(parsed.subpaths.len(), 1);
        assert_eq!(parsed.subpaths[0].segments.len(), 2);
        // Arc radii (1, 1) are too small for chord length 10 -> scaled up to 5.
        let PathSegment::EllipticalArc { rx, ry, .. } = parsed.subpaths[0].segments[1] else {
            panic!("expected arc");
        };
        assert!((rx - 5.0).abs() < EPS);
        assert!((ry - 5.0).abs() < EPS);
    }

    #[test]
    fn parses_points_list_and_flags_odd_trailing_coordinate() {
        let work = WorkBudget::new(10_000);
        let (pts, malformed, capped) = parse_points_list("0,0 10,0 10,10", &work);
        assert_eq!(pts, vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0]]);
        assert!(!malformed);
        assert!(!capped);

        let (pts_odd, malformed_odd, _) = parse_points_list("0,0 10,5 20", &work);
        assert_eq!(pts_odd, vec![[0.0, 0.0], [10.0, 5.0]]);
        assert!(malformed_odd);
    }
}
