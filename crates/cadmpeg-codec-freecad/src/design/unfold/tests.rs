// SPDX-License-Identifier: Apache-2.0
//! The comparison of a flat pattern with a strip of made-up sizes that has two
//! bends in a chain.

use std::f64::consts::FRAC_PI_2;

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::analytic::CylinderSurface;
use cadmpeg_ir::geometry::SurfaceGeometry;
use cadmpeg_ir::ids::{FaceId, PointId, SurfaceId, VertexId};
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::topology::{Point, Vertex};
use cadmpeg_test_support::polyhedron::polyhedron;

use super::*;
use crate::design::operand::{ReadLinePick, ReadLink};
use crate::native::{PropertyBody, RetainedXml};
use crate::property_type::PropertyFamily;
use cadmpeg_brep::topology_transfer::TopologyOccurrence;

const WIDTH: f64 = 12.0;
const K_FACTOR: f64 = 0.44;
const SECOND_BEND: [usize; 2] = [3, 8];

struct Strip {
    section: [[f64; 2]; 12],
    cylinders: [(usize, [f64; 2], f64); 4],
}

const STEP: Strip = Strip {
    section: [
        [0.0, 0.0],
        [50.0, 0.0],
        [51.0, 1.0],
        [51.0, 11.0],
        [54.0, 14.0],
        [74.0, 14.0],
        [0.0, -2.0],
        [50.0, -2.0],
        [53.0, 1.0],
        [53.0, 11.0],
        [54.0, 12.0],
        [74.0, 12.0],
    ],
    cylinders: [
        (1, [50.0, 1.0], 1.0),
        (6, [50.0, 1.0], 3.0),
        (SECOND_BEND[0], [54.0, 11.0], 3.0),
        (SECOND_BEND[1], [54.0, 11.0], 1.0),
    ],
};

const CHANNEL: Strip = Strip {
    section: [
        [0.0, 0.0],
        [50.0, 0.0],
        [51.0, 1.0],
        [51.0, 11.0],
        [50.0, 12.0],
        [30.0, 12.0],
        [0.0, -2.0],
        [50.0, -2.0],
        [53.0, 1.0],
        [53.0, 11.0],
        [50.0, 14.0],
        [30.0, 14.0],
    ],
    cylinders: [
        (1, [50.0, 1.0], 1.0),
        (6, [50.0, 1.0], 3.0),
        (SECOND_BEND[0], [50.0, 11.0], 1.0),
        (SECOND_BEND[1], [50.0, 11.0], 3.0),
    ],
};

fn flat_length() -> f64 {
    50.0 + 10.0 + 20.0 + 2.0 * FRAC_PI_2 * (1.0 + K_FACTOR * 2.0)
}

fn shape_property(owner: &str) -> PropertyRecord {
    PropertyRecord {
        id: format!("{owner}-shape"),
        owner: owner.to_owned(),
        name: "Shape".to_owned(),
        type_name: "Part::PropertyPartShape".to_owned(),
        family: PropertyFamily::Unknown,
        status: None,
        body: PropertyBody::Transient,
        order: 0,
        xml: RetainedXml::from_text("<Property/>".to_owned(), 0).expect("property XML"),
    }
}

fn occurrence(
    owner: &str,
    indexed_name: &'static str,
    index: usize,
    topology_id: &str,
) -> TopologyOccurrence {
    TopologyOccurrence {
        property: format!("{owner}-shape"),
        indexed_name,
        source_index: index + 1,
        topology_id: topology_id.to_owned(),
    }
}

fn folded(strip: &Strip, planar: &[usize]) -> CadIr {
    let corners = [0.0, WIDTH]
        .into_iter()
        .flat_map(|y| strip.section.map(|[x, z]| [x, y, z]))
        .collect::<Vec<_>>();
    let across = |from: usize, to: usize| vec![from, to, to + 12, from + 12];
    let mut faces = (0..5).map(|at| across(at, at + 1)).collect::<Vec<_>>();
    faces.extend((6..11).map(|at| across(at + 1, at)));
    faces.push(across(6, 0));
    faces.push(across(5, 11));
    let side = (0..6).chain((6..12).rev()).collect::<Vec<usize>>();
    faces.push(side.iter().map(|at| at + 12).collect());
    faces.push(side.into_iter().rev().collect());
    let faces = faces.iter().map(Vec::as_slice).collect::<Vec<_>>();
    let mut ir = polyhedron(&corners, &faces).expect("strip");
    for (index, [x, z], radius) in strip.cylinders {
        if planar.contains(&index) {
            continue;
        }
        let id = SurfaceId::compose(
            &cadmpeg_ir::identity_namespace!("synthetic", "polyhedron", "surface"),
            index,
        );
        let surface = ir
            .geometry
            .surfaces
            .iter_mut()
            .find(|surface| surface.id == id)
            .expect("bend surface");
        surface.geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
            CylinderSurface::try_new(
                Point3::new(x, 0.0, z),
                Vector3::new(0.0, 1.0, 0.0),
                Vector3::new(1.0, 0.0, 0.0),
                radius,
            )
            .expect("cylinder"),
        ));
    }
    ir
}

fn settle(strip: &Strip, planar: &[usize], length: f64) -> Result<(), &'static str> {
    let mut ir = folded(strip, planar);
    let mut occurrences = (0_usize..14)
        .map(|index| {
            let id = FaceId::compose(
                &cadmpeg_ir::identity_namespace!("synthetic", "polyhedron", "face"),
                index,
            );
            occurrence("folded", "Face", index, id.as_str())
        })
        .collect::<Vec<_>>();
    occurrences.extend(
        ir.geometry
            .vertices
            .iter()
            .enumerate()
            .map(|(index, vertex)| occurrence("folded", "Vertex", index, vertex.id.as_str())),
    );
    for index in 0_usize..8 {
        let at = |bit: usize, value: f64| if (index >> bit) & 1 == 1 { value } else { 0.0 };
        let position = Point3::new(at(0, length), at(1, WIDTH), at(2, -2.0));
        let point = PointId::compose(
            &cadmpeg_ir::identity_namespace!("synthetic", "flat", "point"),
            index,
        );
        let vertex = VertexId::compose(
            &cadmpeg_ir::identity_namespace!("synthetic", "flat", "vertex"),
            index,
        );
        occurrences.push(occurrence("flat", "Vertex", index, vertex.as_str()));
        ir.geometry.points.push(Point::new(
            point.clone(),
            FinitePoint3::new(position).expect("point"),
            None,
        ));
        ir.geometry.vertices.push(Vertex::new(vertex, point));
    }
    let flat = ReadFlat {
        face: ReadSelection {
            property: "baseObject".to_owned(),
            links: vec![Some(ReadLink {
                object: "folded".to_owned(),
                target: None,
                subelements: vec!["Face1".to_owned()],
                line: ReadLinePick::None,
            })],
        },
        k_factor: FiniteReal::new(K_FACTOR).expect("K-factor"),
        sketches: false,
    };
    let properties = [shape_property("folded"), shape_property("flat")];
    StoredShapes::new(&ir, &properties, &occurrences).settle_flat("flat", &flat)
}

#[test]
fn a_flat_sheet_agrees_through_two_bends_in_a_chain() {
    for strip in [&STEP, &CHANNEL] {
        assert_eq!(settle(strip, &[], flat_length()), Ok(()));
    }
}

#[test]
fn a_flat_sheet_with_another_length_beyond_the_second_bend_does_not_agree() {
    for strip in [&STEP, &CHANNEL] {
        assert_eq!(settle(strip, &[], flat_length() + 0.5), Err(NO_MATCH));
    }
}

#[test]
fn a_flat_sheet_agrees_when_the_folded_body_has_a_transform() {
    let mut ir = folded(&STEP, &[]);
    let body = ir.geometry.bodies.first_mut().expect("folded body");
    let r = |value: f64| FiniteReal::new(value).expect("finite");
    body.transform = Some(cadmpeg_ir::transform::Transform::from_finite_rows([
        [r(1.0), r(0.0), r(0.0), r(10.0)],
        [r(0.0), r(1.0), r(0.0), r(20.0)],
        [r(0.0), r(0.0), r(1.0), r(30.0)],
    ]));
    let mut occurrences = (0_usize..14)
        .map(|index| {
            let id = FaceId::compose(
                &cadmpeg_ir::identity_namespace!("synthetic", "polyhedron", "face"),
                index,
            );
            occurrence("folded", "Face", index, id.as_str())
        })
        .collect::<Vec<_>>();
    occurrences.extend(
        ir.geometry
            .vertices
            .iter()
            .enumerate()
            .map(|(index, vertex)| occurrence("folded", "Vertex", index, vertex.id.as_str())),
    );
    let length = flat_length();
    for index in 0_usize..8 {
        let at = |bit: usize, value: f64| if (index >> bit) & 1 == 1 { value } else { 0.0 };
        let position = Point3::new(
            at(0, length) + 10.0,
            at(1, WIDTH) + 20.0,
            at(2, -2.0) + 30.0,
        );
        let point = PointId::compose(
            &cadmpeg_ir::identity_namespace!("synthetic", "flat", "point"),
            index,
        );
        let vertex = VertexId::compose(
            &cadmpeg_ir::identity_namespace!("synthetic", "flat", "vertex"),
            index,
        );
        occurrences.push(occurrence("flat", "Vertex", index, vertex.as_str()));
        ir.geometry.points.push(Point::new(
            point.clone(),
            FinitePoint3::new(position).expect("point"),
            None,
        ));
        ir.geometry.vertices.push(Vertex::new(vertex, point));
    }
    let flat = ReadFlat {
        face: ReadSelection {
            property: "baseObject".to_owned(),
            links: vec![Some(ReadLink {
                object: "folded".to_owned(),
                target: None,
                subelements: vec!["Face1".to_owned()],
                line: ReadLinePick::None,
            })],
        },
        k_factor: FiniteReal::new(K_FACTOR).expect("K-factor"),
        sketches: false,
    };
    let properties = [shape_property("folded"), shape_property("flat")];
    assert_eq!(
        StoredShapes::new(&ir, &properties, &occurrences).settle_flat("flat", &flat),
        Ok(())
    );
}

#[test]
fn a_second_bend_with_one_cylindrical_face_is_not_read() {
    for strip in [&STEP, &CHANNEL] {
        assert_eq!(
            settle(strip, &[SECOND_BEND[1]], flat_length()),
            Err(NO_FURTHER_BEND)
        );
    }
}
