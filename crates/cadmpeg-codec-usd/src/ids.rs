// SPDX-License-Identifier: Apache-2.0
//! Identities of the IR entities a layer decodes to.
//!
//! Every identity is `usd:stage:<kind>#<key>`. Occurrence keys are stage
//! prim paths. Definition keys are stage prim paths, or for the content of
//! an instance prototype, the prototype ordinal and the path relative to the
//! instance. Geometry keys extend the definition key, so one definition
//! names the same entities in every decode.

use cadmpeg_ir::ids::TessellationId;
use cadmpeg_ir::ids::{
    AppearanceBindingId, AppearanceId, BodyId, CoedgeId, CurveId, EdgeId, FaceId, Identity,
    IdentityKey, LoopId, OccurrenceId, PcurveId, PointId, ProceduralSurfaceId, ProductDefinitionId,
    RegionId, ShellId, SurfaceId, VertexId,
};

fn key(text: &str) -> IdentityKey {
    IdentityKey::encode_segment(text)
}

fn end_key(definition: &str, ordinal: usize, end: usize) -> IdentityKey {
    key(definition).colon(ordinal).colon(end)
}

pub(crate) fn definition(definition: &str) -> ProductDefinitionId {
    ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("usd", "stage", "definition"),
        key(definition),
    )
}

pub(crate) fn stage() -> ProductDefinitionId {
    ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("usd", "stage", "root"),
        cadmpeg_ir::identity_key!("stage"),
    )
}

pub(crate) fn external_definition(asset: &str, prim_path: Option<&str>) -> ProductDefinitionId {
    ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("usd", "stage", "external"),
        key(&format!("@{asset}@{}", prim_path.unwrap_or_default())),
    )
}

pub(crate) fn occurrence(path: &str) -> OccurrenceId {
    OccurrenceId::compose(
        &cadmpeg_ir::identity_namespace!("usd", "stage", "occurrence"),
        key(path),
    )
}

pub(crate) fn external_occurrence(path: &str, ordinal: usize) -> OccurrenceId {
    OccurrenceId::compose(
        &cadmpeg_ir::identity_namespace!("usd", "stage", "occurrence"),
        key(path).colon(key(&format!("arc{ordinal}"))),
    )
}

pub(crate) fn body(definition: &str) -> BodyId {
    BodyId::compose(
        &cadmpeg_ir::identity_namespace!("usd", "stage", "body"),
        key(definition),
    )
}

pub(crate) fn region(definition: &str) -> RegionId {
    RegionId::compose(
        &cadmpeg_ir::identity_namespace!("usd", "stage", "region"),
        key(definition),
    )
}

pub(crate) fn shell(definition: &str) -> ShellId {
    ShellId::compose(
        &cadmpeg_ir::identity_namespace!("usd", "stage", "shell"),
        key(definition),
    )
}

pub(crate) fn face(definition: &str) -> FaceId {
    FaceId::compose(
        &cadmpeg_ir::identity_namespace!("usd", "stage", "face"),
        key(definition),
    )
}

pub(crate) fn surface(definition: &str) -> SurfaceId {
    SurfaceId::compose(
        &cadmpeg_ir::identity_namespace!("usd", "stage", "surface"),
        key(definition),
    )
}

pub(crate) fn tessellation(definition: &str) -> TessellationId {
    TessellationId::compose(
        &cadmpeg_ir::identity_namespace!("usd", "stage", "tessellation"),
        key(definition),
    )
}

pub(crate) fn curve(definition: &str, ordinal: usize) -> CurveId {
    CurveId::compose(
        &cadmpeg_ir::identity_namespace!("usd", "stage", "curve"),
        key(definition).colon(ordinal),
    )
}

pub(crate) fn edge(definition: &str, ordinal: usize) -> EdgeId {
    EdgeId::compose(
        &cadmpeg_ir::identity_namespace!("usd", "stage", "edge"),
        key(definition).colon(ordinal),
    )
}

pub(crate) fn vertex(definition: &str, ordinal: usize, end: usize) -> VertexId {
    VertexId::compose(
        &cadmpeg_ir::identity_namespace!("usd", "stage", "vertex"),
        end_key(definition, ordinal, end),
    )
}

pub(crate) fn point(definition: &str, ordinal: usize, end: usize) -> PointId {
    PointId::compose(
        &cadmpeg_ir::identity_namespace!("usd", "stage", "point"),
        end_key(definition, ordinal, end),
    )
}

pub(crate) fn asset(name: &str, ordinal: usize) -> cadmpeg_ir::assets::AssetId {
    let name = key(name);
    cadmpeg_ir::assets::AssetId::compose(
        &cadmpeg_ir::identity_namespace!("usd", "stage", "asset"),
        if ordinal == 0 {
            name
        } else {
            name.colon(ordinal)
        },
    )
}

pub(crate) fn appearance(path: &str) -> AppearanceId {
    AppearanceId::compose(
        &cadmpeg_ir::identity_namespace!("usd", "stage", "appearance"),
        key(path),
    )
}

pub(crate) fn subset_binding(definition: &str, subset: &str) -> AppearanceBindingId {
    AppearanceBindingId::compose(
        &cadmpeg_ir::identity_namespace!("usd", "stage", "subset-binding"),
        key(definition).colon(key(subset)),
    )
}

pub(crate) fn appearance_binding(definition: &str) -> AppearanceBindingId {
    AppearanceBindingId::compose(
        &cadmpeg_ir::identity_namespace!("usd", "stage", "appearance-binding"),
        key(definition),
    )
}

fn brep_key(definition: &str, group: &str, ordinal: usize) -> IdentityKey {
    key(definition).colon(key(group)).colon(ordinal)
}

/// The identity of each record kind of a B-rep (spec §11.5, §17).
pub(crate) mod brep {
    use super::{
        brep_key, CoedgeId, CurveId, EdgeId, FaceId, LoopId, PcurveId, PointId,
        ProceduralSurfaceId, RegionId, ShellId, SurfaceId, VertexId,
    };

    fn tagged_key(
        definition: &str,
        prefix: &str,
        tag: impl std::fmt::Display,
        ordinal: usize,
    ) -> super::IdentityKey {
        brep_key(definition, &format!("{prefix}-{tag}"), ordinal)
    }

    pub(crate) fn point(definition: &str, vertex: usize) -> PointId {
        PointId::compose(
            &cadmpeg_ir::identity_namespace!("usd", "stage", "point"),
            brep_key(definition, "vertex", vertex),
        )
    }

    pub(crate) fn vertex(definition: &str, vertex: usize) -> VertexId {
        VertexId::compose(
            &cadmpeg_ir::identity_namespace!("usd", "stage", "vertex"),
            brep_key(definition, "vertex", vertex),
        )
    }

    pub(crate) fn edge(definition: &str, edge: usize) -> EdgeId {
        EdgeId::compose(
            &cadmpeg_ir::identity_namespace!("usd", "stage", "edge"),
            brep_key(definition, "edge", edge),
        )
    }

    pub(crate) fn curve(definition: &str, catalog: &str, curve: usize) -> CurveId {
        CurveId::compose(
            &cadmpeg_ir::identity_namespace!("usd", "stage", "curve"),
            tagged_key(definition, "curve3d", catalog, curve),
        )
    }

    pub(crate) fn surface(definition: &str, catalog: &str, surface: usize) -> SurfaceId {
        SurfaceId::compose(
            &cadmpeg_ir::identity_namespace!("usd", "stage", "surface"),
            tagged_key(definition, "surface", catalog, surface),
        )
    }

    pub(crate) fn pcurve(definition: &str, catalog: &str, pcurve: usize) -> PcurveId {
        PcurveId::compose(
            &cadmpeg_ir::identity_namespace!("usd", "stage", "pcurve"),
            tagged_key(definition, "pcurve", catalog, pcurve),
        )
    }

    pub(crate) fn construction(definition: &str, surface: usize) -> ProceduralSurfaceId {
        ProceduralSurfaceId::compose(
            &cadmpeg_ir::identity_namespace!("usd", "stage", "construction"),
            brep_key(definition, "surface-analytic", surface),
        )
    }

    pub(crate) fn pole_pcurve(definition: &str, loop_: usize, pole: usize) -> PcurveId {
        PcurveId::compose(
            &cadmpeg_ir::identity_namespace!("usd", "stage", "pcurve"),
            tagged_key(definition, "pole", loop_, pole),
        )
    }

    pub(crate) fn coedge(definition: &str, oriented_edge: usize) -> CoedgeId {
        CoedgeId::compose(
            &cadmpeg_ir::identity_namespace!("usd", "stage", "coedge"),
            brep_key(definition, "orientedEdge", oriented_edge),
        )
    }

    pub(crate) fn loop_(definition: &str, loop_: usize) -> LoopId {
        LoopId::compose(
            &cadmpeg_ir::identity_namespace!("usd", "stage", "loop"),
            brep_key(definition, "loop", loop_),
        )
    }

    pub(crate) fn face(definition: &str, face: usize) -> FaceId {
        FaceId::compose(
            &cadmpeg_ir::identity_namespace!("usd", "stage", "face"),
            brep_key(definition, "face", face),
        )
    }

    pub(crate) fn shell(definition: &str, shell: usize) -> ShellId {
        ShellId::compose(
            &cadmpeg_ir::identity_namespace!("usd", "stage", "shell"),
            brep_key(definition, "shell", shell),
        )
    }

    pub(crate) fn region(definition: &str, region: usize) -> RegionId {
        RegionId::compose(
            &cadmpeg_ir::identity_namespace!("usd", "stage", "region"),
            brep_key(definition, "region", region),
        )
    }
}

pub(crate) fn joint(path: &str) -> cadmpeg_ir::products::JointId {
    cadmpeg_ir::products::JointId::compose(
        &cadmpeg_ir::identity_namespace!("usd", "stage", "joint"),
        key(path),
    )
}

pub(crate) fn joint_feature(path: &str) -> cadmpeg_ir::design::ids::FeatureId {
    cadmpeg_ir::design::ids::FeatureId::compose(
        &cadmpeg_ir::identity_namespace!("usd", "stage", "joint"),
        key(path),
    )
}

pub(crate) fn joint_group() -> cadmpeg_ir::design::ids::ContainerId {
    cadmpeg_ir::design::ids::ContainerId::from(cadmpeg_ir::ids::Identity::compose(
        &cadmpeg_ir::identity_namespace!("usd", "stage", "container"),
        cadmpeg_ir::identity_key!("joints"),
    ))
}

pub(crate) fn physical_material(path: &str) -> cadmpeg_ir::ids::PhysicalMaterialId {
    cadmpeg_ir::ids::PhysicalMaterialId::compose(
        &cadmpeg_ir::identity_namespace!("usd", "stage", "physical-material"),
        key(path),
    )
}

pub(crate) fn mass_properties(path: &str) -> cadmpeg_ir::ids::MassPropertiesId {
    cadmpeg_ir::ids::MassPropertiesId::compose(
        &cadmpeg_ir::identity_namespace!("usd", "stage", "mass"),
        key(path),
    )
}

pub(crate) fn rigid_body(path: &str) -> cadmpeg_ir::ids::RigidBodyId {
    cadmpeg_ir::ids::RigidBodyId::compose(
        &cadmpeg_ir::identity_namespace!("usd", "stage", "rigid-body"),
        key(path),
    )
}

pub(crate) fn collider(path: &str) -> cadmpeg_ir::ids::ColliderId {
    cadmpeg_ir::ids::ColliderId::compose(
        &cadmpeg_ir::identity_namespace!("usd", "stage", "collider"),
        key(path),
    )
}

pub(crate) fn articulation(path: &str) -> cadmpeg_ir::ids::ArticulationId {
    cadmpeg_ir::ids::ArticulationId::compose(
        &cadmpeg_ir::identity_namespace!("usd", "stage", "articulation"),
        key(path),
    )
}

pub(crate) fn physics_scene(path: &str) -> cadmpeg_ir::ids::PhysicsSceneId {
    cadmpeg_ir::ids::PhysicsSceneId::compose(
        &cadmpeg_ir::identity_namespace!("usd", "stage", "physics-scene"),
        key(path),
    )
}

pub(crate) fn solver_settings(path: &str, schema: &str) -> cadmpeg_ir::ids::SolverSettingsId {
    cadmpeg_ir::ids::SolverSettingsId::compose(
        &cadmpeg_ir::identity_namespace!("usd", "stage", "solver-settings"),
        key(&format!("{path}.{schema}")),
    )
}

/// The identity of the record of a design prim of type `type_name`. A
/// `CadmpegDesign` prim and a name table have none.
pub(crate) fn design(type_name: &str, path: &str) -> Option<Identity> {
    use crate::design::{FEATURE, HISTORY, PARAMETER, RECORD, SKETCH};
    let namespace = match type_name {
        HISTORY => cadmpeg_ir::identity_namespace!("usd", "design", "container"),
        FEATURE => cadmpeg_ir::identity_namespace!("usd", "design", "feature"),
        PARAMETER => cadmpeg_ir::identity_namespace!("usd", "design", "parameter"),
        SKETCH => cadmpeg_ir::identity_namespace!("usd", "design", "sketch"),
        RECORD => cadmpeg_ir::identity_namespace!("usd", "design", "record"),
        _ => return None,
    };
    Some(Identity::compose(&namespace, key(path)))
}

/// The kind of the identity of the record of a design prim of type
/// `type_name`, for each type whose prim states a source identity.
pub(crate) fn sourced_kind(type_name: &str) -> Option<&'static str> {
    use crate::design::{FEATURE, HISTORY, PARAMETER, SKETCH};
    Some(match type_name {
        HISTORY => "container",
        FEATURE => "feature",
        PARAMETER => "parameter",
        SKETCH => "sketch",
        _ => return None,
    })
}

/// The format, the scope, the kind and the key of `id`, when a format other
/// than USD issued it. An identity of USD follows from the prim path, so a
/// layer does not state it.
pub(crate) fn foreign(id: &str) -> Option<(&str, &str, &str, &str)> {
    if !cadmpeg_ir::ids::is_valid_identity(id) {
        return None;
    }
    let (namespace, key) = id.split_once('#')?;
    let mut parts = namespace.split(':');
    let (format, scope, kind) = (parts.next()?, parts.next()?, parts.next()?);
    (parts.next().is_none() && format != "usd").then_some((format, scope, kind, key))
}

/// The identity of the entity or the constraint at `place` of the sketch at
/// `path`.
pub(crate) fn sketch_part(kind: &str, path: &str, place: usize) -> Identity {
    let namespace = if kind == crate::design::CONSTRAINT {
        cadmpeg_ir::identity_namespace!("usd", "design", "sketch-constraint")
    } else {
        cadmpeg_ir::identity_namespace!("usd", "design", "sketch-entity")
    };
    Identity::compose(&namespace, key(path).colon(key(&place.to_string())))
}

/// The identity of a reference to a part of `path` that is no record.
pub(crate) fn unresolved(path: &str) -> Identity {
    Identity::compose(
        &cadmpeg_ir::identity_namespace!("usd", "design", "unresolved"),
        key(path),
    )
}
