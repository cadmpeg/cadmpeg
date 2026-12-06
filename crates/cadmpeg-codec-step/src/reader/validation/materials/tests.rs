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

/// Kilograms per square metre: not a density.
const KG_PER_M2: &str = "#901=(MASS_UNIT() NAMED_UNIT(*) SI_UNIT(.KILO.,.GRAM.));\n\
     #902=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT($,.METRE.));\n\
     #903=DERIVED_UNIT_ELEMENT(#901,1.);\n\
     #904=DERIVED_UNIT_ELEMENT(#902,-2.);\n\
     #905=DERIVED_UNIT((#903,#904));\n";

/// A `'material name'` property `#property` of `definition` naming `name`.
fn name_property(part: &Part, property: u64, definition: u64, name: &str) -> String {
    format!(
        "#{property}=PROPERTY_DEFINITION('material property','material name',#{definition});\n\
         #{relation}=PROPERTY_DEFINITION_REPRESENTATION(#{property},#{representation});\n\
         #{representation}=REPRESENTATION('material name',(#{item}),#{context});\n\
         #{item}=DESCRIPTIVE_REPRESENTATION_ITEM('{name}','{name}');\n",
        relation = property + 1,
        representation = property + 2,
        item = property + 3,
        context = part.context,
    )
}

/// A `'density of part'` property `#property` of `definition` stating
/// `value` in the derived unit `#905` of `unit`.
fn density_property(part: &Part, property: u64, definition: u64, value: f64, unit: &str) -> String {
    format!(
        "{unit}#{property}=PROPERTY_DEFINITION('material property','density of part',#{definition});\n\
         #{relation}=PROPERTY_DEFINITION_REPRESENTATION(#{property},#{representation});\n\
         #{representation}=REPRESENTATION('density',(#{item}),#{context});\n\
         #{item}=MEASURE_REPRESENTATION_ITEM('density measure',POSITIVE_RATIO_MEASURE({value:?}),#905);\n",
        relation = property + 1,
        representation = property + 2,
        item = property + 3,
        context = part.context,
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

fn density_kg_per_mm3(ir: &CadIr) -> f64 {
    only_mass(ir).density.expect("a density").get()
}

#[test]
fn a_part_states_its_material_name_and_density() {
    let part = part(&[CUBE]);
    let (ir, unread) = decode(&format!(
        "{}{}",
        name_property(&part, 910, 6, "Steel"),
        density_property(&part, 920, 6, 7850.0, KG_PER_M3)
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

#[test]
fn a_density_converts_by_its_derived_unit() {
    for (unit, value, expected) in [
        (KG_PER_M3, 2700.0, 2.7e-6),
        (G_PER_CM3, 2.7, 2.7e-6),
        (KG_PER_IN3, 0.1, 0.1 / (25.4 * 25.4 * 25.4)),
    ] {
        let part = part(&[CUBE]);
        let (ir, unread) = decode(&density_property(&part, 920, 6, value, unit));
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
fn a_density_in_another_unit_stays_unread() {
    let part = part(&[CUBE]);
    let (ir, unread) = decode(&format!(
        "{}{}",
        name_property(&part, 910, 6, "Steel"),
        density_property(&part, 920, 6, 7850.0, KG_PER_M2)
    ));
    assert_eq!(
        unread,
        [
            "material property #920 is not read: its unit is not one mass unit over the cube of \
          one length unit"
        ]
    );
    assert_eq!(only_mass(&ir).density, None);
    assert_eq!(ir.model.physical_materials.len(), 1);
}

#[test]
fn two_names_of_one_definition_leave_its_material_unread() {
    let part = part(&[CUBE]);
    let (ir, unread) = decode(&format!(
        "{}{}",
        name_property(&part, 910, 6, "Steel"),
        name_property(&part, 930, 6, "Aluminum")
    ));
    assert_eq!(
        unread,
        [
            "material properties #910, #930 state the same quantity of product definition #6; \
          none is read"
        ]
    );
    assert!(ir.model.physical_materials.is_empty());
    assert!(ir.model.mass_properties.is_empty());
}

#[test]
fn a_material_of_a_shape_is_not_read() {
    let part = part(&[CUBE]);
    let (ir, unread) = decode(&name_property(&part, 910, 7, "Steel"));
    assert_eq!(
        unread,
        ["material property #910 is not read: its definition is not a product definition"]
    );
    assert!(ir.model.physical_materials.is_empty());
}
