// SPDX-License-Identifier: Apache-2.0
//! Comparisons add measured and source representation error bounds.

use super::{point_disagreement, scalar_disagreement, Reading};
use cadmpeg_ir::math::Point3;

#[test]
fn scalar_comparison_uses_numeric_and_model_errors_on_both_sides() {
    let reading = Reading {
        value: 100.0,
        numeric_error: 0.125,
        model_uncertainty: 0.125,
    };
    for declared in [99.75, 100.0, 100.25] {
        assert!(scalar_disagreement("volume", declared, reading, "mm3", 0.0)
            .expect("finite allowance")
            .is_none());
    }
    for declared in [99.5, 100.5] {
        assert!(scalar_disagreement("volume", declared, reading, "mm3", 0.0)
            .expect("finite allowance")
            .is_some());
    }
}

#[test]
fn source_error_extends_scalar_and_centroid_allowances() {
    let scalar = Reading {
        value: 100.0,
        numeric_error: 0.125,
        model_uncertainty: 0.125,
    };
    assert!(scalar_disagreement("volume", 100.75, scalar, "mm3", 0.5)
        .expect("finite allowance")
        .is_none());
    assert!(scalar_disagreement("volume", 100.751, scalar, "mm3", 0.5)
        .expect("finite allowance")
        .is_some());

    let point = Reading {
        value: Point3::new(0.0, 0.0, 0.0),
        numeric_error: 0.125,
        model_uncertainty: 0.125,
    };
    assert!(
        point_disagreement("centroid", Point3::new(0.75, 0.0, 0.0), point, 0.5)
            .expect("finite allowance")
            .is_none()
    );
    assert!(
        point_disagreement("centroid", Point3::new(0.751, 0.0, 0.0), point, 0.5)
            .expect("finite allowance")
            .is_some()
    );
}

#[test]
fn centroid_comparison_uses_euclidean_distance() {
    let reading = Reading {
        value: Point3::new(0.0, 0.0, 0.0),
        numeric_error: 0.125,
        model_uncertainty: 0.125,
    };
    assert!(
        point_disagreement("centroid", Point3::new(0.25, 0.0, 0.0), reading, 0.0)
            .expect("finite allowance")
            .is_none()
    );
    assert!(
        point_disagreement("centroid", Point3::new(0.25, 0.25, 0.0), reading, 0.0)
            .expect("finite allowance")
            .is_some()
    );
}

#[test]
fn overflowed_error_allowance_warns_as_unavailable() {
    let scalar = Reading {
        value: 100.0,
        numeric_error: f64::MAX,
        model_uncertainty: f64::MAX,
    };
    let scalar_gap = scalar_disagreement("volume", 100.0, scalar, "mm3", f64::MAX)
        .expect_err("overflowed scalar allowance");
    assert_eq!(scalar_gap.code, "declared.aggregate-unavailable");

    let point = Reading {
        value: Point3::new(0.0, 0.0, 0.0),
        numeric_error: f64::MAX,
        model_uncertainty: f64::MAX,
    };
    let point_gap = point_disagreement("centroid", Point3::new(0.0, 0.0, 0.0), point, f64::MAX)
        .expect_err("overflowed centroid allowance");
    assert_eq!(point_gap.code, "declared.aggregate-unavailable");
}

#[test]
fn a_definition_with_a_missing_body_reports_target_unresolved() {
    use cadmpeg_ir::declared_measures::{DeclaredMeasure, DeclaredQuantity, DeclaredTarget};
    use cadmpeg_ir::ids::{BodyId, DeclaredMeasureId, ProductDefinitionId};
    use cadmpeg_ir::products::{ProductDefinition, Storage};
    use cadmpeg_ir::scalar::FiniteReal;

    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let existing = ir.geometry.bodies[0].id.clone();
    let missing = BodyId::mint("test:geometry:body#missing").unwrap();
    let def_id = ProductDefinitionId::mint("test:model:product#part").unwrap();
    let mut def = ProductDefinition::new(def_id.clone(), Storage::Embedded);
    def.bodies.push(existing);
    def.bodies.push(missing);

    ir.model.product_definitions.push(def);
    let records = cadmpeg_ir::index::records::TopologyRecords::new(&ir.geometry);
    let ids = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
    let measure = DeclaredMeasure::new(
        DeclaredMeasureId::mint("test:model:declared_measure#m1").unwrap(),
        DeclaredTarget::Definition {
            definition: def_id.clone(),
        },
        DeclaredQuantity::Volume {
            value: FiniteReal::new(1.0).unwrap(),
        },
    );
    let err = super::resolve_member(&ir, &records, &ids, &measure)
        .expect_err("missing body must be unresolved");
    assert_eq!(err.code, "declared.target-unresolved");
}

#[test]
fn occurrence_swap_reports_signed_deltas_and_aggregate_alone_is_incomparable() {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    use cadmpeg_ir::declared_measures::{
        CountSubject, DeclaredMeasure, DeclaredQuantity, DeclaredTarget, MeasureBasis,
    };
    use cadmpeg_ir::ids::{DeclaredMeasureId, OccurrenceId, ProductDefinitionId};
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::products::{Occurrence, ProductDefinition, ProductDefinitionKind, Storage};
    use cadmpeg_ir::scalar::{FinitePoint3, FiniteReal, FiniteVector3};
    use cadmpeg_ir::transform::Transform;

    let translate = |x: f64, y: f64, z: f64| {
        Transform::identity().with_translation(FiniteVector3::new(Vector3::new(x, y, z)).unwrap())
    };

    let build = |x1: f64, x2: f64, reverse: bool, include_per_path: bool| {
        let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
        let body = ir.geometry.bodies[0].id.clone();
        // Shift the 10x10x10 example cube [0,10]^3 so its local centroid is at the origin (0,0,0).
        ir.geometry.bodies[0].transform = Some(translate(-5.0, -5.0, -5.0));
        let root_id = ProductDefinitionId::mint("test:model:product#root").unwrap();
        let part_id = ProductDefinitionId::mint("test:model:product#part").unwrap();
        let occ1_id = OccurrenceId::mint("test:model:occurrence#1").unwrap();
        let occ2_id = OccurrenceId::mint("test:model:occurrence#2").unwrap();

        let mut root =
            ProductDefinition::root(root_id.clone(), cadmpeg_ir::ExternalDocument::default());
        root.kind = Some(ProductDefinitionKind::Assembly);
        root.occurrences = if reverse {
            vec![occ2_id.clone(), occ1_id.clone()]
        } else {
            vec![occ1_id.clone(), occ2_id.clone()]
        };
        let mut part = ProductDefinition::new(part_id.clone(), Storage::Embedded);
        part.kind = Some(ProductDefinitionKind::Part);
        part.bodies.push(body);

        let occ1 = Occurrence::new(
            occ1_id.clone(),
            part_id.clone(),
            Some(translate(x1, 0.0, 0.0)),
        );
        let occ2 = Occurrence::new(
            occ2_id.clone(),
            part_id.clone(),
            Some(translate(x2, 0.0, 0.0)),
        );

        ir.model.product_definitions = vec![root, part];
        ir.model.occurrences = if reverse {
            vec![occ2, occ1]
        } else {
            vec![occ1, occ2]
        };

        // Declare root child count = 2 and root mean X = 50 mm.
        let mut measures = vec![
            DeclaredMeasure::new(
                DeclaredMeasureId::mint("test:model:declared_measure#children").unwrap(),
                DeclaredTarget::Definition {
                    definition: root_id.clone(),
                },
                DeclaredQuantity::Count {
                    subject: CountSubject::Children,
                    value: 2,
                },
            )
            .with_basis(MeasureBasis::Validation),
            DeclaredMeasure::new(
                DeclaredMeasureId::mint("test:model:declared_measure#root_centroid").unwrap(),
                DeclaredTarget::Definition {
                    definition: root_id,
                },
                DeclaredQuantity::SolidCentroid {
                    value: FinitePoint3::new(Point3::new(50.0, 0.0, 0.0)).unwrap(),
                },
            )
            .with_basis(MeasureBasis::Validation),
        ];
        if include_per_path {
            measures.push(
                DeclaredMeasure::new(
                    DeclaredMeasureId::mint("test:model:declared_measure#occ1").unwrap(),
                    DeclaredTarget::Occurrence {
                        occurrence: occ1_id,
                    },
                    DeclaredQuantity::SolidCentroid {
                        value: FinitePoint3::new(Point3::new(20.0, 0.0, 0.0)).unwrap(),
                    },
                )
                .with_basis(MeasureBasis::Validation)
                .with_precision(cadmpeg_ir::scalar::NonNegativeReal::new(1e-6).unwrap()),
            );
            measures.push(
                DeclaredMeasure::new(
                    DeclaredMeasureId::mint("test:model:declared_measure#occ2").unwrap(),
                    DeclaredTarget::Occurrence {
                        occurrence: occ2_id,
                    },
                    DeclaredQuantity::SolidCentroid {
                        value: FinitePoint3::new(Point3::new(80.0, 0.0, 0.0)).unwrap(),
                    },
                )
                .with_basis(MeasureBasis::Validation)
                .with_precision(cadmpeg_ir::scalar::NonNegativeReal::new(1e-6).unwrap()),
            );
        }
        let _ = FiniteReal::new(1.0);
        if reverse {
            measures.reverse();
        }
        ir.model.declared_measures = measures;
        ir
    };

    let run = |ir: &cadmpeg_ir::CadIr| {
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let ctx = DecodeContext::for_loaded_input(&arena, &policy, 0).expect("context");
        let results =
            super::compare_declared(&ctx, ir, crate::MeasureOptions::default()).expect("compare");
        ctx.finish_session().expect("session");
        results
    };

    // Unswapped and reordered records both match per-occurrence placements.
    for reverse in [false, true] {
        let res = run(&build(20.0, 80.0, reverse, true));
        for id in [
            "test:model:declared_measure#occ1",
            "test:model:declared_measure#occ2",
            "test:model:declared_measure#children",
        ] {
            let entry = res.iter().find(|c| c.source_property == id).unwrap();
            assert_eq!(entry.result, super::ComparisonResult::Matched, "{entry:?}");
        }
    }

    // Swapped placements produce signed differences +60 and -60 mm on occ1 and occ2.
    let swapped = run(&build(80.0, 20.0, false, true));
    let occ1 = swapped
        .iter()
        .find(|c| c.source_property == "test:model:declared_measure#occ1")
        .unwrap();
    let occ2 = swapped
        .iter()
        .find(|c| c.source_property == "test:model:declared_measure#occ2")
        .unwrap();
    assert_eq!(occ1.result, super::ComparisonResult::Mismatched);
    assert_eq!(occ2.result, super::ComparisonResult::Mismatched);
    assert_eq!(occ1.severity, Some(cadmpeg_ir::report::Severity::Error));
    assert_eq!(occ2.severity, Some(cadmpeg_ir::report::Severity::Error));
    match occ1.signed_delta {
        Some(super::SignedDelta::Vector([dx, dy, dz])) => {
            assert!((dx - 60.0).abs() < 1e-6 && dy.abs() < 1e-6 && dz.abs() < 1e-6);
        }
        ref other => panic!("expected signed delta +60 mm, got {other:?}"),
    }
    match occ2.signed_delta {
        Some(super::SignedDelta::Vector([dx, dy, dz])) => {
            assert!((dx + 60.0).abs() < 1e-6 && dy.abs() < 1e-6 && dz.abs() < 1e-6);
        }
        ref other => panic!("expected signed delta -60 mm, got {other:?}"),
    }

    // A marked scope leaves the placements of its occurrences open (CADIR v11
    // §5.11), so they differ from no declared value.
    let mut open = build(80.0, 20.0, false, true);
    let root = open.model.product_definitions[0].id.clone();
    open.scope_entry(&root).unstated = Some(cadmpeg_ir::topology::Unstated::Members);
    let res = run(&open);
    for id in [
        "test:model:declared_measure#occ1",
        "test:model:declared_measure#occ2",
    ] {
        let entry = res.iter().find(|c| c.source_property == id).unwrap();
        assert_eq!(entry.result, super::ComparisonResult::Incomparable);
        assert_eq!(entry.gap_code, Some("declared.per-path-unavailable"));
    }

    // Without per-path data, aggregate-only assembly marks per-path comparison unavailable.
    let aggregate_only = run(&build(80.0, 20.0, false, false));
    assert!(aggregate_only.iter().any(|c| {
        c.result == super::ComparisonResult::Incomparable
            && c.gap_code == Some("declared.per-path-unavailable")
    }));
}

#[test]
fn count_mismatch_severities_and_result_classifications() {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    use cadmpeg_ir::declared_measures::{
        CountSubject, DeclaredMeasure, DeclaredQuantity, DeclaredTarget, MeasureBasis,
    };
    use cadmpeg_ir::ids::{DeclaredMeasureId, ProductDefinitionId};
    use cadmpeg_ir::products::{ProductDefinition, ProductDefinitionKind, Storage};
    use cadmpeg_ir::report::Severity;

    let mut ir = cadmpeg_ir::CadIr::empty();
    let def_id = ProductDefinitionId::mint("test:model:product#asm").unwrap();
    let mut def = ProductDefinition::new(def_id.clone(), Storage::Embedded);
    def.kind = Some(ProductDefinitionKind::Assembly);
    ir.model.product_definitions.push(def);

    let add = |ir: &mut cadmpeg_ir::CadIr, name: &str, subject: CountSubject, value: u64| {
        ir.model.declared_measures.push(
            DeclaredMeasure::new(
                DeclaredMeasureId::mint(format!("test:model:declared_measure#{name}")).unwrap(),
                DeclaredTarget::Definition {
                    definition: def_id.clone(),
                },
                DeclaredQuantity::Count { subject, value },
            )
            .with_basis(MeasureBasis::Validation),
        );
    };
    add(&mut ir, "children", CountSubject::Children, 3);
    add(&mut ir, "annotations", CountSubject::Annotations, 2);
    add(&mut ir, "views", CountSubject::Views, 5);
    add(&mut ir, "datums", CountSubject::Datums, 1);
    add(&mut ir, "datum_targets", CountSubject::DatumTargets, 4);
    add(&mut ir, "attributes", CountSubject::Attributes, 2);
    add(&mut ir, "plies", CountSubject::Plies, 6);

    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let ctx = DecodeContext::for_loaded_input(&arena, &policy, 0).expect("context");
    let results =
        super::compare_declared(&ctx, &ir, crate::MeasureOptions::default()).expect("compare");
    ctx.finish_session().expect("session");

    let by = |name: &str| {
        let key = format!("test:model:declared_measure#{name}");
        results.iter().find(|c| c.source_property == key).unwrap()
    };

    let children = by("children");
    assert_eq!(children.result, super::ComparisonResult::Mismatched);
    assert_eq!(children.severity, Some(Severity::Error));
    assert!(children
        .message
        .as_deref()
        .is_some_and(|m| m.contains("test:model:product#asm")
            && m.contains('3')
            && m.contains('0')));

    for warn_name in [
        "annotations",
        "views",
        "datums",
        "datum_targets",
        "attributes",
    ] {
        let entry = by(warn_name);
        assert_eq!(
            entry.result,
            super::ComparisonResult::Mismatched,
            "{warn_name}"
        );
        assert_eq!(entry.severity, Some(Severity::Warning), "{warn_name}");
    }

    let plies = by("plies");
    assert_eq!(plies.result, super::ComparisonResult::Incomparable);
    assert_eq!(plies.gap_code, Some("declared.subject-unavailable"));
    assert_eq!(plies.severity, Some(Severity::Warning));
}
