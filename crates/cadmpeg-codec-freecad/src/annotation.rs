// SPDX-License-Identifier: Apache-2.0
//! Annotation object graph recovery.

pub(crate) mod hosts;
pub(crate) mod pmi;
mod text;

use std::collections::{BTreeMap, HashMap};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::names::NativeNameValue;
use cadmpeg_ir::pmi::display::NumberFormat;
use cadmpeg_ir::scalar::FiniteReal;

use crate::native::{
    sole_named_property, AnnotationRuntimeType, ObjectRecord, PropertyRecord,
    SemanticAnnotationRecord,
};

pub(crate) fn transfer(
    ctx: &DecodeContext<'_>,
    objects: &[ObjectRecord],
    properties: &[PropertyRecord],
) -> Result<Vec<SemanticAnnotationRecord>, CodecError> {
    let mut by_owner = HashMap::<&str, Vec<&PropertyRecord>>::new();
    for property in properties {
        if !by_owner.contains_key(property.owner.as_str()) {
            by_owner.insert(&property.owner, Vec::new());
        }
        if let Some(owned) = by_owner.get_mut(property.owner.as_str()) {
            owned.push(property);
        }
    }
    let mut records = Vec::new();
    for object in objects {
        if let Some(kind) = AnnotationRuntimeType::from_label(&object.type_name) {
            let source = by_owner
                .get(object.id().as_str())
                .map_or(&[][..], Vec::as_slice);
            let mut owned = Vec::new();
            owned.extend_from_slice(source);
            owned.sort_by(|left, right| {
                (left.xml.start(), left.xml.end()).cmp(&(right.xml.start(), right.xml.end()))
            });
            let mut references = BTreeMap::new();
            let mut parameters = BTreeMap::new();
            for property in &owned {
                let name = property.name.clone();
                if property.links().is_empty() {
                    parameters.insert(name, property.xml.text().to_owned());
                } else {
                    let mut links = Vec::new();
                    for link in property.links() {
                        links.push(link.clone());
                    }
                    references.insert(name, links);
                }
            }
            let mut text = Vec::new();
            if let Some((name, type_name)) = text_carrier(kind) {
                for property in owned.iter().filter(|property| property.name == name) {
                    match strict_text_values(ctx, property, type_name) {
                        Ok(values) => {
                            text.extend(values.into_iter().filter(|text| !text.trim().is_empty()));
                        }
                        Err(CodecError::ResourceLimit(limit)) => {
                            return Err(CodecError::ResourceLimit(limit))
                        }
                        Err(_) => {}
                    }
                }
            }
            let mut side_entries = Vec::new();
            for property in &owned {
                for name in property.side_entries() {
                    side_entries.push(name.to_owned());
                }
            }
            records.push(SemanticAnnotationRecord {
                id: crate::native::native_id("annotation", object.name()),
                object: object.id().to_owned(),
                kind,
                text,
                references,
                parameters,
                side_entries,
            });
        }
    }
    Ok(records)
}

pub(crate) fn is_annotation_type(type_name: &str) -> bool {
    AnnotationRuntimeType::from_label(type_name).is_some()
}

/// The property whose text an annotation of the runtime type shows, with its
/// property type.
fn text_carrier(runtime_type: AnnotationRuntimeType) -> Option<(&'static str, &'static str)> {
    use AnnotationRuntimeType as Kind;
    match runtime_type {
        Kind::Annotation | Kind::AnnotationLabel => Some(("LabelText", "App::PropertyStringList")),
        Kind::DrawViewAnnotation | Kind::DrawViewAnnotationPython => {
            Some(("Text", "App::PropertyStringList"))
        }
        Kind::DrawRichAnno | Kind::DrawRichAnnoPython => Some(("AnnoText", "App::PropertyString")),
        Kind::DrawViewDimension | Kind::DrawViewDimExtent | Kind::LandmarkDimension => {
            Some(("FormatSpec", "App::PropertyString"))
        }
        Kind::DrawViewBalloon => Some(("Text", "App::PropertyString")),
        Kind::DrawViewSymbol
        | Kind::DrawViewSymbolPython
        | Kind::DrawWeldSymbol
        | Kind::DrawWeldSymbolPython => Some(("TailText", "App::PropertyString")),
        Kind::DrawLeaderLine
        | Kind::DrawLeaderLinePython
        | Kind::DrawViewImage
        | Kind::DrawViewImagePython => None,
    }
}

pub(crate) fn optional_scalar_property(
    ctx: &DecodeContext<'_>,
    properties: &[&PropertyRecord],
    name: &str,
    type_names: &[&str],
) -> Result<Option<f64>, CodecError> {
    let Some(property) = typed_property(properties, name, type_names)? else {
        return Ok(None);
    };
    let attributes = direct_value_attributes(ctx, property, "Float", &["value"])?;
    let value = attributes
        .get("value")
        .and_then(|value| value.parse::<f64>().ok())
        .ok_or_else(|| {
            CodecError::malformed(format_args!(
                "annotation property {} is not a scalar",
                property.id
            ))
        })?;
    Ok(Some(value))
}

fn optional_vector_property(
    ctx: &DecodeContext<'_>,
    properties: &[&PropertyRecord],
    name: &str,
    type_names: &[&str],
) -> Result<Option<[f64; 3]>, CodecError> {
    let Some(property) = typed_property(properties, name, type_names)? else {
        return Ok(None);
    };
    let attributes = direct_value_attributes(
        ctx,
        property,
        "PropertyVector",
        &["valueX", "valueY", "valueZ"],
    )?;
    let x = attributes
        .get("valueX")
        .and_then(|value| value.parse::<f64>().ok());
    let y = attributes
        .get("valueY")
        .and_then(|value| value.parse::<f64>().ok());
    let z = attributes
        .get("valueZ")
        .and_then(|value| value.parse::<f64>().ok());
    match (x, y, z) {
        (Some(x), Some(y), Some(z)) => Ok(Some([x, y, z])),
        _ => Err(CodecError::malformed(format_args!(
            "annotation property {} is not a vector",
            property.id
        ))),
    }
}

/// The value of a Boolean property.
pub(crate) fn bool_property(
    ctx: &DecodeContext<'_>,
    properties: &[&PropertyRecord],
    name: &str,
) -> Result<Option<bool>, CodecError> {
    let Some(property) = typed_property(properties, name, &["App::PropertyBool"])? else {
        return Ok(None);
    };
    let attributes = direct_value_attributes(ctx, property, "Bool", &["value"])?;
    match attributes.get("value").map(String::as_str) {
        Some("true" | "1") => Ok(Some(true)),
        Some("false" | "0") => Ok(Some(false)),
        _ => Err(CodecError::malformed(format_args!(
            "property {} is not a Boolean",
            property.id
        ))),
    }
}

/// The selected index of an enumeration property, with its label where the
/// file stores the enumeration's list.
pub(crate) fn enumeration_property(
    ctx: &DecodeContext<'_>,
    properties: &[&PropertyRecord],
    name: &str,
) -> Result<Option<(usize, Option<String>)>, CodecError> {
    let Some(property) = typed_property(properties, name, &["App::PropertyEnumeration"])? else {
        return Ok(None);
    };
    let xml = ctx.parse_xml(property.xml.text(), "enumeration property")?;
    let root = xml.root_element();
    let index = root
        .children()
        .find(|node| node.has_tag_name("Integer"))
        .and_then(|node| node.attribute("value"))
        .and_then(|value| value.parse::<usize>().ok())
        .ok_or_else(|| {
            CodecError::malformed(format_args!(
                "property {} has no enumeration index",
                property.id
            ))
        })?;
    let label = root
        .children()
        .find(|node| node.has_tag_name("CustomEnumList"))
        .and_then(|list| {
            list.children()
                .filter(|node| node.has_tag_name("Enum"))
                .nth(index)?
                .attribute("value")
                .map(str::to_owned)
        });
    Ok(Some((index, label)))
}

/// The selected entry of an enumeration property: its stored label, or the
/// built-in list's entry at its index.
pub(crate) fn enumeration_entry<'a>(
    selected: Option<&'a (usize, Option<String>)>,
    built_in: &[&'a str],
) -> Option<&'a str> {
    let (index, label) = selected?;
    label.as_deref().or_else(|| built_in.get(*index).copied())
}

/// The property `name`, where it has one of the expected types.
fn typed_property<'a>(
    properties: &[&'a PropertyRecord],
    name: &str,
    type_names: &[&str],
) -> Result<Option<&'a PropertyRecord>, CodecError> {
    Ok(sole_named_property("annotation", properties, name)?
        .filter(|property| type_names.contains(&property.type_name.as_str())))
}

/// The text fragments of the annotation's text property, blank ones too.
fn texts(
    ctx: &DecodeContext<'_>,
    properties: &[&PropertyRecord],
    runtime_type: AnnotationRuntimeType,
) -> Result<Option<Vec<String>>, CodecError> {
    let Some((name, type_name)) = text_carrier(runtime_type) else {
        return Ok(None);
    };
    typed_property(properties, name, &[type_name])?
        .map(|property| strict_text_values(ctx, property, type_name))
        .transpose()
}

fn direct_value_attributes(
    ctx: &DecodeContext<'_>,
    property: &PropertyRecord,
    expected_tag: &str,
    allowed_attributes: &[&str],
) -> Result<BTreeMap<String, String>, CodecError> {
    let document = ctx
        .parse_xml(property.xml.text(), "FreeCAD XML tree")
        .map_err(|error| {
            let CodecError::Malformed(error) = error else {
                return error;
            };
            CodecError::malformed(format_args!(
                "annotation property {} has invalid XML: {error}",
                property.id
            ))
        })?;
    let root = document.root_element();
    if has_non_whitespace_text(root) {
        return Err(CodecError::malformed(format_args!(
            "annotation property {} has unexpected text",
            property.id
        )));
    }
    let mut values = root.children().filter(roxmltree::Node::is_element);
    let Some(value) = values.next() else {
        return Err(CodecError::malformed(format_args!(
            "annotation property {} requires one direct {expected_tag} value",
            property.id
        )));
    };
    if values.next().is_some() {
        return Err(CodecError::malformed(format_args!(
            "annotation property {} requires one direct {expected_tag} value",
            property.id
        )));
    }
    if !value.has_tag_name(expected_tag) {
        return Err(CodecError::malformed(format_args!(
            "annotation property {} has root {}, expected {expected_tag}",
            property.id,
            value.tag_name().name()
        )));
    }
    validate_leaf_value(value, property, allowed_attributes)?;
    let mut attributes = BTreeMap::new();
    for attribute in value.attributes() {
        attributes.insert(attribute.name().to_owned(), attribute.value().to_owned());
    }
    Ok(attributes)
}

fn strict_text_values(
    ctx: &DecodeContext<'_>,
    property: &PropertyRecord,
    expected_type: &str,
) -> Result<Vec<String>, CodecError> {
    if property.type_name != expected_type {
        return Err(CodecError::malformed(format_args!(
            "annotation property {} has runtime type {}, expected {expected_type}",
            property.id, property.type_name
        )));
    }
    if expected_type == "App::PropertyString" {
        let attributes = direct_value_attributes(ctx, property, "String", &["value"])?;
        let value = attributes
            .into_iter()
            .find_map(|(name, value)| (name == "value").then_some(value))
            .ok_or_else(|| {
                CodecError::malformed(format_args!(
                    "annotation property {} string value is missing value",
                    property.id
                ))
            })?;
        return Ok(vec![value]);
    }
    let document = ctx
        .parse_xml(property.xml.text(), "FreeCAD XML tree")
        .map_err(|error| {
            let CodecError::Malformed(error) = error else {
                return error;
            };
            CodecError::malformed(format_args!(
                "annotation property {} has invalid XML: {error}",
                property.id
            ))
        })?;
    let root = document.root_element();
    if has_non_whitespace_text(root) {
        return Err(CodecError::malformed(format_args!(
            "annotation property {} has unexpected text",
            property.id
        )));
    }
    let mut values = root.children().filter(roxmltree::Node::is_element);
    let Some(string_list) = values.next() else {
        return Err(CodecError::malformed(format_args!(
            "annotation property {} requires one direct StringList value",
            property.id
        )));
    };
    if values.next().is_some() {
        return Err(CodecError::malformed(format_args!(
            "annotation property {} requires one direct StringList value",
            property.id
        )));
    }
    if !string_list.has_tag_name("StringList") {
        return Err(CodecError::malformed(format_args!(
            "annotation property {} has root {}, expected StringList",
            property.id,
            string_list.tag_name().name()
        )));
    }
    validate_attributes(string_list, property, &["count"])?;
    let count = string_list
        .attribute("count")
        .and_then(|value| value.parse::<usize>().ok())
        .ok_or_else(|| {
            CodecError::malformed(format_args!(
                "annotation property {} StringList has an invalid count",
                property.id
            ))
        })?;
    if has_non_whitespace_text(string_list) {
        return Err(CodecError::malformed(format_args!(
            "annotation property {} StringList has unexpected text",
            property.id
        )));
    }
    let found = string_list
        .children()
        .filter(roxmltree::Node::is_element)
        .count();
    if found != count {
        return Err(CodecError::malformed(format_args!(
            "annotation property {} StringList count={count} but {} direct String values were found",
            property.id,
            found
        )));
    }
    let mut texts = Vec::new();
    for string in string_list.children().filter(roxmltree::Node::is_element) {
        if !string.has_tag_name("String") {
            return Err(CodecError::malformed(format_args!(
                "annotation property {} StringList has an unexpected child {}",
                property.id,
                string.tag_name().name()
            )));
        }
        validate_leaf_value(string, property, &["value"])?;
        let value = string.attribute("value").ok_or_else(|| {
            CodecError::malformed(format_args!(
                "annotation property {} String value is missing value",
                property.id
            ))
        })?;
        texts.push(value.to_owned());
    }
    Ok(texts)
}

fn validate_leaf_value(
    value: roxmltree::Node<'_, '_>,
    property: &PropertyRecord,
    allowed_attributes: &[&str],
) -> Result<(), CodecError> {
    validate_attributes(value, property, allowed_attributes)?;
    if value.children().any(|child| child.is_element()) || has_non_whitespace_text(value) {
        return Err(CodecError::malformed(format_args!(
            "annotation property {} value {} has nested content",
            property.id,
            value.tag_name().name()
        )));
    }
    Ok(())
}

fn validate_attributes(
    value: roxmltree::Node<'_, '_>,
    property: &PropertyRecord,
    allowed_attributes: &[&str],
) -> Result<(), CodecError> {
    if value
        .attributes()
        .any(|attribute| !allowed_attributes.contains(&attribute.name()))
    {
        return Err(CodecError::malformed(format_args!(
            "annotation property {} value {} has unsupported attributes",
            property.id,
            value.tag_name().name()
        )));
    }
    Ok(())
}

fn has_non_whitespace_text(value: roxmltree::Node<'_, '_>) -> bool {
    value
        .children()
        .any(|child| child.is_text() && child.text().is_some_and(|text| !text.trim().is_empty()))
}

/// What a dimension object measures.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DimensionType {
    Distance,
    DistanceX,
    DistanceY,
    Radius,
    Diameter,
    Angle,
    Angle3Pt,
    Area,
    /// Another selection, by its label or its index.
    Other(NativeNameValue),
}

/// The selection of a dimension's `Type`. A dimension that stores none has
/// the first.
pub(crate) fn dimension_type(
    ctx: &DecodeContext<'_>,
    properties: &[&PropertyRecord],
) -> Result<DimensionType, CodecError> {
    const BUILT_IN: &[&str] = &[
        "Distance",
        "DistanceX",
        "DistanceY",
        "DistanceZ",
        "Radius",
        "Diameter",
        "Angle",
        "Angle3Pt",
        "Area",
    ];
    let Some(selected) = enumeration_property(ctx, properties, "Type")? else {
        return Ok(DimensionType::Distance);
    };
    let (index, _) = &selected;
    Ok(match enumeration_entry(Some(&selected), BUILT_IN) {
        Some("Distance") => DimensionType::Distance,
        Some("DistanceX") => DimensionType::DistanceX,
        Some("DistanceY") => DimensionType::DistanceY,
        Some("Radius") => DimensionType::Radius,
        Some("Diameter") => DimensionType::Diameter,
        Some("Angle") => DimensionType::Angle,
        Some("Angle3Pt") => DimensionType::Angle3Pt,
        Some("Area") => DimensionType::Area,
        label => DimensionType::Other(match label.and_then(NonBlankString::new) {
            Some(label) => NativeNameValue::Text(label),
            None => NativeNameValue::Integers(vec![i64::try_from(*index)
                .map_err(|_| CodecError::malformed("dimension type index exceeds i64"))?]),
        }),
    })
}

/// The meaning of a `FormatSpec`: `%.Nf` is `decimals: N`, `%.Nw` the same
/// with trailing zeros removed, and `%Xr` a rounding to `X`; the text around
/// the specifier is the prefix and suffix. Another conversion has none.
fn number_format(spec: &str) -> Option<NumberFormat> {
    let start = spec.find('%')?;
    let rest = &spec[start + 1..];
    let (decimals, trim_zeros, round_to, length) = if let Some(places) = rest.strip_prefix('.') {
        let digits = places.find(|character: char| !character.is_ascii_digit())?;
        let decimals = places[..digits].parse::<u8>().ok()?;
        let trim_zeros = match places[digits..].chars().next()? {
            'f' => false,
            'w' => true,
            _ => return None,
        };
        (Some(decimals), trim_zeros, None, digits + 2)
    } else {
        let digits =
            rest.find(|character: char| !(character.is_ascii_digit() || character == '.'))?;
        if digits == 0 || !rest[digits..].starts_with('r') {
            return None;
        }
        let increment = FiniteReal::new(rest[..digits].parse().ok()?)?;
        (None, false, Some(increment), digits + 1)
    };
    Some(NumberFormat {
        prefix: Some(spec[..start].to_owned()),
        suffix: Some(rest[length..].to_owned()),
        decimals,
        trim_zeros: Some(trim_zeros),
        round_to,
        unit_shown: None,
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::is_annotation_type;
    use crate::test_support::presentation;
    use crate::test_support::test_archive::{archive, archive_entries, assert_valid_document};
    use crate::FcstdCodec;
    use cadmpeg_ir::pmi::{Placement, PmiAnnotation, PmiTarget, PresentationForm};
    use cadmpeg_ir::{Codec, DecodeOptions};
    use std::io::Cursor;

    #[test]
    fn annotation_registry_uses_exact_runtime_types() {
        for runtime_type in [
            "App::Annotation",
            "App::AnnotationLabel",
            "TechDraw::DrawViewAnnotation",
            "TechDraw::DrawViewAnnotationPython",
            "TechDraw::DrawRichAnno",
            "TechDraw::DrawRichAnnoPython",
            "TechDraw::DrawViewDimension",
            "TechDraw::DrawViewDimExtent",
            "TechDraw::LandmarkDimension",
            "TechDraw::DrawViewBalloon",
            "TechDraw::DrawLeaderLine",
            "TechDraw::DrawLeaderLinePython",
            "TechDraw::DrawViewSymbol",
            "TechDraw::DrawViewSymbolPython",
            "TechDraw::DrawWeldSymbol",
            "TechDraw::DrawWeldSymbolPython",
            "TechDraw::DrawViewImage",
            "TechDraw::DrawViewImagePython",
        ] {
            assert!(is_annotation_type(runtime_type), "{runtime_type}");
        }
        for runtime_type in [
            "Custom::AnnotationCache",
            "TechDraw::DrawViewDatum",
            "TechDraw::DrawViewTolerance",
            "TechDraw::DrawViewDraft",
            "PartDesign::FeatureAddSub",
        ] {
            assert!(!is_annotation_type(runtime_type), "{runtime_type}");
        }
    }

    /// The stated value of one stored property.
    fn option(annotation: &PmiAnnotation, name: &str) -> serde_json::Value {
        let (_, value) = annotation
            .native_options
            .iter()
            .chain(&annotation.source_settings)
            .find(|(key, _)| key.as_str().strip_prefix("fcstd:") == Some(name))
            .unwrap_or_else(|| panic!("{name}"));
        cadmpeg_core::serde_erase::json::to_value(value).expect("option")
    }

    fn length(value: f64) -> serde_json::Value {
        cadmpeg_core::json!({"kind": "length", "value": {"kind": "literal", "value": value}})
    }

    #[test]
    fn transfers_app_annotation_text_and_position_carriers() {
        let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2">
 <Object type="App::Annotation" name="Note"/>
 <Object type="App::AnnotationLabel" name="Label"/>
</Objects>
<ObjectData Count="2">
 <Object name="Note"><Properties Count="2">
  <Property name="LabelText" type="App::PropertyStringList"><StringList count="1"><String value="NOTE"/></StringList></Property>
  <Property name="Position" type="App::PropertyVector"><PropertyVector valueX="1" valueY="2" valueZ="3"/></Property>
 </Properties></Object>
 <Object name="Label"><Properties Count="3">
  <Property name="BasePosition" type="App::PropertyVector"><PropertyVector valueX="10" valueY="20" valueZ="30"/></Property>
  <Property name="LabelText" type="App::PropertyStringList"><StringList count="1"><String value="LABEL"/></StringList></Property>
  <Property name="TextPosition" type="App::PropertyVector"><PropertyVector valueX="4" valueY="5" valueZ="6"/></Property>
 </Properties></Object>
</ObjectData></Document>"#;
        let result = FcstdCodec
            .decode(
                &mut Cursor::new(archive(document)),
                &DecodeOptions::default(),
            )
            .expect("App annotations");

        for (name, text, at) in [
            ("Note", "NOTE", [1.0, 2.0, 3.0]),
            ("Label", "LABEL", [14.0, 25.0, 36.0]),
        ] {
            let (_, shown) = presentation(result.ir(), name);
            assert_eq!(shown.form, Some(PresentationForm::Note));
            assert_eq!(shown.text.as_deref(), Some(text));
            let Some(Placement::Point(point)) = &shown.placement else {
                panic!("{name} is at {:?}", shown.placement)
            };
            assert_eq!([point.x, point.y, point.z], at);
        }
        assert_eq!(
            option(presentation(result.ir(), "Label").0, "BasePosition"),
            cadmpeg_core::json!({
                "kind": "vector",
                "value": {"x": 10.0, "y": 20.0, "z": 30.0}
            })
        );
    }

    #[test]
    fn rejects_noncanonical_annotation_value_roots_and_attributes() {
        fn app_annotation_document(label_text: &str, position: &str) -> String {
            format!(
                r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="App::Annotation" name="Note"/></Objects>
<ObjectData Count="1"><Object name="Note"><Properties Count="2"><Property name="LabelText" type="App::PropertyStringList">{label_text}</Property><Property name="Position" type="App::PropertyVector">{position}</Property></Properties></Object></ObjectData></Document>"#
            )
        }

        fn techdraw_annotation_document(x: &str) -> String {
            format!(
                r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="TechDraw::DrawViewAnnotation" name="Note"/></Objects>
<ObjectData Count="1"><Object name="Note"><Properties Count="3"><Property name="Text" type="App::PropertyStringList"><StringList count="1"><String value="NOTE"/></StringList></Property><Property name="X" type="App::PropertyDistance">{x}</Property><Property name="Y" type="App::PropertyDistance"><Float value="20"/></Property></Properties></Object></ObjectData></Document>"#
            )
        }

        fn rich_annotation_document(text: &str) -> String {
            format!(
                r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="TechDraw::DrawRichAnno" name="Rich"/></Objects>
<ObjectData Count="1"><Object name="Rich"><Properties Count="3"><Property name="AnnoText" type="App::PropertyString">{text}</Property><Property name="X" type="App::PropertyDistance"><Float value="10"/></Property><Property name="Y" type="App::PropertyDistance"><Float value="20"/></Property></Properties></ObjectData></Document>"#
            )
        }

        fn dimension_document(format_spec: &str) -> String {
            format!(
                r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="TechDraw::DrawViewDimension" name="Dimension"/></Objects>
<ObjectData Count="1"><Object name="Dimension"><Properties Count="3"><Property name="FormatSpec" type="App::PropertyString">{format_spec}</Property><Property name="X" type="App::PropertyDistance"><Float value="10"/></Property><Property name="Y" type="App::PropertyDistance"><Float value="20"/></Property></Properties></Object></ObjectData></Document>"#
            )
        }

        let documents = [
            (
                "nested string list child",
                app_annotation_document(
                    r#"<StringList count="1"><Wrapper><String value="BAD"/></Wrapper></StringList>"#,
                    r#"<PropertyVector valueX="1" valueY="2" valueZ="3"/>"#,
                ),
            ),
            (
                "string list count mismatch",
                app_annotation_document(
                    r#"<StringList count="2"><String value="ONE"/></StringList>"#,
                    r#"<PropertyVector valueX="1" valueY="2" valueZ="3"/>"#,
                ),
            ),
            (
                "string list uppercase attribute",
                app_annotation_document(
                    r#"<StringList count="1"><String Value="BAD"/></StringList>"#,
                    r#"<PropertyVector valueX="1" valueY="2" valueZ="3"/>"#,
                ),
            ),
            (
                "string list wrong direct child",
                app_annotation_document(
                    r#"<StringList count="1"><Float value="1"/></StringList>"#,
                    r#"<PropertyVector valueX="1" valueY="2" valueZ="3"/>"#,
                ),
            ),
            (
                "property significant text",
                app_annotation_document(
                    r#"prefix<StringList count="1"><String value="NOTE"/></StringList>"#,
                    r#"<PropertyVector valueX="1" valueY="2" valueZ="3"/>"#,
                ),
            ),
            (
                "duplicate string list roots",
                app_annotation_document(
                    r#"<StringList count="1"><String value="ONE"/></StringList><StringList count="1"><String value="TWO"/></StringList>"#,
                    r#"<PropertyVector valueX="1" valueY="2" valueZ="3"/>"#,
                ),
            ),
            (
                "vector wrapper",
                app_annotation_document(
                    r#"<StringList count="1"><String value="NOTE"/></StringList>"#,
                    r#"<Wrapper><PropertyVector valueX="1" valueY="2" valueZ="3"/></Wrapper>"#,
                ),
            ),
            (
                "vector unsupported attribute",
                app_annotation_document(
                    r#"<StringList count="1"><String value="NOTE"/></StringList>"#,
                    r#"<PropertyVector valueX="1" valueY="2" valueZ="3" Value="4"/>"#,
                ),
            ),
            (
                "vector missing attribute",
                app_annotation_document(
                    r#"<StringList count="1"><String value="NOTE"/></StringList>"#,
                    r#"<PropertyVector valueX="1" valueY="2"/>"#,
                ),
            ),
            (
                "vector duplicate roots",
                app_annotation_document(
                    r#"<StringList count="1"><String value="NOTE"/></StringList>"#,
                    r#"<PropertyVector valueX="1" valueY="2" valueZ="3"/><PropertyVector valueX="4" valueY="5" valueZ="6"/>"#,
                ),
            ),
            (
                "scalar uppercase attribute",
                techdraw_annotation_document(r#"<Float Value="10"/>"#),
            ),
            (
                "string uppercase attribute",
                rich_annotation_document(r#"<String Value="BAD"/>"#),
            ),
            (
                "format duplicate attribute spellings",
                dimension_document(r#"<String value="A" Value="B"/>"#),
            ),
        ];
        for (case, document) in documents {
            assert!(
                matches!(
                    FcstdCodec.decode(
                        &mut Cursor::new(archive(&document)),
                        &DecodeOptions::default(),
                    ),
                    Err(cadmpeg_ir::DecodeFailure::Codec(
                        cadmpeg_core::CodecError::Malformed(_)
                    ))
                ),
                "{case}"
            );
        }
    }

    #[test]
    fn rejects_incomplete_annotation_position_carriers() {
        let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="TechDraw::DrawViewAnnotation" name="Note"/></Objects>
<ObjectData Count="1"><Object name="Note"><Properties Count="2">
<Property name="Text" type="App::PropertyStringList"><StringList count="1"><String value="NOTE"/></StringList></Property>
<Property name="X" type="App::PropertyDistance"><Float value="10"/></Property>
</Properties></Object></ObjectData></Document>"#;
        let error = FcstdCodec
            .decode(
                &mut Cursor::new(archive(document)),
                &DecodeOptions::default(),
            )
            .expect_err("incomplete annotation position");

        assert!(matches!(
            error,
            cadmpeg_ir::DecodeFailure::Codec(cadmpeg_core::CodecError::Malformed(message))
                if message.contains("position requires both X and Y")
        ));
    }

    #[test]
    fn accepts_historical_techdraw_annotation_position_types() {
        let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2">
 <Object type="TechDraw::DrawViewAnnotation" name="Note"/>
 <Object type="TechDraw::DrawRichAnno" name="Rich"/>
</Objects>
<ObjectData Count="2">
 <Object name="Note"><Properties Count="3">
  <Property name="Text" type="App::PropertyStringList"><StringList count="1"><String value="NOTE"/></StringList></Property>
  <Property name="X" type="App::PropertyFloat"><Float value="10"/></Property>
  <Property name="Y" type="App::PropertyLength"><Float value="20"/></Property>
 </Properties></Object>
 <Object name="Rich"><Properties Count="3">
  <Property name="AnnoText" type="App::PropertyString"><String value="RICH"/></Property>
  <Property name="X" type="App::PropertyLength"><Float value="30"/></Property>
  <Property name="Y" type="App::PropertyFloat"><Float value="40"/></Property>
 </Properties></Object>
</ObjectData></Document>"#;
        let result = FcstdCodec
            .decode(
                &mut Cursor::new(archive(document)),
                &DecodeOptions::default(),
            )
            .expect("historical annotation positions");

        for (name, x, y) in [("Note", 10.0, 20.0), ("Rich", 30.0, 40.0)] {
            let (annotation, shown) = presentation(result.ir(), name);
            assert_eq!(shown.placement, None);
            let stored = |name| option(annotation, name)["value"]["value"].clone();
            assert_eq!(
                [stored("X"), stored("Y")],
                [x, y].map(serde_json::Value::from)
            );
        }
        assert!(crate::test_support::validate_native(result.ir()).is_empty());
        assert_valid_document(result.ir());
    }

    #[test]
    fn techdraw_annotations_keep_page_coordinates_as_parameters() {
        let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="3"><Object type="TechDraw::DrawViewDimension" name="Dim"/><Object type="TechDraw::DrawViewBalloon" name="Balloon"/><Object type="TechDraw::DrawViewAnnotation" name="Note"/></Objects>
<ObjectData Count="3">
<Object name="Dim"><Properties Count="2"><Property name="X" type="App::PropertyDistance"><Float value="10"/></Property><Property name="Y" type="App::PropertyDistance"><Float value="20"/></Property></Properties></Object>
<Object name="Balloon"><Properties Count="2"><Property name="X" type="App::PropertyDistance"><Float value="10"/></Property><Property name="Y" type="App::PropertyDistance"><Float value="20"/></Property></Properties></Object>
<Object name="Note"><Properties Count="2"><Property name="X" type="App::PropertyDistance"><Float value="10"/></Property><Property name="Y" type="App::PropertyDistance"><Float value="20"/></Property></Properties></Object>
</ObjectData></Document>"#;
        let result = FcstdCodec
            .decode(
                &mut Cursor::new(archive(document)),
                &DecodeOptions::default(),
            )
            .unwrap();
        for name in ["Dim", "Balloon", "Note"] {
            let (annotation, shown) = presentation(result.ir(), name);
            assert_eq!(shown.placement, None);
            assert_eq!(option(annotation, "X"), length(10.0));
            assert_eq!(option(annotation, "Y"), length(20.0));
        }
    }

    #[test]
    fn rejects_duplicate_annotation_carrier_values() {
        let documents = [
            r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="TechDraw::DrawViewAnnotation" name="Note"/></Objects>
<ObjectData Count="1"><Object name="Note"><Properties Count="3">
<Property name="Text" type="App::PropertyStringList"><StringList count="1"><String value="NOTE"/></StringList></Property>
<Property name="X" type="App::PropertyDistance"><Float value="10"/><Float value="11"/></Property>
<Property name="Y" type="App::PropertyDistance"><Float value="20"/></Property>
</Properties></Object></ObjectData></Document>"#,
            r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="TechDraw::DrawViewDimension" name="Dimension"/></Objects>
<ObjectData Count="1"><Object name="Dimension"><Properties Count="3">
<Property name="FormatSpec" type="App::PropertyString"><String value="A"/><String value="B"/></Property>
<Property name="X" type="App::PropertyDistance"><Float value="10"/></Property>
<Property name="Y" type="App::PropertyDistance"><Float value="20"/></Property>
</Properties></Object></ObjectData></Document>"#,
        ];
        for document in documents {
            assert!(matches!(
                FcstdCodec.decode(
                    &mut Cursor::new(archive(document)),
                    &DecodeOptions::default(),
                ),
                Err(cadmpeg_ir::DecodeFailure::Codec(
                    cadmpeg_core::CodecError::Malformed(_)
                ))
            ));
        }
    }

    #[test]
    fn an_annotation_property_of_another_type_stays_an_option() {
        let documents = [
            r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="App::Annotation" name="Note"/></Objects>
<ObjectData Count="1"><Object name="Note"><Properties Count="2">
<Property name="LabelText" type="App::PropertyString"><String value="NOTE"/></Property>
<Property name="Position" type="App::PropertyVector"><PropertyVector valueX="1" valueY="2" valueZ="3"/></Property>
</Properties></Object></ObjectData></Document>"#,
            r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="App::Annotation" name="Note"/></Objects>
<ObjectData Count="1"><Object name="Note"><Properties Count="2">
<Property name="LabelText" type="App::PropertyStringList"><StringList count="1"><String value="NOTE"/></StringList></Property>
<Property name="Position" type="App::PropertyString"><String value="1,2,3"/></Property>
</Properties></Object></ObjectData></Document>"#,
        ];
        for (document, name, stored) in [
            (documents[0], "LabelText", "NOTE"),
            (documents[1], "Position", "1,2,3"),
        ] {
            let result = FcstdCodec
                .decode(
                    &mut Cursor::new(archive(document)),
                    &DecodeOptions::default(),
                )
                .expect("a property of another type refuses no document");
            let (annotation, shown) = presentation(result.ir(), "Note");
            assert_eq!(shown.text.is_none(), name == "LabelText");
            assert_eq!(shown.placement.is_none(), name == "Position");
            assert_eq!(option(annotation, name)["value"]["value"], stored);
            assert_valid_document(result.ir());
        }
    }

    #[test]
    fn separates_semantic_annotations_from_drawing_relationships() {
        let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="4">
 <Object type="Part::Feature" name="Model" id="1"/>
 <Object type="TechDraw::DrawViewPart" name="View" id="2"/>
 <Object type="TechDraw::DrawViewDimension" name="Dimension" id="3"/>
 <Object type="TechDraw::DrawViewAnnotation" name="Note" id="4"/>
</Objects>
<ObjectData Count="4">
 <Object name="Model"><Properties Count="0"/></Object>
 <Object name="View"><Properties Count="1"><Property name="Source" type="App::PropertyLink"><Link value="Model"/></Property></Properties></Object>
 <Object name="Dimension"><Properties Count="6">
  <Property name="BaseView" type="App::PropertyLink"><Link value="View"/></Property>
  <Property name="References2D" type="App::PropertyLinkSubList"><LinkSubList count="1"><Link obj="Model" sub="Edge1"/></LinkSubList></Property>
  <Property name="Source3d" type="App::PropertyLinkSubList"><LinkSubList count="1"><Link obj="Model" sub="Edge2"/></LinkSubList></Property>
  <Property name="FormatSpec" type="App::PropertyString"><String value="12.5 mm"/></Property>
  <Property name="X" type="App::PropertyDistance"><Float value="10"/></Property>
  <Property name="Y" type="App::PropertyDistance"><Float value="20"/></Property>
 </Properties></Object>
 <Object name="Note"><Properties Count="2">
  <Property name="Text" type="App::PropertyStringList"><StringList count="1"><String value="INSPECT"/></StringList></Property>
  <Property name="View" type="App::PropertyLink"><Link value="View"/></Property>
 </Properties></Object>
</ObjectData></Document>"#;
        let result = FcstdCodec
            .decode(
                &mut Cursor::new(archive(document)),
                &DecodeOptions::default(),
            )
            .expect("semantic annotations");
        let namespace = result.ir().native.namespace_any("fcstd").expect("native");
        let annotations = namespace
            .arena_as::<crate::native::SemanticAnnotationRecord>("annotations")
            .expect("annotations");
        let drawings = namespace
            .arena_as::<crate::native::DrawingRecord>("drawings")
            .expect("drawings");
        assert_eq!(annotations.len(), 2);
        let dimension = annotations
            .iter()
            .find(|annotation| annotation.object.ends_with("#Dimension"))
            .expect("dimension");
        assert_eq!(dimension.text, ["12.5 mm"]);
        assert_eq!(
            dimension.references["References2D"][0]
                .as_ref()
                .expect("reference")
                .subelements(),
            ["Edge1"]
        );
        let note = annotations
            .iter()
            .find(|annotation| annotation.object.ends_with("#Note"))
            .expect("note");
        assert_eq!(note.text, ["INSPECT"]);
        let drawing_dimension = drawings
            .iter()
            .find(|drawing| drawing.object.ends_with("#Dimension"))
            .expect("drawing dimension");
        assert_eq!(
            drawing_dimension.relationships["BaseView"][0]
                .as_ref()
                .expect("relationship")
                .object(),
            Some("fcstd:native:object#View")
        );
        assert_eq!(drawing_dimension.sources.len(), 2);
        assert_eq!(
            drawing_dimension.sources[1]
                .as_ref()
                .expect("source")
                .subelements(),
            ["Edge2"]
        );
        assert!(result
            .ir()
            .model
            .drawings
            .iter()
            .all(|drawing| !drawing.id.as_str().ends_with("#Dimension:entity")));
        let (semantic, _) = crate::test_support::dimension(result.ir(), "Dimension");
        let (shown, depiction) = presentation(result.ir(), "Dimension");
        assert_eq!(depiction.semantics, vec![semantic.id.clone()]);
        assert_eq!(depiction.placement, None);
        assert_eq!(depiction.text, None);
        let text = |text: &str| cadmpeg_core::json!({"kind": "text", "value": {"kind": "literal", "value": text}});
        let links = |text_of: &str| cadmpeg_core::json!({"kind": "list", "value": [text(text_of)]});
        assert_eq!(option(shown, "FormatSpec"), text("12.5 mm"));
        assert_eq!(option(semantic, "BaseView"), links("View"));
        assert_eq!(option(semantic, "Source3d"), links("Model.Edge2"));
        assert!(matches!(
            semantic.targets.as_slice(),
            [target] if matches!(&target.entity, PmiTarget::Unresolved { .. })
        ));
        let (note, shown) = presentation(result.ir(), "Note");
        assert_eq!(shown.form, Some(PresentationForm::Note));
        assert_eq!(shown.text.as_deref(), Some("INSPECT"));
        assert_eq!(option(note, "View"), links("View"));
        assert!(crate::test_support::validate_native(result.ir()).is_empty());
        assert_valid_document(result.ir());
    }

    #[test]
    pub(crate) fn transfers_remaining_semantic_annotation_families_and_assets() {
        let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="6">
 <Object type="Part::Feature" name="Model" id="1"/>
 <Object type="TechDraw::DrawViewBalloon" name="Balloon" id="2"/>
 <Object type="TechDraw::DrawLeaderLine" name="Leader" id="3"/>
 <Object type="TechDraw::DrawViewSymbol" name="Symbol" id="4"/>
 <Object type="TechDraw::DrawViewDatum" name="Datum" id="5"/>
 <Object type="TechDraw::DrawViewTolerance" name="Tolerance" id="6"/>
</Objects>
<ObjectData Count="6">
 <Object name="Model"><Properties Count="0"/></Object>
 <Object name="Balloon"><Properties Count="2">
  <Property name="Text" type="App::PropertyString"><String value="7"/></Property>
  <Property name="Source" type="App::PropertyLinkSub"><LinkSub value="Model" count="1"><Sub value="Face1"/></LinkSub></Property>
 </Properties></Object>
 <Object name="Leader"><Properties Count="1"><Property name="Text" type="App::PropertyString"><String value="LEAD"/></Property></Properties></Object>
 <Object name="Symbol"><Properties Count="1"><Property name="Symbol" type="App::PropertyFileIncluded"><FileIncluded file="symbol.svg"/></Property></Properties></Object>
 <Object name="Datum"><Properties Count="1"><Property name="LabelText" type="App::PropertyString"><String value="A"/></Property></Properties></Object>
 <Object name="Tolerance"><Properties Count="1"><Property name="Text" type="App::PropertyString"><String value="0.1"/></Property></Properties></Object>
</ObjectData></Document>"#;
        let result = FcstdCodec
            .decode(
                &mut Cursor::new(archive_entries(&[
                    ("Document.xml", document.as_bytes()),
                    ("symbol.svg", b"<svg/>"),
                ])),
                &DecodeOptions::default(),
            )
            .expect("annotation families");
        assert_eq!(result.ir().model.pmi.len(), 3);
        let (balloon, shown) = presentation(result.ir(), "Balloon");
        assert_eq!(shown.form, Some(PresentationForm::Balloon { tip: None }));
        assert_eq!(shown.text.as_deref(), Some("7"));
        assert_eq!(
            option(balloon, "Source"),
            cadmpeg_core::json!({
                "kind": "list",
                "value": [{"kind": "text", "value": {"kind": "literal", "value": "Model.Face1"}}]
            })
        );
        let (_, leader) = presentation(result.ir(), "Leader");
        assert_eq!(
            leader.form,
            Some(PresentationForm::Leader { path: Vec::new() })
        );
        let (_, symbol) = presentation(result.ir(), "Symbol");
        assert_eq!(symbol.form, Some(PresentationForm::Symbol));
        assert_eq!(symbol.assets.len(), 1);
        let [asset] = result.ir().model.assets.as_slice() else {
            panic!("one picture")
        };
        assert_eq!(asset.id.as_str(), symbol.assets[0].as_str());
        assert_eq!(
            asset
                .media_type
                .as_ref()
                .map(cadmpeg_core::text::NonBlankString::as_str),
            Some("image/svg+xml")
        );
        assert!(matches!(
            &asset.content,
            cadmpeg_ir::assets::AssetContent::Embedded { data } if data.as_bytes() == b"<svg/>"
        ));
        assert!(crate::test_support::validate_native(result.ir()).is_empty());
        assert_valid_document(result.ir());
    }
}
