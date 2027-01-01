// SPDX-License-Identifier: Apache-2.0
//! Checked identity namespaces used by the Creo decoder, and the row
//! uniqueness a namespace identity depends on.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::fmt::Display;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::{CurveId, IdentityError, IdentityNamespace};
use cadmpeg_ir::SourceObjectAssociation;

pub(crate) fn section_namespace(name: &str) -> Option<IdentityNamespace> {
    match name {
        "VisibGeom" => Some(cadmpeg_ir::identity_namespace!(
            "creo",
            "VisibGeom",
            "section"
        )),
        "NovisGeom" => Some(cadmpeg_ir::identity_namespace!(
            "creo",
            "NovisGeom",
            "section"
        )),
        "ActDatums" => Some(cadmpeg_ir::identity_namespace!(
            "creo",
            "ActDatums",
            "section"
        )),
        "DEPDB_DATA" => Some(cadmpeg_ir::identity_namespace!(
            "creo",
            "DEPDB_DATA",
            "section"
        )),
        "NeuPrtSld" => Some(cadmpeg_ir::identity_namespace!(
            "creo",
            "NeuPrtSld",
            "section"
        )),
        "MdlRefInfo" => Some(cadmpeg_ir::identity_namespace!(
            "creo",
            "MdlRefInfo",
            "section"
        )),
        "THMB_IMG_MAIN" => Some(cadmpeg_ir::identity_namespace!(
            "creo",
            "THMB_IMG_MAIN",
            "section"
        )),
        _ => None,
    }
}

/// The text of the identity of the record `key` in `namespace`.
pub(crate) fn text(namespace: &IdentityNamespace, key: impl Display) -> String {
    format!(
        "{}:{}:{}#{key}",
        namespace.format(),
        namespace.scope(),
        namespace.kind()
    )
}

pub(crate) fn compose_checked<I>(
    namespace: &IdentityNamespace,
    key: impl Display,
) -> Result<I, CodecError>
where
    I: TryFrom<String, Error = IdentityError>,
{
    I::try_from(text(namespace, key))
        .map_err(|_| CodecError::malformed("generated Creo identity is invalid"))
}

pub(crate) fn copy_checked_id<I>(source: &str) -> Result<I, CodecError>
where
    I: TryFrom<String, Error = IdentityError>,
{
    I::try_from(source.to_owned())
        .map_err(|_| CodecError::malformed("copied Creo identity is invalid"))
}

pub(crate) fn source_object(object: impl Display) -> Result<SourceObjectAssociation, CodecError> {
    Ok(SourceObjectAssociation::new(
        cadmpeg_ir::codec_id!("creo"),
        NonBlankString::new(object.to_string())
            .ok_or_else(|| CodecError::malformed("source object_id must not be empty"))?,
    ))
}

pub(crate) fn uniquely_identified_rows<T>(rows: &[T], id: impl Fn(&T) -> u32) -> Vec<&T> {
    let unique = cadmpeg_core::decode::unique_keys(rows.iter().map(&id));
    rows.iter()
        .filter(|row| unique.contains(&id(row)))
        .collect()
}

pub(crate) fn matches_numbered_identity(actual: &str, prefix: &str, number: u32) -> bool {
    let Some(suffix) = actual.strip_prefix(prefix) else {
        return false;
    };
    let mut digits = 1_usize;
    let mut remaining = number;
    while remaining >= 10 {
        remaining /= 10;
        let Some(next) = digits.checked_add(1) else {
            return false;
        };
        digits = next;
    }
    suffix.len() == digits && suffix.parse::<u32>().ok() == Some(number)
}

pub(crate) fn numbered_identity(actual: &str, prefix: &str) -> Option<u32> {
    let number = actual.strip_prefix(prefix)?.parse::<u32>().ok()?;
    matches_numbered_identity(actual, prefix, number).then_some(number)
}

pub(crate) const VISIBGEOM_BODY: IdentityNamespace =
    cadmpeg_ir::identity_namespace!("creo", "visibgeom", "body");
pub(crate) const VISIBGEOM_COEDGE: IdentityNamespace =
    cadmpeg_ir::identity_namespace!("creo", "visibgeom", "coedge");
pub(crate) const VISIBGEOM_CURVE: IdentityNamespace =
    cadmpeg_ir::identity_namespace!("creo", "visibgeom", "curve");
pub(crate) const VISIBGEOM_EDGE: IdentityNamespace =
    cadmpeg_ir::identity_namespace!("creo", "visibgeom", "edge");
pub(crate) const VISIBGEOM_FACE: IdentityNamespace =
    cadmpeg_ir::identity_namespace!("creo", "visibgeom", "face");
pub(crate) const VISIBGEOM_LOOP: IdentityNamespace =
    cadmpeg_ir::identity_namespace!("creo", "visibgeom", "loop");
pub(crate) const VISIBGEOM_POINT: IdentityNamespace =
    cadmpeg_ir::identity_namespace!("creo", "visibgeom", "point");
pub(crate) const VISIBGEOM_PCURVE: IdentityNamespace =
    cadmpeg_ir::identity_namespace!("creo", "visibgeom", "pcurve");
pub(crate) const VISIBGEOM_REGION: IdentityNamespace =
    cadmpeg_ir::identity_namespace!("creo", "visibgeom", "region");
pub(crate) const VISIBGEOM_SHELL: IdentityNamespace =
    cadmpeg_ir::identity_namespace!("creo", "visibgeom", "shell");
pub(crate) const VISIBGEOM_SURFACE: IdentityNamespace =
    cadmpeg_ir::identity_namespace!("creo", "visibgeom", "surface");
pub(crate) const VISIBGEOM_VERTEX: IdentityNamespace =
    cadmpeg_ir::identity_namespace!("creo", "visibgeom", "vertex");

pub(crate) const NOVISGEOM_SURFACE: IdentityNamespace =
    cadmpeg_ir::identity_namespace!("creo", "novisgeom", "surface");
pub(crate) const NOVISGEOM_CURVE: IdentityNamespace =
    cadmpeg_ir::identity_namespace!("creo", "novisgeom", "curve");
pub(crate) const NOVISGEOM_EDGE: IdentityNamespace =
    cadmpeg_ir::identity_namespace!("creo", "novisgeom", "edge");
pub(crate) const ACTDATUM_SURFACE: IdentityNamespace =
    cadmpeg_ir::identity_namespace!("creo", "actdatums", "surface");

pub(crate) const MODEL_FEATURE: IdentityNamespace =
    cadmpeg_ir::identity_namespace!("creo", "model", "feature");
pub(crate) const MODEL_OCCURRENCE: IdentityNamespace =
    cadmpeg_ir::identity_namespace!("creo", "model", "occurrence");
pub(crate) const MODEL_PRODUCT_DEFINITION: IdentityNamespace =
    cadmpeg_ir::identity_namespace!("creo", "model", "product_definition");
pub(crate) const MODEL_SKETCH_FEATURE: IdentityNamespace =
    cadmpeg_ir::identity_namespace!("creo", "model", "sketch_feature");

pub(crate) const FEATURE_EXTRUSION: IdentityNamespace =
    cadmpeg_ir::identity_namespace!("creo", "feature", "extrusion");
pub(crate) const FEATURE_REVOLUTION: IdentityNamespace =
    cadmpeg_ir::identity_namespace!("creo", "feature", "revolution");
pub(crate) const FEATURE_EXTRUSION_CONSTRUCTION: IdentityNamespace =
    cadmpeg_ir::identity_namespace!("creo", "feature", "extrusion_construction");
pub(crate) const FEATURE_EXTRUSION_DIRECTRIX: IdentityNamespace =
    cadmpeg_ir::identity_namespace!("creo", "feature", "extrusion_directrix");
pub(crate) const FEATURE_EXTRUSION_VERTEX_ORBIT: IdentityNamespace =
    cadmpeg_ir::identity_namespace!("creo", "feature", "extrusion_vertex_orbit");
pub(crate) const FEATURE_REVOLUTION_CONSTRUCTION: IdentityNamespace =
    cadmpeg_ir::identity_namespace!("creo", "feature", "revolution_construction");
pub(crate) const FEATURE_REVOLUTION_SURFACE: IdentityNamespace =
    cadmpeg_ir::identity_namespace!("creo", "feature", "revolution_surface");
pub(crate) const FEATURE_REVOLUTION_VERTEX_ORBIT: IdentityNamespace =
    cadmpeg_ir::identity_namespace!("creo", "feature", "revolution_vertex_orbit");

pub(crate) const DEPDB_CURVE_EXPRESSION_FEATURE: IdentityNamespace =
    cadmpeg_ir::identity_namespace!("creo", "depdb", "curve_expression_feature");
pub(crate) const DEPDB_CURVE_EXPRESSION_PARAMETER: IdentityNamespace =
    cadmpeg_ir::identity_namespace!("creo", "depdb", "curve_expression_parameter");
pub(crate) const DEPDB_CURVE_EXPRESSION_CURVE: IdentityNamespace =
    cadmpeg_ir::identity_namespace!("creo", "depdb", "curve_expression_curve");
pub(crate) const DEPDB_CURVE_EXPRESSION_HELIX: IdentityNamespace =
    cadmpeg_ir::identity_namespace!("creo", "depdb", "curve_expression_helix");

pub(crate) const FEATDEFS_SAVED_SPLINE: IdentityNamespace =
    cadmpeg_ir::identity_namespace!("creo", "featdefs", "saved_spline");
pub(crate) const FEATDEFS_SAVED_SPLINE_CURVE: IdentityNamespace =
    cadmpeg_ir::identity_namespace!("creo", "featdefs", "saved_spline_curve");
pub(crate) const FEATDEFS_SAVED_DUMMY: IdentityNamespace =
    cadmpeg_ir::identity_namespace!("creo", "featdefs", "saved_dummy");
pub(crate) const FEATDEFS_SECTION_CURVE: IdentityNamespace =
    cadmpeg_ir::identity_namespace!("creo", "featdefs", "section_curve");

pub(crate) const MDL_REF_INFO_ARC_Z: IdentityNamespace =
    cadmpeg_ir::identity_namespace!("creo", "mdl_ref_info", "arc_z");
pub(crate) const MDL_REF_INFO_CONIC: IdentityNamespace =
    cadmpeg_ir::identity_namespace!("creo", "mdl_ref_info", "conic");
pub(crate) const MDL_REF_INFO_LINE: IdentityNamespace =
    cadmpeg_ir::identity_namespace!("creo", "mdl_ref_info", "line");
pub(crate) const MDL_REF_INFO_LINE3D: IdentityNamespace =
    cadmpeg_ir::identity_namespace!("creo", "mdl_ref_info", "line3d");

pub(crate) const CROSS_SECTION_GEOMETRY_SURFACE: IdentityNamespace =
    cadmpeg_ir::identity_namespace!("creo", "cross_section_geometry", "surface");

pub(crate) const VISIBGEOM_SURFACE_DIRECTRIX: IdentityNamespace =
    cadmpeg_ir::identity_namespace!("creo", "visibgeom", "surface_directrix");
pub(crate) const VISIBGEOM_SURFACE_EXTRUSION: IdentityNamespace =
    cadmpeg_ir::identity_namespace!("creo", "visibgeom", "surface_extrusion");
pub(crate) const VISIBGEOM_TABULATED_DIRECTRIX: IdentityNamespace =
    cadmpeg_ir::identity_namespace!("creo", "visibgeom", "tabulated_directrix");
pub(crate) const VISIBGEOM_TABULATED_EXTRUSION: IdentityNamespace =
    cadmpeg_ir::identity_namespace!("creo", "visibgeom", "tabulated_extrusion");
const VISIBGEOM_RULED_RAIL: IdentityNamespace =
    cadmpeg_ir::identity_namespace!("creo", "visibgeom", "ruled_rail");
pub(crate) const VISIBGEOM_RULED_SURFACE: IdentityNamespace =
    cadmpeg_ir::identity_namespace!("creo", "visibgeom", "ruled_surface");

/// The curve of rail `rail_index`, 1 or 2, of the ruled surface in row `surface_id` of the visible
/// table.
pub(crate) fn ruled_rail(surface_id: u32, rail_index: usize) -> Result<CurveId, CodecError> {
    compose_checked(
        &VISIBGEOM_RULED_RAIL,
        format_args!("{surface_id}:{rail_index}"),
    )
}

#[cfg(test)]
mod tests {
    use super::{matches_numbered_identity, numbered_identity};

    #[test]
    fn numbered_identity_returns_exactly_the_matching_number() {
        let prefix = "creo:visibgeom:surface#";
        for actual in [
            "creo:visibgeom:surface#0",
            "creo:visibgeom:surface#7",
            "creo:visibgeom:surface#4294967295",
            "creo:visibgeom:surface#4294967296",
            "creo:visibgeom:surface#01",
            "creo:visibgeom:surface#+1",
            "creo:visibgeom:surface#",
            "creo:visibgeom:surface#1x",
            "creo:visibgeom:face#1",
        ] {
            let number = numbered_identity(actual, prefix);
            if let Some(number) = number {
                assert!(
                    matches_numbered_identity(actual, prefix, number),
                    "{actual}"
                );
            }
            for candidate in [0, 1, 7, u32::MAX] {
                assert_eq!(
                    matches_numbered_identity(actual, prefix, candidate),
                    number == Some(candidate),
                    "{actual} {candidate}"
                );
            }
        }
    }
}
