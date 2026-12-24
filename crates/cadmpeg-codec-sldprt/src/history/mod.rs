// SPDX-License-Identifier: Apache-2.0
//! `SolidWorks` Keywords XML feature history.

pub(crate) mod bind;
pub(crate) mod classify;
pub(crate) mod configuration;
pub(crate) mod extrude_direction;
pub(crate) mod flat_sketches;
pub(crate) mod literals;
pub(crate) mod parameters;
pub(crate) mod project;
pub(crate) mod write;

use self::classify::classless_builtin_node;

use crate::container::{ContainerScan, Section};
use crate::records::FeatureSource;
use crate::records::{
    Configuration, Feature, FeatureContent, FeatureHistory, HistoryContent, HistoryElement,
    HistoryElementContent,
};
use cadmpeg_core::decode::{ArenaClass, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::Annotations;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::{Cause, DecodeParts, GivenUpPart, Part};
use cadmpeg_ir::Exactness;
use std::collections::{BTreeMap, HashMap};

/// Keys one source element's attributes, charging every key the reader cannot
/// key.
///
/// The element is still transferred. A key holding no non-whitespace character
/// cannot be asked for, and a key the element states twice is already taken, so
/// the charge names the element and, for a restated key, the key itself.
fn keyed_attributes<'name, 'value>(
    losses: &mut Vec<LossNote>,
    record: &str,
    entries: impl IntoIterator<Item = (&'name str, &'value str)>,
) -> BTreeMap<cadmpeg_core::text::NonBlankString, String> {
    let mut kept = BTreeMap::new();
    for (name, value) in entries {
        if name.chars().all(char::is_whitespace) {
            report_unkeyed_property(losses, record, None);
            continue;
        }
        if kept.contains_key(name) {
            report_unkeyed_property(losses, record, Some(name));
            continue;
        }
        if let Some(name) = cadmpeg_core::text::NonBlankString::new(name.to_owned()) {
            kept.insert(name, value.to_owned());
        }
    }
    kept
}

fn report_unkeyed_property(losses: &mut Vec<LossNote>, record: &str, duplicate: Option<&str>) {
    let message = match duplicate {
        Some(key) => format!(
            "{record} states the property {key} a second time; the property is not transferred"
        ),
        None => {
            format!("{record} states a property with a blank key; the property is not transferred")
        }
    };
    losses.push(crate::loss::SldprtLossCode::SourcePropertyKeyBlank.note(message));
}

/// Whether a member name is a name of a Keywords history member: `KeyWords`
/// or a compound-file `KeyWords__ZLB` stream.
fn names_history(name: Option<&str>) -> bool {
    let Some(leaf) = name.and_then(|name| name.rsplit('/').next()) else {
        return false;
    };
    let leaf = leaf.to_ascii_lowercase();
    leaf == "keywords" || leaf == "keywords__zlb"
}

/// The part a Keywords history member is when no record is read from it.
const HISTORY_MEMBER_PART: &str = "history-member";

/// Gives up, for `cause`, the section of a Keywords history member that no
/// record is read from. The source record holds the section's bytes, so the
/// part keeps only their digest.
fn report_unread(
    ctx: &DecodeContext<'_>,
    section: Section<'_>,
    given_up: &mut Vec<GivenUpPart>,
    (cause, why): (Cause, &str),
) -> Result<(), CodecError> {
    let stream = section.source_stream();
    let part = Part::at(
        "sldprt",
        HISTORY_MEMBER_PART,
        0,
        section.stored_payload(),
        [ArenaClass::Design],
    )
    .named(stream.as_str())
    .in_stream(stream.clone())
    .digest_only();
    let error = CodecError::malformed(format_args!(
        "Keywords member {}: {why}; no configuration or feature of the history is read",
        stream.as_str()
    ));
    given_up.push(ctx.give_up_part(part, cause, error)?);
    Ok(())
}

/// Element levels of one `Application` element the native history keeps, the
/// element itself being level 1.
///
/// Each level is three containers of the stored record (the element, its
/// content array and the content item), and a CADIR document is read with the
/// 128 containers a `serde_json` text parse admits from the document root. A
/// stored element of 40 levels is the deepest that reads back, so 16 levels
/// keep the record under half of that; corpus elements nest 2 levels.
// resource-cap: MAX_APPLICATION_LEVELS = 2
const MAX_APPLICATION_LEVELS: usize = 16;

/// The elements of one `Application` subtree below [`MAX_APPLICATION_LEVELS`].
#[derive(Default)]
struct ApplicationCut {
    /// Elements not kept, each counted once.
    elements: usize,
    /// Level of the deepest element not kept.
    deepest: usize,
    /// The first element not kept and the element it sits in.
    first: Option<String>,
}

impl ApplicationCut {
    /// Counts `child`, an element child of `parent` at `level`, with its
    /// subtree.
    fn take(
        &mut self,
        parent: roxmltree::Node<'_, '_>,
        child: roxmltree::Node<'_, '_>,
        level: usize,
    ) {
        self.first.get_or_insert_with(|| {
            let tag = child.tag_name().name();
            let named = match child.attribute("Name") {
                Some(name) => format!("{tag} {name:?}"),
                None => tag.to_owned(),
            };
            format!(
                "element {named} inside the level-{level} element {}",
                parent.tag_name().name()
            )
        });
        let mut pending = vec![(child, level + 1)];
        while let Some((node, at)) = pending.pop() {
            self.elements += 1;
            self.deepest = self.deepest.max(at);
            pending.extend(
                node.children()
                    .filter(roxmltree::Node::is_element)
                    .map(|grandchild| (grandchild, at + 1)),
            );
        }
    }
}

/// Charges an `Application` element of a Keywords root, which the native
/// history keeps and no neutral record holds, from its stored record.
fn report_application(losses: &mut Vec<LossNote>, member: &str, application: &HistoryElement) {
    let name = application_name(application);
    let children = application
        .content
        .iter()
        .filter_map(|item| match item {
            HistoryElementContent::Element(child) => Some(match child.attributes.get("Name") {
                Some(name) => format!("{} {name:?}", child.tag),
                None => child.tag.clone(),
            }),
            HistoryElementContent::Text(_) => None,
        })
        .collect::<Vec<_>>();
    let held = if children.is_empty() {
        "no child element".to_owned()
    } else {
        format!("the child elements {}", children.join(", "))
    };
    losses.push(crate::loss::SldprtLossCode::HistoryApplicationNotTransferred.note(format!(
        "Keywords member {member}: the Application element {name} with {held} is kept in the native history; no neutral record holds it, so a write to another format omits it"
    )));
}

/// Charges the elements of an `Application` subtree that the native history
/// does not keep.
fn report_application_cut(
    losses: &mut Vec<LossNote>,
    member: &str,
    application: &HistoryElement,
    cut: &ApplicationCut,
) {
    let Some(first) = &cut.first else {
        return;
    };
    let count = match cut.elements {
        1 => format!("1 element below level {MAX_APPLICATION_LEVELS} is"),
        elements => format!("{elements} elements below level {MAX_APPLICATION_LEVELS} are"),
    };
    losses.push(crate::loss::SldprtLossCode::HistoryApplicationNestingCut.note(format!(
        "Keywords member {member}: the Application element {} nests {} element levels; the native history keeps {MAX_APPLICATION_LEVELS}, so {count} not kept (the first: {first}); a SolidWorks write that regenerates the history omits them",
        application_name(application),
        cut.deepest,
    )));
}

/// Charges the forms of a Keywords text that the native history does not keep
/// and that change a value: comments, processing instructions, the edge
/// whitespace of a text value, and namespaces. Whitespace between elements,
/// attribute order, quoting, CDATA and character references are XML-equal
/// forms of what the history keeps. An empty comment between two text values
/// is the separator of two text items, which a regenerated text writes again,
/// so it is not charged.
fn report_normalised(losses: &mut Vec<LossNote>, member: &str, document: &roxmltree::Document<'_>) {
    let (mut comments, mut instructions, mut trimmed, mut namespaced) =
        (0usize, 0usize, 0usize, 0usize);
    for node in document.descendants() {
        match node.node_type() {
            roxmltree::NodeType::Comment => {
                comments += usize::from(!is_text_separator(node));
            }
            roxmltree::NodeType::PI => instructions += 1,
            roxmltree::NodeType::Text => {
                let text = node.text().unwrap_or_default();
                let kept = text.trim();
                let value = !kept.is_empty()
                    || (node.prev_sibling().is_none() && node.next_sibling().is_none());
                trimmed += usize::from(value && kept.len() != text.len());
            }
            roxmltree::NodeType::Element => {
                namespaced += usize::from(node.tag_name().namespace().is_some())
                    + node
                        .attributes()
                        .filter(|attribute| attribute.namespace().is_some())
                        .count();
            }
            roxmltree::NodeType::Root => {}
        }
    }
    let forms = [
        (comments, "", "comment(s)"),
        (instructions, "", "processing instruction(s)"),
        (trimmed, "the edge whitespace of ", "text value(s)"),
        (namespaced, "the namespace of ", "name(s)"),
    ]
    .into_iter()
    .filter(|(count, _, _)| *count != 0)
    .map(|(count, part, form)| format!("{part}{count} {form}"))
    .collect::<Vec<_>>();
    if forms.is_empty() {
        return;
    }
    losses.push(crate::loss::SldprtLossCode::HistoryXmlNormalised.note(format!(
        "Keywords member {member}: the native history drops {}; a SolidWorks write that regenerates the history writes the text without them",
        forms.join(", ")
    )));
}

/// Whether `comment` is empty and sits between two text nodes that the
/// history keeps as text items.
fn is_text_separator(comment: roxmltree::Node<'_, '_>) -> bool {
    let kept = |node: Option<roxmltree::Node<'_, '_>>| {
        node.is_some_and(|node| {
            node.is_text() && !node.text().unwrap_or_default().trim().is_empty()
        })
    };
    comment.text().unwrap_or_default().is_empty()
        && kept(comment.prev_sibling())
        && kept(comment.next_sibling())
}

/// The `Name` of a stored `Application` element, as a note states it.
fn application_name(application: &HistoryElement) -> String {
    application
        .attributes
        .get("Name")
        .map_or_else(|| "without a Name".to_owned(), |name| format!("{name:?}"))
}

/// The native record of an XML element at `level` and its subtree to
/// [`MAX_APPLICATION_LEVELS`]; `cut` counts the elements below it.
fn history_element(
    losses: &mut Vec<LossNote>,
    record: &str,
    node: roxmltree::Node<'_, '_>,
    level: usize,
    cut: &mut ApplicationCut,
) -> HistoryElement {
    let attributes = keyed_attributes(
        losses,
        record,
        node.attributes()
            .map(|attribute| (attribute.name(), attribute.value())),
    );
    let mut content = Vec::new();
    for child in node.children() {
        if child.is_text() {
            let value = child.text().unwrap_or_default().trim();
            if !value.is_empty() {
                content.push(HistoryElementContent::Text(value.to_owned()));
            }
        } else if child.is_element() {
            if level < MAX_APPLICATION_LEVELS {
                content.push(HistoryElementContent::Element(history_element(
                    losses,
                    record,
                    child,
                    level + 1,
                    cut,
                )));
            } else {
                cut.take(node, child, level);
            }
        }
    }
    HistoryElement {
        tag: node.tag_name().name().to_owned(),
        attributes,
        content,
    }
}

pub(crate) fn histories(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    annotations: &mut Annotations,
    losses: &mut Vec<LossNote>,
    given_up: &mut Vec<GivenUpPart>,
) -> Result<Vec<FeatureHistory>, CodecError> {
    let (summaries, sections): (Vec<_>, Vec<_>) = scan
        .sections()
        .partition(|section| section.holds_generated_summary());
    if !summaries.is_empty() {
        losses.push(
            crate::loss::SldprtLossCode::HistorySummaryIgnored.note(format!(
                "the feature history of {} is not read: cadmpeg wrote that member, and no \
                 SolidWorks part holds it",
                summaries
                    .iter()
                    .map(|section| section.source_stream().as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            )),
        );
    }
    sections
        .into_iter()
        .try_fold(Vec::new(), |mut histories, section| {
            let source = section.ordinal();
            let stream = section.source_stream();
            let named = names_history(section.name());
            let Some(payload) = section.xml_payload() else {
                // A wrapped member that does not inflate is given up by the
                // container, and that give-up states the lost history.
                let member_given_up = scan.given_up.iter().any(|part| {
                    part.kind() == crate::container::WRAPPED_MEMBER_PART
                        && part.stream() == Some(stream)
                });
                if named && !member_given_up {
                    report_unread(
                        ctx,
                        section,
                        given_up,
                        (Cause::Unreadable, "no XML payload is decoded from it"),
                    )?;
                }
                return Ok(histories);
            };
            let Some(text) = crate::container::xml_text(payload) else {
                if named {
                    report_unread(
                        ctx,
                        section,
                        given_up,
                        (
                            Cause::Unreadable,
                            "its bytes are not UTF-8 or UTF-16LE text",
                        ),
                    )?;
                }
                return Ok(histories);
            };
            let doc = match ctx.run_part(|| ctx.parse_xml(text.as_str(), "decode XML tree"))? {
                Ok(tree) => tree,
                Err(error) => {
                    if named {
                        // A refusal is a parser bound, not a defect of the text.
                        let (cause, why) = match error {
                            CodecError::Malformed(message) => (
                                Cause::Unreadable,
                                format!("its XML does not parse: {message}"),
                            ),
                            refused => (Cause::Undecoded, format!("its XML is refused: {refused}")),
                        };
                        report_unread(ctx, section, given_up, (cause, &why))?;
                    }
                    return Ok(histories);
                }
            };
            let root = doc.root_element();
            if !root.tag_name().name().contains("Keywords") {
                if named {
                    let why = format!(
                        "its root element {:?} is not a Keywords root",
                        root.tag_name().name()
                    );
                    report_unread(ctx, section, given_up, (Cause::Undecoded, &why))?;
                }
                return Ok(histories);
            }
            report_normalised(losses, stream.as_str(), doc.tree());
            let parent = format!("sldprt:history:feature-history#{source}");
            let applications = root
                .children()
                .filter(|node| node.is_element() && node.tag_name().name() == "Application")
                .map(|node| {
                    let mut cut = ApplicationCut::default();
                    let element = history_element(losses, parent.as_str(), node, 1, &mut cut);
                    report_application(losses, stream.as_str(), &element);
                    report_application_cut(losses, stream.as_str(), &element, &cut);
                    (node, element)
                })
                .collect::<Vec<_>>();
            let configurations = root
                .children()
                .filter(|node| node.is_element() && node.tag_name().name() == "Configuration")
                .enumerate()
                .try_fold(Vec::new(), |mut configurations, (ordinal, node)| {
                    let id = format!("sldprt:history:configuration#{source}:{ordinal}");
                    crate::annotations::note(
                        annotations,
                        crate::annotations::native_key(&id)?,
                        stream,
                        cadmpeg_core::decode::u64_from_index(doc.source_range(node.range()).start),
                        "Configuration",
                        Exactness::ByteExact,
                    )?;
                    let properties = keyed_attributes(
                        losses,
                        &id,
                        node.attributes()
                            .filter(|attribute| {
                                !matches!(attribute.name(), "Name" | "Material" | "SourceIndex")
                            })
                            .map(|attribute| (attribute.name(), attribute.value())),
                    );
                    configurations.push(Configuration {
                        id,
                        parent: parent.clone(),
                        ordinal: u32::try_from(ordinal).map_err(|_| {
                            CodecError::malformed(
                                "SLDPRT history configuration ordinal exceeds u32",
                            )
                        })?,
                        source_index: node
                            .attribute("SourceIndex")
                            .and_then(|value| value.parse().ok()),
                        name: node.attribute("Name").unwrap_or("").to_owned(),
                        material: node
                            .attribute("Material")
                            .filter(|value| !value.is_empty())
                            .map(str::to_owned),
                        properties,
                    });
                    Ok::<_, CodecError>(configurations)
                })?;
            let feature_nodes = || {
                root.descendants().filter(|node| {
                    node.is_element()
                        && !matches!(
                            node.tag_name().name(),
                            "Keywords" | "Configuration" | "Dimension"
                        )
                        && !node.ancestors().any(|ancestor| {
                            applications
                                .iter()
                                .any(|(application, _)| *application == ancestor)
                        })
                })
            };
            let feature_ids = feature_nodes()
                .enumerate()
                .map(|(ordinal, node)| {
                    (
                        node.range().start,
                        format!("sldprt:history:feature#{source}:{ordinal}"),
                    )
                })
                .collect::<HashMap<_, _>>();
            let features = feature_nodes().enumerate().try_fold(
                Vec::new(),
                |mut features, (ordinal, node)| {
                    let source_id = feature_ids.get(&node.range().start).ok_or_else(|| {
                        CodecError::malformed("missing SLDPRT history feature identity")
                    })?;
                    let id = source_id.clone();
                    crate::annotations::note(
                        annotations,
                        crate::annotations::native_key(&id)?,
                        stream,
                        cadmpeg_core::decode::u64_from_index(doc.source_range(node.range()).start),
                        node.tag_name().name(),
                        Exactness::ByteExact,
                    )?;
                    let properties = keyed_attributes(
                        losses,
                        &id,
                        node.attributes()
                            .filter(|attribute| {
                                !matches!(attribute.name(), "id" | "Name" | "Type" | "Suppressed")
                            })
                            .map(|attribute| (attribute.name(), attribute.value())),
                    );
                    let content = node
                        .children()
                        .filter_map(|child| {
                            if child.is_text() {
                                let value = child.text().unwrap_or_default().trim();
                                (!value.is_empty()).then(|| FeatureContent::Text(value.to_owned()))
                            } else if !child.is_element() {
                                None
                            } else if child.tag_name().name() == "Dimension" {
                                child
                                    .attribute("Name")
                                    .map(|name| FeatureContent::Dimension(name.to_owned()))
                            } else {
                                feature_ids
                                    .get(&child.range().start)
                                    .map(|id| FeatureContent::Feature(id.clone()))
                            }
                        })
                        .collect::<Vec<_>>();
                    let mut dimension_properties = BTreeMap::new();
                    for dimension in node.children().filter(|child| {
                        child.is_element() && child.tag_name().name() == "Dimension"
                    }) {
                        let Some(name) = dimension.attribute("Name") else {
                            continue;
                        };
                        let properties = keyed_attributes(
                            losses,
                            name,
                            dimension
                                .attributes()
                                .filter(|attribute| attribute.name() != "Name")
                                .map(|attribute| (attribute.name(), attribute.value())),
                        );
                        if properties.is_empty() {
                            continue;
                        }
                        if let Some(previous) = dimension_properties.get_mut(name) {
                            *previous = properties;
                        } else {
                            dimension_properties.insert(name.to_owned(), properties);
                        }
                    }
                    let mut parameters = BTreeMap::new();
                    for dimension in node.children().filter(|child| {
                        child.is_element() && child.tag_name().name() == "Dimension"
                    }) {
                        let Some(name) = dimension.attribute("Name") else {
                            continue;
                        };
                        if name.chars().all(char::is_whitespace) {
                            continue;
                        }
                        let value = dimension.text().unwrap_or_default().trim();
                        if let Some(previous) = parameters.get_mut(name) {
                            value.clone_into(previous);
                        } else if let Some(name) =
                            cadmpeg_core::text::NonBlankString::new(name.to_owned())
                        {
                            parameters.insert(name, value.to_owned());
                        }
                    }
                    let text = if node.children().any(|child| child.is_element()) {
                        None
                    } else {
                        node.text()
                            .map(str::trim)
                            .filter(|value| !value.is_empty())
                            .map(str::to_owned)
                    };
                    features.push(Feature {
                        id,
                        parent: parent.clone(),
                        xml_tag: node.tag_name().name().to_owned(),
                        tree_parent: node.ancestors().skip(1).find_map(|ancestor| {
                            let record_id = feature_ids.get(&ancestor.range().start)?;
                            Some(crate::records::TreeParent::Record {
                                record_id: record_id.clone(),
                                source_id: ancestor
                                    .attribute("id")
                                    .and_then(|value| FeatureSource::try_from(value).ok()),
                            })
                        }),
                        source_id: node
                            .attribute("id")
                            .and_then(|value| FeatureSource::try_from(value).ok()),
                        ordinal: u32::try_from(ordinal).map_err(|_| {
                            CodecError::malformed("SLDPRT history feature ordinal exceeds u32")
                        })?,
                        name: node.attribute("Name").unwrap_or("").to_owned(),
                        kind: node
                            .attribute("Type")
                            .unwrap_or_else(|| node.tag_name().name())
                            .to_owned(),
                        input_class: None,
                        suppressed: node
                            .attribute("Suppressed")
                            .is_some_and(|value| matches!(value, "1" | "true" | "True")),
                        parameters,
                        dimension_properties,
                        properties,
                        text,
                        content,
                    });
                    Ok::<_, CodecError>(features)
                },
            )?;
            let mut configuration_ordinal = 0usize;
            let content = root
                .children()
                .filter_map(|child| {
                    if child.is_text() {
                        let value = child.text().unwrap_or_default().trim();
                        (!value.is_empty()).then(|| HistoryContent::Text(value.to_owned()))
                    } else if !child.is_element() {
                        None
                    } else if child.tag_name().name() == "Configuration" {
                        let id = format!(
                            "sldprt:history:configuration#{source}:{configuration_ordinal}"
                        );
                        configuration_ordinal += 1;
                        Some(HistoryContent::Configuration(id))
                    } else if let Some((_, element)) = applications
                        .iter()
                        .find(|(application, _)| *application == child)
                    {
                        Some(HistoryContent::Element(element.clone()))
                    } else {
                        feature_ids
                            .get(&child.range().start)
                            .map(|id| HistoryContent::Feature(id.clone()))
                    }
                })
                .collect::<Vec<_>>();
            let id = parent;
            crate::annotations::note(
                annotations,
                crate::annotations::native_key(&id)?,
                stream,
                0,
                "Keywords",
                Exactness::ByteExact,
            )?;
            let mut properties = keyed_attributes(
                losses,
                &id,
                root.attributes()
                    .filter(|attribute| attribute.name() != "Name")
                    .map(|attribute| (attribute.name(), attribute.value())),
            );
            let mut spans: BTreeMap<String, Vec<(usize, usize)>> = BTreeMap::new();
            for node in feature_nodes() {
                let Some(raw) = node.attribute("id") else {
                    continue;
                };
                // The reserved marker and a layer index name no feature object.
                let names_object = node.tag_name().name() != crate::records::LAYER_XML_TAG;
                match FeatureSource::try_from(raw) {
                    Ok(FeatureSource::Id(_)) if names_object => {}
                    _ => continue,
                }
                let range = doc.source_range(node.range());
                let Some(len) = range.end.checked_sub(range.start) else {
                    return Err(CodecError::malformed(
                        "SLDPRT history feature range ends before it starts",
                    ));
                };
                spans
                    .entry(raw.to_owned())
                    .or_default()
                    .push((range.start, len));
            }
            let mut duplicates: Vec<(String, Vec<(usize, usize)>)> = spans
                .into_iter()
                .filter(|(_, occurrences)| occurrences.len() > 1)
                .collect();
            duplicates.sort();
            duplicates.truncate(8);
            if !duplicates.is_empty() {
                let ids = duplicates
                    .iter()
                    .map(|(source, _)| source.clone())
                    .collect::<Vec<_>>()
                    .join(",");
                let span_text = duplicates
                    .iter()
                    .map(|(source, occurrences)| {
                        let list = occurrences
                            .iter()
                            .map(|(offset, len)| format!("{offset}+{len}"))
                            .collect::<Vec<_>>()
                            .join(",");
                        format!("source {source} at {list}")
                    })
                    .collect::<Vec<_>>()
                    .join("; ");
                for (key, value) in [
                    ("duplicate_source_ids", ids),
                    ("duplicate_source_spans", span_text),
                ] {
                    if let Some(key) = cadmpeg_core::text::NonBlankString::new(key.to_owned()) {
                        properties.insert(key, value);
                    }
                }
            }
            histories.push(FeatureHistory {
                id,
                part_name: root
                    .attribute("Name")
                    .filter(|value| !value.is_empty())
                    .map(str::to_owned),
                properties,
                content,
                configurations,
                features,
            });
            Ok(histories)
        })
}

/// The classes of an extrusion, with a wall or without one.
const EXTRUSION_CLASSES: &[&str] = &[
    "moExtrusion_c",
    "moICE_c",
    "moCut_c",
    "moBossThin_c",
    "moCutThin_c",
];

/// The classes of a sketch, planar or spatial.
const SKETCH_CLASSES: &[&str] = &["moProfileFeature_c", "mo3DProfileFeature_c"];

/// The classes that streams other than the feature-input index give history records, by source
/// object identifier.
#[derive(Debug, Clone, Default)]
pub(crate) struct DesignClasses {
    /// The light classes that scene-object records declare.
    pub(crate) scene: HashMap<u32, String>,
    /// The classes that the archive walks give named objects.
    pub(crate) walked: HashMap<u32, String>,
    /// The classes that `Config-N` streams declare for named objects, read where the other
    /// classes leave a record with no class and no role.
    pub(crate) configured: HashMap<u32, String>,
}

impl DesignClasses {
    /// Give each record of no bound class the class that these sources give its own object. The
    /// bound classes and the classes given here go by object, so both can be a shared object's.
    fn bind_objects(&self, histories: &mut [FeatureHistory]) {
        let bind = |histories: &mut [FeatureHistory], classes: &HashMap<u32, String>| {
            for feature in histories
                .iter_mut()
                .flat_map(|history| &mut history.features)
                .filter(|feature| feature.input_class.is_none())
            {
                if let Some(source) = feature.source_value() {
                    feature.input_class = classes.get(&source).cloned();
                }
            }
        };
        let drop_shared = |histories: &mut [FeatureHistory]| {
            for history in histories {
                drop_shared_object_classes(&mut history.features);
            }
        };
        self.correct(histories);
        drop_shared(histories);
        bind(histories, &self.walked);
        enrich_scene_classes(histories, &self.scene);
        bind(histories, &self.configured);
        drop_shared(histories);
    }

    /// Give each extrusion and each sketch the class that the archive walk gives its object, where
    /// that is another class of an extrusion or of a sketch than the bound one. A scan reads a class
    /// token without the class map, so it can take the token of one of these classes for another.
    fn correct(&self, histories: &mut [FeatureHistory]) {
        let features = histories.iter_mut();
        for feature in features.flat_map(|history| &mut history.features) {
            let walked = feature
                .source_value()
                .and_then(|source| self.walked.get(&source));
            if let (Some(bound), Some(walked)) = (feature.input_class.as_deref(), walked) {
                let other = [EXTRUSION_CLASSES, SKETCH_CLASSES]
                    .iter()
                    .any(|classes| classes.contains(&bound) && classes.contains(&walked.as_str()));
                if other {
                    feature.input_class = Some(walked.clone());
                }
            }
        }
    }

    /// Whether these classes leave a record of `histories` with no class and no role.
    pub(crate) fn leave_unclassed(&self, histories: &[FeatureHistory]) -> bool {
        let mut histories = histories.to_vec();
        // A sibling's class is a fallback: a class that a `Config-N` stream declares goes before it.
        self.bind_objects(&mut histories);
        histories.iter().any(|history| {
            let roles = classify::HistoryRoles::new(&history.features);
            let metadata = classify::HistoryMetadata::new(&history.features);
            history.features.iter().any(|feature| {
                feature.input_class.is_none()
                    && !metadata.contains(feature)
                    && roles.role(feature).is_none()
            })
        })
    }
}

/// Give each record of no bound class the class that its archive walk gives its object, else, for
/// a payload-free record, the class that a scene-object record declares, else the class that a
/// `Config-N` stream declares, else the one class of the classed records of its type token.
pub(crate) fn enrich_design_classes(histories: &mut [FeatureHistory], classes: &DesignClasses) {
    classes.bind_objects(histories);
    for history in histories {
        let mut by_token = HashMap::<String, Option<String>>::new();
        for feature in &history.features {
            if let Some(class) = feature.input_class.as_ref() {
                by_token
                    .entry(feature.kind.clone())
                    .and_modify(|held| {
                        if held.as_ref() != Some(class) {
                            *held = None;
                        }
                    })
                    .or_insert_with(|| Some(class.clone()));
            }
        }
        for feature in history
            .features
            .iter_mut()
            .filter(|feature| feature.input_class.is_none() && !feature.kind.is_empty())
        {
            feature.input_class = by_token.get(&feature.kind).cloned().flatten().or_else(|| {
                (feature.kind == DETAIL_FOLDER_TOKEN).then(|| DETAIL_FOLDER_CLASS.into())
            });
        }
    }
}

/// Take the class from each `Sketch` record that shares its source object identifier, and that
/// class, with a record of another element. A library feature's own tree numbers its objects apart
/// from the part's, so one identifier can name two objects; the class is the class of the feature.
fn drop_shared_object_classes(features: &mut [crate::records::Feature]) {
    let owners = features
        .iter()
        .filter(|feature| feature.xml_tag != SKETCH_ELEMENT)
        .filter_map(|feature| Some((feature.source_value()?, feature.input_class.clone()?)))
        .collect::<std::collections::HashSet<_>>();
    for feature in features
        .iter_mut()
        .filter(|feature| feature.xml_tag == SKETCH_ELEMENT)
    {
        let shared = feature
            .source_value()
            .zip(feature.input_class.clone())
            .is_some_and(|key| owners.contains(&key));
        if shared {
            feature.input_class = None;
        }
    }
}

/// The type token of a detail folder, and its class.
const DETAIL_FOLDER_TOKEN: &str = "Detail Folder";
const DETAIL_FOLDER_CLASS: &str = "moDetailFolder_c";

/// The history element of a sketch.
const SKETCH_ELEMENT: &str = "Sketch";

/// Give each payload-free record of no bound class the class that `scene_classes` holds for its
/// source object.
pub(crate) fn enrich_scene_classes(
    histories: &mut [FeatureHistory],
    scene_classes: &HashMap<u32, String>,
) {
    for feature in histories
        .iter_mut()
        .flat_map(|history| &mut history.features)
    {
        let Some(source) = feature.source_value() else {
            continue;
        };
        if feature.input_class.is_none() && classless_builtin_node(feature) {
            feature.input_class = scene_classes.get(&source).cloned();
        }
    }
}

#[cfg(test)]
pub(in crate::history) mod tests;
