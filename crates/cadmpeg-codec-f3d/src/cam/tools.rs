// SPDX-License-Identifier: Apache-2.0

use super::{xml, Index, XmlNode, CAM_TEXT};
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::records::cam::ManufacturingParameter;

const ATTRIBUTE_ELEMENTS: [&str; 4] = ["nc", "body", "motion", "holder"];

fn start_tag(node: XmlNode<'_>) -> &str {
    let text = xml(node);
    let mut quote = None;
    for (offset, byte) in text.bytes().enumerate() {
        match (quote, byte) {
            (None, b'"' | b'\'') => quote = Some(byte),
            (Some(open), close) if open == close => quote = None,
            (None, b'>') => return &text[..=offset],
            _ => {}
        }
    }
    text
}

pub(super) fn parameters<'a>(
    ctx: &DecodeContext<'_>,
    index: &Index<'a>,
    node: XmlNode<'a>,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<Vec<ManufacturingParameter>, CodecError> {
    let mut parameters = super::parameters(ctx, index, node, losses)?;
    let local = index.local(node);
    let documented = local
        .iter()
        .copied()
        .filter(|child| ATTRIBUTE_ELEMENTS.contains(&child.tag_name().name()));
    for child in std::iter::once(node).chain(documented) {
        for attribute in child.attributes() {
            parameters.push(ManufacturingParameter {
                name: ctx.retain_text(
                    &format!("{}.{}", child.tag_name().name(), attribute.name()),
                    CAM_TEXT,
                )?,
                value: ctx.retain_text(attribute.value(), CAM_TEXT)?,
                unit: None,
                kind: None,
                native_xml: ctx.retain_text(start_tag(child), CAM_TEXT)?,
            });
        }
    }
    Ok(parameters)
}
