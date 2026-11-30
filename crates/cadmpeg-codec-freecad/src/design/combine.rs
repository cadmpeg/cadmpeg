// SPDX-License-Identifier: Apache-2.0
//! Booleans, compounds, and the shape copies as their properties store them.
//!
//! `arena` is the feature-arena copy. The design statement matches the record.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::features::operation_settings::{BooleanKind, CombineDestination};
use cadmpeg_ir::features::selections::BodySelection;
use cadmpeg_ir::features::{CombineOperands, FeatureOperation};

use super::operand::{Links, ReadSelection};
use super::PropertyRecord;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ReadCombineOp {
    Join,
    Cut,
    Intersect,
}

/// The operands of a boolean.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum ReadOperands {
    TargetTools {
        target: ReadSelection,
        tools: ReadSelection,
    },
    /// The `Shapes` of a fusion or a common of several objects, at least two.
    Peers(ReadSelection),
}

/// One boolean of objects.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ReadCombine {
    pub(super) op: ReadCombineOp,
    pub(super) operands: ReadOperands,
    /// A `PartDesign` boolean consumes its tools. A Part boolean leaves them.
    pub(super) keeps_tools: bool,
}

impl ReadCombine {
    /// The feature-arena copy. `None` where the arena refuses the operands.
    pub(super) fn arena(&self) -> Option<FeatureOperation> {
        let (target, tools) = match &self.operands {
            ReadOperands::TargetTools { target, tools } => {
                (target.property.clone(), tools.property.clone())
            }
            ReadOperands::Peers(shapes) => (
                format!("{}:link:0", shapes.property),
                format!("{}:links:1..{}", shapes.property, shapes.links.len()),
            ),
        };
        Some(FeatureOperation::Combine {
            operands: CombineOperands::new(
                BodySelection::Native(target),
                BodySelection::Native(tools),
            )
            .ok()?,
            op: match self.op {
                ReadCombineOp::Join => BooleanKind::Join,
                ReadCombineOp::Cut => BooleanKind::Cut,
                ReadCombineOp::Intersect => BooleanKind::Intersect,
            },
            keep_tools: false,
            destination: CombineDestination::default(),
        })
    }
}

pub(super) fn read(
    ctx: &DecodeContext<'_>,
    kind: &str,
    properties: &[&PropertyRecord],
    links: &Links<'_>,
) -> Result<Option<ReadCombine>, CodecError> {
    let op = if kind == "PartDesign::Boolean" {
        match required!(super::enumeration_selector(ctx, properties, "Type", 0)?) {
            0 => ReadCombineOp::Join,
            1 => ReadCombineOp::Cut,
            2 => ReadCombineOp::Intersect,
            _ => return Ok(None),
        }
    } else if kind.ends_with("Cut") {
        ReadCombineOp::Cut
    } else if kind.ends_with("Common") {
        ReadCombineOp::Intersect
    } else {
        ReadCombineOp::Join
    };
    let operand = |name: &str| {
        super::singular_operand(properties, name).map(|property| links.selection(property))
    };
    let operands = if kind == "PartDesign::Boolean" {
        let group = required!(super::property(properties, "Group"));
        if group.links().is_empty() {
            return Ok(None);
        }
        let mut tools = links.selection(group);
        let target = if super::property(properties, "BaseFeature").is_some_and(|property| {
            property
                .links()
                .iter()
                .any(|link| super::nonempty_link(link.as_ref()))
        }) {
            required!(operand("BaseFeature"))
        } else {
            let last = required!(tools.links.pop());
            let index = tools.links.len();
            tools.property = format!("{}:links:0..{index}", group.id);
            ReadSelection {
                property: format!("{}:link:{index}", group.id),
                links: vec![last],
            }
        };
        ReadOperands::TargetTools { target, tools }
    } else if super::property(properties, "Base").is_some()
        || super::property(properties, "Tool").is_some()
    {
        ReadOperands::TargetTools {
            target: required!(operand("Base")),
            tools: required!(operand("Tool")),
        }
    } else {
        let shapes = required!(super::property(properties, "Shapes"));
        if shapes.links().len() < 2 {
            return Ok(None);
        }
        ReadOperands::Peers(links.selection(shapes))
    };
    Ok(Some(ReadCombine {
        op,
        operands,
        keeps_tools: kind.starts_with("Part::"),
    }))
}

/// A `Part::Compound`: its `Links`, at least one.
pub(super) fn read_compound(
    properties: &[&PropertyRecord],
    links: &Links<'_>,
) -> Option<ReadSelection> {
    let members = super::property(properties, "Links")?;
    (!members.links().is_empty()).then(|| links.selection(members))
}

/// The one `Source` of a `Part::Refine` or a `Part::Reverse`.
pub(super) fn read_source(
    properties: &[&PropertyRecord],
    links: &Links<'_>,
) -> Option<ReadSelection> {
    let source = super::property(properties, "Source")?;
    (source.links().len() == 1).then(|| links.selection(source))
}
