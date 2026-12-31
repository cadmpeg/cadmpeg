// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::test_support::test_owned::{owned_spec, owned_test_file, OwnedTestEntity};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::parameter::{Deviations, Tolerance};
use cadmpeg_ir::pmi::{PmiDefinition, PmiDimensionKind, PmiQuantity, PmiValue, PresentationForm};
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::CadIr;

fn read(bytes: &[u8]) -> cadmpeg_ir::codec::DecodeResult {
    IgesCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("IGES decode")
}

fn write(ir: &CadIr, version: IgesVersion) -> (Vec<u8>, Vec<cadmpeg_ir::report::loss::LossNote>) {
    let plan = IgesCodec
        .plan(
            EncodeInput::new(ir, None)
                .with_target(TargetRequest::Explicit(version.descriptor().id.as_str())),
        )
        .expect("IGES plan");
    let losses = plan.report().losses.clone();
    let mut bytes = Vec::new();
    plan.write_to(&mut bytes).expect("IGES write");
    (bytes, losses)
}

fn semantic(ir: &CadIr) -> &cadmpeg_ir::pmi::PmiDimension {
    ir.model
        .pmi
        .iter()
        .find_map(|a| match &a.definition {
            PmiDefinition::Dimension(d) => Some(d),
            _ => None,
        })
        .expect("one semantic dimension")
}

fn display(ir: &CadIr) -> &cadmpeg_ir::pmi::Presentation {
    ir.model
        .pmi
        .iter()
        .find_map(|a| match &a.definition {
            PmiDefinition::Presentation(p)
                if matches!(p.form, Some(PresentationForm::Dimension(_))) =>
            {
                Some(p)
            }
            _ => None,
        })
        .expect("one line display")
}

fn note_text(ir: &CadIr) -> &str {
    ir.model
        .pmi
        .iter()
        .find_map(|a| match &a.definition {
            PmiDefinition::Presentation(p) if matches!(p.form, Some(PresentationForm::Note)) => {
                p.text.as_deref()
            }
            _ => None,
        })
        .expect("one note")
}

fn dimension_input(kind: u32) -> Vec<u8> {
    let mut entities = vec![
        OwnedTestEntity::new(
            212,
            0,
            "NOTE",
            "00010100",
            "212,1,5,12,2.5,18,1.2,0.3,0,0,10,6,0,5H10.00;",
        ),
        OwnedTestEntity::new(214, 2, "LEAD1", "00010100", "214,1,2,1,0,0,0,5,5;"),
        OwnedTestEntity::new(214, 2, "LEAD2", "00010100", "214,1,2,1,0,10,0,15,5;"),
        OwnedTestEntity::new(106, 40, "WIT1", "00010100", "106,1,3,0,0,-1,0,0,0,5;"),
        OwnedTestEntity::new(106, 40, "WIT2", "00010100", "106,1,3,0,10,-1,10,0,10,5;"),
    ];
    let params = match kind {
        202 => "202,1,7,9,5,-5,5,3,5,0,2,13,15;",
        206 => "206,1,3,5,5,0,0,2,13,15;",
        216 => "216,1,3,5,7,9,0,2,13,15;",
        218 => "218,1,3,0,2,13,15;",
        222 => "222,1,3,10,0,0,2,13,15;",
        other => panic!("no input for Type {other}"),
    };
    entities.push(OwnedTestEntity::new(
        i64::from(kind),
        0,
        "DIM",
        "00000100",
        params,
    ));
    entities.push(OwnedTestEntity::new(
        406,
        28,
        "UNIT",
        "00010000",
        format!("406,6,0,{},1,1H ,0,2;", if kind == 202 { 100 } else { 2 }),
    ));
    entities.push(OwnedTestEntity::new(
        406,
        29,
        "TOL",
        "00010000",
        "406,8,0,2,2,0.2,-0.1,0,0,2;",
    ));
    owned_test_file(&entities)
}

#[test]
fn annotation_writer_round_trips_five_dimension_types_in_each_target_version() {
    for (kind, expected_kind) in [
        (202, PmiDimensionKind::Angular),
        (206, PmiDimensionKind::Diameter),
        (216, PmiDimensionKind::Linear),
        (218, PmiDimensionKind::Ordinate),
        (222, PmiDimensionKind::Radius),
    ] {
        let source = read(&dimension_input(kind));
        assert_eq!(semantic(source.ir()).dimension, expected_kind);
        for version in IgesVersion::ALL {
            let (bytes, losses) = write(source.ir(), version);
            assert!(
                !losses
                    .iter()
                    .any(|loss| loss.code == IgesLossCode::WriterDimensionOmitted.kind()),
                "{kind} {version:?}: {losses:#?}"
            );
            let result = read(&bytes);
            let before = semantic(source.ir());
            let after = semantic(result.ir());
            assert_eq!(after.dimension, expected_kind);
            let before_value = before.literal_nominal().unwrap();
            let after_value = after.literal_nominal().unwrap();
            assert_eq!(after_value.quantity, before_value.quantity);
            assert!((after_value.value.get() - before_value.value.get()).abs() < 1.0e-12);
            if matches!(version, IgesVersion::V4_0 | IgesVersion::V5_0) {
                assert_eq!(after.tolerance, None);
                assert!(losses
                    .iter()
                    .any(|loss| loss.code
                        == IgesLossCode::WriterAnnotationFieldNotRepresented.kind()));
            } else {
                assert_eq!(after.tolerance, before.tolerance);
                assert_eq!(display(result.ir()).form, display(source.ir()).form);
            }
            assert_eq!(note_text(result.ir()), "10.00");
            let before_leaders = source
                .ir()
                .model
                .pmi
                .iter()
                .filter_map(|a| match &a.definition {
                    PmiDefinition::Presentation(p)
                        if matches!(p.form, Some(PresentationForm::Leader { .. })) =>
                    {
                        Some(p.form.clone())
                    }
                    _ => None,
                })
                .collect::<Vec<_>>();
            let after_leaders = result
                .ir()
                .model
                .pmi
                .iter()
                .filter_map(|a| match &a.definition {
                    PmiDefinition::Presentation(p)
                        if matches!(p.form, Some(PresentationForm::Leader { .. })) =>
                    {
                        Some(p.form.clone())
                    }
                    _ => None,
                })
                .collect::<Vec<_>>();
            for leader in before_leaders {
                assert!(after_leaders.contains(&leader));
            }
        }
    }
}

#[test]
fn annotation_writer_uses_edited_nominal_and_tolerance_in_file_units() {
    let decoded = read(&dimension_input(202));
    let mut ir = decoded.ir().clone();
    for a in &mut ir.model.pmi {
        if let PmiDefinition::Dimension(d) = &mut a.definition {
            d.nominal = Some(Dimension::Literal(
                PmiValue::new(std::f64::consts::FRAC_PI_2, PmiQuantity::Angle).unwrap(),
            ));
            d.tolerance = Some(Tolerance::Deviations(Deviations {
                lower: FiniteReal::new(-0.01).unwrap(),
                upper: FiniteReal::new(0.02).unwrap(),
            }));
            a.name = Some("ANGLE".into());
        }
    }
    let (bytes, losses) = write(&ir, IgesVersion::V5_3);
    assert!(!losses
        .iter()
        .any(|loss| loss.code == IgesLossCode::WriterDimensionOmitted.kind()));
    let result = read(&bytes);
    assert_eq!(note_text(result.ir()), "90.00");
    let value = semantic(result.ir()).literal_nominal().unwrap();
    assert!((value.value.get() - std::f64::consts::FRAC_PI_2).abs() < 1.0e-12);
    let Some(Tolerance::Deviations(after)) = &semantic(result.ir()).tolerance else {
        panic!("deviations")
    };
    assert!((after.lower.get() + 0.01).abs() < 1.0e-12);
    assert!((after.upper.get() - 0.02).abs() < 1.0e-12);
    assert!(result
        .ir()
        .model
        .pmi
        .iter()
        .any(|a| matches!(a.definition, PmiDefinition::Dimension(_))
            && a.name.as_deref() == Some("ANGLE")));
}

#[test]
fn annotation_writer_round_trips_note_metrics_literal_pointer_text_and_latin1() {
    for text in ["@R0@,semi;colon", "café ± ø"] {
        let source = read(&owned_spec(
            "NOTE@00000100 212,1,4,12,2.5,18,1.2,0.3,2,1,10,6,0,4Htext;",
        ));
        let mut ir = source.ir().clone();
        let note = ir
            .model
            .pmi
            .iter_mut()
            .find(|a| matches!(a.definition, PmiDefinition::Presentation(_)))
            .unwrap();
        if let PmiDefinition::Presentation(p) = &mut note.definition {
            p.text = Some(text.into());
        }
        let note = note.clone();
        for version in IgesVersion::ALL {
            let (bytes, losses) = write(&ir, version);
            if !text.is_ascii() && matches!(version, IgesVersion::V4_0 | IgesVersion::V5_0) {
                assert!(losses.iter().any(
                    |loss| loss.code == IgesLossCode::WriterAnnotationTextNotRepresented.kind()
                ));
                continue;
            }
            let result = read(&bytes);
            assert_eq!(note_text(result.ir()), text);
            let a = result
                .ir()
                .model
                .pmi
                .iter()
                .find(|a| matches!(a.definition, PmiDefinition::Presentation(_)))
                .unwrap();
            let PmiDefinition::Presentation(after) = &a.definition else {
                panic!("a presentation")
            };
            let PmiDefinition::Presentation(before) = &note.definition else {
                panic!("a presentation")
            };
            assert_eq!(after.placement, before.placement);
            assert_eq!(
                after.text_style.as_ref().unwrap().height,
                before.text_style.as_ref().unwrap().height
            );
            for key in [
                "iges:box_width",
                "iges:slant_angle",
                "iges:mirror_flag",
                "iges:vertical_text",
            ] {
                assert_eq!(
                    a.native_options
                        .iter()
                        .find(|(k, _)| k.as_str() == key)
                        .map(|(_, v)| v),
                    note.native_options
                        .iter()
                        .find(|(k, _)| k.as_str() == key)
                        .map(|(_, v)| v)
                );
            }
        }
    }
}

#[test]
fn annotation_writer_writes_basic_property_and_reports_missing_display_and_text_encoding() {
    let decoded = read(&dimension_input(216));
    let mut ir = decoded.ir().clone();
    for a in &mut ir.model.pmi {
        if let PmiDefinition::Dimension(d) = &mut a.definition {
            d.tolerance = Some(Tolerance::Basic);
        }
    }
    let (bytes, losses) = write(&ir, IgesVersion::V5_3);
    assert!(!losses
        .iter()
        .any(|loss| loss.code == IgesLossCode::WriterDimensionOmitted.kind()));
    assert_eq!(
        semantic(read(&bytes).ir()).tolerance,
        Some(Tolerance::Basic)
    );
    ir.model.pmi.retain(|a|!matches!(&a.definition,PmiDefinition::Presentation(p) if matches!(p.form,Some(PresentationForm::Dimension(_)))));
    let (_, losses) = write(&ir, IgesVersion::V5_3);
    assert!(losses
        .iter()
        .any(|loss| loss.code == IgesLossCode::WriterDimensionOmitted.kind()));
    for a in &mut ir.model.pmi {
        if let PmiDefinition::Presentation(p) = &mut a.definition {
            if p.text.is_some() {
                p.text = Some("⌀".into());
            }
        }
    }
    let (bytes, losses) = write(&ir, IgesVersion::V5_3);
    assert!(losses
        .iter()
        .any(|loss| loss.code == IgesLossCode::WriterAnnotationTextNotRepresented.kind()));
    assert!(!read(&bytes)
        .ir()
        .model
        .pmi
        .iter()
        .any(|a| matches!(&a.definition,PmiDefinition::Presentation(p) if p.text.is_some())));
}

#[test]
fn annotation_writer_reports_unit_overflow_and_edited_witness_geometry() {
    let source = read(&dimension_input(202));
    let mut ir = source.ir().clone();
    for a in &mut ir.model.pmi {
        if let PmiDefinition::Dimension(d) = &mut a.definition {
            d.nominal = Some(Dimension::Literal(
                PmiValue::new(f64::MAX, PmiQuantity::Angle).unwrap(),
            ));
        }
    }
    let (_, losses) = write(&ir, IgesVersion::V5_3);
    assert!(losses
        .iter()
        .any(|loss| loss.code == IgesLossCode::WriterDimensionOmitted.kind()));
    let source = read(&dimension_input(216));
    let mut ir = source.ir().clone();
    for a in &mut ir.model.pmi {
        if let PmiDefinition::Presentation(p) = &mut a.definition {
            if matches!(p.form, Some(PresentationForm::Dimension(_))) {
                p.curves.push(p.curves[0].clone());
            }
        }
    }
    let (_, losses) = write(&ir, IgesVersion::V5_3);
    assert!(losses
        .iter()
        .any(|loss| loss.code == IgesLossCode::WriterDimensionOmitted.kind()));
}

#[test]
fn annotation_writer_reports_unsupported_kind_and_conflicting_neutral_points() {
    let decoded = read(&dimension_input(216));
    let mut ir = decoded.ir().clone();
    for a in &mut ir.model.pmi {
        if let PmiDefinition::Dimension(d) = &mut a.definition {
            d.dimension = PmiDimensionKind::Extent;
        }
    }
    let (_, losses) = write(&ir, IgesVersion::V5_3);
    assert!(losses
        .iter()
        .any(|loss| loss.code == IgesLossCode::WriterDimensionOmitted.kind()));
    let mut ir = decoded.ir().clone();
    for a in &mut ir.model.pmi {
        if let PmiDefinition::Presentation(p) = &mut a.definition {
            if let Some(PresentationForm::Dimension(display)) = &mut p.form {
                display.line_at =
                    Some(cadmpeg_ir::scalar::FiniteVector::new([100.0, 100.0]).unwrap());
            }
        }
    }
    let (_, losses) = write(&ir, IgesVersion::V5_3);
    assert!(losses
        .iter()
        .any(|loss| loss.code == IgesLossCode::WriterDimensionOmitted.kind()));
}

#[test]
fn annotation_writer_writes_each_line_of_a_note_below_the_one_before() {
    let source = read(&owned_spec(
        "NOTE@00000100 212,1,4,12,2,1,,0,0,0,10,6,0,4Htext;",
    ));
    let mut ir = source.ir().clone();
    let note = &mut ir.model.pmi[0];
    if let PmiDefinition::Presentation(p) = &mut note.definition {
        p.text = Some("first\n\nthird".into());
    }
    let (bytes, losses) = write(&ir, IgesVersion::V5_3);
    assert!(losses
        .iter()
        .any(|loss| loss.code == IgesLossCode::WriterAnnotationFieldNotRepresented.kind()));
    let result = read(&bytes);
    let lines = result
        .ir()
        .model
        .pmi
        .iter()
        .filter_map(|annotation| match &annotation.definition {
            PmiDefinition::Presentation(p) => match &p.placement {
                Some(cadmpeg_ir::pmi::Placement::Plane { at: Some(at), .. }) => {
                    Some((p.text.clone().unwrap(), at.get()))
                }
                other => panic!("placement: {other:?}"),
            },
            _ => None,
        })
        .collect::<Vec<_>>();
    // Lines of a height of 2 lie 3 apart, and the empty one takes its place.
    assert_eq!(
        lines,
        [
            ("first".to_owned(), [10.0, 6.0]),
            ("third".to_owned(), [10.0, 0.0])
        ]
    );
}
