// SPDX-License-Identifier: Apache-2.0
//! The XML tables of a briefcase: which stream holds which document of which
//! component.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use roxmltree::Node;

use crate::xml::document_text;

/// A stream of the entry table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Entry {
    pub(super) component: String,
    /// The name of the stream in the directory.
    pub(super) file: String,
    /// The document type the table states, such as `CATPart` or `cgr`.
    pub(super) kind: String,
}

/// A component of the component table.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(super) struct Component {
    /// The identifier that the product document gives its representation.
    pub(super) external_id: Option<String>,
    pub(super) name: Option<String>,
}

#[derive(Debug, Default)]
pub(super) struct Tables {
    pub(super) entries: Vec<Entry>,
    pub(super) components: BTreeMap<String, Component>,
}

impl Tables {
    /// Adds the records of one `Section1` document. The entry table and the
    /// component table are told apart by their root element.
    pub(super) fn read(&mut self, ctx: &DecodeContext<'_>, bytes: &[u8]) -> Result<(), CodecError> {
        let text = document_text(bytes, "a briefcase table")?;
        let document = ctx.parse_xml(text, "3DXML briefcase table")?;
        let root = document.root_element();
        for node in root.children().filter(Node::is_element) {
            match (root.tag_name().name(), node.tag_name().name()) {
                ("TOSIDENTRIES", "TOSIDENTRY") => {
                    let descriptor = child(node, "STREAMDESCRIPTOR");
                    if let (Some(component), Some(file), Some(kind)) = (
                        node.attribute("PLMComponentId"),
                        node.attribute("FileName"),
                        descriptor.and_then(|descriptor| descriptor.attribute("TypeLate")),
                    ) {
                        ctx.charge_entities(1, "3DXML briefcase entry")?;
                        self.entries.push(Entry {
                            component: component.to_owned(),
                            file: file.to_owned(),
                            kind: kind.to_owned(),
                        });
                    }
                }
                ("PLMCOMPONENTS", "PLMCOMPONENT") => {
                    let Some(id) = node.attribute("PLMID") else {
                        continue;
                    };
                    let attribute = |name: &str| {
                        node.descendants()
                            .find(|node| {
                                node.tag_name().name() == "ATTRIBUTE"
                                    && node.attribute("Name") == Some(name)
                            })
                            .and_then(|node| node.attribute("Value"))
                            .map(str::to_owned)
                    };
                    ctx.charge_entities(1, "3DXML briefcase component")?;
                    self.components.insert(
                        id.to_owned(),
                        Component {
                            external_id: attribute("PLM_ExternalID"),
                            name: attribute("V_Name"),
                        },
                    );
                }
                _ => {}
            }
        }
        Ok(())
    }
}

fn child<'a, 'input>(node: Node<'a, 'input>, name: &str) -> Option<Node<'a, 'input>> {
    node.children()
        .find(|child| child.is_element() && child.tag_name().name() == name)
}
