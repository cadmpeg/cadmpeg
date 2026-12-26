// SPDX-License-Identifier: Apache-2.0
//! The properties of a part: its BOM properties, written as user-defined
//! attributes that a `GENERAL_PROPERTY` of the same name marks, the attributes
//! that the reader takes from that form, and the name and the density of its
//! material, written as CAx-IF material properties.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue};
use cadmpeg_ir::physics::{MassProperties, PhysicalMaterial, PhysicsTarget};

use super::Builder;
use crate::loss::StepLossCode;
use crate::writer::{refs, string, Emitter, Ref};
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

/// The records that are not written, or written in part, by what is lost.
#[derive(Default)]
struct Charges<'a>(BTreeMap<&'static str, BTreeSet<&'a str>>);

impl<'a> Charges<'a> {
    fn add(&mut self, what: &'static str, id: &'a str) {
        self.0.entry(what).or_default().insert(id);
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
            self.loss(
                StepLossCode::ProductBomPropertyOmitted,
                format!(
                    "{} product BOM property value(s) were not represented in STEP; {why}: {}",
                    properties.len(),
                    properties.join(", ")
                ),
            );
        }
    }

    /// Writes each user-defined attribute of a part that was read from STEP and
    /// whose value has a form without a unit. An attribute of another format is
    /// a record of that format, not a property of the part.
    fn emit_user_attributes(&mut self, context: Ref) {
        let ir = self.ir;
        for attribute in &ir.model.attributes {
            let target = &attribute.target;
            let AttributeTarget::ProductDefinition(definition) = &target.entity else {
                continue;
            };
            let name = attribute.name.as_str();
            if !attribute.id.as_str().starts_with(USER_ATTRIBUTE)
                || target.path.is_some()
                || target.state.is_some()
                || name.trim().is_empty()
            {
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
        let materials = ir.model.physical_materials.iter();
        let materials = materials
            .map(|material| (material.id.as_str(), material))
            .collect::<HashMap<_, _>>();
        let mut charges = Charges::default();
        let mut stated = HashSet::new();
        let mut named = HashSet::new();
        let mut unit = None;
        for mass in &ir.model.mass_properties {
            let id = mass.id.as_str();
            let material = mass.material.as_ref();
            let material = material.and_then(|material| materials.get(material.as_str()).copied());
            let has_material_value = material.is_some_and(|material| {
                material.density.is_some()
                    || material
                        .name
                        .as_deref()
                        .is_some_and(|name| !name.trim().is_empty())
            });
            let of_material = mass.density.is_some() || has_material_value;
            let definition = match self.material_definitions(mass) {
                Ok((definition, _)) if of_material && !stated.insert(definition) => {
                    Err("were not written to STEP; another record states the material of their product definition")
                }
                other => other,
            };
            let written = match definition {
                Ok((_, written)) => written,
                Err(why) => {
                    charges.add(why, id);
                    continue;
                }
            };
            self.emit_material(mass, material, &written, context, &mut unit);
            if has_material_value {
                named.extend(material.map(|material| material.id.as_str()));
            } else if mass.material.is_some() {
                charges.add("refer to a material without a writable name or density", id);
            }
            let general = material.and_then(|material| material.density);
            if mass.density.is_some() && general.is_some() && mass.density != general {
                charges.add(
                    "were written to STEP without the density of their material, \
                     from which that of the part differs",
                    id,
                );
            }
            for (states, what) in [
                (
                    mass.mass.is_some(),
                    "state a mass, which was not written to STEP",
                ),
                (
                    mass.center_of_mass.is_some(),
                    "state a centre of mass, which was not written to STEP",
                ),
                (
                    mass.inertia.is_some(),
                    "state moments of inertia, which were not written to STEP",
                ),
            ] {
                if states {
                    charges.add(what, id);
                }
            }
        }
        for material in &ir.model.physical_materials {
            let id = material.id.as_str();
            if named.contains(id) {
                if material
                    .name
                    .as_deref()
                    .is_some_and(|name| name.trim().is_empty())
                {
                    charges.add("were written to STEP without their empty material name", id);
                }
                if material.static_friction.is_some()
                    || material.dynamic_friction.is_some()
                    || material.restitution.is_some()
                {
                    charges.add(
                        "were written to STEP without their coefficients of friction and restitution",
                        id,
                    );
                }
            } else {
                charges.add(
                    "were not written to STEP; no written product definition is made of them",
                    id,
                );
            }
        }
        for (what, ids) in charges.0 {
            self.loss(
                StepLossCode::MaterialPropertyNotWritten,
                format!(
                    "{} material or mass property record(s) {what}: {}",
                    ids.len(),
                    super::pmi::listed(ids)
                ),
            );
        }
    }

    /// The definition of the document that `mass` describes, and its
    /// `PRODUCT_DEFINITION`s.
    fn material_definitions<'m>(
        &self,
        mass: &'m MassProperties,
    ) -> Result<(&'m str, Vec<Ref>), &'static str> {
        if self.schema == StepSchema::Ap203Edition1 {
            return Err("were not written to STEP; AP203 edition 1 has no material property");
        }
        let target = &mass.target;
        let PhysicsTarget::Definition { definition } = &target.entity else {
            return Err("were not written to STEP; their target is no product definition");
        };
        if target.path.is_some() || target.state.is_some() {
            return Err(
                "were not written to STEP; their target is one instance or one state of a product definition",
            );
        }
        let written = self.written_definitions(definition.as_str());
        if written.is_empty() {
            return Err("were not written to STEP; their product definition is not written");
        }
        Ok((definition.as_str(), written))
    }

    /// The name of `material`, and the density of `mass` or else of
    /// `material`, as properties of each of `definitions`.
    fn emit_material(
        &mut self,
        mass: &MassProperties,
        material: Option<&PhysicalMaterial>,
        definitions: &[Ref],
        context: Ref,
        unit: &mut Option<Ref>,
    ) {
        const PROPERTY: &str = "material property";
        let name = material.and_then(|material| material.name.as_deref());
        let name = name.filter(|name| !name.trim().is_empty());
        let density = mass.density.or_else(|| material?.density);
        for definition in definitions {
            if let Some(name) = name {
                let name = string(name);
                let item = self
                    .emitter
                    .emit("DESCRIPTIVE_REPRESENTATION_ITEM", &format!("{name},{name}"));
                self.emit_property(PROPERTY, "'material name'", *definition, item, context);
            }
            if let Some(density) = density {
                let unit = self.density_unit(unit);
                let item = self.emitter.emit(
                    "MEASURE_REPRESENTATION_ITEM",
                    &format!(
                        "'density measure',POSITIVE_RATIO_MEASURE({}),{unit}",
                        Emitter::real(density.get())
                    ),
                );
                self.emit_property(PROPERTY, "'density of part'", *definition, item, context);
            }
        }
    }

    /// The kilogram for each cubic millimetre, written once.
    fn density_unit(&mut self, slot: &mut Option<Ref>) -> Ref {
        if let Some(unit) = *slot {
            return unit;
        }
        let mass = self.emitter.emit_raw(
            "MASS_UNIT",
            "( MASS_UNIT() NAMED_UNIT(*) SI_UNIT(.KILO.,.GRAM.) )",
        );
        let length = self.emit_length_unit();
        let elements = [(mass, "1."), (length, "-3.")].map(|(unit, exponent)| {
            self.emitter
                .emit("DERIVED_UNIT_ELEMENT", &format!("{unit},{exponent}"))
        });
        let unit = self.emitter.emit("DERIVED_UNIT", &refs(&elements));
        *slot = Some(unit);
        unit
    }
}
