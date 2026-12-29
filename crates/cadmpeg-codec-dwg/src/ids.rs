// SPDX-License-Identifier: Apache-2.0
//! Shared deterministic CADIR identities for `AutoCAD` `.dwg` objects.
//!
//! R13 through R2018 objects are addressed by 64-bit database handle. Legacy
//! pre-R13 records without handles are addressed by `(section, index)`. All
//! decoder slices call these helpers so cross-references agree without
//! coordination.

use cadmpeg_ir::assets::AssetId;
use cadmpeg_ir::ids::{
    AppearanceBindingId, AppearanceId, AttributeId, BodyId, CoedgeId, CurveId, DrawingId, EdgeId,
    FaceId, Identity, IdentityError, IdentityKey, LayerId, LoopId, NativeId, OccurrenceId, PmiId,
    PointId, ProductDefinitionId, RegionId, SavedViewId, ShellId, SurfaceId, TessellationId,
    VertexId,
};

/// Stable source key for one drawing object across R1.4 through R2018+.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum ObjectKey {
    /// Handle-addressed R13+ object or legacy record carrying an explicit handle.
    Handle(u64),
    /// Position-addressed pre-R13 record with no handle.
    Legacy {
        /// Legacy table or entity section discriminator.
        section: u8,
        /// Zero-based record ordinal within `section`.
        index: u32,
    },
}

impl ObjectKey {
    pub(crate) fn token(self) -> String {
        match self {
            Self::Handle(h) => format!("h{h:x}"),
            Self::Legacy { section, index } => format!("l{section}-{index}"),
        }
    }
}

/// Root document (`*Model_Space`) product definition identity.
pub(crate) fn root_definition_id() -> ProductDefinitionId {
    ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("dwg", "model", "product-definition"),
        cadmpeg_ir::identity_key!("root"),
    )
}

/// Product definition identity for a named or anonymous block definition.
pub(crate) fn block_definition_id(block_key: ObjectKey) -> ProductDefinitionId {
    ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("dwg", "block", "product-definition"),
        IdentityKey::encode_key_text(&block_key.token()),
    )
}

/// Product definition identity for a paper-space layout container.
pub(crate) fn layout_definition_id(layout_key: ObjectKey) -> ProductDefinitionId {
    ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("dwg", "layout", "product-definition"),
        IdentityKey::encode_key_text(&layout_key.token()),
    )
}

/// Occurrence identity for an `INSERT` placement inside `owner_key`.
pub(crate) fn occurrence_id(owner_key: ObjectKey, insert_key: ObjectKey) -> OccurrenceId {
    let text = format!("{}-{}", owner_key.token(), insert_key.token());
    OccurrenceId::compose(
        &cadmpeg_ir::identity_namespace!("dwg", "occ", "occurrence"),
        IdentityKey::encode_key_text(&text),
    )
}

/// Occurrence identity for one cell of an `MINSERT` grid placement.
pub(crate) fn minsert_occurrence_id(
    owner_key: ObjectKey,
    insert_key: ObjectKey,
    row: u16,
    col: u16,
) -> OccurrenceId {
    let text = format!("{}-{}-r{row}-c{col}", owner_key.token(), insert_key.token());
    OccurrenceId::compose(
        &cadmpeg_ir::identity_namespace!("dwg", "occ", "occurrence"),
        IdentityKey::encode_key_text(&text),
    )
}

/// Body identity for one geometric entity (wire, sheet, solid, or point body).
pub(crate) fn body_id(entity_key: ObjectKey) -> BodyId {
    BodyId::compose(
        &cadmpeg_ir::identity_namespace!("dwg", "geom", "body"),
        IdentityKey::encode_key_text(&entity_key.token()),
    )
}

/// Body identity for a proxy-graphics sub-entity wire body.
pub(crate) fn pg_body_id(entity_key: ObjectKey, ord: u32) -> BodyId {
    let text = format!("{}-pg{ord}", entity_key.token());
    BodyId::compose(
        &cadmpeg_ir::identity_namespace!("dwg", "pg", "body"),
        IdentityKey::encode_key_text(&text),
    )
}

/// Tessellation identity for a proxy-graphics sub-entity mesh.
pub(crate) fn pg_tess_id(entity_key: ObjectKey, ord: u32) -> TessellationId {
    let text = format!("{}-pg{ord}", entity_key.token());
    TessellationId::compose(
        &cadmpeg_ir::identity_namespace!("dwg", "pg", "tessellation"),
        IdentityKey::encode_key_text(&text),
    )
}

/// Region identity for a body derived from `entity_key`.
pub(crate) fn region_id(entity_key: ObjectKey, ord: u32) -> RegionId {
    let text = format!("{}-r{ord}", entity_key.token());
    RegionId::compose(
        &cadmpeg_ir::identity_namespace!("dwg", "geom", "region"),
        IdentityKey::encode_key_text(&text),
    )
}

/// Shell identity for a body derived from `entity_key`.
pub(crate) fn shell_id(entity_key: ObjectKey, ord: u32) -> ShellId {
    let text = format!("{}-s{ord}", entity_key.token());
    ShellId::compose(
        &cadmpeg_ir::identity_namespace!("dwg", "geom", "shell"),
        IdentityKey::encode_key_text(&text),
    )
}

/// Face identity within `entity_key`.
pub(crate) fn face_id(entity_key: ObjectKey, ord: u32) -> FaceId {
    let text = format!("{}-f{ord}", entity_key.token());
    FaceId::compose(
        &cadmpeg_ir::identity_namespace!("dwg", "geom", "face"),
        IdentityKey::encode_key_text(&text),
    )
}

/// Surface identity within `entity_key`.
pub(crate) fn surface_id(entity_key: ObjectKey, ord: u32) -> SurfaceId {
    let text = format!("{}-sf{ord}", entity_key.token());
    SurfaceId::compose(
        &cadmpeg_ir::identity_namespace!("dwg", "geom", "surface"),
        IdentityKey::encode_key_text(&text),
    )
}

/// Loop identity on one face of `entity_key`.
pub(crate) fn loop_id(entity_key: ObjectKey, face_ord: u32, loop_ord: u32) -> LoopId {
    let text = format!("{}-f{face_ord}-lp{loop_ord}", entity_key.token());
    LoopId::compose(
        &cadmpeg_ir::identity_namespace!("dwg", "geom", "loop"),
        IdentityKey::encode_key_text(&text),
    )
}

/// Coedge identity on one loop of `entity_key`.
pub(crate) fn coedge_id(
    entity_key: ObjectKey,
    face_ord: u32,
    loop_ord: u32,
    coedge_ord: u32,
) -> CoedgeId {
    let text = format!(
        "{}-f{face_ord}-lp{loop_ord}-ce{coedge_ord}",
        entity_key.token()
    );
    CoedgeId::compose(
        &cadmpeg_ir::identity_namespace!("dwg", "geom", "coedge"),
        IdentityKey::encode_key_text(&text),
    )
}

/// Edge identity within `entity_key`.
pub(crate) fn edge_id(entity_key: ObjectKey, ord: u32) -> EdgeId {
    let text = format!("{}-e{ord}", entity_key.token());
    EdgeId::compose(
        &cadmpeg_ir::identity_namespace!("dwg", "geom", "edge"),
        IdentityKey::encode_key_text(&text),
    )
}

/// Curve identity within `entity_key`.
pub(crate) fn curve_id(entity_key: ObjectKey, ord: u32) -> CurveId {
    let text = format!("{}-c{ord}", entity_key.token());
    CurveId::compose(
        &cadmpeg_ir::identity_namespace!("dwg", "geom", "curve"),
        IdentityKey::encode_key_text(&text),
    )
}

/// Vertex identity within `entity_key`.
pub(crate) fn vertex_id(entity_key: ObjectKey, ord: u32) -> VertexId {
    let text = format!("{}-v{ord}", entity_key.token());
    VertexId::compose(
        &cadmpeg_ir::identity_namespace!("dwg", "geom", "vertex"),
        IdentityKey::encode_key_text(&text),
    )
}

/// Point identity within `entity_key`.
pub(crate) fn point_id(entity_key: ObjectKey, ord: u32) -> PointId {
    let text = format!("{}-pt{ord}", entity_key.token());
    PointId::compose(
        &cadmpeg_ir::identity_namespace!("dwg", "geom", "point"),
        IdentityKey::encode_key_text(&text),
    )
}

/// Tessellation identity for a mesh entity.
pub(crate) fn tessellation_id(entity_key: ObjectKey) -> TessellationId {
    TessellationId::compose(
        &cadmpeg_ir::identity_namespace!("dwg", "mesh", "tessellation"),
        IdentityKey::encode_key_text(&entity_key.token()),
    )
}

/// Presentation layer identity for a `LAYER` table record.
pub(crate) fn layer_id(layer_key: ObjectKey) -> LayerId {
    LayerId::from(Identity::compose(
        &cadmpeg_ir::identity_namespace!("dwg", "table", "layer"),
        IdentityKey::encode_key_text(&layer_key.token()),
    ))
}

/// Appearance identity for a `MATERIAL` or `DBCOLOR` object.
pub(crate) fn appearance_id(object_key: ObjectKey) -> AppearanceId {
    AppearanceId::compose(
        &cadmpeg_ir::identity_namespace!("dwg", "look", "appearance"),
        IdentityKey::encode_key_text(&object_key.token()),
    )
}

/// Appearance identity for a plain resolved RGBA color.
pub(crate) fn color_appearance_id(rgba: [u8; 4]) -> AppearanceId {
    let hex = format!(
        "{:02x}{:02x}{:02x}{:02x}",
        rgba[0], rgba[1], rgba[2], rgba[3]
    );
    AppearanceId::compose(
        &cadmpeg_ir::identity_namespace!("dwg", "color", "appearance"),
        IdentityKey::encode_key_text(&hex),
    )
}

/// Appearance binding identity for an entity or layer target.
pub(crate) fn appearance_binding_id(
    target_kind: &str,
    target_key: ObjectKey,
) -> AppearanceBindingId {
    let text = format!("{target_kind}-{}", target_key.token());
    AppearanceBindingId::compose(
        &cadmpeg_ir::identity_namespace!("dwg", "look", "appearance-binding"),
        IdentityKey::encode_key_text(&text),
    )
}

/// Source attribute identity for metadata, dictionary entries, or attributes.
pub(crate) fn attribute_id(scope: &str, owner_key: ObjectKey, name: &str) -> AttributeId {
    let text = format!("{scope}-{}-{name}", owner_key.token());
    AttributeId::compose(
        &cadmpeg_ir::identity_namespace!("dwg", "attr", "attribute"),
        IdentityKey::encode_key_text(&text),
    )
}

/// PMI identity for a text, dimension, leader, tolerance, or table entity.
pub(crate) fn pmi_id(kind: &str, entity_key: ObjectKey) -> PmiId {
    let text = format!("{kind}-{}", entity_key.token());
    PmiId::compose(
        &cadmpeg_ir::identity_namespace!("dwg", "note", "pmi"),
        IdentityKey::encode_key_text(&text),
    )
}

/// Drawing sheet identity for a paper-space `LAYOUT`.
pub(crate) fn drawing_sheet_id(layout_key: ObjectKey) -> DrawingId {
    DrawingId::compose(
        &cadmpeg_ir::identity_namespace!("dwg", "sheet", "drawing"),
        IdentityKey::encode_key_text(&layout_key.token()),
    )
}

/// Drawing view identity for a paper-space `VIEWPORT`.
pub(crate) fn drawing_view_id(viewport_key: ObjectKey) -> DrawingId {
    DrawingId::compose(
        &cadmpeg_ir::identity_namespace!("dwg", "view", "drawing"),
        IdentityKey::encode_key_text(&viewport_key.token()),
    )
}

/// Saved view identity for a `VIEW` or active `VPORT` record.
pub(crate) fn saved_view_id(view_key: ObjectKey) -> SavedViewId {
    SavedViewId::compose(
        &cadmpeg_ir::identity_namespace!("dwg", "view", "saved-view"),
        IdentityKey::encode_key_text(&view_key.token()),
    )
}

/// Asset identity for an embedded preview, image definition, or underlay.
pub(crate) fn asset_id(kind: &str, object_key: ObjectKey) -> AssetId {
    let text = format!("{kind}-{}", object_key.token());
    AssetId::compose(
        &cadmpeg_ir::identity_namespace!("dwg", "asset", "asset"),
        IdentityKey::encode_key_text(&text),
    )
}

/// Native record identity for unmapped objects such as proxies.
pub(crate) fn native_id(kind: &str, object_key: ObjectKey) -> Result<NativeId, IdentityError> {
    let text = format!("{kind}-{}", object_key.token());
    let identity = Identity::compose(
        &cadmpeg_ir::identity_namespace!("dwg", "native", "record"),
        IdentityKey::encode_key_text(&text),
    );
    NativeId::mint(identity.as_str())
}

#[cfg(test)]
mod tests {
    use cadmpeg_ir::ids::is_valid_identity;

    use super::*;

    #[test]
    fn generated_identities_are_valid_and_distinct() {
        let hk = ObjectKey::Handle(0x2A);
        let lk = ObjectKey::Legacy {
            section: 1,
            index: 7,
        };
        let ids = [
            root_definition_id().as_str().to_owned(),
            block_definition_id(hk).as_str().to_owned(),
            block_definition_id(lk).as_str().to_owned(),
            layout_definition_id(hk).as_str().to_owned(),
            occurrence_id(hk, lk).as_str().to_owned(),
            minsert_occurrence_id(hk, lk, 2, 3).as_str().to_owned(),
            body_id(hk).as_str().to_owned(),
            region_id(hk, 0).as_str().to_owned(),
            shell_id(hk, 0).as_str().to_owned(),
            face_id(hk, 1).as_str().to_owned(),
            surface_id(hk, 1).as_str().to_owned(),
            loop_id(hk, 1, 0).as_str().to_owned(),
            coedge_id(hk, 1, 0, 2).as_str().to_owned(),
            edge_id(hk, 3).as_str().to_owned(),
            curve_id(hk, 3).as_str().to_owned(),
            vertex_id(hk, 4).as_str().to_owned(),
            point_id(hk, 4).as_str().to_owned(),
            tessellation_id(hk).as_str().to_owned(),
            layer_id(hk).as_str().to_owned(),
            appearance_id(hk).as_str().to_owned(),
            color_appearance_id([0xFF, 0x00, 0x80, 0xFF])
                .as_str()
                .to_owned(),
            appearance_binding_id("body", hk).as_str().to_owned(),
            attribute_id("dict", hk, "ACAD_GROUP").as_str().to_owned(),
            pmi_id("text", hk).as_str().to_owned(),
            drawing_sheet_id(hk).as_str().to_owned(),
            drawing_view_id(hk).as_str().to_owned(),
            saved_view_id(hk).as_str().to_owned(),
            asset_id("image", hk).as_str().to_owned(),
            native_id("proxy", hk).expect("valid").as_str().to_owned(),
        ];
        for id in &ids {
            assert!(is_valid_identity(id), "invalid identity: {id}");
        }
        assert_ne!(block_definition_id(hk), block_definition_id(lk));
        assert_ne!(
            minsert_occurrence_id(hk, lk, 0, 1),
            minsert_occurrence_id(hk, lk, 1, 0)
        );
    }
}
