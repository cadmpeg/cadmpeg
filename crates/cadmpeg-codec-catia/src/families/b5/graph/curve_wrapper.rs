// SPDX-License-Identifier: Apache-2.0
//! Parameter maps of the class-`23`, class-`24`, and class-`25` curves that
//! wrap the pcurves of an edge.

use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_ir::scalar::FiniteReal;

use super::{
    pcurve_parameter, B5Edge, B5IncidenceLane, B5ParameterIncidence, B5Pcurve,
    B5PcurveParameterization, B5Record,
};
use crate::wire::bytes::{f64_le, read_f64_array};
use crate::wire::tokens::counted_refs;

/// A curve over one or two pcurves. The parameter of the curve is the
/// parameter of the first pcurve.
#[derive(Debug, PartialEq)]
struct CurveWrapper {
    first: u32,
    second: Option<(u32, SecondParameter)>,
}

/// The parameter of the second pcurve as a function of the curve parameter.
#[derive(Debug, PartialEq)]
struct SecondParameter {
    map: ParameterMap,
    range: [f64; 2],
    tolerance: f64,
}

#[derive(Debug, PartialEq)]
enum ParameterMap {
    /// The curve parameter is `scale * second + offset`.
    Affine { scale: f64, offset: f64 },
    /// Pairs of the curve parameter, which increases, and the second parameter.
    Sampled(Vec<[f64; 2]>),
}

impl CurveWrapper {
    fn parse(record: &B5Record) -> Option<Self> {
        if record.family != 0xb5 || !matches!(record.class, 0x23..=0x25) {
            return None;
        }
        let (pcurves, position) = counted_refs(&record.payload)?;
        let body = record.payload.get(position..)?;
        if body.first() != Some(&0x81) {
            return None;
        }
        let form = *body.get(1)?;
        let scalars = body.get(2..)?;
        match (pcurves.as_slice(), form, scalars.len()) {
            (&[first], 0x01, 25) => Some(Self {
                first,
                second: None,
            }),
            (&[first, second], _, _) => Some(Self {
                first,
                second: Some((second, SecondParameter::parse(form, scalars)?)),
            }),
            _ => None,
        }
    }
}

impl SecondParameter {
    fn parse(form: u8, scalars: &[u8]) -> Option<Self> {
        let [lower, upper, tolerance, second_lower, second_upper] =
            read_f64_array::<5>(scalars, 0)?.map(FiniteReal::get);
        let map = match (form, scalars.len()) {
            (0x05, 49) => ParameterMap::Affine {
                scale: 1.0,
                offset: 0.0,
            },
            (0x09, 65) => ParameterMap::Affine {
                scale: 1.0,
                offset: lower - second_lower,
            },
            (0x0d, 81) => {
                let [scale, offset] = read_f64_array::<2>(scalars, 40)?.map(FiniteReal::get);
                ParameterMap::Affine { scale, offset }
            }
            (0x15, length) => {
                let count = usize::from(scalars.get(40)?.checked_sub(0x80)?);
                let lane = count.checked_mul(8)?;
                (count >= 2 && length == lane.checked_mul(2)?.checked_add(66)?).then_some(())?;
                let scalar = |at: usize| f64_le(scalars, at).map(FiniteReal::get);
                let pairs = (0..count)
                    .map(|index| Some([scalar(41 + 8 * index)?, scalar(41 + lane + 8 * index)?]))
                    .collect::<Option<Vec<_>>>()?;
                pairs
                    .windows(2)
                    .all(|pair| pair[0][0] < pair[1][0])
                    .then_some(ParameterMap::Sampled(pairs))?
            }
            _ => return None,
        };
        (lower < upper
            && second_lower < second_upper
            && !matches!(map, ParameterMap::Affine { scale: 0.0, .. }))
        .then_some(Self {
            map,
            range: [second_lower, second_upper],
            tolerance: tolerance.abs(),
        })
    }

    fn at(&self, parameter: f64) -> f64 {
        let value = match &self.map {
            ParameterMap::Affine { scale, offset } => (parameter - offset) / scale,
            ParameterMap::Sampled(pairs) => {
                let end = pairs
                    .partition_point(|pair| pair[0] <= parameter)
                    .clamp(1, pairs.len() - 1);
                let [[from, start], [to, stop]] = [pairs[end - 1], pairs[end]];
                start + (stop - start) * ((parameter - from) / (to - from))
            }
        };
        let [lower, upper] = self.range;
        let nearest = value.clamp(lower, upper);
        if (value - nearest).abs() <= self.tolerance {
            nearest
        } else {
            value
        }
    }
}

/// Pcurve object ids named by any curve wrapper referenced by `edges`.
pub(super) fn referenced_pcurves(
    edges: &BTreeMap<u32, B5Edge>,
    by_id: &HashMap<u32, &B5Record>,
) -> HashSet<u32> {
    let mut pcurves = HashSet::new();
    for edge in edges.values() {
        let Some(wrapper) = by_id
            .get(&edge.support)
            .and_then(|record| CurveWrapper::parse(record))
        else {
            continue;
        };
        pcurves.insert(wrapper.first);
        if let Some((second, _)) = wrapper.second {
            pcurves.insert(second);
        }
    }
    pcurves
}

/// Add the station of each wrapped pcurve to the two class-`06` incidences of
/// each edge. An incidence states the parameter of the curve wrapper of the
/// edge and can omit a pcurve.
pub(super) fn complete_incidences(
    edges: &BTreeMap<u32, B5Edge>,
    by_id: &HashMap<u32, &B5Record>,
    pcurves: &BTreeMap<u32, B5Pcurve>,
    incidences: &mut BTreeMap<u32, B5ParameterIncidence>,
) {
    for edge in edges.values() {
        let Some(wrapper) = by_id
            .get(&edge.support)
            .and_then(|record| CurveWrapper::parse(record))
        else {
            continue;
        };
        for incidence in edge.parameter_incidences {
            let Some(lanes) = incidences
                .get_mut(&incidence)
                .map(|incidence| &mut incidence.lanes)
            else {
                continue;
            };
            let lane = |curve: u32| -> Option<Option<&B5IncidenceLane>> {
                let mut matches = lanes.iter().filter(|lane| lane.curve == curve);
                let first = matches.next()?;
                if matches.all(|other| {
                    other.parameter == first.parameter && other.control == first.control
                }) {
                    Some(Some(first))
                } else {
                    Some(None)
                }
            };
            let first_lane = lane(wrapper.first);
            let station = match first_lane {
                Some(Some(station)) => station,
                Some(None) => continue,
                None => match lane(edge.support) {
                    Some(Some(station)) => station,
                    _ => continue,
                },
            };
            let station = B5IncidenceLane {
                curve: wrapper.first,
                parameter: station.parameter,
                control: station.control,
            };
            let second = wrapper
                .second
                .as_ref()
                .filter(|(second, _)| lane(*second).is_none())
                .and_then(|(second, map)| {
                    let parameter = pcurve_parameter(
                        pcurves,
                        wrapper.first,
                        (station.parameter, station.control),
                    )?;
                    first_arc_lane(
                        *second,
                        pcurves.get(second),
                        FiniteReal::new(map.at(parameter.get()))?,
                    )
                });
            if first_lane.is_none() {
                lanes.push(station);
            }
            lanes.extend(second);
        }
    }
}

/// State a curve parameter as a local parameter of the first arc.
fn first_arc_lane(
    curve: u32,
    pcurve: Option<&B5Pcurve>,
    parameter: FiniteReal,
) -> Option<B5IncidenceLane> {
    let start = match pcurve.map(|pcurve| (pcurve.parameterization, &pcurve.distinct_knots)) {
        Some((B5PcurveParameterization::Arcs { origin }, knots)) => knots.get(origin)?.get(),
        _ => 0.0,
    };
    Some(B5IncidenceLane {
        curve,
        parameter: FiniteReal::new(parameter.get() - start)?,
        control: 1,
    })
}

#[cfg(test)]
mod tests;
