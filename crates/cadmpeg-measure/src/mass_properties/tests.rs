// SPDX-License-Identifier: Apache-2.0
//! Independent numeric controls for #5572: units, frame/reference separation,
//! stale assertions, equal-label material owner swaps, and directional thermal
//! expansion with environment applicability intervals.

use std::f64::consts::FRAC_PI_2;

use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::physics::material_data::MaterialConditions;
use cadmpeg_ir::physics::PhysicsTarget;
use cadmpeg_ir::scalar::PositiveReal;

use super::{
    celsius_to_kelvin, compare_mass_assertion, evaluate_thermal_expansion, rotation_z,
    ComputedMassProperties, InertiaReference, InertiaUnit, LengthUnit, MassPropertyAssertion,
    MassPropertyOutcome, MassPropertyValue, MassUnit, PropertyBasis, SymmetricTensor3,
    ThermalExpansionInput, ThermalExpansionOutcome, VolumeUnit, IDENTITY_FRAME,
};

fn def_target(key: &str) -> PhysicsTarget {
    PhysicsTarget::Definition {
        definition: ProductDefinitionId::mint(format!("test:model:product_definition#{key}"))
            .expect("valid id"),
    }
}

fn block_a(density_kg_per_m3: f64) -> ComputedMassProperties {
    ComputedMassProperties::for_box(
        def_target("A"),
        [100.0, 20.0, 10.0],
        [50.0, 10.0, 5.0],
        density_kg_per_m3,
    )
}

#[test]
fn independent_numeric_control_block_and_unit_normalization() {
    let computed = block_a(7800.0);
    assert!((computed.volume_mm3 - 20_000.0).abs() < 1.0e-9);
    assert!((computed.mass_kg - 0.156).abs() < 1.0e-12);
    assert_eq!(computed.centroid_mm, [50.0, 10.0, 5.0]);
    let [ixx, iyy, izz] = computed.centroidal_inertia_kg_mm2.diagonal_entries();
    assert!((ixx - 6.5).abs() < 1.0e-12);
    assert!((iyy - 131.3).abs() < 1.0e-12);
    assert!((izz - 135.2).abs() < 1.0e-12);

    // Compare values supplied in metres and kg.m^2 after unit normalization.
    let vol_m3 = MassPropertyAssertion {
        id: "vol-m3".to_owned(),
        owner: def_target("A"),
        source: Some("external-metres".to_owned()),
        basis: PropertyBasis::Specified,
        value: MassPropertyValue::Volume {
            value: 2.0e-5,
            unit: Some(VolumeUnit::CubicMetre),
        },
        conditions: None,
        environment_ref: None,
        query_temperature_k: None,
    };
    let cmp_vol = compare_mass_assertion(&vol_m3, &computed, 1.0e-9);
    assert_eq!(cmp_vol.outcome, MassPropertyOutcome::Matched);
    assert_eq!(cmp_vol.original_unit, Some("m3"));
    assert_eq!(cmp_vol.canonical_unit, "mm3");
    assert_eq!(cmp_vol.source.as_deref(), Some("external-metres"));

    let centroid_m = MassPropertyAssertion {
        id: "cg-m".to_owned(),
        owner: def_target("A"),
        source: Some("external-metres".to_owned()),
        basis: PropertyBasis::Specified,
        value: MassPropertyValue::Centroid {
            value: [0.05, 0.01, 0.005],
            unit: Some(LengthUnit::Metre),
        },
        conditions: None,
        environment_ref: None,
        query_temperature_k: None,
    };
    let cmp_cg = compare_mass_assertion(&centroid_m, &computed, 1.0e-9);
    assert_eq!(cmp_cg.outcome, MassPropertyOutcome::Matched);
    assert_eq!(cmp_cg.original_unit, Some("m"));
    assert_eq!(cmp_cg.canonical_unit, "mm");

    let inertia_kg_m2 = MassPropertyAssertion {
        id: "i-kg-m2".to_owned(),
        owner: def_target("A"),
        source: Some("external-si".to_owned()),
        basis: PropertyBasis::Specified,
        value: MassPropertyValue::Inertia {
            tensor: [
                Some(6.5e-6),
                Some(131.3e-6),
                Some(135.2e-6),
                Some(0.0),
                Some(0.0),
                Some(0.0),
            ],
            unit: Some(InertiaUnit::KgM2),
            reference: InertiaReference::Centroid,
            frame: IDENTITY_FRAME,
        },
        conditions: None,
        environment_ref: None,
        query_temperature_k: None,
    };
    let cmp_i = compare_mass_assertion(&inertia_kg_m2, &computed, 1.0e-9);
    assert_eq!(cmp_i.outcome, MassPropertyOutcome::Matched);
    assert_eq!(cmp_i.original_unit, Some("kg.m2"));
    assert_eq!(cmp_i.canonical_unit, "kg.mm2");
    assert_eq!(cmp_i.reference, Some(InertiaReference::Centroid));
    assert_eq!(cmp_i.basis, PropertyBasis::Specified);
}

#[test]
fn rotation_exchanges_x_and_y_moments_and_keeps_origin_separate() {
    let base = block_a(7800.0);
    let rot_90 = rotation_z(FRAC_PI_2);
    let rotated = base.clone().rotated(rot_90);
    let [rxx, ryy, rzz] = rotated.centroidal_inertia_kg_mm2.diagonal_entries();
    assert!((rxx - 131.3).abs() < 1.0e-12);
    assert!((ryy - 6.5).abs() < 1.0e-12);
    assert!((rzz - 135.2).abs() < 1.0e-12);

    // Tensor about the parent origin is distinct from the centroidal tensor.
    let at_origin = base.inertia_about(InertiaReference::Point([0.0, 0.0, 0.0]));
    let [oxx, oyy, ozz, oxy, oyz, ozx] = at_origin.entries;
    assert!((oxx - 26.0).abs() < 1.0e-12);
    assert!((oyy - 525.2).abs() < 1.0e-12);
    assert!((ozz - 540.8).abs() < 1.0e-12);
    assert!((oxy - (-78.0)).abs() < 1.0e-12);
    assert!((oyz - (-7.8)).abs() < 1.0e-12);
    assert!((ozx - (-39.0)).abs() < 1.0e-12);

    let origin_assertion = MassPropertyAssertion {
        id: "i-origin".to_owned(),
        owner: def_target("A"),
        source: Some("parent-origin-report".to_owned()),
        basis: PropertyBasis::Specified,
        value: MassPropertyValue::Inertia {
            tensor: at_origin.entries.map(Some),
            unit: Some(InertiaUnit::KgMm2),
            reference: InertiaReference::Point([0.0, 0.0, 0.0]),
            frame: IDENTITY_FRAME,
        },
        conditions: None,
        environment_ref: None,
        query_temperature_k: None,
    };
    let cmp = compare_mass_assertion(&origin_assertion, &base, 1.0e-9);
    assert_eq!(cmp.outcome, MassPropertyOutcome::UnresolvedReferencePoint);
}

#[test]
fn density_edit_reports_stale_mass_while_keeping_source_and_unresolved_cases() {
    let updated = block_a(3900.0);
    assert!((updated.mass_kg - 0.078).abs() < 1.0e-12);

    let supplied = MassPropertyAssertion {
        id: "mass-supplied".to_owned(),
        owner: def_target("A"),
        source: Some("supplier-sheet-r1".to_owned()),
        basis: PropertyBasis::Cache,
        value: MassPropertyValue::Mass {
            value: 0.156,
            unit: Some(MassUnit::Kilogram),
        },
        conditions: None,
        environment_ref: None,
        query_temperature_k: None,
    };
    let stale = compare_mass_assertion(&supplied, &updated, 1.0e-12);
    assert_eq!(stale.outcome, MassPropertyOutcome::StaleOrInconsistent);
    assert_eq!(stale.source.as_deref(), Some("supplier-sheet-r1"));
    assert!((stale.abs_diff.expect("delta") - 0.078).abs() < 1.0e-12);
    assert!(stale.message.contains("supplier-sheet-r1"));

    // Missing unit never invents a comparison.
    let no_unit = MassPropertyAssertion {
        id: "mass-no-unit".to_owned(),
        owner: def_target("A"),
        source: Some("legacy-import".to_owned()),
        basis: PropertyBasis::Specified,
        value: MassPropertyValue::Mass {
            value: 0.156,
            unit: None,
        },
        conditions: None,
        environment_ref: None,
        query_temperature_k: None,
    };
    assert_eq!(
        compare_mass_assertion(&no_unit, &updated, 1.0e-12).outcome,
        MassPropertyOutcome::UnresolvedMissingUnit
    );

    // Temperature-dependent assertion without query temperature stays unresolved.
    let temp_dep = MassPropertyAssertion {
        id: "mass-temp-dep".to_owned(),
        owner: def_target("A"),
        source: Some("lab-report".to_owned()),
        basis: PropertyBasis::Specified,
        value: MassPropertyValue::Mass {
            value: 0.078,
            unit: Some(MassUnit::Kilogram),
        },
        conditions: Some(MaterialConditions {
            temperature: PositiveReal::new(celsius_to_kelvin(20.0)),
            ..MaterialConditions::default()
        }),
        environment_ref: Some("env-20c".to_owned()),
        query_temperature_k: None,
    };
    assert_eq!(
        compare_mass_assertion(&temp_dep, &updated, 1.0e-12).outcome,
        MassPropertyOutcome::UnresolvedCondition
    );

    // Incomplete inertia tensor never substitutes zero for absent components.
    let incomplete = MassPropertyAssertion {
        id: "i-incomplete".to_owned(),
        owner: def_target("A"),
        source: Some("partial-report".to_owned()),
        basis: PropertyBasis::Specified,
        value: MassPropertyValue::Inertia {
            tensor: [
                Some(6.5),
                None,
                Some(135.2),
                Some(0.0),
                Some(0.0),
                Some(0.0),
            ],
            unit: Some(InertiaUnit::KgMm2),
            reference: InertiaReference::Centroid,
            frame: IDENTITY_FRAME,
        },
        conditions: None,
        environment_ref: None,
        query_temperature_k: None,
    };
    assert_eq!(
        compare_mass_assertion(&incomplete, &updated, 1.0e-9).outcome,
        MassPropertyOutcome::IncompleteTensor {
            missing_components: vec![1]
        }
    );
}

#[test]
fn swapping_material_density_owners_preserves_sum_and_tracks_each_owner() {
    let before_a = ComputedMassProperties::for_box(
        def_target("A"),
        [100.0, 20.0, 10.0],
        [50.0, 10.0, 5.0],
        7800.0,
    );
    let before_b = ComputedMassProperties::for_box(
        def_target("B"),
        [100.0, 20.0, 10.0],
        [50.0, 10.0, 5.0],
        3900.0,
    );
    assert!((before_a.mass_kg + before_b.mass_kg - 0.234).abs() < 1.0e-12);

    let after_a = ComputedMassProperties::for_box(
        def_target("A"),
        [100.0, 20.0, 10.0],
        [50.0, 10.0, 5.0],
        3900.0,
    );
    let after_b = ComputedMassProperties::for_box(
        def_target("B"),
        [100.0, 20.0, 10.0],
        [50.0, 10.0, 5.0],
        7800.0,
    );
    assert!((after_a.mass_kg + after_b.mass_kg - 0.234).abs() < 1.0e-12);
    assert!((after_a.mass_kg - 0.078).abs() < 1.0e-12);
    assert!((after_b.mass_kg - 0.156).abs() < 1.0e-12);

    // Originally supplied mass of A (0.156 kg) stays owned by A and flags stale after swap.
    let orig_a = MassPropertyAssertion {
        id: "orig-a".to_owned(),
        owner: def_target("A"),
        source: Some("initial-bom".to_owned()),
        basis: PropertyBasis::Specified,
        value: MassPropertyValue::Mass {
            value: 0.156,
            unit: Some(MassUnit::Kilogram),
        },
        conditions: None,
        environment_ref: None,
        query_temperature_k: None,
    };
    let cmp_a = compare_mass_assertion(&orig_a, &after_a, 1.0e-12);
    assert_eq!(cmp_a.owner, def_target("A"));
    assert_eq!(cmp_a.outcome, MassPropertyOutcome::StaleOrInconsistent);
    let cmp_cross = compare_mass_assertion(&orig_a, &after_b, 1.0e-12);
    assert_eq!(cmp_cross.outcome, MassPropertyOutcome::OwnerMismatch);
}

#[test]
fn directional_thermal_expansion_rotates_and_respects_environment_interval() {
    let base_conditions = MaterialConditions {
        temperature_range: Some([
            PositiveReal::new(celsius_to_kelvin(20.0)),
            PositiveReal::new(celsius_to_kelvin(80.0)),
        ]),
        ..MaterialConditions::default()
    };
    let input = ThermalExpansionInput {
        principal: [Some(10.0e-6), Some(20.0e-6), Some(30.0e-6)],
        basis: IDENTITY_FRAME,
        environment_ref: Some("env-a".to_owned()),
        conditions: Some(base_conditions),
    };

    // Rotate occurrence of A +90° about Z -> (20, 10, 30) × 10⁻⁶ K⁻¹.
    let rotated =
        evaluate_thermal_expansion(&input, rotation_z(FRAC_PI_2), Some(celsius_to_kelvin(70.0)));
    let ThermalExpansionOutcome::Evaluated { tensor, diagonal } = rotated else {
        panic!("expected evaluated tensor, got {rotated:?}");
    };
    assert!((diagonal[0] - 20.0e-6).abs() < 1.0e-18);
    assert!((diagonal[1] - 10.0e-6).abs() < 1.0e-18);
    assert!((diagonal[2] - 30.0e-6).abs() < 1.0e-18);
    assert!(tensor.max_abs_diff(SymmetricTensor3::diagonal(20.0e-6, 10.0e-6, 30.0e-6)) < 1.0e-18);

    // Narrow upper limit to 60 °C: 70 °C is now outside the declared interval.
    let mut narrowed = input.clone();
    narrowed.conditions = Some(MaterialConditions {
        temperature_range: Some([
            PositiveReal::new(celsius_to_kelvin(20.0)),
            PositiveReal::new(celsius_to_kelvin(60.0)),
        ]),
        ..MaterialConditions::default()
    });
    match evaluate_thermal_expansion(&narrowed, IDENTITY_FRAME, Some(celsius_to_kelvin(70.0))) {
        ThermalExpansionOutcome::OutsideApplicabilityInterval {
            query_k,
            low_k,
            high_k,
        } => {
            assert!((query_k - celsius_to_kelvin(70.0)).abs() < 1.0e-9);
            assert!((low_k.unwrap() - celsius_to_kelvin(20.0)).abs() < 1.0e-9);
            assert!((high_k.unwrap() - celsius_to_kelvin(60.0)).abs() < 1.0e-9);
        }
        other => panic!("expected OutsideApplicabilityInterval, got {other:?}"),
    }

    // Remove environment reference -> unresolved condition.
    let mut no_env = input.clone();
    no_env.environment_ref = None;
    assert!(matches!(
        evaluate_thermal_expansion(&no_env, IDENTITY_FRAME, Some(celsius_to_kelvin(25.0))),
        ThermalExpansionOutcome::UnresolvedCondition { .. }
    ));

    // Remove one component -> incomplete tensor (never zero).
    let mut incomplete = input;
    incomplete.principal[1] = None;
    assert_eq!(
        evaluate_thermal_expansion(&incomplete, IDENTITY_FRAME, Some(celsius_to_kelvin(25.0))),
        ThermalExpansionOutcome::IncompleteTensor {
            missing_axes: vec![1]
        }
    );
}

#[test]
fn the_principal_axes_of_a_turned_box_are_the_axes_of_the_box() {
    let [short, middle, long] = [6.5, 131.3, 135.2];
    let turn = rotation_z(std::f64::consts::FRAC_PI_6);
    let turned = SymmetricTensor3 {
        entries: [middle, short, long, 0.0, 0.0, 0.0],
    }
    .rotate(turn);
    let (moments, [first, second, third]) = turned.principal();
    for (found, expected) in moments.into_iter().zip([short, middle, long]) {
        assert!((found - expected).abs() < 1.0e-9);
    }
    let along = |axis: [f64; 3], column: usize| {
        (0..3).map(|row| axis[row] * turn[row][column]).sum::<f64>()
    };
    assert!((along(first, 1).abs() - 1.0).abs() < 1.0e-9);
    assert!((along(second, 0).abs() - 1.0).abs() < 1.0e-9);
    let volume: f64 = (0..3)
        .map(|at| cadmpeg_ir::math::array::cross(first, second)[at] * third[at])
        .sum();
    assert!((volume - 1.0).abs() < 1.0e-9);
}
