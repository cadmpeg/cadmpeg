// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeSet;

use crate::attributes::{AttributeTarget, SourceAttribute};
use crate::codec::write::NamedOutside;
use crate::ids::AttributeId;
use crate::topology::{BodyKind, FaceLoops, RegionUnstated};

use cadmpeg_core::decode::test_support::service_decode_context as context;

use super::{without_faces_and_bodies, without_partial_topology};

fn cube_with_partial_face() -> (crate::CadIr, String) {
    let mut ir = crate::examples::unit_cube().unwrap();
    crate::examples::add_document_root(&mut ir);
    let face = &mut ir.geometry.faces[0];
    let loops = face.loops.stated().cloned().collect();
    face.loops = FaceLoops::PartialUnspecified { loops };
    let id = face.id.as_str().to_owned();
    (ir, id)
}

fn messages(losses: &[crate::report::loss::LossNote]) -> Vec<&str> {
    losses.iter().map(|loss| loss.message.as_str()).collect()
}

#[test]
fn a_partial_face_is_left_out_and_its_solid_is_written_as_a_valid_sheet() {
    let (ir, partial) = cube_with_partial_face();
    let (written, losses) = without_partial_topology(&context(), &ir, "TEST", "shells")
        .unwrap()
        .unwrap();
    let geometry = &written.geometry;
    assert_eq!(geometry.faces.len(), ir.geometry.faces.len() - 1);
    assert!(geometry
        .faces
        .iter()
        .all(|face| face.id.as_str() != partial && !face.loops.is_partial()));
    assert_eq!(geometry.loops.len(), ir.geometry.loops.len() - 1);
    assert_eq!(geometry.coedges.len(), ir.geometry.coedges.len() - 4);
    assert_eq!(geometry.edges.len(), ir.geometry.edges.len());
    assert_eq!(geometry.surfaces.len(), ir.geometry.surfaces.len() - 1);
    assert_eq!(geometry.bodies[0].kind, BodyKind::Sheet);
    let report = crate::validate::validate_neutral(&written).unwrap();
    assert!(report.is_ok(), "{:?}", report.findings);
    let messages = messages(&losses);
    assert_eq!(messages.len(), 2, "{messages:?}");
    assert!(
        messages[0].starts_with("TEST writes no partial face") && messages[0].contains(&partial)
    );
    assert!(messages[1].starts_with("TEST writes no solid for"));
}

#[test]
fn a_marked_region_lists_its_shells_and_keeps_every_face() {
    let mut ir = crate::examples::unit_cube().unwrap();
    crate::examples::add_document_root(&mut ir);
    ir.geometry.regions[0].unstated = Some(RegionUnstated::Voids);
    let (written, losses) = without_partial_topology(&context(), &ir, "TEST", "shells")
        .unwrap()
        .unwrap();
    let geometry = &written.geometry;
    assert!(geometry.regions[0].unstated.is_none());
    assert_eq!(
        geometry.regions[0].stated_shells().collect::<Vec<_>>(),
        ir.geometry.regions[0].stated_shells().collect::<Vec<_>>()
    );
    assert_eq!(geometry.faces.len(), ir.geometry.faces.len());
    assert_eq!(geometry.bodies[0].kind, BodyKind::Sheet);
    let report = crate::validate::validate_neutral(&written).unwrap();
    assert!(report.is_ok(), "{:?}", report.findings);
    assert_eq!(messages(&losses).len(), 1);
}

#[test]
fn a_dropped_face_opens_its_solid_into_a_valid_sheet() {
    let mut ir = crate::examples::unit_cube().unwrap();
    crate::examples::add_document_root(&mut ir);
    let dropped = ir.geometry.faces[0].id.as_str().to_owned();
    let written = without_faces_and_bodies(
        &context(),
        &ir,
        &BTreeSet::from([dropped.as_str()]),
        &BTreeSet::new(),
        &mut None,
    )
    .unwrap();
    let geometry = &written.geometry;
    assert_eq!(geometry.faces.len(), ir.geometry.faces.len() - 1);
    assert!(geometry
        .faces
        .iter()
        .all(|face| face.id.as_str() != dropped));
    assert_eq!(geometry.loops.len(), ir.geometry.loops.len() - 1);
    assert_eq!(geometry.coedges.len(), ir.geometry.coedges.len() - 4);
    assert_eq!(geometry.edges.len(), ir.geometry.edges.len());
    assert_eq!(geometry.surfaces.len(), ir.geometry.surfaces.len() - 1);
    assert_eq!(geometry.shells.len(), ir.geometry.shells.len());
    assert_eq!(geometry.bodies[0].kind, BodyKind::Sheet);
    let report = crate::validate::validate_neutral(&written).unwrap();
    assert!(report.is_ok(), "{:?}", report.findings);
}

#[test]
fn dropping_every_face_leaves_out_the_shell_region_body_and_carriers() {
    let mut ir = crate::examples::unit_cube().unwrap();
    crate::examples::add_document_root(&mut ir);
    let faces = ir
        .geometry
        .faces
        .iter()
        .map(|face| face.id.as_str())
        .collect::<BTreeSet<_>>();
    let written =
        without_faces_and_bodies(&context(), &ir, &faces, &BTreeSet::new(), &mut None).unwrap();
    let geometry = &written.geometry;
    assert!(geometry.bodies.is_empty());
    assert!(geometry.regions.is_empty());
    assert!(geometry.shells.is_empty());
    assert!(geometry.faces.is_empty());
    assert!(geometry.edges.is_empty());
    assert!(geometry.vertices.is_empty());
    assert!(geometry.surfaces.is_empty());
    assert!(geometry.curves.is_empty());
}

#[test]
fn a_dropped_body_takes_its_topology_and_carriers() {
    let mut ir = crate::examples::unit_cube().unwrap();
    crate::examples::add_document_root(&mut ir);
    let body = ir.geometry.bodies[0].id.as_str().to_owned();
    let written = without_faces_and_bodies(
        &context(),
        &ir,
        &BTreeSet::new(),
        &BTreeSet::from([body.as_str()]),
        &mut None,
    )
    .unwrap();
    let geometry = &written.geometry;
    assert!(geometry.bodies.is_empty());
    assert!(geometry.regions.is_empty());
    assert!(geometry.shells.is_empty());
    assert!(geometry.faces.is_empty());
    assert!(geometry.loops.is_empty());
    assert!(geometry.coedges.is_empty());
    assert!(geometry.edges.is_empty());
    assert!(geometry.points.is_empty());
}

#[test]
fn a_name_that_spells_an_identity_does_not_keep_a_carrier() {
    let mut ir = crate::examples::unit_cube().unwrap();
    crate::examples::add_document_root(&mut ir);
    let dropped = ir.geometry.faces[0].id.as_str().to_owned();
    let surface = ir.geometry.faces[0].surface.clone();
    ir.geometry.faces[1].name = Some(surface.as_str().to_owned());
    let written = without_faces_and_bodies(
        &context(),
        &ir,
        &BTreeSet::from([dropped.as_str()]),
        &BTreeSet::new(),
        &mut None,
    )
    .unwrap();
    assert!(written
        .geometry
        .surfaces
        .iter()
        .all(|row| row.id != surface));
}

#[test]
fn turns_that_share_the_outside_names_drop_the_same_records() {
    let mut ir = crate::examples::unit_cube().unwrap();
    crate::examples::add_document_root(&mut ir);
    let [first, second] = [0, 1].map(|at| ir.geometry.faces[at].clone());
    ir.model.attributes.push(SourceAttribute {
        id: AttributeId::mint("test:model:attribute#surface").unwrap(),
        target: AttributeTarget::Surface(second.surface.clone()).into(),
        name: "surface".into(),
        values: Vec::new(),
    });
    let drop = |ir: &crate::CadIr, face: &str, outside: &mut Option<NamedOutside>| {
        without_faces_and_bodies(
            &context(),
            ir,
            &BTreeSet::from([face]),
            &BTreeSet::new(),
            outside,
        )
        .unwrap()
    };
    let mut outside = None;
    let mut shared = ir.clone();
    let mut separate = ir;
    for face in [&first, &second] {
        shared = drop(&shared, face.id.as_str(), &mut outside);
        separate = drop(&separate, face.id.as_str(), &mut None);
        assert_eq!(shared, separate);
    }
    let holds = |id| {
        shared
            .geometry
            .surfaces
            .iter()
            .any(|surface| surface.id == id)
    };
    assert!(!holds(first.surface));
    assert!(holds(second.surface));
}

/// A unit cube whose first curve has a construction, with the id of the curve
/// and of the construction.
fn cube_with_a_constructed_curve() -> (crate::CadIr, String, String) {
    use crate::geometry::helix::{HelixCurveConstruction, HelixFrame};
    use crate::geometry::procedural_curves::ProceduralCurveDefinition;
    use crate::geometry::ProceduralCurve;
    use crate::math::{Point3, Vector3};

    let mut ir = crate::examples::unit_cube().unwrap();
    crate::examples::add_document_root(&mut ir);
    let helix = HelixCurveConstruction::try_new(
        [0.0, 1.0],
        HelixFrame {
            center: Point3::new(0.0, 0.0, 0.0),
            major: Vector3::new(6.0, 0.0, 0.0),
            minor: Vector3::new(0.0, 6.0, 0.0),
            pitch: Vector3::new(0.0, 0.0, 2.0),
            axis: Vector3::new(0.0, 0.0, 1.0),
        },
        0.0,
        None,
    )
    .unwrap();
    let construction = crate::ids::ProceduralCurveId::mint("test:model:construction#edge").unwrap();
    let curve = ir.geometry.curves[0].id.clone();
    ir.geometry
        .add_procedural_curve(
            &curve,
            ProceduralCurve::new(
                construction.clone(),
                ProceduralCurveDefinition::Helix(helix),
            ),
        )
        .unwrap();
    (
        ir,
        curve.as_str().to_owned(),
        construction.as_str().to_owned(),
    )
}

#[test]
fn a_construction_leaves_with_the_carrier_it_defines() {
    let (ir, _, _) = cube_with_a_constructed_curve();
    let body = ir.geometry.bodies[0].id.as_str().to_owned();
    let written = without_faces_and_bodies(
        &context(),
        &ir,
        &BTreeSet::new(),
        &BTreeSet::from([body.as_str()]),
        &mut None,
    )
    .unwrap();
    assert!(written.geometry.curves.is_empty());
    assert!(written.geometry.procedural_curves.is_empty());
}

#[test]
fn a_carrier_stays_while_a_record_outside_the_geometry_names_its_construction() {
    let (ir, curve, construction) = cube_with_a_constructed_curve();
    let body = ir.geometry.bodies[0].id.as_str().to_owned();
    let named = std::iter::once(construction.clone()).collect();
    let written = without_faces_and_bodies(
        &context(),
        &ir,
        &BTreeSet::new(),
        &BTreeSet::from([body.as_str()]),
        &mut Some(super::NamedOutside(named)),
    )
    .unwrap();
    let geometry = &written.geometry;
    let curves = geometry.curves.iter().map(|curve| curve.id.as_str());
    assert_eq!(curves.collect::<Vec<_>>(), [curve.as_str()]);
    let constructions = geometry.procedural_curves.iter().map(|row| row.id.as_str());
    assert_eq!(constructions.collect::<Vec<_>>(), [construction.as_str()]);
}
