// SPDX-License-Identifier: Apache-2.0
//! Material properties of a part.

use cadmpeg_ir::physics::{MassProperties, PhysicsTarget};
use cadmpeg_ir::CadIr;

use crate::test_support::exchange::decode_inline;
use crate::test_support::validated_part::{part, Part, PartBody};

const CUBE: PartBody = PartBody::Solid {
    min: [0.0; 3],
    max: [10.0; 3],
};

const KG_PER_M3: &str = "#901=(MASS_UNIT() NAMED_UNIT(*) SI_UNIT(.KILO.,.GRAM.));\n\
     #902=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT($,.METRE.));\n\
     #903=DERIVED_UNIT_ELEMENT(#901,1.);\n\
     #904=DERIVED_UNIT_ELEMENT(#902,-3.);\n\
     #905=DERIVED_UNIT((#903,#904));\n";

const G_PER_CM3: &str = "#901=(MASS_UNIT() NAMED_UNIT(*) SI_UNIT($,.GRAM.));\n\
     #902=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.CENTI.,.METRE.));\n\
     #903=DERIVED_UNIT_ELEMENT(#901,1.);\n\
     #904=DERIVED_UNIT_ELEMENT(#902,-3.);\n\
     #905=DERIVED_UNIT((#903,#904));\n";

/// Kilograms per cubic inch, the inch a conversion-based unit of 25.4 mm.
const KG_PER_IN3: &str = "#901=(MASS_UNIT() NAMED_UNIT(*) SI_UNIT(.KILO.,.GRAM.));\n\
     #906=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));\n\
     #907=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(25.4),#906);\n\
     #908=DIMENSIONAL_EXPONENTS(1.,0.,0.,0.,0.,0.,0.);\n\
     #902=(CONVERSION_BASED_UNIT('INCH',#907) LENGTH_UNIT() NAMED_UNIT(#908));\n\
     #903=DERIVED_UNIT_ELEMENT(#901,1.);\n\
     #904=DERIVED_UNIT_ELEMENT(#902,-3.);\n\
     #905=DERIVED_UNIT((#903,#904));\n";

/// Pounds per cubic inch, both conversion-based units.
const LB_PER_IN3: &str = "#909=(MASS_UNIT() NAMED_UNIT(*) SI_UNIT(.KILO.,.GRAM.));\n\
     #910=MASS_MEASURE_WITH_UNIT(MASS_MEASURE(0.45359237),#909);\n\
     #911=DIMENSIONAL_EXPONENTS(0.,1.,0.,0.,0.,0.,0.);\n\
     #901=(CONVERSION_BASED_UNIT('POUND',#910) MASS_UNIT() NAMED_UNIT(#911));\n\
     #906=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));\n\
     #907=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(25.4),#906);\n\
     #908=DIMENSIONAL_EXPONENTS(1.,0.,0.,0.,0.,0.,0.);\n\
     #902=(CONVERSION_BASED_UNIT('INCH',#907) LENGTH_UNIT() NAMED_UNIT(#908));\n\
     #903=DERIVED_UNIT_ELEMENT(#901,1.);\n\
     #904=DERIVED_UNIT_ELEMENT(#902,-3.);\n\
     #905=DERIVED_UNIT((#903,#904));\n";

/// Kilograms per square metre: not a density.
const KG_PER_M2: &str = "#901=(MASS_UNIT() NAMED_UNIT(*) SI_UNIT(.KILO.,.GRAM.));\n\
     #902=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT($,.METRE.));\n\
     #903=DERIVED_UNIT_ELEMENT(#901,1.);\n\
     #904=DERIVED_UNIT_ELEMENT(#902,-2.);\n\
     #905=DERIVED_UNIT((#903,#904));\n";

/// A material property `#property` of `definition` with `description`, whose
/// representation holds the item `item`.
fn property(part: &Part, property: u64, definition: u64, description: &str, item: &str) -> String {
    format!(
        "#{property}=PROPERTY_DEFINITION('material property','{description}',#{definition});\n\
         #{relation}=PROPERTY_DEFINITION_REPRESENTATION(#{property},#{representation});\n\
         #{representation}=REPRESENTATION('',(#{item_id}),#{context});\n\
         #{item_id}={item};\n",
        relation = property + 1,
        representation = property + 2,
        item_id = property + 3,
        context = part.context,
    )
}

/// A `'material name'` property `#property` of `definition` naming `name`.
fn name_property(part: &Part, property: u64, definition: u64, name: &str) -> String {
    self::property(
        part,
        property,
        definition,
        "material name",
        &format!("DESCRIPTIVE_REPRESENTATION_ITEM('{name}','{name}')"),
    )
}

/// A `'density of part'` property `#property` of `definition` stating
/// `value` in the derived unit `#905`.
fn density_property(part: &Part, property: u64, definition: u64, value: f64) -> String {
    self::property(
        part,
        property,
        definition,
        "density of part",
        &format!(
            "MEASURE_REPRESENTATION_ITEM('density measure',POSITIVE_RATIO_MEASURE({value:?}),#905)"
        ),
    )
}

fn decode(extra: &str) -> (CadIr, Vec<String>) {
    let part = part(&[CUBE]);
    let result = decode_inline(&format!("{}{extra}", part.records));
    let unread = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == crate::loss::StepLossCode::MaterialPropertyUnread.kind())
        .map(|loss| loss.message.clone())
        .collect();
    (result.ir().clone(), unread)
}

fn only_mass(ir: &CadIr) -> &MassProperties {
    let [mass] = ir.model.mass_properties.as_slice() else {
        panic!("one mass record: {:?}", ir.model.mass_properties);
    };
    mass
}

fn material_name(ir: &CadIr) -> Option<&str> {
    let [material] = ir.model.physical_materials.as_slice() else {
        return None;
    };
    material.name.as_deref()
}

fn density_kg_per_mm3(ir: &CadIr) -> f64 {
    only_mass(ir).density.expect("a density").get()
}

#[test]
fn a_part_states_its_material_name_and_density() {
    let part = part(&[CUBE]);
    let (ir, unread) = decode(&format!(
        "{KG_PER_M3}{}{}",
        name_property(&part, 920, 6, "Steel"),
        density_property(&part, 930, 6, 7850.0)
    ));
    assert!(unread.is_empty(), "{unread:?}");
    let [material] = ir.model.physical_materials.as_slice() else {
        panic!("one material: {:?}", ir.model.physical_materials);
    };
    assert_eq!(material.name.as_deref(), Some("Steel"));
    assert_eq!(material.density, None);
    let mass = only_mass(&ir);
    assert_eq!(mass.material.as_ref(), Some(&material.id));
    let [definition] = ir.model.product_definitions.as_slice() else {
        panic!("one product definition");
    };
    assert_eq!(
        mass.target.entity,
        PhysicsTarget::Definition {
            definition: definition.id.clone()
        }
    );
    assert!((density_kg_per_mm3(&ir) - 7.85e-6).abs() < 1e-18);
}

/// The material name and the density as complex instances, each attribute
/// in its declaring partial: the item name in `REPRESENTATION_ITEM`, the
/// description in the descriptive partial, and the value and unit in
/// `MEASURE_WITH_UNIT`.
#[test]
fn complex_material_items_state_their_name_and_density() {
    let part = part(&[CUBE]);
    let (ir, unread) = decode(&format!(
        "{KG_PER_M3}{}{}",
        property(
            &part,
            920,
            6,
            "material name",
            "(DESCRIPTIVE_REPRESENTATION_ITEM('Steel') REPRESENTATION_ITEM('material name'))"
        ),
        property(
            &part,
            930,
            6,
            "density of part",
            "(MEASURE_REPRESENTATION_ITEM() MEASURE_WITH_UNIT(POSITIVE_RATIO_MEASURE(7850.0),#905) REPRESENTATION_ITEM('density measure'))"
        ),
    ));
    assert!(unread.is_empty(), "{unread:?}");
    assert_eq!(material_name(&ir), Some("Steel"));
    assert!((density_kg_per_mm3(&ir) - 7.85e-6).abs() < 1e-18);
}

/// A complex descriptive partial that keeps the inherited name before the
/// description, and a complex measure partial that keeps the value and unit
/// beside an empty `MEASURE_WITH_UNIT` partial, are read from where they are.
#[test]
fn complex_material_items_with_attributes_in_their_own_partial_are_read() {
    let part = part(&[CUBE]);
    let (ir, unread) = decode(&format!(
        "{KG_PER_M3}{}{}",
        property(
            &part,
            920,
            6,
            "material name",
            "(DESCRIPTIVE_REPRESENTATION_ITEM('material name','Steel') REPRESENTATION_ITEM('material name'))"
        ),
        property(
            &part,
            930,
            6,
            "density of part",
            "(MEASURE_REPRESENTATION_ITEM('density measure',POSITIVE_RATIO_MEASURE(7850.0),#905) MEASURE_WITH_UNIT() REPRESENTATION_ITEM('density measure'))"
        ),
    ));
    assert!(unread.is_empty(), "{unread:?}");
    assert_eq!(material_name(&ir), Some("Steel"));
    assert!((density_kg_per_mm3(&ir) - 7.85e-6).abs() < 1e-18);
}

#[test]
fn a_density_converts_by_its_derived_unit() {
    for (unit, value, expected) in [
        (KG_PER_M3, 2700.0, 2.7e-6),
        (G_PER_CM3, 2.7, 2.7e-6),
        (KG_PER_IN3, 0.1, 0.1 / (25.4 * 25.4 * 25.4)),
        (LB_PER_IN3, 0.1, 0.1 * 0.453_592_37 / (25.4 * 25.4 * 25.4)),
    ] {
        let part = part(&[CUBE]);
        let (ir, unread) = decode(&format!("{unit}{}", density_property(&part, 930, 6, value)));
        assert!(unread.is_empty(), "{unread:?}");
        assert!(ir.model.physical_materials.is_empty());
        let density = density_kg_per_mm3(&ir);
        assert!(
            (density - expected).abs() <= expected * 1e-12,
            "{density} != {expected}"
        );
    }
}

#[test]
fn a_material_of_the_part_shape_is_the_part_material() {
    let part = part(&[CUBE]);
    let (ir, unread) = decode(&name_property(&part, 920, part.shape, "Steel"));
    assert!(unread.is_empty(), "{unread:?}");
    assert_eq!(material_name(&ir), Some("Steel"));
    assert_eq!(ir.model.mass_properties.len(), 1);
}

#[test]
fn equal_properties_of_one_quantity_read_once() {
    let part = part(&[CUBE]);
    let relation = "#960=PROPERTY_DEFINITION_REPRESENTATION(#920,#922);\n";
    let (ir, unread) = decode(&format!(
        "{}{}{relation}",
        name_property(&part, 920, 6, "Steel"),
        name_property(&part, 940, 6, "Steel"),
    ));
    assert!(unread.is_empty(), "{unread:?}");
    assert_eq!(material_name(&ir), Some("Steel"));
    assert_eq!(ir.model.mass_properties.len(), 1);
}

#[test]
fn different_values_of_one_quantity_leave_it_unread() {
    let part = part(&[CUBE]);
    let (ir, unread) = decode(&format!(
        "{}{}",
        name_property(&part, 920, 6, "Steel"),
        name_property(&part, 940, 6, "Aluminum")
    ));
    let [message] = unread.as_slice() else {
        panic!("one loss: {unread:?}");
    };
    assert!(
        message
            .starts_with("material properties #920, #940 state different values of one quantity")
            && message.ends_with("none is read"),
        "{message}"
    );
    assert!(ir.model.physical_materials.is_empty());
    assert!(ir.model.mass_properties.is_empty());
}

#[test]
fn a_property_of_another_form_stays_unread() {
    let part = part(&[CUBE]);
    let dri = "DESCRIPTIVE_REPRESENTATION_ITEM('Steel','Steel')";
    let mri = "MEASURE_REPRESENTATION_ITEM('density measure',POSITIVE_RATIO_MEASURE(7850.),#905)";
    for (extra, reason) in [
        (
            format!("{KG_PER_M2}{}", density_property(&part, 930, 6, 7850.0)),
            "its unit is not one mass unit over the cube of one length unit",
        ),
        (
            property(&part, 920, 6, "specific heat", dri),
            "its description names no quantity that the decoder reads",
        ),
        (
            property(&part, 920, 3, "material name", dri),
            "its definition is not a product definition or product definition shape that the \
             decode reads",
        ),
        (
            format!(
                "{}#960=PROPERTY_DEFINITION_REPRESENTATION(#920,$);\n",
                property(&part, 920, 6, "material name", dri)
            ),
            "it has no single property definition representation",
        ),
        (
            format!(
                "{}#960=REPRESENTATION('',(#961),#{});\n#961={dri};\n\
                 #962=PROPERTY_DEFINITION_REPRESENTATION(#920,#960);\n",
                property(&part, 920, 6, "material name", dri),
                part.context
            ),
            "it has no single property definition representation",
        ),
        (
            format!(
                "#920=PROPERTY_DEFINITION('material property','material name',#6);\n\
                 #921=PROPERTY_DEFINITION_REPRESENTATION(#920,#922);\n\
                 #922=REPRESENTATION('',(#923,#924),#{});\n#923={dri};\n#924={dri};\n",
                part.context
            ),
            "its representation has no single item",
        ),
        (
            format!(
                "{KG_PER_M3}{}",
                property(&part, 920, 6, "material name", mri)
            ),
            "its item is not a descriptive representation item",
        ),
        (
            property(
                &part,
                920,
                6,
                "material name",
                "DESCRIPTIVE_REPRESENTATION_ITEM('Steel','')",
            ),
            "its item states no material name in its description",
        ),
        (
            format!(
                "{KG_PER_M3}{}",
                property(&part, 930, 6, "density of part", dri)
            ),
            "its item is not a measure representation item",
        ),
        (
            format!(
                "{KG_PER_M3}{}",
                property(
                    &part,
                    930,
                    6,
                    "density of part",
                    "MEASURE_REPRESENTATION_ITEM('density measure',POSITIVE_RATIO_MEASURE(7850.),$)"
                )
            ),
            "its measure states no number and unit",
        ),
        (
            format!("{KG_PER_M3}{}", density_property(&part, 930, 6, 0.0)),
            "its density is not a positive number",
        ),
        (
            property(
                &part,
                920,
                6,
                "material name",
                "(DESCRIPTIVE_REPRESENTATION_ITEM('') REPRESENTATION_ITEM('material name'))",
            ),
            "its item states no material name in its description",
        ),
        (
            format!(
                "{KG_PER_M3}{}",
                property(
                    &part,
                    930,
                    6,
                    "density of part",
                    "(MEASURE_REPRESENTATION_ITEM() MEASURE_WITH_UNIT(POSITIVE_RATIO_MEASURE(7850.),$) REPRESENTATION_ITEM('density measure'))"
                )
            ),
            "its measure states no number and unit",
        ),
    ] {
        let (ir, unread) = decode(&extra);
        let property = if reason.starts_with("its unit")
            || reason.starts_with("its item is not a measure")
            || reason.starts_with("its measure")
            || reason.starts_with("its density")
        {
            930
        } else {
            920
        };
        assert_eq!(
            unread,
            [format!(
                "material property #{property} is not read: {reason}"
            )],
            "{extra}"
        );
        assert!(ir.model.mass_properties.is_empty(), "{extra}");
        assert!(ir.model.physical_materials.is_empty(), "{extra}");
    }
}

/// The messages of every loss of a decode of `part` with `extra`.
fn all_losses(part: &Part, extra: &str) -> Vec<String> {
    decode_inline(&format!("{}{extra}", part.records))
        .report()
        .losses
        .iter()
        .map(|loss| loss.message.clone())
        .collect()
}

#[test]
fn a_material_of_a_product_definition_subtype_is_read() {
    let mut part = part(&[CUBE]);
    let plain = "#6=PRODUCT_DEFINITION('design','',#4,#5);";
    assert!(part.records.contains(plain));
    part.records = part.records.replace(
        plain,
        "#6=PRODUCT_DEFINITION_WITH_ASSOCIATED_DOCUMENTS('design','',#4,#5,());",
    );
    let result = decode_inline(&format!(
        "{}{}",
        part.records,
        name_property(&part, 920, 6, "Steel")
    ));
    let ir = result.ir();
    assert_eq!(material_name(ir), Some("Steel"));
    assert_eq!(ir.model.mass_properties.len(), 1);
}

#[test]
fn one_density_in_two_units_reads_once() {
    let part = part(&[CUBE]);
    let second_unit = "#951=(MASS_UNIT() NAMED_UNIT(*) SI_UNIT($,.GRAM.));\n\
         #952=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.CENTI.,.METRE.));\n\
         #953=DERIVED_UNIT_ELEMENT(#951,1.);\n\
         #954=DERIVED_UNIT_ELEMENT(#952,-3.);\n\
         #955=DERIVED_UNIT((#953,#954));\n";
    let in_g_per_cm3 = |value: f64| {
        property(
            &part,
            940,
            6,
            "density of part",
            &format!("MEASURE_REPRESENTATION_ITEM('density measure',POSITIVE_RATIO_MEASURE({value:?}),#955)"),
        )
    };
    let (ir, unread) = decode(&format!(
        "{KG_PER_M3}{second_unit}{}{}",
        density_property(&part, 930, 6, 7850.0),
        in_g_per_cm3(7.85)
    ));
    assert!(unread.is_empty(), "{unread:?}");
    assert!((density_kg_per_mm3(&ir) - 7.85e-6).abs() < 1e-18);

    let (ir, unread) = decode(&format!(
        "{KG_PER_M3}{second_unit}{}{}",
        density_property(&part, 930, 6, 7850.0),
        in_g_per_cm3(2.7)
    ));
    let [message] = unread.as_slice() else {
        panic!("one loss: {unread:?}");
    };
    assert!(
        message.starts_with("material properties #930, #940 state different values"),
        "{message}"
    );
    assert!(ir.model.mass_properties.is_empty());
}

#[test]
fn a_property_read_beside_an_unread_one_is_named() {
    let part = part(&[CUBE]);
    let (ir, unread) = decode(&format!(
        "{}{}",
        name_property(&part, 920, 6, "Steel"),
        property(
            &part,
            940,
            6,
            "material name",
            "DESCRIPTIVE_REPRESENTATION_ITEM('Aluminum','')"
        )
    ));
    assert_eq!(material_name(&ir), Some("Steel"));
    let [unread_message, read_message] = unread.as_slice() else {
        panic!("two losses: {unread:?}");
    };
    assert_eq!(
        unread_message,
        "material property #940 is not read: its item states no material name in its description"
    );
    assert!(
        read_message.starts_with("material properties #920 of product definition ")
            && read_message
                .ends_with("are read beside the unread properties #940 of the same quantity"),
        "{read_message}"
    );
}

#[test]
fn an_item_set_with_another_member_is_not_one_item() {
    let part = part(&[CUBE]);
    let (ir, unread) = decode(&format!(
        "#920=PROPERTY_DEFINITION('material property','material name',#6);\n\
         #921=PROPERTY_DEFINITION_REPRESENTATION(#920,#922);\n\
         #922=REPRESENTATION('',(#923,$),#{});\n\
         #923=DESCRIPTIVE_REPRESENTATION_ITEM('Steel','Steel');\n",
        part.context
    ));
    assert_eq!(
        unread,
        ["material property #920 is not read: its representation has no single item"]
    );
    assert!(ir.model.physical_materials.is_empty());
}

#[test]
fn a_property_without_any_representation_is_reported() {
    let (ir, unread) =
        decode("#920=PROPERTY_DEFINITION('material property','material name',#6);\n");
    assert_eq!(
        unread,
        ["material property #920 is not read: it has no single property definition representation"]
    );
    assert!(ir.model.physical_materials.is_empty());
}

#[test]
fn the_records_of_a_conversion_based_mass_unit_are_read() {
    let part = part(&[CUBE]);
    let losses = all_losses(
        &part,
        &format!("{LB_PER_IN3}{}", density_property(&part, 930, 6, 0.1)),
    );
    assert!(
        !losses
            .iter()
            .any(|message| message.contains("MASS_MEASURE_WITH_UNIT")
                || message.contains("DIMENSIONAL_EXPONENTS")),
        "{losses:?}"
    );
}

#[test]
fn material_names_compare_exactly() {
    let part = part(&[CUBE]);
    let (ir, unread) = decode(&format!(
        "{}{}",
        name_property(&part, 920, 6, "Steel"),
        name_property(&part, 940, 6, "STEEL")
    ));
    let [message] = unread.as_slice() else {
        panic!("one loss: {unread:?}");
    };
    assert!(
        message.starts_with("material properties #920, #940 state different values"),
        "{message}"
    );
    assert!(ir.model.physical_materials.is_empty());
}

#[test]
fn densities_agree_only_when_every_two_agree() {
    let part = part(&[CUBE]);
    let (ir, unread) = decode(&format!(
        "{KG_PER_M3}{}{}{}",
        density_property(&part, 930, 6, 1000.0),
        density_property(&part, 940, 6, 1_000.000_000_000_9),
        density_property(&part, 950, 6, 999.999_999_999_1)
    ));
    let [message] = unread.as_slice() else {
        panic!("one loss: {unread:?}");
    };
    assert!(
        message.starts_with("material properties #930, #940, #950 state different values"),
        "{message}"
    );
    assert!(ir.model.mass_properties.is_empty());
}

#[test]
fn a_conversion_based_unit_without_the_mass_kind_is_no_mass_unit() {
    let part = part(&[CUBE]);
    let length_kind = LB_PER_IN3.replace(
        "#901=(CONVERSION_BASED_UNIT('POUND',#910) MASS_UNIT() NAMED_UNIT(#911));",
        "#901=(CONVERSION_BASED_UNIT('POUND',#910) LENGTH_UNIT() NAMED_UNIT(#911));",
    );
    assert_ne!(length_kind, LB_PER_IN3);
    let (ir, unread) = decode(&format!(
        "{length_kind}{}",
        density_property(&part, 930, 6, 0.1)
    ));
    assert_eq!(
        unread,
        ["material property #930 is not read: its unit is not one mass unit over the cube of one length unit"]
    );
    assert!(ir.model.mass_properties.is_empty());
}
