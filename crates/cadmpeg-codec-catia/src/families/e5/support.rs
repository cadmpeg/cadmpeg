// SPDX-License-Identifier: Apache-2.0
//! Complete E5 boundary and equivalent-parameter support programs.

use cadmpeg_core::decode::{u64_from_index, View};
use cadmpeg_ir::scalar::{FiniteReal, NonNegativeLength, NonZeroReal};
use serde::{Deserialize, Serialize};

const MAP_ARITHMETIC_ULPS: f64 = 32.0;

/// Relative distance within which a parameter is a stored sample site.
const EPS_CORRESPONDENCE_SITE: f64 = 1.0e-9;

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
    /// The reference parameter of a co-facet parameter, or the co-facet
    /// parameter of a reference parameter when `to_reference` is false. A
    /// sampled program answers at its stored sites only.
    fn image(&self, parameter: f64, to_reference: bool) -> Option<f64> {
        match self {
            Self::Identity => Some(parameter),
            Self::Affine { scale, offset } if to_reference => {
                Some(scale.get() * parameter + offset.get())
            }
            Self::Affine { scale, offset } => Some((parameter - offset.get()) / scale.get()),
            Self::Sampled {
                reference_parameters,
                co_parameters,
            } => {
                let (from, to) = if to_reference {
                    (co_parameters, reference_parameters)
                } else {
                    (reference_parameters, co_parameters)
                };
                let tolerance = EPS_CORRESPONDENCE_SITE * (1.0 + parameter.abs());
                from.iter()
                    .zip(to)
                    .find(|(site, _)| (site.get() - parameter).abs() <= tolerance)
                    .map(|(_, image)| image.get())
            }
        }
    }
}

/// The curve support of an edge use of the result body.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum E5EdgeSupport {
    /// A complete boundary or intersection program.
    Read(E5CurveSupport),
    /// A support whose correspondence programs do not match a production.
    Facets {
        /// The reference facet and the co-facets.
        curves: Vec<u32>,
        /// The map accuracy of the first program.
        map_accuracy: Option<NonNegativeLength>,
        /// Whether the one program of the record repeats the map accuracy as
        /// its fit tolerance.
        repeated: bool,
    },
}

impl E5EdgeSupport {
    /// Facets in source order; the reference facet comes first.
    pub(crate) fn pcurves(&self) -> &[u32] {
        match self {
            Self::Read(support) => support.pcurves(),
            Self::Facets { curves, .. } => curves,
        }
    }

    /// The other facet of `pcurve`.
    pub(crate) fn other_facet(&self, pcurve: u32) -> Option<u32> {
        match *self.pcurves() {
            [reference, co] if reference != co && pcurve == reference => Some(co),
            [reference, co] if reference != co && pcurve == co => Some(reference),
            _ => None,
        }
    }

    /// The parameter of `pcurve` that corresponds to `parameter` on its other
    /// facet.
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

    /// Greatest distance between corresponding points of the two facets.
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

    /// The map accuracy of a support that stores it a second time, bit for bit,
    /// as the fit tolerance.
    pub(crate) fn confirmed_accuracy(&self) -> Option<NonNegativeLength> {
        match self {
            Self::Read(_) | Self::Facets { repeated: true, .. } => self.map_accuracy(),
            Self::Facets { .. } => None,
        }
    }

    /// Whether this support has a second facet.
    pub(crate) fn is_intersection(&self) -> bool {
        match self {
            Self::Read(support) => support.is_intersection(),
            Self::Facets { .. } => true,
        }
    }
}

impl E5CurveSupport {
    /// Facets in source order; the reference facet comes first.
    pub(crate) fn pcurves(&self) -> &[u32] {
        match &self.kind {
            E5CurveSupportKind::Boundary { reference_curve } => {
                std::slice::from_ref(reference_curve)
            }
            E5CurveSupportKind::Intersection { curves, .. } => curves,
        }
    }

    /// Whether this support has a second facet.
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
                if reference_parameters.len() < 2
                    || reference_parameters.len() != co_parameters.len()
                    || !monotone(reference_parameters)
                    || !monotone(co_parameters)
                    || !within(reference_parameters, self.range)
                    || !within(co_parameters, map.co_domain)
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
        absolute - f64::from_bits(bits - 1)
    } else {
        f64::from_bits(bits + 1) - absolute
    }
}

fn monotone(values: &[FiniteReal]) -> bool {
    values.windows(2).all(|pair| pair[0] < pair[1])
        || values.windows(2).all(|pair| pair[0] > pair[1])
}

fn within(values: &[FiniteReal], limits: [FiniteReal; 2]) -> bool {
    let tolerance = MAP_ARITHMETIC_ULPS
        * values
            .iter()
            .chain(&limits)
            .map(|v| ulp(v.get()))
            .fold(0.0_f64, f64::max);
    tolerance.is_finite()
        && values.iter().all(|v| {
            v.get() >= limits[0].get() - tolerance && v.get() <= limits[1].get() + tolerance
        })
}

fn finite(view: &mut View<'_>) -> Option<FiniteReal> {
    FiniteReal::new(view.f64_le()?)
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
            if (2..=127).contains(&count) && remaining == 1 + 16 * count + 28 {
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
    let count_at = position + 16 + 24;
    let tail = payload.len().checked_sub(count_at)?;
    let encoded = u32::try_from(count).ok()?.to_le_bytes();
    Some(
        tail == 4 + 16 * count + 28
            && payload.get(count_at..count_at + 4) == Some(encoded.as_slice()),
    )
}

fn sample_lane(view: &mut View<'_>, count: usize) -> Option<Vec<FiniteReal>> {
    view.counted(u64_from_index(count), 8)?;
    let mut values = Vec::new();
    for _ in 0..count {
        let value = finite(view)?;
        values.push(value);
    }
    Some(values)
}

/// Read `80+n mode 00` or `n:u32le mode 00`, where `n` counts the programs.
/// Both forms carry the same mode and separator.
fn support_header(payload: &[u8], position: &mut usize) -> Option<(u32, u8)> {
    let bytes = payload.get(*position..)?;
    let (programs, count_len) = match *bytes.first()? {
        lead @ 0x81..=0xff => (u32::from(lead - 0x80), 1),
        _ => (View::u32_le_at(bytes, 0)?, 4),
    };
    let &[mode, 0] = bytes.get(count_len..count_len + 2)? else {
        return None;
    };
    *position += count_len + 2;
    Some((programs, mode))
}

/// Fields before the correspondence program.
struct SupportHead {
    /// Record class. A two-reference class-`0xbf` record uses the
    /// class-`0xc0` productions.
    class: u8,
    /// The reference facet and the co-facets.
    curves: Vec<u32>,
    /// Number of stored programs.
    programs: u32,
    /// Mode of the first program.
    mode: u8,
    /// Payload offset of the reference limits.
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

/// The fit tolerance and the zero word at the end of a correspondence program.
const PROGRAM_END_BYTES: usize = 12;

/// Read the support of a result-body edge use.
///
/// A record with a co-facet, an admitted header, a first mode of `1`, `2`,
/// `3`, or `5`, and increasing reference limits keeps its facets and the map
/// accuracy of its first program when its correspondence programs do not match a
/// production. The fit tolerance and a zero word end each program.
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

/// Admit the complete payload. Unknown or malformed modes remain native-only.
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
