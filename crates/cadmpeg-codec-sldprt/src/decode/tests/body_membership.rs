// SPDX-License-Identifier: Apache-2.0
//! Typed BODY/SHELL/REGION/FACE ownership and face-use decode tests.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};

use cadmpeg_parasolid::test_support::xt_nodes::XtNodes;

use crate::test_support::container::sldprt_with_body;
use crate::test_support::parasolid::owned_triangle;
use crate::test_support::parasolid::owned_triangle_with_kind;
use crate::test_support::parasolid::triangle_body;
use crate::test_support::parasolid::triangle_face;
use crate::test_support::parasolid::triangle_sheet;
use crate::test_support::parasolid::Triangle;
use crate::SldprtCodec;

#[test]
fn decode_builds_valid_topology_and_plane() {
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
    use cadmpeg_ir::math::Point3;

    let result = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body(&triangle_body())),
            &DecodeOptions::default(),
        )
        .unwrap();

    assert!(result.report().geometry_transferred());
    assert_eq!(result.ir().geometry.bodies.len(), 1);
    assert_eq!(result.ir().geometry.faces.len(), 1);
    assert_eq!(result.ir().geometry.loops.len(), 1);
    assert_eq!(result.ir().geometry.coedges.len(), 3);
    assert_eq!(result.ir().geometry.edges.len(), 3);
    assert_eq!(result.ir().geometry.vertices.len(), 3);
    assert_eq!(result.ir().geometry.points.len(), 3);
    assert_eq!(result.ir().geometry.surfaces.len(), 1);

    match &result.ir().geometry.surfaces[0].geometry {
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane_surface)) => {
            let origin = plane_surface.origin();
            let normal = plane_surface.frame().axis().as_raw();
            let u_axis = plane_surface.frame().reference().as_raw();
            assert_eq!(*origin, Point3::new(0.0, 0.0, 0.0));
            assert_eq!(normal.z, 1.0);
            assert_eq!(u_axis.x, 1.0);
        }
        other => panic!("expected plane, got {other:?}"),
    }

    let xs: Vec<f64> = result
        .ir()
        .geometry
        .points
        .iter()
        .map(|p| p.position().get().x)
        .collect();
    assert!(xs.contains(&1000.0));

    let report =
        cadmpeg_ir::validate::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(report.is_ok(), "validation findings: {:?}", report.findings);
    assert_eq!(result.ir().geometry.loops[0].coedges().len(), 3);
    assert!(result
        .ir()
        .geometry
        .edges
        .iter()
        .all(|edge| edge.curve().is_some()));
}

#[test]
fn typed_body_kind_is_preserved() {
    let result = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body(
                &triangle_sheet(&[owned_triangle_with_kind(0, 700, 0.0, 3)]).stream_body(),
            )),
            &DecodeOptions::default(),
        )
        .unwrap();

    assert_eq!(result.ir().geometry.bodies.len(), 1);
    assert_eq!(result.ir().geometry.faces.len(), 1);
    assert_eq!(
        result.ir().geometry.bodies[0].kind,
        cadmpeg_ir::topology::BodyKind::Sheet
    );
}

#[test]
fn typed_ownership_keeps_distinct_bodies_separate() {
    let body = triangle_sheet(&[owned_triangle(0, 500, 0.0), owned_triangle(200, 501, 10.0)])
        .stream_body();
    let result = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body(&body)),
            &DecodeOptions::default(),
        )
        .unwrap();

    assert_eq!(result.ir().geometry.bodies.len(), 2);
    assert_eq!(result.ir().geometry.regions.len(), 2);
    assert_eq!(result.ir().geometry.shells.len(), 2);
    assert_eq!(result.ir().geometry.faces.len(), 2);
    assert_eq!(
        result.ir().geometry.bodies[0].id.as_str(),
        "sldprt:brep:body#900"
    );
    assert_eq!(
        result.ir().geometry.bodies[1].id.as_str(),
        "sldprt:brep:body#903"
    );
    assert!(result.ir().geometry.shells.iter().all(|shell| result
        .ir()
        .geometry
        .stated_shell_faces(&shell.id)
        .count()
        == 1));
}

#[test]
fn typed_face_ownership_is_independent_of_attribute_chain_head() {
    let body = triangle_sheet(&[Triangle::at(10, [0.0; 3]).with_attributes(999)]).stream_body();

    let result = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body(&body)),
            &DecodeOptions::default(),
        )
        .unwrap();

    assert_eq!(result.ir().geometry.faces.len(), 1);
    assert_eq!(result.ir().geometry.bodies.len(), 1);
    assert_eq!(
        result.ir().geometry.bodies[0].id.as_str(),
        "sldprt:brep:body#900"
    );
    assert_eq!(
        result.ir().geometry.faces[0].shell.as_str(),
        "sldprt:brep:shell#901"
    );
}

#[test]
fn a_shared_metadata_head_does_not_supply_loop_or_body_ownership() {
    let mut nodes = triangle_sheet(&[Triangle::at(10, [0.0; 3]).with_attributes(700)]);
    nodes.face(11, 901, 20, 100, true, (1, 1), 700);
    let body = nodes.stream_body();
    let result = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body(&body)),
            &DecodeOptions::default(),
        )
        .unwrap();

    let [owner, other] = &result.ir().geometry.faces[..] else {
        panic!("the loop's face and the face that shares its metadata head");
    };
    assert_eq!(owner.id.as_str(), "sldprt:brep:face#10");
    assert!(!owner.loops.is_partial());
    assert_eq!(other.id.as_str(), "sldprt:brep:face#11");
    assert!(other.loops.is_partial());
    assert_eq!(other.loops.stated().count(), 0);
}

#[test]
fn distinct_faces_with_shared_metadata_head_retain_typed_body_membership() {
    let mut nodes = triangle_sheet(&[
        Triangle::at(10, [0.0; 3]).with_attributes(700),
        owned_triangle(200, 700, 2.0),
    ]);
    nodes.face(11, 901, 20, 100, true, (1, 1), 700);
    let body = nodes.stream_body();
    let result = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body(&body)),
            &DecodeOptions::default(),
        )
        .unwrap();

    assert_eq!(result.ir().geometry.faces.len(), 3);
    let identities: std::collections::HashSet<_> = result
        .ir()
        .geometry
        .faces
        .iter()
        .filter(|face| !face.loops.is_partial())
        .map(|face| face.id.as_str())
        .collect();
    assert_eq!(
        identities,
        std::collections::HashSet::from(["sldprt:brep:face#10", "sldprt:brep:face#210"])
    );
    assert_eq!(result.ir().geometry.bodies.len(), 2);
    assert!(result.ir().geometry.shells.iter().all(|shell| result
        .ir()
        .geometry
        .stated_shell_faces(&shell.id)
        .filter(|face| !face.loops.is_partial())
        .count()
        == 1));
}

#[test]
fn a_void_region_without_faces_transfers_no_region_and_a_faceless_solid_region_stays() {
    let mut nodes = XtNodes::new();
    nodes
        .body(900, 1, 901, 902)
        .region(902, 900, 901, (1, 600), b'S')
        .region(600, 900, 1, (902, 601), b'V')
        .region(601, 900, 1, (600, 1), b'S')
        .shell(901, 900, 902, 10);
    triangle_face(&mut nodes, &Triangle::at(10, [0.0; 3]), 901);
    let body = nodes.stream_body();
    let result = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body(&body)),
            &DecodeOptions::default(),
        )
        .unwrap();

    let regions: BTreeMap<_, _> = result
        .ir()
        .geometry
        .regions
        .iter()
        .map(|region| (region.id.as_str(), region.stated_shells().count()))
        .collect();
    assert_eq!(
        regions,
        BTreeMap::from([("sldprt:brep:region#902", 1), ("sldprt:brep:region#601", 0)])
    );
    let body_regions: BTreeSet<_> = result
        .ir()
        .geometry
        .stated_body_regions(&result.ir().geometry.bodies[0].id)
        .map(|region| region.id.as_str())
        .collect();
    assert_eq!(
        body_regions,
        BTreeSet::from(["sldprt:brep:region#902", "sldprt:brep:region#601"])
    );
}
