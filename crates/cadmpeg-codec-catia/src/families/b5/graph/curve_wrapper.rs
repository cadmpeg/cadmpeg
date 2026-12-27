// SPDX-License-Identifier: Apache-2.0
//! Parameter maps of the class-`23`, class-`24`, and class-`25` curves that
//! wrap the pcurves of an edge.

use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_ir::scalar::{FiniteReal, NonZeroReal};

use super::{
    pcurve_parameter, B5Edge, B5IncidenceLane, B5ParameterIncidence, B5Pcurve,
    B5PcurveParameterization, B5Record,
};
use crate::families::b5::parameter_map::{self, SampledParameterMap};
use crate::families::parameter_map::{interpolated_image, site_image, AffineMap};
use crate::wire::bytes::read_f64_array;
use crate::wire::tokens::counted_refs;

#[derive(Debug, PartialEq)]
struct CurveWrapper {
    first: u32,
    second: Option<(u32, SecondParameter)>,
}

#[derive(Debug, PartialEq)]
struct SecondParameter {
    map: ParameterMap,
    range: [f64; 2],
    tolerance: f64,
}

#[derive(Debug, PartialEq)]
enum ParameterMap {
    Affine(AffineMap),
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
        if form == 0x15 {
            let map = parameter_map::parse(&record.payload)?;
            return Some(Self {
                first: map.reference,
                second: Some((map.co_curve, SecondParameter::sampled(&map))),
            });
        }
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
        let (scale, offset) = match (form, scalars.len()) {
            (0x05, 49) => (1.0, 0.0),
            (0x09, 65) => (1.0, lower - second_lower),
            (0x0d, 81) => read_f64_array::<2>(scalars, 40)?
                .map(FiniteReal::get)
                .into(),
            _ => return None,
        };
        (lower < upper && second_lower < second_upper).then_some(Self {
            map: ParameterMap::Affine(AffineMap {
                scale: NonZeroReal::new(scale)?,
                offset: FiniteReal::new(offset)?,
            }),
            range: [second_lower, second_upper],
            tolerance: tolerance.abs(),
        })
    }

    fn sampled(map: &SampledParameterMap) -> Self {
        let sites = map.reference_parameters.iter().zip(&map.co_parameters);
        Self {
            map: ParameterMap::Sampled(sites.map(|(from, to)| [from.get(), to.get()]).collect()),
            range: map.co_domain.endpoints(),
            tolerance: map.fit_tolerance.get(),
        }
    }

    fn at(&self, parameter: f64) -> Option<f64> {
        let value = match &self.map {
            ParameterMap::Affine(map) => map.preimage(parameter),
            ParameterMap::Sampled(pairs) => site_image(pairs.iter().copied(), parameter)
                .or_else(|| interpolated_image(pairs.iter().copied(), parameter))?,
        };
        let [lower, upper] = self.range;
        let nearest = value.clamp(lower, upper);
        Some(if (value - nearest).abs() <= self.tolerance {
            nearest
        } else {
            value
        })
    }
}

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
                        FiniteReal::new(map.at(parameter.get())?)?,
                    )
                });
            if first_lane.is_none() {
                lanes.push(station);
            }
            lanes.extend(second);
        }
    }
}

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
mod tests {
    use super::{B5Record, CurveWrapper};

    fn sampled(co: [f64; 3], active: [f64; 2], repeated_fit: f64, terminal: u8) -> Vec<u8> {
        let mut scalars = vec![0x82, 0x81, 0x82, 0x81, 0x15];
        for value in [0.0_f64, 2.0, 0.01, 0.0, 4.0] {
            scalars.extend(value.to_le_bytes());
        }
        scalars.push(0x83);
        for value in [0.0, 1.0, 2.0]
            .into_iter()
            .chain(co)
            .chain(active)
            .chain([repeated_fit])
        {
            scalars.extend(value.to_le_bytes());
        }
        scalars.push(terminal);
        scalars
    }

    #[test]
    fn a_sampled_map_that_contradicts_its_own_fields_is_refused() {
        let admitted = |payload: &[u8]| {
            CurveWrapper::parse(&B5Record {
                offset: 0,
                family: 0xb5,
                class: 0x25,
                object_id: 1,
                payload: payload.to_vec(),
            })
            .is_some()
        };
        assert!(admitted(&sampled([0.0, 1.0, 4.0], [0.0, 2.0], 0.01, 1)));
        assert!(admitted(&sampled([4.0, 1.0, 0.0], [0.5, 1.5], 0.01, 1)));
        assert_eq!(
            [
                sampled([0.0, 3.0, 1.0], [0.0, 2.0], 0.01, 1),
                sampled([0.0, 1.0, 5.0], [0.0, 2.0], 0.01, 1),
                sampled([0.0, 1.0, 4.0], [0.0, 3.0], 0.01, 1),
                sampled([0.0, 1.0, 4.0], [0.0, 2.0], 0.02, 1),
                sampled([0.0, 1.0, 4.0], [0.0, 2.0], 0.01, 0),
            ]
            .map(|scalars| admitted(&scalars)),
            [false; 5]
        );
    }
}
