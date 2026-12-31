// SPDX-License-Identifier: Apache-2.0
//! Parameter maps of the class-`23`, class-`24`, and class-`25` curves that
//! wrap the pcurves of an edge.

use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_ir::scalar::{FiniteReal, NonZeroReal};

use super::{
    chart_curve_payload, parse_circle_pcurve_fields, pcurve_parameter, B5Edge, B5IncidenceLane,
    B5ParameterIncidence, B5Pcurve, B5PcurveParameterization, B5Record, B5Surface,
};
use crate::families::b5::parameter_map::{self, SampledParameterMap};
use crate::families::chart_curve::{ChartCurve, ChartShape};
use crate::families::parameter_map::{
    constant_shift, constant_speed_affine, interpolated_image, is_identity_map, site_image,
    AffineMap,
};
use crate::nurbs::LaneRefusals;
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
        const WRAPPER_MAP_REL_TOL: f64 = 1.0e-9;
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
        let map = AffineMap {
            scale: NonZeroReal::new(scale)?,
            offset: FiniteReal::new(offset)?,
        };
        let tolerance = tolerance.abs();
        let agrees = |mapped: f64, end: f64| {
            mapped.is_finite()
                && (mapped - end).abs()
                    <= tolerance.max(WRAPPER_MAP_REL_TOL * (1.0 + mapped.abs().max(end.abs())))
        };
        (lower < upper
            && second_lower < second_upper
            && map.maps_interval([second_lower, second_upper], [lower, upper], agrees))
        .then_some(Self {
            map: ParameterMap::Affine(map),
            range: [second_lower, second_upper],
            tolerance,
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

    /// The second parameter at `parameter`, and whether it lies between two
    /// stored sites without an exact identity, constant-shift, or
    /// constant-speed affine proof.
    fn at(&self, parameter: f64, speeds: Option<[f64; 2]>) -> Option<(f64, bool)> {
        let (value, interpolated) = match &self.map {
            ParameterMap::Affine(map) => (map.preimage(parameter), false),
            ParameterMap::Sampled(pairs) => {
                let pairs_iter = || pairs.iter().copied();
                if let Some(image) = site_image(pairs_iter(), parameter) {
                    (image, false)
                } else {
                    let (first, last) = (pairs.first()?, pairs.last()?);
                    if !(first[0]..=last[0]).contains(&parameter) {
                        return None;
                    }
                    if is_identity_map(pairs_iter()) {
                        (parameter, false)
                    } else if let Some(shift) = constant_shift(pairs_iter(), self.tolerance) {
                        (parameter + shift, false)
                    } else if let (Some([s1, s2]), [p0, p1]) = (speeds, pairs.as_slice()) {
                        if let Some(affine) =
                            constant_speed_affine([*p0, *p1], self.tolerance, s1, s2)
                        {
                            (affine.image(parameter), false)
                        } else {
                            (interpolated_image(pairs_iter(), parameter)?, true)
                        }
                    } else {
                        (interpolated_image(pairs_iter(), parameter)?, true)
                    }
                }
            }
        };
        let [lower, upper] = self.range;
        let nearest = value.clamp(lower, upper);
        if (value - nearest).abs() > self.tolerance {
            return None;
        }
        Some((nearest, interpolated))
    }
}

/// The constant 3D arc-length speed of an analytic `0x18` line or `0x19`
/// circle pcurve on its resolved support surface, or `None` when the speed
/// varies along the curve or the surface is unsupported.
fn constant_speed_pcurve(record: &B5Record, surfaces: &BTreeMap<u32, B5Surface>) -> Option<f64> {
    let (surface_id, line) = match record.class {
        0x18 => {
            let (surface_id, tail) = chart_curve_payload(record, 0x18)?;
            let line = ChartCurve::object_line(tail)?;
            let ChartShape::Line { origin, direction } = line.shape else {
                return None;
            };
            (surface_id, Some((origin, direction)))
        }
        0x19 => (parse_circle_pcurve_fields(record)?.surface, None),
        _ => return None,
    };
    let speed = match (surfaces.get(&surface_id)?, line) {
        (B5Surface::Plane { chart_scale, .. }, Some((_, [du, dv]))) => {
            chart_scale.get() * du.hypot(dv)
        }
        (B5Surface::Plane { chart_scale, .. }, None) => chart_scale.get(),
        (
            B5Surface::Cylinder {
                radius,
                angular_scale,
                chart_scale,
                ..
            },
            Some((_, [du, dv])),
        ) => {
            let u_speed = du * radius.get() / angular_scale.get();
            let v_speed = dv * chart_scale.get();
            u_speed.hypot(v_speed)
        }
        (
            B5Surface::Cone {
                radial_angle,
                reference_radius,
                angular_scale,
                slant_shift,
                chart_scale,
                ..
            },
            Some(([_, v], [du, dv])),
        ) if du == 0.0 || dv == 0.0 => {
            if du == 0.0 {
                dv.abs() * chart_scale.get()
            } else {
                let r = reference_radius.get()
                    + (v - slant_shift.get()) * chart_scale.get() * radial_angle.get().cos();
                (du * r / angular_scale.get()).abs()
            }
        }
        (
            B5Surface::Sphere {
                radius,
                construction_radius,
                ..
            },
            Some(([_, v], [du, dv])),
        ) if du == 0.0 || dv == 0.0 => {
            let scale = radius.get() / construction_radius.get();
            if du == 0.0 {
                (dv * scale).abs()
            } else {
                (du * scale * (v / construction_radius.get()).cos()).abs()
            }
        }
        (
            B5Surface::Torus {
                major_radius,
                minor_radius,
                major_scale,
                minor_scale,
                ..
            },
            Some(([_, v], [du, dv])),
        ) if du == 0.0 || dv == 0.0 => {
            if du == 0.0 {
                (dv * minor_radius.get() / minor_scale.get()).abs()
            } else {
                let r = major_radius.get() + minor_radius.get() * (v / minor_scale.get()).cos();
                (du * r / major_scale.get()).abs()
            }
        }
        _ => return None,
    };
    (speed.is_finite() && speed > 0.0).then_some(speed)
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
    surfaces: &BTreeMap<u32, B5Surface>,
    pcurves: &BTreeMap<u32, B5Pcurve>,
    incidences: &mut BTreeMap<u32, B5ParameterIncidence>,
    refusal: &mut LaneRefusals,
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
                    let speeds = by_id.get(&wrapper.first).zip(by_id.get(second)).and_then(
                        |(first, second)| {
                            Some([
                                constant_speed_pcurve(first, surfaces)?,
                                constant_speed_pcurve(second, surfaces)?,
                            ])
                        },
                    );
                    let (image, interpolated) = map.at(parameter.get(), speeds)?;
                    let lane =
                        first_arc_lane(*second, pcurves.get(second), FiniteReal::new(image)?)?;
                    if interpolated {
                        refusal.push_sampled_endpoint_station_inferred(
                            format_args!("object {incidence}"),
                            format_args!("object {}", edge.support),
                            image,
                        );
                    }
                    Some(lane)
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
    use super::{
        complete_incidences, B5Edge, B5IncidenceLane, B5ParameterIncidence, B5Record, B5Surface,
        CurveWrapper,
    };
    use crate::families::b5::graph::B5EdgeTerminalControl;
    use crate::nurbs::LaneRefusals;
    use cadmpeg_ir::scalar::FiniteReal;
    use std::collections::{BTreeMap, HashMap};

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

    #[test]
    fn a_station_between_two_sites_of_the_map_is_reported() {
        let number = |value| FiniteReal::new(value).expect("finite");
        let wrapper = B5Record {
            offset: 0,
            family: 0xb5,
            class: 0x25,
            object_id: 40,
            payload: sampled([0.0, 1.0, 4.0], [0.0, 2.0], 0.01, 1),
        };
        let edge = B5Edge {
            object_id: 30,
            support: 40,
            vertices: [60, 61],
            parameter_incidences: [50, 51],
            terminal_control: B5EdgeTerminalControl::Control01,
        };
        let stated: BTreeMap<_, _> = [(50, 1.5), (51, 2.0)]
            .map(|(object_id, parameter)| {
                let lanes = vec![B5IncidenceLane {
                    curve: 40,
                    parameter: number(parameter),
                    control: 1,
                }];
                (object_id, B5ParameterIncidence { object_id, lanes })
            })
            .into();
        let edges = BTreeMap::from([(30, edge)]);
        let by_id = HashMap::from([(40, &wrapper)]);
        let mut refusal = LaneRefusals::new();
        // A stream whose graph is built twice states the station once.
        for mut incidences in [stated.clone(), stated] {
            complete_incidences(
                &edges,
                &by_id,
                &BTreeMap::new(),
                &BTreeMap::new(),
                &mut incidences,
                &mut refusal,
            );
            let second = |incidence: u32| {
                let lanes = &incidences[&incidence].lanes;
                lanes.last().map(|lane| (lane.curve, lane.parameter.get()))
            };
            assert_eq!([50, 51].map(second), [Some((2, 2.5)), Some((2, 4.0))]);
        }
        let notes = refusal.take_notes();
        assert_eq!(notes.len(), 1);
        assert_eq!(
            notes[0].code,
            crate::loss::CatiaLossCode::TopologyEndpointStationReadingInferred.kind()
        );
        assert!(notes[0].message.contains("object 50"));
    }

    fn sampled_with_refs(
        reference: &[f64],
        co: &[f64],
        active: [f64; 2],
        fit_tolerance: f64,
    ) -> Vec<u8> {
        assert_eq!(reference.len(), co.len());
        let mut scalars = vec![0x82, 0x81, 0x82, 0x81, 0x15];
        for value in [
            reference[0],
            reference[reference.len() - 1],
            fit_tolerance,
            co[0].min(co[co.len() - 1]),
            co[0].max(co[co.len() - 1]),
        ] {
            scalars.extend(value.to_le_bytes());
        }
        scalars.push(0x80 + u8::try_from(reference.len()).expect("small count"));
        for value in reference
            .iter()
            .chain(co)
            .chain(&active)
            .chain(std::iter::once(&fit_tolerance))
        {
            scalars.extend(value.to_le_bytes());
        }
        scalars.push(0x01);
        scalars
    }

    #[test]
    fn identity_and_constant_shift_sampled_maps_report_no_interpolation_loss() {
        let number = |value| FiniteReal::new(value).expect("finite");
        let run = |reference: &[f64], co: &[f64], fit: f64, station: f64| {
            let wrapper = B5Record {
                offset: 0,
                family: 0xb5,
                class: 0x25,
                object_id: 40,
                payload: sampled_with_refs(
                    reference,
                    co,
                    [reference[0], reference[reference.len() - 1]],
                    fit,
                ),
            };
            let edge = B5Edge {
                object_id: 30,
                support: 40,
                vertices: [60, 61],
                parameter_incidences: [50, 51],
                terminal_control: B5EdgeTerminalControl::Control01,
            };
            let mut incidences: BTreeMap<_, _> =
                [(50, station), (51, reference[reference.len() - 1])]
                    .map(|(object_id, parameter)| {
                        (
                            object_id,
                            B5ParameterIncidence {
                                object_id,
                                lanes: vec![B5IncidenceLane {
                                    curve: 40,
                                    parameter: number(parameter),
                                    control: 1,
                                }],
                            },
                        )
                    })
                    .into();
            let edges = BTreeMap::from([(30, edge)]);
            let by_id = HashMap::from([(40, &wrapper)]);
            let mut refusal = LaneRefusals::new();
            complete_incidences(
                &edges,
                &by_id,
                &BTreeMap::new(),
                &BTreeMap::new(),
                &mut incidences,
                &mut refusal,
            );
            let mapped = incidences[&50]
                .lanes
                .iter()
                .find(|lane| lane.curve == 2)
                .map(|lane| lane.parameter.get());
            (mapped, refusal.take_notes().len())
        };

        // Two-sample exact identity settles without loss (matching consolidated stations).
        assert_eq!(run(&[2.0, 10.0], &[2.0, 10.0], 1.0e-3, 6.0), (Some(6.0), 0));
        // Three-sample machine-precision constant shift settles without loss.
        assert_eq!(
            run(&[0.0, 5.0, 10.0], &[-3.5, 1.5, 6.5], 1.0e-15, 2.25),
            (Some(-1.25), 0)
        );
        // Two-sample shift still reports interpolation loss.
        assert_eq!(
            run(&[0.0, 10.0], &[-3.5, 6.5], 1.0e-15, 2.25),
            (Some(-1.25), 1)
        );
        // Three-sample shift with loose fit tolerance still reports interpolation loss.
        assert_eq!(
            run(&[0.0, 5.0, 10.0], &[-3.5, 1.5, 6.5], 1.0e-3, 2.25),
            (Some(-1.25), 1)
        );
        // Non-constant three-sample map still reports interpolation loss.
        assert_eq!(
            run(&[0.0, 5.0, 10.0], &[0.0, 6.0, 10.0], 1.0e-15, 2.5),
            (Some(3.0), 1)
        );
    }

    #[test]
    fn identity_map_does_not_extrapolate_outside_stored_sites() {
        let wrapper = CurveWrapper::parse(&B5Record {
            offset: 0,
            family: 0xb5,
            class: 0x25,
            object_id: 1,
            payload: sampled_with_refs(&[2.0, 10.0], &[2.0, 10.0], [2.0, 10.0], 1.0e-3),
        })
        .expect("valid wrapper");
        let (_, map) = wrapper.second.expect("second parameter");
        assert_eq!(map.at(6.0, None), Some((6.0, false)));
        assert_eq!(map.at(1.5, None), None);
        assert_eq!(map.at(10.5, None), None);
    }

    #[test]
    fn two_site_constant_speed_analytic_pcurves_settle_only_when_exact() {
        use crate::checked::ExactUnitVector3;
        use cadmpeg_ir::scalar::{
            FinitePoint3, IncreasingParameterInterval, OrthonormalFrame3, PositiveLength,
            PositiveReal,
        };

        let fr = |v: f64| FiniteReal::new(v).expect("finite");
        let unit = |v: [f64; 3]| ExactUnitVector3::new(v).expect("unit");
        let plane = B5Surface::Plane {
            origin: FinitePoint3::new([0.0, 0.0, 0.0].into()).expect("origin"),
            frame: OrthonormalFrame3::IDENTITY,
            direction_v: unit([0.0, 1.0, 0.0]),
            u_range: IncreasingParameterInterval::between(fr(-10.0), fr(10.0)).expect("u"),
            v_range: IncreasingParameterInterval::between(fr(-10.0), fr(10.0)).expect("v"),
            chart_scale: PositiveReal::ONE,
        };
        let cylinder = B5Surface::Cylinder {
            origin: FinitePoint3::new([0.0, 0.0, 0.0].into()).expect("origin"),
            frame: OrthonormalFrame3::IDENTITY,
            radius: PositiveLength::new(5.0).expect("radius"),
            u_range: IncreasingParameterInterval::between(fr(-10.0), fr(10.0)).expect("u"),
            v_range: IncreasingParameterInterval::between(fr(-10.0), fr(10.0)).expect("v"),
            angular_scale: fr(2.5), // u speed = 5.0 / 2.5 = 2.0
            chart_origin: fr(0.0),
            chart_scale: PositiveReal::ONE,
        };
        let mut line_payload = vec![0x81, 0x8a, 0x01]; // surface id 10, compact control 0
        for value in [0.0_f64, 0.0, 1.0, 0.0, 0.0, 4.0] {
            line_payload.extend(value.to_le_bytes());
        }
        let line_rec = B5Record {
            offset: 0,
            family: 0xb5,
            class: 0x18,
            object_id: 1,
            payload: line_payload,
        };
        let mut circle_payload = vec![0x81, 0x8b]; // surface id 11
        for value in [0.0_f64, 0.0] {
            circle_payload.extend(value.to_le_bytes());
        }
        circle_payload.extend([0x05, 0x05]);
        for value in [3.0_f64, 0.0, 8.0, 1.0, 0.0] {
            circle_payload.extend(value.to_le_bytes());
        }
        let circle_rec = B5Record {
            offset: 0,
            family: 0xb5,
            class: 0x19,
            object_id: 2,
            payload: circle_payload,
        };
        let surfaces = BTreeMap::from([(10, cylinder), (11, plane)]);
        let wrapper = B5Record {
            offset: 0,
            family: 0xb5,
            class: 0x25,
            object_id: 40,
            payload: sampled_with_refs(&[0.0, 4.0], &[8.0, 0.0], [0.0, 4.0], 1.0e-13),
        };
        let edge = B5Edge {
            object_id: 30,
            support: 40,
            vertices: [60, 61],
            parameter_incidences: [50, 51],
            terminal_control: B5EdgeTerminalControl::Control01,
        };
        let run = |surfaces: &BTreeMap<u32, B5Surface>, fit: f64| {
            let mut wrapper = wrapper.clone();
            wrapper.payload = sampled_with_refs(&[0.0, 4.0], &[8.0, 0.0], [0.0, 4.0], fit);
            let mut incidences: BTreeMap<_, _> = [(50, 1.5), (51, 4.0)]
                .map(|(object_id, parameter)| {
                    (
                        object_id,
                        B5ParameterIncidence {
                            object_id,
                            lanes: vec![B5IncidenceLane {
                                curve: 40,
                                parameter: fr(parameter),
                                control: 1,
                            }],
                        },
                    )
                })
                .into();
            let edges = BTreeMap::from([(30, edge)]);
            let by_id = HashMap::from([(1, &line_rec), (2, &circle_rec), (40, &wrapper)]);
            let mut refusal = LaneRefusals::new();
            complete_incidences(
                &edges,
                &by_id,
                surfaces,
                &BTreeMap::new(),
                &mut incidences,
                &mut refusal,
            );
            let mapped = incidences[&50]
                .lanes
                .iter()
                .find(|lane| lane.curve == 2)
                .map(|lane| lane.parameter.get());
            (mapped, refusal.take_notes().len())
        };
        // Exact speed ratio 2:1 (cylinder line speed 2.0 vs plane circle speed 1.0) settles cleanly.
        assert_eq!(run(&surfaces, 1.0e-13), (Some(5.0), 0));
        // Loose fit tolerance still reports interpolation loss.
        assert_eq!(run(&surfaces, 1.0e-3), (Some(5.0), 1));
        // Missing surface metadata still reports interpolation loss.
        assert_eq!(run(&BTreeMap::new(), 1.0e-13), (Some(5.0), 1));
    }

    #[test]
    fn form_0d_wrapper_with_mismatched_offset_refuses_map() {
        let mut payload = vec![0x82, 0x81, 0x82, 0x81, 0x0d];
        for value in [0.0_f64, 2.0, 1.0e-3, 0.0, 2.0, 1.0, 5.0, 0.0, 0.0, 0.0] {
            payload.extend(value.to_le_bytes());
        }
        payload.push(0x01);
        let wrapper = B5Record {
            offset: 0,
            family: 0xb5,
            class: 0x25,
            object_id: 40,
            payload,
        };
        let edge = B5Edge {
            object_id: 30,
            support: 40,
            vertices: [60, 61],
            parameter_incidences: [50, 51],
            terminal_control: B5EdgeTerminalControl::Control01,
        };
        let fr = |v: f64| FiniteReal::new(v).expect("finite");
        let mut incidences: BTreeMap<_, _> = [(50, 0.0), (51, 2.0)]
            .map(|(object_id, parameter)| {
                (
                    object_id,
                    B5ParameterIncidence {
                        object_id,
                        lanes: vec![B5IncidenceLane {
                            curve: 40,
                            parameter: fr(parameter),
                            control: 1,
                        }],
                    },
                )
            })
            .into();
        let edges = BTreeMap::from([(30, edge)]);
        let by_id = HashMap::from([(40, &wrapper)]);
        let mut refusal = LaneRefusals::new();
        complete_incidences(
            &edges,
            &by_id,
            &BTreeMap::new(),
            &BTreeMap::new(),
            &mut incidences,
            &mut refusal,
        );
        assert!(
            incidences[&50].lanes.iter().all(|lane| lane.curve != 2),
            "form 0d offset missing p0 by 5 must not complete a station for the second pcurve"
        );
    }
}
