// SPDX-License-Identifier: Apache-2.0
//! The records of the `<DefaultView>` section of the root document.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use roxmltree::Node;

use crate::numbers;
use crate::xml_util::{self, increment_usize, ColorParse, MaterialTargetRef, RgbaColor};

// resource-cap: MAX_SAVED_VIEWS = 4
const MAX_SAVED_VIEWS: usize = 256;

// resource-cap: MAX_VIEW_PROPERTIES = 4
const MAX_VIEW_PROPERTIES: usize = 65_536;

/// A `<Viewpoint>` as stored.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct ViewpointRecord {
    pub(crate) view_type: Option<String>,
    pub(crate) position: Option<[f64; 3]>,
    pub(crate) sight: Option<[f64; 3]>,
    pub(crate) right: Option<[f64; 3]>,
    pub(crate) up: Option<[f64; 3]>,
    pub(crate) target_distance: Option<f64>,
    pub(crate) visualized_height: Option<f64>,
    pub(crate) field_of_view: Option<f64>,
    pub(crate) clip_distances: usize,
}

/// One `<id>` of an instance path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PathId {
    pub(crate) document: Option<String>,
    pub(crate) id: String,
}

/// A `<DefaultViewProperty>` as stored.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct DefaultViewPropertyRecord {
    pub(crate) path: Vec<PathId>,
    pub(crate) position: Option<[f64; 12]>,
    pub(crate) color: Option<RgbaColor>,
    pub(crate) visible: Option<bool>,
    pub(crate) material_ref: Option<MaterialTargetRef>,
}

/// What `<DefaultView>` holds that has no record above, by name.
pub(crate) type UnreadViewContent = BTreeMap<String, usize>;

fn count(unread: &mut UnreadViewContent, name: impl Into<String>) {
    increment_usize(unread.entry(name.into()).or_default());
}

/// Reads the `<DefaultView>` section.
pub(crate) fn parse_default_view(
    section: Node<'_, '_>,
    viewpoints: &mut Vec<ViewpointRecord>,
    properties: &mut Vec<DefaultViewPropertyRecord>,
    unread: &mut UnreadViewContent,
) {
    for child in section.children().filter(Node::is_element) {
        match child.tag_name().name() {
            "Viewpoint" if viewpoints.len() < MAX_SAVED_VIEWS => {
                let viewpoint = parse_viewpoint(child, unread);
                viewpoints.push(viewpoint);
            }
            "DefaultViewProperty" if properties.len() < MAX_VIEW_PROPERTIES => {
                let property = parse_property(child, unread);
                properties.push(property);
            }
            name => count(unread, name),
        }
    }
}

fn parse_viewpoint(node: Node<'_, '_>, unread: &mut UnreadViewContent) -> ViewpointRecord {
    let number = |name: &str| node.attribute(name).and_then(numbers::array::<1>);
    let mut record = ViewpointRecord {
        view_type: xml_util::attr_xsi_type(node),
        target_distance: number("targetDistance").map(|[value]| value),
        visualized_height: number("visualizedHeight").map(|[value]| value),
        field_of_view: number("fieldOfView").map(|[value]| value),
        clip_distances: ["nearPlaneDistance", "farPlaneDistance"]
            .into_iter()
            .filter(|name| node.attribute(*name).is_some())
            .count(),
        ..ViewpointRecord::default()
    };
    for child in node.children().filter(Node::is_element) {
        let value = child.text().and_then(numbers::array::<3>);
        match child.tag_name().name() {
            "Position" => record.position = value,
            "Sight" => record.sight = value,
            "Right" => record.right = value,
            "Up" => record.up = value,
            name => count(unread, format!("Viewpoint/{name}")),
        }
    }
    record
}

fn parse_property(node: Node<'_, '_>, unread: &mut UnreadViewContent) -> DefaultViewPropertyRecord {
    let mut record = DefaultViewPropertyRecord::default();
    for child in node.children().filter(Node::is_element) {
        match child.tag_name().name() {
            // The stored spelling has one `r`.
            "OccurenceId" => {
                for id in child.children().filter(Node::is_element) {
                    let reference = xml_util::trimmed_text(id)
                        .filter(|_| id.tag_name().name() == "id")
                        .map(|text| xml_util::parse_urn_reference(&text))
                        .filter(|reference| !reference.fragment.is_empty());
                    match reference {
                        Some(reference) => record.path.push(PathId {
                            document: reference.document,
                            id: reference.fragment,
                        }),
                        None => {
                            // A path with a missing step names another instance.
                            record.path.clear();
                            count(unread, "OccurenceId/id (unreadable)");
                            break;
                        }
                    }
                }
            }
            "RelativePosition" => {
                record.position = child.text().and_then(numbers::array::<12>);
                if record.position.is_none() {
                    count(unread, "RelativePosition (unreadable)");
                }
            }
            "GraphicProperties" => parse_graphic_properties(child, &mut record, unread),
            name => count(unread, format!("DefaultViewProperty/{name}")),
        }
    }
    record
}

fn parse_graphic_properties(
    node: Node<'_, '_>,
    record: &mut DefaultViewPropertyRecord,
    unread: &mut UnreadViewContent,
) {
    for child in node.children().filter(Node::is_element) {
        match child.tag_name().name() {
            "GeneralAttributes" => {
                for attribute in child.attributes() {
                    match (
                        attribute.name(),
                        xml_util::parse_bool_flag(attribute.value()),
                    ) {
                        ("visible", Some(visible)) => record.visible = Some(visible),
                        // Every instance can be selected unless stated otherwise.
                        ("type", _) | ("selectable", Some(true)) => {}
                        (name, _) => count(unread, format!("GeneralAttributes@{name}")),
                    }
                }
            }
            "SurfaceAttributes" => {
                match xml_util::parse_surface_color(child) {
                    _ if states_no_color(child) => match no_color_alpha(child) {
                        NoColorAlpha::OpaqueOrAbsent => {}
                        NoColorAlpha::Transparent => {
                            count(
                                unread,
                                "SurfaceAttributes/Color (transparency without colour)",
                            );
                        }
                        NoColorAlpha::Invalid => {
                            count(unread, "SurfaceAttributes/Color (invalid alpha)");
                        }
                    },
                    ColorParse::Color(color) => record.color = Some(color),
                    ColorParse::Invalid => count(unread, "SurfaceAttributes/Color (invalid)"),
                    ColorParse::Absent => {}
                }
                for attribute in child.children().filter(Node::is_element) {
                    match attribute.tag_name().name() {
                        "Color" => {}
                        "MaterialApplication" => {
                            record.material_ref = attribute
                                .children()
                                .find(|node| node.tag_name().name() == "MaterialId")
                                .and_then(|node| node.attribute("id"))
                                .map(xml_util::parse_urn_reference)
                                .filter(|reference| !reference.fragment.is_empty());
                            if record.material_ref.is_none() {
                                count(unread, "MaterialApplication (without MaterialId)");
                            }
                        }
                        name => count(unread, format!("SurfaceAttributes/{name}")),
                    }
                }
            }
            name => count(unread, format!("GraphicProperties/{name}")),
        }
    }
}

enum NoColorAlpha {
    OpaqueOrAbsent,
    Transparent,
    Invalid,
}

fn no_color_alpha(attributes: Node<'_, '_>) -> NoColorAlpha {
    let Some(raw) = attributes
        .children()
        .find(|node| node.tag_name().name() == "Color")
        .and_then(|color| color.attribute("alpha"))
    else {
        return NoColorAlpha::OpaqueOrAbsent;
    };
    match numbers::array::<1>(raw) {
        Some([alpha]) if (0.0..1.0).contains(&alpha) => NoColorAlpha::Transparent,
        Some([1.0]) => NoColorAlpha::OpaqueOrAbsent,
        _ => NoColorAlpha::Invalid,
    }
}

/// Whether the `<Color>` of `attributes` is the marker for an instance with no
/// colour of its own: -1 in red, green, and blue.
fn states_no_color(attributes: Node<'_, '_>) -> bool {
    attributes
        .children()
        .find(|node| node.tag_name().name() == "Color")
        .is_some_and(|color| {
            ["red", "green", "blue"].into_iter().all(|channel| {
                color.attribute(channel).and_then(numbers::array::<1>) == Some([-1.0])
            })
        })
}
