// SPDX-License-Identifier: Apache-2.0
//! Layer decode: classification, parsing, and the neutral model.

#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::BTreeMap;

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::text::insert_attribute_text;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::decode::DecodeTransfer;
use cadmpeg_ir::unknown::part::GivenUpPart;
use cadmpeg_ir::SourceFidelity;
use cadmpeg_ir::SourceMeta;

use crate::loss::UsdLossCode;

const ATTRIBUTE_METERS_PER_UNIT: &str = "meters_per_unit";
const ATTRIBUTE_DEFAULT_PRIM: &str = "default_prim";

pub(crate) fn decode<'a>(ctx: &DecodeContext<'a>, root: View<'a>) -> Result<Decoded, CodecError> {
    let mut source = crate::usdz::source::source(ctx, root, None)?;
    let layer = crate::usdz::source::parse(ctx, &mut source, None)?;
    let metrics = crate::model::metrics(&layer);
    let mut attributes = BTreeMap::from([(
        cadmpeg_core::nonblank_const!(ATTRIBUTE_METERS_PER_UNIT),
        metrics.meters_per_unit.to_string(),
    )]);
    let controls_omitted = metrics.default_prim.as_ref().is_some_and(|default_prim| {
        insert_attribute_text(
            &mut attributes,
            cadmpeg_core::nonblank_const!(ATTRIBUTE_DEFAULT_PRIM),
            default_prim,
        )
    });
    let mut ir = CadIr::decoded(SourceMeta::classified(source.layers, attributes));
    ir.up_axis = Some(metrics.up_axis);
    let mut body = {
        let mut body = DecodeBody::new(DecodeTransfer::at(ctx.depth(), false));
        body.losses = source.losses;
        if controls_omitted {
            body.losses
                .push(UsdLossCode::HeaderControlsOmitted.note(format!(
                    "source attribute {ATTRIBUTE_DEFAULT_PRIM} contained control characters that \
                 were omitted"
                )));
        }
        body
    };
    let mut given_up: Vec<GivenUpPart> = source.given_up.into_iter().collect();
    if !ctx.container_only() {
        let mut layers = crate::layers::load(ctx, layer, source.package.take())?;
        crate::model::build(ctx, &layers, &metrics, &mut ir, &mut body)?;
        body.transfer = DecodeTransfer::at(ctx.depth(), ir.has_transferred_geometry());
        given_up.append(&mut layers.given_up);
    }
    let mut source_fidelity = SourceFidelity::for_root(root);
    GivenUpPart::commit_all(
        given_up,
        ctx,
        &mut ir,
        &mut source_fidelity,
        &mut body.losses,
    )?;
    Ok(Decoded {
        ir,
        body,
        source_fidelity,
    })
}
