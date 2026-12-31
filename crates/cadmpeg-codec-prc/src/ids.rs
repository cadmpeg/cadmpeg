// SPDX-License-Identifier: Apache-2.0
//! Deterministic CADIR identities for PRC entities so cross-section lowering
//! shares identical keys before every target record is emitted.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::CodecError;
use cadmpeg_ir::assets::AssetId;
use cadmpeg_ir::ids::{
    AppearanceBindingId, AppearanceId, BodyId, CoedgeId, CurveId, EdgeId, FaceId, LayerId, LoopId,
    OccurrenceId, PcurveId, PmiId, PointCloudId, ProductDefinitionId, RegionId, SavedViewId,
    ShellId, SurfaceId, TessellationId, VertexId,
};

fn fmt_path(ri_path: &[usize]) -> String {
    let mut out = String::new();
    for (i, seg) in ri_path.iter().enumerate() {
        if i > 0 {
            out.push('.');
        }
        out.push_str(&seg.to_string());
    }
    if out.is_empty() {
        out.push('0');
    }
    out
}

fn id_err<E: std::fmt::Display>(kind: &str, err: E) -> CodecError {
    CodecError::malformed(format_args!("prc {kind} id: {err}"))
}

/// Synthetic model-file root product definition identity.
pub(crate) fn product_def_model_root_id(stream: usize) -> Result<ProductDefinitionId, CodecError> {
    ProductDefinitionId::mint(format!("prc:model:product-definition#s{stream}-root"))
        .map_err(|e| id_err("root product-definition", e))
}

/// Product definition identity for one `PRC_TYPE_ASM_PartDefinition` (`311`).
pub(crate) fn product_def_part_id(
    stream: usize,
    fs: usize,
    part_idx: usize,
) -> Result<ProductDefinitionId, CodecError> {
    ProductDefinitionId::mint(format!(
        "prc:model:product-definition#s{stream}-f{fs}-p{part_idx}"
    ))
    .map_err(|e| id_err("part product-definition", e))
}

/// Product definition identity backed by one `PRC_TYPE_ASM_ProductOccurrence` (`310`).
pub(crate) fn product_def_occ_id(
    stream: usize,
    fs: usize,
    occ_idx: usize,
) -> Result<ProductDefinitionId, CodecError> {
    ProductDefinitionId::mint(format!(
        "prc:model:product-definition#s{stream}-f{fs}-o{occ_idx}"
    ))
    .map_err(|e| id_err("occurrence product-definition", e))
}

/// Occurrence identity for a root entry in `ModelFileData`.
pub(crate) fn root_occurrence_id(
    stream: usize,
    slot: usize,
    fs: usize,
    root_occ_idx: usize,
) -> Result<OccurrenceId, CodecError> {
    OccurrenceId::mint(format!(
        "prc:model:occurrence#s{stream}-root-{slot}-f{fs}-o{root_occ_idx}"
    ))
    .map_err(|e| id_err("root occurrence", e))
}

/// Occurrence identity for a child occurrence placed inside `parent_occ`.
pub(crate) fn child_occurrence_id(
    stream: usize,
    fs: usize,
    parent_occ: usize,
    slot: usize,
    child_occ: usize,
) -> Result<OccurrenceId, CodecError> {
    OccurrenceId::mint(format!(
        "prc:model:occurrence#s{stream}-f{fs}-o{parent_occ}-{slot}-o{child_occ}"
    ))
    .map_err(|e| id_err("child occurrence", e))
}

/// Exact topology body identity inside a topological context.
pub(crate) fn body_id(
    stream: usize,
    fs: usize,
    ctx_idx: usize,
    body_idx: usize,
) -> Result<BodyId, CodecError> {
    BodyId::mint(format!(
        "prc:model:body#s{stream}-f{fs}-c{ctx_idx}-b{body_idx}"
    ))
    .map_err(|e| id_err("body", e))
}

/// Region (connex) identity inside an exact body.
pub(crate) fn region_id(
    stream: usize,
    fs: usize,
    ctx_idx: usize,
    body_idx: usize,
    connex_idx: usize,
) -> Result<RegionId, CodecError> {
    RegionId::mint(format!(
        "prc:model:region#s{stream}-f{fs}-c{ctx_idx}-b{body_idx}-{connex_idx}"
    ))
    .map_err(|e| id_err("region", e))
}

/// Shell identity inside an exact body.
pub(crate) fn shell_id(
    stream: usize,
    fs: usize,
    ctx_idx: usize,
    body_idx: usize,
    shell_idx: usize,
) -> Result<ShellId, CodecError> {
    ShellId::mint(format!(
        "prc:model:shell#s{stream}-f{fs}-c{ctx_idx}-b{body_idx}-{shell_idx}"
    ))
    .map_err(|e| id_err("shell", e))
}

/// Face identity inside an exact body.
pub(crate) fn face_id(
    stream: usize,
    fs: usize,
    ctx_idx: usize,
    body_idx: usize,
    face_idx: usize,
) -> Result<FaceId, CodecError> {
    FaceId::mint(format!(
        "prc:model:face#s{stream}-f{fs}-c{ctx_idx}-b{body_idx}-{face_idx}"
    ))
    .map_err(|e| id_err("face", e))
}

/// Loop identity inside an exact body.
pub(crate) fn loop_id(
    stream: usize,
    fs: usize,
    ctx_idx: usize,
    body_idx: usize,
    loop_idx: usize,
) -> Result<LoopId, CodecError> {
    LoopId::mint(format!(
        "prc:model:loop#s{stream}-f{fs}-c{ctx_idx}-b{body_idx}-{loop_idx}"
    ))
    .map_err(|e| id_err("loop", e))
}

/// Coedge identity inside an exact body.
pub(crate) fn coedge_id(
    stream: usize,
    fs: usize,
    ctx_idx: usize,
    body_idx: usize,
    coedge_idx: usize,
) -> Result<CoedgeId, CodecError> {
    CoedgeId::mint(format!(
        "prc:model:coedge#s{stream}-f{fs}-c{ctx_idx}-b{body_idx}-{coedge_idx}"
    ))
    .map_err(|e| id_err("coedge", e))
}

/// Edge identity inside an exact body.
pub(crate) fn edge_id(
    stream: usize,
    fs: usize,
    ctx_idx: usize,
    body_idx: usize,
    edge_idx: usize,
) -> Result<EdgeId, CodecError> {
    EdgeId::mint(format!(
        "prc:model:edge#s{stream}-f{fs}-c{ctx_idx}-b{body_idx}-{edge_idx}"
    ))
    .map_err(|e| id_err("edge", e))
}

/// Vertex identity inside an exact body.
pub(crate) fn vertex_id(
    stream: usize,
    fs: usize,
    ctx_idx: usize,
    body_idx: usize,
    vertex_idx: usize,
) -> Result<VertexId, CodecError> {
    VertexId::mint(format!(
        "prc:model:vertex#s{stream}-f{fs}-c{ctx_idx}-b{body_idx}-{vertex_idx}"
    ))
    .map_err(|e| id_err("vertex", e))
}

/// Curve carrier identity inside a topological context.
pub(crate) fn curve_id(
    stream: usize,
    fs: usize,
    ctx_idx: usize,
    curve_key: &str,
) -> Result<CurveId, CodecError> {
    CurveId::mint(format!(
        "prc:model:curve#s{stream}-f{fs}-c{ctx_idx}-{curve_key}"
    ))
    .map_err(|e| id_err("curve", e))
}

/// Surface carrier identity inside a topological context.
pub(crate) fn surface_id(
    stream: usize,
    fs: usize,
    ctx_idx: usize,
    surface_key: &str,
) -> Result<SurfaceId, CodecError> {
    SurfaceId::mint(format!(
        "prc:model:surface#s{stream}-f{fs}-c{ctx_idx}-{surface_key}"
    ))
    .map_err(|e| id_err("surface", e))
}

/// Pcurve carrier identity inside a topological context.
pub(crate) fn pcurve_id(
    stream: usize,
    fs: usize,
    ctx_idx: usize,
    pcurve_key: &str,
) -> Result<PcurveId, CodecError> {
    PcurveId::mint(format!(
        "prc:model:pcurve#s{stream}-f{fs}-c{ctx_idx}-{pcurve_key}"
    ))
    .map_err(|e| id_err("pcurve", e))
}

/// Tessellation mesh identity for an entry in `FileStructureTessellation`.
pub(crate) fn tessellation_id(
    stream: usize,
    fs: usize,
    tess_idx: usize,
) -> Result<TessellationId, CodecError> {
    TessellationId::mint(format!(
        "prc:model:tessellation#s{stream}-f{fs}-t{tess_idx}"
    ))
    .map_err(|e| id_err("tessellation", e))
}

/// Point cloud identity for one `PRC_TYPE_RI_PointSet` (`236`).
pub(crate) fn point_cloud_id(
    stream: usize,
    fs: usize,
    part_idx: usize,
    ri_path: &[usize],
) -> Result<PointCloudId, CodecError> {
    PointCloudId::mint(format!(
        "prc:model:point-cloud#s{stream}-f{fs}-p{part_idx}-r{}",
        fmt_path(ri_path)
    ))
    .map_err(|e| id_err("point-cloud", e))
}

/// Appearance identity for one `PRC_TYPE_GRAPH_Style` (`701`).
pub(crate) fn appearance_style_id(
    stream: usize,
    fs: usize,
    style_idx: usize,
) -> Result<AppearanceId, CodecError> {
    AppearanceId::mint(format!(
        "prc:model:appearance#s{stream}-f{fs}-style-{style_idx}"
    ))
    .map_err(|e| id_err("style appearance", e))
}

/// Appearance binding identity scoped to one file structure.
pub(crate) fn appearance_binding_id(
    stream: usize,
    fs: usize,
    key: &str,
) -> Result<AppearanceBindingId, CodecError> {
    AppearanceBindingId::mint(format!(
        "prc:model:appearance-binding#s{stream}-f{fs}-{key}"
    ))
    .map_err(|e| id_err("appearance-binding", e))
}

/// Embedded picture asset identity for one `PRC_TYPE_GRAPH_Picture` (`703`).
pub(crate) fn asset_picture_id(
    stream: usize,
    fs: usize,
    pic_idx: usize,
) -> Result<AssetId, CodecError> {
    AssetId::mint(format!("prc:model:asset#s{stream}-f{fs}-pic-{pic_idx}"))
        .map_err(|e| id_err("picture asset", e))
}

/// Presentation layer identity for a 0-based PRC layer index.
pub(crate) fn layer_id(stream: usize, fs: usize, layer_idx: u32) -> Result<LayerId, CodecError> {
    LayerId::mint(format!("prc:model:layer#s{stream}-f{fs}-l{layer_idx}"))
        .map_err(|e| id_err("layer", e))
}

/// PMI identity for one `PRC_TYPE_MKP_Markup` (`502`) or `Leader` (`503`).
pub(crate) fn pmi_id(
    stream: usize,
    fs: usize,
    owner_kind: &str,
    owner_idx: usize,
    item_kind: &str,
    item_idx: usize,
) -> Result<PmiId, CodecError> {
    PmiId::mint(format!(
        "prc:model:pmi#s{stream}-f{fs}-{owner_kind}-{owner_idx}-{item_kind}-{item_idx}"
    ))
    .map_err(|e| id_err("pmi", e))
}

/// Saved view identity for one PRC `MKP_View` (`501`).
pub(crate) fn saved_view_id(
    stream: usize,
    fs: usize,
    owner_kind: &str,
    owner_idx: usize,
    view_idx: usize,
) -> Result<SavedViewId, CodecError> {
    SavedViewId::mint(format!(
        "prc:model:saved-view#s{stream}-f{fs}-{owner_kind}-{owner_idx}-v{view_idx}"
    ))
    .map_err(|e| id_err("saved-view", e))
}

/// Saved view identity for one PDF `/Type /3DView` indirect object.
pub(crate) fn pdf_saved_view_id(obj: u32, gen_num: u32) -> Result<SavedViewId, CodecError> {
    SavedViewId::mint(format!("prc:model:saved-view#pdf-obj-{obj}-{gen_num}"))
        .map_err(|e| id_err("pdf saved-view", e))
}
