// SPDX-License-Identifier: Apache-2.0
//! Skin and net surface constructions.

use super::laws::LawFormula;
use super::lofts::{ClassicLoftProfileData, LoftSection, LoftSubdata};
use super::revision_forms::{RevisionCacheForm, RevisionSurfaceParameterization};
use crate::ids::CurveId;
use crate::math::{Point3, Vector3};
use crate::scalar::FiniteReal;
#[cfg(feature = "schema")]
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// One profile entry in the expanded skin layout.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::StructuralOrd)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(
    feature = "schema",
    schemars(bound = "R: JsonSchema + Serialize, V: JsonSchema + Serialize")
)]
#[serde(bound(deserialize = "R: ::serde::de::DeserializeOwned, V: ::serde::de::DeserializeOwned"))]
#[derive(cadmpeg_derive::Identities, cadmpeg_derive::LaneRecord)]
pub struct SkinSurfaceProfile<R = f64, V = Vector3> {
    /// Native profile type integer.
    pub type_code: i64,
    /// Profile curve.
    pub curve: CurveId,
    /// Native loft constraint data.
    pub data: ClassicLoftProfileData<R, V>,
}

/// Structurally selected native skin payload.
#[derive(
    Debug,
    Clone,
    PartialEq,
    Serialize,
    cadmpeg_derive::DeserializeTagged,
    cadmpeg_derive::StructuralOrd,
)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
#[cfg_attr(
    feature = "schema",
    schemars(bound = "R: JsonSchema + Serialize, V: JsonSchema + Serialize")
)]
#[derive(cadmpeg_derive::Identities, cadmpeg_derive::LaneRecord)]
pub enum SkinSurfaceLayout<R = f64, V = Vector3> {
    /// Expanded sequence of profile curves and loft constraints.
    Profiles {
        /// Ordered profile entries.
        profiles: Vec<SkinSurfaceProfile<R, V>>,
        /// Trailing path curve.
        path: CurveId,
        /// Two native trailing integers.
        tail: [i64; 2],
    },
    /// Compact curve/subdata form.
    Compact {
        /// Native compact-layout inner integer.
        inner_count: i64,
        /// Primary curve.
        curve: CurveId,
        /// Native loft subdata.
        subdata: LoftSubdata<R>,
        /// Integer after the subdata.
        first_tail: i64,
        /// Secondary curve.
        secondary_curve: CurveId,
        /// Final compact-layout integer.
        second_tail: i64,
    },
}

impl<R, V> SkinSurfaceLayout<R, V> {
    /// Native inner count, derived from the profile list in the expanded form.
    pub fn inner_count(&self) -> Result<i64, cadmpeg_core::CodecError> {
        match self {
            Self::Profiles { profiles, .. } => i64::try_from(profiles.len()).map_err(|_| {
                cadmpeg_core::CodecError::malformed(
                    "skin surface profile count exceeds the native integer range",
                )
            }),
            Self::Compact { inner_count, .. } => Ok(*inner_count),
        }
    }
}

/// Complete native `skin_spl_sur` construction graph.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::StructuralOrd)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(
    feature = "schema",
    schemars(
        bound = "R: JsonSchema + Serialize, V: JsonSchema + Serialize, P: JsonSchema + Serialize"
    )
)]
#[serde(bound(
    deserialize = "R: ::serde::de::DeserializeOwned, V: ::serde::de::DeserializeOwned, P: ::serde::de::DeserializeOwned"
))]
#[derive(cadmpeg_derive::Identities, cadmpeg_derive::LaneRecord)]
pub struct SkinSurfaceConstruction<R = f64, V = Vector3, P = Point3> {
    /// Native `SURF_BOOL` enum.
    pub surface_boolean: i64,
    /// Native `SURF_NORM` enum.
    pub surface_normal: i64,
    /// Native `SURF_DIR` enum.
    pub surface_direction: i64,
    /// Native leading count.
    pub count: i64,
    /// Native leading scalar.
    pub parameter: R,
    /// Structurally selected skin payload.
    pub layout: SkinSurfaceLayout<R, V>,
    /// Stored direction vector.
    pub direction: V,
    /// Native scalar before the formula.
    pub trailing_parameter: R,
    /// Recursive parametric law.
    pub formula: LawFormula<R, V, P>,
    /// Trailing curve after the formula.
    pub parameter_curve: CurveId,
    /// Six ordered solved-surface discontinuity arrays.
    pub discontinuities: [Vec<R>; 6],
    /// Native discontinuity tail flag.
    pub discontinuity_flag: bool,
}

cadmpeg_core::named_optional_field!(deserialize_asm_extension, i64, "asm_extension");
cadmpeg_core::named_optional_field!(deserialize_member_vector, Vector3, "vector");
cadmpeg_core::named_optional_field!(deserialize_path, CurveId, "path");

/// One profile member of a revision-integer `skin_spl_sur` section.
#[derive(
    Debug,
    Clone,
    PartialEq,
    Serialize,
    Deserialize,
    cadmpeg_derive::StructuralOrd,
    cadmpeg_derive::New,
)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub struct RevisionSkinMember {
    /// Native member type integer.
    pub type_code: i64,
    /// Profile curve.
    pub curve: CurveId,
    /// Radian interval of an elliptical profile when both values are present.
    /// Parameter 0 is the major-axis end. The positive sense is the cross
    /// product of the ellipse normal and the major axis. The interval is not
    /// the parameter of the member NURBS curve.
    pub endpoints: [Option<f64>; 2],
    /// Boolean serialized after the null pcurve sentinel.
    pub first_flag: bool,
    /// ASM integer, present only when the stream save format carries it.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_asm_extension"
    )]
    pub asm_extension: Option<i64>,
    /// Revision constraint subdata.
    pub subdata: LoftSubdata,
    /// Optional vector selected by a boolean. Retained as stored. Not an
    /// input of the ruled blend.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_member_vector"
    )]
    pub vector: Option<Vector3>,
}

/// One section of a revision-integer `skin_spl_sur` record.
#[derive(
    Debug,
    Clone,
    PartialEq,
    Serialize,
    Deserialize,
    cadmpeg_derive::StructuralOrd,
    cadmpeg_derive::New,
)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub struct RevisionSkinEntry {
    /// Five raw doubles at the start of the section. Retained as stored.
    /// Not arc endpoints and not inputs of the ruled blend.
    pub scalars: [f64; 5],
    /// Profile members, in stream order.
    pub members: Vec<RevisionSkinMember>,
    /// Path curve, absent for `null_curve`.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_path"
    )]
    pub path: Option<CurveId>,
    /// Optional endpoints of `path`. Both absent when the path is null.
    pub path_endpoints: [Option<f64>; 2],
    /// Auxiliary curves after the path.
    pub auxiliaries: Vec<CurveId>,
    /// Integer serialized after the auxiliary curves.
    pub flag: i64,
    /// Vector serialized after the flag. Retained as stored. Not a length and
    /// not an input of the ruled blend.
    pub vector: Vector3,
    /// Double serialized after the vector. Retained as stored. Not a length
    /// and not an input of the ruled blend.
    pub scalar: f64,
}

/// Revision-integer `skin_spl_sur` construction.
///
/// When a member curve is an ellipse and both endpoints are present, the
/// endpoints are that ellipse's radian interval: parameter 0 is the major-axis
/// end, and the positive sense is the cross product of the ellipse normal and
/// the major axis. The interval selects an arc of the ellipse. It is not the
/// parameter of the member NURBS curve. Two such arcs, in section order, are
/// the ruled blend of those arcs. At blend parameter `v` in `[0, 1]`, the
/// point is `(1-v)` times the point at the same fraction of the first arc
/// plus `v` times the point at that fraction of the second arc. The solved
/// NURBS cache approximates that blend within the cache fit tolerance. The
/// face carrier is the cache.
///
/// The three booleans are not the pre-revision surface enums. The five
/// section doubles, the section vector, the section double, and the optional
/// member vector are retained as stored. They are not lengths, not the arc
/// endpoints, and not inputs of the blend.
#[derive(
    Debug,
    Clone,
    PartialEq,
    Serialize,
    Deserialize,
    cadmpeg_derive::StructuralOrd,
    cadmpeg_derive::New,
)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub struct RevisionSkinConstruction {
    /// Serializer revision integer.
    pub revision: i64,
    /// Three booleans following the revision integer.
    pub flags: [bool; 3],
    /// Sections, in stream order.
    pub entries: Vec<RevisionSkinEntry>,
    /// Integer serialized after the sections.
    pub closing: i64,
    /// Shared revision-gated surface tail, solved-cache form.
    #[cfg_attr(feature = "schema", schemars(with = "RevisionCacheForm"))]
    pub cache: RevisionCacheForm<RevisionSurfaceParameterization<FiniteReal>>,
    /// Six discontinuity arrays from the shared tail.
    pub discontinuities: [Vec<f64>; 6],
    /// Boolean terminating the shared tail.
    pub tail_flag: bool,
}

/// Complete native `net_spl_sur` construction graph.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::StructuralOrd)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(
    feature = "schema",
    schemars(
        bound = "R: JsonSchema + Serialize, V: JsonSchema + Serialize, P: JsonSchema + Serialize"
    )
)]
#[serde(bound(
    deserialize = "R: ::serde::de::DeserializeOwned, V: ::serde::de::DeserializeOwned, P: ::serde::de::DeserializeOwned"
))]
#[derive(cadmpeg_derive::Identities, cadmpeg_derive::LaneRecord)]
pub struct NetSurfaceConstruction<R = f64, V = Vector3, P = Point3> {
    /// Two ordered loft-section graphs.
    pub sections: Box<[LoftSection<R, V>; 2]>,
    /// Twelve ordered frame scalars.
    pub frame_parameters: [R; 12],
    /// Native frame integer.
    pub flag: i64,
    /// Four ordered frame directions.
    pub directions: [V; 4],
    /// Four ordered parameter laws.
    pub formulas: Box<[LawFormula<R, V, P>; 4]>,
    /// Six ordered solved-surface discontinuity arrays.
    pub discontinuities: [Vec<R>; 6],
    /// Native discontinuity tail flag.
    pub discontinuity_flag: bool,
}
