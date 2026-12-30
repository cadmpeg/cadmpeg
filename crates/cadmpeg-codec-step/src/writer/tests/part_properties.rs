// SPDX-License-Identifier: Apache-2.0
//! BOM properties and the material of a part, written and read back.

use std::collections::BTreeMap;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue};
use cadmpeg_ir::examples::unit_cube;
use cadmpeg_ir::ids::{MassPropertiesId, PhysicalMaterialId};
use cadmpeg_ir::physics::{MassProperties, PhysicalMaterial, PhysicsTarget};
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::report::export::ExportReport;
use cadmpeg_ir::scalar::{NonNegativeReal, PositiveReal};
use cadmpeg_ir::CadIr;

use crate::loss::StepLossCode;
use crate::test_support::exchange::{decode_source, written_step};
use crate::StepSchema;

/// The schemas that have a general property.
const SCHEMAS: [StepSchema; 5] = [
    StepSchema::Ap203Edition2,
    StepSchema::Ap214,
    StepSchema::Ap242Edition1,
    StepSchema::Ap242Edition2,
    StepSchema::Ap242Edition3,
];

/// Kilograms per cubic metre in one kilogram per cubic millimetre.
const CUBIC_MILLIMETRES_PER_CUBIC_METRE: f64 = 1.0e9;

fn charged(report: &ExportReport, code: StepLossCode) -> usize {
    report
        .losses
        .iter()
        .filter(|loss| loss.code == code.kind())
        .count()
}

/// The cube, whose definition has the BOM properties `properties`.
fn with_bom(properties: &[(&str, &str)]) -> CadIr {
    let mut ir = unit_cube().expect("unit cube fixture is admitted");
    ir.model.product_definitions[0].bom_properties = properties
        .iter()
        .map(|(name, value)| {
            let name = NonBlankString::new(*name).expect("a name");
            (name, (*value).to_owned())
        })
        .collect();
    ir
}

#[test]
fn bom_properties_read_back_as_attributes_of_their_part() {
    let properties = [("stock code", "A-1"), ("Vendor's name", "ACME \u{e9}toile")];
    let ir = with_bom(&properties);
    for schema in SCHEMAS {
        let (bytes, report) = written_step(&ir, schema);
        let omitted = charged(&report, StepLossCode::ProductBomPropertyOmitted);
        assert_eq!(omitted, 0, "{schema:?}");
        let back = decode_source(bytes);
        let model = &back.ir().model;
        let [definition] = &model.product_definitions[..] else {
            panic!("{schema:?}: {:?}", model.product_definitions);
        };
        let found = model
            .attributes
            .iter()
            .filter(|attribute| {
                attribute.target.entity == AttributeTarget::ProductDefinition(definition.id.clone())
            })
            .map(|attribute| match &attribute.values[..] {
                [Some(AttributeValue::String(value))] => (attribute.name.as_str(), value.as_str()),
                values => panic!("{schema:?}: {values:?}"),
            })
            .collect::<BTreeMap<_, _>>();
        assert_eq!(found, BTreeMap::from(properties), "{schema:?}");
        let unread = back.report().losses.iter();
        let unread = unread.filter(|loss| loss.code == StepLossCode::UserAttributeUnread.kind());
        assert_eq!(unread.count(), 0, "{schema:?}");
    }
}

#[test]
fn an_empty_bom_property_is_charged_and_not_written() {
    let (bytes, report) = written_step(&with_bom(&[("Label2", "")]), StepSchema::Ap214);
    let omitted = charged(&report, StepLossCode::ProductBomPropertyOmitted);
    assert_eq!(omitted, 1);
    assert!(decode_source(bytes).ir().model.attributes.is_empty());
}

#[test]
fn a_bom_property_that_has_no_form_is_named() {
    let ir = with_bom(&[("Material Property", "steel"), ("stock code", "A-1")]);
    for reserved in ["Material Property", " semantic text "] {
        let ir = with_bom(&[(reserved, "steel"), ("stock code", "A-1")]);
        let (text, report) = written_step(&ir, StepSchema::Ap214);
        let omitted = charged(&report, StepLossCode::ProductBomPropertyOmitted);
        assert_eq!(omitted, 1, "{reserved}");
        let back = decode_source(text);
        let model = &back.ir().model;
        assert!(model.pmi.is_empty(), "{reserved}: {:?}", model.pmi);
        let names = model.attributes.iter().map(|row| row.name.as_str());
        assert_eq!(names.collect::<Vec<_>>(), ["stock code"], "{reserved}");
    }

    let (text, report) = written_step(&ir, StepSchema::Ap203Edition1);
    let omitted = charged(&report, StepLossCode::ProductBomPropertyOmitted);
    assert_eq!(omitted, 1);
    assert!(!text.contains("GENERAL_PROPERTY"), "{text}");
}

fn material(key: &str, name: &str, density: Option<f64>) -> PhysicalMaterial {
    PhysicalMaterial {
        name: Some(name.to_owned()),
        density: density.map(|density| PositiveReal::new(density).expect("a density")),
        ..PhysicalMaterial::new(
            PhysicalMaterialId::mint(format!("test:model:physical-material#{key}"))
                .expect("identity"),
        )
    }
}

fn mass_of(ir: &CadIr, key: &str, material: &PhysicalMaterial) -> MassProperties {
    MassProperties {
        id: MassPropertiesId::mint(format!("test:model:mass-properties#{key}")).expect("identity"),
        target: InstanceTarget::new(PhysicsTarget::Definition {
            definition: ir.model.product_definitions[0].id.clone(),
        }),
        mass: None,
        density: None,
        center_of_mass: None,
        inertia: None,
        material: Some(material.id.clone()),
    }
}

/// The density of the part is its own where it states one, and else that of
/// its material.
#[test]
fn the_material_of_a_part_reads_back() {
    const STEEL: f64 = 7850.0 / CUBIC_MILLIMETRES_PER_CUBIC_METRE;
    const POROUS: f64 = 6900.0 / CUBIC_MILLIMETRES_PER_CUBIC_METRE;
    for (of_material, of_part, expected) in [
        (Some(STEEL), None, Some(STEEL)),
        (None, Some(POROUS), Some(POROUS)),
        (Some(STEEL), Some(POROUS), Some(POROUS)),
        (None, None, None),
    ] {
        let mut ir = unit_cube().expect("unit cube fixture is admitted");
        let steel = material("steel", "Steel 1.0037", of_material);
        let mut mass = mass_of(&ir, "part", &steel);
        mass.density = of_part.map(|density| PositiveReal::new(density).expect("a density"));
        ir.model.physical_materials.push(steel);
        ir.model.mass_properties.push(mass);
        for schema in SCHEMAS {
            let (bytes, report) = written_step(&ir, schema);
            let lost = charged(&report, StepLossCode::MaterialPropertyNotWritten);
            let differs = of_material.is_some() && of_part.is_some();
            assert_eq!(lost, usize::from(differs), "{schema:?}: {lost:?}");
            let back = decode_source(bytes);
            let model = &back.ir().model;
            let [mass] = &model.mass_properties[..] else {
                panic!("{schema:?}: {:?}", model.mass_properties);
            };
            let definition = model.product_definitions[0].id.clone();
            assert_eq!(
                mass.target,
                InstanceTarget::new(PhysicsTarget::Definition { definition }),
                "{schema:?}"
            );
            match (mass.density, expected) {
                (Some(found), Some(expected)) => assert!(
                    (found.get() - expected).abs() <= 1.0e-12 * expected,
                    "{schema:?}: {found:?}"
                ),
                (found, expected) => {
                    assert!(
                        found.is_none() && expected.is_none(),
                        "{schema:?}: {found:?}"
                    );
                }
            }
            let [steel] = &model.physical_materials[..] else {
                panic!("{schema:?}: {:?}", model.physical_materials);
            };
            assert_eq!(steel.name.as_deref(), Some("Steel 1.0037"));
            assert_eq!(mass.material.as_ref(), Some(&steel.id));
        }
    }
}

#[test]
fn a_material_property_that_has_no_form_is_charged() {
    let real = |value: f64| PositiveReal::new(value).expect("a positive number");
    let mut ir = unit_cube().expect("unit cube fixture is admitted");
    let mut steel = material("steel", "Steel", None);
    steel.static_friction = Some(NonNegativeReal::new(0.5).expect("a coefficient"));
    let spare = material("spare", "Brass", None);
    let mut part = mass_of(&ir, "part", &steel);
    part.mass = Some(real(0.25));
    let again = mass_of(&ir, "part-again", &steel);
    let mut body = mass_of(&ir, "body", &steel);
    body.target = InstanceTarget::new(PhysicsTarget::Body {
        body: ir.geometry.bodies[0].id.clone(),
    });
    ir.model.physical_materials = vec![spare, steel];
    ir.model.mass_properties = vec![body, part, again];

    let (bytes, report) = written_step(&ir, StepSchema::Ap214);
    let lost = charged(&report, StepLossCode::MaterialPropertyNotWritten);
    assert_eq!(lost, 5);
    let back = decode_source(bytes);
    assert_eq!(back.ir().model.mass_properties.len(), 1);
    assert_eq!(back.ir().model.physical_materials.len(), 1);

    let (_, report) = written_step(&ir, StepSchema::Ap203Edition1);
    let lost = charged(&report, StepLossCode::MaterialPropertyNotWritten);
    assert_eq!(lost, 2);
}

/// A record of a mass only does not keep the record of the material of the same
/// part out of the file, and a record that is not written is charged once.
#[test]
fn a_mass_record_leaves_the_material_to_another_record() {
    let mut ir = unit_cube().expect("unit cube fixture is admitted");
    let steel = material("steel", "Steel", None);
    let mut heavy = mass_of(&ir, "heavy", &steel);
    heavy.material = None;
    heavy.mass = PositiveReal::new(0.25);
    let part = mass_of(&ir, "part", &steel);
    ir.model.physical_materials = vec![steel];
    ir.model.mass_properties = vec![heavy, part];

    let (bytes, report) = written_step(&ir, StepSchema::Ap214);
    let lost = charged(&report, StepLossCode::MaterialPropertyNotWritten);
    assert_eq!(lost, 1);
    let back = decode_source(bytes);
    let [steel] = &back.ir().model.physical_materials[..] else {
        panic!("{:?}", back.ir().model.physical_materials);
    };
    assert_eq!(steel.name.as_deref(), Some("Steel"));

    let (_, report) = written_step(&ir, StepSchema::Ap203Edition1);
    assert_eq!(
        charged(&report, StepLossCode::MaterialPropertyNotWritten),
        2
    );
}

/// Attributes that were read from STEP are written again with their values. One
/// with a value that has no form here stays counted as not written.
#[test]
fn the_attributes_of_a_part_survive_a_second_write() {
    use cadmpeg_ir::attributes::SourceAttribute;
    use cadmpeg_ir::ids::AttributeId;
    use cadmpeg_ir::scalar::FiniteReal;

    let mut ir = unit_cube().expect("unit cube fixture is admitted");
    let definition = ir.model.product_definitions[0].id.clone();
    let attribute = |id: &str, name: &str, value: AttributeValue| SourceAttribute {
        values: vec![Some(value)],
        ..SourceAttribute::new(
            AttributeId::mint(id).expect("identity"),
            AttributeTarget::ProductDefinition(definition.clone()).into(),
            name.to_owned(),
        )
    };
    let written = [
        ("text", AttributeValue::String("A-1".into())),
        ("count", AttributeValue::Integer(12)),
        (
            "number",
            AttributeValue::Float(FiniteReal::new(0.375).expect("finite")),
        ),
    ];
    ir.model.attributes = written
        .iter()
        .enumerate()
        .map(|(index, (name, value))| {
            let id = format!("step:data:user_attribute#{index}");
            attribute(&id, name, value.clone())
        })
        .collect();
    ir.model.attributes.push(attribute(
        "step:data:user_attribute#9",
        "flag",
        AttributeValue::Boolean(true),
    ));
    ir.model.attributes.push(attribute(
        "test:model:attribute#native",
        "record",
        AttributeValue::String("native".into()),
    ));
    for schema in SCHEMAS {
        let (bytes, report) = written_step(&ir, schema);
        let unwritten = charged(&report, StepLossCode::SourceAttributeNotWritten);
        assert_eq!(unwritten, 1, "{schema:?}");
        let once = decode_source(bytes);
        let (bytes, _) = written_step(once.ir(), schema);
        let twice = decode_source(bytes);
        for back in [&once, &twice] {
            let attributes = back.ir().model.attributes.iter();
            let mut found = attributes
                .map(|attribute| (attribute.name.as_str(), &attribute.values[..]))
                .collect::<Vec<_>>();
            found.sort_by_key(|(name, _)| *name);
            let mut expected = written
                .iter()
                .map(|(name, value)| (*name, vec![Some(value.clone())]))
                .collect::<Vec<_>>();
            expected.sort_by_key(|(name, _)| *name);
            assert_eq!(found.len(), expected.len(), "{schema:?}: {found:?}");
            for (found, expected) in found.iter().zip(&expected) {
                assert_eq!(found.0, expected.0, "{schema:?}");
                assert_eq!(found.1, &expected.1[..], "{schema:?}");
            }
        }
    }
}

#[test]
fn a_material_without_a_name_or_density_is_reported() {
    let mut ir = unit_cube().expect("unit cube fixture is admitted");
    let unnamed = material("unnamed", " ", None);
    ir.model
        .mass_properties
        .push(mass_of(&ir, "part", &unnamed));
    ir.model.physical_materials.push(unnamed);
    let (bytes, report) = written_step(&ir, StepSchema::Ap214);
    assert_eq!(
        charged(&report, StepLossCode::MaterialPropertyNotWritten),
        2
    );
    let back = decode_source(bytes);
    assert!(back.ir().model.physical_materials.is_empty());
    assert!(back.ir().model.mass_properties.is_empty());
}

#[test]
fn ap242_round_trips_mass_centroid_inertia_with_frame_and_thermal_expansion() {
    use cadmpeg_ir::math::Point3;
    use cadmpeg_ir::physics::material_data::{
        MaterialAxes, MaterialBasis, MaterialConditions, MaterialData, MaterialProperty,
        MaterialSource, MaterialValue, TemperatureApplicability,
    };
    use cadmpeg_ir::physics::PrincipalInertia;
    use cadmpeg_ir::scalar::{FinitePoint3, FiniteReal};
    use cadmpeg_ir::transform::Transform;

    let mut ir = unit_cube().expect("unit cube fixture is admitted");
    let mut steel = material(
        "steel",
        "Steel",
        Some(7800.0 / CUBIC_MILLIMETRES_PER_CUBIC_METRE),
    );
    let mut data = MaterialData::default();
    data.sources.push(MaterialSource::new("lab-ref".to_owned()));
    let mut cte = MaterialProperty::new(
        MaterialValue::ThermalExpansion {
            axes: MaterialAxes::Principal,
            expansion: [
                FiniteReal::new(10.0e-6).unwrap(),
                FiniteReal::new(20.0e-6).unwrap(),
                FiniteReal::new(30.0e-6).unwrap(),
            ],
        },
        MaterialConditions {
            temperature_range: Some([PositiveReal::new(293.15), PositiveReal::new(353.15)]),
            ..MaterialConditions::default()
        },
    );
    cte.source = Some("lab-ref".to_owned());
    cte.basis = Some(MaterialBasis::Nominal);
    data.properties.push(cte);
    steel.data = Some(Box::new(data));

    let mut part = mass_of(&ir, "part", &steel);
    part.mass = PositiveReal::new(0.156);
    part.center_of_mass = FinitePoint3::new(Point3::new(50.0, 10.0, 5.0));
    let mut inertia = PrincipalInertia::new([
        NonNegativeReal::new(6.5).unwrap(),
        NonNegativeReal::new(131.3).unwrap(),
        NonNegativeReal::new(135.2).unwrap(),
    ]);
    inertia.axes = Transform::affine([
        [0.0, -1.0, 0.0, 0.0],
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ]);
    part.inertia = Some(inertia);
    ir.model.physical_materials.push(steel);
    ir.model.mass_properties.push(part);

    for schema in [
        StepSchema::Ap242Edition1,
        StepSchema::Ap242Edition2,
        StepSchema::Ap242Edition3,
    ] {
        let (bytes, report) = written_step(&ir, schema);
        assert_eq!(
            charged(&report, StepLossCode::MaterialPropertyNotWritten),
            0,
            "{schema:?}: {:?}",
            report.losses
        );
        let back = decode_source(bytes);
        let [mass] = back.ir().model.mass_properties.as_slice() else {
            panic!("{schema:?}: {:?}", back.ir().model.mass_properties);
        };
        assert!(
            (mass.mass.unwrap().get() - 0.156).abs() < 1e-12,
            "{schema:?}"
        );
        let cg = mass.center_of_mass.unwrap().get();
        assert_eq!([cg.x, cg.y, cg.z], [50.0, 10.0, 5.0], "{schema:?}");
        let inertia = mass.inertia.as_ref().expect("inertia");
        assert!((inertia.moments[0].get() - 6.5).abs() < 1e-12, "{schema:?}");
        assert!(
            (inertia.moments[1].get() - 131.3).abs() < 1e-12,
            "{schema:?}"
        );
        assert!(
            (inertia.moments[2].get() - 135.2).abs() < 1e-12,
            "{schema:?}"
        );
        assert!(inertia.axes.is_some(), "{schema:?}");

        let [mat] = back.ir().model.physical_materials.as_slice() else {
            panic!("{schema:?}: {:?}", back.ir().model.physical_materials);
        };
        let prop = &mat.data.as_deref().expect("data").properties[0];
        assert_eq!(prop.source.as_deref(), Some("lab-ref"), "{schema:?}");
        assert_eq!(prop.basis, Some(MaterialBasis::Nominal), "{schema:?}");
        assert_eq!(
            prop.conditions.temperature_applicability(343.15),
            TemperatureApplicability::InRange,
            "{schema:?}"
        );
        assert_eq!(
            prop.conditions.temperature_applicability(373.15),
            TemperatureApplicability::OutOfRange,
            "{schema:?}"
        );
    }

    // Narrow upper temperature limit on A to 60 C (333.15 K): 70 C (343.15 K) is now
    // outside the declared interval while density remains 7800 kg/m3.
    ir.model.physical_materials[0]
        .data
        .as_deref_mut()
        .expect("data")
        .properties[0]
        .conditions
        .temperature_range
        .get_or_insert([None, None])[1] = PositiveReal::new(333.15);
    let (narrow_bytes, narrow_report) = written_step(&ir, StepSchema::Ap242Edition3);
    assert_eq!(
        charged(&narrow_report, StepLossCode::MaterialPropertyNotWritten),
        0
    );
    let narrow_back = decode_source(narrow_bytes);
    let narrow_mass = &narrow_back.ir().model.mass_properties[0];
    assert!(
        (narrow_mass.density.unwrap().get() * CUBIC_MILLIMETRES_PER_CUBIC_METRE - 7800.0).abs()
            < 1e-6
    );
    let narrow_prop = &narrow_back.ir().model.physical_materials[0]
        .data
        .as_deref()
        .expect("data")
        .properties[0];
    assert_eq!(
        narrow_prop.conditions.temperature_applicability(343.15),
        TemperatureApplicability::OutOfRange
    );
}

#[test]
fn non_ap242_profiles_name_lost_mass_frame_and_condition_for_strict_refusal() {
    use cadmpeg_ir::math::Point3;
    use cadmpeg_ir::physics::material_data::{
        MaterialAxes, MaterialConditions, MaterialData, MaterialProperty, MaterialValue,
    };
    use cadmpeg_ir::physics::PrincipalInertia;
    use cadmpeg_ir::report::strictness::Strictness;
    use cadmpeg_ir::report::Severity;
    use cadmpeg_ir::scalar::{FinitePoint3, FiniteReal};

    let mut ir = unit_cube().expect("unit cube fixture is admitted");
    let mut steel = material(
        "steel",
        "Steel",
        Some(7800.0 / CUBIC_MILLIMETRES_PER_CUBIC_METRE),
    );
    let mut data = MaterialData::default();
    data.properties.push(MaterialProperty::new(
        MaterialValue::ThermalExpansion {
            axes: MaterialAxes::Principal,
            expansion: [
                FiniteReal::new(10.0e-6).unwrap(),
                FiniteReal::new(20.0e-6).unwrap(),
                FiniteReal::new(30.0e-6).unwrap(),
            ],
        },
        MaterialConditions {
            temperature_range: Some([PositiveReal::new(293.15), PositiveReal::new(353.15)]),
            ..MaterialConditions::default()
        },
    ));
    steel.data = Some(Box::new(data));
    let mut part = mass_of(&ir, "part", &steel);
    part.mass = PositiveReal::new(0.156);
    part.center_of_mass = FinitePoint3::new(Point3::new(50.0, 10.0, 5.0));
    part.inertia = Some(PrincipalInertia::new([
        NonNegativeReal::new(6.5).unwrap(),
        NonNegativeReal::new(131.3).unwrap(),
        NonNegativeReal::new(135.2).unwrap(),
    ]));
    ir.model.physical_materials.push(steel);
    ir.model.mass_properties.push(part);

    let strict = Strictness {
        pinned: true,
        floor: Some(Severity::Warning),
        ..Strictness::default()
    };
    for schema in [
        StepSchema::Ap203Edition1,
        StepSchema::Ap203Edition2,
        StepSchema::Ap214,
    ] {
        let (_, report) = written_step(&ir, schema);
        let refused = strict.first_refused(&report.losses, false);
        assert!(refused.is_some(), "{schema:?} must refuse strict write");
        let combined: String = report
            .losses
            .iter()
            .filter(|l| l.code == StepLossCode::MaterialPropertyNotWritten.kind())
            .map(|l| l.message.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        for word in ["unit", "frame", "condition"] {
            assert!(
                combined.contains(word),
                "{schema:?} losses should name '{word}': {combined}"
            );
        }
    }
}

#[test]
fn equal_label_materials_keep_separate_owners_across_swap() {
    use cadmpeg_ir::ids::ProductDefinitionId;
    use cadmpeg_ir::products::{ProductDefinition, Storage};

    let mut ir = unit_cube().expect("unit cube fixture is admitted");
    let def_a = ir.model.product_definitions[0].id.clone();
    let def_b = ProductDefinitionId::mint("test:model:product_definition#B").unwrap();
    ir.model
        .product_definitions
        .push(ProductDefinition::new(def_b.clone(), Storage::Embedded));

    let mat_a = material(
        "mat-a",
        "Steel",
        Some(7800.0 / CUBIC_MILLIMETRES_PER_CUBIC_METRE),
    );
    let mat_b = material(
        "mat-b",
        "Steel",
        Some(3900.0 / CUBIC_MILLIMETRES_PER_CUBIC_METRE),
    );

    let mass_a = MassProperties {
        id: MassPropertiesId::mint("test:model:mass-properties#A").unwrap(),
        target: InstanceTarget::new(PhysicsTarget::Definition {
            definition: def_a.clone(),
        }),
        mass: PositiveReal::new(0.156),
        density: mat_a.density,
        center_of_mass: None,
        inertia: None,
        material: Some(mat_a.id.clone()),
    };
    let mass_b = MassProperties {
        id: MassPropertiesId::mint("test:model:mass-properties#B").unwrap(),
        target: InstanceTarget::new(PhysicsTarget::Definition {
            definition: def_b.clone(),
        }),
        mass: PositiveReal::new(0.078),
        density: mat_b.density,
        center_of_mass: None,
        inertia: None,
        material: Some(mat_b.id.clone()),
    };
    ir.model.physical_materials = vec![mat_a, mat_b];
    ir.model.mass_properties = vec![mass_a, mass_b];

    let (bytes, _) = written_step(&ir, StepSchema::Ap242Edition2);
    let back = decode_source(bytes);
    assert_eq!(back.ir().model.physical_materials.len(), 2);
    assert_ne!(
        back.ir().model.physical_materials[0].id,
        back.ir().model.physical_materials[1].id
    );
    assert_eq!(
        back.ir().model.physical_materials[0].name.as_deref(),
        Some("Steel")
    );
    assert_eq!(
        back.ir().model.physical_materials[1].name.as_deref(),
        Some("Steel")
    );
    let sum: f64 = back
        .ir()
        .model
        .mass_properties
        .iter()
        .map(|m| m.mass.unwrap().get())
        .sum();
    assert!((sum - 0.234).abs() < 1e-12);
    let mut densities: Vec<f64> = back
        .ir()
        .model
        .mass_properties
        .iter()
        .map(|m| m.density.unwrap().get() * CUBIC_MILLIMETRES_PER_CUBIC_METRE)
        .collect();
    densities.sort_by(f64::total_cmp);
    assert!((densities[0] - 3900.0).abs() < 1e-6);
    assert!((densities[1] - 7800.0).abs() < 1e-6);

    // Swap density owners while leaving each originally supplied mass with its owner.
    let density_a = ir.model.physical_materials[0].density;
    let density_b = ir.model.physical_materials[1].density;
    ir.model.physical_materials[0].density = density_b;
    ir.model.physical_materials[1].density = density_a;
    ir.model.mass_properties[0].density = density_b;
    ir.model.mass_properties[1].density = density_a;
    let (swapped_bytes, _) = written_step(&ir, StepSchema::Ap242Edition2);
    let swapped = decode_source(swapped_bytes);
    let swapped_sum: f64 = swapped
        .ir()
        .model
        .mass_properties
        .iter()
        .map(|m| m.mass.unwrap().get())
        .sum();
    assert!((swapped_sum - 0.234).abs() < 1e-12);
    let mut pairs: Vec<(f64, f64)> = swapped
        .ir()
        .model
        .mass_properties
        .iter()
        .map(|m| {
            (
                m.mass.unwrap().get(),
                m.density.unwrap().get() * CUBIC_MILLIMETRES_PER_CUBIC_METRE,
            )
        })
        .collect();
    pairs.sort_by(|a, b| a.0.total_cmp(&b.0));
    // Owner B kept its original supplied mass 0.078 kg while receiving 7800 kg/m3.
    assert!((pairs[0].0 - 0.078).abs() < 1e-12);
    assert!((pairs[0].1 - 7800.0).abs() < 1e-6);
    // Owner A kept its original supplied mass 0.156 kg while receiving 3900 kg/m3.
    assert!((pairs[1].0 - 0.156).abs() < 1e-12);
    assert!((pairs[1].1 - 3900.0).abs() < 1e-6);
}
