// SPDX-License-Identifier: Apache-2.0
//! The stored properties of one object as neutral facts.
//!
//! A record states each stored property once: in the member whose meaning it
//! has, or under its own name in `native_options` or `source_settings`. A
//! property that no value there can state is unstated, and the record's
//! producer charges a loss that names it.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::assets::{Asset, AssetContent, AssetData, AssetId};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::native::native_record_id;
use cadmpeg_ir::pmi::PmiTarget;
use cadmpeg_ir::scalar::{Angle, FiniteReal, Length, PositiveLength};
use cadmpeg_ir::units::FiniteVector;
use cadmpeg_ir::units::{FinitePoint3, FiniteVector3};

use crate::annotation::{bool_property, enumeration_entry, enumeration_property};
use crate::native::{
    id_key, model_id, native_id, sole_named_property, LinkTarget, PropertyBody, PropertyRecord,
    ValueRecord,
};

/// One object's stored properties, and which of them its record stated.
pub(crate) struct Facts<'a, 'ctx> {
    pub(crate) ctx: &'a DecodeContext<'ctx>,
    pub(crate) owned: &'a [&'a PropertyRecord],
    /// The properties a typed member states, and those that state nothing.
    pub(crate) consumed: BTreeSet<&'a str>,
    /// What the record cannot state.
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

    /// Consumes those of `names` whose properties have the type `type_name`.
    pub(crate) fn consume_typed(&mut self, names: &[&'static str], type_name: &str) {
        self.consume_where(names, |stored| stored == type_name);
    }

    /// Consumes those of `names` whose properties are links.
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

    /// The `value` of the property's one value element `tag`.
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

    /// The selected entry of an enumeration, as one of the `built_in`
    /// entries. The property stays unstated.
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

    /// A string property, where it states a text. An empty one states none.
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

    /// The files the object includes, each an asset. An empty file shows
    /// nothing, and a file the archive does not hold stays unread.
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
                    let len = u64_from_index(bytes.len());
                    self.ctx.retain_bytes(len, "retain FreeCAD included file")?;
                    let Some(data) = AssetData::new(bytes.to_vec()) else {
                        continue;
                    };
                    let asset = Asset::try_new(
                        id.clone(),
                        Some(name.clone()).filter(|name| !name.trim().is_empty()),
                        media_type(name),
                        AssetContent::Embedded { data },
                        native_record_id(entry),
                    );
                    stated.insert(id.clone(), asset.map_err(CodecError::malformed)?);
                }
                shown.push(id);
            }
            if !unread {
                self.consumed.insert(property.name.as_str());
            }
        }
        Ok(shown)
    }

    /// The picture of a symbol whose `Symbol` text is SVG markup, as an asset.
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
        self.ctx
            .retain_bytes(u64_from_index(text.len()), "retain FreeCAD symbol picture")?;
        let Some(data) = AssetData::new(text.as_bytes().to_vec()) else {
            return Ok(None);
        };
        let id = AssetId::mint(model_id("asset", &property.id, "text"))
            .map_err(CodecError::malformed)?;
        let asset = Asset::try_new(
            id.clone(),
            None,
            Some("image/svg+xml".to_owned()),
            AssetContent::Embedded { data },
            native_record_id(property.id.clone()),
        );
        stated.insert(id.clone(), asset.map_err(CodecError::malformed)?);
        self.consumed.insert("Symbol");
        Ok(Some(id))
    }

    /// Gives `place` every property no member states, under its own name, or
    /// names it as unstated.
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

fn media_type(name: &str) -> Option<String> {
    let (_, extension) = name.rsplit_once('.')?;
    let media_type = match extension.to_ascii_lowercase().as_str() {
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "bmp" => "image/bmp",
        "gif" => "image/gif",
        _ => return None,
    };
    Some(media_type.to_owned())
}

fn is_link_type(type_name: &str) -> bool {
    type_name.starts_with("App::PropertyLink") || type_name.starts_with("App::PropertyXLink")
}

pub(crate) fn codec_name(name: &str) -> Option<CodecName> {
    CodecName::new(&cadmpeg_ir::codec_id!("fcstd"), name)
}

/// A `Symbol` that holds markup is a picture, not a text.
fn is_picture(property: &PropertyRecord) -> bool {
    property.name == "Symbol"
        && property.type_name == "App::PropertyString"
        && attribute(property, "String").is_some_and(|text| text.contains('<'))
}

/// An expression table with no expression.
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

/// The `value` attribute of a property's one value element `tag`, its first.
pub(crate) fn attribute<'a>(property: &'a PropertyRecord, tag: &str) -> Option<&'a str> {
    let (value, others) = property.values().split_first()?;
    (value.tag == tag && others.iter().all(|other| other.tag != tag))
        .then_some(value)?
        .attributes
        .get("value")
        .map(String::as_str)
}

/// The value element of a property that has one.
fn sole_value(property: &PropertyRecord) -> Option<&ValueRecord> {
    match property.values() {
        [value] => Some(value),
        _ => None,
    }
}

/// The object a link names, then each sub-element it selects after it and a
/// `.`.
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

/// What a link to the model names: an object of a document that was not
/// read, or the name of a local object, or of each sub-element the link
/// selects. A sub-element of another document has no target.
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

/// The value of a property as an option, where its payload is read. A length
/// is in millimetres and an angle, which the source stores in degrees, in
/// radians. A link is a list of object names.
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
            let vector = vector_value(sole_value(property)?)?;
            let [x, y, z] = vector.get();
            FiniteVector3::new(cadmpeg_ir::math::Vector3 { x, y, z }).map(NativeOption::Vector)
        }
        "App::PropertyPosition" => {
            point(vector_value(sole_value(property)?)?).map(NativeOption::Point)
        }
        "App::PropertyColor" => integer(sole_value(property)?.attributes.get("value")?),
        "App::PropertyStringList" => items("String", "value", &|text: &str| {
            Some(NativeOption::text(text))
        }),
        "App::PropertyIntegerList" => items("I", "v", &integer),
        _ => None,
    }
}
