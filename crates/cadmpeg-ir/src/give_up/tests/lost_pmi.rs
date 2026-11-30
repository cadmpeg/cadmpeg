// SPDX-License-Identifier: Apache-2.0
//! A PMI annotation that loses a member it can clear stays; one that loses
//! a member it cannot clear is dropped.

use super::{assert_closed, run, seed};
use crate::topology::Unstated;

#[test]
fn a_lost_composite_parent_leaves_and_marks_the_lower_tolerance() {
    use crate::ids::PmiId;
    use crate::pmi::{
        GeometricToleranceKind, PmiAnnotation, PmiDefinition, PmiMagnitude, PmiQuantity, PmiValue,
    };

    let make = |name: &str, parent: Option<PmiId>| {
        PmiAnnotation::new(
            PmiId::mint(format!("test:model:pmi#{name}")).unwrap(),
            Vec::new(),
            PmiDefinition::GeometricTolerance {
                tolerance: GeometricToleranceKind::SurfaceProfile,
                magnitude: PmiMagnitude::new(PmiValue::new(0.1, PmiQuantity::Length).unwrap())
                    .unwrap(),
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
    use std::num::NonZeroU32;

    use crate::ids::PmiId;
    use crate::pmi::{PmiAnnotation, PmiDefinition, PmiDimension, PmiDimensionKind, PmiTarget};

    let mut ir = crate::examples::unit_cube().unwrap();
    let face = ir.geometry.faces[0].id.clone();
    let mut dimension = PmiDimension::new(PmiDimensionKind::Location);
    dimension.first_side = NonZeroU32::new(1);
    let annotation = PmiAnnotation::new(
        PmiId::mint("test:model:pmi#width").unwrap(),
        vec![PmiTarget::Face { face: face.clone() }.into()],
        PmiDefinition::Dimension(dimension),
    );
    let annotation_id = annotation.id.as_str().to_owned();
    ir.model.pmi.push(annotation);
    let (outcome, _) = run(&mut ir, seed("geometry", "faces", face.as_str()));
    let kept = ir
        .model
        .pmi
        .iter()
        .find(|item| item.id.as_str() == annotation_id)
        .expect("dimension remains");
    assert!(kept.targets.is_empty());
    assert_eq!(kept.unstated, Some(Unstated::Members));
    let PmiDefinition::Dimension(dimension) = &kept.definition else {
        panic!("dimension");
    };
    assert!(dimension.first_side.is_none());
    assert!(outcome.marked.contains(&annotation_id));
    assert_closed(&ir, face.as_str(), &outcome);
}

#[test]
fn a_lost_face_of_a_directed_location_is_not_a_pmi_finding() {
    use crate::ids::PmiId;
    use crate::pmi::{PmiAnnotation, PmiDefinition, PmiDimension, PmiDimensionKind, PmiTarget};
    use crate::report::check::Check;

    let mut ir = crate::examples::unit_cube().unwrap();
    let lost = ir.geometry.faces[0].id.clone();
    let mut across = PmiDimension::new(PmiDimensionKind::DirectedLocation);
    across.first_side = std::num::NonZeroU32::new(2);
    let annotation = PmiAnnotation::new(
        PmiId::mint("test:model:pmi#across").unwrap(),
        ir.geometry.faces[..3]
            .iter()
            .map(|face| {
                PmiTarget::Face {
                    face: face.id.clone(),
                }
                .into()
            })
            .collect(),
        PmiDefinition::Dimension(across),
    );
    let annotation_id = annotation.id.as_str().to_owned();
    ir.model.pmi.push(annotation);
    let (outcome, _) = run(&mut ir, seed("geometry", "faces", lost.as_str()));
    let kept = ir
        .model
        .pmi
        .iter()
        .find(|item| item.id.as_str() == annotation_id)
        .expect("dimension remains");
    assert_eq!(kept.targets.len(), 2);
    assert_eq!(kept.unstated, Some(Unstated::Members));
    let PmiDefinition::Dimension(dimension) = &kept.definition else {
        panic!("dimension");
    };
    assert!(dimension.first_side.is_none());
    let pmi: Vec<_> = crate::validate::validate_neutral(&ir, Vec::new())
        .expect("validation runs")
        .findings
        .into_iter()
        .filter(|finding| finding.check == Check::Pmi)
        .map(|finding| finding.message)
        .collect();
    assert!(pmi.is_empty(), "{pmi:?}");
    assert!(outcome.marked.contains(&annotation_id));
    assert_closed(&ir, lost.as_str(), &outcome);
}

#[test]
fn a_lost_semantic_leaves_the_presentation() {
    use crate::ids::PmiId;
    use crate::pmi::{PmiAnnotation, PmiDefinition, Presentation};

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
    use std::num::NonZeroU32;

    use crate::ids::PmiId;
    use crate::pmi::{DatumReference, DatumReferences, PmiAnnotation, PmiDefinition};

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
            references: DatumReferences::try_from(vec![DatumReference {
                datum: datum.id.clone(),
                precedence: NonZeroU32::new(1).unwrap(),
                common_group: None,
                modifiers: Vec::new(),
            }])
            .unwrap(),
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
