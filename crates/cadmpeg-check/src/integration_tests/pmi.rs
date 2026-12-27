// SPDX-License-Identifier: Apache-2.0

use crate::validate::validate_neutral;
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::PmiId;
use cadmpeg_ir::pmi::{
    DatumReference, GeometricToleranceKind, PmiAnnotation, PmiDefinition, PmiDimension,
    PmiDimensionKind, PmiMagnitude, PmiQuantity, PmiTarget, PmiValue, Presentation,
};
use cadmpeg_ir::report::check::Check;
use cadmpeg_ir::test_support::pmi::{length, named};
use std::num::NonZeroU32;

fn annotation(id: &str, definition: PmiDefinition) -> PmiAnnotation {
    PmiAnnotation::new(
        PmiId::mint(format!("test:model:pmi#{id}")).expect("valid identity"),
        Vec::new(),
        definition,
    )
}

fn pmi_findings(ir: &CadIr) -> usize {
    validate_neutral(ir)
        .expect("validate the neutral model")
        .findings
        .iter()
        .filter(|finding| finding.check == Check::Pmi)
        .count()
}

#[test]
fn datum_system_references_resolve_with_precedence() {
    let mut ir = CadIr::empty();
    let mut datum = annotation(
        "datum-a",
        PmiDefinition::Datum {
            identification: cadmpeg_core::text::NonBlankString::new("A"),
        },
    );
    datum.targets = vec![PmiTarget::unresolved(
        cadmpeg_ir::codec_id!("step"),
        cadmpeg_core::text::NonBlankString::new("#10").expect("nonempty source identity"),
    )
    .into()];
    let datum_id = datum.id.clone();
    ir.model.pmi.push(datum);
    ir.model.pmi.push(annotation(
        "system",
        PmiDefinition::DatumSystem {
            references: vec![DatumReference {
                datum: datum_id,
                precedence: NonZeroU32::MIN,
                modifiers: Vec::new(),
            }],
        },
    ));
    ir.finalize();
    assert_eq!(pmi_findings(&ir), 0);
}

#[test]
fn a_literal_nominal_whose_quantity_disagrees_with_its_kind_is_a_finding() {
    let angle = PmiValue::new(1.0, PmiQuantity::Angle).expect("finite angle");
    let mut size = PmiDimension::new(PmiDimensionKind::Size);
    size.nominal = Some(Dimension::Literal(angle));
    assert!(size.nominal_disagrees_with_kind());
    let mut other = PmiDimension::new(PmiDimensionKind::Native(named("ratio")));
    other.nominal = Some(Dimension::Literal(
        PmiValue::new(0.5, PmiQuantity::Ratio).expect("finite ratio"),
    ));
    assert!(!other.nominal_disagrees_with_kind());
    assert_eq!(other.quantity(), Some(PmiQuantity::Ratio));

    let mut ir = CadIr::empty();
    ir.model
        .pmi
        .push(annotation("size", PmiDefinition::Dimension(size)));
    ir.model
        .pmi
        .push(annotation("other", PmiDefinition::Dimension(other)));
    ir.finalize();
    assert_eq!(pmi_findings(&ir), 1);
}

#[test]
fn composite_tolerance_requires_a_matching_parent_and_no_cycle() {
    let make = |id: &str, characteristic, parent: Option<PmiId>| {
        annotation(
            id,
            PmiDefinition::GeometricTolerance {
                tolerance: characteristic,
                magnitude: Some(PmiMagnitude::new(length(0.1)).unwrap()),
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
    let upper = make("upper", GeometricToleranceKind::Flatness, None);
    let lower = make(
        "lower",
        GeometricToleranceKind::Flatness,
        Some(upper.id.clone()),
    );
    let wire = json::to_value(&lower.definition).unwrap();
    assert_eq!(
        json::from_value::<PmiDefinition>(wire).unwrap(),
        lower.definition
    );
    let mut ir = CadIr::empty();
    ir.model.pmi = vec![upper, lower];
    assert_eq!(pmi_findings(&ir), 0);

    let PmiDefinition::GeometricTolerance { tolerance, .. } = &mut ir.model.pmi[1].definition
    else {
        panic!("unexpected branch")
    };
    *tolerance = GeometricToleranceKind::Position;
    assert_eq!(pmi_findings(&ir), 1);

    let lower_id = ir.model.pmi[1].id.clone();
    let PmiDefinition::GeometricTolerance { composite_of, .. } = &mut ir.model.pmi[0].definition
    else {
        panic!("unexpected branch")
    };
    *composite_of = Some(lower_id);
    let PmiDefinition::GeometricTolerance { tolerance, .. } = &mut ir.model.pmi[1].definition
    else {
        panic!("unexpected branch")
    };
    *tolerance = GeometricToleranceKind::Flatness;
    assert_eq!(pmi_findings(&ir), 2);

    let PmiDefinition::GeometricTolerance { composite_of, .. } = &mut ir.model.pmi[1].definition
    else {
        panic!("unexpected branch")
    };
    *composite_of = Some(PmiId::mint("test:model:pmi#missing").unwrap());
    assert_eq!(pmi_findings(&ir), 1);
}

#[test]
fn curve_target_resolves_against_the_curve_arena() {
    let mut ir = cadmpeg_ir::examples::unit_cube().expect("valid unit cube fixture");
    let curve = ir.geometry.curves[0].id.clone();
    let mut dimension = PmiDimension::new(PmiDimensionKind::Size);
    dimension.nominal = Some(Dimension::Literal(length(1.0)));
    let mut value = annotation("curve-target", PmiDefinition::Dimension(dimension));
    value.targets = vec![PmiTarget::Curve { curve }.into()];
    ir.model.pmi.push(value);
    ir.finalize();
    assert_eq!(pmi_findings(&ir), 0);
}

#[test]
fn unresolved_semantic_reference_is_invalid() {
    let mut ir = CadIr::empty();
    ir.model.pmi.push(annotation(
        "graphic",
        PmiDefinition::Presentation(Presentation::new(
            None,
            None,
            vec![PmiId::mint("test:model:pmi#missing").expect("valid identity")],
        )),
    ));
    assert!(pmi_findings(&ir) > 0);
}

#[test]
fn datum_references_are_type_checked() {
    let mut ir = CadIr::empty();
    let mut dimension = PmiDimension::new(PmiDimensionKind::Size);
    dimension.nominal = Some(Dimension::Literal(length(1.0)));
    let dimension = annotation("dimension", PmiDefinition::Dimension(dimension));
    let dimension_id = dimension.id.clone();
    ir.model.pmi.push(dimension);
    ir.model.pmi.push(annotation(
        "system",
        PmiDefinition::DatumSystem {
            references: vec![DatumReference {
                datum: dimension_id.clone(),
                precedence: NonZeroU32::MIN,
                modifiers: Vec::new(),
            }],
        },
    ));
    ir.model.pmi.push(annotation(
        "tolerance",
        PmiDefinition::GeometricTolerance {
            tolerance: GeometricToleranceKind::Position,
            magnitude: Some(PmiMagnitude::new(length(0.1)).expect("nonnegative magnitude")),
            defined_unit: None,
            defined_area_unit: None,
            defined_area_second_unit: None,
            datum_system: Some(dimension_id),
            modifiers: Vec::new(),
            displacement: None,
            maximum_upper: None,
            composite_of: None,
            zones: Vec::new(),
        },
    ));
    assert!(pmi_findings(&ir) >= 2);
}
