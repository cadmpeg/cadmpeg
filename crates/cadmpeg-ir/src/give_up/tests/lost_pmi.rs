// SPDX-License-Identifier: Apache-2.0
//! A PMI annotation that loses a member it can clear stays; one that loses
//! a member it cannot clear is dropped.

use std::num::NonZeroU32;

use super::{assert_closed, run, seed};
use crate::ids::{FaceId, PmiId};
use crate::pmi::{PmiAnnotation, PmiDefinition, PmiDimension, PmiDimensionKind, PmiTarget};
use crate::topology::Unstated;

/// Adds a dimension on `faces` whose first side is `side`, gives up the face
/// `lost`, and checks that the dimension stays marked with its first side
/// cleared. Returns how many targets it keeps.
#[track_caller]
fn assert_dimension_stays(
    ir: &mut crate::document::CadIr,
    name: &str,
    kind: PmiDimensionKind,
    side: u32,
    faces: &[FaceId],
    lost: &FaceId,
) -> usize {
    let mut dimension = PmiDimension::new(kind);
    dimension.first_side = NonZeroU32::new(side);
    let annotation = PmiAnnotation::new(
        PmiId::mint(format!("test:model:pmi#{name}")).unwrap(),
        faces
            .iter()
            .map(|face| PmiTarget::Face { face: face.clone() }.into())
            .collect(),
        PmiDefinition::Dimension(dimension),
    );
    let annotation_id = annotation.id.as_str().to_owned();
    ir.model.pmi.push(annotation);
    let (outcome, _) = run(ir, seed("geometry", "faces", lost.as_str()));
    let kept = ir
        .model
        .pmi
        .iter()
        .find(|item| item.id.as_str() == annotation_id)
        .expect("dimension remains");
    assert_eq!(kept.unstated, Some(Unstated::Members));
    let PmiDefinition::Dimension(dimension) = &kept.definition else {
        panic!("dimension");
    };
    assert!(dimension.first_side.is_none());
    assert!(outcome.marked.contains(&annotation_id));
    assert_closed(ir, lost.as_str(), &outcome);
    kept.targets.len()
}

#[test]
fn a_lost_composite_parent_leaves_and_marks_the_lower_tolerance() {
    use crate::pmi::{GeometricToleranceKind, PmiMagnitude, PmiQuantity, PmiValue};

    let make = |name: &str, parent: Option<PmiId>| {
        PmiAnnotation::new(
            PmiId::mint(format!("test:model:pmi#{name}")).unwrap(),
            Vec::new(),
            PmiDefinition::GeometricTolerance {
                tolerance: GeometricToleranceKind::SurfaceProfile,
                magnitude: Some(
                    PmiMagnitude::new(PmiValue::new(0.1, PmiQuantity::Length).unwrap()).unwrap(),
                ),
                defined_unit: None,
                defined_area_unit: None,
                defined_area_second_unit: None,
                datum_system: None,
                modifiers: Vec::new(),
                displacement: None,
                maximum_upper: None,
                composite_of: parent,
                zones: Vec::new(),
            },
        )
    };
    let upper = make("upper", None);
    let lower = make("lower", Some(upper.id.clone()));
    let upper_id = upper.id.as_str().to_owned();
    let lower_id = lower.id.as_str().to_owned();
    let mut ir = crate::document::CadIr::empty();
    ir.model.pmi = vec![upper, lower];
    let (outcome, _) = run(&mut ir, seed("model", "pmi", &upper_id));
    let kept = ir
        .model
        .pmi
        .iter()
        .find(|item| item.id.as_str() == lower_id)
        .unwrap();
    assert_eq!(kept.unstated, Some(Unstated::Members));
    assert!(matches!(
        kept.definition,
        crate::pmi::PmiDefinition::GeometricTolerance {
            composite_of: None,
            ..
        }
    ));
    assert!(outcome.marked.contains(&lower_id));
    assert_closed(&ir, &upper_id, &outcome);
}

#[test]
fn a_lost_target_leaves_the_dimension_and_clears_its_first_side() {
    let mut ir = crate::examples::unit_cube().unwrap();
    let face = ir.geometry.faces[0].id.clone();
    let targets = assert_dimension_stays(
        &mut ir,
        "width",
        PmiDimensionKind::Location,
        1,
        std::slice::from_ref(&face),
        &face,
    );
    assert_eq!(targets, 0);
}

#[test]
fn a_lost_face_of_a_directed_location_is_not_a_pmi_finding() {
    use crate::report::check::Check;

    let mut ir = crate::examples::unit_cube().unwrap();
    let faces: Vec<_> = ir.geometry.faces[..3]
        .iter()
        .map(|face| face.id.clone())
        .collect();
    let targets = assert_dimension_stays(
        &mut ir,
        "across",
        PmiDimensionKind::DirectedLocation,
        2,
        &faces,
        &faces[0],
    );
    assert_eq!(targets, 2);
    let pmi: Vec<_> = crate::validate::validate_neutral(&ir)
        .expect("validation runs")
        .findings
        .into_iter()
        .filter(|finding| finding.check == Check::Pmi)
        .map(|finding| finding.message)
        .collect();
    assert!(pmi.is_empty(), "{pmi:?}");
}

#[test]
fn a_lost_semantic_leaves_the_presentation() {
    use crate::pmi::Presentation;

    let semantic = PmiAnnotation::new(
        PmiId::mint("test:model:pmi#datum").unwrap(),
        Vec::new(),
        PmiDefinition::Datum {
            identification: None,
        },
    );
    let presentation = PmiAnnotation::new(
        PmiId::mint("test:model:pmi#note").unwrap(),
        Vec::new(),
        PmiDefinition::Presentation(Presentation::new(
            Some("note".into()),
            None,
            vec![semantic.id.clone()],
        )),
    );
    let semantic_id = semantic.id.as_str().to_owned();
    let presentation_id = presentation.id.as_str().to_owned();
    let mut ir = crate::document::CadIr::empty();
    ir.model.pmi = vec![semantic, presentation];
    let (outcome, _) = run(&mut ir, seed("model", "pmi", &semantic_id));
    let kept = ir
        .model
        .pmi
        .iter()
        .find(|item| item.id.as_str() == presentation_id)
        .expect("presentation remains");
    let PmiDefinition::Presentation(presentation) = &kept.definition else {
        panic!("presentation");
    };
    assert!(presentation.semantics.is_empty());
    assert_eq!(kept.unstated, Some(Unstated::Members));
    assert!(outcome.marked.contains(&presentation_id));
    assert_closed(&ir, &semantic_id, &outcome);
}

#[test]
fn a_lost_datum_drops_the_system_that_names_it() {
    use crate::pmi::DatumReference;

    let datum = PmiAnnotation::new(
        PmiId::mint("test:model:pmi#datum").unwrap(),
        Vec::new(),
        PmiDefinition::Datum {
            identification: None,
        },
    );
    let system = PmiAnnotation::new(
        PmiId::mint("test:model:pmi#system").unwrap(),
        Vec::new(),
        PmiDefinition::DatumSystem {
            references: vec![DatumReference {
                datum: datum.id.clone(),
                precedence: NonZeroU32::new(1).unwrap(),
                modifiers: Vec::new(),
            }],
        },
    );
    let datum_id = datum.id.as_str().to_owned();
    let system_id = system.id.as_str().to_owned();
    let mut ir = crate::document::CadIr::empty();
    ir.model.pmi = vec![datum, system];
    let (outcome, _) = run(&mut ir, seed("model", "pmi", &datum_id));
    assert!(ir.model.pmi.is_empty());
    assert!(outcome.dropped.contains(&system_id));
    assert_closed(&ir, &datum_id, &outcome);
}

#[test]
fn a_lost_datum_leaves_its_target_and_a_lost_dimension_its_tolerance() {
    use crate::pmi::zones::{ToleranceProjection, ToleranceZone, ToleranceZoneForm};
    use crate::pmi::{GeometricToleranceKind, PmiMagnitude, PmiQuantity, PmiValue};

    let mut ir = crate::examples::unit_cube().unwrap();
    let face = ir.geometry.faces[0].id.clone();
    let id = |name: &str| PmiId::mint(format!("test:model:pmi#{name}")).unwrap();
    let datum = PmiDefinition::Datum {
        identification: None,
    };
    let target = PmiDefinition::DatumTarget {
        form: None,
        identification: None,
        datum: Some(id("datum")),
        placement: None,
        movable: None,
        basis: Vec::new(),
    };
    let dimension = PmiDefinition::Dimension(PmiDimension::new(PmiDimensionKind::Size));
    let tolerance = PmiDefinition::GeometricTolerance {
        tolerance: GeometricToleranceKind::Position,
        magnitude: Some(
            PmiMagnitude::new(PmiValue::new(0.1, PmiQuantity::Length).unwrap()).unwrap(),
        ),
        defined_unit: None,
        defined_area_unit: None,
        defined_area_second_unit: None,
        datum_system: None,
        modifiers: Vec::new(),
        displacement: None,
        maximum_upper: None,
        composite_of: None,
        zones: vec![ToleranceZone {
            form: ToleranceZoneForm::Spherical,
            projections: vec![ToleranceProjection {
                boundaries: Vec::new(),
                end: vec![PmiTarget::Face { face: face.clone() }.into()],
                length: crate::scalar::PositiveLength::new(1.0).unwrap(),
                offset: None,
            }],
        }],
    };
    let on_dimension = PmiTarget::Annotation {
        annotation: id("dimension"),
    };
    ir.model.pmi = vec![
        PmiAnnotation::new(id("datum"), Vec::new(), datum),
        PmiAnnotation::new(id("target"), Vec::new(), target),
        PmiAnnotation::new(id("dimension"), Vec::new(), dimension),
        PmiAnnotation::new(id("tolerance"), vec![on_dimension.into()], tolerance),
    ];
    for (home, arena, lost, holder) in [
        ("model", "pmi", id("datum").as_str(), id("target")),
        ("model", "pmi", id("dimension").as_str(), id("tolerance")),
        ("geometry", "faces", face.as_str(), id("tolerance")),
    ] {
        let mut ir = ir.clone();
        let (outcome, _) = run(&mut ir, seed(home, arena, lost));
        let kept = ir.model.pmi.iter().find(|item| item.id == holder).unwrap();
        assert_eq!(kept.unstated, Some(Unstated::Members), "{lost}");
        match &kept.definition {
            PmiDefinition::DatumTarget { datum, .. } => assert_eq!(*datum, None),
            PmiDefinition::GeometricTolerance { zones, .. } => {
                let end = &zones[0].projections[0].end;
                assert_eq!(end.is_empty(), home == "geometry");
                assert_eq!(kept.targets.is_empty(), home == "model");
            }
            other => panic!("{other:?}"),
        }
        assert_closed(&ir, lost, &outcome);
    }
}
