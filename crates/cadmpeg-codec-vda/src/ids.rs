// SPDX-License-Identifier: Apache-2.0
//! Deterministic CADIR identity minters for `VDA-FS` records.

use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::{
    BodyId, CoedgeId, CurveId, EdgeId, FaceId, Identity, LayerId, LoopId, PcurveId, PointCloudId,
    PointId, ProductDefinitionId, RegionId, ShellId, SurfaceId, VertexId,
};
use cadmpeg_ir::SourceObjectAssociation;

fn identity(
    kind: &'static str,
    ordinal: usize,
    suffix: &'static str,
) -> Result<Identity, CodecError> {
    let text = if suffix.is_empty() {
        format!("vda:model:{kind}#{ordinal}")
    } else {
        format!("vda:model:{kind}#{ordinal}-{suffix}")
    };
    Identity::try_from(text).map_err(CodecError::malformed)
}

pub(crate) fn root_product() -> Result<ProductDefinitionId, CodecError> {
    ProductDefinitionId::mint("vda:model:product#root").map_err(CodecError::malformed)
}

pub(crate) fn body(ordinal: usize, suffix: &'static str) -> Result<BodyId, CodecError> {
    identity("body", ordinal, suffix).map(BodyId::from)
}

pub(crate) fn region(ordinal: usize, suffix: &'static str) -> Result<RegionId, CodecError> {
    identity("region", ordinal, suffix).map(RegionId::from)
}

pub(crate) fn shell(ordinal: usize, suffix: &'static str) -> Result<ShellId, CodecError> {
    identity("shell", ordinal, suffix).map(ShellId::from)
}

pub(crate) fn face(ordinal: usize, suffix: &'static str) -> Result<FaceId, CodecError> {
    identity("face", ordinal, suffix).map(FaceId::from)
}

pub(crate) fn loop_id(ordinal: usize, suffix: &'static str) -> Result<LoopId, CodecError> {
    identity("loop", ordinal, suffix).map(LoopId::from)
}

pub(crate) fn coedge(ordinal: usize, suffix: &'static str) -> Result<CoedgeId, CodecError> {
    identity("coedge", ordinal, suffix).map(CoedgeId::from)
}

pub(crate) fn pcurve(ordinal: usize, suffix: &'static str) -> Result<PcurveId, CodecError> {
    identity("pcurve", ordinal, suffix).map(PcurveId::from)
}

pub(crate) fn surface(ordinal: usize, suffix: &'static str) -> Result<SurfaceId, CodecError> {
    identity("surface", ordinal, suffix).map(SurfaceId::from)
}

pub(crate) fn curve(ordinal: usize, suffix: &'static str) -> Result<CurveId, CodecError> {
    identity("curve", ordinal, suffix).map(CurveId::from)
}

pub(crate) fn edge(ordinal: usize, suffix: &'static str) -> Result<EdgeId, CodecError> {
    identity("edge", ordinal, suffix).map(EdgeId::from)
}

pub(crate) fn vertex(ordinal: usize, suffix: &'static str) -> Result<VertexId, CodecError> {
    identity("vertex", ordinal, suffix).map(VertexId::from)
}

pub(crate) fn point(ordinal: usize, suffix: &'static str) -> Result<PointId, CodecError> {
    identity("point", ordinal, suffix).map(PointId::from)
}

pub(crate) fn point_cloud(ordinal: usize) -> Result<PointCloudId, CodecError> {
    identity("point-cloud", ordinal, "").map(PointCloudId::from)
}

pub(crate) fn layer(ordinal: usize) -> Result<LayerId, CodecError> {
    identity("layer", ordinal, "").map(LayerId::from)
}

/// The source object of a carrier that stands alone.
pub(crate) fn standalone_object(
    ordinal: usize,
    name: &str,
) -> Result<SourceObjectAssociation, CodecError> {
    Ok(SourceObjectAssociation {
        geometry_role: Some(cadmpeg_ir::SourceGeometryRole::Independent),
        ..source_object(ordinal, name)?
    })
}

pub(crate) fn source_object(
    ordinal: usize,
    name: &str,
) -> Result<SourceObjectAssociation, CodecError> {
    let sanitized: String = name
        .chars()
        .filter(|ch| ch.is_ascii_graphic() && !ch.is_whitespace())
        .take(64)
        .collect();
    let label = if sanitized.is_empty() {
        format!("vda-entity-{ordinal}")
    } else {
        format!("{sanitized}#{ordinal}")
    };
    let object_id = NonBlankString::new(label)
        .ok_or_else(|| CodecError::malformed("VDA source object id must not be blank"))?;
    Ok(SourceObjectAssociation::new(
        cadmpeg_ir::codec_id!("vda"),
        object_id,
    ))
}
