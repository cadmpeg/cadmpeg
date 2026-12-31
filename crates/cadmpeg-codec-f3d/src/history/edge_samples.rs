// SPDX-License-Identifier: Apache-2.0
use std::collections::HashMap;

use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::finite_or_refusal;
#[cfg(test)]
use cadmpeg_ir::geometry::SolvedCurveGeometry;
#[cfg(test)]
use cadmpeg_ir::math::Point3;

#[cfg(test)]
pub(super) fn historical_edge_samples(
    brep: &cadmpeg_asm::brep::AsmBrep,
) -> Result<
    Vec<cadmpeg_f3d_native::history_records::AsmHistoricalEdgeSample>,
    cadmpeg_core::decode::ResourceLimit,
> {
    historical_edge_samples_with_mode(brep, true)
}

pub(super) fn historical_edge_samples_compact(
    brep: &cadmpeg_asm::brep::AsmBrep,
) -> Result<
    Vec<cadmpeg_f3d_native::history_records::AsmHistoricalEdgeSample>,
    cadmpeg_core::decode::ResourceLimit,
> {
    historical_edge_samples_with_mode(brep, false)
}

fn historical_edge_samples_with_mode(
    brep: &cadmpeg_asm::brep::AsmBrep,
    include_bounds_and_carrier: bool,
) -> Result<
    Vec<cadmpeg_f3d_native::history_records::AsmHistoricalEdgeSample>,
    cadmpeg_core::decode::ResourceLimit,
> {
    let curves = brep
        .curves
        .iter()
        .map(|curve| (curve.id.as_str(), curve))
        .collect::<HashMap<_, _>>();
    let constructions = brep
        .procedural_curves
        .iter()
        .map(|(_, construction)| (&construction.id, construction))
        .collect::<HashMap<_, _>>();
    let mut helix_edges = Vec::new();
    let mut samples = Vec::new();
    for edge in &brep.edges {
        let Some(curve) = edge.curve().and_then(|curve| curves.get(curve.as_str())) else {
            continue;
        };
        let construction = curve
            .geometry
            .procedural_construction()
            .and_then(|id| constructions.get(id).copied());
        let Some([start, end]) =
            cadmpeg_ir::eval::edge_sample::edge_interval(edge, curve, construction)
        else {
            continue;
        };
        let Some(edge_ref) = super::body_closures::stable_ref(edge.id.as_str()) else {
            continue;
        };
        let Some(geometry) = curve.geometry.solved() else {
            helix_edges.push((*curve, edge_ref, [start, end]));
            continue;
        };
        // The interval does not count in the parameters of such a cache.
        if curve.parameter_geometry(construction).is_none() {
            continue;
        }
        let Some((interior, tangent)) =
            cadmpeg_ir::eval::edge_sample::middle(geometry, [start, end])?
        else {
            continue;
        };
        let (bounds, carrier) = if include_bounds_and_carrier {
            #[cfg(test)]
            {
                (
                    sampled_bounds(geometry, start, end)?,
                    carrier(geometry, start, end),
                )
            }
            #[cfg(not(test))]
            {
                (None, None)
            }
        } else {
            (None, None)
        };
        samples.push(
            cadmpeg_f3d_native::history_records::AsmHistoricalEdgeSample::new(
                edge_ref,
                interior.get(),
                tangent.map(|tangent| *tangent.as_raw()),
                bounds,
                carrier,
            ),
        );
    }
    if !helix_edges.is_empty() {
        let mut definitions = HashMap::new();
        let mut ir = cadmpeg_ir::CadIr::empty();
        for (owner, definition) in &brep.procedural_curves {
            cadmpeg_core::decode::insert_unique(
                &mut definitions,
                (owner.clone(), definition.id.clone()),
                definition,
            );
            ir.geometry.procedural_curves.push(definition.clone());
        }
        for candidate in &brep.curves {
            if candidate.geometry.procedural_construction().is_some() {
                ir.geometry.curves.push(candidate.clone());
            }
        }
        let model_index = cadmpeg_ir::index::ModelIndex::build(&ir);
        for (curve, edge_ref, interval) in helix_edges {
            if let Some(sample) =
                helix_sample(&definitions, &model_index, curve, edge_ref, interval)?
            {
                samples.push(sample);
            }
        }
    }
    samples.sort_by_key(|sample| sample.edge);
    Ok(samples)
}

fn helix_sample(
    definitions: &HashMap<
        (cadmpeg_ir::ids::CurveId, cadmpeg_ir::ids::ProceduralCurveId),
        Option<&cadmpeg_ir::geometry::ProceduralCurve>,
    >,
    index: &cadmpeg_ir::index::ModelIndex,
    curve: &cadmpeg_ir::geometry::Curve,
    edge: i64,
    [start, end]: [f64; 2],
) -> Result<
    Option<cadmpeg_f3d_native::history_records::AsmHistoricalEdgeSample>,
    cadmpeg_core::decode::ResourceLimit,
> {
    let Some(construction) = curve.geometry.procedural_construction() else {
        return Ok(None);
    };
    let Some(Some(definition)) = definitions.get(&(curve.id.clone(), construction.clone())) else {
        return Ok(None);
    };
    let cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition::Helix(helix) =
        definition.definition()
    else {
        return Ok(None);
    };
    let [low, high] = helix
        .angle_range()
        .finite_components()
        .map(cadmpeg_ir::scalar::FiniteReal::get);
    if start.min(end) < low || start.max(end) > high {
        return Ok(None);
    }
    let Some(interior) = finite_or_refusal(cadmpeg_ir::eval::model_curve_point_by_id(
        EvaluationAdmission::Standard,
        index,
        &curve.id,
        0.5 * start + 0.5 * end,
    ))?
    else {
        return Ok(None);
    };
    Ok(Some(
        cadmpeg_f3d_native::history_records::AsmHistoricalEdgeSample::compact(
            edge,
            interior.get(),
            None,
        ),
    ))
}

#[cfg(test)]
fn carrier(
    geometry: &SolvedCurveGeometry,
    start: f64,
    end: f64,
) -> Option<cadmpeg_f3d_native::history_records::HistoricalEdgeCarrier> {
    Some(cadmpeg_f3d_native::history_records::HistoricalEdgeCarrier {
        curve: cadmpeg_f3d_native::history_records::HistoricalEdgeCurve::from_solved(geometry)?,
        range: cadmpeg_ir::scalar::ParameterInterval::new([start.min(end), start.max(end)]).ok()?,
    })
}

#[cfg(test)]
fn sampled_bounds(
    geometry: &SolvedCurveGeometry,
    start: f64,
    end: f64,
) -> Result<Option<[Point3; 2]>, cadmpeg_core::decode::ResourceLimit> {
    const SAMPLES_PER_SPAN: u32 = 16;
    if matches!(geometry, SolvedCurveGeometry::Line(_)) {
        let Some(p0) = finite_or_refusal(cadmpeg_ir::eval::decode::curve_point(
            EvaluationAdmission::Standard,
            geometry,
            start,
        ))?
        else {
            return Ok(None);
        };
        let Some(p1) = finite_or_refusal(cadmpeg_ir::eval::decode::curve_point(
            EvaluationAdmission::Standard,
            geometry,
            end,
        ))?
        else {
            return Ok(None);
        };
        let (p0, p1) = (p0.get(), p1.get());
        return Ok(Some([
            Point3::new(p0.x.min(p1.x), p0.y.min(p1.y), p0.z.min(p1.z)),
            Point3::new(p0.x.max(p1.x), p0.y.max(p1.y), p0.z.max(p1.z)),
        ]));
    }
    let mut breaks = vec![start, end];
    if let SolvedCurveGeometry::Nurbs(curve) = geometry {
        breaks.extend(
            curve
                .knots()
                .iter()
                .copied()
                .filter(|&knot| knot > start.min(end) && knot < start.max(end)),
        );
    }
    breaks.sort_by(f64::total_cmp);
    breaks.dedup();
    if breaks.len() == 1 {
        breaks.push(end);
    }
    let mut bounds: Option<[Point3; 2]> = None;
    for span in breaks.windows(2) {
        for index in 0..=SAMPLES_PER_SPAN {
            let fraction = f64::from(index) / f64::from(SAMPLES_PER_SPAN);
            let parameter = span[0] * (1.0 - fraction) + span[1] * fraction;
            let Some(point) = finite_or_refusal(cadmpeg_ir::eval::decode::curve_point(
                EvaluationAdmission::Standard,
                geometry,
                parameter,
            ))?
            else {
                return Ok(None);
            };
            let point = point.get();
            let [low, high] = bounds.get_or_insert([point, point]);
            *low = Point3::new(low.x.min(point.x), low.y.min(point.y), low.z.min(point.z));
            *high = Point3::new(
                high.x.max(point.x),
                high.y.max(point.y),
                high.z.max(point.z),
            );
        }
    }
    Ok(bounds)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_ir::geometry::nurbs::NurbsCurve;

    fn peaked_curve() -> SolvedCurveGeometry {
        SolvedCurveGeometry::Nurbs(
            NurbsCurve::from_lanes(
                1,
                vec![0., 0., 0.25, 0.5, 1., 1.],
                vec![
                    Point3::new(0., 0., 0.),
                    Point3::new(1., 8., 0.),
                    Point3::new(2., 0., 0.),
                    Point3::new(3., 0., 0.),
                ],
                None,
                false,
            )
            .unwrap(),
        )
    }

    #[test]
    fn knot_spans_capture_a_peak_away_from_the_interval_midpoint() {
        assert_eq!(
            sampled_bounds(&peaked_curve(), 0., 1.).unwrap(),
            Some([Point3::new(0., 0., 0.), Point3::new(3., 8., 0.)])
        );
        assert_eq!(
            sampled_bounds(&peaked_curve(), 0.5, 1.).unwrap(),
            Some([Point3::new(2., 0., 0.), Point3::new(3., 0., 0.)])
        );
    }

    fn peaked_edge_brep(range: [f64; 2]) -> cadmpeg_asm::brep::AsmBrep {
        use cadmpeg_ir::geometry::{Curve, CurveGeometry};
        use cadmpeg_ir::ids::{CurveId, EdgeId, VertexId};
        use cadmpeg_ir::topology::{Edge, EdgeCarrier};

        let curve = CurveId::mint("f3d:test:curve#1").unwrap();
        cadmpeg_asm::brep::AsmBrep {
            curves: vec![Curve::new(
                curve.clone(),
                CurveGeometry::Solved(peaked_curve()),
            )],
            edges: vec![Edge {
                ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
                    VertexId::mint("f3d:test:vertex#1").unwrap(),
                    VertexId::mint("f3d:test:vertex#2").unwrap(),
                )),
                ..Edge::new(
                    EdgeId::mint("f3d:test:edge#1").unwrap(),
                    EdgeCarrier::new(Some(curve), Some(range)).unwrap(),
                )
            }],
            ..Default::default()
        }
    }

    #[test]
    fn an_unresolved_interval_box_preserves_the_evaluated_midpoint() {
        let brep = peaked_edge_brep([-0.25, 1.25]);
        let samples = historical_edge_samples(&brep).unwrap();
        assert_eq!(samples.len(), 1);
        assert_eq!(samples[0].interior, Point3::new(2., 0., 0.));
        assert!(samples[0].bounds().is_none());
    }

    #[test]
    fn cacheless_helix_samples_use_the_stored_edge_interval() {
        use cadmpeg_ir::geometry::helix::{HelixCurveConstruction, HelixFrame};
        use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
        use cadmpeg_ir::geometry::{Curve, CurveGeometry, ProceduralCurve};
        use cadmpeg_ir::ids::{CurveId, EdgeId, ProceduralCurveId, VertexId};
        use cadmpeg_ir::math::Vector3;
        use cadmpeg_ir::topology::{Edge, EdgeCarrier};

        let curve = CurveId::mint("f3d:test:curve#1").unwrap();
        let construction = ProceduralCurveId::mint("f3d:test:helix#1").unwrap();
        let helix = HelixCurveConstruction::try_new(
            [0.0, std::f64::consts::TAU],
            HelixFrame {
                center: Point3::new(1.0, 2.0, 3.0),
                major: Vector3::new(2.0, 0.0, 0.0),
                minor: Vector3::new(0.0, 2.0, 0.0),
                pitch: Vector3::new(0.0, 0.0, 4.0),
                axis: Vector3::new(0.0, 0.0, 1.0),
            },
            0.0,
            None,
        )
        .unwrap();
        let mut brep = cadmpeg_asm::brep::AsmBrep {
            curves: vec![Curve::new(
                curve.clone(),
                CurveGeometry::Procedural {
                    construction: construction.clone(),
                    cache: None,
                },
            )],
            procedural_curves: vec![(
                curve.clone(),
                ProceduralCurve::new(construction, ProceduralCurveDefinition::Helix(helix)),
            )],
            edges: vec![Edge {
                ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
                    VertexId::mint("f3d:test:vertex#1").unwrap(),
                    VertexId::mint("f3d:test:vertex#2").unwrap(),
                )),
                ..Edge::new(
                    EdgeId::mint("f3d:test:edge#1").unwrap(),
                    EdgeCarrier::new(Some(curve), None).unwrap(),
                )
            }],
            ..Default::default()
        };
        for range in [
            None,
            Some([-0.25, std::f64::consts::TAU]),
            Some([0.0, std::f64::consts::TAU + 0.25]),
        ] {
            brep.edges[0].set_param_range(
                range.map(|range| cadmpeg_ir::scalar::ParameterInterval::new(range).unwrap()),
            );
            assert!(historical_edge_samples(&brep).unwrap().is_empty());
        }
        for (range, expected) in [
            ([0.0, std::f64::consts::TAU], Point3::new(-1.0, 2.0, 5.0)),
            ([0.0, std::f64::consts::PI], Point3::new(1.0, 4.0, 4.0)),
        ] {
            brep.edges[0].set_param_range(Some(
                cadmpeg_ir::scalar::ParameterInterval::new(range).unwrap(),
            ));
            let samples = historical_edge_samples(&brep).unwrap();
            assert_eq!(samples.len(), 1);
            assert_eq!(samples[0].edge, 1);
            assert!((samples[0].interior.x - expected.x).abs() < 1.0e-12);
            assert!((samples[0].interior.y - expected.y).abs() < 1.0e-12);
            assert!((samples[0].interior.z - expected.z).abs() < 1.0e-12);
            assert!(samples[0].bounds().is_none());
            assert!(samples[0].carrier().is_none());
        }
    }

    #[test]
    fn compact_edge_samples_keep_interior_and_tangent_and_omit_bounds_and_carrier() {
        use cadmpeg_ir::ids::{CurveId, EdgeId, VertexId};
        use cadmpeg_ir::topology::{Edge, EdgeCarrier};

        let curve = CurveId::mint("f3d:test:curve#1").unwrap();
        let mut edge = Edge {
            ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
                VertexId::mint("f3d:test:vertex#1").unwrap(),
                VertexId::mint("f3d:test:vertex#2").unwrap(),
            )),
            ..Edge::new(
                EdgeId::mint("f3d:test:edge#1").unwrap(),
                EdgeCarrier::new(Some(curve.clone()), None).unwrap(),
            )
        };
        edge.set_param_range(Some(
            cadmpeg_ir::scalar::ParameterInterval::new([0.0, 1.0]).unwrap(),
        ));
        let brep = cadmpeg_asm::brep::AsmBrep {
            curves: vec![cadmpeg_ir::geometry::Curve::new(
                curve,
                cadmpeg_ir::geometry::CurveGeometry::Solved(peaked_curve()),
            )],
            edges: vec![edge],
            ..Default::default()
        };
        let full = historical_edge_samples(&brep).unwrap();
        let compact = historical_edge_samples_compact(&brep).unwrap();
        assert_eq!(full.len(), 1);
        assert_eq!(compact.len(), 1);
        assert!(full[0].bounds().is_some());
        assert!(full[0].carrier().is_some());
        assert_eq!(compact[0].edge, full[0].edge);
        assert_eq!(compact[0].interior, full[0].interior);
        assert_eq!(compact[0].tangent, full[0].tangent);
        assert!(compact[0].bounds().is_none());
        assert!(compact[0].carrier().is_none());
    }
}
