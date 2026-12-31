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
use cadmpeg_ir::design::names::{CodecName, NativeName, NativeNameValue};
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::selection::{NativeOwner, PickTarget, Picked};
use cadmpeg_ir::design::units::Quantity;
use cadmpeg_ir::native::native_record_id;
use cadmpeg_ir::pmi::PmiTarget;
use cadmpeg_ir::scalar::FiniteVector;
use cadmpeg_ir::scalar::{Angle, FiniteReal, Length, PositiveLength};
use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector3};

use crate::enumeration::Enumeration;
use crate::native::{
    id_key, model_id, native_id, property_bool_word, stored_property, LinkTarget, PropertyBody,
    PropertyRecord, ValueRecord,
};
use crate::property_type::link_form;

#[derive(Clone)]
pub(crate) enum StoredValue {
    Length(Length),
    Angle(Angle),
    Real(FiniteReal),
    Quantity {
        quantity: Quantity,
        value: FiniteReal,
    },
    Integer(i64),
    Boolean(bool),
    String(String),
}

/// The value of a scalar property by its runtime type, with the text that states it.
pub(crate) fn dynamic_scalar(source: &PropertyRecord) -> Option<(StoredValue, String)> {
    let tag = crate::property_type::property_type(&source.type_name)?.root?;
    match source.type_name.as_str() {
        "App::PropertyLength" | "App::PropertyDistance" => {
            let text = attribute(source, tag)?;
            let value = Length::new(crate::native::parse_finite(text)?)?;
            Some((StoredValue::Length(value), text.to_owned()))
        }
        "App::PropertyAngle" => {
            let text = attribute(source, tag)?;
            let degrees = crate::native::parse_finite(text)?;
            let value = Angle::new(degrees.to_radians())?;
            Some((StoredValue::Angle(value), text.to_owned()))
        }
        "App::PropertyFloat" | "App::PropertyFloatConstraint" | "App::PropertyPrecision" => {
            let text = attribute(source, tag)?;
            let value = FiniteReal::new(crate::native::parse_finite(text)?)?;
            Some((StoredValue::Real(value), text.to_owned()))
        }
        "App::PropertyArea" | "App::PropertyVolume" => {
            let text = attribute(source, tag)?;
            let value = FiniteReal::new(crate::native::parse_finite(text)?)?;
            let quantity = if source.type_name == "App::PropertyArea" {
                Quantity::of(2, 0, 0, 0)
            } else {
                Quantity::of(3, 0, 0, 0)
            };
            Some((StoredValue::Quantity { quantity, value }, text.to_owned()))
        }
        "App::PropertyInteger" | "App::PropertyIntegerConstraint" | "App::PropertyPercent" => {
            let text = attribute(source, tag)?;
            let value = text.parse::<i64>().ok()?;
            Some((StoredValue::Integer(value), text.to_owned()))
        }
        "App::PropertyBool" => {
            let flag = source.sole_flag()?;
            let text = if flag { "True" } else { "False" };
            Some((StoredValue::Boolean(flag), text.to_owned()))
        }
        "App::PropertyString" => {
            let text = attribute(source, tag)?;
            Some((StoredValue::String(text.to_owned()), text.to_owned()))
        }
        _ => None,
    }
}

#[derive(Default)]
pub(crate) struct Consumed<'a> {
    names: BTreeSet<&'a str>,
}

impl<'a> Consumed<'a> {
    pub(crate) fn mark(&mut self, name: &'a str) {
        self.names.insert(name);
    }

    pub(crate) fn mark_all(&mut self, names: impl IntoIterator<Item = &'a str>) {
        self.names.extend(names);
    }

    pub(crate) fn unmark(&mut self, name: &str) {
        self.names.remove(name);
    }

    pub(crate) fn contains(&self, name: &str) -> bool {
        self.names.contains(name)
    }

    pub(crate) fn unread<'p>(
        &'p self,
        owned: &'p [&'a PropertyRecord],
    ) -> impl Iterator<Item = &'a PropertyRecord> + 'p {
        owned
            .iter()
            .copied()
            .filter(|property| !self.contains(property.name.as_str()))
    }
}

pub(crate) struct Facts<'a, 'ctx> {
    pub(crate) ctx: &'a DecodeContext<'ctx>,
    pub(crate) owned: &'a [&'a PropertyRecord],
    pub(crate) consumed: Consumed<'a>,
    pub(crate) unstated: Vec<String>,
}

impl<'a, 'ctx> Facts<'a, 'ctx> {
    pub(crate) fn new(ctx: &'a DecodeContext<'ctx>, owned: &'a [&'a PropertyRecord]) -> Self {
        Self {
            ctx,
            owned,
            consumed: Consumed::default(),
            unstated: Vec::new(),
        }
    }

    pub(crate) fn consume_typed(&mut self, names: &[&'static str], type_name: &str) {
        self.consume_where(names, |stored| stored == type_name);
    }

    pub(crate) fn consume_links(&mut self, names: &[&'static str]) {
        self.consume_where(names, |stored| link_form(stored).is_some());
    }

    fn consume_where(&mut self, names: &[&'static str], admits: impl Fn(&str) -> bool) {
        for property in self.owned {
            if names.contains(&property.name.as_str()) && admits(&property.type_name) {
                self.consumed.mark(&property.name);
            }
        }
    }

    pub(crate) fn stored(&self, name: &str) -> Option<&'a PropertyRecord> {
        stored_property(self.owned, name)
    }

    pub(crate) fn peek(&self, name: &str, tag: &str) -> Option<&'a str> {
        attribute(self.stored(name)?, tag)
    }

    pub(crate) fn peek_length(&self, name: &str) -> Option<PositiveLength> {
        PositiveLength::new(crate::native::parse_finite(self.peek(name, "Float")?)?)
    }

    pub(crate) fn consume<T>(&mut self, name: &'static str, value: Option<T>) -> Option<T> {
        if value.is_some() {
            self.consumed.mark(name);
        }
        value
    }

    pub(crate) fn length(&mut self, name: &'static str) -> Option<PositiveLength> {
        self.consume(name, self.peek_length(name))
    }

    pub(crate) fn real(&mut self, name: &'static str) -> Option<FiniteReal> {
        let text = self.peek(name, "Float")?;
        self.consume(
            name,
            crate::native::parse_finite(text).and_then(FiniteReal::new),
        )
    }

    pub(crate) fn flag(&mut self, name: &'static str) -> Option<bool> {
        self.consume(name, bool_property(self.owned, name))
    }

    pub(crate) fn peek_selection(
        &self,
        name: &str,
        built_in: &[&'static str],
    ) -> Option<&'static str> {
        let position = Enumeration::named(self.owned, name)?.position(built_in)?;
        Some(built_in[position])
    }

    pub(crate) fn text(&mut self, name: &'static str) -> Option<NonBlankString> {
        let text = self.peek(name, "String")?;
        let stated = NonBlankString::new(text.to_owned());
        if stated.is_some() || text.is_empty() {
            self.consumed.mark(name);
        }
        stated
    }

    pub(crate) fn vector(&mut self, name: &'static str) -> Option<FiniteVector<3>> {
        self.consume(name, optional_vector_property(self.owned, name))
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
                self.consumed.mark(property.name.as_str());
            }
        }
        Ok(shown)
    }

    pub(crate) fn symbol_picture(
        &mut self,
        stated: &mut BTreeMap<AssetId, Asset>,
    ) -> Result<Option<AssetId>, CodecError> {
        let markup = self
            .stored("Symbol")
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
        self.consumed.mark("Symbol");
        Ok(Some(id))
    }

    pub(crate) fn rest(&mut self, mut place: impl FnMut(&str, CodecName, NativeOption)) {
        for property in self.consumed.unread(self.owned) {
            let name = property.name.as_str();
            if property.is_transient() || states_nothing(property) {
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

pub(crate) fn codec_name(name: &str) -> Option<CodecName> {
    CodecName::new(&cadmpeg_ir::codec_id!("fcstd"), name)
}

pub(crate) fn native_name(value: impl Into<String>) -> Option<NativeName> {
    Some(native_text_name(NonBlankString::new(value.into())?))
}

pub(crate) fn native_text_name(text: NonBlankString) -> NativeName {
    NativeName::text(cadmpeg_ir::codec_id!("fcstd"), text)
}

/// A `FreeCAD` name whose value is already parsed (text, or an integer index).
pub(crate) fn native_name_from(value: NativeNameValue) -> NativeName {
    NativeName {
        codec: cadmpeg_ir::codec_id!("fcstd"),
        value,
    }
}

pub(crate) fn native_pick(within: Option<NativeOwner>, name: &str) -> Option<Picked> {
    Some(Picked {
        native: Some(native_name(name)?),
        ..Picked::new(PickTarget::Native { within })
    })
}

fn is_picture(property: &PropertyRecord) -> bool {
    property.name == "Symbol"
        && property.type_name == "App::PropertyString"
        && attribute(property, "String").is_some_and(|text| text.contains('<'))
}

pub(crate) fn states_nothing(property: &PropertyRecord) -> bool {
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

pub(crate) fn vector_components<'a>(
    mut get: impl FnMut(&str) -> Option<&'a str>,
) -> Option<FiniteVector<3>> {
    FiniteVector::new([
        crate::native::parse_finite(get("valueX")?)?,
        crate::native::parse_finite(get("valueY")?)?,
        crate::native::parse_finite(get("valueZ")?)?,
    ])
}

pub(crate) fn vector_value(value: &ValueRecord) -> Option<FiniteVector<3>> {
    vector_components(|name| value.attributes.get(name).map(String::as_str))
}

/// The vector of a property whose value is one `PropertyVector` element.
pub(crate) fn sole_vector(property: &PropertyRecord) -> Option<FiniteVector<3>> {
    Some(sole_vector_element(property)?.1)
}

/// [`sole_vector`] with the element that states it.
pub(crate) fn sole_vector_element(
    property: &PropertyRecord,
) -> Option<(&ValueRecord, FiniteVector<3>)> {
    let element = property.sole_value(crate::property_type::VECTOR_TAG)?;
    Some((element, vector_value(element)?))
}

pub(crate) fn axis_text<'a>(
    value: &'a ValueRecord,
    axis: &str,
    attrs: [&str; 3],
) -> Option<&'a str> {
    let index = match axis {
        "x" => 0,
        "y" => 1,
        "z" => 2,
        _ => return None,
    };
    value.attributes.get(attrs[index]).map(String::as_str)
}

pub(crate) fn attribute<'a>(property: &'a PropertyRecord, tag: &str) -> Option<&'a str> {
    property
        .unrepeated(tag)?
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
    if link_form(kind).is_some() {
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
    let root = crate::property_type::property_type(kind).and_then(|spec| spec.root);
    match kind {
        "App::PropertyBool"
        | "App::PropertyInteger"
        | "App::PropertyIntegerConstraint"
        | "App::PropertyPercent"
        | "App::PropertyLength"
        | "App::PropertyDistance"
        | "App::PropertyAngle"
        | "App::PropertyFloat"
        | "App::PropertyFloatConstraint"
        | "App::PropertyPrecision" => Some(match dynamic_scalar(property)?.0 {
            StoredValue::Length(value) => NativeOption::Length(Dimension::Literal(value)),
            StoredValue::Angle(value) => NativeOption::Angle(Dimension::Literal(value)),
            StoredValue::Real(value) => NativeOption::Real(Dimension::Literal(value)),
            StoredValue::Integer(value) => NativeOption::Integer(Dimension::Literal(value)),
            StoredValue::Boolean(value) => NativeOption::Bool(Dimension::Literal(value)),
            StoredValue::String(value) => NativeOption::text(value),
            StoredValue::Quantity { .. } => return None,
        }),
        "App::PropertyEnumeration" => {
            let selected = crate::enumeration::Enumeration::of(property)?;
            Some(NativeOption::Integer(Dimension::Literal(
                selected.signed_index()?,
            )))
        }
        "App::PropertyString"
        | "App::PropertyFont"
        | "App::PropertyUUID"
        | "App::PropertyFile"
        | "App::PropertyFileIncluded"
        | "App::PropertyPath"
        | "App::PropertyPersistentObject" => Some(NativeOption::text(attribute(property, root?)?)),
        "App::PropertyVector" | "App::PropertyVectorDistance" | "App::PropertyDirection" => {
            let [x, y, z] = sole_vector(property)?.get();
            FiniteVector3::new(cadmpeg_ir::math::Vector3 { x, y, z }).map(NativeOption::Vector)
        }
        "App::PropertyPosition" => point(sole_vector(property)?).map(NativeOption::Point),
        "App::PropertyColor" => integer(property.sole_value(root?)?.attributes.get("value")?),
        "Materials::PropertyMaterial" => {
            let value = property.sole_value(root?)?;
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
        "App::PropertyMap" => {
            let [root] = property.values() else {
                return None;
            };
            (root.tag == "Map"
                && root.attributes.len() == 1
                && root.attributes.get("count").map(String::as_str) == Some("0"))
            .then_some(NativeOption::List(Vec::new()))
        }
        _ => None,
    }
}

pub(crate) fn optional_vector_property(
    properties: &[&PropertyRecord],
    name: &str,
) -> Option<FiniteVector<3>> {
    sole_vector(typed_property(properties, name, &["App::PropertyVector"])?)
}

pub(crate) fn bool_property(properties: &[&PropertyRecord], name: &str) -> Option<bool> {
    let property = typed_property(properties, name, &["App::PropertyBool"])?;
    property_bool_word(attribute(property, "Bool")?)
}

pub(crate) fn typed_property<'a>(
    properties: &[&'a PropertyRecord],
    name: &str,
    type_names: &[&str],
) -> Option<&'a PropertyRecord> {
    stored_property(properties, name)
        .filter(|property| type_names.contains(&property.type_name.as_str()))
}
