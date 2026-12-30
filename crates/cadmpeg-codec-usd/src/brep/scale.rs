// SPDX-License-Identifier: Apache-2.0
//! Uniform length division of B-rep records: positions, length
//! parameters, the parameters of lines, and the length axes of each
//! surface's `(u, v)`.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use super::{Brep, Catalog, CurveKind, Reference, SurfaceKind};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ParamUnit {
    Length,
    Angle,
    One,
}

pub(crate) fn curve_param_unit(brep: &Brep, curve: Reference) -> ParamUnit {
    match curve {
        (Catalog::Analytic, index) => match brep.analytic_curves.get(index).map(|curve| curve.kind)
        {
            Some(CurveKind::Line) => ParamUnit::Length,
            Some(CurveKind::Circle | CurveKind::Ellipse) => ParamUnit::Angle,
            Some(CurveKind::Parabola | CurveKind::Hyperbola) | None => ParamUnit::One,
        },
        (Catalog::Nurbs, _) => ParamUnit::One,
    }
}

pub(crate) fn chart_units(brep: &Brep, surface: Reference) -> [ParamUnit; 2] {
    let (Catalog::Analytic, index) = surface else {
        return [ParamUnit::One, ParamUnit::One];
    };
    let Some(record) = brep.analytic_surfaces.get(index) else {
        return [ParamUnit::One, ParamUnit::One];
    };
    let profile = record
        .profile
        .map_or(ParamUnit::One, |profile| curve_param_unit(brep, profile));
    match record.kind {
        SurfaceKind::Plane => [ParamUnit::Length, ParamUnit::Length],
        SurfaceKind::Cylinder | SurfaceKind::Cone => [ParamUnit::Angle, ParamUnit::Length],
        SurfaceKind::Sphere | SurfaceKind::Torus => [ParamUnit::Angle, ParamUnit::Angle],
        SurfaceKind::Extrusion => [profile, ParamUnit::Length],
        SurfaceKind::Revolution => [ParamUnit::Angle, profile],
    }
}

fn chart_lengths(brep: &Brep, surface: Reference) -> [bool; 2] {
    chart_units(brep, surface).map(|unit| unit == ParamUnit::Length)
}

fn surface_length_params(kind: SurfaceKind) -> &'static [usize] {
    match kind {
        SurfaceKind::Plane | SurfaceKind::Extrusion | SurfaceKind::Revolution => &[],
        SurfaceKind::Cylinder | SurfaceKind::Sphere | SurfaceKind::Cone => &[0],
        SurfaceKind::Torus => &[0, 1],
    }
}

fn divide_point<const N: usize>(point: &mut [f64; N], divisor: f64) {
    for value in point.iter_mut() {
        *value /= divisor;
    }
}

fn divide_axes(point: &mut [f64; 2], lengths: [bool; 2], divisor: f64) {
    for (value, length) in point.iter_mut().zip(lengths) {
        if length {
            *value /= divisor;
        }
    }
}

impl Brep {
    pub(crate) fn divided(&self, divisor: f64) -> Self {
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
            divide_point(vertex, divisor);
        }
        for edge in &mut out.edges {
            if edge
                .curve
                .is_some_and(|curve| curve_param_unit(self, curve) == ParamUnit::Length)
            {
                divide_point(&mut edge.range, divisor);
            }
            if let Some(tolerance) = &mut edge.tolerance {
                *tolerance /= divisor;
            }
        }
        for surface in &mut out.analytic_surfaces {
            divide_point(&mut surface.frame.position, divisor);
            for index in surface_length_params(surface.kind) {
                if let Some(param) = surface.params.get_mut(*index) {
                    *param /= divisor;
                }
            }
        }
        for surface in &mut out.nurbs_surfaces {
            for point in &mut surface.points {
                divide_point(point, divisor);
            }
        }
        for curve in &mut out.analytic_curves {
            divide_point(&mut curve.frame.position, divisor);
            for param in &mut curve.params {
                *param /= divisor;
            }
        }
        for curve in &mut out.nurbs_curves {
            for point in &mut curve.points {
                divide_point(point, divisor);
            }
        }
        for (index, pcurve) in out.analytic_pcurves.iter_mut().enumerate() {
            let lengths = surfaces
                .get(&(Catalog::Analytic, index))
                .map_or([false, false], |surface| chart_lengths(self, *surface));
            divide_axes(&mut pcurve.position, lengths, divisor);
            for param in &mut pcurve.params {
                *param /= divisor;
            }
        }
        for (index, pcurve) in out.nurbs_pcurves.iter_mut().enumerate() {
            let lengths = surfaces
                .get(&(Catalog::Nurbs, index))
                .map_or([false, false], |surface| chart_lengths(self, *surface));
            for point in &mut pcurve.points {
                divide_axes(point, lengths, divisor);
            }
        }
        out.tolerance /= divisor;
        out
    }
}

#[cfg(test)]
mod tests;
