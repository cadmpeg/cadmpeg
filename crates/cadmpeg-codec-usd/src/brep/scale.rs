// SPDX-License-Identifier: Apache-2.0
//! Uniform length division of B-rep records: positions, length
//! parameters, the parameters of lines, and the length axes of each
//! surface's `(u, v)`.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_ir::geometry::scaling::ParameterUnit;

use super::{Brep, Catalog, CurveKind, Reference, SurfaceKind};

pub(crate) fn curve_param_unit(brep: &Brep, curve: Reference) -> ParameterUnit {
    match curve {
        (Catalog::Analytic, index) => match brep.analytic_curves.get(index).map(|curve| curve.kind)
        {
            Some(CurveKind::Line) => ParameterUnit::Length,
            Some(CurveKind::Circle | CurveKind::Ellipse) => ParameterUnit::Angle,
            Some(CurveKind::Parabola | CurveKind::Hyperbola) | None => ParameterUnit::Unitless,
        },
        (Catalog::Nurbs, _) => ParameterUnit::Unitless,
    }
}

pub(crate) fn chart_units(brep: &Brep, surface: Reference) -> [ParameterUnit; 2] {
    let (Catalog::Analytic, index) = surface else {
        return [ParameterUnit::Unitless, ParameterUnit::Unitless];
    };
    let Some(record) = brep.analytic_surfaces.get(index) else {
        return [ParameterUnit::Unitless, ParameterUnit::Unitless];
    };
    let profile = record.profile.map_or(ParameterUnit::Unitless, |profile| {
        curve_param_unit(brep, profile)
    });
    match record.kind {
        SurfaceKind::Plane => [ParameterUnit::Length, ParameterUnit::Length],
        SurfaceKind::Cylinder | SurfaceKind::Cone => [ParameterUnit::Angle, ParameterUnit::Length],
        SurfaceKind::Sphere | SurfaceKind::Torus => [ParameterUnit::Angle, ParameterUnit::Angle],
        SurfaceKind::Extrusion => [profile, ParameterUnit::Length],
        SurfaceKind::Revolution => [ParameterUnit::Angle, profile],
    }
}

fn chart_lengths(brep: &Brep, surface: Reference) -> [bool; 2] {
    chart_units(brep, surface).map(|unit| unit == ParameterUnit::Length)
}

fn surface_length_params(kind: SurfaceKind) -> &'static [usize] {
    match kind {
        SurfaceKind::Plane | SurfaceKind::Extrusion | SurfaceKind::Revolution => &[],
        SurfaceKind::Cylinder | SurfaceKind::Sphere | SurfaceKind::Cone => &[0],
        SurfaceKind::Torus => &[0, 1],
    }
}

/// Divides `value`, and says whether a finite value stays finite.
fn divide(value: &mut f64, divisor: f64) -> bool {
    let finite = value.is_finite();
    *value /= divisor;
    value.is_finite() || !finite
}

fn divide_point(point: &mut [f64], divisor: f64) -> bool {
    let mut held = true;
    for value in point {
        held &= divide(value, divisor);
    }
    held
}

fn divide_axes(point: &mut [f64; 2], lengths: [bool; 2], divisor: f64) -> bool {
    let mut held = true;
    for (value, length) in point.iter_mut().zip(lengths) {
        if length {
            held &= divide(value, divisor);
        }
    }
    held
}

impl Brep {
    /// The records in units of `divisor`.
    pub(crate) fn divided(&self, divisor: f64) -> Result<Self, &'static str> {
        let mut held = true;
        let mut out = self.clone();
        let mut surfaces: BTreeMap<Reference, Reference> = BTreeMap::new();
        for face in &self.faces {
            for oriented in face
                .loops
                .iter()
                .filter_map(|index| self.loops.get(*index))
                .flat_map(|record| record.oriented_edges.iter())
                .filter_map(|index| self.oriented_edges.get(*index))
            {
                if let Some(pcurve) = oriented.pcurve {
                    surfaces.entry(pcurve).or_insert(face.surface);
                }
            }
        }
        for vertex in &mut out.vertices {
            held &= divide_point(vertex, divisor);
        }
        for edge in &mut out.edges {
            if edge
                .curve
                .is_some_and(|curve| curve_param_unit(self, curve) == ParameterUnit::Length)
            {
                held &= divide_point(&mut edge.range, divisor);
            }
            if let Some(tolerance) = &mut edge.tolerance {
                held &= divide(tolerance, divisor);
            }
        }
        for surface in &mut out.analytic_surfaces {
            held &= divide_point(&mut surface.frame.position, divisor);
            for index in surface_length_params(surface.kind) {
                if let Some(param) = surface.params.get_mut(*index) {
                    held &= divide(param, divisor);
                }
            }
        }
        for surface in &mut out.nurbs_surfaces {
            for point in &mut surface.points {
                held &= divide_point(point, divisor);
            }
        }
        for curve in &mut out.analytic_curves {
            held &= divide_point(&mut curve.frame.position, divisor);
            held &= divide_point(&mut curve.params, divisor);
        }
        for curve in &mut out.nurbs_curves {
            for point in &mut curve.points {
                held &= divide_point(point, divisor);
            }
        }
        for (index, pcurve) in out.analytic_pcurves.iter_mut().enumerate() {
            let lengths = surfaces
                .get(&(Catalog::Analytic, index))
                .map_or([false, false], |surface| chart_lengths(self, *surface));
            held &= divide_axes(&mut pcurve.position, lengths, divisor);
            held &= divide_point(&mut pcurve.params, divisor);
        }
        for (index, pcurve) in out.nurbs_pcurves.iter_mut().enumerate() {
            let lengths = surfaces
                .get(&(Catalog::Nurbs, index))
                .map_or([false, false], |surface| chart_lengths(self, *surface));
            for point in &mut pcurve.points {
                held &= divide_axes(point, lengths, divisor);
            }
        }
        held &= divide(&mut out.tolerance, divisor);
        held.then_some(out)
            .ok_or("a value in the export unit is past the range of a number")
    }
}

#[cfg(test)]
mod tests;
