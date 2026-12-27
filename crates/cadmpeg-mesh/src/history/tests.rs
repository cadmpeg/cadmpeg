// SPDX-License-Identifier: Apache-2.0
//! Histories of meshes of known parts.

use cadmpeg_check::validate::validate_neutral;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::math::Point3;

use super::layers::parts;
use super::outline::area;
use super::Part;
use crate::test_support::{document, within};
use crate::{faceted, FacetOptions, Mesh};

/// A mesh of square columns: each cell of a grid with its lowest and highest
/// level.
fn columns(cells: &[[f64; 4]]) -> Mesh {
    let mut mesh = Mesh::named(None);
    let mut add = |corners: [[f64; 3]; 4]| {
        let ids =
            corners.map(|[x, y, z]| mesh.push_vertex(Point3::new(x, y, z)).expect("a vertex"));
        mesh.push_polygon(&ids);
    };
    let at = |x: f64, y: f64| {
        cells
            .iter()
            .find(|c| (c[0] - x).abs() < 0.1 && (c[1] - y).abs() < 0.1)
            .map_or([0.0, 0.0], |c| [c[2], c[3]])
    };
    for &[x, y, low, high] in cells {
        let (a, b) = (x + 1.0, y + 1.0);
        add([[x, y, high], [a, y, high], [a, b, high], [x, b, high]]);
        add([[x, y, low], [x, b, low], [a, b, low], [a, y, low]]);
        let walls = [
            ([x, y], [a, y], at(x, y - 1.0)),
            ([a, y], [a, b], at(a, y)),
            ([a, b], [x, b], at(x, b)),
            ([x, b], [x, y], at(x - 1.0, y)),
        ];
        for ([px, py], [qx, qy], [other_low, other_high]) in walls {
            let mut levels = vec![low, high];
            levels.extend(
                [other_low, other_high]
                    .into_iter()
                    .filter(|z| *z > low && *z < high),
            );
            levels.sort_by(f64::total_cmp);
            for pair in levels.windows(2) {
                let middle = f64::midpoint(pair[0], pair[1]);
                if middle < other_low || middle > other_high {
                    add([
                        [px, py, pair[0]],
                        [qx, qy, pair[0]],
                        [qx, qy, pair[1]],
                        [px, py, pair[1]],
                    ]);
                }
            }
        }
    }
    mesh
}

fn stated(mesh: Mesh) -> CadIr {
    let options = FacetOptions { history: true };
    within(|ctx| faceted(ctx, document(mesh), options))
        .expect("facet mesh")
        .ir
}

/// The volume that the features leave, where no cut meets another one.
fn volume(part: &Part) -> f64 {
    part.sweeps
        .iter()
        .map(|sweep| {
            let areas: Vec<f64> = sweep.outlines.iter().map(|o| area(o).abs()).collect();
            let covered = if sweep.cut && areas.len() > 1 && areas[0] > areas[1..].iter().sum() {
                areas[0] - areas[1..].iter().sum::<f64>()
            } else {
                areas.iter().sum()
            };
            covered * sweep.length.abs() * if sweep.cut { -1.0 } else { 1.0 }
        })
        .sum()
}

fn plate(level: impl Fn(u8, u8) -> Option<[f64; 2]>) -> Mesh {
    let cells: Vec<[f64; 4]> = (0..5)
        .flat_map(|x| (0..5).map(move |y| (x, y)))
        .filter_map(|(x, y)| level(x, y).map(|[low, high]| [f64::from(x), f64::from(y), low, high]))
        .collect();
    columns(&cells)
}

#[test]
fn a_blind_and_a_through_opening_are_cuts_of_one_extrusion() {
    let ir = stated(plate(|x, y| match (x, y) {
        (1, 1) => None,
        (3, 3) => Some([0.0, 2.0]),
        _ => Some([0.0, 3.0]),
    }));
    let parts = parts(&ir.geometry).expect("a part of layers");
    let [(_, part)] = &parts[..] else {
        panic!("one part")
    };
    assert_eq!(part.sweeps.len(), 3);
    assert!((volume(part) - (24.0 * 3.0 - 1.0)).abs() < 1.0e-6);
    assert_eq!(ir.design.features.len(), 6);
    let mut rooted = ir.clone();
    rooted.model.tessellations.clear();
    let report = validate_neutral(&rooted).expect("validation");
    let errors: Vec<_> = report
        .findings
        .iter()
        .filter(|f| f.severity >= cadmpeg_ir::report::Severity::Error)
        .map(|f| &f.message)
        .collect();
    assert!(errors.is_empty(), "{errors:?}");
}

#[test]
fn a_boss_is_the_rest_of_a_cut_around_it() {
    let ir = stated(plate(|x, y| {
        Some([
            0.0,
            if (1..4).contains(&x) && y == 2 {
                4.0
            } else {
                1.0
            },
        ])
    }));
    let parts = parts(&ir.geometry).expect("a part of layers");
    let part = &parts[0].1;
    assert_eq!(part.sweeps.len(), 2);
    let cut = &part.sweeps[1];
    assert!(cut.cut && cut.outlines.len() == 2);
    assert!((cut.length.abs() - 3.0).abs() < 1.0e-9);
}

#[test]
fn a_part_with_an_inclined_face_has_no_history() {
    let mut mesh = plate(|x, y| (x < 1 && y < 1).then_some([0.0, 1.0]));
    for p in &mut mesh.positions {
        if p.z > 0.5 && p.x > 0.5 {
            p.z = 0.8;
            p.y *= 0.9;
        }
    }
    let ir = stated(mesh);
    assert!(ir.design.features.is_empty());
    assert_eq!(ir.geometry.bodies.len(), 1);
}
