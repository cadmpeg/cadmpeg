// SPDX-License-Identifier: Apache-2.0

use super::*;
use cadmpeg_ir::geometry::pcurve::PcurveNurbs;

fn spline_rectangle(gap: f64) -> DecodedFace<'static> {
    let mut bytes = vec![0x84, 0x00];
    for value in [
        0.0_f64, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, -1.0, 5.0, -1.0, 3.0,
    ] {
        bytes.extend(value.to_le_bytes());
    }
    let corners = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
    let definition = cylinder_section();
    let mut template = sheet(&definition, 0.1).outer.trims.remove(0);
    template.range = [0.0, 1.0];
    template.mapped_range = Some([0.0, 1.0]);
    let trims = (0..4)
        .map(|i| {
            let j = (i + 1) % 4;
            let mut trim = template.clone();
            trim.edge = 10 + i;
            trim.source = 10 + i;
            trim.vertices = [i, j];
            let mut points = [corners[i], corners[j]];
            if i == 1 {
                points[0][1] += gap;
            }
            trim.pcurve = TrimCurve::from(PcurveGeometry::Nurbs {
                nurbs: PcurveNurbs::from_lanes(
                    1,
                    vec![0.0, 0.0, 1.0, 1.0],
                    points.map(|[u, v]| Point2::new(u, v)).to_vec(),
                    None,
                    false,
                )
                .expect("native spline"),
            });
            trim.stations = [Some(0.0), Some(1.0)];
            if i == 0 {
                trim.primary_stations[1] = Some(1.0);
            }
            trim
        })
        .collect();
    DecodedFace {
        face_pos: 20,
        member: Member {
            body: (0, 1),
            forward: true,
        },
        carrier: Carrier::Plane(SpatialPlane::read(&bytes).expect("plane chart")),
        outer: Ring {
            trims,
            bounds: None,
        },
        inner: vec![],
        failed_sites: BTreeMap::new(),
    }
}

#[test]
fn primary_spline_station_can_join_a_mapped_full_domain_endpoint() {
    let face = spline_rectangle(0.0015);
    let patch = face
        .patch(&CadIr::empty(), None)
        .expect("paired endpoint within each fit tolerance");
    for side in &patch.sides {
        for (id, point) in side.vertices {
            if id == 1 {
                assert!(point.distance(Point3::new(1.0, 0.00075, 0.0)) < 1e-9);
            }
        }
    }
    let (ir, notes) = transfer(patch);
    assert!(notes
        .iter()
        .any(|note| note.code.local_code() == "geometry.spline-endpoint-reading-inferred"));
    assert_eq!(ir.geometry.faces.len(), 1);
    assert!(spline_rectangle(0.0021)
        .patch(&CadIr::empty(), None)
        .is_none());
    for alternative in [0, 1, 2] {
        let mut contradictory = spline_rectangle(0.0015);
        let trim = &mut contradictory.outer.trims[1];
        match alternative {
            0 => trim.stations[0] = Some(0.5),
            1 => trim.mapped_range = Some([0.1, 1.0]),
            _ => trim.primary_stations[0] = Some(0.0),
        }
        assert!(contradictory.patch(&CadIr::empty(), None).is_none());
    }
}
