// SPDX-License-Identifier: Apache-2.0
//! Shared deterministic CADIR identities for `SketchUp` entities.
//!
//! All conversion slices derive CADIR identities through these functions so
//! geometry, structure, appearance, and annotation outputs cross-reference
//! the same entities without coordination overhead.
//!
//! Body partition rule: within a definition identified by `def_key`,
//! `geometry` assigns each connected component of faces (or of loose edges
//! when emitting a wire body) a `part_key` equal to the minimum `entity_id`
//! among the source entities in that component. That key is deterministic and
//! independent of iteration order.

use cadmpeg_ir::assets::AssetId;
use cadmpeg_ir::design::ids::{ContainerId, FeatureId};
use cadmpeg_ir::drawings::DrawingId;
use cadmpeg_ir::ids::{
    AppearanceBindingId, AppearanceId, AttributeId, BodyId, CoedgeId, CurveId, EdgeId, FaceId,
    Identity, IdentityError, IdentityKey, LayerId, LoopId, NativeId, OccurrenceId, PmiId, PointId,
    ProductDefinitionId, RegionId, ShellId, SurfaceId, VertexId,
};

use crate::model::{DefIdx, Definition, DefinitionKind};

const BODY_ID_PREFIX: &str = "skp:geom:body#d";

/// Root document product definition identity (`DefIdx(0)`).
pub(crate) fn root_definition_id() -> ProductDefinitionId {
    ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("skp", "model", "product-definition"),
        cadmpeg_ir::identity_key!("root"),
    )
}

/// Model preview thumbnail asset identity.
pub(crate) fn preview_asset_id() -> AssetId {
    AssetId::compose(
        &cadmpeg_ir::identity_namespace!("skp", "model", "asset"),
        cadmpeg_ir::identity_key!("preview-thumbnail"),
    )
}

/// Material texture asset identity for one shader slot (`"diffuse"`,
/// `"metallic"`, `"roughness"`, `"normal"`, `"ao"`, etc.).
pub(crate) fn texture_asset_id(material_entity_id: u64, slot: &str) -> AssetId {
    let key = IdentityKey::encode_key_text(&format!("{material_entity_id}-{slot}"));
    AssetId::compose(
        &cadmpeg_ir::identity_namespace!("skp", "material", "asset"),
        key,
    )
}

/// Product definition identity for a component, group, or image definition.
/// Pass `def.entity_id` (or `0` for [`DefinitionKind::Root`]).
pub(crate) fn definition_id(def_key: u64) -> ProductDefinitionId {
    if def_key == 0 {
        return root_definition_id();
    }
    ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("skp", "def", "product-definition"),
        def_key,
    )
}

/// Canonical definition key used as `def_key` across all ID helpers.
pub(crate) fn definition_key(idx: DefIdx, def: &Definition) -> u64 {
    if idx == DefIdx::ROOT || def.kind == DefinitionKind::Root {
        0
    } else {
        def.entity_id
    }
}

/// Occurrence identity for one instance, group, or image placement owned by
/// `owner_def_key`.
pub(crate) fn occurrence_id(owner_def_key: u64, instance_entity_id: u64) -> OccurrenceId {
    let key = IdentityKey::encode_key_text(&format!("d{owner_def_key}-i{instance_entity_id}"));
    OccurrenceId::compose(
        &cadmpeg_ir::identity_namespace!("skp", "occ", "occurrence"),
        key,
    )
}

/// Body identity for a connected component in `def_key`.
///
/// `part_key` is the minimum `entity_id` among faces (or loose edges for a
/// wire body) in the connected component.
pub(crate) fn body_id(def_key: u64, part_key: u64) -> BodyId {
    let key = IdentityKey::encode_key_text(&format!("d{def_key}-p{part_key}"));
    BodyId::compose(&cadmpeg_ir::identity_namespace!("skp", "geom", "body"), key)
}

/// Extracts the owning `def_key` encoded by [`body_id`].
pub(crate) fn parse_body_def_key(id: &BodyId) -> Option<u64> {
    let rest = id.as_str().strip_prefix(BODY_ID_PREFIX)?;
    let (def_part, _) = rest.split_once("-p")?;
    def_part.parse::<u64>().ok()
}

/// Region identity for a connected component in `def_key`.
pub(crate) fn region_id(def_key: u64, part_key: u64) -> RegionId {
    let key = IdentityKey::encode_key_text(&format!("d{def_key}-p{part_key}"));
    RegionId::compose(
        &cadmpeg_ir::identity_namespace!("skp", "geom", "region"),
        key,
    )
}

/// Shell identity for a connected component in `def_key`.
pub(crate) fn shell_id(def_key: u64, part_key: u64) -> ShellId {
    let key = IdentityKey::encode_key_text(&format!("d{def_key}-p{part_key}"));
    ShellId::compose(
        &cadmpeg_ir::identity_namespace!("skp", "geom", "shell"),
        key,
    )
}

/// Layer identity for individually hidden faces and edges.
pub(crate) fn hidden_layer_id() -> LayerId {
    LayerId::from(Identity::compose(
        &cadmpeg_ir::identity_namespace!("skp", "geom", "layer"),
        cadmpeg_ir::identity_key!("hidden"),
    ))
}

/// Layer identity for a named tag folder.
pub(crate) fn folder_layer_id(folder_entity_id: u64) -> LayerId {
    LayerId::from(Identity::compose(
        &cadmpeg_ir::identity_namespace!("skp", "folder", "layer"),
        IdentityKey::encode_key_text(&format!("f{folder_entity_id}")),
    ))
}

/// Layer identity for a tag (layer).
pub(crate) fn tag_layer_id(layer_entity_id: u64) -> LayerId {
    LayerId::from(Identity::compose(
        &cadmpeg_ir::identity_namespace!("skp", "tag", "layer"),
        IdentityKey::encode_key_text(&format!("t{layer_entity_id}")),
    ))
}

/// Appearance binding identity for a tag presentation layer.
pub(crate) fn layer_appearance_binding_id(layer_key: &str) -> AppearanceBindingId {
    AppearanceBindingId::compose(
        &cadmpeg_ir::identity_namespace!("skp", "tag", "appearance-binding"),
        IdentityKey::encode_key_text(&format!("layer-{layer_key}")),
    )
}

/// Face identity for one face entity inside `def_key`.
pub(crate) fn face_id(def_key: u64, face_entity_id: u64) -> FaceId {
    let key = IdentityKey::encode_key_text(&format!("d{def_key}-f{face_entity_id}"));
    FaceId::compose(&cadmpeg_ir::identity_namespace!("skp", "geom", "face"), key)
}

/// Planar surface identity backing one face inside `def_key`.
pub(crate) fn surface_id(def_key: u64, face_entity_id: u64) -> SurfaceId {
    let key = IdentityKey::encode_key_text(&format!("d{def_key}-f{face_entity_id}"));
    SurfaceId::compose(
        &cadmpeg_ir::identity_namespace!("skp", "geom", "surface"),
        key,
    )
}

/// Loop identity for loop `loop_ordinal` (`0` = outer, `1..` = inner) on a face.
pub(crate) fn loop_id(def_key: u64, face_entity_id: u64, loop_ordinal: u32) -> LoopId {
    let key =
        IdentityKey::encode_key_text(&format!("d{def_key}-f{face_entity_id}-l{loop_ordinal}"));
    LoopId::compose(&cadmpeg_ir::identity_namespace!("skp", "geom", "loop"), key)
}

/// Coedge identity for coedge `coedge_ordinal` within one face loop.
pub(crate) fn coedge_id(
    def_key: u64,
    face_entity_id: u64,
    loop_ordinal: u32,
    coedge_ordinal: u32,
) -> CoedgeId {
    let key = IdentityKey::encode_key_text(&format!(
        "d{def_key}-f{face_entity_id}-l{loop_ordinal}-c{coedge_ordinal}"
    ));
    CoedgeId::compose(
        &cadmpeg_ir::identity_namespace!("skp", "geom", "coedge"),
        key,
    )
}

/// Edge identity for one edge entity inside `def_key`.
pub(crate) fn edge_id(def_key: u64, edge_entity_id: u64) -> EdgeId {
    let key = IdentityKey::encode_key_text(&format!("d{def_key}-e{edge_entity_id}"));
    EdgeId::compose(&cadmpeg_ir::identity_namespace!("skp", "geom", "edge"), key)
}

/// Curve identity for one edge carrier or curve entity inside `def_key`.
pub(crate) fn curve_id(def_key: u64, edge_or_curve_entity_id: u64) -> CurveId {
    let key = IdentityKey::encode_key_text(&format!("d{def_key}-k{edge_or_curve_entity_id}"));
    CurveId::compose(
        &cadmpeg_ir::identity_namespace!("skp", "geom", "curve"),
        key,
    )
}

/// Vertex identity for one vertex entity inside `def_key`.
pub(crate) fn vertex_id(def_key: u64, vertex_entity_id: u64) -> VertexId {
    let key = IdentityKey::encode_key_text(&format!("d{def_key}-v{vertex_entity_id}"));
    VertexId::compose(
        &cadmpeg_ir::identity_namespace!("skp", "geom", "vertex"),
        key,
    )
}

/// Point identity for one vertex or guide point inside `def_key`.
pub(crate) fn point_id(def_key: u64, entity_id: u64) -> PointId {
    let key = IdentityKey::encode_key_text(&format!("d{def_key}-pt{entity_id}"));
    PointId::compose(
        &cadmpeg_ir::identity_namespace!("skp", "geom", "point"),
        key,
    )
}

/// Appearance identity for a material entity.
pub(crate) fn appearance_id(material_entity_id: u64) -> AppearanceId {
    AppearanceId::compose(
        &cadmpeg_ir::identity_namespace!("skp", "mat", "appearance"),
        material_entity_id,
    )
}

/// Appearance identity for a plain RGBA color (such as default face or tag color).
pub(crate) fn color_appearance_id(rgba: [u8; 4]) -> AppearanceId {
    let hex = format!(
        "{:02x}{:02x}{:02x}{:02x}",
        rgba[0], rgba[1], rgba[2], rgba[3]
    );
    AppearanceId::compose(
        &cadmpeg_ir::identity_namespace!("skp", "color", "appearance"),
        IdentityKey::encode_key_text(&hex),
    )
}

/// Appearance binding identity for a face side, edge, or occurrence target.
pub(crate) fn appearance_binding_id(
    target_kind: &str,
    def_key: u64,
    target_entity_id: u64,
    side: &str,
) -> AppearanceBindingId {
    let key = IdentityKey::encode_key_text(&format!(
        "{target_kind}-d{def_key}-e{target_entity_id}-{side}"
    ));
    AppearanceBindingId::compose(
        &cadmpeg_ir::identity_namespace!("skp", "mat", "appearance-binding"),
        key,
    )
}

/// Attribute identity for one dictionary attached to an owner entity.
pub(crate) fn attribute_id(scope: &str, owner_entity_id: u64, dict_name: &str) -> AttributeId {
    let key = IdentityKey::encode_key_text(&format!("{scope}-{owner_entity_id}-{dict_name}"));
    AttributeId::compose(
        &cadmpeg_ir::identity_namespace!("skp", "attr", "attribute"),
        key,
    )
}

/// PMI identity for a text note or dimension entity inside `def_key`.
pub(crate) fn pmi_id(kind: &str, def_key: u64, entity_id: u64) -> PmiId {
    let key = IdentityKey::encode_key_text(&format!("{kind}-d{def_key}-e{entity_id}"));
    PmiId::compose(&cadmpeg_ir::identity_namespace!("skp", "note", "pmi"), key)
}

/// Native record identity for auxiliary entities retained without a neutral slot.
pub(crate) fn native_id(
    kind: &str,
    scope_key: u64,
    entity_id: u64,
) -> Result<NativeId, IdentityError> {
    let key = IdentityKey::encode_key_text(&format!("{kind}-s{scope_key}-e{entity_id}"));
    let identity = Identity::compose(
        &cadmpeg_ir::identity_namespace!("skp", "native", "record"),
        key,
    );
    NativeId::mint(identity.as_str())
}

/// Drawing identity for a scene/page view.
pub(crate) fn drawing_id(scene_entity_id: u64) -> DrawingId {
    DrawingId::compose(
        &cadmpeg_ir::identity_namespace!("skp", "scene", "drawing"),
        scene_entity_id,
    )
}

/// Drawing identity for the model camera view.
pub(crate) fn model_camera_drawing_id() -> DrawingId {
    DrawingId::compose(
        &cadmpeg_ir::identity_namespace!("skp", "model", "drawing"),
        cadmpeg_ir::identity_key!("camera"),
    )
}

/// Container identity for datums (guides, section planes, axes) in `def_key`.
pub(crate) fn datum_container_id(def_key: u64) -> Option<ContainerId> {
    let key = IdentityKey::encode_key_text(&format!("notes-datums-d{def_key}"));
    let raw = Identity::compose(
        &cadmpeg_ir::identity_namespace!("skp", "note", "container"),
        key,
    );
    ContainerId::mint(raw.as_str()).ok()
}

/// Feature identity for a datum (guide, section plane, or axes) in `def_key`.
pub(crate) fn datum_feature_id(kind: &str, def_key: u64, entity_id: u64) -> FeatureId {
    let key = IdentityKey::encode_key_text(&format!("{kind}-d{def_key}-e{entity_id}"));
    FeatureId::compose(
        &cadmpeg_ir::identity_namespace!("skp", "note", "feature"),
        key,
    )
}

#[cfg(test)]
mod tests {
    use cadmpeg_ir::ids::is_valid_identity;

    use super::*;

    #[test]
    fn composed_ids_follow_canonical_grammar_and_are_stable() {
        let checks = [
            root_definition_id().as_str().to_owned(),
            preview_asset_id().as_str().to_owned(),
            texture_asset_id(42, "diffuse").as_str().to_owned(),
            definition_id(0).as_str().to_owned(),
            definition_id(100).as_str().to_owned(),
            occurrence_id(0, 7).as_str().to_owned(),
            body_id(0, 12).as_str().to_owned(),
            region_id(0, 12).as_str().to_owned(),
            shell_id(0, 12).as_str().to_owned(),
            hidden_layer_id().as_str().to_owned(),
            folder_layer_id(5).as_str().to_owned(),
            tag_layer_id(8).as_str().to_owned(),
            layer_appearance_binding_id("t8").as_str().to_owned(),
            face_id(0, 12).as_str().to_owned(),
            surface_id(0, 12).as_str().to_owned(),
            loop_id(0, 12, 0).as_str().to_owned(),
            coedge_id(0, 12, 0, 3).as_str().to_owned(),
            edge_id(0, 9).as_str().to_owned(),
            curve_id(0, 15).as_str().to_owned(),
            vertex_id(0, 4).as_str().to_owned(),
            point_id(0, 4).as_str().to_owned(),
            appearance_id(33).as_str().to_owned(),
            color_appearance_id([0x12, 0x34, 0x56, 0xFF])
                .as_str()
                .to_owned(),
            appearance_binding_id("face", 0, 12, "front")
                .as_str()
                .to_owned(),
            attribute_id("model", 0, "GeoReference").as_str().to_owned(),
            pmi_id("text", 0, 88).as_str().to_owned(),
            native_id("guide", 0, 91)
                .expect("valid native id")
                .as_str()
                .to_owned(),
            drawing_id(200).as_str().to_owned(),
            model_camera_drawing_id().as_str().to_owned(),
            datum_container_id(0)
                .expect("valid datum container id")
                .as_str()
                .to_owned(),
            datum_feature_id("section", 0, 77).as_str().to_owned(),
        ];
        for id in &checks {
            assert!(is_valid_identity(id), "invalid identity: {id}");
        }
        assert_eq!(definition_id(0), root_definition_id());
        assert_eq!(body_id(0, 12), body_id(0, 12));
        assert_eq!(parse_body_def_key(&body_id(42, 12)), Some(42));
        assert_eq!(parse_body_def_key(&body_id(0, 12)), Some(0));
        assert_ne!(face_id(0, 12), face_id(1, 12));
    }
}
