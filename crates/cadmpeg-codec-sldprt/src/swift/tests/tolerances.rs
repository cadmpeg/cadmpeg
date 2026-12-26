use super::semantic_root;
use crate::loss::SldprtLossCode;
use crate::swift::pmi_id;
use crate::swift::project;
use crate::swift::project_with_topology;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::parameter::Tolerance;
use cadmpeg_ir::pmi::{PmiAnnotation, PmiDefinition};

fn diameter(annotations: &[PmiAnnotation]) -> (&PmiAnnotation, Option<&Tolerance>) {
    let annotation = annotations
        .iter()
        .find(|annotation| annotation.id == pmi_id("A30").unwrap())
        .expect("diameter annotation");
    let PmiDefinition::Dimension(dimension) = &annotation.definition else {
        panic!("dimension definition");
    };
    (annotation, dimension.tolerance.as_ref())
}

#[test]
fn equal_deviations_state_no_tolerance_and_keep_the_stored_pair() {
    let root = semantic_root();
    let annotations = project(&root);
    let (annotation, tolerance) = diameter(&annotations);
    assert!(
        matches!(tolerance, Some(Tolerance::Deviations(deviations))
            if deviations.lower.get() == -0.1 && deviations.upper.get() == 0.2),
        "{tolerance:?}"
    );
    assert!(annotation.native_options.is_empty());

    let mut root = semantic_root();
    let entity = root.annotations.entities.get_mut(2).expect("diameter");
    entity.doubles.insert("MinusTolerance".into(), 0.0);
    entity.doubles.insert("PlusTolerance".into(), 0.0);
    let annotations = project(&root);
    let (annotation, tolerance) = diameter(&annotations);
    assert!(tolerance.is_none(), "{tolerance:?}");
    for key in ["sldprt:lower_deviation", "sldprt:upper_deviation"] {
        assert!(
            matches!(annotation.native_options.get(key),
                Some(NativeOption::Length(Dimension::Literal(value))) if value.get() == 0.0),
            "{key}: {:?}",
            annotation.native_options
        );
    }
}

#[test]
fn reversed_deviations_are_exchanged_kept_and_charged() {
    let mut root = semantic_root();
    let entity = root.annotations.entities.get_mut(2).expect("diameter");
    entity.doubles.insert("MinusTolerance".into(), 0.2);
    entity.doubles.insert("PlusTolerance".into(), -0.1);
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let projection =
        project_with_topology(&ctx, &root, None, &[]).expect("test projection fits policy");
    let (annotation, tolerance) = diameter(&projection.annotations);
    assert!(
        matches!(tolerance, Some(Tolerance::Deviations(deviations))
            if deviations.lower.get() == -0.1 && deviations.upper.get() == 0.2),
        "{tolerance:?}"
    );
    for (key, stored) in [
        ("sldprt:lower_deviation", 0.2),
        ("sldprt:upper_deviation", -0.1),
    ] {
        assert!(
            matches!(annotation.native_options.get(key),
                Some(NativeOption::Length(Dimension::Literal(value))) if value.get() == stored),
            "{key}: {:?}",
            annotation.native_options
        );
    }
    let mut losses = Vec::new();
    projection.append_losses(&mut losses);
    let charged = SldprtLossCode::PmiSwiftReversedDeviationsAssumed.kind();
    assert_eq!(losses.iter().filter(|loss| loss.code == charged).count(), 1);
}

#[test]
fn decimal_places_state_decimals() {
    let decimals = |annotation: &PmiAnnotation| {
        let PmiDefinition::Dimension(dimension) = &annotation.definition else {
            panic!("dimension definition");
        };
        dimension.decimals
    };
    let key = "sldprt:block_tolerance_decimal_places";
    let mut root = semantic_root();
    let entity = root.annotations.entities.get_mut(2).expect("diameter");
    entity
        .integers
        .insert("BlockToleranceDecimalPlaces".into(), 3);
    let annotations = project(&root);
    let (annotation, _) = diameter(&annotations);
    assert_eq!(decimals(annotation), Some(3));
    assert!(!annotation.native_options.contains_key(key));

    let entity = root.annotations.entities.get_mut(2).expect("diameter");
    entity.doubles.insert("Nominal".into(), 5.0);
    let annotations = project(&root);
    let (annotation, _) = diameter(&annotations);
    assert_eq!(decimals(annotation), Some(3));
    assert!(!annotation.native_options.contains_key(key));

    let entity = root.annotations.entities.get_mut(2).expect("diameter");
    entity
        .integers
        .insert("BlockToleranceDecimalPlaces".into(), 300);
    let annotations = project(&root);
    let (annotation, _) = diameter(&annotations);
    assert_eq!(decimals(annotation), None);
    assert!(!annotation.native_options.contains_key(key));
}
