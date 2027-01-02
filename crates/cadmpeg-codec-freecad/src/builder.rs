// SPDX-License-Identifier: Apache-2.0
//! Source-less schema-4 document construction.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, HashSet};
use std::io::{Cursor, Write};

use cadmpeg_container::{member_options, MemberPath};
use cadmpeg_core::decode::u64_from_index;
use cadmpeg_core::parallelism::Schedule;
use cadmpeg_core::xml::{has_no_form, push_xml, XmlPlace};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{Codec, DecodeFailure, DecodeOptions};
use cadmpeg_ir::document::CadIr;
use flate2::write::DeflateEncoder;
use flate2::Compression;

use crate::writer::raw_member;
use crate::FcstdCodec;

/// One XML value element in a source-less `FCStd` property.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FcstdPropertyValue {
    tag: String,
    attributes: BTreeMap<String, String>,
    text: Option<String>,
    children: Vec<Self>,
}

impl FcstdPropertyValue {
    pub(crate) fn element(
        tag: &str,
        attributes: BTreeMap<String, String>,
        children: Vec<Self>,
    ) -> Self {
        Self {
            tag: tag.to_owned(),
            attributes,
            text: None,
            children,
        }
    }

    /// Construct an empty value element with one attribute.
    pub fn attribute(
        tag: impl Into<String>,
        name: impl Into<String>,
        value: impl Into<String>,
    ) -> Self {
        Self {
            tag: tag.into(),
            attributes: BTreeMap::from([(name.into(), value.into())]),
            text: None,
            children: Vec::new(),
        }
    }

    fn loses_text(&self) -> bool {
        (self.attributes.values().chain(&self.text)).any(|text| text.contains(has_no_form))
            || self.children.iter().any(Self::loses_text)
    }
}

#[derive(Debug, Clone)]
struct Property {
    name: String,
    type_name: String,
    values: Vec<FcstdPropertyValue>,
}

#[derive(Debug, Clone)]
struct Object {
    name: String,
    type_name: String,
    properties: Vec<Property>,
    dependencies: Vec<String>,
}

/// Builds a deterministic, source-less `FCStd` application graph.
#[derive(Debug, Clone)]
pub struct FcstdDocumentBuilder {
    label: String,
    objects: Vec<Object>,
    side_entries: Vec<(String, Vec<u8>)>,
}

impl FcstdDocumentBuilder {
    /// Start a schema-4/file-1 document.
    pub fn new(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            objects: Vec::new(),
            side_entries: Vec::new(),
        }
    }

    /// Add an application object with its exact runtime type name.
    pub fn add_object(
        &mut self,
        name: impl Into<String>,
        type_name: impl Into<String>,
    ) -> Result<&mut Self, CodecError> {
        let name = name.into();
        valid_identifier(&name, "object")?;
        if self.has_object(&name) {
            return Err(CodecError::malformed(format_args!(
                "duplicate source-less FCStd object {name}"
            )));
        }
        self.objects.push(Object {
            name,
            type_name: type_name.into(),
            properties: Vec::new(),
            dependencies: Vec::new(),
        });
        Ok(self)
    }

    /// Whether the document holds an object of `name`.
    pub(crate) fn has_object(&self, name: &str) -> bool {
        self.objects.iter().any(|object| object.name == name)
    }

    /// Schedule an existing dependency before its consumer on restore.
    pub fn add_dependency(
        &mut self,
        object: &str,
        dependency: &str,
    ) -> Result<&mut Self, CodecError> {
        if object == dependency || !self.objects.iter().any(|item| item.name == dependency) {
            return Err(CodecError::malformed(format_args!(
                "invalid FCStd dependency {object} -> {dependency}"
            )));
        }
        let target = self
            .objects
            .iter_mut()
            .find(|item| item.name == object)
            .ok_or_else(|| CodecError::malformed(format_args!("missing FCStd object {object}")))?;
        if !target.dependencies.iter().any(|name| name == dependency) {
            target.dependencies.push(dependency.to_owned());
        }
        Ok(self)
    }

    /// Add one typed property to an existing object.
    pub fn add_property(
        &mut self,
        object: &str,
        name: impl Into<String>,
        type_name: impl Into<String>,
        values: Vec<FcstdPropertyValue>,
    ) -> Result<&mut Self, CodecError> {
        let target = self
            .objects
            .iter_mut()
            .find(|candidate| candidate.name == object)
            .ok_or_else(|| CodecError::malformed(format_args!("missing FCStd object {object}")))?;
        let name = name.into();
        valid_identifier(&name, "property")?;
        if target
            .properties
            .iter()
            .any(|property| property.name == name)
        {
            return Err(CodecError::malformed(format_args!(
                "duplicate FCStd property {object}.{name}"
            )));
        }
        for value in &values {
            validate_value(value)?;
        }
        target.properties.push(Property {
            name,
            type_name: type_name.into(),
            values,
        });
        Ok(self)
    }

    /// Add a property whose value is one element with one attribute. The
    /// property type names the element.
    pub(crate) fn add_scalar_property(
        &mut self,
        object: &str,
        name: impl Into<String>,
        type_name: &str,
        attribute: &str,
        value: impl Into<String>,
    ) -> Result<&mut Self, CodecError> {
        let tag = crate::property_type::property_type(type_name)
            .and_then(|known| known.root)
            .ok_or_else(|| {
                CodecError::malformed(format_args!("{type_name} has no value element"))
            })?;
        let values = vec![FcstdPropertyValue::attribute(tag, attribute, value)];
        self.add_property(object, name, type_name, values)
    }

    /// Add a named payload; typed references determine its restoration order.
    pub fn add_side_entry(
        &mut self,
        name: impl Into<String>,
        bytes: Vec<u8>,
    ) -> Result<&mut Self, CodecError> {
        let name = name.into();
        if MemberPath::of(&name) != MemberPath::File || name == "Document.xml" {
            return Err(CodecError::malformed(format_args!(
                "invalid source-less FCStd side entry {name:?}"
            )));
        }
        if self
            .side_entries
            .iter()
            .any(|(candidate, _)| candidate == &name)
        {
            return Err(CodecError::malformed(format_args!(
                "duplicate source-less FCStd side entry {name}"
            )));
        }
        self.side_entries.push((name, bytes));
        Ok(self)
    }

    /// Materialize the source-less graph as fully decoded CADIR.
    pub fn build(self) -> Result<CadIr, CodecError> {
        if let Some((owner, property)) = self.shortened_texts().next() {
            return Err(CodecError::malformed(format_args!(
                "source-less FCStd {owner} {property} holds a character that XML has no form for"
            )));
        }
        let bytes = self.archive_bytes()?;
        FcstdCodec
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
            .map(|result| result.into_parts().0)
            .map_err(|failure| match failure {
                DecodeFailure::Codec(error) => error,
                failure => CodecError::malformed(format_args!(
                    "source-less FCStd graph was refused: {failure:?}"
                )),
            })
    }

    pub(crate) fn shortened_texts(&self) -> impl Iterator<Item = (&str, &str)> {
        let label = self
            .label
            .contains(has_no_form)
            .then_some(("Document", "Label"));
        let objects = self.objects.iter().flat_map(|object| {
            let meta = (object.name.contains(has_no_form)
                || object.type_name.contains(has_no_form)
                || object
                    .dependencies
                    .iter()
                    .any(|dependency| dependency.contains(has_no_form)))
            .then_some((object.name.as_str(), "Object"));
            let properties = object
                .properties
                .iter()
                .filter(|property| {
                    property.name.contains(has_no_form)
                        || property.type_name.contains(has_no_form)
                        || property.values.iter().any(FcstdPropertyValue::loses_text)
                })
                .map(|property| (object.name.as_str(), property.name.as_str()));
            meta.into_iter().chain(properties)
        });
        label.into_iter().chain(objects)
    }

    pub(crate) fn archive_bytes(self) -> Result<Vec<u8>, CodecError> {
        let document = self.document_xml()?;
        let side_entries = self.restoration_entries(&document)?;
        let members = std::iter::once(("Document.xml", document.as_bytes()))
            .chain(
                side_entries
                    .iter()
                    .map(|(name, bytes)| (name.as_str(), bytes.as_slice())),
            )
            .collect::<Vec<_>>();
        deflated_archive(&members)
    }

    fn restoration_entries(&self, document: &str) -> Result<Vec<&(String, Vec<u8>)>, CodecError> {
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let policy = cadmpeg_core::decode::DecodePolicy::default();
        let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
            document.as_bytes(),
            &arena,
            &policy,
        )?;
        let xml = ctx.parse_xml(document, "source-less FreeCAD request schedule")?;
        let graph =
            crate::persistence::parse_document(&xml, crate::persistence::Vocabulary::Objects)?;
        let mut properties = graph.properties.iter().collect::<Vec<_>>();
        properties.sort_by_key(|property| property.xml.start());
        let mut requests = Vec::new();
        for property in properties {
            requests.extend(property.side_entries().iter().map(String::as_str));
        }
        let gui = self
            .side_entries
            .iter()
            .find(|(name, _)| name == "GuiDocument.xml");
        let gui_xml = gui
            .map(|(_, bytes)| {
                let text = std::str::from_utf8(bytes)
                    .map_err(|_| CodecError::Malformed("GuiDocument.xml is not UTF-8".into()))?;
                ctx.parse_xml(text, "source-less FreeCAD GUI request schedule")
            })
            .transpose()?;
        if let Some(gui_xml) = &gui_xml {
            requests.push("GuiDocument.xml");
            for node in gui_xml.descendants().filter(roxmltree::Node::is_element) {
                // The property's own `name` attribute names the property.
                let type_name = node
                    .ancestors()
                    .skip(1)
                    .find(|ancestor| ancestor.has_tag_name("Property"))
                    .and_then(|property| property.attribute("type"));
                // The reader takes no side entry from a property element itself.
                if node.has_tag_name("Property") && node.has_attribute("type") {
                    continue;
                }
                for attribute in node.attributes() {
                    if crate::persistence::matches_side_entry(type_name, attribute.name())
                        && !attribute.value().is_empty()
                    {
                        requests.push(attribute.value());
                    }
                }
            }
        }
        let by_name = self
            .side_entries
            .iter()
            .map(|entry| (entry.0.as_str(), entry))
            .collect::<BTreeMap<_, _>>();
        let mut requested = HashSet::new();
        let mut ordered = Vec::new();
        for name in requests {
            if !requested.insert(name) {
                return Err(CodecError::NotImplemented(format!(
                    "source-less FCStd side entry {name} has multiple restoration requests; supply distinct named payloads"
                )));
            }
            let entry = by_name.get(name).ok_or_else(|| {
                CodecError::malformed(format_args!(
                    "source-less FCStd restoration requests missing side entry {name}"
                ))
            })?;
            ordered.push(*entry);
        }
        ordered.extend(
            self.side_entries
                .iter()
                .filter(|(name, _)| !requested.contains(name.as_str())),
        );
        Ok(ordered)
    }

    fn document_xml(&self) -> Result<String, CodecError> {
        let mut xml = String::from("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n");
        let mut dropped = false;
        xml.push_str(
            "<Document SchemaVersion=\"4\" ProgramVersion=\"cadmpeg\" FileVersion=\"1\">\n",
        );
        xml.push_str("  <Properties Count=\"1\" TransientCount=\"0\">\n");
        xml.push_str(
            "    <Property name=\"Label\" type=\"App::PropertyString\" status=\"16777217\"><String value=\"",
        );
        dropped |= push_xml(&mut xml, &self.label, XmlPlace::Attribute);
        xml.push_str("\"/></Property>\n  </Properties>\n");
        let objects_open = format!(
            "  <Objects Count=\"{}\" Dependencies=\"1\">\n",
            self.objects.len()
        );
        xml.push_str(&objects_open);
        for object in &self.objects {
            xml.push_str("    <ObjectDeps Name=\"");
            dropped |= push_xml(&mut xml, &object.name, XmlPlace::Attribute);
            if object.dependencies.is_empty() {
                xml.push_str("\" Count=\"0\"/>\n");
            } else {
                let dependency_count = format!("\" Count=\"{}\">\n", object.dependencies.len());
                xml.push_str(&dependency_count);
                for dependency in &object.dependencies {
                    xml.push_str("      <Dep Name=\"");
                    dropped |= push_xml(&mut xml, dependency, XmlPlace::Attribute);
                    xml.push_str("\"/>\n");
                }
                xml.push_str("    </ObjectDeps>\n");
            }
        }
        for (index, object) in self.objects.iter().enumerate() {
            xml.push_str("    <Object type=\"");
            dropped |= push_xml(&mut xml, &object.type_name, XmlPlace::Attribute);
            xml.push_str("\" name=\"");
            dropped |= push_xml(&mut xml, &object.name, XmlPlace::Attribute);
            let object_ordinal = index
                .checked_add(1)
                .ok_or_else(|| CodecError::Malformed("document object index overflows".into()))?;
            let object_id = format!("\" id=\"{object_ordinal}\" Touched=\"1\"/>\n");
            xml.push_str(&object_id);
        }
        xml.push_str("  </Objects>\n");
        let object_data_open = format!("  <ObjectData Count=\"{}\">\n", self.objects.len());
        xml.push_str(&object_data_open);
        for object in &self.objects {
            xml.push_str("    <Object name=\"");
            dropped |= push_xml(&mut xml, &object.name, XmlPlace::Attribute);
            xml.push_str("\">\n");
            let properties_open = format!(
                "      <Properties Count=\"{}\" TransientCount=\"0\">\n",
                object.properties.len()
            );
            xml.push_str(&properties_open);
            for property in &object.properties {
                xml.push_str("        <Property name=\"");
                dropped |= push_xml(&mut xml, &property.name, XmlPlace::Attribute);
                xml.push_str("\" type=\"");
                dropped |= push_xml(&mut xml, &property.type_name, XmlPlace::Attribute);
                xml.push_str("\">");
                for value in &property.values {
                    dropped |= write_value(value, &mut xml);
                }
                xml.push_str("</Property>\n");
            }
            xml.push_str("      </Properties>\n    </Object>\n");
        }
        xml.push_str("  </ObjectData>\n</Document>\n");
        debug_assert!(!dropped || self.shortened_texts().next().is_some());
        Ok(xml)
    }
}

/// A ZIP archive of `members`, each deflated. Workers compress the members
/// and the archive takes the streams in order.
fn deflated_archive(members: &[(&str, &[u8])]) -> Result<Vec<u8>, CodecError> {
    let streams = Schedule::default().map(members.len(), |at| {
        let mut stream = DeflateEncoder::new(Vec::new(), Compression::default());
        stream.write_all(members[at].1)?;
        stream.finish()
    });
    let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (&(name, bytes), stream) in members.iter().zip(streams) {
        let copied = raw_member::copy(
            &mut archive,
            name,
            &stream?,
            crc32fast::hash(bytes),
            u64_from_index(bytes.len()),
        )?;
        if !copied {
            archive
                .start_file(name, member_options(zip::CompressionMethod::Deflated))
                .map_err(|error| CodecError::Malformed(error.to_string()))?;
            archive.write_all(bytes)?;
        }
    }
    let cursor = archive
        .finish()
        .map_err(|error| CodecError::Malformed(error.to_string()))?;
    Ok(cursor.into_inner())
}

fn write_value(value: &FcstdPropertyValue, xml: &mut String) -> bool {
    let mut dropped = false;
    xml.push('<');
    xml.push_str(&value.tag);
    for (name, content) in &value.attributes {
        xml.push(' ');
        xml.push_str(name);
        xml.push_str("=\"");
        dropped |= push_xml(xml, content, XmlPlace::Attribute);
        xml.push('"');
    }
    if let Some(text) = &value.text {
        xml.push('>');
        dropped |= push_xml(xml, text, XmlPlace::Content);
        xml.push_str("</");
        xml.push_str(&value.tag);
        xml.push('>');
    } else if !value.children.is_empty() {
        xml.push('>');
        for child in &value.children {
            dropped |= write_value(child, xml);
        }
        xml.push_str("</");
        xml.push_str(&value.tag);
        xml.push('>');
    } else {
        xml.push_str("/>");
    }
    dropped
}

fn validate_value(value: &FcstdPropertyValue) -> Result<(), CodecError> {
    valid_identifier(&value.tag, "value tag")?;
    for attribute in value.attributes.keys() {
        valid_identifier(attribute, "value attribute")?;
    }
    if value.text.is_some() && !value.children.is_empty() {
        return Err(CodecError::malformed(format_args!(
            "FCStd value {} cannot contain both text and child elements",
            value.tag
        )));
    }
    for child in &value.children {
        validate_value(child)?;
    }
    Ok(())
}

fn valid_identifier(value: &str, role: &str) -> Result<(), CodecError> {
    if !crate::is_identifier(value) {
        return Err(CodecError::malformed(format_args!(
            "invalid FCStd {role} identifier {value:?}"
        )));
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod test_support;

#[cfg(test)]
mod tests;
