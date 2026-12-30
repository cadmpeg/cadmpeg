// SPDX-License-Identifier: Apache-2.0
//! `SolidWorks` Keywords XML feature history.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

pub(crate) mod bind;
pub(crate) mod classify;
pub(crate) mod extrude_direction;
pub(crate) mod flat_sketches;
pub(crate) mod literals;
pub(crate) mod parameters;
pub(crate) mod project;

use self::classify::classless_builtin_node;
use cadmpeg_core::graph::follow;
use std::ops::ControlFlow;

use crate::classification::are_variants;
use crate::container::{ContainerScan, Section};
use crate::records::FeatureSource;
use crate::records::{
    Configuration, Feature, FeatureContent, FeatureHistory, HistoryContent, HistoryElement,
    HistoryElementContent,
};
use cadmpeg_core::collections::insert_consistent;
use cadmpeg_core::decode::{ArenaClass, DecodeContext};
use cadmpeg_core::text::NamedCount;
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::Annotations;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::{Cause, GivenUpPart};
use cadmpeg_ir::Exactness;
use std::collections::{BTreeMap, HashMap, HashSet};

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

fn names_history(name: Option<&str>) -> bool {
    let Some(leaf) = name.and_then(|name| name.rsplit(['/', '\\']).next()) else {
        return false;
    };
    let leaf = leaf.to_ascii_lowercase();
    leaf == "keywords" || leaf == "keywords__zlb"
}

const HISTORY_MEMBER_PART: &str = "history-member";

fn report_unread(
    ctx: &DecodeContext<'_>,
    section: Section<'_>,
    given_up: &mut Vec<GivenUpPart>,
    (cause, why): (Cause, &str),
) -> Result<(), CodecError> {
    let error = CodecError::malformed(format_args!(
        "Keywords member {}: {why}; no configuration or feature of the history is read",
        section.source_stream().as_str()
    ));
    section.give_up_digest_part(
        ctx,
        HISTORY_MEMBER_PART,
        ArenaClass::Design,
        cause,
        error,
        given_up,
    )
}

// resource-cap: MAX_APPLICATION_LEVELS = 2
const MAX_APPLICATION_LEVELS: usize = 16;

#[derive(Default)]
struct ApplicationCut {
    elements: usize,
    deepest: usize,
    first: Option<String>,
}

impl ApplicationCut {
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
        let Some(next_level) = level.checked_add(1) else {
            return;
        };
        let mut pending = vec![(child, next_level)];
        while let Some((node, at)) = pending.pop() {
            if let Some(elements) = self.elements.checked_add(1) {
                self.elements = elements;
            }
            self.deepest = self.deepest.max(at);
            if let Some(next_at) = at.checked_add(1) {
                pending.extend(
                    node.children()
                        .filter(roxmltree::Node::is_element)
                        .map(|grandchild| (grandchild, next_at)),
                );
            }
        }
    }
}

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

fn report_normalised(losses: &mut Vec<LossNote>, member: &str, document: &roxmltree::Document<'_>) {
    let (mut comments, mut instructions, mut trimmed, mut namespaced) =
        (0usize, 0usize, 0usize, 0usize);
    for node in document.descendants() {
        match node.node_type() {
            roxmltree::NodeType::Comment => {
                if let Some(next) = comments.checked_add(usize::from(!is_text_separator(node))) {
                    comments = next;
                }
            }
            roxmltree::NodeType::PI => {
                if let Some(next) = instructions.checked_add(1) {
                    instructions = next;
                }
            }
            roxmltree::NodeType::Text => {
                let text = node.text().unwrap_or_default();
                let kept = text.trim();
                let value = !kept.is_empty()
                    || (node.prev_sibling().is_none() && node.next_sibling().is_none());
                if let Some(next) =
                    trimmed.checked_add(usize::from(value && kept.len() != text.len()))
                {
                    trimmed = next;
                }
            }
            roxmltree::NodeType::Element => {
                let attr_ns = node
                    .attributes()
                    .filter(|attribute| attribute.namespace().is_some())
                    .count();
                if let Some(next) = usize::from(node.tag_name().namespace().is_some())
                    .checked_add(attr_ns)
                    .and_then(|delta| namespaced.checked_add(delta))
                {
                    namespaced = next;
                }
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

fn application_name(application: &HistoryElement) -> String {
    application
        .attributes
        .get("Name")
        .map_or_else(|| "without a Name".to_owned(), |name| format!("{name:?}"))
}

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
            if let Some(next_level) = level
                .checked_add(1)
                .filter(|_| level < MAX_APPLICATION_LEVELS)
            {
                content.push(HistoryElementContent::Element(history_element(
                    losses, record, child, next_level, cut,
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
            let Some(decoded) = crate::container::xml_text_checked(payload) else {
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
            if decoded.utf16_damaged {
                losses.push(crate::container::utf16_damage_note(stream.as_str()));
            }
            let doc = match ctx
                .run_part(|| ctx.parse_xml(decoded.text.as_ref(), "decode XML tree"))?
            {
                Ok(tree) => tree,
                Err(error) => {
                    if named {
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
                        if let Some(next) = configuration_ordinal.checked_add(1) {
                            configuration_ordinal = next;
                        }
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

#[derive(Debug, Clone, Default)]
pub(crate) struct DesignClasses {
    pub(crate) scene: HashMap<u32, String>,
    pub(crate) walked: WalkedClasses,
    pub(crate) configured: HashMap<u32, String>,
    /// The records whose bound class is an assumption.
    pub(crate) assumed: HashSet<String>,
}

impl DesignClasses {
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
        for feature in histories
            .iter_mut()
            .flat_map(|history| &mut history.features)
            .filter(|feature| feature.input_class.is_none())
        {
            feature.input_class = self.walked.of(feature).cloned();
        }
        enrich_scene_classes(histories, &self.scene);
        bind(histories, &self.configured);
        drop_shared(histories);
    }

    fn correct(&self, histories: &mut [FeatureHistory]) {
        let features = histories.iter_mut();
        for feature in features.flat_map(|history| &mut history.features) {
            let walked = self.walked.of(feature);
            if let (Some(bound), Some(walked)) = (feature.input_class.as_deref(), walked) {
                if are_variants(bound, walked) {
                    feature.input_class = Some(walked.clone());
                }
            }
        }
    }

    pub(crate) fn leave_unclassed(&self, histories: &[FeatureHistory]) -> bool {
        let mut histories = histories.to_vec();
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

/// Complete the classes of the records, and name the records whose class stays
/// an assumption: no object with a class confirms it.
pub(crate) fn enrich_design_classes(
    histories: &mut [FeatureHistory],
    classes: &DesignClasses,
) -> NamedCount {
    classes.bind_objects(histories);
    let mut assumed = NamedCount::default();
    for history in histories {
        let mut by_token = HashMap::<String, Option<String>>::new();
        for feature in &history.features {
            if let Some(class) = feature.input_class.as_ref() {
                insert_consistent(&mut by_token, feature.kind.clone(), class.clone());
            }
        }
        for feature in history
            .features
            .iter_mut()
            .filter(|feature| feature.input_class.is_none() && !feature.kind.is_empty())
        {
            feature.input_class = by_token.get(&feature.kind).cloned().flatten();
            if feature.input_class.is_some() {
                assumed.push(&feature.name);
            } else if feature.kind == DETAIL_FOLDER_TOKEN {
                feature.input_class = Some(DETAIL_FOLDER_CLASS.into());
            }
        }
        for feature in &history.features {
            if classes.assumed.contains(&feature.id)
                && classes.walked.of(feature) != feature.input_class.as_ref()
            {
                assumed.push(&feature.name);
            }
        }
    }
    assumed
}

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

const DETAIL_FOLDER_TOKEN: &str = "Detail Folder";
const DETAIL_FOLDER_CLASS: &str = "moDetailFolder_c";

const SKETCH_ELEMENT: &str = "Sketch";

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

pub(crate) fn validate_feature_graph(
    features: &[crate::records::Feature],
) -> Result<(), CodecError> {
    let mut tagged_sources = HashSet::new();
    let mut by_source = HashMap::new();
    for feature in features {
        if let Some(id) = feature.object_identity() {
            if !tagged_sources.insert((feature.xml_tag.as_str(), id)) {
                return Err(CodecError::Malformed("duplicate feature source id".into()));
            }
            cadmpeg_core::decode::insert_unique(&mut by_source, id, feature);
        }
    }
    let mut by_record = HashMap::new();
    for feature in features {
        by_record.insert(feature.id.as_str(), feature);
    }
    if by_record.len() != features.len() {
        return Err(CodecError::Malformed("duplicate feature record id".into()));
    }
    let malformed = |reason: &str| CodecError::Malformed(reason.into());
    let parent = |feature: &crate::records::Feature| {
        let Some(link) = feature.tree_parent.as_ref() else {
            return Ok(None);
        };
        if let Some(id) = link.record_id() {
            return match by_record.get(id) {
                Some(node) => Ok(Some(node.id.as_str())),
                None => Err(malformed("feature references missing tree parent")),
            };
        }
        match link.source_id() {
            // The reserved marker names no object, so no chain runs through it.
            Some(crate::records::FeatureSource::Reserved) => Ok(None),
            Some(source) => match by_source.get(&source) {
                Some(Some(node)) => Ok(Some(node.id.as_str())),
                Some(None) => Err(malformed(
                    "feature parent source id names more than one feature",
                )),
                None => Err(malformed("feature references missing parent")),
            },
            None => Err(malformed("feature references missing parent")),
        }
    };
    let mut known = HashMap::new();
    for feature in features {
        let mut refused = Ok(());
        let end = follow(feature.id.as_str(), &mut known, |id| {
            match parent(by_record[id]) {
                Ok(Some(next)) => ControlFlow::Continue(next),
                Ok(None) => ControlFlow::Break(Some(())),
                Err(error) => {
                    refused = Err(error);
                    ControlFlow::Break(None)
                }
            }
        });
        refused?;
        if end.is_none() {
            return Err(malformed("feature tree cycle"));
        }
    }
    Ok(())
}

/// The classes that the walk gives to the objects with a number.
#[derive(Debug, Clone, Default)]
pub(crate) struct WalkedClasses {
    pub(crate) by_object: HashMap<u32, String>,
    /// The classes of the objects that share their number with one of another class, by the number
    /// and the name.
    pub(crate) shared: HashMap<(u32, String), String>,
}

impl WalkedClasses {
    pub(crate) fn of(&self, feature: &Feature) -> Option<&String> {
        let object = feature.source_value()?;
        let shared = || self.shared.get(&(object, feature.name.clone()));
        self.by_object.get(&object).or_else(shared)
    }
}

#[cfg(test)]
pub(crate) mod tests;

#[cfg(test)]
#[test]
fn names_history_accepts_windows_backslash_separator() {
    assert!(names_history(Some(r"Contents\Keywords")));
    assert!(names_history(Some(r"Contents\Keywords__ZLB")));
}
