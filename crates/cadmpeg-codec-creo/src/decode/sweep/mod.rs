// SPDX-License-Identifier: Apache-2.0
//! Extrusion and revolution surface and B-rep transfer from resolved sketches.

pub(super) mod circular;
pub(super) mod extent;
pub(super) mod extrusion_brep;
pub(super) mod generator;
pub(super) mod nurbs;
pub(super) mod pcurves;
pub(super) mod planes;
pub(super) mod profiles;
pub(super) mod revolution_brep;
pub(super) mod revolution_cap;
pub(super) mod revolution_carriers;
pub(super) mod stated;
pub(super) mod surfaces;

pub(in crate::decode) fn feature_brep_identity<I>(
    namespace: &cadmpeg_ir::ids::IdentityNamespace,
    feature_id: u32,
    suffix: impl std::fmt::Display,
) -> Result<I, cadmpeg_core::CodecError>
where
    I: TryFrom<String, Error = cadmpeg_ir::ids::IdentityError>,
{
    crate::identity::compose_checked(namespace, format_args!("{feature_id}:{suffix}"))
}
