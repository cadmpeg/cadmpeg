// SPDX-License-Identifier: Apache-2.0
//! Shared deterministic CADIR identities for Autodesk Revit entities.
//!
//! Every module derives CADIR IDs through these helpers parameterized by
//! [`DocKey`] (`Main` or an embedded `Family` content key), Revit `ElementId`,
//! and part/ordinal so embedded family documents never collide with the host
//! project and modules can cross-reference objects before they are emitted.

use cadmpeg_ir::assets::AssetId;
use cadmpeg_ir::design::ids::{
    ConfigurationId, ContainerId, FeatureId, ParameterId, SketchConstraintId, SketchEntityId,
    SketchId, SpatialSketchEntityId, SpatialSketchId,
};
use cadmpeg_ir::ids::{
    AppearanceBindingId, AppearanceId, AttributeId, BodyId, CoedgeId, CurveId, DrawingId, EdgeId,
    FaceId, Identity, IdentityKey, LayerId, LoopId, OccurrenceId, PcurveId, PhysicalMaterialId,
    PmiId, PointId, ProceduralCurveId, ProceduralSurfaceId, ProductDefinitionId, RegionId,
    SavedViewId, ShellId, SurfaceId, TessellationId, VertexId,
};

use crate::embedded::content_key_short_hex;

/// Identifies whether an element belongs to the main document or an embedded
/// loaded family document.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum DocKey {
    Main,
    Family([u8; 16]),
}

impl DocKey {
    pub(crate) fn tag(self) -> String {
        match self {
            Self::Main => "m".to_owned(),
            Self::Family(key) => format!("f{}", content_key_short_hex(&key)),
        }
    }
}

fn key_for(doc: DocKey, elem_id: u64, suffix: &str) -> IdentityKey {
    if suffix.is_empty() {
        IdentityKey::encode_key_text(&format!("{}-e{elem_id}", doc.tag()))
    } else {
        IdentityKey::encode_key_text(&format!("{}-e{elem_id}-{suffix}", doc.tag()))
    }
}

/// Root document `ProductDefinitionId` (assembly for `.rvt`, part for `.rfa`).
pub(crate) fn root_definition_id() -> ProductDefinitionId {
    ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("rvt", "model", "product-definition"),
        cadmpeg_ir::identity_key!("root"),
    )
}

/// Preview thumbnail asset identity.
pub(crate) fn preview_asset_id() -> AssetId {
    AssetId::compose(
        &cadmpeg_ir::identity_namespace!("rvt", "document", "asset"),
        cadmpeg_ir::identity_key!("preview"),
    )
}

/// `ProductDefinitionId` for a family type (`FamilySymbol`).
pub(crate) fn family_type_definition_id(doc: DocKey, symbol_elem_id: u64) -> ProductDefinitionId {
    ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("rvt", "type", "product-definition"),
        key_for(doc, symbol_elem_id, ""),
    )
}

/// `ProductDefinitionId` for an in-place building element, group, room, or link.
pub(crate) fn inplace_definition_id(doc: DocKey, elem_id: u64) -> ProductDefinitionId {
    ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("rvt", "elem", "product-definition"),
        key_for(doc, elem_id, ""),
    )
}

/// `OccurrenceId` for one placed instance owned by its enclosing definition.
pub(crate) fn occurrence_id(doc: DocKey, elem_id: u64, part: u32) -> OccurrenceId {
    OccurrenceId::compose(
        &cadmpeg_ir::identity_namespace!("rvt", "occ", "occurrence"),
        key_for(doc, elem_id, &format!("o{part}")),
    )
}

/// `BodyId` for a B-rep body extracted from an element.
pub(crate) fn body_id(doc: DocKey, elem_id: u64, part: u32) -> BodyId {
    BodyId::compose(
        &cadmpeg_ir::identity_namespace!("rvt", "geom", "body"),
        key_for(doc, elem_id, &format!("b{part}")),
    )
}

pub(crate) fn region_id(doc: DocKey, elem_id: u64, part: u32) -> RegionId {
    RegionId::compose(
        &cadmpeg_ir::identity_namespace!("rvt", "geom", "region"),
        key_for(doc, elem_id, &format!("r{part}")),
    )
}

pub(crate) fn shell_id(doc: DocKey, elem_id: u64, part: u32) -> ShellId {
    ShellId::compose(
        &cadmpeg_ir::identity_namespace!("rvt", "geom", "shell"),
        key_for(doc, elem_id, &format!("s{part}")),
    )
}

pub(crate) fn face_id(doc: DocKey, elem_id: u64, face_idx: u32) -> FaceId {
    FaceId::compose(
        &cadmpeg_ir::identity_namespace!("rvt", "geom", "face"),
        key_for(doc, elem_id, &format!("f{face_idx}")),
    )
}

pub(crate) fn surface_id(doc: DocKey, elem_id: u64, surf_idx: u32) -> SurfaceId {
    SurfaceId::compose(
        &cadmpeg_ir::identity_namespace!("rvt", "geom", "surface"),
        key_for(doc, elem_id, &format!("sf{surf_idx}")),
    )
}

pub(crate) fn loop_id(doc: DocKey, elem_id: u64, face_idx: u32, loop_idx: u32) -> LoopId {
    LoopId::compose(
        &cadmpeg_ir::identity_namespace!("rvt", "geom", "loop"),
        key_for(doc, elem_id, &format!("f{face_idx}-l{loop_idx}")),
    )
}

pub(crate) fn coedge_id(
    doc: DocKey,
    elem_id: u64,
    face_idx: u32,
    loop_idx: u32,
    coedge_idx: u32,
) -> CoedgeId {
    CoedgeId::compose(
        &cadmpeg_ir::identity_namespace!("rvt", "geom", "coedge"),
        key_for(
            doc,
            elem_id,
            &format!("f{face_idx}-l{loop_idx}-c{coedge_idx}"),
        ),
    )
}

pub(crate) fn edge_id(doc: DocKey, elem_id: u64, edge_idx: u32) -> EdgeId {
    EdgeId::compose(
        &cadmpeg_ir::identity_namespace!("rvt", "geom", "edge"),
        key_for(doc, elem_id, &format!("ed{edge_idx}")),
    )
}

pub(crate) fn curve_id(doc: DocKey, elem_id: u64, curve_idx: u32) -> CurveId {
    CurveId::compose(
        &cadmpeg_ir::identity_namespace!("rvt", "geom", "curve"),
        key_for(doc, elem_id, &format!("cv{curve_idx}")),
    )
}

pub(crate) fn pcurve_id(
    doc: DocKey,
    elem_id: u64,
    face_idx: u32,
    loop_idx: u32,
    coedge_idx: u32,
) -> PcurveId {
    PcurveId::compose(
        &cadmpeg_ir::identity_namespace!("rvt", "geom", "pcurve"),
        key_for(
            doc,
            elem_id,
            &format!("f{face_idx}-l{loop_idx}-pc{coedge_idx}"),
        ),
    )
}

pub(crate) fn procedural_curve_id(doc: DocKey, elem_id: u64, curve_idx: u32) -> ProceduralCurveId {
    ProceduralCurveId::compose(
        &cadmpeg_ir::identity_namespace!("rvt", "geom", "procedural-curve"),
        key_for(doc, elem_id, &format!("pcv{curve_idx}")),
    )
}

pub(crate) fn procedural_surface_id(
    doc: DocKey,
    elem_id: u64,
    surf_idx: u32,
) -> ProceduralSurfaceId {
    ProceduralSurfaceId::compose(
        &cadmpeg_ir::identity_namespace!("rvt", "geom", "procedural-surface"),
        key_for(doc, elem_id, &format!("ps{surf_idx}")),
    )
}

pub(crate) fn vertex_id(doc: DocKey, elem_id: u64, vertex_idx: u32) -> VertexId {
    VertexId::compose(
        &cadmpeg_ir::identity_namespace!("rvt", "geom", "vertex"),
        key_for(doc, elem_id, &format!("v{vertex_idx}")),
    )
}

pub(crate) fn point_id(doc: DocKey, elem_id: u64, pt_idx: u32) -> PointId {
    PointId::compose(
        &cadmpeg_ir::identity_namespace!("rvt", "geom", "point"),
        key_for(doc, elem_id, &format!("p{pt_idx}")),
    )
}

pub(crate) fn tessellation_id(doc: DocKey, elem_id: u64, part: u32) -> TessellationId {
    TessellationId::compose(
        &cadmpeg_ir::identity_namespace!("rvt", "geom", "tessellation"),
        key_for(doc, elem_id, &format!("t{part}")),
    )
}

pub(crate) fn appearance_id(doc: DocKey, material_elem_id: u64) -> AppearanceId {
    AppearanceId::compose(
        &cadmpeg_ir::identity_namespace!("rvt", "look", "appearance"),
        key_for(doc, material_elem_id, ""),
    )
}

pub(crate) fn appearance_binding_id(doc: DocKey, elem_id: u64, part: u32) -> AppearanceBindingId {
    AppearanceBindingId::compose(
        &cadmpeg_ir::identity_namespace!("rvt", "look", "appearance-binding"),
        key_for(doc, elem_id, &format!("ab{part}")),
    )
}

pub(crate) fn level_layer_id(level_elem_id: u64) -> LayerId {
    LayerId::from(Identity::compose(
        &cadmpeg_ir::identity_namespace!("rvt", "level", "layer"),
        key_for(DocKey::Main, level_elem_id, ""),
    ))
}

pub(crate) fn category_layer_id(category_id: i64) -> LayerId {
    LayerId::from(Identity::compose(
        &cadmpeg_ir::identity_namespace!("rvt", "category", "layer"),
        IdentityKey::encode_key_text(&format!("c{category_id}")),
    ))
}

pub(crate) fn attribute_id(doc: DocKey, elem_id: u64, part: &str) -> AttributeId {
    AttributeId::compose(
        &cadmpeg_ir::identity_namespace!("rvt", "param", "attribute"),
        key_for(doc, elem_id, part),
    )
}

pub(crate) fn feature_id(doc: DocKey, elem_id: u64, part: u32) -> FeatureId {
    FeatureId::compose(
        &cadmpeg_ir::identity_namespace!("rvt", "form", "feature"),
        key_for(doc, elem_id, &format!("ft{part}")),
    )
}

pub(crate) fn sketch_id(doc: DocKey, elem_id: u64, part: u32) -> SketchId {
    SketchId::compose(
        &cadmpeg_ir::identity_namespace!("rvt", "form", "sketch"),
        key_for(doc, elem_id, &format!("sk{part}")),
    )
}

pub(crate) fn drawing_id(doc: DocKey, elem_id: u64) -> DrawingId {
    DrawingId::compose(
        &cadmpeg_ir::identity_namespace!("rvt", "view", "drawing"),
        key_for(doc, elem_id, ""),
    )
}

pub(crate) fn saved_view_id(doc: DocKey, elem_id: u64) -> SavedViewId {
    SavedViewId::compose(
        &cadmpeg_ir::identity_namespace!("rvt", "view", "saved-view"),
        key_for(doc, elem_id, ""),
    )
}

pub(crate) fn pmi_id(doc: DocKey, elem_id: u64, part: u32) -> PmiId {
    PmiId::compose(
        &cadmpeg_ir::identity_namespace!("rvt", "view", "pmi"),
        key_for(doc, elem_id, &format!("pm{part}")),
    )
}

pub(crate) fn view_asset_id(doc: DocKey, elem_id: u64) -> AssetId {
    AssetId::compose(
        &cadmpeg_ir::identity_namespace!("rvt", "view", "asset"),
        key_for(doc, elem_id, ""),
    )
}

pub(crate) fn physical_material_id(doc: DocKey, elem_id: u64) -> PhysicalMaterialId {
    PhysicalMaterialId::compose(
        &cadmpeg_ir::identity_namespace!("rvt", "look", "physical-material"),
        IdentityKey::encode_key_text(&format!("{}-m{elem_id}", doc.tag())),
    )
}

pub(crate) fn storey_def_id(level_id: u64) -> ProductDefinitionId {
    let key = if level_id == 0 {
        "m-level-unassigned".to_owned()
    } else {
        format!("m-level-{level_id}")
    };
    ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("rvt", "storey", "product-definition"),
        IdentityKey::encode_key_text(&key),
    )
}

pub(crate) fn category_def_id(level_id: u64, category_key: &str) -> ProductDefinitionId {
    ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("rvt", "category", "product-definition"),
        IdentityKey::encode_key_text(&format!("m-l{level_id}-{category_key}")),
    )
}

pub(crate) fn wrapper_def_id(kind: &str, elem_id: u64) -> ProductDefinitionId {
    ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("rvt", "wrap", "product-definition"),
        IdentityKey::encode_key_text(&format!("m-{kind}-{elem_id}")),
    )
}

pub(crate) fn container_occ_id(kind: &str, key: &str) -> OccurrenceId {
    OccurrenceId::compose(
        &cadmpeg_ir::identity_namespace!("rvt", "tree", "occurrence"),
        IdentityKey::encode_key_text(&format!("m-{kind}-{key}")),
    )
}

pub(crate) fn workset_layer_id(workset_id: i64) -> LayerId {
    LayerId::from(Identity::compose(
        &cadmpeg_ir::identity_namespace!("rvt", "workset", "layer"),
        IdentityKey::encode_key_text(&format!("w{workset_id}")),
    ))
}

pub(crate) fn family_definition_id(doc: DocKey, fam_id: u64) -> ProductDefinitionId {
    ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("rvt", "family", "product-definition"),
        IdentityKey::encode_key_text(&format!("{}-fm{fam_id}", doc.tag())),
    )
}

pub(crate) fn family_container_id(doc: DocKey, fam_id: u64) -> Option<ContainerId> {
    ContainerId::mint(format!("rvt:form:container#{}-fm{fam_id}", doc.tag())).ok()
}

pub(crate) fn family_parameter_id(doc: DocKey, param_id: i64) -> ParameterId {
    ParameterId::compose(
        &cadmpeg_ir::identity_namespace!("rvt", "family", "parameter"),
        IdentityKey::encode_key_text(&format!("{}-p{param_id}", doc.tag())),
    )
}

pub(crate) fn family_configuration_id(doc: DocKey, idx: u64, fam_id: u64) -> ConfigurationId {
    ConfigurationId::compose(
        &cadmpeg_ir::identity_namespace!("rvt", "family", "configuration"),
        IdentityKey::encode_key_text(&format!("{}-fm{fam_id}-t{idx}", doc.tag())),
    )
}

pub(crate) fn family_sketch_entity_id(doc: DocKey, curve_id: u64) -> SketchEntityId {
    SketchEntityId::compose(
        &cadmpeg_ir::identity_namespace!("rvt", "form", "sketch-entity"),
        IdentityKey::encode_key_text(&format!("{}-e{curve_id}", doc.tag())),
    )
}

/// Distinct namespace for profile-symbol sketch entities so they cannot collide
/// with curve element ids in [`family_sketch_entity_id`].
pub(crate) fn family_profile_sketch_entity_id(
    doc: DocKey,
    sym_id: u64,
    idx: usize,
) -> SketchEntityId {
    SketchEntityId::compose(
        &cadmpeg_ir::identity_namespace!("rvt", "form", "sketch-entity"),
        IdentityKey::encode_key_text(&format!("{}-ps{sym_id}-s{idx}", doc.tag())),
    )
}

pub(crate) fn family_sketch_constraint_id(
    doc: DocKey,
    dim_id: u64,
    kind: u8,
) -> SketchConstraintId {
    SketchConstraintId::compose(
        &cadmpeg_ir::identity_namespace!("rvt", "form", "sketch-constraint"),
        IdentityKey::encode_key_text(&format!("{}-e{dim_id}-k{kind}", doc.tag())),
    )
}

pub(crate) fn family_spatial_sketch_id(doc: DocKey, path_id: u64) -> SpatialSketchId {
    SpatialSketchId::compose(
        &cadmpeg_ir::identity_namespace!("rvt", "form", "spatial-sketch"),
        IdentityKey::encode_key_text(&format!("{}-e{path_id}", doc.tag())),
    )
}

pub(crate) fn family_spatial_sketch_entity_id(
    doc: DocKey,
    path_id: u64,
    ord: u32,
) -> SpatialSketchEntityId {
    SpatialSketchEntityId::compose(
        &cadmpeg_ir::identity_namespace!("rvt", "form", "spatial-sketch-entity"),
        IdentityKey::encode_key_text(&format!("{}-e{path_id}-s{ord}", doc.tag())),
    )
}

/// Returns `true` when `id` belongs to [`DocKey::Main`].
pub(crate) fn is_main_doc_definition_id(id: &ProductDefinitionId) -> bool {
    id.as_str()
        .split_once('#')
        .is_some_and(|(_, key)| key.starts_with("m-"))
}
