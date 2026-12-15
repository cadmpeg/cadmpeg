// SPDX-License-Identifier: Apache-2.0
//! Declared quantities compare only with their identified bodies.

use cadmpeg_ir::declared_measures::{
    DeclaredMeasure, DeclaredQuantity, DeclaredTarget, MeasureBasis,
};
use cadmpeg_ir::ids::{BodyId, DeclaredMeasureId, ProductDefinitionId};
use cadmpeg_ir::products::{ProductDefinition, ProductDefinitionKind};
use cadmpeg_ir::report::check::Finding;
use cadmpeg_ir::report::Severity;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::CadIr;

use crate::test_support::builders::{merged, renamed, service_context};
use crate::{declared_findings, MeasureOptions};

fn declare(ir: &mut CadIr, target: DeclaredTarget, value: f64) {
    ir.model.declared_measures.push(DeclaredMeasure::new(
        DeclaredMeasureId::mint("test:model:declared_measure#volume").expect("identity"),
        target,
        DeclaredQuantity::Volume {
            value: FiniteReal::new(value).expect("finite"),
        },
    ));
}

fn definition(ir: &mut CadIr, bodies: Vec<BodyId>) -> ProductDefinitionId {
    let id = ProductDefinitionId::mint("test:model:product-definition#part").expect("identity");
    ir.model.product_definitions.push(ProductDefinition {
        id: id.clone(),
        kind: Some(ProductDefinitionKind::Part),
        source_name: None,
        label: None,
        description: None,
        part_number: None,
        title: None,
        bom_properties: std::collections::BTreeMap::new(),
        generated_from: None,
        bodies,
        native_ref: None,
        storage: cadmpeg_ir::products::Storage::Embedded,
        occurrences: Vec::new(),
        instance_bodies: Vec::new(),
        representations: None,
        default_representation: None,
        units: None,
        general_tolerance: None,
        unstated: None,
        active: None,
    });
    id
}

fn run(ir: &CadIr) -> Vec<Finding> {
    let ctx = service_context();
    let found = declared_findings(&ctx, ir, MeasureOptions::default()).expect("findings");
    ctx.finish_session().expect("session");
    found
}

#[test]
fn a_body_target_counts_each_identity_once() {
    let mut cube = cadmpeg_ir::examples::unit_cube().expect("cube");
    let body = cube.geometry.bodies[0].id.clone();
    declare(
        &mut cube,
        DeclaredTarget::Bodies {
            bodies: vec![body.clone(), body],
        },
        1000.0,
    );
    assert!(run(&cube).is_empty());
}

#[test]
fn cache_disagreements_warn_while_unstated_and_validation_bases_error() {
    for (basis, severity) in [
        (None, Severity::Error),
        (Some(MeasureBasis::Validation), Severity::Error),
        (Some(MeasureBasis::Cache), Severity::Warning),
    ] {
        let mut cube = cadmpeg_ir::examples::unit_cube().expect("cube");
        let body = cube.geometry.bodies[0].id.clone();
        let mut measure = DeclaredMeasure::new(
            DeclaredMeasureId::mint("test:model:declared_measure#mismatch").expect("identity"),
            DeclaredTarget::Bodies {
                bodies: vec![body.clone()],
            },
            DeclaredQuantity::Volume {
                value: FiniteReal::new(900.0).expect("finite"),
            },
        );
        measure.basis = basis;
        cube.model.declared_measures.push(measure);

        let found = run(&cube);
        assert_eq!(found.len(), 1, "{basis:?}");
        assert_eq!(
            found[0].check,
            cadmpeg_ir::report::check::Check::DeclaredMeasure
        );
        assert_eq!(found[0].severity, severity, "{basis:?}");
        assert_eq!(
            found[0].entity.as_deref(),
            Some("test:model:declared_measure#mismatch")
        );
        assert_eq!(found[0].related, vec![body.to_string()]);
    }
}

#[test]
fn a_definition_without_members_warns_even_when_the_declared_value_is_zero() {
    let mut cube = cadmpeg_ir::examples::unit_cube().expect("cube");
    let definition = definition(&mut cube, Vec::new());
    declare(&mut cube, DeclaredTarget::Definition { definition }, 0.0);
    let found = run(&cube);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].severity, Severity::Warning);
    assert!(found[0].message.contains("declared.no-members"));
}

#[test]
fn a_part_property_excludes_hidden_bodies_but_a_body_property_can_address_them() {
    let cube = cadmpeg_ir::examples::unit_cube().expect("cube");
    let other = renamed(&cube, "synthetic:cube:", "synthetic:second:");
    let mut both = merged(&cube, &other);
    let hidden = other.geometry.bodies[0].id.clone();
    both.geometry
        .bodies
        .iter_mut()
        .find(|body| body.id == hidden)
        .expect("other body")
        .visible = Some(false);
    let bodies = both
        .geometry
        .bodies
        .iter()
        .map(|body| body.id.clone())
        .collect();
    let definition = definition(&mut both, bodies);
    declare(&mut both, DeclaredTarget::Definition { definition }, 1000.0);
    assert!(run(&both).is_empty());
    both.model.declared_measures[0].target = DeclaredTarget::Bodies {
        bodies: vec![hidden],
    };
    assert!(run(&both).is_empty());
}

#[test]
fn a_part_target_counts_each_owned_body_once() {
    let mut cube = cadmpeg_ir::examples::unit_cube().expect("cube");
    let body = cube.geometry.bodies[0].id.clone();
    let definition = definition(&mut cube, vec![body.clone(), body]);
    declare(&mut cube, DeclaredTarget::Definition { definition }, 1000.0);
    assert!(run(&cube).is_empty());
}

/// The findings and the pass work of `ir`'s declared measures, from the
/// declared pass and from a full pass over the same bodies.
fn declared_and_full(ir: &CadIr) -> ([Vec<Finding>; 2], [usize; 2]) {
    let resolved = crate::declared::resolve_declared(ir);
    let selection = crate::select::Selection {
        bodies: ir
            .geometry
            .bodies
            .iter()
            .map(|body| body.id.clone())
            .collect(),
        ..crate::select::Selection::default()
    };
    let measurer = crate::session::Measurer::new(
        crate::session::MeasureInput {
            ir,
            fidelity: None,
            geometry_transferred: true,
        },
        MeasureOptions::default(),
    );
    let ctx = service_context();
    let full = measurer.measure(&ctx, &selection).expect("full pass");
    let rows = full
        .bodies
        .iter()
        .map(|row| (row.body().as_str(), row))
        .collect();
    let full_findings = crate::declared::findings_from_rows(ir, resolved, &rows);
    let resolved = crate::declared::resolve_declared(ir);
    let reads = crate::declared::body_reads(ir, &resolved);
    let declared = measurer
        .measure_reading(&ctx, &selection, Some(&reads))
        .expect("declared pass");
    let rows = declared
        .bodies
        .iter()
        .map(|row| (row.body().as_str(), row))
        .collect();
    let declared_findings = crate::declared::findings_from_rows(ir, resolved, &rows);
    assert_eq!(declared_findings, run(ir));
    (
        [declared_findings, full_findings],
        [declared.document.work.used(), full.document.work.used()],
    )
}

/// The unit cube with the face of rank `rank` in ID order on a surface the
/// document does not hold, and a declared solid area.
fn cube_with_unresolved_face(rank: usize) -> CadIr {
    let mut cube = cadmpeg_ir::examples::unit_cube().expect("cube");
    let mut ids: Vec<String> = cube
        .geometry
        .faces
        .iter()
        .map(|face| face.id.to_string())
        .collect();
    ids.sort();
    let face = cube
        .geometry
        .faces
        .iter_mut()
        .find(|face| face.id.as_str() == ids[rank])
        .expect("face");
    face.surface =
        cadmpeg_ir::ids::SurfaceId::mint("test:model:surface#missing").expect("identity");
    cube.finalize();
    let body = cube.geometry.bodies[0].id.clone();
    cube.model.declared_measures.push(DeclaredMeasure::new(
        DeclaredMeasureId::mint("test:model:declared_measure#area").expect("identity"),
        DeclaredTarget::Bodies { bodies: vec![body] },
        DeclaredQuantity::SolidArea {
            value: FiniteReal::new(600.0).expect("finite"),
        },
    ));
    cube
}

#[test]
fn a_declared_area_stops_at_the_first_unavailable_face_with_the_full_pass_finding() {
    let cube = cube_with_unresolved_face(1);
    let ([declared, full], [declared_work, full_work]) = declared_and_full(&cube);
    assert_eq!(declared, full);
    assert_eq!(declared.len(), 1);
    assert!(declared[0].message.contains("aggregate.member-unavailable"));
    assert!(declared_work < full_work, "{declared_work} < {full_work}");
}

#[test]
fn a_declared_volume_of_closed_shells_reads_every_face() {
    let mut cube = cube_with_unresolved_face(1);
    let body = cube.geometry.bodies[0].id.clone();
    declare(
        &mut cube,
        DeclaredTarget::Bodies { bodies: vec![body] },
        1000.0,
    );
    let ([declared, full], [declared_work, full_work]) = declared_and_full(&cube);
    assert_eq!(declared, full);
    assert_eq!(declared.len(), 2);
    assert_eq!(declared_work, full_work);
}

#[test]
fn a_declared_volume_stops_at_a_face_that_opens_its_shell() {
    let mut builder = crate::test_support::builders::Builder::new();
    for x in [0.0, 2.0] {
        let surface = builder.nurbs(
            (1, vec![0.0, 0.0, 1.0, 1.0]),
            (1, vec![0.0, 0.0, 1.0, 1.0]),
            &[
                vec![([x, 0.0, 0.0], 1.0), ([x, 2.0, 0.0], 1.0)],
                vec![([x + 2.0, 0.0, 0.0], 1.0), ([x + 2.0, 2.0, 0.0], 1.0)],
            ],
        );
        builder.face(&surface, cadmpeg_ir::topology::Sense::Forward, &[], false);
    }
    let mut sheet = builder.finish(cadmpeg_ir::topology::BodyKind::Sheet);
    let body = sheet.geometry.bodies[0].id.clone();
    declare(
        &mut sheet,
        DeclaredTarget::Bodies { bodies: vec![body] },
        8.0,
    );
    let ([declared, full], [declared_work, full_work]) = declared_and_full(&sheet);
    assert_eq!(declared, full);
    assert_eq!(declared.len(), 1);
    assert!(declared[0].message.contains("volume.shell-open"));
    assert!(declared_work < full_work, "{declared_work} < {full_work}");
}

#[test]
fn a_declared_area_reads_the_witnesses_of_the_faces_before_its_decision() {
    use super::nurbs::{square_patch, square_ring, INNER};
    use cadmpeg_ir::topology::{BodyKind, Sense};
    // In ID order: a face whose region rests on its declared orientation and
    // awaits a witness, a face on a surface the document does not hold, and
    // two whole patches the area's decision does not read.
    let mut builder = crate::test_support::builders::Builder::new();
    let surface = square_patch(&mut builder);
    let ring = square_ring(&mut builder, INNER);
    builder.face(&surface, Sense::Forward, &[ring], false);
    for _ in 0..3 {
        let surface = square_patch(&mut builder);
        builder.face(&surface, Sense::Forward, &[], false);
    }
    let mut sheet = builder.finish(BodyKind::Solid);
    let mut ids: Vec<String> = sheet
        .geometry
        .faces
        .iter()
        .map(|face| face.id.to_string())
        .collect();
    ids.sort();
    let unresolved = sheet
        .geometry
        .faces
        .iter_mut()
        .find(|face| face.id.as_str() == ids[1])
        .expect("face");
    unresolved.surface =
        cadmpeg_ir::ids::SurfaceId::mint("test:model:surface#missing").expect("identity");
    sheet.finalize();
    let body = sheet.geometry.bodies[0].id.clone();
    sheet.model.declared_measures.push(DeclaredMeasure::new(
        DeclaredMeasureId::mint("test:model:declared_measure#area").expect("identity"),
        DeclaredTarget::Bodies { bodies: vec![body] },
        DeclaredQuantity::SolidArea {
            value: FiniteReal::new(12.0).expect("finite"),
        },
    ));
    let ([declared, full], [declared_work, full_work]) = declared_and_full(&sheet);
    assert_eq!(declared, full);
    assert_eq!(declared.len(), 1);
    assert!(
        declared[0].message.contains(&ids[1]),
        "{}",
        declared[0].message
    );
    assert!(declared_work < full_work, "{declared_work} < {full_work}");
}

#[test]
fn a_declared_area_after_a_dome_awaiting_its_witness_on_a_closed_shell_reads_every_face() {
    // The capsule's flipped top dome awaits a tangent-edge witness and its
    // shell is closed, so a shell sign could settle it; the bottom dome, on
    // a surface the document does not hold, comes after it in ID order.
    let mut capsule = super::witnesses::capsule(cadmpeg_ir::topology::Sense::Reversed);
    let mut ids: Vec<String> = capsule
        .geometry
        .faces
        .iter()
        .map(|face| face.id.to_string())
        .collect();
    ids.sort();
    let bottom = capsule
        .geometry
        .faces
        .iter_mut()
        .find(|face| face.id.as_str() == ids[2])
        .expect("face");
    bottom.surface =
        cadmpeg_ir::ids::SurfaceId::mint("test:model:surface#missing").expect("identity");
    capsule.finalize();
    let body = capsule.geometry.bodies[0].id.clone();
    capsule.model.declared_measures.push(DeclaredMeasure::new(
        DeclaredMeasureId::mint("test:model:declared_measure#area").expect("identity"),
        DeclaredTarget::Bodies { bodies: vec![body] },
        DeclaredQuantity::SolidArea {
            value: FiniteReal::new(600.0).expect("finite"),
        },
    ));
    let ([declared, full], [declared_work, full_work]) = declared_and_full(&capsule);
    assert_eq!(declared, full);
    assert_eq!(declared.len(), 1);
    assert_eq!(declared_work, full_work);
}

#[test]
fn open_solid_area_skips_flux_but_a_sheet_centroid_reads_it() {
    use super::nurbs::{square_patch, square_ring, INNER};
    use cadmpeg_ir::topology::{BodyKind, Sense};
    let mut builder = crate::test_support::builders::Builder::new();
    let surface = square_patch(&mut builder);
    let ring = square_ring(&mut builder, INNER);
    builder.face(&surface, Sense::Forward, &[ring], true);
    let mut ir = builder.finish(BodyKind::Solid);
    let target = DeclaredTarget::Bodies {
        bodies: vec![ir.geometry.bodies[0].id.clone()],
    };
    let point =
        cadmpeg_ir::units::FinitePoint3::new(cadmpeg_ir::math::Point3::new(1.0, 1.0, 0.0)).unwrap();
    declare(&mut ir, target.clone(), 1.0);
    ir.model.declared_measures[0].quantity = DeclaredQuantity::SolidCentroid { value: point };
    ir.model.declared_measures.push(DeclaredMeasure::new(
        DeclaredMeasureId::mint("test:model:declared_measure#area").unwrap(),
        target,
        DeclaredQuantity::SolidArea {
            value: FiniteReal::new(1.0).unwrap(),
        },
    ));
    let ([declared, full], [work, all]) = declared_and_full(&ir);
    assert_eq!(declared, full);
    assert_eq!(declared.len(), 1);
    assert!(work < all);

    ir.geometry.bodies[0].kind = BodyKind::Sheet;
    ir.model.declared_measures.truncate(1);
    ir.model.declared_measures[0].quantity = DeclaredQuantity::SheetCentroid { value: point };
    let ([declared, full], [work, all]) = declared_and_full(&ir);
    assert_eq!(declared, full);
    assert!(declared.is_empty());
    assert_eq!(work, all);
}

#[test]
fn a_natural_edge_after_a_missing_flux_still_decides_the_volume() {
    use cadmpeg_ir::topology::{BodyKind, Sense};
    let mut builder = crate::test_support::builders::Builder::new();
    let plane = builder.plane([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let patch = super::nurbs::square_patch(&mut builder);
    for _ in 0..crate::MIN_PARALLEL_ITEMS {
        builder.face(&plane, Sense::Forward, &[], false);
    }
    let mut ir = builder.finish(BodyKind::Solid);
    let body = ir.geometry.bodies[0].id.clone();
    declare(&mut ir, DeclaredTarget::Bodies { bodies: vec![body] }, 1.0);
    let ([missing, full], _) = declared_and_full(&ir);
    assert_eq!(missing, full);

    ir.geometry.faces.last_mut().unwrap().surface = patch;
    let ([open, full], _) = declared_and_full(&ir);
    assert_eq!(open, full);
    assert_ne!(open, missing);

    // Face ID order now reaches the inner shell first. Volume sums the
    // outer shell first, so its missing carrier must win.
    let inner = cadmpeg_ir::ids::ShellId::mint("test:model:shell#inner").unwrap();
    let region = &mut ir.geometry.regions[0];
    region.push_shell(inner.clone());
    ir.geometry.shells.push(cadmpeg_ir::topology::Shell::new(
        inner.clone(),
        region.id.clone(),
    ));
    let (outer, rest) = ir.geometry.faces.split_last_mut().unwrap();
    outer.surface = cadmpeg_ir::ids::SurfaceId::mint("test:model:surface#absent").unwrap();
    for face in rest {
        face.shell = inner.clone();
    }
    ir.finalize();
    let ([outer_missing, full], _) = declared_and_full(&ir);
    assert_eq!(outer_missing, full);
    assert_ne!(outer_missing, missing);
}
