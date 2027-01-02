// SPDX-License-Identifier: Apache-2.0
//! The layer of a decode: the root view, or the root layer of a package.

#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use cadmpeg_core::decode::{u64_from_index, ArenaClass, DecodeContext, View};
use cadmpeg_core::dialect::DialectLayers;
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::{Cause, DecodeParts, GivenUpPart, Part};
use cadmpeg_ir::StreamName;

use crate::detect::Header;
use crate::loss::UsdLossCode;
use crate::text::syntax::Layer;

pub(crate) struct Source<'a> {
    pub(crate) header: Header,
    pub(crate) layers: DialectLayers,
    pub(crate) losses: Vec<LossNote>,
    pub(crate) layer: View<'a>,
    pub(crate) package: Option<super::Package<'a>>,
    /// The rest of the text layer after a syntax error.
    pub(crate) given_up: Option<GivenUpPart>,
}

fn layer_header(bytes: &[u8]) -> Result<Header, CodecError> {
    crate::detect::header(bytes)
        .ok_or_else(|| CodecError::WrongFormat("no OpenUSD layer header".to_owned()))
}

pub(crate) fn source<'a>(
    ctx: &DecodeContext<'a>,
    root: View<'a>,
    asset: Option<&str>,
) -> Result<Source<'a>, CodecError> {
    if super::is_archive(root.window()) {
        let package = super::open(ctx, root)?;
        let header = layer_header(package.root.window())?;
        let (matched, loss) = crate::dialect::classify(&header)?;
        let layers = DialectLayers::of(crate::dialect::package(&package.root_name))
            .with(matched.with_instance(package.root_name.clone()))?;
        let recovered = package.snapshot.recovery_note().map(|note| {
            let named = asset.map_or_else(String::new, |asset| format!("{asset}: "));
            UsdLossCode::ContainerDirectoryRecovered.note(format!("{named}{note}"))
        });
        return Ok(Source {
            header,
            layers,
            losses: recovered.into_iter().chain(loss).collect(),
            layer: package.root,
            package: Some(package),
            given_up: None,
        });
    }
    let header = layer_header(root.window())?;
    let (matched, loss) = crate::dialect::classify(&header)?;
    Ok(Source {
        header,
        layers: DialectLayers::of(matched),
        losses: loss.into_iter().collect(),
        layer: root,
        package: None,
        given_up: None,
    })
}

/// Reads the layer of `source`, which `stream` names in the inputs of the
/// decode when it is not the root file.
pub(crate) fn parse<'a>(
    ctx: &DecodeContext<'a>,
    source: &mut Source<'a>,
    stream: Option<String>,
) -> Result<Layer, CodecError> {
    match source.header {
        Header::Text { .. } => {
            let bytes = source.layer.window();
            let (layer, cut) = crate::text::grammar::read_layer(ctx, bytes)?;
            if let Some(cut) = cut {
                let rest = bytes.get(cut.offset..).unwrap_or_default();
                let offset = u64_from_index(cut.offset);
                let holds = [ArenaClass::Model, ArenaClass::Design];
                let mut part = Part::at("usd", "usda-layer-rest", offset, rest, holds);
                let stream = match (stream, &source.package) {
                    (Some(file), Some(package)) => Some(format!("{file}[{}]", package.root_name)),
                    (None, Some(package)) => Some(package.root_name.clone()),
                    (stream, None) => stream,
                };
                if let Some(stream) = stream.and_then(|name| StreamName::try_from(name).ok()) {
                    part = part.in_stream(stream);
                }
                source.given_up = Some(ctx.give_up_part(part, Cause::Unreadable, cut.error)?);
            }
            Ok(layer)
        }
        Header::Binary { .. } => {
            let (layer, unread) = crate::usdc::read(ctx, source.layer)?;
            if !unread.is_empty() {
                source
                    .losses
                    .push(UsdLossCode::CrateValueNotRead.note(format!(
                        "USDC values were not read: {}",
                        unread.into_iter().collect::<Vec<_>>().join(", ")
                    )));
            }
            Ok(layer)
        }
    }
}
