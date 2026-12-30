// SPDX-License-Identifier: Apache-2.0
//! The identity and the element counts of an MJCF model.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_core::container::{ContainerEntry, ContainerRole, EntryStorage, VerbatimLabel};
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{Confidence, DecodeBody, Decoded};
use cadmpeg_ir::report::decode::DecodeTransfer;
use cadmpeg_ir::{CadIr, ContainerKind, ContainerSummary, SourceFidelity, SourceMeta};

use crate::dialect;
use crate::loss::MjcfLossCode;

const ROOT: &str = "mujoco";

/// The elements that the summary of a model counts.
const COUNTED: [&str; 5] = ["body", "joint", "geom", "mesh", "actuator"];

/// Whether the first element of `bytes` is the root of an MJCF model.
pub(crate) fn detect(bytes: &[u8]) -> Confidence {
    let mut rest = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    loop {
        rest = rest.trim_ascii_start();
        let end: &[u8] = if rest.starts_with(b"<?") {
            b"?>"
        } else if rest.starts_with(b"<!--") {
            b"-->"
        } else {
            break;
        };
        let Some(at) = rest.windows(end.len()).position(|window| window == end) else {
            return Confidence::No;
        };
        rest = rest
            .get(at..)
            .and_then(|rest| rest.strip_prefix(end))
            .unwrap_or_default();
    }
    let name = rest
        .strip_prefix(b"<")
        .and_then(|rest| rest.strip_prefix(ROOT.as_bytes()));
    match name.and_then(<[u8]>::first) {
        Some(next) if next.is_ascii_whitespace() || matches!(next, b'>' | b'/') => Confidence::High,
        _ => Confidence::No,
    }
}

/// The name of a model and the counts of its elements.
type Attributes = BTreeMap<NonBlankString, String>;

fn read(ctx: &DecodeContext<'_>, root: View<'_>) -> Result<Attributes, CodecError> {
    if detect(root.window()) == Confidence::No {
        return Err(CodecError::WrongFormat(
            "input is not an MJCF model: its root element is not <mujoco>".to_owned(),
        ));
    }
    let text = std::str::from_utf8(root.window())
        .map_err(|_| CodecError::malformed("the MJCF model is not UTF-8"))?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let document = ctx.parse_xml(text, "MJCF model")?;
    let mut attributes = Attributes::new();
    if let Some(name) = document.root_element().attribute("model") {
        attributes.insert(cadmpeg_core::nonblank_const!("mjcf.model"), name.to_owned());
    }
    for counted in COUNTED {
        let elements = document
            .descendants()
            .filter(|node| node.has_tag_name(counted));
        if let Some(key) = NonBlankString::new(format!("mjcf.{counted}_elements")) {
            attributes.insert(key, elements.count().to_string());
        }
    }
    Ok(attributes)
}

fn pending() -> cadmpeg_ir::report::loss::LossNote {
    MjcfLossCode::ModelDecodePending
        .note("the bodies, joints, and geometry of the MJCF model are not read")
}

pub(crate) fn inspect(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
) -> Result<ContainerSummary, CodecError> {
    let attributes = read(ctx, root)?.into_iter();
    let entry = ContainerEntry {
        name: ROOT.to_owned(),
        role: ContainerRole::Document,
        storage: EntryStorage::unreported(VerbatimLabel::None),
        attributes: attributes
            .map(|(key, value)| (key.to_string(), value))
            .collect(),
    };
    Ok(ContainerSummary::new(
        dialect::layers(),
        ContainerKind::Flat,
        vec![entry],
        vec![pending()],
        Vec::new(),
    ))
}

pub(crate) fn decode(ctx: &DecodeContext<'_>, root: View<'_>) -> Result<Decoded, CodecError> {
    let attributes = read(ctx, root)?;
    let mut ir = CadIr::empty();
    ir.source = Some(SourceMeta::classified(dialect::layers(), attributes));
    let mut body = DecodeBody::new(DecodeTransfer::at(ctx.depth(), false));
    if !ctx.container_only() {
        body.losses.push(pending());
    }
    Ok(Decoded {
        ir,
        source_fidelity: SourceFidelity::for_root(root),
        body,
    })
}
