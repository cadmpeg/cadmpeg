// SPDX-License-Identifier: Apache-2.0
//! Manufacture workspace definitions from Iron.Document XML.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::records::cam::{
    Manufacturing, ManufacturingOperation, ManufacturingParameter, ManufacturingSelection,
    ManufacturingSetup, ManufacturingSource, ManufacturingStock, ManufacturingStrategy,
    ManufacturingTool, ManufacturingWcs,
};
use cadmpeg_ir::ids::Identity as NativeId;
use cadmpeg_ir::report::loss::LossNote;
use roxmltree::Node;

use crate::container::ContainerScan;
use crate::loss::F3dLossCode;

type XmlNode<'a> = Node<'a, 'a>;

pub(crate) mod project;
mod tools;

fn document_member(name: &str) -> bool {
    let mut parts = name.split('/');
    while let Some(part) = parts.next() {
        if (part == "Toolpath"
            || part
                .strip_prefix("Toolpath[")
                .is_some_and(|suffix| suffix.ends_with(']')))
            && parts.next() == Some("Iron.Document")
        {
            return name.ends_with(".irondoc");
        }
    }
    false
}

fn read(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
    archive_member: Option<&str>,
    target: &mut Manufacturing,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    if ctx.depth() < cadmpeg_core::decode::DecodeDepth::Design {
        return Ok(());
    }
    for entry in &scan.entries {
        if !document_member(&entry.name) {
            continue;
        }
        let Some(view) = scan.entry_view(&entry.name) else {
            losses.push(
                F3dLossCode::CamDocumentUnreadable
                    .note(format!("CAM document {:?} could not be opened", entry.name)),
            );
            continue;
        };
        let place = Place {
            archive_member,
            entry: &entry.name,
        };
        read_entry(ctx, view, place, target, losses)?;
    }
    Ok(())
}

fn read_entry(
    ctx: &DecodeContext<'_>,
    view: View<'_>,
    place: Place<'_>,
    target: &mut Manufacturing,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let mut part = Manufacturing::default();
    let mut part_losses = Vec::new();
    match parse(ctx, view, place, &mut part, &mut part_losses) {
        Ok(()) => {
            target.setups.append(&mut part.setups);
            target.operations.append(&mut part.operations);
            target.tools.append(&mut part.tools);
            losses.append(&mut part_losses);
            Ok(())
        }
        Err(error) if error.is_fatal() => Err(error),
        Err(error) => {
            losses.push(
                F3dLossCode::CamDocumentUnreadable
                    .note(format!("CAM document {:?}: {error}", place.entry)),
            );
            Ok(())
        }
    }
}

const CAM_TEXT: &str = "retain CAM text";

fn xml(node: XmlNode<'_>) -> &str {
    &node.document().input_text()[node.range()]
}

/// The CAM document `entry` of a file, or of `archive_member` of an archive.
#[derive(Clone, Copy)]
struct Place<'a> {
    archive_member: Option<&'a str>,
    entry: &'a str,
}

impl Place<'_> {
    fn source(
        self,
        ctx: &DecodeContext<'_>,
        node: XmlNode<'_>,
        document: &cadmpeg_core::decode::tree::XmlDocument<'_>,
    ) -> Result<ManufacturingSource, CodecError> {
        let range = document.source_range(node.range());
        let member = match self.archive_member {
            Some(archive_member) => {
                ctx.retain_text(&format!("{archive_member}/{}", self.entry), CAM_TEXT)?
            }
            None => ctx.retain_text(self.entry, CAM_TEXT)?,
        };
        Ok(ManufacturingSource {
            exactness: cadmpeg_ir::Exactness::ByteExact,
            member,
            start: u64_from_index(range.start),
            end: u64_from_index(range.end),
            native_xml: ctx.retain_text(xml(node), CAM_TEXT)?,
        })
    }

    fn identity(self, node: XmlNode<'_>, kind: &str) -> Result<NativeId, CodecError> {
        let digest = |text: &str| cadmpeg_ir::hash::digest::Sha256Digest::digest(text.as_bytes());
        let scope = self.archive_member.map_or_else(
            || "f3d:cam:".to_owned(),
            |member| format!("{MEMBER_SCOPE}{}:", digest(member)),
        );
        let key = digest(self.entry);
        NativeId::new(format!("{scope}{kind}#{key}:{}", node.range().start))
            .map_err(|error| CodecError::malformed(format_args!("{kind} identity: {error}")))
    }
}

fn record(node: XmlNode<'_>) -> bool {
    matches!(
        node.tag_name().name(),
        "object" | "tool" | "toolpath" | "toolpathToolView"
    )
}

fn unrecognised_form(node: XmlNode<'_>) -> bool {
    matches!(
        node.tag_name().name(),
        "section" | "operation" | "setup" | "job"
    )
}

struct Index<'a> {
    member: String,
    locals: HashMap<usize, Vec<XmlNode<'a>>>,
    setup: Vec<bool>,
    setup_ancestor: Vec<Option<XmlNode<'a>>>,
}

fn id(node: XmlNode<'_>) -> usize {
    node.id().get_usize()
}

fn object_operation(node: XmlNode<'_>) -> bool {
    node.has_tag_name("object")
        && node.attribute("parent").is_some()
        && node
            .attribute("strategy")
            .is_some_and(|strategy| !strategy.is_empty() && strategy != "folder")
}

impl<'a> Index<'a> {
    fn new(
        ctx: &DecodeContext<'_>,
        document: &'a roxmltree::Document<'a>,
        member: &str,
    ) -> Result<Self, CodecError> {
        let count = document.descendants().count();
        let mut owner = ctx.alloc_filled(count, None::<usize>, "index CAM owners")?;
        let mut locals: HashMap<usize, Vec<XmlNode<'a>>> = HashMap::new();
        for node in document.descendants() {
            let Some(parent) = node.parent() else {
                continue;
            };
            let near = if record(parent) {
                Some(id(parent))
            } else {
                owner[id(parent)]
            };
            owner[id(node)] = near;
            if let (Some(near), true) = (near, node.is_element()) {
                locals.entry(near).or_default().push(node);
            }
        }
        let mut setup = ctx.alloc_filled(count, false, "index CAM setups")?;
        let mut setup_ancestor = ctx.alloc_filled(count, None, "index CAM setup ancestors")?;
        for node in document.descendants() {
            let own = id(node);
            setup[own] = node.has_tag_name("object") && node.attribute("strategy") == Some("setup");
            if let Some(parent) = node.parent() {
                let up = id(parent);
                setup_ancestor[own] = if setup[up] {
                    Some(parent)
                } else {
                    setup_ancestor[up]
                };
            }
        }
        Ok(Self {
            member: member.to_owned(),
            locals,
            setup,
            setup_ancestor,
        })
    }

    fn place(&self, node: XmlNode<'_>) -> String {
        format!(
            "CAM document {:?}, <{}> at offset {}",
            self.member,
            node.tag_name().name(),
            node.range().start
        )
    }

    fn is_setup(&self, node: XmlNode<'_>) -> bool {
        self.setup[id(node)]
    }

    fn is_operation(&self, node: XmlNode<'a>) -> bool {
        object_operation(node) && !self.setup[id(node)]
    }

    fn setup_of(&self, node: XmlNode<'a>) -> Option<XmlNode<'a>> {
        self.setup_ancestor[id(node)]
    }

    fn local(&self, node: XmlNode<'a>) -> Cow<'_, [XmlNode<'a>]> {
        if record(node) {
            return Cow::Borrowed(self.locals.get(&id(node)).map_or(&[], Vec::as_slice));
        }
        Cow::Owned(
            node.descendants()
                .skip(1)
                .filter(|child| {
                    child.is_element()
                        && child
                            .ancestors()
                            .skip(1)
                            .take_while(|parent| *parent != node)
                            .all(|parent| !record(parent))
                })
                .collect(),
        )
    }
}

fn literal_suffix(expression: &str) -> Option<&str> {
    let expression = expression.trim();
    let split = expression
        .trim_end_matches(|c: char| c.is_ascii_alphabetic())
        .len();
    expression[..split].replace(',', ".").parse::<f64>().ok()?;
    (!expression[split..].is_empty()).then_some(&expression[split..])
}

fn expression_unit(expression: &str) -> Option<&'static str> {
    match literal_suffix(expression)? {
        "mm" | "cm" | "in" => Some("mm"),
        "mmpm" | "cmpm" | "inpm" => Some("mm/min"),
        "rpm" => Some("rpm"),
        _ => None,
    }
}

fn parameter_value(node: XmlNode<'_>) -> &str {
    node.attribute("value")
        .or_else(|| node.text().filter(|text| !text.trim().is_empty()))
        .or_else(|| {
            node.descendants().skip(1).find_map(|child| {
                child
                    .attribute("value")
                    .or_else(|| child.text().filter(|text| !text.trim().is_empty()))
            })
        })
        .unwrap_or("")
}

fn parameters<'a>(
    ctx: &DecodeContext<'_>,
    index: &Index<'a>,
    node: XmlNode<'a>,
    losses: &mut Vec<LossNote>,
) -> Result<Vec<ManufacturingParameter>, CodecError> {
    let unread = index.local(node).iter().any(|child| {
        child.has_tag_name("Parameter")
            && child.attribute("expression").is_some_and(|text| {
                literal_suffix(text).is_some() && expression_unit(text).is_none()
            })
    });
    if unread {
        losses.push(F3dLossCode::CamParameterUnitUnread.note(format!(
            "{}: a parameter states a unit suffix the format does not state; its value has no unit and no process binding",
            index.place(node)
        )));
    }
    index
        .local(node)
        .iter()
        .filter(|child| child.has_tag_name("Parameter"))
        .map(|parameter| {
            Ok(ManufacturingParameter {
                name: ctx.retain_text(parameter.attribute("name").unwrap_or(""), CAM_TEXT)?,
                value: ctx.retain_text(parameter_value(*parameter), CAM_TEXT)?,
                unit: parameter
                    .attribute("expression")
                    .and_then(expression_unit)
                    .map(|text| ctx.retain_text(text, CAM_TEXT))
                    .transpose()?,
                kind: parameter
                    .attribute("type")
                    .or_else(|| parameter.attribute("kind"))
                    .map(|text| ctx.retain_text(text, CAM_TEXT))
                    .transpose()?,
                native_xml: ctx.retain_text(xml(*parameter), CAM_TEXT)?,
            })
        })
        .collect()
}

fn selections<'a>(
    ctx: &DecodeContext<'_>,
    index: &Index<'a>,
    node: XmlNode<'a>,
    losses: &mut Vec<LossNote>,
) -> Result<Vec<ManufacturingSelection>, CodecError> {
    let mut result = Vec::new();
    for child in index.local(node).iter().filter(|child| {
        matches!(
            child.tag_name().name(),
            "CadRef" | "CadChain" | "CadContours2D"
        )
    }) {
        if child
            .ancestors()
            .skip(1)
            .take_while(|parent| *parent != node)
            .any(|parent| {
                matches!(
                    parent.tag_name().name(),
                    "CadRef" | "CadChain" | "CadContours2D"
                )
            })
        {
            continue;
        }
        result.push(ManufacturingSelection {
            kind: ctx.retain_text(child.tag_name().name(), CAM_TEXT)?,
            native_xml: ctx.retain_text(xml(*child), CAM_TEXT)?,
        });
    }
    if !result.is_empty() {
        losses.push(F3dLossCode::CamSelectionUnresolved.note(format!(
            "{}: {} geometry selection(s) retain native XML references; topology resolution is pending",
            index.place(node),
            result.len()
        )));
    }
    Ok(result)
}

fn warn_conflicting_parameters(
    parameters: &[ManufacturingParameter],
    place: impl std::fmt::Display,
    losses: &mut Vec<LossNote>,
) {
    let mut first = BTreeMap::<&str, (&str, Option<&str>)>::new();
    let mut reported = BTreeSet::<&str>::new();
    for parameter in parameters {
        if parameter.name.is_empty() {
            continue;
        }
        let entry = (parameter.value.as_str(), parameter.unit.as_deref());
        match first.get(parameter.name.as_str()) {
            None => {
                first.insert(parameter.name.as_str(), entry);
            }
            Some(&seen) if seen != entry && reported.insert(parameter.name.as_str()) => {
                losses.push(F3dLossCode::CamParameterConflict.note(format!(
                    "{place}: parameter {:?} appears with conflicting values; the first entry is kept",
                    parameter.name
                )));
            }
            Some(_) => {}
        }
    }
}

fn value<'a>(parameters: &'a [ManufacturingParameter], name: &str) -> Option<&'a str> {
    parameters
        .iter()
        .find(|parameter| parameter.name == name)
        .map(|parameter| parameter.value.as_str())
}

fn stock(parameters: &[ManufacturingParameter]) -> ManufacturingStock {
    let stock: Vec<_> = parameters
        .iter()
        .filter(|parameter| parameter.name.starts_with("job_stock"))
        .cloned()
        .collect();
    ManufacturingStock {
        kind: value(parameters, "job_stockMode")
            .or_else(|| value(parameters, "job_stock_mode"))
            .or_else(|| value(parameters, "job_stock"))
            .map(str::to_owned),
        dimensions: stock
            .iter()
            .filter(|parameter| {
                let name = parameter.name.to_ascii_lowercase();
                ["size", "diameter", "height", "length", "width"]
                    .iter()
                    .any(|part| name.contains(*part))
                    && !name.contains("offset")
            })
            .cloned()
            .collect(),
        offsets: stock
            .iter()
            .filter(|parameter| parameter.name.to_ascii_lowercase().contains("offset"))
            .cloned()
            .collect(),
        parameters: stock,
    }
}

fn wcs(parameters: &[ManufacturingParameter]) -> ManufacturingWcs {
    ManufacturingWcs {
        orientation: parameters
            .iter()
            .filter(|parameter| parameter.name.starts_with("wcs_orientation_"))
            .cloned()
            .collect(),
        origin_mode: value(parameters, "wcs_origin_mode").map(str::to_owned),
        origin: parameters
            .iter()
            .filter(|parameter| {
                parameter.name.starts_with("wcs_origin_") && parameter.name != "wcs_origin_mode"
            })
            .cloned()
            .collect(),
        parameters: parameters
            .iter()
            .filter(|parameter| parameter.name.starts_with("wcs_"))
            .cloned()
            .collect(),
    }
}

fn record_name(node: XmlNode<'_>) -> Option<&str> {
    ["displayName", "name"]
        .into_iter()
        .filter_map(|attribute| node.attribute(attribute))
        .find(|text| !text.trim().is_empty())
}

/// The last of `definitions` before `start`, or the first after it.
fn nearest(definitions: Option<&Vec<(usize, NativeId)>>, start: usize) -> Option<NativeId> {
    let definitions = definitions?;
    let split = definitions.partition_point(|(at, _)| *at <= start);
    let nearest = definitions[..split].last().or(definitions.first())?;
    Some(nearest.1.clone())
}

fn family(strategy: &str) -> ManufacturingStrategy {
    match strategy {
        "face" => ManufacturingStrategy::Face,
        _ => ManufacturingStrategy::Other,
    }
}

fn object_setup<'a>(
    node: XmlNode<'a>,
    objects: &BTreeMap<&'a str, XmlNode<'a>>,
    setups: &BTreeMap<usize, NativeId>,
    memo: &mut HashMap<&'a str, Option<NativeId>>,
) -> Option<NativeId> {
    let mut visited = Vec::new();
    let mut found = None;
    let mut parent = node.attribute("parent");
    for _ in 0..objects.len() {
        let Some(key) = parent else { break };
        if let Some(known) = memo.get(key) {
            found.clone_from(known);
            break;
        }
        let Some(object) = objects.get(key) else {
            break;
        };
        visited.push(*objects.get_key_value(key).map(|(key, _)| key)?);
        if let Some(setup) = setups.get(&object.range().start) {
            found = Some(setup.clone());
            break;
        }
        parent = object.attribute("parent");
    }
    for key in visited {
        memo.insert(key, found.clone());
    }
    found
}

fn parse(
    ctx: &DecodeContext<'_>,
    view: View<'_>,
    place: Place<'_>,
    target: &mut Manufacturing,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    if u64_from_index(view.window().len()) > ctx.per_expand_allowance() {
        return Err(CodecError::NotImplemented(
            "CAM XML exceeds the per-expansion byte budget".into(),
        ));
    }
    let member = place.entry;
    let text = std::str::from_utf8(view.window())
        .map_err(|error| CodecError::malformed(format_args!("CAM XML encoding: {error}")))?;
    let document = ctx.parse_xml(text, "parse CAM XML")?;
    ctx.retain_bytes(
        u64_from_index(text.len())
            .checked_mul(4)
            .ok_or_else(|| CodecError::malformed("CAM retained-byte size overflow"))?,
        "retain CAM parameter projections",
    )?;
    ctx.charge_entities(
        u64_from_index(document.descendants().count()),
        "admit CAM XML elements",
    )?;
    if document.descendants().any(unrecognised_form) {
        losses.push(F3dLossCode::CamRecordFormUnread.note(format!(
            "CAM document {member:?}: records in section, operation, setup, or job elements are not forms the format states; they stay in the native XML"
        )));
    }
    if document.descendants().any(|node| record(node)) {
        losses.push(F3dLossCode::CamStructureAssumed.note(format!(
            "CAM document {member:?}: object nesting, strategy and tool attributes, and named parameter metadata use the source-definition reading; native XML retains all source fields"
        )));
    }
    let index = Index::new(ctx, document.tree(), member)?;
    let mut setups = BTreeMap::new();
    let mut memo = HashMap::new();
    let mut objects = BTreeMap::new();
    let mut repeated = BTreeSet::new();
    for node in document
        .descendants()
        .filter(|node| node.has_tag_name("object"))
    {
        if let Some(id) = node.attribute("id") {
            if objects.insert(id, node).is_some() {
                repeated.insert(id);
            }
        }
    }
    if !repeated.is_empty() {
        losses.push(F3dLossCode::CamObjectIdRepeated.note(format!(
            "CAM document {member:?}: object id(s) {} occur more than once; the last object of an id is taken as the parent that the id names",
            cadmpeg_core::text::NamedCount::of(&repeated)
        )));
    }
    let mut tool_ids = BTreeMap::<&str, Vec<(usize, NativeId)>>::new();
    let mut tool_numbers = BTreeMap::<String, Vec<(usize, NativeId)>>::new();
    for node in document.descendants().filter(|node| index.is_setup(*node)) {
        let parameters = parameters(ctx, &index, node, losses)?;
        warn_conflicting_parameters(&parameters, index.place(node), losses);
        let id = place.identity(node, "cam_setup")?;
        if parameters.iter().any(|parameter| parameter.name.is_empty()) {
            losses.push(F3dLossCode::CamSetupUnreadable.note(format!(
                "{}: the setup contains an unnamed parameter; its source XML is retained",
                index.place(node)
            )));
        }
        setups.insert(node.range().start, id.clone());
        target.setups.push(ManufacturingSetup {
            id,
            name: record_name(node)
                .map(|text| ctx.retain_text(text, CAM_TEXT))
                .transpose()?,
            stock: stock(&parameters),
            wcs: wcs(&parameters),
            model_refs: selections(ctx, &index, node, losses)?,
            parameters,
            source: place.source(ctx, node, &document)?,
        });
    }
    for node in document
        .descendants()
        .filter(|node| node.has_tag_name("tool"))
    {
        let parameters = tools::parameters(ctx, &index, node, losses)?;
        warn_conflicting_parameters(&parameters, index.place(node), losses);
        let id = place.identity(node, "cam_tool")?;
        if parameters.iter().any(|parameter| parameter.name.is_empty()) {
            losses.push(F3dLossCode::CamToolUnreadable.note(format!(
                "{}: the tool contains an unnamed parameter; its source XML is retained",
                index.place(node)
            )));
        }
        if let Some(key) = node.attribute("id") {
            let defined = tool_ids.entry(key).or_default();
            defined.push((node.range().start, id.clone()));
            if defined.len() > 1 {
                losses.push(F3dLossCode::CamToolReferenceLastAssumed.note(format!(
                    "{}: the tool id is repeated; an operation selects the last tool with this id before it, or the first after it",
                    index.place(node)
                )));
            }
        }
        let holder = node
            .children()
            .filter(|child| child.has_tag_name("holder"))
            .map(|child| self::parameters(ctx, &index, child, losses))
            .collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .flatten()
            .chain(
                parameters
                    .iter()
                    .filter(|parameter| {
                        parameter.name.starts_with("holder_")
                            || parameter.name.starts_with("holder.")
                    })
                    .cloned(),
            )
            .collect();
        let number = value(&parameters, "tool_number")
            .or_else(|| value(&parameters, "nc.number"))
            .or_else(|| node.attribute("number"))
            .map(str::to_owned);
        if let Some(number) = &number {
            tool_numbers
                .entry(number.clone())
                .or_default()
                .push((node.range().start, id.clone()));
        }
        target.tools.push(ManufacturingTool {
            id,
            number,
            tool_type: value(&parameters, "tool_type")
                .or_else(|| node.attribute("type"))
                .map(str::to_owned),
            vendor: value(&parameters, "tool_vendor").map(str::to_owned),
            product: value(&parameters, "tool_productId").map(str::to_owned),
            holder,
            parameters,
            source: place.source(ctx, node, &document)?,
        });
    }
    let mut orders = BTreeMap::<NativeId, u64>::new();
    for node in document
        .descendants()
        .filter(|node| index.is_operation(*node))
    {
        let setup = if let Some(setup) = index
            .setup_of(node)
            .and_then(|parent| setups.get(&parent.range().start))
            .cloned()
            .or_else(|| object_setup(node, &objects, &setups, &mut memo))
        {
            setup
        } else {
            losses.push(F3dLossCode::CamSetupAssumed.note(format!(
                "{}: the operation has no enclosing setup; a setup of the document is assumed",
                index.place(node)
            )));
            let root = document.root_element();
            if let Some(setup) = setups.get(&root.range().start) {
                setup.clone()
            } else {
                let id = place.identity(root, "cam_setup")?;
                let mut inferred_source = place.source(ctx, root, &document)?;
                inferred_source.exactness = cadmpeg_ir::Exactness::Inferred;
                target.setups.push(ManufacturingSetup {
                    id: id.clone(),
                    name: None,
                    stock: ManufacturingStock::default(),
                    wcs: ManufacturingWcs::default(),
                    model_refs: Vec::new(),
                    parameters: Vec::new(),
                    source: inferred_source,
                });
                setups.insert(root.range().start, id.clone());
                id
            }
        };
        let mut parameters = parameters(ctx, &index, node, losses)?;
        let frame = node
            .children()
            .find(|child| child.has_tag_name("toolpathToolView"));
        let path = node.children().find(|child| child.has_tag_name("toolpath"));
        for descriptor in frame.into_iter().chain(path) {
            parameters.extend(self::parameters(ctx, &index, descriptor, losses)?);
        }
        warn_conflicting_parameters(&parameters, index.place(node), losses);
        if parameters.iter().any(|parameter| parameter.name.is_empty()) {
            losses.push(F3dLossCode::CamOperationUnreadable.note(format!(
                "{}: the operation contains an unnamed parameter; its source XML is retained",
                index.place(node)
            )));
        }
        let strategy = ctx.retain_text(node.attribute("strategy").unwrap_or(""), CAM_TEXT)?;
        if family(&strategy) == ManufacturingStrategy::Other {
            losses.push(F3dLossCode::CamRecordFormUnread.note(format!(
                "{}: strategy {strategy:?} is not one the format states; the operation keeps its strategy name and source XML",
                index.place(node)
            )));
        }
        let valid = path
            .and_then(|path| path.attribute("valid"))
            .or_else(|| node.attribute("valid"));
        let computed_path_valid = match valid {
            Some("true" | "1") => Some(true),
            Some("false" | "0") => Some(false),
            None => None,
            Some(_) => {
                losses.push(F3dLossCode::CamOperationUnreadable.note(format!(
                    "{}: the operation has an unreadable computed-path validity flag",
                    index.place(node)
                )));
                None
            }
        };
        let tool_key = node.attribute("toolId").filter(|key| !key.is_empty());
        let start = node.range().start;
        let mut tool = tool_key.and_then(|key| nearest(tool_ids.get(key), start));
        if tool_key.is_none() {
            if let Some(number) = value(&parameters, "tool_number") {
                tool = nearest(tool_numbers.get(number), start);
                if tool.is_some() {
                    losses.push(F3dLossCode::CamToolNumberReferenceAssumed.note(format!(
                        "{}: tool number {number:?} selects the nearest preceding tool definition, or the first following definition",
                        index.place(node)
                    )));
                } else {
                    losses.push(F3dLossCode::CamToolUnreadable.note(format!(
                        "{}: tool number {number:?} names no tool",
                        index.place(node)
                    )));
                }
            }
        }
        if tool_key.is_some() && tool.is_none() {
            losses.push(F3dLossCode::CamToolUnreadable.note(format!(
                "{}: the tool id of the operation names no tool",
                index.place(node)
            )));
        }
        let mut geometry = selections(ctx, &index, node, losses)?;
        for descriptor in frame.into_iter().chain(path) {
            geometry.extend(selections(ctx, &index, descriptor, losses)?);
        }
        let order = orders.entry(setup.clone()).or_default();
        target.operations.push(ManufacturingOperation {
            id: place.identity(node, "cam_operation")?,
            setup,
            order: *order,
            name: record_name(node)
                .map(|text| ctx.retain_text(text, CAM_TEXT))
                .transpose()?,
            family: family(&strategy),
            strategy,
            tool,
            parameters,
            geometry,
            computed_path_present: path.is_some() || frame.is_some(),
            computed_path_valid,
            source: place.source(ctx, node, &document)?,
        });
        *order = order
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("CAM operation order overflow"))?;
    }
    Ok(())
}

pub(crate) const MEMBER_SCOPE: &str = "f3d:cam/";

#[cfg(test)]
mod tests;
