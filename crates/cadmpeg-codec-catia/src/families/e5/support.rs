// SPDX-License-Identifier: Apache-2.0
//! Complete E5 boundary and equivalent-parameter support programs.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::View;
use cadmpeg_ir::scalar::{FiniteReal, NonNegativeLength, NonZeroReal};
use serde::{Deserialize, Serialize};

use super::{finite_f64_le as finite, read_lane};
use crate::families::parameter_map::{paired_sites, site_image, within, AffineMap};

const MAP_ARITHMETIC_ULPS: f64 = 32.0;

/// A support's ordered reference facet and its useful parameter interval.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "SupportWire")]
pub(crate) struct E5CurveSupport {
    /// Boundary or two-facet support program.
    pub(crate) kind: E5CurveSupportKind,
    /// Useful limits in the reference facet's parameterization.
    pub(crate) range: [FiniteReal; 2],
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SupportWire {
    kind: E5CurveSupportKind,
    range: [FiniteReal; 2],
}

impl TryFrom<SupportWire> for E5CurveSupport {
    type Error = &'static str;

    fn try_from(wire: SupportWire) -> Result<Self, Self::Error> {
        let support = Self {
            kind: wire.kind,
            range: wire.range,
        };
        support
            .valid()
            .then_some(support)
            .ok_or("invalid E5 equivalent-parameter support")
    }
}

/// The closed boundary and intersection productions.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum E5CurveSupportKind {
    /// One reference facet with the zero-tolerance mode-zero suffix.
    Boundary { reference_curve: u32 },
    /// Reference facet followed by the co-facet and its correspondence program.
    Intersection {
        curves: [u32; 2],
        correspondence: E5EquivalentParameters,
    },
}

/// Independent accuracy, domains and fit fields surrounding a map program.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct E5EquivalentParameters {
    /// Geometric accuracy of corresponding points, in millimetres.
    pub(crate) map_accuracy: NonNegativeLength,
    /// Useful co-facet limits.
    pub(crate) co_domain: [FiniteReal; 2],
    /// Affine equation or paired samples.
    pub(crate) program: E5ParameterProgram,
    /// Active reference limits, independently retained from the fixed header.
    pub(crate) active_reference_limits: [FiniteReal; 2],
    /// Fit tolerance, independently retained from mapping accuracy.
    pub(crate) fit_tolerance: NonNegativeLength,
}

/// Map from a co-facet parameter to the reference facet parameter.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum E5ParameterProgram {
    /// Both facets share one parameter. The two useful domains are
    /// independent.
    Identity,
    /// `reference = scale * co + offset`.
    Affine {
        scale: NonZeroReal,
        offset: FiniteReal,
    },
    /// Finite corresponding sites. No interpolation rule is assigned.
    Sampled {
        reference_parameters: Vec<FiniteReal>,
        co_parameters: Vec<FiniteReal>,
    },
}

impl E5ParameterProgram {
    fn image(&self, parameter: f64, to_reference: bool) -> Option<f64> {
        match self {
            Self::Identity => Some(parameter),
            &Self::Affine { scale, offset } => {
                let map = AffineMap { scale, offset };
                Some(if to_reference {
                    map.image(parameter)
                } else {
                    map.preimage(parameter)
                })
            }
            Self::Sampled {
                reference_parameters,
                co_parameters,
            } => {
                let (from, to) = if to_reference {
                    (co_parameters, reference_parameters)
                } else {
                    (reference_parameters, co_parameters)
                };
                let pairs = from.iter().zip(to);
                site_image(
                    pairs.map(|(site, image)| [site.get(), image.get()]),
                    parameter,
                )
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum E5EdgeSupport {
    Read(E5CurveSupport),
    Facets {
        curves: Vec<u32>,
        map_accuracy: Option<NonNegativeLength>,
        repeated: bool,
    },
}

impl E5EdgeSupport {
    pub(crate) fn pcurves(&self) -> &[u32] {
        match self {
            Self::Read(support) => support.pcurves(),
            Self::Facets { curves, .. } => curves,
        }
    }

    pub(crate) fn other_facet(&self, pcurve: u32) -> Option<u32> {
        match *self.pcurves() {
            [reference, co] if reference != co && pcurve == reference => Some(co),
            [reference, co] if reference != co && pcurve == co => Some(reference),
            _ => None,
        }
    }

    pub(crate) fn corresponding_parameter(&self, pcurve: u32, parameter: f64) -> Option<f64> {
        let Self::Read(E5CurveSupport {
            kind:
                E5CurveSupportKind::Intersection {
                    curves,
                    correspondence,
                },
            ..
        }) = self
        else {
            return None;
        };
        correspondence.program.image(parameter, pcurve == curves[0])
    }

    pub(crate) fn map_accuracy(&self) -> Option<NonNegativeLength> {
        match self {
            Self::Read(E5CurveSupport {
                kind: E5CurveSupportKind::Intersection { correspondence, .. },
                ..
            }) => Some(correspondence.map_accuracy),
            Self::Read(_) => None,
            Self::Facets { map_accuracy, .. } => *map_accuracy,
        }
    }

    pub(crate) fn confirmed_accuracy(&self) -> Option<NonNegativeLength> {
        match self {
            Self::Read(_) | Self::Facets { repeated: true, .. } => self.map_accuracy(),
            Self::Facets { .. } => None,
        }
    }

    pub(crate) fn is_intersection(&self) -> bool {
        match self {
            Self::Read(support) => support.is_intersection(),
            Self::Facets { .. } => true,
        }
    }
}

impl E5CurveSupport {
    pub(crate) fn pcurves(&self) -> &[u32] {
        match &self.kind {
            E5CurveSupportKind::Boundary { reference_curve } => {
                std::slice::from_ref(reference_curve)
            }
            E5CurveSupportKind::Intersection { curves, .. } => curves,
        }
    }

    pub(crate) fn is_intersection(&self) -> bool {
        matches!(self.kind, E5CurveSupportKind::Intersection { .. })
    }

    fn valid(&self) -> bool {
        if self.range[0] >= self.range[1] {
            return false;
        }
        let E5CurveSupportKind::Intersection {
            correspondence: map,
            ..
        } = &self.kind
        else {
            return true;
        };
        if map.co_domain[0] >= map.co_domain[1]
            || !map
                .active_reference_limits
                .iter()
                .zip(self.range)
                .all(|(a, b)| a.get().to_bits() == b.get().to_bits())
            || map.map_accuracy.get().to_bits() != map.fit_tolerance.get().to_bits()
        {
            return false;
        }
        match &map.program {
            E5ParameterProgram::Identity | E5ParameterProgram::Affine { .. } => true,
            E5ParameterProgram::Sampled {
                reference_parameters,
                co_parameters,
            } => {
                if !paired_sites(reference_parameters, co_parameters)
                    || !sites_within(reference_parameters, self.range)
                    || !sites_within(co_parameters, map.co_domain)
                {
                    return false;
                }
                let Some((&first, &last)) = co_parameters.first().zip(co_parameters.last()) else {
                    return false;
                };
                let endpoints = if first < last {
                    [first, last]
                } else {
                    [last, first]
                };
                endpoints
                    .iter()
                    .zip(map.co_domain)
                    .all(|(a, b)| a.get().to_bits() == b.get().to_bits())
            }
        }
    }
}

fn ulp(value: f64) -> f64 {
    let absolute = value.abs();
    if !absolute.is_finite() {
        return f64::INFINITY;
    }
    let bits = absolute.to_bits();
    if bits == f64::MAX.to_bits() {
        bits.checked_sub(1_u64)
            .map_or(f64::INFINITY, |prev| absolute - f64::from_bits(prev))
    } else {
        bits.checked_add(1_u64)
            .map_or(f64::INFINITY, |next| f64::from_bits(next) - absolute)
    }
}

fn sites_within(values: &[FiniteReal], limits: [FiniteReal; 2]) -> bool {
    let tolerance = MAP_ARITHMETIC_ULPS
        * values
            .iter()
            .chain(&limits)
            .map(|v| ulp(v.get()))
            .fold(0.0_f64, f64::max);
    tolerance.is_finite() && within(values, limits.map(FiniteReal::get), tolerance)
}

fn range(view: &mut View<'_>) -> Option<[FiniteReal; 2]> {
    Some([finite(view)?, finite(view)?])
}

/// Tail length selects the mode-5 count width.
///
/// `80+n` when the unread tail has length `1+16*n+28`. `n` as `u32le` when
/// that tail has length `4+16*n+28`. The byte form holds at most 127 samples.
fn mode5_sample_count(view: &mut View<'_>) -> Option<usize> {
    let start = view.position();
    let remaining = view.remaining();
    if let Some(lead) = view.u8() {
        if let Some(count) = lead.checked_sub(0x80).map(usize::from) {
            let expected = count.checked_mul(16_usize)?.checked_add(1 + 28)?;
            if (2..=127).contains(&count) && remaining == expected {
                return Some(count);
            }
        }
    }
    view.seek(start)?;
    let count = usize::try_from(view.u32_le()?).ok()?;
    let expected = count.checked_mul(16)?.checked_add(4 + 28)?;
    (count >= 2 && remaining == expected).then_some(count)
}

/// The admitted support used the mode-5 `u32le` sample count.
pub(crate) fn uses_wide_sample_count(class: u8, payload: &[u8]) -> bool {
    admitted_wide_sample_count(class, payload).unwrap_or(false)
}

fn admitted_wide_sample_count(class: u8, payload: &[u8]) -> Option<bool> {
    let E5CurveSupportKind::Intersection { correspondence, .. } = parse(class, payload)?.kind
    else {
        return Some(false);
    };
    let E5ParameterProgram::Sampled {
        reference_parameters,
        ..
    } = correspondence.program
    else {
        return Some(false);
    };
    let count = reference_parameters.len();
    let mut position = 1usize;
    let curve_count: u8 = match (class, payload.first().copied()) {
        (0xbf..=0xc1, Some(0x82)) => 2,
        _ => return Some(false),
    };
    for _ in 0..curve_count {
        super::graph::e5_object_ref(payload, &mut position)?;
    }
    let (_, mode) = support_header(payload, &mut position)?;
    if mode != 5 {
        return Some(false);
    }
    let count_at = position.checked_add(16 + 24)?;
    let tail = payload.len().checked_sub(count_at)?;
    let encoded = u32::try_from(count).ok()?.to_le_bytes();
    let expected = count.checked_mul(16_usize)?.checked_add(4 + 28)?;
    let count_end = count_at.checked_add(4_usize)?;
    Some(tail == expected && payload.get(count_at..count_end) == Some(encoded.as_slice()))
}

fn sample_lane(view: &mut View<'_>, count: usize) -> Option<Vec<FiniteReal>> {
    read_lane(view, count, 8, finite)
}

/// Read `80+n mode 00` or `n:u32le mode 00`, where `n` counts the programs.
/// Both forms carry the same mode and separator.
fn support_header(payload: &[u8], position: &mut usize) -> Option<(u32, u8)> {
    let bytes = payload.get(*position..)?;
    let (programs, count_len) = match *bytes.first()? {
        lead @ 0x81..=0xff => (u32::from(lead.checked_sub(0x80_u8)?), 1_usize),
        _ => (View::u32_le_at(bytes, 0)?, 4_usize),
    };
    let header_len = count_len.checked_add(2_usize)?;
    let &[mode, 0] = bytes.get(count_len..header_len)? else {
        return None;
    };
    *position = position.checked_add(header_len)?;
    Some((programs, mode))
}

struct SupportHead {
    /// Record class. A two-reference class-`0xbf` record uses the
    /// class-`0xc0` productions.
    class: u8,
    curves: Vec<u32>,
    programs: u32,
    mode: u8,
    limits: usize,
}

fn support_head(class: u8, payload: &[u8]) -> Option<SupportHead> {
    let count = usize::from(payload.first()?.checked_sub(0x80)?);
    let class = match (class, count) {
        (0xbf, 2..) => 0xc0,
        (0xc0, 1..) | (0xc1, 2..) => class,
        _ => return None,
    };
    let mut position = 1;
    let mut curves = Vec::new();
    for _ in 0..count {
        curves.push(super::graph::e5_object_ref(payload, &mut position)?);
    }
    let (programs, mode) = support_header(payload, &mut position)?;
    Some(SupportHead {
        class,
        curves,
        programs,
        mode,
        limits: position,
    })
}

const PROGRAM_END_BYTES: usize = 12;

pub(crate) fn parse_edge_support(class: u8, payload: &[u8]) -> Option<E5EdgeSupport> {
    if let Some(support) = parse(class, payload) {
        return Some(E5EdgeSupport::Read(support));
    }
    let head = support_head(class, payload)?;
    let co_facets = u32::try_from(head.curves.len()).ok()?.checked_sub(1)?;
    if !(1..=co_facets).contains(&head.programs) || !matches!(head.mode, 1 | 2 | 3 | 5) {
        return None;
    }
    let mut view = View::over_retained(payload);
    view.seek(head.limits)?;
    let limits = range(&mut view)?;
    let map_accuracy = view.f64_le().and_then(NonNegativeLength::new);
    let repeated = head.programs == 1
        && co_facets == 1
        && payload
            .get(view.position()..)
            .and_then(<[u8]>::last_chunk::<PROGRAM_END_BYTES>)
            .is_some_and(|end| {
                View::u32_le_at(end, size_of::<f64>()) == Some(0)
                    && View::f64_le_at(end, 0).map(f64::to_bits)
                        == map_accuracy.map(|accuracy| accuracy.get().to_bits())
            });
    (limits[0] < limits[1]).then_some(E5EdgeSupport::Facets {
        curves: head.curves,
        map_accuracy,
        repeated,
    })
}

pub(crate) fn parse(class: u8, payload: &[u8]) -> Option<E5CurveSupport> {
    let SupportHead {
        class,
        curves,
        programs,
        mode,
        limits,
    } = support_head(class, payload)?;
    if programs != 1 {
        return None;
    }
    let mut view = View::over_retained(payload);
    view.seek(limits)?;
    let reference_range = range(&mut view)?;
    if let [reference_curve] = *curves {
        if mode != 0
            || view.f64_le().is_none_or(|v| v.to_bits() != 0)
            || view.u32_le() != Some(0)
            || !view.is_empty()
        {
            return None;
        }
        let support = E5CurveSupport {
            kind: E5CurveSupportKind::Boundary { reference_curve },
            range: reference_range,
        };
        return support.valid().then_some(support);
    }
    let curves = <[u32; 2]>::try_from(curves).ok()?;
    if class == 0xc0 && matches!(mode, 1 | 2) {
        let map_accuracy = NonNegativeLength::new(view.f64_le()?)?;
        let co_domain = range(&mut view)?;
        if mode == 2 {
            range(&mut view)?;
        }
        let fit_tolerance = NonNegativeLength::new(view.f64_le()?)?;
        if view.u32_le() != Some(0)
            || !view.is_empty()
            || map_accuracy.get().to_bits() != fit_tolerance.get().to_bits()
        {
            return None;
        }
        let support = E5CurveSupport {
            kind: E5CurveSupportKind::Intersection {
                curves,
                correspondence: E5EquivalentParameters {
                    map_accuracy,
                    co_domain,
                    program: E5ParameterProgram::Identity,
                    active_reference_limits: reference_range,
                    fit_tolerance,
                },
            },
            range: reference_range,
        };
        return support.valid().then_some(support);
    }
    if !matches!(mode, 3 | 5) {
        return None;
    }
    let (map_accuracy, co_domain) =
        (|| Some((NonNegativeLength::new(view.f64_le()?)?, range(&mut view)?)))()?;
    let program = if mode == 3 {
        let (scale, offset) = (|| Some((NonZeroReal::new(view.f64_le()?)?, finite(&mut view)?)))()?;
        E5ParameterProgram::Affine { scale, offset }
    } else {
        let count = mode5_sample_count(&mut view)?;
        let reference_parameters = sample_lane(&mut view, count)?;
        let co_parameters = sample_lane(&mut view, count)?;
        E5ParameterProgram::Sampled {
            reference_parameters,
            co_parameters,
        }
    };
    let (stored_active_limits, fit_tolerance) =
        (|| Some((range(&mut view)?, NonNegativeLength::new(view.f64_le()?)?)))()?;
    if view.u32_le() != Some(0) || !view.is_empty() {
        return None;
    }
    // A class-`0xc0` record keeps the header range as its useful reference
    // interval. Its stored active-limit pair may be a different ordered
    // interval.
    let active_reference_limits = if class == 0xc0 {
        reference_range
    } else {
        stored_active_limits
    };
    let support = E5CurveSupport {
        kind: E5CurveSupportKind::Intersection {
            curves,
            correspondence: E5EquivalentParameters {
                map_accuracy,
                co_domain,
                program,
                active_reference_limits,
                fit_tolerance,
            },
        },
        range: reference_range,
    };
    support.valid().then_some(support)
}

#[cfg(test)]
mod tests;
