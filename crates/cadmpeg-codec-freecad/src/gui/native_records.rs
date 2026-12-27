// SPDX-License-Identifier: Apache-2.0
//! Native records of the GUI document.

use cadmpeg_core::decode::tree::XmlDocument;
use cadmpeg_core::CodecError;

use super::property_value::validate_gui_property;
use crate::native::{
    parse_bool, GuiPropertyRecord, GuiStateRecord, GuiViewProviderRecord, ValueRecord,
};

pub(super) fn gui_state(
    xml: &XmlDocument<'_>,
    order: usize,
    node: roxmltree::Node<'_, '_>,
) -> Result<GuiStateRecord, CodecError> {
    let mut values = Vec::new();
    for (value_order, value) in node
        .descendants()
        .filter(|value| value.is_element() && *value != node)
        .enumerate()
    {
        values.push(ValueRecord {
            tag: value.tag_name().name().to_owned(),
            order: value_order,
            attributes: value
                .attributes()
                .map(|attribute| Ok((attribute.name().to_owned(), attribute.value().to_owned())))
                .collect::<Result<_, CodecError>>()?,
            text: value.text().map(ToOwned::to_owned),
            raw_xml: crate::persistence::source_xml(xml, value).to_owned(),
        });
    }
    let mut side_entries = Vec::new();
    for value in node
        .descendants()
        .filter(roxmltree::Node::is_element)
        .flat_map(|element| element.attributes())
        .filter(|attribute| matches!(attribute.name(), "file" | "File"))
        .map(|attribute| attribute.value())
        .filter(|value| !value.is_empty())
    {
        side_entries.push(value.to_owned());
    }
    let kind = node.tag_name().name().to_owned();
    let attributes = node
        .attributes()
        .map(|attribute| Ok((attribute.name().to_owned(), attribute.value().to_owned())))
        .collect::<Result<_, CodecError>>()?;
    let xml = crate::persistence::retained_xml(xml, node)?;
    let key = format!("{kind}:{order}");
    Ok(GuiStateRecord {
        id: crate::native::native_id("gui-state", &key),
        kind,
        attributes,
        values,
        side_entries,
        xml,
    })
}

pub(super) fn unique_child<'a, 'input>(
    parent: roxmltree::Node<'a, 'input>,
    tag: &str,
) -> Result<Option<roxmltree::Node<'a, 'input>>, CodecError> {
    let mut children = parent
        .children()
        .filter(|child| child.is_element() && child.has_tag_name(tag));
    let Some(first) = children.next() else {
        return Ok(None);
    };
    if children.next().is_some() {
        return Err(CodecError::Malformed(
            "GUI record has multiple child containers".into(),
        ));
    }
    Ok(Some(first))
}

pub(super) fn append_native_provider(
    xml: &XmlDocument<'_>,
    provider: roxmltree::Node<'_, '_>,
    order: usize,
    object: Option<&str>,
    providers: &mut Vec<GuiViewProviderRecord>,
    properties: &mut Vec<GuiPropertyRecord>,
) -> Result<(), CodecError> {
    let name = provider
        .attribute("name")
        .ok_or_else(|| CodecError::Malformed("ViewProvider has no name".into()))?;
    let id = crate::native::native_id("gui-view-provider", name);

    providers.push(GuiViewProviderRecord {
        id: id.clone(),
        object: object
            .map(|object| {
                cadmpeg_core::text::NonBlankString::new(object.to_owned()).ok_or_else(|| {
                    CodecError::Malformed("GUI provider object must not be empty".into())
                })
            })
            .transpose()?,
        name: name.to_owned(),
        expanded: provider.attribute("expanded").and_then(parse_bool),
        order,
        raw_xml: crate::persistence::source_xml(xml, provider).to_owned(),
    });
    let Some(container) = unique_child(provider, "Properties")? else {
        return Err(CodecError::malformed(format_args!(
            "ViewProvider {name} has no Properties"
        )));
    };
    let mut nodes = Vec::new();
    nodes.extend(
        container
            .children()
            .filter(|node| node.has_tag_name("Property")),
    );
    let property_nodes = nodes;
    let declared = container
        .attribute("Count")
        .and_then(|value| value.parse::<usize>().ok())
        .ok_or_else(|| {
            CodecError::malformed(format_args!(
                "ViewProvider {name} has invalid property count"
            ))
        })?;
    if declared != property_nodes.len() {
        return Err(CodecError::malformed(format_args!(
            "ViewProvider {name} declares {declared} properties but contains {}",
            property_nodes.len()
        )));
    }
    let mut seen_names = std::collections::HashSet::new();
    for (property_order, property) in property_nodes.into_iter().enumerate() {
        let property_name = property.attribute("name").ok_or_else(|| {
            CodecError::malformed(format_args!("ViewProvider {name} property has no name"))
        })?;
        if !seen_names.insert(property_name) {
            return Err(CodecError::Malformed(
                "ViewProvider has duplicate property names".into(),
            ));
        }
        let type_name = property.attribute("type").ok_or_else(|| {
            CodecError::malformed(format_args!(
                "ViewProvider {name}.{property_name} has no type"
            ))
        })?;
        validate_gui_property(property, property_name, type_name)?;
        let mut values = Vec::new();
        for (value_order, value) in property
            .descendants()
            .filter(|value| value.is_element() && *value != property)
            .enumerate()
        {
            values.push(ValueRecord {
                tag: value.tag_name().name().to_owned(),
                order: value_order,
                attributes: value
                    .attributes()
                    .map(|attribute| {
                        Ok((attribute.name().to_owned(), attribute.value().to_owned()))
                    })
                    .collect::<Result<_, CodecError>>()?,
                text: value.text().map(ToOwned::to_owned),
                raw_xml: crate::persistence::source_xml(xml, value).to_owned(),
            });
        }
        let mut side_entries = Vec::new();
        for value in values
            .iter()
            .flat_map(|value| value.attributes.iter())
            .filter(|(attribute, _)| {
                matches!(attribute.as_str(), "file" | "File")
                    && !crate::property_type::is_xlink_type(type_name)
            })
            .map(|(_, value)| value.as_str())
            .filter(|value| !value.is_empty())
        {
            side_entries.push(value.to_owned());
        }
        properties.push(GuiPropertyRecord {
            id: crate::native::native_child_id("gui-property", &id, property_name),
            owner: id.clone(),
            name: property_name.to_owned(),
            type_name: type_name.to_owned(),
            status: property
                .attribute("status")
                .and_then(|value| value.parse().ok()),
            order: property_order,
            values,
            side_entries,
            xml: crate::persistence::retained_xml(xml, property)?,
        });
    }
    Ok(())
}
