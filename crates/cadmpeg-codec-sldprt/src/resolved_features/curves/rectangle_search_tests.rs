// SPDX-License-Identifier: Apache-2.0
//! The dimensioned-rectangle search over a sketch's point markers: the row
//! search selects what the exhaustive search over every pair of distinct
//! coordinates selects, and a sketch with many markers stays cheap.

use super::super::grid::quantize;
use super::super::relation_loci::same_dimension_length;
use super::unique_dimensioned_rectangle_markers;
use crate::records::{SketchInputEntity, SketchInputKind};
use cadmpeg_ir::math::Point2;

const QUANTUM: f64 = super::EPS_CURVE_POSITION;

fn marker(id: usize, u_mm: f64, v_mm: f64) -> SketchInputEntity {
    let mut marker = SketchInputEntity::new(
        format!("marker-{id}"),
        "lane".to_owned(),
        0,
        0,
        SketchInputKind::Point,
    );
    marker.feature_ref = Some("feature".into());
    marker.state_value = None;
    marker.coordinates_m = cadmpeg_ir::units::FiniteVector::new([u_mm / 1000.0, v_mm / 1000.0]);
    marker.links = None;
    marker
}

/// Every pair of distinct u and v coordinates, every pair of dimensions, and
/// a scan of every marker per corner.
fn exhaustive<'a>(
    markers: &[&'a SketchInputEntity],
    dimensions_mm: &[f64],
) -> Option<[&'a SketchInputEntity; 4]> {
    if dimensions_mm.len() < 2 {
        return None;
    }
    let points = markers
        .iter()
        .filter_map(|marker| {
            let [u, v] = marker
                .coordinates_m
                .map(cadmpeg_ir::units::FiniteVector::get)?;
            let cell = quantize(Point2::new(u * 1000.0, v * 1000.0), QUANTUM).cells()?;
            Some((*marker, cell))
        })
        .collect::<Vec<_>>();
    let mut us = points.iter().map(|(_, cell)| cell.0).collect::<Vec<_>>();
    let mut vs = points.iter().map(|(_, cell)| cell.1).collect::<Vec<_>>();
    us.sort_unstable();
    us.dedup();
    vs.sort_unstable();
    vs.dedup();
    let matches = |u_span: f64, v_span: f64| {
        dimensions_mm.iter().enumerate().any(|(i, first)| {
            dimensions_mm.iter().enumerate().any(|(j, second)| {
                i != j
                    && ((same_dimension_length(*first, u_span)
                        && same_dimension_length(*second, v_span))
                        || (same_dimension_length(*first, v_span)
                            && same_dimension_length(*second, u_span)))
            })
        })
    };
    let mut selected = None;
    for (low_u, &u0) in us.iter().enumerate() {
        for &u1 in &us[low_u + 1..] {
            for (low_v, &v0) in vs.iter().enumerate() {
                for &v1 in &vs[low_v + 1..] {
                    let span =
                        |cells: i64| cadmpeg_core::convert::f64_from_i64(cells).unwrap() * QUANTUM;
                    let spans = (span(u1 - u0), span(v1 - v0));
                    if !matches(spans.0, spans.1) {
                        continue;
                    }
                    let found = [(u0, v0), (u1, v0), (u1, v1), (u0, v1)].map(|corner| {
                        let mut hits = points.iter().filter(|(_, cell)| *cell == corner);
                        let (marker, _) = hits.next()?;
                        hits.next().is_none().then_some(*marker)
                    });
                    let [Some(first), Some(second), Some(third), Some(fourth)] = found else {
                        continue;
                    };
                    if selected.replace([first, second, third, fourth]).is_some() {
                        return None;
                    }
                }
            }
        }
    }
    selected
}

/// A deterministic generator (64-bit linear congruential) for the cases.
struct Cases(u64);

impl Cases {
    fn next(&mut self, bound: u32) -> u32 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        u32::try_from((self.0 >> 33) % u64::from(bound)).unwrap()
    }
}

fn ids(selected: Option<[&SketchInputEntity; 4]>) -> Option<[String; 4]> {
    selected.map(|markers| markers.map(|marker| marker.id().to_owned()))
}

#[test]
fn the_row_search_selects_what_the_exhaustive_search_selects() {
    let mut cases = Cases(7);
    let mut selections = 0;
    for case in 0..1000 {
        // A coarse 1 mm grid of up to 7 x 7 positions, with repeats, so that
        // rectangles, duplicate corners and ambiguity all occur; every other
        // case also places the corners of one rectangle the dimensions size.
        let count = 2 + usize::try_from(cases.next(12)).unwrap();
        let mut markers = (0..count)
            .map(|id| marker(id, f64::from(cases.next(7)), f64::from(cases.next(7))))
            .collect::<Vec<_>>();
        let dimensions = (0..=cases.next(3))
            .map(|_| f64::from(1 + cases.next(6)))
            .collect::<Vec<_>>();
        if case % 2 == 0 && dimensions.len() >= 2 {
            let (u0, v0) = (f64::from(cases.next(7)), f64::from(cases.next(7)));
            let (width, height) = (dimensions[0], dimensions[1]);
            for (corner, (u, v)) in [
                (u0, v0),
                (u0 + width, v0),
                (u0 + width, v0 + height),
                (u0, v0 + height),
            ]
            .into_iter()
            .enumerate()
            {
                markers.push(marker(100 + corner, u, v));
            }
        }
        let refs = markers.iter().collect::<Vec<_>>();
        let expected = ids(exhaustive(&refs, &dimensions));
        selections += usize::from(expected.is_some());
        assert_eq!(
            ids(unique_dimensioned_rectangle_markers(&refs, &dimensions)),
            expected,
            "case {case}: {dimensions:?}"
        );
    }
    assert!(selections > 100, "{selections} cases select a rectangle");
}

/// Four hundred markers with distinct u and v coordinates hold no rectangle.
/// The exhaustive search visits every pair of u and every pair of v
/// coordinates (about 6e9 products of four dimension comparisons each).
#[test]
fn markers_on_a_diagonal_hold_no_rectangle_without_a_quartic_search() {
    let markers = (0..400)
        .map(|id| {
            let at = f64::from(u32::try_from(id).unwrap());
            marker(id, at * 0.5, at * 0.25)
        })
        .collect::<Vec<_>>();
    let refs = markers.iter().collect::<Vec<_>>();
    let started = std::time::Instant::now();
    assert_eq!(
        ids(unique_dimensioned_rectangle_markers(&refs, &[0.5, 0.25])),
        None
    );
    assert!(started.elapsed() < std::time::Duration::from_secs(5));
}
