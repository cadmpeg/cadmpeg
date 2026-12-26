// SPDX-License-Identifier: Apache-2.0
//! The rules of the AP242 schema that the records of PMI must satisfy.

use std::collections::{BTreeMap, BTreeSet};

use super::{is, references, Parameter};
use crate::parse::{Exchange, RawRecord};

#[rustfmt::skip]
const ENTITIES: &[(&str, usize, &[&str])] = &[
    ("ALL_AROUND_SHAPE_ASPECT", 0, &["CONTINUOUS_SHAPE_ASPECT"]),
    ("ANGULAR_LOCATION", 1, &["DIMENSIONAL_LOCATION"]),
    ("ANGULAR_SIZE", 1, &["DIMENSIONAL_SIZE"]),
    ("ANGULARITY_TOLERANCE", 0, &["GEOMETRIC_TOLERANCE_WITH_DATUM_REFERENCE"]),
    ("ANNOTATION_CURVE_OCCURRENCE", 0, &["ANNOTATION_OCCURRENCE"]),
    ("ANNOTATION_OCCURRENCE", 0, &["STYLED_ITEM"]),
    ("ANNOTATION_PLANE", 1, &["ANNOTATION_OCCURRENCE", "GEOMETRIC_REPRESENTATION_ITEM"]),
    ("ANNOTATION_TEXT_OCCURRENCE", 0, &["ANNOTATION_OCCURRENCE"]),
    ("ASSEMBLY_COMPONENT_USAGE", 1, &["PRODUCT_DEFINITION_USAGE"]),
    ("BOUNDED_CURVE", 0, &["CURVE"]),
    ("CIRCULAR_RUNOUT_TOLERANCE", 0, &["GEOMETRIC_TOLERANCE_WITH_DATUM_REFERENCE"]),
    ("COAXIALITY_TOLERANCE", 0, &["GEOMETRIC_TOLERANCE_WITH_DATUM_REFERENCE"]),
    ("COMPONENT_PATH_SHAPE_ASPECT", 2, &["SHAPE_ASPECT"]),
    ("COMPOSITE_SHAPE_ASPECT", 0, &["SHAPE_ASPECT"]),
    ("COMPOUND_REPRESENTATION_ITEM", 1, &["REPRESENTATION_ITEM"]),
    ("CONCENTRICITY_TOLERANCE", 0, &["GEOMETRIC_TOLERANCE_WITH_DATUM_REFERENCE"]),
    ("CONTINUOUS_SHAPE_ASPECT", 0, &["COMPOSITE_SHAPE_ASPECT"]),
    ("CURVE", 0, &["GEOMETRIC_REPRESENTATION_ITEM"]),
    ("CYLINDRICITY_TOLERANCE", 0, &["GEOMETRIC_TOLERANCE"]),
    ("DATUM", 1, &["SHAPE_ASPECT"]),
    ("DATUM_FEATURE", 0, &["SHAPE_ASPECT"]),
    ("DATUM_REFERENCE_COMPARTMENT", 0, &["GENERAL_DATUM_REFERENCE"]),
    ("DATUM_REFERENCE_ELEMENT", 0, &["GENERAL_DATUM_REFERENCE"]),
    ("DATUM_REFERENCE_MODIFIER_WITH_VALUE", 2, &[]),
    ("DATUM_SYSTEM", 1, &["SHAPE_ASPECT"]),
    ("DATUM_TARGET", 1, &["SHAPE_ASPECT"]),
    ("DEFINITIONAL_REPRESENTATION_RELATIONSHIP", 0, &["REPRESENTATION_RELATIONSHIP"]),
    ("DEFINITIONAL_REPRESENTATION_RELATIONSHIP_WITH_SAME_CONTEXT", 0, &["DEFINITIONAL_REPRESENTATION_RELATIONSHIP"]),
    ("DESCRIPTIVE_REPRESENTATION_ITEM", 1, &["REPRESENTATION_ITEM"]),
    ("DIMENSION_CALLOUT", 0, &["DRAUGHTING_CALLOUT"]),
    ("DIMENSIONAL_CHARACTERISTIC_REPRESENTATION", 2, &[]),
    ("DIMENSIONAL_LOCATION", 0, &["SHAPE_ASPECT_RELATIONSHIP"]),
    ("DIMENSIONAL_LOCATION_WITH_PATH", 1, &["DIMENSIONAL_LOCATION"]),
    ("DIMENSIONAL_SIZE", 2, &[]),
    ("DIMENSIONAL_SIZE_WITH_PATH", 1, &["DIMENSIONAL_SIZE"]),
    ("DIRECTED_DIMENSIONAL_LOCATION", 0, &["DIMENSIONAL_LOCATION"]),
    ("DRAUGHTING_CALLOUT", 1, &["GEOMETRIC_REPRESENTATION_ITEM"]),
    ("DRAUGHTING_MODEL", 0, &["REPRESENTATION"]),
    ("DRAUGHTING_MODEL_ITEM_ASSOCIATION", 0, &["ITEM_IDENTIFIED_REPRESENTATION_USAGE"]),
    ("FEATURE_FOR_DATUM_TARGET_RELATIONSHIP", 0, &["SHAPE_ASPECT_RELATIONSHIP"]),
    ("FLATNESS_TOLERANCE", 0, &["GEOMETRIC_TOLERANCE"]),
    ("GENERAL_DATUM_REFERENCE", 2, &["SHAPE_ASPECT"]),
    ("GEOMETRIC_CURVE_SET", 0, &["GEOMETRIC_SET"]),
    ("GEOMETRIC_ITEM_SPECIFIC_USAGE", 0, &["ITEM_IDENTIFIED_REPRESENTATION_USAGE"]),
    ("GEOMETRIC_REPRESENTATION_ITEM", 0, &["REPRESENTATION_ITEM"]),
    ("GEOMETRIC_SET", 1, &["GEOMETRIC_REPRESENTATION_ITEM"]),
    ("GEOMETRIC_TOLERANCE", 4, &[]),
    ("GEOMETRIC_TOLERANCE_RELATIONSHIP", 4, &[]),
    ("GEOMETRIC_TOLERANCE_WITH_DATUM_REFERENCE", 1, &["GEOMETRIC_TOLERANCE"]),
    ("GEOMETRIC_TOLERANCE_WITH_DEFINED_AREA_UNIT", 2, &["GEOMETRIC_TOLERANCE_WITH_DEFINED_UNIT"]),
    ("GEOMETRIC_TOLERANCE_WITH_DEFINED_UNIT", 1, &["GEOMETRIC_TOLERANCE"]),
    ("GEOMETRIC_TOLERANCE_WITH_MAXIMUM_TOLERANCE", 1, &["GEOMETRIC_TOLERANCE_WITH_MODIFIERS"]),
    ("GEOMETRIC_TOLERANCE_WITH_MODIFIERS", 1, &["GEOMETRIC_TOLERANCE"]),
    ("INVISIBILITY", 1, &[]),
    ("ITEM_IDENTIFIED_REPRESENTATION_USAGE", 5, &[]),
    ("LEADER_CURVE", 0, &["ANNOTATION_CURVE_OCCURRENCE"]),
    ("LEADER_DIRECTED_CALLOUT", 0, &["DRAUGHTING_CALLOUT"]),
    ("LENGTH_MEASURE_WITH_UNIT", 0, &["MEASURE_WITH_UNIT"]),
    ("LIMITS_AND_FITS", 4, &[]),
    ("LINE_PROFILE_TOLERANCE", 0, &["GEOMETRIC_TOLERANCE"]),
    ("MEASURE_REPRESENTATION_ITEM", 0, &["REPRESENTATION_ITEM", "MEASURE_WITH_UNIT"]),
    ("MEASURE_WITH_UNIT", 2, &[]),
    ("MECHANICAL_DESIGN_AND_DRAUGHTING_RELATIONSHIP", 0, &["DEFINITIONAL_REPRESENTATION_RELATIONSHIP_WITH_SAME_CONTEXT"]),
    ("MULTI_LEVEL_REFERENCE_DESIGNATOR", 1, &["ASSEMBLY_COMPONENT_USAGE"]),
    ("PARALLELISM_TOLERANCE", 0, &["GEOMETRIC_TOLERANCE_WITH_DATUM_REFERENCE"]),
    ("PERPENDICULARITY_TOLERANCE", 0, &["GEOMETRIC_TOLERANCE_WITH_DATUM_REFERENCE"]),
    ("PLACED_DATUM_TARGET_FEATURE", 0, &["DATUM_TARGET"]),
    ("PLANE_ANGLE_MEASURE_WITH_UNIT", 0, &["MEASURE_WITH_UNIT"]),
    ("PLUS_MINUS_TOLERANCE", 2, &[]),
    ("POLYLINE", 1, &["BOUNDED_CURVE"]),
    ("POSITION_TOLERANCE", 0, &["GEOMETRIC_TOLERANCE"]),
    ("PRODUCT_DEFINITION_RELATIONSHIP", 5, &[]),
    ("PRODUCT_DEFINITION_USAGE", 0, &["PRODUCT_DEFINITION_RELATIONSHIP"]),
    ("PROJECTED_ZONE_DEFINITION", 2, &["TOLERANCE_ZONE_DEFINITION"]),
    ("PROJECTED_ZONE_DEFINITION_WITH_OFFSET", 1, &["PROJECTED_ZONE_DEFINITION"]),
    ("PROPERTY_DEFINITION_REPRESENTATION", 2, &[]),
    ("QUALIFIED_REPRESENTATION_ITEM", 1, &["REPRESENTATION_ITEM"]),
    ("REPRESENTATION", 3, &[]),
    ("REPRESENTATION_ITEM", 1, &[]),
    ("REPRESENTATION_RELATIONSHIP", 4, &[]),
    ("ROUNDNESS_TOLERANCE", 0, &["GEOMETRIC_TOLERANCE"]),
    ("SHAPE_ASPECT", 4, &[]),
    ("SHAPE_ASPECT_RELATIONSHIP", 4, &[]),
    ("SHAPE_DEFINITION_REPRESENTATION", 0, &["PROPERTY_DEFINITION_REPRESENTATION"]),
    ("SHAPE_DIMENSION_REPRESENTATION", 0, &["SHAPE_REPRESENTATION"]),
    ("SHAPE_REPRESENTATION", 0, &["REPRESENTATION"]),
    ("SHAPE_REPRESENTATION_WITH_PARAMETERS", 0, &["SHAPE_REPRESENTATION"]),
    ("STRAIGHTNESS_TOLERANCE", 0, &["GEOMETRIC_TOLERANCE"]),
    ("STYLED_ITEM", 2, &["REPRESENTATION_ITEM"]),
    ("SURFACE_PROFILE_TOLERANCE", 0, &["GEOMETRIC_TOLERANCE"]),
    ("SYMMETRY_TOLERANCE", 0, &["GEOMETRIC_TOLERANCE_WITH_DATUM_REFERENCE"]),
    ("TESSELLATED_ANNOTATION_OCCURRENCE", 0, &["ANNOTATION_OCCURRENCE"]),
    ("TESSELLATED_GEOMETRIC_SET", 1, &["TESSELLATED_ITEM"]),
    ("TESSELLATED_ITEM", 0, &["GEOMETRIC_REPRESENTATION_ITEM"]),
    ("TEXT_LITERAL", 5, &["GEOMETRIC_REPRESENTATION_ITEM"]),
    ("TOLERANCE_VALUE", 2, &[]),
    ("TOLERANCE_ZONE", 2, &["SHAPE_ASPECT"]),
    ("TOLERANCE_ZONE_DEFINITION", 2, &[]),
    ("TOLERANCE_ZONE_FORM", 1, &[]),
    ("TOTAL_RUNOUT_TOLERANCE", 0, &["GEOMETRIC_TOLERANCE_WITH_DATUM_REFERENCE"]),
    ("TYPE_QUALIFIER", 1, &[]),
    ("UNEQUALLY_DISPOSED_GEOMETRIC_TOLERANCE", 1, &["GEOMETRIC_TOLERANCE"]),
    ("VALUE_FORMAT_TYPE_QUALIFIER", 1, &[]),
];

fn entity(name: &str) -> Option<(usize, &'static [&'static str])> {
    let row = ENTITIES.iter().find(|row| row.0 == name)?;
    Some((row.1, row.2))
}

fn supertypes(name: &'static str, found: &mut BTreeSet<&'static str>) {
    if found.insert(name) {
        for supertype in entity(name).expect("an entity of the table").1 {
            supertypes(supertype, found);
        }
    }
}

fn string(value: &Parameter) -> String {
    match value {
        Parameter::String(text) => String::from_utf8(text.to_vec()).expect("text"),
        value => panic!("{value:?}"),
    }
}

pub(super) fn product(exchange: &Exchange, shape: u64) -> String {
    let next = |id: u64, index: usize| {
        let parameters = &exchange.records()[&id].partials.first().parameters;
        references(&parameters[index])[0]
    };
    let formation = next(next(shape, 2), 2);
    let product = &exchange.records()[&next(formation, 2)];
    string(&product.partials.first().parameters[1])
}

pub(super) fn aspect(record: &RawRecord) -> Option<&[Parameter]> {
    let partials = &record.partials;
    if let Some(aspect) = partials
        .iter()
        .find(|partial| partial.name == "SHAPE_ASPECT")
    {
        return Some(&aspect.parameters);
    }
    let first = partials.first();
    let mut found = BTreeSet::new();
    let (name, ..) = ENTITIES.iter().find(|row| row.0 == first.name)?;
    supertypes(name, &mut found);
    found.contains("SHAPE_ASPECT").then_some(&first.parameters)
}

fn shape(exchange: &Exchange, id: u64) -> Option<u64> {
    let parameters = aspect(exchange.records().get(id)?)?;
    references(&parameters[2]).first().copied()
}

pub(super) fn hold(exchange: &Exchange, text: &str) {
    let mut systems = BTreeMap::new();
    for (&id, record) in exchange.records() {
        let names = record.partials.iter().map(|partial| partial.name.as_str());
        let names = names.collect::<BTreeSet<_>>();
        for partial in &record.partials {
            let Some((name, own, _)) = ENTITIES.iter().find(|row| row.0 == partial.name) else {
                continue;
            };
            let mut all = BTreeSet::new();
            supertypes(name, &mut all);
            let expected = if names.len() > 1 {
                for supertype in &all {
                    assert!(
                        names.contains(supertype),
                        "#{id} {name} {supertype}\n{text}"
                    );
                }
                *own
            } else {
                let counts = all.iter().filter_map(|name| entity(name));
                counts.map(|(own, _)| own).sum()
            };
            assert_eq!(partial.parameters.len(), expected, "#{id} {name}\n{text}");
        }
        let parameters = &record.partials.first().parameters;
        let of = |index: usize| references(&parameters[index]);
        match record.partials.first().name.as_str() {
            // general_datum_reference WR5 and WR6, datum_reference_element WR3.
            "DATUM_REFERENCE_COMPARTMENT" | "DATUM_REFERENCE_ELEMENT" => {
                for base in of(4) {
                    assert_eq!(shape(exchange, base), shape(exchange, id), "#{id}\n{text}");
                }
            }
            // datum_system.constituents, and datum_system UR1.
            "DATUM_SYSTEM" => {
                assert!((1..=3).contains(&of(4).len()), "#{id}\n{text}");
                let key = (of(2), format!("{:?}", parameters[0]));
                assert_eq!(systems.insert(key, id), None, "#{id}\n{text}");
            }
            // dimensional_location WR2; a relationship of aspects of one shape.
            "SHAPE_ASPECT_RELATIONSHIP"
            | "FEATURE_FOR_DATUM_TARGET_RELATIONSHIP"
            | "DIMENSIONAL_LOCATION"
            | "DIRECTED_DIMENSIONAL_LOCATION"
            | "ANGULAR_LOCATION"
            | "DIMENSIONAL_LOCATION_WITH_PATH" => {
                let shapes = [of(2), of(3)].map(|of| shape(exchange, of[0]));
                assert_eq!(shapes[0], shapes[1], "#{id}\n{text}");
            }
            // The usages connect the relating definition to the related one.
            "MULTI_LEVEL_REFERENCE_DESIGNATOR" => {
                let mut end = of(3);
                for usage in of(6) {
                    let usage = &exchange.records()[&usage].partials.first().parameters;
                    assert_eq!(references(&usage[3]), end, "#{id}\n{text}");
                    end = references(&usage[4]);
                }
                assert_eq!(of(4), end, "#{id}\n{text}");
            }
            "TOLERANCE_VALUE" => {
                let bounds = [of(0), of(1)].map(|of| value(exchange, of[0]));
                assert!(bounds[0] < bounds[1], "#{id}\n{text}");
            }
            "PLACED_DATUM_TARGET_FEATURE" => placed(exchange, id, text),
            // mechanical_design_and_draughting_relationship WR1.
            "MECHANICAL_DESIGN_AND_DRAUGHTING_RELATIONSHIP" => {
                let [first, second] = [of(2), of(3)].map(|of| &exchange.records()[&of[0]]);
                assert!(is(second, "DRAUGHTING_MODEL"), "#{id}\n{text}");
                let shape = &first.partials.first().name;
                assert!(
                    shape.ends_with("SHAPE_REPRESENTATION"),
                    "#{id} {shape}\n{text}"
                );
            }
            _ => {}
        }
    }
}

pub(super) fn value(exchange: &Exchange, id: u64) -> f64 {
    let record = &exchange.records()[&id];
    let mut partials = record.partials.iter();
    let measure = partials.find(|partial| partial.name.ends_with("MEASURE_WITH_UNIT"));
    let parameters = measure.filter(|measure| !measure.parameters.is_empty());
    let parameters = parameters.map(|measure| &measure.parameters);
    let parameters = parameters.or_else(|| {
        let mut partials = record.partials.iter();
        let measure = partials.find(|partial| partial.name == "MEASURE_WITH_UNIT");
        measure.map(|measure| &measure.parameters)
    });
    match &parameters.expect("a measure")[0] {
        Parameter::Typed(_, value) => match **value {
            Parameter::Real(value) => value.get(),
            ref value => panic!("{value:?}"),
        },
        value => panic!("{value:?}"),
    }
}

pub(super) fn parameters(exchange: &Exchange, id: u64) -> Vec<(String, &RawRecord)> {
    let properties = exchange.entities("PROPERTY_DEFINITION");
    let properties = properties
        .filter(|(_, property)| references(&property.partials.first().parameters[2]) == [id])
        .map(|(property, _)| property)
        .collect::<Vec<_>>();
    let mut items = Vec::new();
    for (_, link) in exchange.entities("SHAPE_DEFINITION_REPRESENTATION") {
        let link = &link.partials.first().parameters;
        if !properties.contains(&references(&link[0])[0]) {
            continue;
        }
        let representation = &exchange.records()[&references(&link[1])[0]];
        assert!(is(representation, "SHAPE_REPRESENTATION_WITH_PARAMETERS"));
        for item in references(&representation.partials.first().parameters[1]) {
            let item = &exchange.records()[&item];
            let mut named = item.partials.iter();
            let named = named.find(|partial| partial.name == "REPRESENTATION_ITEM");
            let named = named.unwrap_or_else(|| item.partials.first());
            items.push((string(&named.parameters[0]), item));
        }
    }
    items
}

/// `placed_datum_target_feature` WR2 and WR3, `valid_datum_target_parameters`.
/// The practice for PMI adds a movable direction to the items.
fn placed(exchange: &Exchange, id: u64, text: &str) {
    let form = &exchange.records()[&id].partials.first().parameters[1];
    let sizes: &[&str] = match string(form).as_str() {
        "point" => &[],
        "line" => &["target length"],
        "rectangle" => &["target length", "target width"],
        "circle" | "circular curve" => &["target diameter"],
        form => panic!("{form}"),
    };
    let items = parameters(exchange, id);
    let found = items.iter().map(|(name, _)| name.as_str());
    let found = found.filter(|name| *name != "movable direction");
    let expected = std::iter::once("orientation").chain(sizes.iter().copied());
    assert_eq!(
        found.collect::<Vec<_>>(),
        expected.collect::<Vec<_>>(),
        "#{id}\n{text}"
    );
    for (name, item) in items {
        if sizes.contains(&name.as_str()) {
            assert!(is(item, "MEASURE_REPRESENTATION_ITEM"), "#{id}\n{text}");
            assert!(is(item, "LENGTH_MEASURE_WITH_UNIT"), "#{id}\n{text}");
        } else if name == "orientation" {
            assert!(is(item, "AXIS2_PLACEMENT_3D"), "#{id}\n{text}");
        }
    }
}
