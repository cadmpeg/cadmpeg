// SPDX-License-Identifier: Apache-2.0
//! Generic `FreeCAD` object and property graph recovery.

use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::tree::XmlDocument;
use cadmpeg_core::CodecError;

use crate::native::{
    DynamicPropertyMeta, ExtensionRecord, LinkTarget, LinkTargetWire, ObjectRecord, PropertyFamily,
    PropertyRecord, ValueRecord,
};
use crate::property_type::{is_xlink_type, link_form, property_family, LinkForm};

// resource-cap: MAX_OBJECTS = 2
const MAX_OBJECTS: usize = 1_000_000;
// resource-cap: MAX_PROPERTY_VALUE_XML_BYTES = 2
const MAX_PROPERTY_VALUE_XML_BYTES: usize = 16 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Vocabulary {
    Features,
    Objects,
}

impl Vocabulary {
    pub(crate) fn from_declaration(declared: &str) -> Result<Self, CodecError> {
        match declared.parse::<u32>() {
            Ok(2) => Ok(Self::Features),
            Ok(_) => Ok(Self::Objects),
            Err(_) => Err(CodecError::Malformed(
                "Document.xml SchemaVersion is invalid".into(),
            )),
        }
    }

    pub(crate) const fn tags(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::Features => ("Features", "FeatureData", "Feature"),
            Self::Objects => ("Objects", "ObjectData", "Object"),
        }
    }
}

struct DependencyInfo {
    dependencies: Vec<String>,
    allow_partial: Option<std::num::NonZeroU64>,
    order: usize,
}

pub(crate) struct Graph {
    pub(crate) schema: Vocabulary,
    pub(crate) objects: Vec<ObjectRecord>,
    pub(crate) extensions: Vec<ExtensionRecord>,
    pub(crate) properties: Vec<PropertyRecord>,
    pub(crate) losses: Vec<cadmpeg_ir::report::loss::LossNote>,
    pub(crate) dropped: DroppedGeometry,
}

/// The objects that lost a geometry property to an archive member that does
/// not open, by object id.
#[derive(Default)]
pub(crate) struct DroppedGeometry {
    pub(crate) shape_owners: HashSet<String>,
    pub(crate) other_owners: HashSet<String>,
}

#[derive(Debug, Default)]
pub(crate) struct UnreadableDrops {
    pub(crate) records: Vec<String>,
}

const EXACT_SHAPE_TYPE: &str = "Part::PropertyPartShape";

fn payload_side_files(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    property: &PropertyRecord,
) -> Result<Vec<String>, CodecError> {
    if property.family != PropertyFamily::Geometry
        || !matches!(property.body, crate::native::PropertyBody::Persisted { .. })
    {
        return Ok(Vec::new());
    }
    if property.type_name == EXACT_SHAPE_TYPE {
        return match crate::brep::direct_shape_entry(ctx, property) {
            Ok(entry) => Ok(entry.into_iter().collect()),
            Err(error) if crate::brep::pipeline::costs_one_shape(&error) => Ok(Vec::new()),
            Err(error) => Err(error),
        };
    }
    Ok(crate::application_geometry::payload_entry(ctx, property)?
        .into_iter()
        .collect())
}

pub(crate) fn drop_unreadable(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    graph: &mut Graph,
    unreadable: &std::collections::BTreeSet<String>,
) -> Result<std::collections::BTreeMap<String, UnreadableDrops>, CodecError> {
    let mut drops = std::collections::BTreeMap::<String, UnreadableDrops>::new();
    if unreadable.is_empty() {
        return Ok(drops);
    }
    let mut dropped = HashSet::new();
    for property in &graph.properties {
        for entry in payload_side_files(ctx, property)?
            .into_iter()
            .filter(|name| unreadable.contains(name))
        {
            drops
                .entry(entry)
                .or_default()
                .records
                .push(property.id.clone());
            dropped.insert(property.id.clone());
            let owners = if property.type_name == EXACT_SHAPE_TYPE {
                &mut graph.dropped.shape_owners
            } else {
                &mut graph.dropped.other_owners
            };
            owners.insert(property.owner.clone());
        }
    }
    graph
        .properties
        .retain(|property| !dropped.contains(&property.id));
    for entry in drops.values_mut() {
        entry.records.sort_unstable();
        entry.records.dedup();
    }
    Ok(drops)
}

pub(crate) fn resolve_side_entries(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    properties: &mut [PropertyRecord],
    has_entry: &dyn Fn(&str) -> bool,
    given_up: &std::collections::BTreeSet<String>,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<(), CodecError> {
    for property in properties {
        if let crate::native::PropertyBody::Persisted { side_entries, .. } = &property.body {
            if side_entries.iter().all(|name| has_entry(name)) {
                continue;
            }
        }
        let required_files = payload_side_files(ctx, property)?;
        let crate::native::PropertyBody::Persisted { side_entries, .. } = &mut property.body else {
            continue;
        };
        for name in side_entries.iter().filter(|name| !has_entry(name)) {
            if given_up.contains(name) {
                continue;
            }
            if required_files.contains(name) {
                losses.push(
                    crate::loss::FreecadLossCode::PersistenceSideEntryUnresolved.note(format!(
                        "{name} is not in the document; property {} keeps its source XML and \
                         no shape is decoded from it",
                        property.id
                    )),
                );
                continue;
            }
            losses.push(
                crate::loss::FreecadLossCode::PersistenceSideEntryUnresolved.note(format!(
                    "property {} references optional side entry {name}, which the archive \
                     directory does not list; reference remains in source XML",
                    property.id
                )),
            );
        }
        side_entries.retain(|name| has_entry(name));
    }
    Ok(())
}

pub(crate) struct PropertyValuesOverflow;

pub(crate) fn extract_property_values(
    xml: &XmlDocument<'_>,
    node: roxmltree::Node<'_, '_>,
    type_name: Option<&str>,
    include_root_side_entries: bool,
) -> Result<(Vec<ValueRecord>, Vec<String>), PropertyValuesOverflow> {
    let descendants = node
        .descendants()
        .filter(|value| value.is_element() && *value != node);
    let value_xml_bytes = descendants.clone().try_fold(0_usize, |total, value| {
        total.checked_add(xml.source_range(value.range()).len())
    });
    if value_xml_bytes.is_none_or(|bytes| bytes > MAX_PROPERTY_VALUE_XML_BYTES) {
        return Err(PropertyValuesOverflow);
    }
    let mut values = Vec::new();
    for (value_order, value) in descendants.enumerate() {
        values.push(ValueRecord {
            tag: value.tag_name().name().to_owned(),
            order: value_order,
            attributes: value
                .attributes()
                .map(|attribute| (attribute.name().to_owned(), attribute.value().to_owned()))
                .collect(),
            text: value.text().map(str::to_owned),
            raw_xml: source_xml(xml, value).to_owned(),
        });
    }
    let matches_side_entry = |name: &str| match type_name {
        Some(type_name) => names_side_entry(type_name, name),
        None => matches!(name, "file" | "File"),
    };
    let mut side_entries = Vec::new();
    if include_root_side_entries {
        for attribute in node.attributes() {
            if matches_side_entry(attribute.name()) && !attribute.value().is_empty() {
                side_entries.push(attribute.value().to_owned());
            }
        }
    }
    for value in &values {
        for (name, entry_name) in &value.attributes {
            if matches_side_entry(name) && !entry_name.is_empty() {
                side_entries.push(entry_name.to_owned());
            }
        }
    }
    Ok((values, side_entries))
}

pub(crate) fn names_side_entry(type_name: &str, attribute: &str) -> bool {
    (matches!(attribute, "file" | "File") && !is_xlink_type(type_name))
        || (property_family(type_name) == PropertyFamily::File
            && matches!(attribute, "name" | "Name"))
}

pub(crate) fn parse_document(
    xml: &XmlDocument<'_>,
    schema: Vocabulary,
) -> Result<Graph, CodecError> {
    let root = xml.root_element();
    let mut losses = Vec::new();
    let (declarations_tag, data_tag, record_tag) = schema.tags();
    let objects_node = required_section(root, declarations_tag)?;
    let data_node = required_section(root, data_tag)?;

    let actual_count = objects_node
        .children()
        .filter(|node| node.has_tag_name(record_tag))
        .count();
    check_count(objects_node, "Count", actual_count, &mut losses);
    if actual_count > MAX_OBJECTS {
        return Err(CodecError::NotImplemented(format!(
            "FCStd documents with more than {MAX_OBJECTS} objects ({actual_count} declared)"
        )));
    }
    if schema == Vocabulary::Features && objects_node.attribute("Dependencies").is_some() {
        return Err(CodecError::Malformed(
            "schema 2 Features cannot carry object dependencies".into(),
        ));
    }

    let dependencies_enabled =
        schema != Vocabulary::Features && objects_node.attribute("Dependencies").is_some();
    let mut saw_object_declaration = false;
    for child in objects_node.children().filter(roxmltree::Node::is_element) {
        if child.has_tag_name(record_tag) {
            saw_object_declaration = true;
        } else if saw_object_declaration && child.has_tag_name("ObjectDeps") {
            return Err(CodecError::Malformed(
                "ObjectDeps records must precede object declarations".into(),
            ));
        }
    }
    let dependency_records = objects_node
        .children()
        .filter(|node| node.has_tag_name("ObjectDeps"))
        .collect::<Vec<_>>();
    if (!dependencies_enabled && !dependency_records.is_empty())
        || (dependencies_enabled && dependency_records.len() != actual_count)
    {
        return Err(CodecError::Malformed(
            "ObjectDeps records do not match the Objects dependency envelope".into(),
        ));
    }
    let mut dependency_map = HashMap::<String, DependencyInfo>::new();
    for (order, node) in dependency_records.into_iter().enumerate() {
        let name = retained_attr(node, "Name")?;
        let mut dependencies = Vec::new();
        for child in node.children().filter(|child| child.has_tag_name("Dep")) {
            dependencies.push(retained_attr(child, "Name")?);
        }
        check_count(node, "Count", dependencies.len(), &mut losses);
        let allow_partial = node
            .attribute("AllowPartial")
            .map(str::parse::<std::num::NonZeroU64>)
            .transpose()
            .map_err(|_| {
                CodecError::Malformed("ObjectDeps AllowPartial must be positive".into())
            })?;
        if dependency_map.contains_key(&name) {
            return Err(CodecError::malformed(format_args!(
                "duplicate ObjectDeps name {name}"
            )));
        }
        dependency_map.insert(
            name,
            DependencyInfo {
                dependencies,
                allow_partial,
                order,
            },
        );
    }

    let mut data_by_name = HashMap::new();
    for node in data_node
        .children()
        .filter(|node| node.has_tag_name(record_tag))
    {
        let name = retained_attr(node, "name")?;
        if data_by_name.contains_key(&name) {
            return Err(CodecError::malformed(format_args!(
                "duplicate ObjectData name {name}"
            )));
        }
        data_by_name.insert(name, node);
    }
    check_count(data_node, "Count", data_by_name.len(), &mut losses);

    let mut objects: Vec<ObjectRecord> = Vec::new();
    let mut object_names = HashSet::new();
    for (order, node) in objects_node
        .children()
        .filter(|node| node.has_tag_name(record_tag))
        .enumerate()
    {
        let name = required_attr(node, "name")?;
        if !object_names.insert(name) {
            return Err(CodecError::malformed(format_args!(
                "duplicate object declaration name {name}"
            )));
        }
        let name = name.to_owned();
        let type_name = retained_attr(node, "type")?;
        let identity = crate::native::object_identity::ObjectIdentity::from_name(name);
        let data_node = data_by_name.get(identity.name());
        let attributes = node
            .attributes()
            .filter(|attribute| !matches!(attribute.name(), "name" | "type" | "id" | "ViewType"))
            .map(|attribute| (attribute.name().to_owned(), attribute.value().to_owned()))
            .collect();
        let dependency = dependency_map.remove(identity.name());
        if dependencies_enabled
            && dependency
                .as_ref()
                .is_none_or(|dependency| dependency.order != order)
        {
            return Err(CodecError::malformed(format_args!(
                "ObjectDeps order does not match object {}",
                identity.name()
            )));
        }
        let (dependencies, dependency_allow_partial) = match dependency {
            Some(dependency) => (dependency.dependencies, dependency.allow_partial),
            None => (Vec::new(), None),
        };
        objects.push(ObjectRecord {
            identity,
            type_name,
            persistent_id: node.attribute("id").and_then(|value| value.parse().ok()),
            view_type: node.attribute("ViewType").map(str::to_owned),
            attributes,
            dependencies,
            dependency_allow_partial,
            order,
            data: data_node.map(|data| retained_xml(xml, *data)).transpose()?,
        });
    }

    if !dependency_map.is_empty() {
        return Err(CodecError::Malformed(
            "ObjectDeps names do not match object declarations".into(),
        ));
    }
    if data_by_name.len() != objects.len() {
        return Err(CodecError::malformed(format_args!(
            "object declarations and {data_tag} identities disagree"
        )));
    }
    for object in &mut objects {
        let object_name = object.identity.name();
        for dependency in &mut object.dependencies {
            if !data_by_name.contains_key(dependency) {
                return Err(CodecError::malformed(format_args!(
                    "object {object_name} depends on missing object {dependency}"
                )));
            }
            *dependency = crate::native::native_id("object", dependency.as_str());
        }
    }

    let mut properties = Vec::new();
    let mut extensions = Vec::new();
    let document_property_nodes = root
        .children()
        .filter(|node| node.has_tag_name("Properties"))
        .collect::<Vec<_>>();
    match document_property_nodes.as_slice() {
        [] => {}
        [document_properties] => {
            parse_properties(
                xml,
                *document_properties,
                &crate::native::native_id("document", "0"),
                &mut properties,
                &mut losses,
            )?;
        }
        _ => {
            return Err(CodecError::Malformed(
                "Document.xml has multiple root Properties containers".into(),
            ));
        }
    }
    for object in &objects {
        let data = data_by_name.get(object.name()).ok_or_else(|| {
            CodecError::malformed(format_args!("missing ObjectData for {}", object.name()))
        })?;
        let child_nodes = data
            .children()
            .filter(roxmltree::Node::is_element)
            .collect::<Vec<_>>();
        let mut extension_containers = child_nodes
            .iter()
            .filter(|node| node.has_tag_name("Extensions"))
            .copied();
        let extension_container = extension_containers.next();
        if extension_containers.next().is_some() {
            return Err(CodecError::malformed(format_args!(
                "object {} has multiple direct Extensions containers",
                object.id()
            )));
        }
        let mut property_containers = child_nodes
            .iter()
            .filter(|node| node.has_tag_name("Properties"))
            .copied();
        let property_container = property_containers.next();
        if property_containers.next().is_some() {
            return Err(CodecError::malformed(format_args!(
                "object {} has multiple direct Properties containers",
                object.id()
            )));
        }
        if let (Some(extensions), Some(properties)) = (extension_container, property_container) {
            if extensions.range().start > properties.range().start {
                return Err(CodecError::malformed(format_args!(
                    "object {} writes Properties before Extensions",
                    object.id()
                )));
            }
        }
        let mut extension_ids_by_start = HashMap::new();
        if let Some(extensions_node) = extension_container {
            let extension_nodes = extensions_node
                .children()
                .filter(|node| node.has_tag_name("Extension"))
                .collect::<Vec<_>>();
            check_count(extensions_node, "Count", extension_nodes.len(), &mut losses);
            let mut extension_names = HashSet::new();
            let mut extension_types = HashSet::new();
            for (order, node) in extension_nodes.into_iter().enumerate() {
                let name = retained_attr(node, "name")?;
                let type_name = retained_attr(node, "type")?;
                if extension_names.contains(&name) {
                    return Err(CodecError::malformed(format_args!(
                        "duplicate extension name {name} for {}",
                        object.id()
                    )));
                }
                extension_names.insert(name.clone());
                if extension_types.contains(&type_name) {
                    return Err(CodecError::malformed(format_args!(
                        "duplicate extension type {type_name} for {}",
                        object.id()
                    )));
                }
                extension_types.insert(type_name.clone());
                let id = extension_id(object.id(), &name, order);
                extension_ids_by_start.insert(node.range().start, id.clone());

                extensions.push(ExtensionRecord {
                    id,
                    owner: object.id().to_owned(),
                    name,
                    type_name,
                    order,
                    raw_xml: source_xml(xml, node).to_owned(),
                });
            }
        }
        if let Some(container) = property_container {
            parse_properties(xml, container, object.id(), &mut properties, &mut losses)?;
        }
        if let Some(extensions_node) = extension_container {
            for extension in extensions_node
                .children()
                .filter(|node| node.has_tag_name("Extension"))
            {
                let extension_id = extension_ids_by_start
                    .get(&extension.range().start)
                    .ok_or_else(|| {
                        CodecError::malformed(format_args!(
                            "extension under {} has no native identity",
                            object.id()
                        ))
                    })?;
                for container in extension
                    .children()
                    .filter(|node| node.has_tag_name("Properties"))
                {
                    parse_properties(xml, container, extension_id, &mut properties, &mut losses)?;
                }
            }
        }
    }
    for property in &mut properties {
        let crate::native::PropertyBody::Persisted { links, .. } = &mut property.body else {
            continue;
        };
        for link in links.iter_mut().flatten() {
            if link.document().is_none() {
                let Some(target) = link.object() else {
                    continue;
                };
                if data_by_name.contains_key(target) {
                    link.set_object(
                        cadmpeg_core::text::NonBlankString::new(crate::native::native_id(
                            "object", target,
                        ))
                        .ok_or_else(|| {
                            CodecError::malformed("link object identity must not be empty")
                        })?,
                    );
                }
            }
        }
    }

    Ok(Graph {
        schema,
        objects,
        extensions,
        properties,
        losses,
        dropped: DroppedGeometry::default(),
    })
}

fn check_count(
    node: roxmltree::Node<'_, '_>,
    field: &str,
    actual: usize,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) {
    let declared = node.attribute(field);
    if declared.and_then(|value| value.parse::<usize>().ok()) != Some(actual) {
        losses.push(
            crate::loss::FreecadLossCode::PersistenceCountNoncanonical.note(format!(
                "{} {field}={declared:?}; reading {actual} framed elements",
                node.tag_name().name()
            )),
        );
    }
}

fn parse_properties(
    xml: &XmlDocument<'_>,
    container: roxmltree::Node<'_, '_>,
    owner: &str,
    output: &mut Vec<PropertyRecord>,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<(), CodecError> {
    let property_nodes = container
        .children()
        .filter(|node| node.has_tag_name("Property"))
        .collect::<Vec<_>>();
    let transient_property_nodes = container
        .children()
        .filter(|node| node.has_tag_name("_Property"))
        .collect::<Vec<_>>();
    let mut last = HashMap::new();
    for (index, node) in transient_property_nodes
        .iter()
        .chain(property_nodes.iter())
        .enumerate()
    {
        let name = node.attribute("name").ok_or_else(|| {
            CodecError::malformed(format_args!(
                "{} element has no name attribute",
                node.tag_name().name()
            ))
        })?;
        if last.insert(name, index).is_some() {
            losses.push(
                crate::loss::FreecadLossCode::PersistencePropertyRepeated.note(format!(
                    "{owner} stores property {name} in more than one element; the element \
                     FreeCAD restores last is kept"
                )),
            );
        }
    }
    check_count(container, "Count", property_nodes.len(), losses);
    if container.attribute("TransientCount").is_some() {
        check_count(
            container,
            "TransientCount",
            transient_property_nodes.len(),
            losses,
        );
    }
    let restored_last = |index: usize, node: &roxmltree::Node<'_, '_>| {
        node.attribute("name")
            .is_some_and(|name| last.get(name) == Some(&index))
    };
    let transient_count = transient_property_nodes.len();
    let transient_property_nodes = transient_property_nodes
        .into_iter()
        .enumerate()
        .filter(|(index, node)| restored_last(*index, node))
        .map(|(_, node)| node)
        .collect::<Vec<_>>();
    let property_nodes = property_nodes
        .into_iter()
        .enumerate()
        .filter(|(index, node)| restored_last(transient_count + index, node))
        .map(|(_, node)| node)
        .collect::<Vec<_>>();
    for (order, node) in transient_property_nodes.into_iter().enumerate() {
        let name = retained_attr(node, "name")?;
        let type_name = retained_attr(node, "type")?;

        output.push(PropertyRecord {
            id: crate::native::native_child_id("property", owner, &name),
            owner: owner.to_owned(),
            name,
            family: property_family(&type_name),
            type_name,
            status: node
                .attribute("status")
                .and_then(|value| value.parse().ok()),
            body: crate::native::PropertyBody::Transient,
            order,
            xml: retained_xml(xml, node)?,
        });
    }
    for (order, node) in property_nodes.into_iter().enumerate() {
        let name = retained_attr(node, "name")?;
        let type_name = retained_attr(node, "type")?;
        let mut payload_error = None;
        let links = {
            let links = if type_name == "App::PropertyEnumeration" {
                crate::enumeration::check(node)
                    .map(|()| Vec::new())
                    .map_err(CodecError::malformed)
            } else {
                parse_link_targets(node, &type_name)
            };
            match links {
                Ok(links) => links,
                Err(CodecError::Malformed(detail)) => {
                    losses.push(
                        crate::loss::FreecadLossCode::PersistencePayloadUnresolved.note(format!(
                            "property {owner}/{name} is unreadable: {detail}; exact XML retained"
                        )),
                    );
                    payload_error = Some(detail);
                    Vec::new()
                }
                Err(error) => return Err(error),
            }
        };
        let (values, side_entries) = if payload_error.is_none() {
            match extract_property_values(xml, node, Some(&type_name), false) {
                Ok(extracted) => extracted,
                Err(PropertyValuesOverflow) => {
                    let detail = format!(
                        "value XML copies exceed the {MAX_PROPERTY_VALUE_XML_BYTES}-byte value copy bound"
                    );
                    losses.push(
                        crate::loss::FreecadLossCode::PersistencePayloadUnresolved.note(format!(
                            "property {owner}/{name} is unreadable: {detail}; exact XML retained"
                        )),
                    );
                    payload_error = Some(detail);
                    (Vec::new(), Vec::new())
                }
            }
        } else {
            (Vec::new(), Vec::new())
        };
        output.push(PropertyRecord {
            id: crate::native::native_child_id("property", owner, &name),
            owner: owner.to_owned(),
            name,
            family: property_family(&type_name),
            type_name,
            status: node
                .attribute("status")
                .and_then(|value| value.parse().ok()),
            body: if let Some(detail) = payload_error {
                crate::native::PropertyBody::Unreadable(detail)
            } else {
                crate::native::PropertyBody::Persisted {
                    values,
                    links,
                    side_entries,
                    dynamic: node.attribute("group").map(|group| DynamicPropertyMeta {
                        group: group.to_owned(),
                        documentation: node.attribute("doc").map(str::to_owned),
                        attributes: node.attribute("attr").and_then(|value| value.parse().ok()),
                        read_only: bool_attr(node.attribute("ro")),
                        hidden: bool_attr(node.attribute("hide")),
                    }),
                }
            },
            order,
            xml: retained_xml(xml, node)?,
        });
    }
    Ok(())
}

pub(crate) fn source_xml<'input>(
    xml: &XmlDocument<'input>,
    node: roxmltree::Node<'_, '_>,
) -> &'input str {
    &xml.source()[xml.source_range(node.range())]
}

pub(crate) fn retained_xml(
    xml: &XmlDocument<'_>,
    node: roxmltree::Node<'_, '_>,
) -> Result<crate::native::RetainedXml, CodecError> {
    let range = xml.source_range(node.range());
    let start = cadmpeg_core::decode::u64_from_index(range.start);
    crate::native::RetainedXml::from_source(&xml.source()[range], start)
}

pub(crate) fn parse_link_targets(
    property: roxmltree::Node<'_, '_>,
    type_name: &str,
) -> Result<Vec<Option<LinkTarget>>, CodecError> {
    let Some(grammar) = link_form(type_name) else {
        return Ok(Vec::new());
    };
    let root = single_value_element(property, grammar.root(), type_name)?;
    match grammar {
        LinkForm::Link => {
            reject_nested_link_value(root)?;
            Ok(vec![local_link(root, "value", Vec::new())?])
        }
        LinkForm::LinkList => {
            let children = counted_children(root, "Link", type_name)?;
            let mut targets = Vec::new();
            for node in children {
                reject_nested_link_value(node)?;
                targets.push(local_link(node, "value", Vec::new())?);
            }
            Ok(targets)
        }
        LinkForm::LinkSub => {
            let children = counted_children(root, "Sub", type_name)?;
            let mut subelements = Vec::new();
            for node in children {
                reject_nested_link_value(node)?;
                subelements.push(restored_subelement(node, "value")?);
            }
            Ok(vec![local_link(root, "value", subelements)?])
        }
        LinkForm::LinkSubList => {
            let children = counted_children(root, "Link", type_name)?;
            let mut targets = Vec::new();
            for node in children {
                reject_nested_link_value(node)?;
                let sub = restored_subelement(node, "sub")?;
                targets.push(local_link(node, "obj", vec![sub])?);
            }
            Ok(targets)
        }
        LinkForm::XLink => Ok(vec![xlink(root)?]),
        LinkForm::XLinkSubList => {
            let children = counted_children(root, "XLink", type_name)?;
            let mut targets = Vec::new();
            for node in children {
                targets.push(xlink(node)?);
            }
            Ok(targets)
        }
    }
}

fn reject_nested_link_value(node: roxmltree::Node<'_, '_>) -> Result<(), CodecError> {
    if node.children().any(|child| child.is_element()) {
        return Err(CodecError::Malformed(
            "link carrier contains nested element values".into(),
        ));
    }
    Ok(())
}

pub(crate) fn sole_element<'a, 'input>(
    node: roxmltree::Node<'a, 'input>,
) -> Option<roxmltree::Node<'a, 'input>> {
    let mut elements = node.children().filter(roxmltree::Node::is_element);
    elements.next().filter(|_| elements.next().is_none())
}

pub(crate) fn sole_element_or<'a, 'input>(
    node: roxmltree::Node<'a, 'input>,
    missing_or_multiple: impl std::fmt::Display,
) -> Result<roxmltree::Node<'a, 'input>, CodecError> {
    sole_element(node).ok_or_else(|| CodecError::malformed(missing_or_multiple))
}

pub(crate) fn sole_tagged_element<'a, 'input>(
    node: roxmltree::Node<'a, 'input>,
    tag: &str,
    missing_or_multiple: impl std::fmt::Display,
    wrong_tag: impl std::fmt::Display,
) -> Result<roxmltree::Node<'a, 'input>, CodecError> {
    let root = sole_element_or(node, missing_or_multiple)?;
    if !root.has_tag_name(tag) {
        return Err(CodecError::malformed(wrong_tag));
    }
    Ok(root)
}

fn single_value_element<'a, 'input>(
    property: roxmltree::Node<'a, 'input>,
    tag: &str,
    type_name: &str,
) -> Result<roxmltree::Node<'a, 'input>, CodecError> {
    let message = format_args!("{type_name} requires exactly one {tag} value");
    sole_tagged_element(property, tag, message, message)
}

fn counted_children<'a, 'input>(
    parent: roxmltree::Node<'a, 'input>,
    tag: &'static str,
    type_name: &str,
) -> Result<impl Iterator<Item = roxmltree::Node<'a, 'input>>, CodecError> {
    let count = parent
        .attribute("count")
        .ok_or_else(|| {
            CodecError::malformed(format_args!(
                "{} element has no count attribute",
                parent.tag_name().name()
            ))
        })?
        .parse::<usize>()
        .map_err(|_| CodecError::malformed(format_args!("{type_name} count is invalid")))?;
    let mut actual_count = 0_usize;
    let mut valid_tags = true;
    for child in parent.children().filter(roxmltree::Node::is_element) {
        actual_count += 1;
        valid_tags &= child.has_tag_name(tag);
    }
    if actual_count != count || !valid_tags {
        return Err(CodecError::malformed(format_args!(
            "{type_name} count={count} but {actual_count} {tag} values were found"
        )));
    }
    Ok(parent.children().filter(roxmltree::Node::is_element))
}

fn local_link(
    node: roxmltree::Node<'_, '_>,
    object_attribute: &str,
    subelements: Vec<String>,
) -> Result<Option<LinkTarget>, CodecError> {
    if object_attribute == "obj" {
        reject_link_aliases(node, &["obj", "sub"])?;
    } else {
        reject_link_aliases(node, &[object_attribute])?;
    }
    LinkTarget::optional_from_wire(LinkTargetWire {
        document: None,
        document_attribute: None,
        object: Some(retained_attr(node, object_attribute)?),
        subelements,
    })
    .map_err(CodecError::Malformed)
}

fn xlink(node: roxmltree::Node<'_, '_>) -> Result<Option<LinkTarget>, CodecError> {
    reject_link_aliases(node, &["name", "file", "sub"])?;
    let file = node.attribute("file").map(str::to_owned);
    let has_children = node.children().any(|child| child.is_element());
    let subelements = match (node.attribute("sub"), node.attribute("count")) {
        (Some(_), None) if !has_children => vec![restored_subelement(node, "sub")?],
        (Some(_), None) => {
            return Err(CodecError::Malformed(
                "App::PropertyXLink sub carrier has nested values".into(),
            ));
        }
        (None, Some(_)) => {
            if node
                .attribute("count")
                .and_then(|count| count.parse::<usize>().ok())
                == Some(0)
            {
                return Err(CodecError::Malformed(
                    "App::PropertyXLink uses count only for one or more Sub values".into(),
                ));
            }
            let children = counted_children(node, "Sub", "App::PropertyXLink")?;
            let mut subelements = Vec::new();
            for child in children {
                if child.children().any(|value| value.is_element()) {
                    return Err(CodecError::Malformed(
                        "App::PropertyXLink Sub carrier has nested values".into(),
                    ));
                }
                subelements.push(restored_subelement(child, "value")?);
            }
            subelements
        }
        (None, None) if !has_children => Vec::new(),
        (None, None) => {
            return Err(CodecError::Malformed(
                "App::PropertyXLink has nested values without a sub carrier".into(),
            ));
        }
        (Some(_), Some(_)) => {
            return Err(CodecError::Malformed(
                "App::PropertyXLink has both sub and count carriers".into(),
            ));
        }
    };
    LinkTarget::optional_from_wire(LinkTargetWire {
        document: file.filter(|file| !file.is_empty()),
        document_attribute: Some("file".to_owned()),
        object: Some(retained_attr(node, "name")?),
        subelements,
    })
    .map_err(CodecError::Malformed)
}

fn restored_subelement(
    node: roxmltree::Node<'_, '_>,
    primary_attribute: &str,
) -> Result<String, CodecError> {
    let primary = node.attribute(primary_attribute).ok_or_else(|| {
        CodecError::malformed(format_args!(
            "{} element has no {primary_attribute} attribute",
            node.tag_name().name()
        ))
    })?;
    Ok(node.attribute("shadowed").unwrap_or(primary).to_owned())
}

fn reject_link_aliases(node: roxmltree::Node<'_, '_>, allowed: &[&str]) -> Result<(), CodecError> {
    const CARRIERS: &[&str] = &[
        "value", "Value", "object", "Object", "obj", "Obj", "name", "Name", "document", "Document",
        "doc", "Doc", "file", "File", "sub", "Sub",
    ];
    if let Some(attribute) = node.attributes().find(|attribute| {
        CARRIERS.contains(&attribute.name()) && !allowed.contains(&attribute.name())
    }) {
        return Err(CodecError::malformed(format_args!(
            "{} has unsupported link carrier {}",
            node.tag_name().name(),
            attribute.name()
        )));
    }
    Ok(())
}

fn required_section<'a, 'input>(
    root: roxmltree::Node<'a, 'input>,
    tag: &str,
) -> Result<roxmltree::Node<'a, 'input>, CodecError> {
    unique_section(root, tag)?
        .ok_or_else(|| CodecError::malformed(format_args!("Document.xml has no {tag} section")))
}

fn extension_id(owner: &str, name: &str, order: usize) -> String {
    crate::native::native_child_id("extension", owner, &format!("{order}:{name}"))
}

fn retained_attr(node: roxmltree::Node<'_, '_>, name: &str) -> Result<String, CodecError> {
    required_attr(node, name).map(str::to_owned)
}

fn required_attr<'a>(node: roxmltree::Node<'a, '_>, name: &str) -> Result<&'a str, CodecError> {
    node.attribute(name).ok_or_else(|| {
        CodecError::malformed(format_args!(
            "{} element has no {name} attribute",
            node.tag_name().name()
        ))
    })
}

fn bool_attr(value: Option<&str>) -> Option<bool> {
    value.map(|value| matches!(value, "1" | "true" | "True" | "TRUE"))
}

pub(crate) fn unique_child_element<'a, 'input>(
    parent: roxmltree::Node<'a, 'input>,
    tag: &str,
    duplicate_error: impl std::fmt::Display,
) -> Result<Option<roxmltree::Node<'a, 'input>>, CodecError> {
    let mut children = parent.children().filter(|node| node.has_tag_name(tag));
    let first = children.next();
    if children.next().is_some() {
        Err(CodecError::malformed(duplicate_error))
    } else {
        Ok(first)
    }
}

pub(crate) fn unique_section<'a, 'input>(
    root: roxmltree::Node<'a, 'input>,
    tag: &str,
) -> Result<Option<roxmltree::Node<'a, 'input>>, CodecError> {
    unique_child_element(
        root,
        tag,
        format_args!("Document.xml has duplicate {tag} sections"),
    )
}

#[cfg(test)]
pub(crate) mod tests;
