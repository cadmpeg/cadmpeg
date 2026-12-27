// SPDX-License-Identifier: Apache-2.0
//! `Autodesk Alias` `.wire` document decode.

use std::collections::BTreeMap;

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::provenance::SourceMeta;
use cadmpeg_ir::report::decode::DecodeTransfer;
use cadmpeg_ir::{CadIr, SourceFidelity};

use crate::container;
use crate::dialect;
use crate::loss::WireLossCode;

pub(crate) fn decode(ctx: &DecodeContext<'_>, root: View<'_>) -> Result<Decoded, CodecError> {
    let opened = container::open(ctx, root)?;
    let header = &opened.header;
    let mut losses = opened.losses;
    let mut attributes: BTreeMap<NonBlankString, String> = BTreeMap::new();
    let declared = container::declared_entries(header);

    attributes.insert(
        cadmpeg_core::nonblank_const!("wire.product"),
        header.dialect.product().label().to_owned(),
    );
    attributes.insert(
        cadmpeg_core::nonblank_const!("wire.version"),
        header.version_text.clone(),
    );
    if let Some(puid) = header.dialect.pronom_puid() {
        attributes.insert(
            cadmpeg_core::nonblank_const!("wire.pronom_puid"),
            puid.to_owned(),
        );
    }
    attributes.insert(
        cadmpeg_core::nonblank_const!("wire.header_prefix_hex"),
        container::format_prefix_hex(&header.prefix),
    );
    attributes.insert(
        cadmpeg_core::nonblank_const!("wire.header_len"),
        header.header_len.to_string(),
    );
    attributes.insert(
        cadmpeg_core::nonblank_const!("wire.body_bytes"),
        header.body_bytes.to_string(),
    );

    if !ctx.container_only() {
        losses.push(WireLossCode::HeaderPrefixPending.note(
            "12-byte leading header prefix (0x00..0x0C) layout and endianness semantics are unverified",
        ));
        losses.push(WireLossCode::MetadataPending.note(
            "document metadata, units, and embedded preview thumbnail layout are unverified",
        ));
        if header.body_bytes > 0 {
            losses.push(WireLossCode::BodyPending.note(format!(
                "{} trailing body byte(s) present; chunk framing, compression, DAG hierarchy, and NURBS geometry decoding are pending",
                header.body_bytes
            )));
        }
    }

    let mut ir = CadIr::empty();
    ir.source = Some(SourceMeta::classified(
        dialect::layers(header.dialect, declared),
        attributes,
    ));
    let source_fidelity = SourceFidelity::for_root(root);
    let mut body = DecodeBody::new(DecodeTransfer::at(ctx.depth(), false));
    body.losses = losses;
    Ok(Decoded {
        ir,
        body,
        source_fidelity,
    })
}
