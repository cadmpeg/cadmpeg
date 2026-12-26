// SPDX-License-Identifier: Apache-2.0
//! Mesh files as tessellations of a root definition.

use std::collections::BTreeMap;

use cadmpeg_core::container::{ContainerRole, EntryStorage, VerbatimLabel};
use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::dialect::{DialectLayers, DialectMatch};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::{CodecError, ContainerEntry};
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::document::{CadIr, SourceMeta};
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::products::ExternalDocument;
use cadmpeg_ir::report::decode::DecodeTransfer;
use cadmpeg_ir::tessellation::{Meshed, Tessellation, TessellationId, TessellationMesh};
use cadmpeg_ir::{ContainerKind, ContainerSummary, SourceFidelity};

use crate::dialect::{MeshFormat, RecordKind};
use crate::read;

pub(crate) fn inspect(
    format: MeshFormat,
    ctx: &DecodeContext<'_>,
    root: View<'_>,
) -> Result<ContainerSummary, CodecError> {
    let file = read::read(format, ctx, root)?;
    let entries = file
        .meshes
        .iter()
        .enumerate()
        .map(|(at, mesh)| ContainerEntry {
            name: mesh.name.clone().unwrap_or_else(|| format!("mesh {at}")),
            role: ContainerRole::Tessellation,
            storage: EntryStorage::payload_only(VerbatimLabel::None, 0),
            attributes: BTreeMap::from([
                ("vertices".to_owned(), mesh.positions.len().to_string()),
                ("triangles".to_owned(), mesh.triangles.len().to_string()),
            ]),
        })
        .collect();
    Ok(ContainerSummary::classified(
        DialectLayers::of(DialectMatch::admitted(file.dialect)),
        ContainerKind::Stream,
        entries,
        file.losses,
        Vec::new(),
    ))
}

pub(crate) fn decode(
    format: MeshFormat,
    ctx: &DecodeContext<'_>,
    root: View<'_>,
) -> Result<Decoded, CodecError> {
    let file = read::read(format, ctx, root)?;
    let mut ir = CadIr::decoded(SourceMeta::classified(
        DialectLayers::of(DialectMatch::admitted(file.dialect)),
        BTreeMap::new(),
    ));
    let definition = ir
        .state_root_definition(
            ctx,
            ProductDefinitionId::compose(
                &format.namespace(RecordKind::Definition),
                cadmpeg_ir::identity_key!("root"),
            ),
            ExternalDocument::default(),
        )?
        .map(|definition| definition.id.clone());
    let mut transferred = false;
    if let Some(definition) = definition {
        let namespace = format.namespace(RecordKind::Mesh);
        ctx.charge_entities(u64_from_index(file.meshes.len()), "mesh")?;
        for (at, mesh) in file.meshes.into_iter().enumerate() {
            let rows = TessellationMesh::from_list_lanes(mesh.positions, mesh.triangles, None)
                .map_err(CodecError::malformed)?;
            let tessellation =
                Tessellation::new(TessellationId::compose(&namespace, at), rows, Vec::new())
                    .map_err(CodecError::malformed)?;
            ir.model
                .tessellations
                .push(tessellation.with_of(Meshed::Definition {
                    definition: definition.clone(),
                    name: mesh.name.and_then(NonBlankString::new),
                    color: None,
                    visible: None,
                }));
            transferred = true;
        }
    }
    let mut body = DecodeBody::new(DecodeTransfer::at(ctx.depth(), transferred));
    body.losses = file.losses;
    Ok(Decoded {
        ir,
        body,
        source_fidelity: SourceFidelity::for_root(root),
    })
}
