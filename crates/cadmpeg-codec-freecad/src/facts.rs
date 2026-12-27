// SPDX-License-Identifier: Apache-2.0
//! The stored properties of one object as neutral facts.
//!
//! A record states each stored property once: in the member whose meaning it
//! has, or under its own name in `native_options` or `source_settings`. A
//! property that no value there can state is unstated, and the record's
//! producer charges a loss that names it.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::assets::{image_media_type, Asset, AssetId};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::native::native_record_id;
use cadmpeg_ir::pmi::PmiTarget;
use cadmpeg_ir::scalar::{Angle, FiniteReal, Length, PositiveLength};
use cadmpeg_ir::units::FiniteVector;
use cadmpeg_ir::units::{FinitePoint3, FiniteVector3};

use crate::native::{
    id_key, model_id, native_id, sole_named_property, LinkTarget, PropertyBody, PropertyRecord,
    ValueRecord,
};

pub(crate) struct Facts<'a, 'ctx> {
    pub(crate) ctx: &'a DecodeContext<'ctx>,
    pub(crate) owned: &'a [&'a PropertyRecord],
    pub(crate) consumed: BTreeSet<&'a str>,
    pub(crate) unstated: Vec<String>,
}

impl<'a, 'ctx> Facts<'a, 'ctx> {
    pub(crate) fn new(ctx: &'a DecodeContext<'ctx>, owned: &'a [&'a PropertyRecord]) -> Self {
        Self {
            ctx,
            owned,
            consumed: BTreeSet::new(),
            unstated: Vec::new(),
        }
    }

    pub(crate) fn consume_typed(&mut self, names: &[&'static str], type_name: &str) {
        self.consume_where(names, |stored| stored == type_name);
    }

    pub(crate) fn consume_links(&mut self, names: &[&'static str]) {
        self.consume_where(names, is_link_type);
    }

    fn consume_where(&mut self, names: &[&'static str], admits: impl Fn(&str) -> bool) {
        for property in self.owned {
            if names.contains(&property.name.as_str()) && admits(&property.type_name) {
                self.consumed.insert(&property.name);
            }
        }
    }

    pub(crate) fn stored(&self, name: &str) -> Result<Option<&'a PropertyRecord>, CodecError> {
        sole_named_property("object", self.owned, name)
    }

    pub(crate) fn peek(&self, name: &str, tag: &str) -> Result<Option<&'a str>, CodecError> {
        Ok(self
            .stored(name)?
            .and_then(|property| attribute(property, tag)))
    }

    pub(crate) fn peek_length(&self, name: &str) -> Result<Option<PositiveLength>, CodecError> {
        Ok(self
            .peek(name, "Float")?
            .and_then(|text| text.parse().ok())
            .and_then(PositiveLength::new))
    }

    pub(crate) fn length(
        &mut self,
        name: &'static str,
    ) -> Result<Option<PositiveLength>, CodecError> {
        let length = self.peek_length(name)?;
        if length.is_some() {
            self.consumed.insert(name);
        }
        Ok(length)
    }

    pub(crate) fn real(&mut self, name: &'static str) -> Result<Option<FiniteReal>, CodecError> {
        let real = self
            .peek(name, "Float")?
            .and_then(|text| text.parse().ok())
            .and_then(FiniteReal::new);
        if real.is_some() {
            self.consumed.insert(name);
        }
        Ok(real)
    }

    pub(crate) fn flag(&mut self, name: &'static str) -> Result<Option<bool>, CodecError> {
        let flag = bool_property(self.ctx, self.owned, name)?;
        if flag.is_some() {
            self.consumed.insert(name);
        }
        Ok(flag)
    }

    pub(crate) fn peek_selection(
        &self,
        name: &str,
        built_in: &[&'static str],
    ) -> Result<Option<&'static str>, CodecError> {
        let selected = enumeration_property(self.ctx, self.owned, name)?;
        let entry = enumeration_entry(selected.as_ref(), built_in);
        Ok(built_in
            .iter()
            .copied()
            .find(|candidate| entry == Some(*candidate)))
    }

    pub(crate) fn text(
        &mut self,
        name: &'static str,
    ) -> Result<Option<NonBlankString>, CodecError> {
        let Some(text) = self.peek(name, "String")? else {
            return Ok(None);
        };
        let stated = NonBlankString::new(text.to_owned());
        if stated.is_some() || text.is_empty() {
            self.consumed.insert(name);
        }
        Ok(stated)
    }

    pub(crate) fn vector(
        &mut self,
        name: &'static str,
    ) -> Result<Option<FiniteVector<3>>, CodecError> {
        let vector = self
            .stored(name)?
            .filter(|property| property.type_name == "App::PropertyVector")
            .and_then(|property| property.values().first())
            .and_then(vector_value);
        if vector.is_some() {
            self.consumed.insert(name);
        }
        Ok(vector)
    }

    pub(crate) fn assets(
        &mut self,
        entries: &BTreeMap<String, View<'_>>,
        stated: &mut BTreeMap<AssetId, Asset>,
    ) -> Result<Vec<AssetId>, CodecError> {
        let mut shown = Vec::new();
        for property in self.owned {
            if property.type_name != "App::PropertyFileIncluded" {
                continue;
            }
            let inline = |value: &ValueRecord| value.attributes.contains_key("data");
            let mut unread = property.values().iter().any(inline);
            for name in property.side_entries() {
                let Some(bytes) = entries.get(name).map(|entry| entry.window()) else {
                    unread = true;
                    continue;
                };
                let entry = native_id("entry", name);
                let id = AssetId::mint(model_id("asset", &entry, "file"))
                    .map_err(CodecError::malformed)?;
                if !stated.contains_key(&id) {
                    let Some(mut asset) = Asset::embed(
                        self.ctx,
                        "retain FreeCAD included file",
                        id.clone(),
                        Some(name.as_str()).filter(|name| !name.trim().is_empty()),
                        image_media_type(name),
                        bytes,
                    )?
                    else {
                        continue;
                    };
                    asset.native_ref = native_record_id(entry);
                    stated.insert(id.clone(), asset);
                }
                shown.push(id);
            }
            if !unread {
                self.consumed.insert(property.name.as_str());
            }
        }
        Ok(shown)
    }

    pub(crate) fn symbol_picture(
        &mut self,
        stated: &mut BTreeMap<AssetId, Asset>,
    ) -> Result<Option<AssetId>, CodecError> {
        let markup = self
            .stored("Symbol")?
            .filter(|property| property.type_name == "App::PropertyString")
            .and_then(|property| Some((property, attribute(property, "String")?)))
            .filter(|(_, text)| text.contains('<'));
        let Some((property, text)) = markup else {
            return Ok(None);
        };
        match self.ctx.parse_xml(text, "drawing symbol SVG") {
            Ok(xml) if xml.root_element().has_tag_name("svg") => {}
            Err(CodecError::ResourceLimit(limit)) => return Err(CodecError::ResourceLimit(limit)),
            _ => return Ok(None),
        }
        let id = AssetId::mint(model_id("asset", &property.id, "text"))
            .map_err(CodecError::malformed)?;
        let Some(mut asset) = Asset::embed(
            self.ctx,
            "retain FreeCAD symbol picture",
            id.clone(),
            None,
            Some("image/svg+xml"),
            text.as_bytes(),
        )?
        else {
            return Ok(None);
        };
        asset.native_ref = native_record_id(property.id.clone());
        stated.insert(id.clone(), asset);
        self.consumed.insert("Symbol");
        Ok(Some(id))
    }

    pub(crate) fn rest(&mut self, mut place: impl FnMut(&str, CodecName, NativeOption)) {
        for property in self.owned {
            let name = property.name.as_str();
            if self.consumed.contains(name) || property.is_transient() || states_nothing(property) {
                continue;
            }
            let value = option(property).filter(|_| !is_picture(property));
            match codec_name(name).zip(value) {
                Some((key, value)) => place(name, key, value),
                None => self.unstated.push(name.to_owned()),
            }
        }
    }
}

fn is_link_type(type_name: &str) -> bool {
    type_name.starts_with("App::PropertyLink") || type_name.starts_with("App::PropertyXLink")
}

pub(crate) fn codec_name(name: &str) -> Option<CodecName> {
    CodecName::new(&cadmpeg_ir::codec_id!("fcstd"), name)
}

fn is_picture(property: &PropertyRecord) -> bool {
    property.name == "Symbol"
        && property.type_name == "App::PropertyString"
        && attribute(property, "String").is_some_and(|text| text.contains('<'))
}

fn states_nothing(property: &PropertyRecord) -> bool {
    let PropertyBody::Persisted { values, .. } = &property.body else {
        return false;
    };
    property.type_name == "App::PropertyExpressionEngine"
        && values.iter().all(|value| value.tag != "Expression")
}

pub(crate) fn point(vector: FiniteVector<3>) -> Option<FinitePoint3> {
    let [x, y, z] = vector.get();
    FinitePoint3::new(cadmpeg_ir::math::Point3 { x, y, z })
}

pub(crate) fn vector_value(value: &ValueRecord) -> Option<FiniteVector<3>> {
    let vector = [
        value.attributes.get("valueX")?.parse().ok()?,
        value.attributes.get("valueY")?.parse().ok()?,
        value.attributes.get("valueZ")?.parse().ok()?,
    ];
    FiniteVector::new(vector)
}

pub(crate) fn attribute<'a>(property: &'a PropertyRecord, tag: &str) -> Option<&'a str> {
    let (value, others) = property.values().split_first()?;
    (value.tag == tag && others.iter().all(|other| other.tag != tag))
        .then_some(value)?
        .attributes
        .get("value")
        .map(String::as_str)
}

fn link_names(link: &LinkTarget) -> Vec<String> {
    let object = id_key(link.object().unwrap_or_default());
    if link.subelements().is_empty() {
        return vec![object.to_owned()];
    }
    link.subelements()
        .iter()
        .map(|subelement| format!("{object}.{subelement}"))
        .collect()
}

pub(crate) fn link_text(link: &LinkTarget) -> String {
    let names = link_names(link).join(", ");
    match link.document_name() {
        Some(document) => format!("{document}#{names}"),
        None => names,
    }
}

pub(crate) fn link_targets(link: &LinkTarget) -> Option<Vec<PmiTarget>> {
    let name = |text: String| NonBlankString::new(text);
    match (link.document_name(), link.object()) {
        (Some(document), Some(object)) if link.subelements().is_empty() => {
            Some(vec![PmiTarget::External {
                document: name(document.to_owned())?,
                object: name(object.to_owned())?,
            }])
        }
        (None, Some(_)) => link_names(link)
            .into_iter()
            .map(|text| {
                let codec = cadmpeg_ir::codec_id!("fcstd");
                name(text).map(|text| PmiTarget::unresolved(codec, text))
            })
            .collect(),
        _ => None,
    }
}

pub(crate) fn option(property: &PropertyRecord) -> Option<NativeOption> {
    let kind = property.type_name.as_str();
    if is_link_type(kind) {
        let PropertyBody::Persisted { links, .. } = &property.body else {
            return None;
        };
        let mut names = Vec::new();
        for link in links.iter().flatten() {
            if link.document_name().is_some() {
                return None;
            }
            for name in link_names(link) {
                names.push(NativeOption::text(name));
            }
        }
        return Some(NativeOption::List(names));
    }
    let integer = |text: &str| {
        Some(NativeOption::Integer(Dimension::Literal(
            text.parse().ok()?,
        )))
    };
    let real = |text: &str| {
        Some(NativeOption::Real(Dimension::Literal(FiniteReal::new(
            text.parse().ok()?,
        )?)))
    };
    let items = |tag: &str, attribute: &str, of: &dyn Fn(&str) -> Option<NativeOption>| {
        let (root, values) = property.values().split_first()?;
        let count: usize = root.attributes.get("count")?.parse().ok()?;
        let items = values
            .iter()
            .filter(|value| value.tag == tag)
            .map(|value| of(value.attributes.get(attribute)?))
            .collect::<Option<Vec<_>>>()?;
        (items.len() == count).then_some(NativeOption::List(items))
    };
    match kind {
        "App::PropertyBool" => Some(NativeOption::Bool(Dimension::Literal(
            crate::native::parse_bool(attribute(property, "Bool")?)?,
        ))),
        "App::PropertyEnumeration"
        | "App::PropertyInteger"
        | "App::PropertyIntegerConstraint"
        | "App::PropertyPercent" => integer(attribute(property, "Integer")?),
        "App::PropertyLength" | "App::PropertyDistance" => Some(NativeOption::Length(
            Dimension::Literal(Length::new(attribute(property, "Float")?.parse().ok()?)?),
        )),
        "App::PropertyAngle" => Some(NativeOption::Angle(Dimension::Literal(Angle::new(
            attribute(property, "Float")?
                .parse::<f64>()
                .ok()?
                .to_radians(),
        )?))),
        "App::PropertyFloat" | "App::PropertyFloatConstraint" | "App::PropertyPrecision" => {
            real(attribute(property, "Float")?)
        }
        "App::PropertyString"
        | "App::PropertyFont"
        | "App::PropertyUUID"
        | "App::PropertyFile"
        | "App::PropertyFileIncluded"
        | "App::PropertyPath"
        | "App::PropertyPersistentObject" => {
            let tag = property.values().first()?.tag.as_str();
            Some(NativeOption::text(attribute(property, tag)?))
        }
        "App::PropertyVector" | "App::PropertyVectorDistance" | "App::PropertyDirection" => {
            let vector = vector_value(property.sole_value("PropertyVector")?)?;
            let [x, y, z] = vector.get();
            FiniteVector3::new(cadmpeg_ir::math::Vector3 { x, y, z }).map(NativeOption::Vector)
        }
        "App::PropertyPosition" => {
            point(vector_value(property.sole_value("PropertyVector")?)?).map(NativeOption::Point)
        }
        "App::PropertyColor" => integer(
            property
                .sole_value("PropertyColor")?
                .attributes
                .get("value")?,
        ),
        "Materials::PropertyMaterial" => {
            let value = property.sole_value("PropertyMaterial")?;
            let has_image = ["image", "imagePath"].iter().any(|name| {
                value
                    .attributes
                    .get(*name)
                    .is_some_and(|text| !text.is_empty())
            });
            if has_image {
                return None;
            }
            Some(NativeOption::text(value.attributes.get("uuid")?.as_str()))
        }
        "App::PropertyStringList" => items("String", "value", &|text: &str| {
            Some(NativeOption::text(text))
        }),
        "App::PropertyIntegerList" => items("I", "v", &integer),
        _ => None,
    }
}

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

pub(crate) fn typed_property<'a>(
    properties: &[&'a PropertyRecord],
    name: &str,
    type_names: &[&str],
) -> Result<Option<&'a PropertyRecord>, CodecError> {
    Ok(sole_named_property("annotation", properties, name)?
        .filter(|property| type_names.contains(&property.type_name.as_str())))
}

pub(crate) fn enumeration_entry<'a>(
    selected: Option<&'a (usize, Option<String>)>,
    built_in: &[&'a str],
) -> Option<&'a str> {
    let (index, label) = selected?;
    label.as_deref().or_else(|| built_in.get(*index).copied())
}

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

pub(crate) fn direct_value_attributes(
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

pub(crate) fn has_non_whitespace_text(value: roxmltree::Node<'_, '_>) -> bool {
    value
        .children()
        .any(|child| child.is_text() && child.text().is_some_and(|text| !text.trim().is_empty()))
}

pub(crate) fn validate_leaf_value(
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

pub(crate) fn validate_attributes(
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
