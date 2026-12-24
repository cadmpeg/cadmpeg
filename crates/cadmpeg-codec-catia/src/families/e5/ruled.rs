// SPDX-License-Identifier: Apache-2.0
//! Class-`0xf3` ruled surface carriers.

use cadmpeg_core::decode::View;
use cadmpeg_ir::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::FiniteReal;

use super::records::{e5_records, E5Surface};
use crate::nurbs::LaneRefusals;

const RULED_CLASS: u8 = 0xf3;
const DEGREE: u32 = 5;
/// A knot, a multiplicity, and the value, first-derivative, and
/// second-derivative rows of six channels.
const STATION_BYTES: usize = 156;

/// The class-`0xf3` ruled carriers of `data`.
pub(super) fn e5_ruled_surfaces(data: &[u8], refusal: &mut LaneRefusals) -> Vec<E5Surface> {
    e5_records(data)
        .filter(|record| record.class == RULED_CLASS)
        .filter_map(|record| {
            let (record_id, payload) = record.read(data)?;
            Some(E5Surface {
                pos: record.pos,
                record_id,
                geometry: ruled(payload, refusal)?,
                uv_scale: [FiniteReal::ONE; 2],
                procedure: None,
                assumed_form: false,
            })
        })
        .collect()
}

/// The surface of degree five along the limit curves and of degree one from
/// the first limit curve to the second.
fn ruled(payload: &[u8], refusal: &mut LaneRefusals) -> Option<SurfaceGeometry> {
    use crate::layout::e5_ruled_surface_tail as tail;
    let mut view = View::over_retained(payload);
    if view.u8()? != 0x80 {
        return None;
    }
    let count = view.u32_le()?;
    let header = [
        view.u32_le()?,
        view.u32_le()?,
        view.u32_le()?,
        view.u32_le()?,
        view.u32_le()?,
    ];
    let stations = usize::try_from(count).ok()?;
    if stations < 2
        || header != [DEGREE, 0, 0, count, 0]
        || view.remaining()
            != stations
                .checked_mul(STATION_BYTES)?
                .checked_add(tail::LEN)?
    {
        return None;
    }
    let mut knots = Vec::new();
    for _ in 0..stations {
        knots.push(view.f64_le()?);
    }
    for index in 0..stations {
        let end = index == 0 || index + 1 == stations;
        if view.u32_le()? != if end { DEGREE + 1 } else { 3 } {
            return None;
        }
    }
    let mut lane = || -> Option<Vec<[f64; 6]>> {
        let mut rows = Vec::new();
        for _ in 0..stations {
            let mut row = [0.0; 6];
            for channel in &mut row {
                *channel = view.f64_le()?;
            }
            rows.push(row);
        }
        Some(rows)
    };
    let (points, first, second) = (lane()?, lane()?, lane()?);
    let [low, high, start, width, widest_start, widest] = [(); 6].map(|()| view.f64_le());
    let width = width?;
    if low? != *knots.first()?
        || high? != *knots.last()?
        || [start?, widest_start?] != [0.0; 2]
        || widest? != width
        || !width.is_finite()
        || width <= 0.0
    {
        return None;
    }
    let (knots, poles) =
        crate::nurbs::quintic_jet_bspline(DEGREE, &knots, &points, &first, &second)?;
    let rows = poles
        .into_iter()
        .map(|pole| {
            vec![
                Point3::new(pole[0], pole[1], pole[2]),
                Point3::new(pole[3], pole[4], pole[5]),
            ]
        })
        .collect();
    let surface = NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(DEGREE, knots, false),
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, width, width], false),
        NurbsSurfaceLanes::new(rows, None),
        false,
    );
    crate::nurbs::note_refusal(surface, refusal, "e5 ruled surface record")
        .map(|surface| SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface)))
}

#[cfg(test)]
mod tests {
    use super::{e5_ruled_surfaces, SolvedSurfaceGeometry, SurfaceGeometry};
    use crate::nurbs::LaneRefusals;
    use crate::test_support::test_e5::append_e5_record;
    use cadmpeg_ir::math::Point3;

    /// The ruled surface from `(t, 0, 0)` to `(t, 3 + t², 0)` over `[0, 2]`,
    /// with the current width 5 and the maximal width `widest`.
    fn payload(widest: f64) -> Vec<u8> {
        let mut payload = vec![0x80];
        for word in [2_u32, 5, 0, 0, 2, 0] {
            payload.extend_from_slice(&word.to_le_bytes());
        }
        let scalars = |values: &[f64]| -> Vec<u8> {
            values
                .iter()
                .flat_map(|value| value.to_le_bytes())
                .collect()
        };
        payload.extend(scalars(&[0.0, 2.0]));
        payload.extend([6, 0, 0, 0, 6, 0, 0, 0]);
        for row in [
            [0.0, 0.0, 0.0, 0.0, 3.0, 0.0],
            [2.0, 0.0, 0.0, 2.0, 7.0, 0.0],
            [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
            [1.0, 0.0, 0.0, 1.0, 4.0, 0.0],
            [0.0, 0.0, 0.0, 0.0, 2.0, 0.0],
            [0.0, 0.0, 0.0, 0.0, 2.0, 0.0],
            [0.0, 2.0, 0.0, 5.0, 0.0, widest],
        ] {
            payload.extend(scalars(&row));
        }
        payload
    }

    #[test]
    fn a_ruled_record_joins_its_two_limit_curves() {
        let mut stream = Vec::new();
        append_e5_record(&mut stream, 0xf3, 7, &payload(5.0));
        let surfaces = e5_ruled_surfaces(&stream, &mut LaneRefusals::new());
        let [surface] = surfaces.as_slice() else {
            panic!("one ruled surface");
        };
        assert_eq!(surface.record_id, 7);
        let SurfaceGeometry::Solved(solved @ SolvedSurfaceGeometry::Nurbs(_)) = &surface.geometry
        else {
            panic!("NURBS surface");
        };
        for (u, v) in [(0.0, 0.0), (1.0, 5.0), (0.5, 2.5), (2.0, 1.0)] {
            let point = crate::test_support::with_service_context(|ctx| {
                cadmpeg_ir::eval::decode::surface_point_solved(ctx, solved, u, v)
            })
            .expect("surface point");
            let expected = Point3::new(u, (3.0 + u * u) * v / 5.0, 0.0);
            assert!(point.get().distance(expected) < 1.0e-12);
        }
    }

    #[test]
    fn a_ruled_record_outside_its_form_is_left_out() {
        let mut short = payload(5.0);
        short.pop();
        for payload in [payload(6.0), short] {
            let mut stream = Vec::new();
            append_e5_record(&mut stream, 0xf3, 7, &payload);
            assert!(e5_ruled_surfaces(&stream, &mut LaneRefusals::new()).is_empty());
        }
    }
}
