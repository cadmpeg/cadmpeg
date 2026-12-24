// SPDX-License-Identifier: Apache-2.0
//! The value grammars of view-provider properties.

use cadmpeg_core::CodecError;

use super::techdraw::{
    validate_gui_center_line_record, validate_gui_cosmetic_edge_record,
    validate_gui_cosmetic_vertex_record, validate_gui_geom_format_record,
    validate_gui_techdraw_list,
};
use crate::native::parse_bool;

/// Whether the shared application-property registry knows this GUI property.
pub(crate) fn has_registered_property_grammar(property_name: &str, type_name: &str) -> bool {
    gui_value_tag(type_name).is_some()
        || is_gui_link_type(type_name)
        || is_gui_custom_type(type_name)
        || is_visual_layer_list(property_name, type_name)
        || !matches!(
            crate::persistence::property_family(type_name),
            crate::native::PropertyFamily::Unknown
        )
}

pub(super) fn validate_gui_property(
    property: roxmltree::Node<'_, '_>,
    property_name: &str,
    type_name: &str,
) -> Result<(), CodecError> {
    if is_visual_layer_list(property_name, type_name) {
        return validate_visual_layer_list(property, property_name);
    }
    if is_gui_link_type(type_name) {
        return crate::persistence::validate_link_property(property, type_name);
    }
    match type_name {
        "Mesh::PropertyMeshKernel" => {
            return validate_gui_geometry_value(property, property_name, "Mesh");
        }
        "Points::PropertyPointKernel" => {
            return validate_gui_geometry_value(property, property_name, "Points");
        }
        "TechDraw::PropertyGeomFormatList" => {
            return validate_gui_techdraw_list(
                property,
                property_name,
                "GeomFormatList",
                "GeomFormat",
                validate_gui_geom_format_record,
            );
        }
        "TechDraw::PropertyCosmeticVertexList" => {
            return validate_gui_techdraw_list(
                property,
                property_name,
                "CosmeticVertexList",
                "CosmeticVertex",
                validate_gui_cosmetic_vertex_record,
            );
        }
        "TechDraw::PropertyCosmeticEdgeList" => {
            return validate_gui_techdraw_list(
                property,
                property_name,
                "CosmeticEdgeList",
                "CosmeticEdge",
                validate_gui_cosmetic_edge_record,
            );
        }
        "TechDraw::PropertyCenterLineList" => {
            return validate_gui_techdraw_list(
                property,
                property_name,
                "CenterLineList",
                "CenterLine",
                validate_gui_center_line_record,
            );
        }
        "App::PropertyExpressionEngine" => {
            return validate_gui_expression_engine(property, property_name);
        }
        "Materials::PropertyMaterial" => {
            return validate_gui_material_reference(property, property_name);
        }
        "Part::PropertyPartShape" => {
            return validate_gui_part_shape(property, property_name);
        }
        "Part::PropertyGeometryList" => {
            return validate_gui_geometry_list(property, property_name);
        }
        "Part::PropertyFilletEdges" => {
            return validate_gui_filletedges(property, property_name);
        }
        "Part::PropertyTopoShapeList" => {
            return validate_gui_shape_list(property, property_name);
        }
        "Sketcher::PropertyConstraintList" => {
            return validate_gui_constraint_list(property, property_name);
        }
        "Part::PropertyShapeHistory" | "Part::PropertyShapeCache" => return Ok(()),
        _ => {}
    }
    let Some(tag) = gui_value_tag(type_name) else {
        return Ok(());
    };
    let expected_tag = tag.as_str();
    let mut roots = property.children().filter(roxmltree::Node::is_element);
    let root = roots.next().ok_or_else(|| {
        CodecError::malformed(format_args!(
            "GUI property {property_name} requires one {expected_tag} value"
        ))
    })?;
    let second_root = roots.next();
    let has_more_roots = roots.next().is_some();
    if !root.has_tag_name(expected_tag) {
        return Err(CodecError::malformed(format_args!(
            "GUI property {property_name} requires a leading {expected_tag} value"
        )));
    }
    let scalar = |attribute: &str| {
        root.attribute(attribute).ok_or_else(|| {
            CodecError::malformed(format_args!(
                "GUI property {property_name} {expected_tag} has no {attribute} attribute"
            ))
        })
    };
    match tag {
        GuiValueTag::Bool => {
            if parse_bool(scalar("value")?).is_none() {
                return Err(CodecError::malformed(format_args!(
                    "GUI property {property_name} has an invalid Boolean"
                )));
            }
        }
        GuiValueTag::Integer => {
            scalar("value")?.parse::<i64>().map_err(|_| {
                CodecError::malformed(format_args!(
                    "GUI property {property_name} has an invalid integer"
                ))
            })?;
            if is_gui_integer_constraint_type(type_name) {
                validate_gui_constraint_attributes(root, property_name, true)?;
            }
            if type_name == "App::PropertyEnumeration" {
                validate_gui_enumeration(root, second_root, has_more_roots, property_name)?;
                return Ok(());
            }
        }
        GuiValueTag::Float => {
            let value = scalar("value")?.parse::<f64>().map_err(|_| {
                CodecError::malformed(format_args!(
                    "GUI property {property_name} has an invalid float"
                ))
            })?;
            if !value.is_finite() {
                return Err(CodecError::malformed(format_args!(
                    "GUI property {property_name} has a non-finite float"
                )));
            }
            if is_gui_float_constraint_type(type_name) {
                validate_gui_constraint_attributes(root, property_name, false)?;
            }
        }
        GuiValueTag::String
        | GuiValueTag::Python
        | GuiValueTag::ColorList
        | GuiValueTag::MaterialList => {
            let attribute = if matches!(tag, GuiValueTag::ColorList | GuiValueTag::MaterialList) {
                "file"
            } else {
                "value"
            };
            scalar(attribute)?;
            if matches!(tag, GuiValueTag::ColorList | GuiValueTag::MaterialList)
                && has_nested_gui_elements(root)
            {
                return Err(gui_nested_value_error(property_name, expected_tag));
            }
            if type_name == "App::PropertyPersistentObject" {
                if has_more_roots
                    || !second_root.is_some_and(|node| node.has_tag_name("PersistentObject"))
                {
                    return Err(CodecError::malformed(format_args!(
                        "GUI property {property_name} has an invalid persistent-object envelope"
                    )));
                }
                return Ok(());
            }
            if tag == GuiValueTag::MaterialList {
                let version = root
                    .attribute("version")
                    .map(str::parse::<u32>)
                    .transpose()
                    .map_err(|_| {
                        CodecError::malformed(format_args!(
                            "GUI property {property_name} has an invalid material-list version"
                        ))
                    })?
                    .unwrap_or(0);
                if version > 3 {
                    return Err(CodecError::NotImplemented(format!(
                        "FCStd GUI material-list version {version}"
                    )));
                }
            }
        }
        GuiValueTag::PropertyColor => {
            scalar("value")?.parse::<u32>().map_err(|_| {
                CodecError::malformed(format_args!(
                    "GUI property {property_name} has an invalid color"
                ))
            })?;
        }
        GuiValueTag::PropertyVector => {
            for attribute in ["valueX", "valueY", "valueZ"] {
                let value = scalar(attribute)?.parse::<f64>().map_err(|_| {
                    CodecError::malformed(format_args!(
                        "GUI property {property_name} has an invalid vector"
                    ))
                })?;
                if !value.is_finite() {
                    return Err(CodecError::malformed(format_args!(
                        "GUI property {property_name} has a non-finite vector"
                    )));
                }
            }
        }
        GuiValueTag::PropertyMaterial => validate_gui_material(root, property_name)?,
        GuiValueTag::BoolList => {
            if !scalar("value")?
                .bytes()
                .all(|byte| matches!(byte, b'0' | b'1'))
            {
                return Err(CodecError::malformed(format_args!(
                    "GUI property {property_name} has an invalid Boolean list"
                )));
            }
            if has_nested_gui_elements(root) {
                return Err(gui_nested_value_error(property_name, "BoolList"));
            }
        }
        GuiValueTag::StringList => validate_gui_string_list(root, property_name)?,
        GuiValueTag::IntegerList => validate_gui_integer_list(root, property_name, false)?,
        GuiValueTag::IntegerSet => validate_gui_integer_list(root, property_name, true)?,
        GuiValueTag::Map => validate_gui_map(root, property_name)?,
        GuiValueTag::PropertyMatrix => {
            for row in 1..=4 {
                for column in 1..=4 {
                    let attribute = format!("a{row}{column}");
                    let value = scalar(&attribute)?.parse::<f64>().map_err(|_| {
                        CodecError::malformed(format_args!(
                            "GUI property {property_name} has an invalid matrix value"
                        ))
                    })?;
                    if !value.is_finite() {
                        return Err(CodecError::malformed(format_args!(
                            "GUI property {property_name} has a non-finite matrix value"
                        )));
                    }
                }
            }
        }
        GuiValueTag::PropertyPlacement => validate_gui_placement(root, property_name)?,
        GuiValueTag::PropertyRotation => {
            for attribute in ["A", "Ox", "Oy", "Oz"] {
                let value = scalar(attribute)?.parse::<f64>().map_err(|_| {
                    CodecError::malformed(format_args!(
                        "GUI property {property_name} has an invalid rotation"
                    ))
                })?;
                if !value.is_finite() {
                    return Err(CodecError::malformed(format_args!(
                        "GUI property {property_name} has a non-finite rotation"
                    )));
                }
            }
        }
        GuiValueTag::Uuid | GuiValueTag::Path => {
            scalar("value")?;
        }
        GuiValueTag::FloatList | GuiValueTag::VectorList | GuiValueTag::PlacementList => {
            scalar("file")?;
            if has_nested_gui_elements(root) {
                return Err(gui_nested_value_error(property_name, expected_tag));
            }
        }
        GuiValueTag::FileIncluded => {
            let has_file = root.attribute("file").is_some();
            let has_data = root.attribute("data").is_some();
            if has_file == has_data {
                return Err(CodecError::malformed(format_args!(
                    "GUI property {property_name} FileIncluded requires exactly one file or data attribute"
                )));
            }
            if has_nested_gui_elements(root) {
                return Err(gui_nested_value_error(property_name, "FileIncluded"));
            }
        }
    }
    if second_root.is_some() {
        return Err(CodecError::malformed(format_args!(
            "GUI property {property_name} requires exactly one {expected_tag} value"
        )));
    }
    Ok(())
}

fn validate_gui_string_list(
    root: roxmltree::Node<'_, '_>,
    property_name: &str,
) -> Result<(), CodecError> {
    validate_gui_records(root, property_name, "StringList", "value", |value| {
        !value.has_tag_name("String") || value.attribute("value").is_none()
    })?;
    if root
        .children()
        .filter(roxmltree::Node::is_element)
        .any(has_nested_gui_elements)
    {
        return Err(gui_nested_value_error(property_name, "StringList value"));
    }
    Ok(())
}

fn validate_gui_integer_list(
    root: roxmltree::Node<'_, '_>,
    property_name: &str,
    require_sorted_unique: bool,
) -> Result<(), CodecError> {
    let tag = if require_sorted_unique {
        "IntegerSet"
    } else {
        "IntegerList"
    };
    validate_gui_records(root, property_name, tag, "value", |value| {
        !value.has_tag_name("I")
    })?;
    if root
        .children()
        .filter(roxmltree::Node::is_element)
        .any(has_nested_gui_elements)
    {
        return Err(gui_nested_value_error(property_name, tag));
    }
    let mut previous = None;
    for value in root.children().filter(roxmltree::Node::is_element) {
        let number = value
            .attribute("v")
            .ok_or_else(|| {
                CodecError::malformed(format_args!(
                    "GUI property {property_name} {tag} value has no v attribute"
                ))
            })?
            .parse::<i64>()
            .map_err(|_| {
                CodecError::malformed(format_args!(
                    "GUI property {property_name} {tag} value is not an integer"
                ))
            })?;
        if require_sorted_unique && previous.is_some_and(|previous| number <= previous) {
            return Err(CodecError::malformed(format_args!(
                "GUI property {property_name} IntegerSet is not sorted and unique"
            )));
        }
        previous = Some(number);
    }
    Ok(())
}

fn validate_gui_map(root: roxmltree::Node<'_, '_>, property_name: &str) -> Result<(), CodecError> {
    validate_gui_records(root, property_name, "Map", "item tag", |value| {
        !value.has_tag_name("Item")
    })?;
    if root
        .children()
        .filter(roxmltree::Node::is_element)
        .any(has_nested_gui_elements)
    {
        return Err(gui_nested_value_error(property_name, "Map item"));
    }
    let mut previous_key = None;
    for value in root.children().filter(roxmltree::Node::is_element) {
        let key = value.attribute("key").ok_or_else(|| {
            CodecError::malformed(format_args!(
                "GUI property {property_name} Map item has no key"
            ))
        })?;
        if value.attribute("value").is_none() {
            return Err(CodecError::malformed(format_args!(
                "GUI property {property_name} Map item has no value"
            )));
        }
        if previous_key.is_some_and(|previous| key <= previous) {
            return Err(CodecError::malformed(format_args!(
                "GUI property {property_name} Map keys are not sorted and unique"
            )));
        }
        previous_key = Some(key);
    }
    Ok(())
}

/// Refuses a list whose `count` does not match its records, or that holds a
/// record `invalid` rejects.
fn validate_gui_records(
    root: roxmltree::Node<'_, '_>,
    property_name: &str,
    tag: &str,
    noun: &str,
    invalid: impl Fn(roxmltree::Node<'_, '_>) -> bool,
) -> Result<(), CodecError> {
    let count = gui_list_count(root, property_name, tag)?;
    if root.children().filter(roxmltree::Node::is_element).count() != count
        || root
            .children()
            .filter(roxmltree::Node::is_element)
            .any(invalid)
    {
        return Err(CodecError::malformed(format_args!(
            "GUI property {property_name} {tag} count or {noun} is invalid"
        )));
    }
    Ok(())
}

/// The one value element of `property`, which `tag` names in the refusal.
fn sole_gui_value<'a, 'input>(
    property: roxmltree::Node<'a, 'input>,
    property_name: &str,
    tag: &str,
) -> Result<roxmltree::Node<'a, 'input>, CodecError> {
    let mut roots = property.children().filter(roxmltree::Node::is_element);
    roots
        .next()
        .filter(|_| roots.next().is_none())
        .ok_or_else(|| {
            CodecError::malformed(format_args!(
                "GUI property {property_name} requires one {tag} value"
            ))
        })
}

/// The one value element of `property`, required to be a `tag` list.
fn sole_gui_list<'a, 'input>(
    property: roxmltree::Node<'a, 'input>,
    property_name: &str,
    tag: &str,
) -> Result<roxmltree::Node<'a, 'input>, CodecError> {
    let root = sole_gui_value(property, property_name, tag)?;
    if !root.has_tag_name(tag) {
        return Err(CodecError::malformed(format_args!(
            "GUI property {property_name} requires a leading {tag} value"
        )));
    }
    Ok(root)
}

fn gui_list_count(
    root: roxmltree::Node<'_, '_>,
    property_name: &str,
    tag: &str,
) -> Result<usize, CodecError> {
    root.attribute("count")
        .ok_or_else(|| {
            CodecError::malformed(format_args!(
                "GUI property {property_name} {tag} has no count"
            ))
        })?
        .parse::<usize>()
        .map_err(|_| {
            CodecError::malformed(format_args!(
                "GUI property {property_name} {tag} has an invalid count"
            ))
        })
}

fn has_nested_gui_elements(node: roxmltree::Node<'_, '_>) -> bool {
    node.children().any(|child| child.is_element())
}

fn gui_nested_value_error(property_name: &str, value_name: &str) -> CodecError {
    CodecError::malformed(format_args!(
        "GUI property {property_name} {value_name} has nested element values"
    ))
}

fn validate_gui_constraint_attributes(
    root: roxmltree::Node<'_, '_>,
    property_name: &str,
    integer: bool,
) -> Result<(), CodecError> {
    for attribute in ["min", "max", "step"] {
        let Some(value) = root.attribute(attribute) else {
            continue;
        };
        if integer {
            value.parse::<i64>().map_err(|_| {
                gui_constraint_error(property_name, "an invalid integer", attribute)
            })?;
        } else {
            let value = value
                .parse::<f64>()
                .map_err(|_| gui_constraint_error(property_name, "an invalid float", attribute))?;
            if !value.is_finite() {
                return Err(gui_constraint_error(
                    property_name,
                    "a non-finite",
                    attribute,
                ));
            }
        }
    }
    Ok(())
}

fn gui_constraint_error(property_name: &str, detail: &str, attribute: &str) -> CodecError {
    CodecError::malformed(format_args!(
        "GUI property {property_name} has {detail} {attribute}"
    ))
}

/// Refuses a `record` value whose `attribute` is not a finite scalar.
fn require_finite_attribute(
    node: roxmltree::Node<'_, '_>,
    property_name: &str,
    record: &str,
    attribute: &str,
) -> Result<(), CodecError> {
    let value = node
        .attribute(attribute)
        .ok_or_else(|| {
            CodecError::malformed(format_args!(
                "GUI property {property_name} {record} has no {attribute}"
            ))
        })?
        .parse::<f64>()
        .map_err(|_| {
            CodecError::malformed(format_args!(
                "GUI property {property_name} {record} has an invalid {attribute}"
            ))
        })?;
    if !value.is_finite() {
        return Err(CodecError::malformed(format_args!(
            "GUI property {property_name} {record} has a non-finite {attribute}"
        )));
    }
    Ok(())
}

fn validate_gui_placement(
    root: roxmltree::Node<'_, '_>,
    property_name: &str,
) -> Result<(), CodecError> {
    for attribute in ["Px", "Py", "Pz"] {
        require_finite_attribute(root, property_name, "placement", attribute)?;
    }
    let axis_attributes = ["A", "Ox", "Oy", "Oz"];
    let quaternion_attributes = ["Q0", "Q1", "Q2", "Q3"];
    let has_axis = root.attribute("A").is_some();
    let orientation = if has_axis {
        &axis_attributes[..]
    } else {
        &quaternion_attributes[..]
    };
    for &attribute in orientation {
        require_finite_attribute(root, property_name, "placement", attribute)?;
    }
    Ok(())
}

fn validate_gui_enumeration(
    integer: roxmltree::Node<'_, '_>,
    custom_list: Option<roxmltree::Node<'_, '_>>,
    has_more_roots: bool,
    property_name: &str,
) -> Result<(), CodecError> {
    let custom = integer.attribute("CustomEnum").is_some();
    if !custom && custom_list.is_none() {
        return Ok(());
    }
    let custom_list = match custom_list {
        Some(node) if custom && !has_more_roots && node.has_tag_name("CustomEnumList") => node,
        _ => {
            return Err(CodecError::malformed(format_args!(
                "GUI property {property_name} has an invalid custom enumeration envelope"
            )));
        }
    };
    let count = custom_list
        .attribute("count")
        .and_then(|value| value.parse::<usize>().ok())
        .ok_or_else(|| {
            CodecError::malformed(format_args!(
                "GUI property {property_name} has an invalid custom enumeration count"
            ))
        })?;
    if custom_list
        .children()
        .filter(roxmltree::Node::is_element)
        .count()
        != count
        || custom_list
            .children()
            .filter(roxmltree::Node::is_element)
            .any(|value| !value.has_tag_name("Enum") || value.attribute("value").is_none())
    {
        return Err(CodecError::malformed(format_args!(
            "GUI property {property_name} custom enumeration count or value is invalid"
        )));
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum GuiValueTag {
    Bool,
    Integer,
    Float,
    String,
    PropertyColor,
    ColorList,
    PropertyMaterial,
    MaterialList,
    PropertyVector,
    BoolList,
    FloatList,
    IntegerList,
    IntegerSet,
    StringList,
    Map,
    PropertyMatrix,
    Path,
    PropertyPlacement,
    PlacementList,
    Python,
    PropertyRotation,
    Uuid,
    VectorList,
    FileIncluded,
}

impl GuiValueTag {
    fn as_str(self) -> &'static str {
        match self {
            Self::Bool => "Bool",
            Self::Integer => "Integer",
            Self::Float => "Float",
            Self::String => "String",
            Self::PropertyColor => "PropertyColor",
            Self::ColorList => "ColorList",
            Self::PropertyMaterial => "PropertyMaterial",
            Self::MaterialList => "MaterialList",
            Self::PropertyVector => "PropertyVector",
            Self::BoolList => "BoolList",
            Self::FloatList => "FloatList",
            Self::IntegerList => "IntegerList",
            Self::IntegerSet => "IntegerSet",
            Self::StringList => "StringList",
            Self::Map => "Map",
            Self::PropertyMatrix => "PropertyMatrix",
            Self::Path => "Path",
            Self::PropertyPlacement => "PropertyPlacement",
            Self::PlacementList => "PlacementList",
            Self::Python => "Python",
            Self::PropertyRotation => "PropertyRotation",
            Self::Uuid => "Uuid",
            Self::VectorList => "VectorList",
            Self::FileIncluded => "FileIncluded",
        }
    }
}

fn gui_value_tag(type_name: &str) -> Option<GuiValueTag> {
    if GUI_QUANTITY_TYPES.contains(&type_name) {
        return Some(GuiValueTag::Float);
    }
    let tag = match type_name {
        "App::PropertyBool" => GuiValueTag::Bool,
        "App::PropertyEnumeration"
        | "App::PropertyInteger"
        | "App::PropertyIntegerConstraint"
        | "App::PropertyPercent" => GuiValueTag::Integer,
        "App::PropertyAngle"
        | "App::PropertyDistance"
        | "App::PropertyFloat"
        | "App::PropertyFloatConstraint"
        | "App::PropertyLength"
        | "App::PropertyPrecision" => GuiValueTag::Float,
        "App::PropertyFile"
        | "App::PropertyFont"
        | "App::PropertyPersistentObject"
        | "App::PropertyString" => GuiValueTag::String,
        "App::PropertyColor" => GuiValueTag::PropertyColor,
        "App::PropertyColorList" => GuiValueTag::ColorList,
        "App::PropertyMaterial" => GuiValueTag::PropertyMaterial,
        "App::PropertyMaterialList" => GuiValueTag::MaterialList,
        "App::PropertyVector"
        | "App::PropertyVectorDistance"
        | "App::PropertyPosition"
        | "App::PropertyDirection" => GuiValueTag::PropertyVector,
        "App::PropertyBoolList" => GuiValueTag::BoolList,
        "App::PropertyFloatList" => GuiValueTag::FloatList,
        "App::PropertyIntegerList" => GuiValueTag::IntegerList,
        "App::PropertyIntegerSet" => GuiValueTag::IntegerSet,
        "App::PropertyStringList" => GuiValueTag::StringList,
        "App::PropertyMap" => GuiValueTag::Map,
        "App::PropertyMatrix" => GuiValueTag::PropertyMatrix,
        "App::PropertyPath" => GuiValueTag::Path,
        "App::PropertyPlacement" => GuiValueTag::PropertyPlacement,
        "App::PropertyPlacementList" => GuiValueTag::PlacementList,
        "App::PropertyPythonObject" => GuiValueTag::Python,
        "App::PropertyRotation" => GuiValueTag::PropertyRotation,
        "App::PropertyUUID" => GuiValueTag::Uuid,
        "App::PropertyVectorList" => GuiValueTag::VectorList,
        "App::PropertyFileIncluded" => GuiValueTag::FileIncluded,
        _ => return None,
    };
    Some(tag)
}

fn is_gui_integer_constraint_type(type_name: &str) -> bool {
    matches!(
        type_name,
        "App::PropertyIntegerConstraint" | "App::PropertyPercent"
    )
}

fn is_gui_float_constraint_type(type_name: &str) -> bool {
    matches!(
        type_name,
        "App::PropertyAngle"
            | "App::PropertyArea"
            | "App::PropertyFloatConstraint"
            | "App::PropertyLength"
            | "App::PropertyPrecision"
            | "App::PropertyQuantityConstraint"
            | "App::PropertyVolume"
    )
}

const GUI_QUANTITY_TYPES: &[&str] = &[
    "App::PropertyAcceleration",
    "App::PropertyAmountOfSubstance",
    "App::PropertyAngle",
    "App::PropertyArea",
    "App::PropertyCompressiveStrength",
    "App::PropertyCurrentDensity",
    "App::PropertyDensity",
    "App::PropertyDissipationRate",
    "App::PropertyDistance",
    "App::PropertyDynamicViscosity",
    "App::PropertyElectricalCapacitance",
    "App::PropertyElectricalConductance",
    "App::PropertyElectricalConductivity",
    "App::PropertyElectricalInductance",
    "App::PropertyElectricalResistance",
    "App::PropertyElectricCharge",
    "App::PropertySurfaceChargeDensity",
    "App::PropertyVolumeChargeDensity",
    "App::PropertyElectricCurrent",
    "App::PropertyElectricPotential",
    "App::PropertyFrequency",
    "App::PropertyForce",
    "App::PropertyHeatFlux",
    "App::PropertyInverseArea",
    "App::PropertyInverseLength",
    "App::PropertyInverseVolume",
    "App::PropertyKinematicViscosity",
    "App::PropertyLength",
    "App::PropertyLuminousIntensity",
    "App::PropertyMagneticFieldStrength",
    "App::PropertyMagneticFlux",
    "App::PropertyMagneticFluxDensity",
    "App::PropertyMagnetization",
    "App::PropertyElectromagneticPotential",
    "App::PropertyMass",
    "App::PropertyMoment",
    "App::PropertyPressure",
    "App::PropertyPower",
    "App::PropertyQuantity",
    "App::PropertyQuantityConstraint",
    "App::PropertyShearModulus",
    "App::PropertySpecificEnergy",
    "App::PropertySpecificHeat",
    "App::PropertySpeed",
    "App::PropertyStiffness",
    "App::PropertyStiffnessDensity",
    "App::PropertyStress",
    "App::PropertyTemperature",
    "App::PropertyThermalConductivity",
    "App::PropertyThermalExpansionCoefficient",
    "App::PropertyThermalTransferCoefficient",
    "App::PropertyTime",
    "App::PropertyUltimateTensileStrength",
    "App::PropertyVacuumPermittivity",
    "App::PropertyVelocity",
    "App::PropertyVolume",
    "App::PropertyVolumeFlowRate",
    "App::PropertyVolumetricThermalExpansionCoefficient",
    "App::PropertyWork",
    "App::PropertyYieldStrength",
    "App::PropertyYoungsModulus",
];

fn is_visual_layer_list(property_name: &str, type_name: &str) -> bool {
    property_name == "VisualLayerList" && type_name == "BadType"
}

fn is_gui_link_type(type_name: &str) -> bool {
    crate::design::is_link_property_type(type_name) || type_name == "App::PropertyPlacementLink"
}

fn is_gui_custom_type(type_name: &str) -> bool {
    matches!(
        type_name,
        "Materials::PropertyMaterial"
            | "Part::PropertyPartShape"
            | "Part::PropertyGeometryList"
            | "Part::PropertyShapeHistory"
            | "Part::PropertyFilletEdges"
            | "Part::PropertyShapeCache"
            | "Part::PropertyTopoShapeList"
            | "Sketcher::PropertyConstraintList"
    )
}

fn validate_gui_geometry_value(
    property: roxmltree::Node<'_, '_>,
    property_name: &str,
    expected_tag: &str,
) -> Result<(), CodecError> {
    let mut roots = property.children().filter(roxmltree::Node::is_element);
    let Some(root) = roots.next().filter(|_| roots.next().is_none()) else {
        return Err(CodecError::malformed(format_args!(
            "GUI property {property_name} requires exactly one {expected_tag} value"
        )));
    };
    if !root.has_tag_name(expected_tag) {
        return Err(CodecError::malformed(format_args!(
            "GUI property {property_name} requires a leading {expected_tag} value"
        )));
    }

    let mut side_references = property
        .descendants()
        .filter(roxmltree::Node::is_element)
        .flat_map(|node| {
            node.attributes()
                .filter(|attribute| matches!(attribute.name(), "file" | "File"))
                .map(move |attribute| (node, attribute.value()))
        })
        .filter(|(_, value)| !value.is_empty())
        .map(|(node, _)| node);
    let first_side_reference = side_references.next();
    let has_more_side_references = side_references.next().is_some();
    let direct_file = root
        .attribute("file")
        .is_some_and(|value| !value.is_empty());
    if first_side_reference.is_some() != direct_file
        || has_more_side_references
        || first_side_reference.is_some_and(|node| node != root)
    {
        return Err(CodecError::malformed(format_args!(
            "GUI property {property_name} {expected_tag} has an unowned side-entry reference"
        )));
    }
    if expected_tag == "Points" {
        validate_gui_points_transform(root, property_name)?;
    }
    Ok(())
}

fn validate_gui_points_transform(
    root: roxmltree::Node<'_, '_>,
    property_name: &str,
) -> Result<(), CodecError> {
    let Some(text) = root.attribute("mtrx") else {
        return Ok(());
    };
    let mut count = 0usize;
    let mut finite = true;
    for token in text.split_whitespace() {
        let value = token.parse::<f64>().map_err(|_| {
            CodecError::malformed(format_args!(
                "GUI property {property_name} Points transform has an invalid scalar"
            ))
        })?;
        finite &= value.is_finite();
        count += 1;
    }
    if count != 16 || !finite {
        return Err(CodecError::malformed(format_args!(
            "GUI property {property_name} Points transform must contain 16 finite scalars"
        )));
    }
    Ok(())
}

fn validate_visual_layer_list(
    property: roxmltree::Node<'_, '_>,
    property_name: &str,
) -> Result<(), CodecError> {
    let mut roots = property.children().filter(roxmltree::Node::is_element);
    let Some(root) = roots.next().filter(|_| roots.next().is_none()) else {
        return Err(CodecError::malformed(format_args!(
            "GUI property {property_name} requires exactly one VisualLayerList value"
        )));
    };
    if !root.has_tag_name("VisualLayerList") {
        return Err(CodecError::malformed(format_args!(
            "GUI property {property_name} requires a leading VisualLayerList value"
        )));
    }
    let count = root
        .attribute("count")
        .ok_or_else(|| {
            CodecError::malformed(format_args!(
                "GUI property {property_name} VisualLayerList has no count"
            ))
        })?
        .parse::<usize>()
        .map_err(|_| {
            CodecError::malformed(format_args!(
                "GUI property {property_name} VisualLayerList has an invalid count"
            ))
        })?;
    if root.children().filter(roxmltree::Node::is_element).count() != count
        || root
            .children()
            .filter(roxmltree::Node::is_element)
            .any(|layer| !layer.has_tag_name("VisualLayer"))
    {
        return Err(CodecError::malformed(format_args!(
            "GUI property {property_name} VisualLayerList count or record tag is invalid"
        )));
    }
    for layer in root.children().filter(roxmltree::Node::is_element) {
        if !matches!(layer.attribute("visible"), Some("true" | "false")) {
            return Err(CodecError::malformed(format_args!(
                "GUI property {property_name} VisualLayer has an invalid visible value"
            )));
        }
        layer
            .attribute("linePattern")
            .ok_or_else(|| {
                CodecError::malformed(format_args!(
                    "GUI property {property_name} VisualLayer has no linePattern"
                ))
            })?
            .parse::<u32>()
            .map_err(|_| {
                CodecError::malformed(format_args!(
                    "GUI property {property_name} VisualLayer has an invalid linePattern"
                ))
            })?;
        require_finite_attribute(layer, property_name, "VisualLayer", "lineWidth")?;
    }
    Ok(())
}

fn validate_gui_material(
    value: roxmltree::Node<'_, '_>,
    property_name: &str,
) -> Result<(), CodecError> {
    for attribute in [
        "ambientColor",
        "diffuseColor",
        "specularColor",
        "emissiveColor",
    ] {
        value
            .attribute(attribute)
            .ok_or_else(|| {
                CodecError::malformed(format_args!(
                    "GUI property {property_name} material has no {attribute}"
                ))
            })?
            .parse::<u32>()
            .map_err(|_| {
                CodecError::malformed(format_args!(
                    "GUI property {property_name} material has an invalid {attribute}"
                ))
            })?;
    }
    for attribute in ["shininess", "transparency"] {
        require_finite_attribute(value, property_name, "material", attribute)?;
    }
    Ok(())
}

fn validate_gui_expression_engine(
    property: roxmltree::Node<'_, '_>,
    property_name: &str,
) -> Result<(), CodecError> {
    let root = sole_gui_list(property, property_name, "ExpressionEngine")?;
    let count = gui_list_count(root, property_name, "ExpressionEngine")?;
    if root
        .children()
        .filter(|child| child.is_element() && child.has_tag_name("Expression"))
        .count()
        != count
        || root
            .children()
            .filter(|child| child.is_element() && child.has_tag_name("Expression"))
            .any(|expression| {
                expression.attribute("path").is_none()
                    || expression.attribute("expression").is_none()
            })
    {
        return Err(CodecError::malformed(format_args!(
            "GUI property {property_name} ExpressionEngine count or expression is invalid"
        )));
    }
    Ok(())
}

fn validate_gui_material_reference(
    property: roxmltree::Node<'_, '_>,
    property_name: &str,
) -> Result<(), CodecError> {
    let root = sole_gui_value(property, property_name, "PropertyMaterial")?;
    if !root.has_tag_name("PropertyMaterial") || root.attribute("uuid").is_none() {
        return Err(CodecError::malformed(format_args!(
            "GUI property {property_name} material reference is invalid"
        )));
    }
    Ok(())
}

fn validate_gui_part_shape(
    property: roxmltree::Node<'_, '_>,
    property_name: &str,
) -> Result<(), CodecError> {
    let mut roots = property.children().filter(roxmltree::Node::is_element);
    let first = roots.next();
    if first.is_none_or(|root| root.has_tag_name("Part"))
        && roots.all(|root| root.has_tag_name("ElementMap"))
    {
        return Ok(());
    }
    Err(CodecError::malformed(format_args!(
        "GUI property {property_name} Part shape value is invalid"
    )))
}

fn validate_gui_geometry_list(
    property: roxmltree::Node<'_, '_>,
    property_name: &str,
) -> Result<(), CodecError> {
    let root = sole_gui_list(property, property_name, "GeometryList")?;
    validate_gui_records(
        root,
        property_name,
        "GeometryList",
        "record tag",
        |geometry| !geometry.has_tag_name("Geometry"),
    )
}

fn validate_gui_filletedges(
    property: roxmltree::Node<'_, '_>,
    property_name: &str,
) -> Result<(), CodecError> {
    let root = sole_gui_value(property, property_name, "FilletEdges")?;
    if !root.has_tag_name("FilletEdges") || root.attribute("file").is_none() {
        return Err(CodecError::malformed(format_args!(
            "GUI property {property_name} FilletEdges value is invalid"
        )));
    }
    Ok(())
}

fn validate_gui_shape_list(
    property: roxmltree::Node<'_, '_>,
    property_name: &str,
) -> Result<(), CodecError> {
    let root = sole_gui_list(property, property_name, "ShapeList")?;
    validate_gui_records(root, property_name, "ShapeList", "record", |shape| {
        !shape.has_tag_name("TopoShape")
            || (shape.attribute("file").is_none()
                && shape.attribute("binary").is_none()
                && shape.attribute("brep").is_none())
    })
}

fn validate_gui_constraint_list(
    property: roxmltree::Node<'_, '_>,
    property_name: &str,
) -> Result<(), CodecError> {
    let root = sole_gui_list(property, property_name, "ConstraintList")?;
    validate_gui_records(
        root,
        property_name,
        "ConstraintList",
        "record tag",
        |constraint| !constraint.has_tag_name("Constrain"),
    )
}
