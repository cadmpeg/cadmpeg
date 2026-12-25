// SPDX-License-Identifier: Apache-2.0
//! The value grammars of drawing format and cosmetic records.

use cadmpeg_core::text::is_guid_hyphenated;
use cadmpeg_core::CodecError;

use crate::native::parse_bool;

pub(super) fn validate_gui_techdraw_list(
    property: roxmltree::Node<'_, '_>,
    property_name: &str,
    list_tag: &str,
    record_tag: &str,
    mut validate: impl FnMut(roxmltree::Node<'_, '_>, &str) -> Result<(), CodecError>,
) -> Result<(), CodecError> {
    let mut roots = property.children().filter(roxmltree::Node::is_element);
    let Some(root) = roots.next().filter(|_| roots.next().is_none()) else {
        return Err(gui_techdraw_error(
            property_name,
            &format!("requires exactly one {list_tag} value"),
        ));
    };
    if !root.has_tag_name(list_tag) {
        return Err(gui_techdraw_error(
            property_name,
            &format!("requires a leading {list_tag} value"),
        ));
    }
    for record in counted_elements(root, property_name, list_tag, "count")? {
        if !record.has_tag_name(record_tag)
            || record.attribute("type") != Some(format!("TechDraw::{record_tag}").as_str())
        {
            return Err(gui_techdraw_error(
                property_name,
                &format!("{list_tag} has an invalid record type"),
            ));
        }
        validate(record, property_name)?;
    }
    Ok(())
}

fn gui_record_fields<'a, 'input>(
    record: roxmltree::Node<'a, 'input>,
) -> Vec<roxmltree::Node<'a, 'input>> {
    record
        .children()
        .filter(roxmltree::Node::is_element)
        .collect()
}

pub(super) fn validate_gui_geom_format_record(
    record: roxmltree::Node<'_, '_>,
    property_name: &str,
) -> Result<(), CodecError> {
    let fields = gui_record_fields(record);
    if !(5..=6).contains(&fields.len()) {
        return Err(gui_techdraw_error(
            property_name,
            "GeomFormat has an invalid field sequence",
        ));
    }
    for (field, expected_tag) in
        fields
            .iter()
            .zip(["GeomIndex", "Style", "Weight", "Color", "Visible"])
    {
        if !field.has_tag_name(expected_tag) || field.children().any(|node| node.is_element()) {
            return Err(gui_techdraw_error(
                property_name,
                "GeomFormat has a nested or out-of-order field",
            ));
        }
        if field.attribute("value").is_none() {
            return Err(gui_techdraw_error(
                property_name,
                "GeomFormat field has no value",
            ));
        }
    }
    if let Some(line_number) = fields.get(5) {
        if !(line_number.has_tag_name("LineNumber") || line_number.has_tag_name("ISOLineNumber"))
            || line_number.children().any(|node| node.is_element())
        {
            return Err(gui_techdraw_error(
                property_name,
                "GeomFormat has an invalid line-number field",
            ));
        }
        parse_gui_techdraw_integer(*line_number, property_name)?;
    }
    parse_gui_techdraw_integer(fields[0], property_name)?;
    parse_gui_techdraw_integer(fields[1], property_name)?;
    let weight = fields[2]
        .attribute("value")
        .and_then(|value| value.parse::<f64>().ok())
        .ok_or_else(|| gui_techdraw_error(property_name, "GeomFormat has an invalid weight"))?;
    if !weight.is_finite() {
        return Err(gui_techdraw_error(
            property_name,
            "GeomFormat has a non-finite weight",
        ));
    }
    let Some(color) = fields[3].attribute("value") else {
        return Err(gui_techdraw_error(property_name, "GeomFormat has no color"));
    };
    if !(color.len() == 7 || color.len() == 9)
        || !color.starts_with('#')
        || !color.bytes().skip(1).all(|byte| byte.is_ascii_hexdigit())
    {
        return Err(gui_techdraw_error(
            property_name,
            "GeomFormat has an invalid color",
        ));
    }
    if parse_bool(fields[4].attribute("value").unwrap_or_default()).is_none() {
        return Err(gui_techdraw_error(
            property_name,
            "GeomFormat has an invalid visibility",
        ));
    }
    Ok(())
}

pub(super) fn validate_gui_center_line_record(
    record: roxmltree::Node<'_, '_>,
    property_name: &str,
) -> Result<(), CodecError> {
    let fields = gui_record_fields(record);
    let prefix = [
        "Start",
        "End",
        "Mode",
        "HShift",
        "VShift",
        "Rotate",
        "Extend",
        "Type",
        "Flip",
        "Faces",
        "Edges",
        "CLPoints",
        "Style",
        "Weight",
        "Color",
        "Visible",
        "GeometryType",
    ];
    if fields.len() < prefix.len() + 10 + 1 {
        return Err(gui_techdraw_error(
            property_name,
            "CenterLine has an incomplete field sequence",
        ));
    }
    for (field, expected_tag) in fields.iter().take(prefix.len()).zip(prefix) {
        if !field.has_tag_name(expected_tag) {
            return Err(gui_techdraw_error(
                property_name,
                "CenterLine has an out-of-order field",
            ));
        }
    }
    for index in [2, 3, 4, 5, 6, 7, 8, 12, 13, 14, 15, 16] {
        if fields[index].children().any(|node| node.is_element()) {
            return Err(gui_techdraw_error(
                property_name,
                "CenterLine has a nested field",
            ));
        }
    }
    validate_gui_techdraw_point(fields[0], property_name)?;
    validate_gui_techdraw_point(fields[1], property_name)?;
    let mode = parse_gui_techdraw_integer_value(fields[2], property_name, "Mode")?;
    if !(0..=2).contains(&mode) {
        return Err(gui_techdraw_error(
            property_name,
            "CenterLine has an unsupported Mode",
        ));
    }
    for field in fields.iter().skip(3).take(4) {
        parse_gui_techdraw_finite(*field, property_name)?;
    }
    let line_type = parse_gui_techdraw_integer_value(fields[7], property_name, "Type")?;
    if !(0..=2).contains(&line_type) {
        return Err(gui_techdraw_error(
            property_name,
            "CenterLine has an unsupported Type",
        ));
    }
    validate_gui_techdraw_boolean(fields[8], property_name)?;
    validate_gui_center_line_string_collection(
        fields[9],
        property_name,
        "Faces",
        "FaceCount",
        "Face",
    )?;
    validate_gui_center_line_string_collection(
        fields[10],
        property_name,
        "Edges",
        "EdgeCount",
        "Edge",
    )?;
    validate_gui_center_line_string_collection(
        fields[11],
        property_name,
        "CLPoints",
        "CLPointCount",
        "CLPoint",
    )?;
    parse_gui_techdraw_integer_named(fields[12], property_name, "Style")?;
    parse_gui_techdraw_finite(fields[13], property_name)?;
    validate_gui_techdraw_color(fields[14], property_name)?;
    validate_gui_techdraw_boolean(fields[15], property_name)?;
    let geometry_type = TechDrawGeometryType::try_from(parse_gui_techdraw_integer_value(
        fields[16],
        property_name,
        "GeometryType",
    )?)
    .map_err(|()| unsupported_geometry_type(property_name))?;
    validate_gui_techdraw_geometry_branch(
        &fields,
        prefix.len(),
        property_name,
        geometry_type,
        true,
    )?;
    Ok(())
}

fn validate_gui_center_line_string_collection(
    field: roxmltree::Node<'_, '_>,
    property_name: &str,
    container_tag: &str,
    count_attribute: &str,
    item_tag: &str,
) -> Result<(), CodecError> {
    if !field.has_tag_name(container_tag) {
        return Err(gui_techdraw_error(
            property_name,
            "CenterLine has an invalid collection field",
        ));
    }
    for item in counted_elements(
        field,
        property_name,
        "CenterLine collection",
        count_attribute,
    )? {
        if !item.has_tag_name(item_tag)
            || item.attribute("value").is_none()
            || item.children().any(|node| node.is_element())
        {
            return Err(gui_techdraw_error(
                property_name,
                "CenterLine collection has an invalid item",
            ));
        }
    }
    Ok(())
}

pub(super) fn validate_gui_cosmetic_edge_record(
    record: roxmltree::Node<'_, '_>,
    property_name: &str,
) -> Result<(), CodecError> {
    let fields = gui_record_fields(record);
    if fields.len() < 16 {
        return Err(gui_techdraw_error(
            property_name,
            "CosmeticEdge has an incomplete field sequence",
        ));
    }
    let format_fields = ["Style", "Weight", "Color", "Visible", "GeometryType"];
    for (field, expected_tag) in fields.iter().take(format_fields.len()).zip(format_fields) {
        if !field.has_tag_name(expected_tag) || field.children().any(|node| node.is_element()) {
            return Err(gui_techdraw_error(
                property_name,
                "CosmeticEdge has a nested or out-of-order format field",
            ));
        }
        if field.attribute("value").is_none() {
            return Err(gui_techdraw_error(
                property_name,
                "CosmeticEdge format field has no value",
            ));
        }
    }
    parse_gui_techdraw_integer_named(fields[0], property_name, "Style")?;
    parse_gui_techdraw_finite(fields[1], property_name)?;
    validate_gui_techdraw_color(fields[2], property_name)?;
    validate_gui_techdraw_boolean(fields[3], property_name)?;
    let geometry_type = TechDrawGeometryType::try_from(
        fields[4]
            .attribute("value")
            .ok_or_else(|| {
                gui_techdraw_error(property_name, "CosmeticEdge GeometryType has no value")
            })?
            .parse::<i64>()
            .map_err(|_| {
                gui_techdraw_error(property_name, "CosmeticEdge GeometryType is not an integer")
            })?,
    )
    .map_err(|()| unsupported_geometry_type(property_name))?;

    validate_gui_techdraw_geometry_branch(
        &fields,
        format_fields.len(),
        property_name,
        geometry_type,
        false,
    )?;
    Ok(())
}

/// A `TechDraw` `GeomType` discriminant supported by the GUI validator.
#[derive(Clone, Copy, PartialEq, Eq)]
enum TechDrawGeometryType {
    Circle,
    ArcOfCircle,
    Generic,
}

impl TechDrawGeometryType {
    fn as_i64(self) -> i64 {
        match self {
            Self::Circle => 1,
            Self::ArcOfCircle => 2,
            Self::Generic => 7,
        }
    }
}

impl TryFrom<i64> for TechDrawGeometryType {
    type Error = ();

    fn try_from(value: i64) -> Result<Self, Self::Error> {
        match value {
            1 => Ok(Self::Circle),
            2 => Ok(Self::ArcOfCircle),
            7 => Ok(Self::Generic),
            _ => Err(()),
        }
    }
}

fn validate_gui_techdraw_geometry_branch(
    fields: &[roxmltree::Node<'_, '_>],
    base_start: usize,
    property_name: &str,
    expected_geometry_type: TechDrawGeometryType,
    allow_iso_line_number: bool,
) -> Result<(), CodecError> {
    if fields.len() < base_start + 10 {
        return Err(gui_techdraw_error(
            property_name,
            "TechDraw geometry has no complete BaseGeom sequence",
        ));
    }
    validate_gui_techdraw_base_geom(
        &fields[base_start..base_start + 10],
        property_name,
        expected_geometry_type,
    )?;
    let mut cursor = base_start + 10;
    let branch_field_count = match expected_geometry_type {
        TechDrawGeometryType::Circle => 2,
        TechDrawGeometryType::ArcOfCircle => 9,
        TechDrawGeometryType::Generic => 1,
    };
    let required_fields = cursor + branch_field_count;
    if fields.len() != required_fields && fields.len() != required_fields + 1 {
        return Err(gui_techdraw_error(
            property_name,
            "TechDraw geometry has an invalid branch field sequence",
        ));
    }

    match expected_geometry_type {
        TechDrawGeometryType::Circle => {
            if !fields[cursor].has_tag_name("Center") {
                return Err(gui_techdraw_error(
                    property_name,
                    "TechDraw circle has an invalid center field",
                ));
            }
            validate_gui_techdraw_point(fields[cursor], property_name)?;
            cursor += 1;
            if !fields[cursor].has_tag_name("Radius") {
                return Err(gui_techdraw_error(
                    property_name,
                    "TechDraw circle has an invalid radius field",
                ));
            }
            parse_gui_techdraw_finite(fields[cursor], property_name)?;
            if fields[cursor].children().any(|node| node.is_element()) {
                return Err(gui_techdraw_error(
                    property_name,
                    "TechDraw circle has a nested radius field",
                ));
            }
            cursor += 1;
        }
        TechDrawGeometryType::ArcOfCircle => {
            if !fields[cursor].has_tag_name("Center") {
                return Err(gui_techdraw_error(
                    property_name,
                    "TechDraw arc has an invalid center field",
                ));
            }
            validate_gui_techdraw_point(fields[cursor], property_name)?;
            cursor += 1;
            if !fields[cursor].has_tag_name("Radius") {
                return Err(gui_techdraw_error(
                    property_name,
                    "TechDraw arc has an invalid radius field",
                ));
            }
            parse_gui_techdraw_finite(fields[cursor], property_name)?;
            if fields[cursor].children().any(|node| node.is_element()) {
                return Err(gui_techdraw_error(
                    property_name,
                    "TechDraw arc has a nested radius field",
                ));
            }
            cursor += 1;
            for expected_tag in ["Start", "End", "Middle"] {
                if !fields[cursor].has_tag_name(expected_tag) {
                    return Err(gui_techdraw_error(
                        property_name,
                        "TechDraw arc has an out-of-order point field",
                    ));
                }
                validate_gui_techdraw_point(fields[cursor], property_name)?;
                cursor += 1;
            }
            for expected_tag in ["StartAngle", "EndAngle"] {
                if !fields[cursor].has_tag_name(expected_tag) {
                    return Err(gui_techdraw_error(
                        property_name,
                        "TechDraw arc has an out-of-order angle field",
                    ));
                }
                parse_gui_techdraw_finite(fields[cursor], property_name)?;
                if fields[cursor].children().any(|node| node.is_element()) {
                    return Err(gui_techdraw_error(
                        property_name,
                        "TechDraw arc has a nested angle field",
                    ));
                }
                cursor += 1;
            }
            for expected_tag in ["Clockwise", "Large"] {
                if !fields[cursor].has_tag_name(expected_tag) {
                    return Err(gui_techdraw_error(
                        property_name,
                        "TechDraw arc has an out-of-order Boolean field",
                    ));
                }
                validate_gui_techdraw_boolean(fields[cursor], property_name)?;
                cursor += 1;
            }
        }
        TechDrawGeometryType::Generic => {
            if !fields[cursor].has_tag_name("Points") {
                return Err(gui_techdraw_error(
                    property_name,
                    "TechDraw generic geometry has no Points field",
                ));
            }
            validate_gui_techdraw_points(fields[cursor], property_name)?;
            cursor += 1;
        }
    }

    if cursor < fields.len() {
        let line_number = fields[cursor].has_tag_name("LineNumber")
            || (allow_iso_line_number && fields[cursor].has_tag_name("ISOLineNumber"));
        if cursor + 1 != fields.len() || !line_number {
            return Err(gui_techdraw_error(
                property_name,
                "TechDraw geometry has an invalid trailing field",
            ));
        }
        parse_gui_techdraw_integer_named(fields[cursor], property_name, "LineNumber")?;
        if fields[cursor].children().any(|node| node.is_element()) {
            return Err(gui_techdraw_error(
                property_name,
                "TechDraw geometry line number is nested",
            ));
        }
    }
    Ok(())
}

fn validate_gui_techdraw_base_geom(
    fields: &[roxmltree::Node<'_, '_>],
    property_name: &str,
    expected_geometry_type: TechDrawGeometryType,
) -> Result<(), CodecError> {
    let expected = [
        "GeomType",
        "ExtractType",
        "EdgeClass",
        "HLRVisible",
        "Reversed",
        "Ref3D",
        "Cosmetic",
        "Source",
        "SourceIndex",
        "CosmeticTag",
    ];
    let geometry_type_value = gui_techdraw_base_geom_value(fields[0], expected[0], property_name)?;
    for (field, expected_tag) in fields.iter().zip(expected).skip(1) {
        gui_techdraw_base_geom_value(*field, expected_tag, property_name)?;
    }
    let geometry_type = geometry_type_value
        .parse::<i64>()
        .map_err(|_| gui_techdraw_error(property_name, "TechDraw GeomType is not an integer"))?;
    if geometry_type != expected_geometry_type.as_i64() {
        return Err(gui_techdraw_error(
            property_name,
            "TechDraw GeometryType and GeomType disagree",
        ));
    }
    for index in [1, 2, 5, 7, 8] {
        parse_gui_techdraw_integer_named(fields[index], property_name, expected[index])?;
    }
    for index in [3, 4, 6] {
        validate_gui_techdraw_boolean(fields[index], property_name)?;
    }
    Ok(())
}

fn gui_techdraw_base_geom_value<'a>(
    field: roxmltree::Node<'a, '_>,
    expected_tag: &str,
    property_name: &str,
) -> Result<&'a str, CodecError> {
    if !field.has_tag_name(expected_tag) || field.children().any(|node| node.is_element()) {
        return Err(gui_techdraw_error(
            property_name,
            "TechDraw BaseGeom has a nested or out-of-order field",
        ));
    }
    field
        .attribute("value")
        .ok_or_else(|| gui_techdraw_error(property_name, "TechDraw BaseGeom field has no value"))
}

fn validate_gui_techdraw_points(
    field: roxmltree::Node<'_, '_>,
    property_name: &str,
) -> Result<(), CodecError> {
    for point in counted_elements(field, property_name, "TechDraw Points", "PointsCount")? {
        if !point.has_tag_name("Point") || point.children().any(|node| node.is_element()) {
            return Err(gui_techdraw_error(
                property_name,
                "TechDraw Points has an invalid point record",
            ));
        }
        validate_gui_techdraw_point(point, property_name)?;
    }
    Ok(())
}

pub(super) fn validate_gui_cosmetic_vertex_record(
    record: roxmltree::Node<'_, '_>,
    property_name: &str,
) -> Result<(), CodecError> {
    let fields = gui_record_fields(record);
    if !(15..=16).contains(&fields.len()) {
        return Err(gui_techdraw_error(
            property_name,
            "CosmeticVertex has an invalid field sequence",
        ));
    }
    let base_fields = [
        "Point",
        "Extract",
        "HLRVisible",
        "Ref3D",
        "IsCenter",
        "Cosmetic",
        "CosmeticLink",
        "CosmeticTag",
    ];
    for (field, expected_tag) in fields.iter().zip(base_fields) {
        if !field.has_tag_name(expected_tag) {
            break;
        }
        if field.children().any(|node| node.is_element()) {
            return Err(gui_techdraw_error(
                property_name,
                "CosmeticVertex has a nested field",
            ));
        }
    }
    if fields
        .iter()
        .zip(base_fields)
        .any(|(field, expected_tag)| !field.has_tag_name(expected_tag))
    {
        return Err(gui_techdraw_error(
            property_name,
            "CosmeticVertex has an out-of-order field",
        ));
    }
    let mut cursor = base_fields.len();
    if fields[cursor].has_tag_name("VertexTag") {
        validate_gui_techdraw_uuid(fields[cursor], property_name, "VertexTag")?;
        cursor += 1;
    }
    let tail_fields = [
        "PermaPoint",
        "LinkGeom",
        "Color",
        "Size",
        "Style",
        "Visible",
        "Tag",
    ];
    if fields.len() != cursor + tail_fields.len()
        || fields[cursor..]
            .iter()
            .zip(tail_fields)
            .any(|(field, expected_tag)| !field.has_tag_name(expected_tag))
    {
        return Err(gui_techdraw_error(
            property_name,
            "CosmeticVertex has an out-of-order field",
        ));
    }
    for field in &fields {
        if field.children().any(|node| node.is_element()) {
            return Err(gui_techdraw_error(
                property_name,
                "CosmeticVertex has a nested field",
            ));
        }
    }
    validate_gui_techdraw_point(fields[0], property_name)?;
    parse_gui_techdraw_integer_named(fields[1], property_name, "Extract")?;
    validate_gui_techdraw_boolean(fields[2], property_name)?;
    parse_gui_techdraw_integer_named(fields[3], property_name, "Ref3D")?;
    validate_gui_techdraw_boolean(fields[4], property_name)?;
    validate_gui_techdraw_boolean(fields[5], property_name)?;
    parse_gui_techdraw_integer_named(fields[6], property_name, "CosmeticLink")?;
    if fields[7].attribute("value").is_none() {
        return Err(gui_techdraw_error(
            property_name,
            "CosmeticVertex CosmeticTag has no value",
        ));
    }
    validate_gui_techdraw_point(fields[cursor], property_name)?;
    parse_gui_techdraw_integer_named(fields[cursor + 1], property_name, "LinkGeom")?;
    validate_gui_techdraw_color(fields[cursor + 2], property_name)?;
    parse_gui_techdraw_finite(fields[cursor + 3], property_name)?;
    parse_gui_techdraw_integer_named(fields[cursor + 4], property_name, "Style")?;
    validate_gui_techdraw_boolean(fields[cursor + 5], property_name)?;
    validate_gui_techdraw_uuid(fields[cursor + 6], property_name, "Tag")?;
    Ok(())
}

fn validate_gui_techdraw_point(
    field: roxmltree::Node<'_, '_>,
    property_name: &str,
) -> Result<(), CodecError> {
    if field.children().any(|node| node.is_element()) {
        return Err(gui_techdraw_error(
            property_name,
            "TechDraw point has a nested field",
        ));
    }
    for attribute in ["X", "Y", "Z"] {
        let text = field
            .attribute(attribute)
            .ok_or_else(|| gui_techdraw_error(property_name, "point has no coordinate"))?;
        gui_techdraw_finite(
            text,
            property_name,
            [
                "point has an invalid coordinate",
                "point has a non-finite coordinate",
            ],
        )?;
    }
    Ok(())
}

fn validate_gui_techdraw_boolean(
    field: roxmltree::Node<'_, '_>,
    property_name: &str,
) -> Result<(), CodecError> {
    let value = gui_techdraw_value(field, property_name, "TechDraw Boolean has no value")?;
    if parse_bool(value).is_none() {
        return Err(gui_techdraw_error(
            property_name,
            "TechDraw has an invalid Boolean",
        ));
    }
    Ok(())
}

fn validate_gui_techdraw_color(
    field: roxmltree::Node<'_, '_>,
    property_name: &str,
) -> Result<(), CodecError> {
    let color = gui_techdraw_value(field, property_name, "TechDraw color has no value")?;
    if !(color.len() == 7 || color.len() == 9)
        || !color.starts_with('#')
        || !color.bytes().skip(1).all(|byte| byte.is_ascii_hexdigit())
    {
        return Err(gui_techdraw_error(
            property_name,
            "TechDraw has an invalid color",
        ));
    }
    Ok(())
}

fn parse_gui_techdraw_finite(
    field: roxmltree::Node<'_, '_>,
    property_name: &str,
) -> Result<(), CodecError> {
    let text = gui_techdraw_value(field, property_name, "TechDraw scalar has no value")?;
    gui_techdraw_finite(
        text,
        property_name,
        [
            "TechDraw scalar is invalid",
            "TechDraw scalar is non-finite",
        ],
    )
}

fn parse_gui_techdraw_integer_named(
    field: roxmltree::Node<'_, '_>,
    property_name: &str,
    field_name: &str,
) -> Result<(), CodecError> {
    parse_gui_techdraw_integer_value(field, property_name, field_name).map(|_| ())
}

fn parse_gui_techdraw_integer_value(
    field: roxmltree::Node<'_, '_>,
    property_name: &str,
    field_name: &str,
) -> Result<i64, CodecError> {
    gui_techdraw_value(field, property_name, "TechDraw integer has no value")?
        .parse::<i64>()
        .map_err(|_| {
            gui_techdraw_error(
                property_name,
                &format!("TechDraw {field_name} integer is invalid"),
            )
        })
}

fn validate_gui_techdraw_uuid(
    field: roxmltree::Node<'_, '_>,
    property_name: &str,
    field_name: &str,
) -> Result<(), CodecError> {
    let value = gui_techdraw_value(field, property_name, "CosmeticVertex tag has no value")?;
    if !is_guid_hyphenated(value) {
        return Err(gui_techdraw_error(
            property_name,
            &format!("CosmeticVertex {field_name} is not a UUID"),
        ));
    }
    Ok(())
}

fn parse_gui_techdraw_integer(
    field: roxmltree::Node<'_, '_>,
    property_name: &str,
) -> Result<(), CodecError> {
    gui_techdraw_value(field, property_name, "GeomFormat field has no value")?
        .parse::<i64>()
        .map(|_| ())
        .map_err(|_| gui_techdraw_error(property_name, "GeomFormat has an invalid integer"))
}

/// A `TechDraw` `GeomType` this decoder has no reading for.
fn unsupported_geometry_type(property_name: &str) -> CodecError {
    CodecError::NotImplemented(format!(
        "GUI property {property_name} TechDraw geometry has an unsupported GeometryType"
    ))
}

/// The `value` attribute of a field, or an error that says `missing`.
fn gui_techdraw_value<'a>(
    field: roxmltree::Node<'a, '_>,
    property_name: &str,
    missing: &str,
) -> Result<&'a str, CodecError> {
    field
        .attribute("value")
        .ok_or_else(|| gui_techdraw_error(property_name, missing))
}

/// Reads a finite number. The messages are for text that is no number and for
/// a number that is not finite.
fn gui_techdraw_finite(
    text: &str,
    property_name: &str,
    [invalid, non_finite]: [&str; 2],
) -> Result<(), CodecError> {
    let value = text
        .parse::<f64>()
        .map_err(|_| gui_techdraw_error(property_name, invalid))?;
    if !value.is_finite() {
        return Err(gui_techdraw_error(property_name, non_finite));
    }
    Ok(())
}

/// The child elements of `node`, whose number `count_attribute` states.
fn counted_elements<'a, 'input: 'a>(
    node: roxmltree::Node<'a, 'input>,
    property_name: &str,
    owner: &str,
    count_attribute: &str,
) -> Result<impl Iterator<Item = roxmltree::Node<'a, 'input>>, CodecError> {
    let refused = |detail| gui_techdraw_error(property_name, &format!("{owner} {detail}"));
    let count = node
        .attribute(count_attribute)
        .ok_or_else(|| refused("has no count"))?
        .parse::<usize>()
        .map_err(|_| refused("has an invalid count"))?;
    let elements = node.children().filter(roxmltree::Node::is_element);
    if elements.clone().count() != count {
        return Err(refused("count does not match its records"));
    }
    Ok(elements)
}

fn gui_techdraw_error(property_name: &str, detail: &str) -> CodecError {
    CodecError::malformed(format_args!("GUI property {property_name} {detail}"))
}
