// SPDX-License-Identifier: Apache-2.0
//! The mesh formats and the dialects that their readers name and their
//! writers write.

use cadmpeg_core::dialect::DialectId;
use cadmpeg_core::target::TargetDescriptor;
use cadmpeg_ir::ids::IdentityNamespace;

#[path = "dialect/dae_ids.rs"]
pub(crate) mod dae_ids;
#[path = "dialect/gltf_ids.rs"]
pub(crate) mod gltf_ids;
#[path = "dialect/obj_ids.rs"]
pub(crate) mod obj_ids;
#[path = "dialect/off_ids.rs"]
pub(crate) mod off_ids;
#[path = "dialect/ply_ids.rs"]
pub(crate) mod ply_ids;
#[path = "dialect/stl_ids.rs"]
pub(crate) mod stl_ids;
#[path = "dialect/threemf_ids.rs"]
pub(crate) mod threemf_ids;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MeshFormat {
    Stl,
    Obj,
    ThreeMf,
    Ply,
    Off,
    Gltf,
    Collada,
}

const fn target(id: DialectId, aliases: &'static [&'static str]) -> TargetDescriptor {
    TargetDescriptor { id, aliases }
}

pub(crate) const STL_TARGETS: &[TargetDescriptor] = &[
    target(stl_ids::STL_BINARY, &[]),
    target(stl_ids::STL_ASCII, &[]),
];
pub(crate) const OBJ_TARGETS: &[TargetDescriptor] = &[target(obj_ids::OBJ_POLYGONS, &[])];
pub(crate) const THREEMF_TARGETS: &[TargetDescriptor] = &[target(threemf_ids::THREEMF_CORE, &[])];
pub(crate) const PLY_TARGETS: &[TargetDescriptor] =
    &[target(ply_ids::PLY_BINARY_LITTLE_ENDIAN, &[])];
pub(crate) const OFF_TARGETS: &[TargetDescriptor] = &[target(off_ids::OFF_ASCII, &[])];

macro_rules! namespaces {
    ($format:literal, $kind:expr) => {
        match $kind {
            RecordKind::Definition => {
                cadmpeg_ir::identity_namespace!($format, "model", "product-definition")
            }
            RecordKind::Mesh => cadmpeg_ir::identity_namespace!($format, "model", "mesh"),
        }
    };
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum RecordKind {
    Definition,
    Mesh,
}

impl MeshFormat {
    pub(crate) fn namespace(self, kind: RecordKind) -> IdentityNamespace {
        match self {
            Self::Stl => namespaces!("stl", kind),
            Self::Obj => namespaces!("obj", kind),
            Self::ThreeMf => namespaces!("3mf", kind),
            Self::Ply => namespaces!("ply", kind),
            Self::Off => namespaces!("off", kind),
            Self::Gltf => namespaces!("gltf", kind),
            Self::Collada => namespaces!("dae", kind),
        }
    }
}
