// SPDX-License-Identifier: Apache-2.0
use super::{push_revolution_loss, revolution_identity, transfer_resolved_revolution_breps};
use crate::decode::section::test_support::{carriers, entity, forward, section};
use crate::decode::section::SectionGeometry;
use crate::decode::source_carriers::SourceUnitCarriers;
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::AnnotationBuilder;

type OutlineLine = ([f64; 2], [f64; 2]);

/// Feature 40 revolving one profile of `lines` about the section axis.
fn revolved_outline(
    lines: &[OutlineLine],
) -> (
    crate::container::ContainerScan<'static>,
    CadIr,
    SourceUnitCarriers,
) {
    revolved_outlines(&[lines])
}

/// Feature 40 revolving a section of `profiles` about the section axis.
fn revolved_outlines(
    profiles: &[&[OutlineLine]],
) -> (
    crate::container::ContainerScan<'static>,
    CadIr,
    SourceUnitCarriers,
) {
    let mut scan = crate::test_support::empty_container_scan();
    scan.features
        .definitions
        .push(crate::test_support::axis_line_section_definition());
    crate::test_support::push_revolve_of_section_40(&mut scan);
    let sketch_id = SketchId::mint("creo:model:sketch#40".to_string()).expect("sketch id");
    let mut entities = Vec::new();
    let mut rings = Vec::new();
    for lines in profiles {
        let mut uses = Vec::new();
        for &(start, end) in *lines {
            let index = entities.len();
            let id = SketchEntityId::mint(format!("creo:featdefs:sketch_entity#40:{index}"))
                .expect("entity id");
            entities.push(entity(
                &id,
                SectionGeometry::line(Point2::new(start[0], start[1]), Point2::new(end[0], end[1]))
                    .expect("line"),
            ));
            uses.push(forward(&id));
        }
        rings.push(uses);
    }
    let carriers = carriers(section(&sketch_id, entities, rings));
    (scan, CadIr::empty(), carriers)
}

fn transfer_breps(
    scan: &crate::container::ContainerScan<'_>,
    ir: &mut CadIr,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
    carriers: &mut SourceUnitCarriers,
) -> Result<usize, cadmpeg_core::CodecError> {
    crate::decode::with_service_context(|ctx| {
        transfer_resolved_revolution_breps(
            ctx,
            scan,
            ir,
            &mut AnnotationBuilder::new(),
            losses,
            carriers,
        )
    })
}

#[test]
fn axis_endpoint_with_offset_neighbor_reports_boundary_rejection() {
    const JOIN_OFFSET: f64 = 5.0e-10;
    let (scan, mut ir, mut carriers) = revolved_outline(&[
        ([1.0, 0.0], [0.0, 0.0]),
        ([JOIN_OFFSET, 0.0], [1.0, 1.0]),
        ([1.0, 1.0], [1.0, 0.0]),
    ]);
    let mut losses = Vec::new();
    let count = transfer_breps(&scan, &mut ir, &mut losses, &mut carriers).expect("transfer");
    assert_eq!(count, 0);
    assert!(ir.geometry.faces.is_empty());
    assert!(ir.geometry.bodies.is_empty());
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        crate::loss::CreoLossCode::BrepTransferIncomplete.kind()
    );
    assert!(losses[0].message.contains("boundary pcurve"));
}

#[test]
fn closed_off_axis_revolution_reaches_brep_admission() {
    let (scan, mut ir, mut carriers) = revolved_outline(&[
        ([1.0, 0.0], [2.0, 0.0]),
        ([2.0, 0.0], [2.0, 1.0]),
        ([2.0, 1.0], [1.0, 1.0]),
        ([1.0, 1.0], [1.0, 0.0]),
    ]);
    let mut losses = Vec::new();
    let count = transfer_breps(&scan, &mut ir, &mut losses, &mut carriers)
        .expect("transfer resolved revolution B-reps");
    assert_eq!(count, 1);
    assert_eq!(ir.geometry.bodies.len(), 1);
    assert!(losses.is_empty());
}

#[test]
fn a_section_with_a_hole_reports_the_body_that_is_not_made() {
    let square = |low: f64, high: f64| {
        let corners = [[low, low], [high, low], [high, high], [low, high]];
        [0, 1, 2, 3].map(|index| (corners[index], corners[(index + 1) % 4]))
    };
    let (scan, mut ir, mut carriers) = revolved_outlines(&[&square(1.0, 4.0), &square(2.0, 3.0)]);
    let mut losses = Vec::new();
    let count = transfer_breps(&scan, &mut ir, &mut losses, &mut carriers).expect("transfer");
    assert_eq!(count, 0);
    assert_eq!(losses.len(), 1);
    assert!(losses[0].message.contains("several closed profiles"));
}

#[test]
fn a_ring_encloses_its_volume_for_each_winding_and_side_of_the_axis() {
    let square = [[1.0, 0.0], [2.0, 0.0], [2.0, 1.0], [1.0, 1.0]];
    for side in [1.0, -1.0] {
        for backwards in [false, true] {
            let mut corners = square.map(|[u, v]| [side * u, v]);
            if backwards {
                corners.reverse();
            }
            let lines = [0, 1, 2, 3].map(|index| (corners[index], corners[(index + 1) % 4]));
            let (scan, mut ir, mut carriers) = revolved_outline(&lines);
            let count = transfer_breps(&scan, &mut ir, &mut Vec::new(), &mut carriers)
                .expect("transfer the ring");
            assert_eq!(count, 1);
            ir.finalize();
            let volume = crate::test_support::face_sense_volume(&ir);
            let expected = 3.0 * std::f64::consts::PI;
            assert!(
                (volume - expected).abs() < 1.0e-9,
                "side {side}, backwards {backwards}: {volume}"
            );
        }
    }
}

#[test]
fn revolution_identity_composes_the_feature_and_role() {
    assert_eq!(
        revolution_identity::<BodyId>(40, "body").expect("identity"),
        BodyId::compose(
            &crate::identity::FEATURE_REVOLUTION,
            cadmpeg_ir::ids::IdentityKey::from(40).colon(cadmpeg_ir::identity_key!("body"))
        ),
    );
}

#[test]
fn revolution_loss_joins_the_records_into_the_message() {
    let records = vec!["first".to_owned(), "second".to_owned()];
    let mut losses = Vec::new();
    push_revolution_loss(
        &mut losses,
        40,
        "states no face sense; its B-rep was skipped",
        &records,
    );
    assert_eq!(
        losses[0].message,
        "Revolution feature 40 states no face sense; its B-rep was skipped: first; second"
    );
}
