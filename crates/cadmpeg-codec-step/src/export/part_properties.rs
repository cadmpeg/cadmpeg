// SPDX-License-Identifier: Apache-2.0
//! The properties of a part: its BOM properties, written as user-defined
//! attributes that a `GENERAL_PROPERTY` of the same name marks, the attributes
//! that the reader takes from that form, and the name and the density of its
//! material, written as CAx-IF material properties.

use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue};
use cadmpeg_ir::physics::material_data::{
    MaterialAxes, MaterialBasis, MaterialConditions, MaterialProperty, MaterialValue,
};
use cadmpeg_ir::physics::{MassProperties, PhysicalMaterial, PhysicsTarget, PrincipalInertia};

use super::charges::{Charged, Charges};
use super::Builder;
use crate::loss::{told, StepLossCode};
use crate::writer::{string, Emitter, Ref};
use crate::StepSchema;

/// The property names that the reader does not take as those of an attribute.
const RESERVED_NAMES: [&str; 4] = [
    "semantic text",
    "geometric validation property",
    "attribute validation property",
    "material property",
];

/// The namespace of the attributes that the reader takes from user-defined
/// attributes of parts.
const USER_ATTRIBUTE: &str = "step:data:user_attribute#";

impl Charged for MassProperties {
    const NOUN: &'static str = "mass property record(s)";
    const OMITTED: StepLossCode = StepLossCode::MaterialPropertyNotWritten;
    const REDUCED: StepLossCode = StepLossCode::MaterialPropertyNotWritten;
    const ASSUMED: StepLossCode = StepLossCode::MaterialPropertyNotWritten;

    fn id(&self) -> &str {
        self.id.as_str()
    }
}

impl Charged for PhysicalMaterial {
    const NOUN: &'static str = "material record(s)";
    const OMITTED: StepLossCode = StepLossCode::MaterialPropertyNotWritten;
    const REDUCED: StepLossCode = StepLossCode::MaterialPropertyNotWritten;
    const ASSUMED: StepLossCode = StepLossCode::MaterialPropertyNotWritten;

    fn id(&self) -> &str {
        self.id.as_str()
    }
}

impl Builder<'_> {
    /// Writes the BOM properties and the material of each written product
    /// definition, and charges what has no form.
    pub(super) fn emit_part_properties(&mut self, context: Ref) {
        self.emitter.write_for(None);
        self.emit_bom_properties(context);
        self.emit_user_attributes(context);
        self.emit_materials(context);
    }

    /// The `PRODUCT_DEFINITION`s of the definition `id` of the document.
    fn written_definitions(&self, id: &str) -> Vec<Ref> {
        if let Some(written) = self.definition_refs.get(id) {
            return written.clone();
        }
        let definitions = &self.ir.model.product_definitions;
        let document =
            !self.states_structure && definitions.len() == 1 && definitions[0].id.as_str() == id;
        document
            .then_some(self.default_product_definition)
            .flatten()
            .into_iter()
            .collect()
    }

    fn emit_bom_properties(&mut self, context: Ref) {
        let ir = self.ir;
        let mut omitted = BTreeMap::<&'static str, Vec<String>>::new();
        for definition in &ir.model.product_definitions {
            let id = definition.id.as_str();
            let written = self.written_definitions(id);
            for (name, value) in &definition.bom_properties {
                let name = name.as_str();
                let refusal = self
                    .attribute_refusal(name, &written)
                    .or_else(|| value.trim().is_empty().then_some("their value is empty"));
                match refusal {
                    Some(why) => omitted
                        .entry(why)
                        .or_default()
                        .push(format!("'{name}' of '{id}'")),
                    None => {
                        for definition in &written {
                            let item = self.emitter.emit(
                                "DESCRIPTIVE_REPRESENTATION_ITEM",
                                &format!("'',{}", string(value)),
                            );
                            self.emit_part_attribute(name, *definition, item, context);
                        }
                    }
                }
            }
        }
        for (why, properties) in omitted {
            self.losses.extend(told(
                StepLossCode::ProductBomPropertyOmitted,
                "product BOM property value(s)",
                &format!("were not represented in STEP; {why}"),
                properties,
            ));
        }
    }

    /// Writes each user-defined attribute of a part that was read from STEP and
    /// whose value has a form without a unit. An attribute of another format is
    /// a record of that format, not a property of the part.
    fn emit_user_attributes(&mut self, context: Ref) {
        let ir = self.ir;
        for attribute in &ir.model.attributes {
            let Some(AttributeTarget::ProductDefinition(definition)) = attribute.target.current()
            else {
                continue;
            };
            let name = attribute.name.as_str();
            if !attribute.id.as_str().starts_with(USER_ATTRIBUTE) || name.trim().is_empty() {
                continue;
            }
            let (entity, value) = match &attribute.values[..] {
                [Some(AttributeValue::String(text))] => {
                    ("DESCRIPTIVE_REPRESENTATION_ITEM", string(text))
                }
                [Some(AttributeValue::Integer(count))] => (
                    "VALUE_REPRESENTATION_ITEM",
                    format!("COUNT_MEASURE({count})"),
                ),
                [Some(AttributeValue::Float(number))] => (
                    "VALUE_REPRESENTATION_ITEM",
                    format!("NUMERIC_MEASURE({})", Emitter::real(number.get())),
                ),
                _ => continue,
            };
            let written = self.written_definitions(definition.as_str());
            if self.attribute_refusal(name, &written).is_some() {
                continue;
            }
            for definition in written {
                let item = self.emitter.emit(entity, &format!("'',{value}"));
                self.emit_part_attribute(name, definition, item, context);
            }
            self.written_attributes
                .insert(attribute.id.as_str().to_owned());
        }
    }

    /// Why no attribute `name` of the definitions `written` is written.
    fn attribute_refusal(&self, name: &str, written: &[Ref]) -> Option<&'static str> {
        if self.schema == StepSchema::Ap203Edition1 {
            Some("AP203 edition 1 has no general property")
        } else if written.is_empty() {
            Some("their product definition is not written")
        } else if RESERVED_NAMES
            .iter()
            .any(|reserved| name.trim().eq_ignore_ascii_case(reserved))
        {
            Some("STEP practice gives their name another meaning")
        } else {
            None
        }
    }

    /// The attribute `name` of `definition` with the value of `item`.
    fn emit_part_attribute(&mut self, name: &str, definition: Ref, item: Ref, context: Ref) {
        let general = self
            .emitter
            .emit("GENERAL_PROPERTY", &format!("'',{},$", string(name)));
        let property = self.emit_property(name, "$", definition, item, context);
        self.emitter.emit(
            "GENERAL_PROPERTY_ASSOCIATION",
            &format!("'',$,{general},{property}"),
        );
    }

    /// The property `name` of `definition`, which a representation of the one
    /// item `item` states.
    fn emit_property(
        &mut self,
        name: &str,
        description: &str,
        definition: Ref,
        item: Ref,
        context: Ref,
    ) -> Ref {
        let property = self.emitter.emit(
            "PROPERTY_DEFINITION",
            &format!("{},{description},{definition}", string(name)),
        );
        let representation = self
            .emitter
            .emit("REPRESENTATION", &format!("'',({item}),{context}"));
        self.emitter.emit(
            "PROPERTY_DEFINITION_REPRESENTATION",
            &format!("{property},{representation}"),
        );
        property
    }

    fn emit_materials(&mut self, context: Ref) {
        let ir = self.ir;
        let supports_rich = self.schema.supports_mass_property_records();
        let materials = ir.model.physical_materials.iter();
        let materials = materials
            .map(|material| (material.id.as_str(), material))
            .collect::<HashMap<_, _>>();
        let mut charges = Charges::default();
        let mut stated = HashSet::new();
        let mut named = HashSet::new();
        let mut units = MaterialUnits::default();
        for mass in &ir.model.mass_properties {
            let material = mass.material.as_ref();
            let material = material.and_then(|material| materials.get(material.as_str()).copied());
            let has_rich_material_data = supports_rich
                && material.is_some_and(|material| {
                    material.data.as_ref().is_some_and(|data| {
                        data.properties.iter().any(|prop| {
                            matches!(prop.value, MaterialValue::ThermalExpansion { .. })
                        })
                    })
                });
            let has_material_value = material.is_some_and(|material| {
                material.density.is_some()
                    || material
                        .name
                        .as_deref()
                        .is_some_and(|name| !name.trim().is_empty())
                    || has_rich_material_data
            });
            let of_material = mass.density.is_some() || has_material_value;
            let definition = match self.material_definitions(mass) {
                Ok((definition, _)) if of_material && !stated.insert(definition) => {
                    Err("another record states the material of their product definition")
                }
                other => other,
            };
            let written = match definition {
                Ok((_, written)) => written,
                Err(why) => {
                    charges.not_written(mass, why);
                    continue;
                }
            };
            self.emit_material(mass, material, &written, context, &mut units);
            if has_material_value {
                named.extend(material.map(|material| material.id.as_str()));
            } else if mass.material.is_some() {
                charges.reduced(
                    mass,
                    "their material, which has no name or density to write",
                );
            }
            let general = material.and_then(|material| material.density);
            if mass.density.is_some() && general.is_some() && mass.density != general {
                charges.reduced(
                    mass,
                    "the density of their material, from which that of the part differs",
                );
            }
            if !supports_rich {
                for (states, what) in [
                    (
                        mass.mass.is_some(),
                        "their mass (with unit); target profile lacks mass property records",
                    ),
                    (
                        mass.center_of_mass.is_some(),
                        "their centre of mass (reference point/frame); target profile lacks mass property records",
                    ),
                    (
                        mass.inertia.is_some(),
                        "their moments of inertia (unit and principal frame); target profile lacks mass property records",
                    ),
                ] {
                    if states {
                        charges.reduced(mass, what);
                    }
                }
            }
        }
        self.charge(&charges);
        let mut charges = Charges::default();
        for material in &ir.model.physical_materials {
            if !named.contains(material.id.as_str()) {
                charges.not_written(material, "no written product definition is made of them");
                continue;
            }
            let name = material.name.as_deref();
            if name.is_some_and(|name| name.trim().is_empty()) {
                charges.reduced(material, "their empty material name");
            }
            if material.static_friction.is_some()
                || material.dynamic_friction.is_some()
                || material.restitution.is_some()
            {
                charges.reduced(material, "their coefficients of friction and restitution");
            }
            if let Some(data) = material.data.as_deref() {
                let mut unsupported_data = false;
                for prop in &data.properties {
                    let is_cte = matches!(prop.value, MaterialValue::ThermalExpansion { .. });
                    if is_cte && supports_rich {
                        if !has_temperature_condition(&prop.conditions) {
                            charges.reduced(
                                material,
                                "the temperature applicability condition of their thermal expansion property, which is absent",
                            );
                        }
                    } else if is_cte {
                        charges.reduced(
                            material,
                            "their thermal expansion tensor, frame, or environment condition; target profile lacks material environment condition records",
                        );
                    } else {
                        unsupported_data = true;
                    }
                }
                if unsupported_data {
                    charges.reduced(
                        material,
                        "engineering material data properties without a STEP representation",
                    );
                }
            }
        }
        self.charge(&charges);
    }

    /// The definition of the document that `mass` describes, and its
    /// `PRODUCT_DEFINITION`s.
    fn material_definitions<'m>(
        &self,
        mass: &'m MassProperties,
    ) -> Result<(&'m str, Vec<Ref>), &'static str> {
        if self.schema == StepSchema::Ap203Edition1 {
            return Err("AP203 edition 1 lacks material property, unit, frame, condition, and owner records");
        }
        let target = &mass.target;
        let PhysicsTarget::Definition { definition } = &target.entity else {
            return Err("their target owner is not a product definition");
        };
        if target.current().is_none() {
            return Err("their target owner is one instance or one state of a product definition");
        }
        let written = self.written_definitions(definition.as_str());
        if written.is_empty() {
            return Err("their product definition owner is not written");
        }
        Ok((definition.as_str(), written))
    }

    /// The name of `material`, the density of `mass` or else of `material`,
    /// and (on schemas supporting mass property records) mass, centre of mass,
    /// moments of inertia with frame, and directional thermal expansion with
    /// environment applicability interval, as properties of each of
    /// `definitions`.
    fn emit_material(
        &mut self,
        mass: &MassProperties,
        material: Option<&PhysicalMaterial>,
        definitions: &[Ref],
        context: Ref,
        units: &mut MaterialUnits,
    ) {
        const PROPERTY: &str = "material property";
        let name = material.and_then(|material| material.name.as_deref());
        let name = name.filter(|name| !name.trim().is_empty());
        let density = cadmpeg_ir::physics::effective_density(mass, material);
        let supports_rich = self.schema.supports_mass_property_records();
        for definition in definitions {
            if let Some(name) = name {
                let name = string(name);
                let item = self
                    .emitter
                    .emit("DESCRIPTIVE_REPRESENTATION_ITEM", &format!("{name},{name}"));
                self.emit_property(PROPERTY, "'material name'", *definition, item, context);
            }
            if let Some(density) = density {
                let unit = self.density_unit(units);
                let item = self.emitter.emit(
                    "MEASURE_REPRESENTATION_ITEM",
                    &format!(
                        "'density measure',POSITIVE_RATIO_MEASURE({}),{unit}",
                        Emitter::real(density.get())
                    ),
                );
                self.emit_property(PROPERTY, "'density of part'", *definition, item, context);
            }
            if !supports_rich {
                continue;
            }
            if let Some(value) = mass.mass {
                let unit = self.mass_unit(units);
                let item = self.emitter.emit(
                    "MEASURE_REPRESENTATION_ITEM",
                    &format!(
                        "'mass measure',MASS_MEASURE({}),{unit}",
                        Emitter::real(value.get())
                    ),
                );
                self.emit_property(PROPERTY, "'mass of part'", *definition, item, context);
            }
            if let Some(center) = mass.center_of_mass {
                let pt = center.get();
                let item = self.emitter.named_coordinates(
                    "CARTESIAN_POINT",
                    "centre of mass",
                    [pt.x, pt.y, pt.z],
                );
                self.emit_property(PROPERTY, "'centre of mass'", *definition, item, context);
            }
            if let Some(inertia) = &mass.inertia {
                self.emit_inertia(PROPERTY, *definition, inertia, context, units);
            }
            if let Some(data) = material.and_then(|m| m.data.as_deref()) {
                for property in &data.properties {
                    if matches!(property.value, MaterialValue::ThermalExpansion { .. }) {
                        self.emit_thermal_expansion(
                            PROPERTY,
                            *definition,
                            property,
                            context,
                            units,
                        );
                    }
                }
            }
        }
    }

    fn emit_inertia(
        &mut self,
        property_name: &str,
        definition: Ref,
        inertia: &PrincipalInertia,
        context: Ref,
        units: &mut MaterialUnits,
    ) {
        let unit = self.inertia_unit(units);
        let mut items = Vec::with_capacity(4);
        for (idx, moment) in inertia.moments.iter().enumerate() {
            items.push(self.emitter.emit(
                "MEASURE_REPRESENTATION_ITEM",
                &format!(
                    "'principal moment {}',NUMERIC_MEASURE({}),{unit}",
                    idx + 1,
                    Emitter::real(moment.get())
                ),
            ));
        }
        if let Some(axes) = inertia.axes {
            let m = axes.affine_rows();
            let x_dir = [m[0][0], m[1][0], m[2][0]];
            let z_dir = [m[0][2], m[1][2], m[2][2]];
            let origin = self
                .emitter
                .named_coordinates("CARTESIAN_POINT", "", [0.0, 0.0, 0.0]);
            let z_axis = self.emitter.named_coordinates("DIRECTION", "", z_dir);
            let x_axis = self.emitter.named_coordinates("DIRECTION", "", x_dir);
            let placement = self.emitter.emit(
                "AXIS2_PLACEMENT_3D",
                &format!("'principal axes',{origin},{z_axis},{x_axis}"),
            );
            items.push(placement);
        }
        let item_list = items
            .into_iter()
            .map(|r| r.to_string())
            .collect::<Vec<_>>()
            .join(",");
        let property = self.emitter.emit(
            "PROPERTY_DEFINITION",
            &format!(
                "{},'moments of inertia',{definition}",
                string(property_name)
            ),
        );
        let representation = self.emitter.emit(
            "REPRESENTATION",
            &format!("'moments of inertia',({item_list}),{context}"),
        );
        self.emitter.emit(
            "PROPERTY_DEFINITION_REPRESENTATION",
            &format!("{property},{representation}"),
        );
    }

    fn emit_thermal_expansion(
        &mut self,
        property_name: &str,
        definition: Ref,
        property: &MaterialProperty,
        context: Ref,
        units: &mut MaterialUnits,
    ) {
        let MaterialValue::ThermalExpansion { axes, expansion } = property.value else {
            return;
        };
        let unit = self.inv_kelvin_unit(units);
        let mut items = Vec::with_capacity(3);
        for (idx, coeff) in expansion.iter().enumerate() {
            items.push(self.emitter.emit(
                "MEASURE_REPRESENTATION_ITEM",
                &format!(
                    "'thermal expansion {}',NUMERIC_MEASURE({}),{unit}",
                    idx + 1,
                    Emitter::real(coeff.get())
                ),
            ));
        }
        let item_list = items
            .into_iter()
            .map(|r| r.to_string())
            .collect::<Vec<_>>()
            .join(",");
        let axes_tag = match axes {
            MaterialAxes::Principal => "principal",
            MaterialAxes::WoodGrain => "wood_grain",
        };
        let description = format_property_metadata(property.source.as_deref(), property.basis);
        let desc_field = description.as_deref().map_or_else(
            || "'thermal expansion'".to_owned(),
            |meta| string(&format!("thermal expansion;{meta}")),
        );
        let prop_def = self.emitter.emit(
            "PROPERTY_DEFINITION",
            &format!("{},{desc_field},{definition}", string(property_name)),
        );
        let rep = self.emitter.emit(
            "REPRESENTATION",
            &format!("'thermal expansion:{axes_tag}',({item_list}),{context}"),
        );
        self.emitter.emit(
            "PROPERTY_DEFINITION_REPRESENTATION",
            &format!("{prop_def},{rep}"),
        );

        let mut env_items = Vec::new();
        let kelvin = self.kelvin_unit(units);
        match property.conditions.temperature_range {
            Some([low, high]) if low.is_some() || high.is_some() => {
                if let Some(low) = low {
                    env_items.push(self.emitter.emit(
                        "MEASURE_REPRESENTATION_ITEM",
                        &format!(
                            "'min temperature',THERMODYNAMIC_TEMPERATURE_MEASURE({}),{kelvin}",
                            Emitter::real(low.get())
                        ),
                    ));
                }
                if let Some(high) = high {
                    env_items.push(self.emitter.emit(
                        "MEASURE_REPRESENTATION_ITEM",
                        &format!(
                            "'max temperature',THERMODYNAMIC_TEMPERATURE_MEASURE({}),{kelvin}",
                            Emitter::real(high.get())
                        ),
                    ));
                }
            }
            _ => {
                if let Some(point) = property.conditions.temperature {
                    env_items.push(self.emitter.emit(
                        "MEASURE_REPRESENTATION_ITEM",
                        &format!(
                            "'temperature',THERMODYNAMIC_TEMPERATURE_MEASURE({}),{kelvin}",
                            Emitter::real(point.get())
                        ),
                    ));
                }
            }
        }
        if !env_items.is_empty() {
            let env_list = env_items
                .into_iter()
                .map(|r| r.to_string())
                .collect::<Vec<_>>()
                .join(",");
            let env_rep = self.emitter.emit(
                "REPRESENTATION",
                &format!("'temperature interval',({env_list}),{context}"),
            );
            let rel_desc = description
                .as_deref()
                .map_or_else(|| "''".to_owned(), string);
            self.emitter.emit(
                "REPRESENTATION_RELATIONSHIP",
                &format!("'applicability interval',{rel_desc},{env_rep},{rep}"),
            );
        }
    }

    /// The kilogram, written once.
    fn mass_unit(&mut self, units: &mut MaterialUnits) -> Ref {
        if let Some(unit) = units.mass {
            return unit;
        }
        let unit = self.emitter.emit_raw(
            "MASS_UNIT",
            "( MASS_UNIT() NAMED_UNIT(*) SI_UNIT(.KILO.,.GRAM.) )",
        );
        units.mass = Some(unit);
        unit
    }

    /// The kilogram for each cubic millimetre, written once.
    fn density_unit(&mut self, units: &mut MaterialUnits) -> Ref {
        if let Some(unit) = units.density {
            return unit;
        }
        let mass = self.mass_unit(units);
        let length = self.emit_length_unit();
        let unit = self.emit_derived_unit(&[(mass, 1), (length, -3)]);
        units.density = Some(unit);
        unit
    }

    /// The kilogram square millimetre, written once.
    fn inertia_unit(&mut self, units: &mut MaterialUnits) -> Ref {
        if let Some(unit) = units.inertia {
            return unit;
        }
        let mass = self.mass_unit(units);
        let length = self.emit_length_unit();
        let unit = self.emit_derived_unit(&[(mass, 1), (length, 2)]);
        units.inertia = Some(unit);
        unit
    }

    /// The kelvin, written once.
    fn kelvin_unit(&mut self, units: &mut MaterialUnits) -> Ref {
        if let Some(unit) = units.kelvin {
            return unit;
        }
        let unit = self.emitter.emit_raw(
            "THERMODYNAMIC_TEMPERATURE_UNIT",
            "( NAMED_UNIT(*) SI_UNIT($,.KELVIN.) THERMODYNAMIC_TEMPERATURE_UNIT() )",
        );
        units.kelvin = Some(unit);
        unit
    }

    /// The reciprocal kelvin (`K^-1`), written once.
    fn inv_kelvin_unit(&mut self, units: &mut MaterialUnits) -> Ref {
        if let Some(unit) = units.inv_kelvin {
            return unit;
        }
        let kelvin = self.kelvin_unit(units);
        let unit = self.emit_derived_unit(&[(kelvin, -1)]);
        units.inv_kelvin = Some(unit);
        unit
    }
}

#[derive(Default)]
struct MaterialUnits {
    mass: Option<Ref>,
    density: Option<Ref>,
    inertia: Option<Ref>,
    kelvin: Option<Ref>,
    inv_kelvin: Option<Ref>,
}

fn has_temperature_condition(conditions: &MaterialConditions) -> bool {
    conditions.temperature.is_some()
        || conditions
            .temperature_range
            .is_some_and(|range| range.iter().any(Option::is_some))
}

fn format_property_metadata(source: Option<&str>, basis: Option<MaterialBasis>) -> Option<String> {
    let mut parts = Vec::new();
    if let Some(source) = source.filter(|s| !s.trim().is_empty()) {
        parts.push(format!("source={source}"));
    }
    if let Some(basis) = basis {
        let name = match basis {
            MaterialBasis::Minimum => "minimum",
            MaterialBasis::Typical => "typical",
            MaterialBasis::Nominal => "nominal",
            MaterialBasis::Characteristic => "characteristic",
            MaterialBasis::ABasis => "a_basis",
            MaterialBasis::BBasis => "b_basis",
            MaterialBasis::Maximum => "maximum",
        };
        parts.push(format!("basis={name}"));
    }
    (!parts.is_empty()).then(|| parts.join(";"))
}
