// SPDX-License-Identifier: Apache-2.0
//! T-spline subtransforms and surface constructions.

use super::legacy_cache::{CacheContract, ProceduralGeometryError};
use super::revision_forms::RevisionSurfaceForm;
use crate::scalar::FiniteReal;
use crate::schema::rewrite::typed::{IdentityMap, ReferenceKind, RewriteIdentities};
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
#[cfg(feature = "schema")]
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// A non-negative native subtype-table index.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Serialize,
    Deserialize,
    cadmpeg_derive::StructuralOrd,
)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(try_from = "i64", into = "i64")]
#[derive(cadmpeg_derive::Identities)]
#[identities(none)]
pub struct SubtypeTableIndex(i64);

one_zero_wrapper!(SubtypeTableIndex);

impl SubtypeTableIndex {
    /// Admit a non-negative native subtype-table index.
    pub fn try_new(index: i64) -> Result<Self, &'static str> {
        if index >= 0 {
            Ok(Self(index))
        } else {
            Err("subtype table index must be non-negative")
        }
    }

    /// Native subtype-table index.
    #[must_use]
    pub const fn get(self) -> i64 {
        self.0
    }
}

impl TryFrom<i64> for SubtypeTableIndex {
    type Error = &'static str;
    fn try_from(index: i64) -> Result<Self, Self::Error> {
        Self::try_new(index)
    }
}

impl From<SubtypeTableIndex> for i64 {
    fn from(index: SubtypeTableIndex) -> Self {
        index.get()
    }
}

/// An inline T-spline program and its non-empty companion values.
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
#[cfg_attr(feature = "schema", schemars(rename = "InlineTSplineSubtransform"))]
#[serde(
    tag = "kind",
    rename = "inline",
    try_from = "InlineTSplineSubtransformWire"
)]
#[derive(cadmpeg_derive::Identities)]
pub struct InlineTSplineSubtransform {
    /// Line-oriented topology and geometry program.
    pub program: cadmpeg_core::text::NonBlankString,
    /// Optional native separator boolean.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub separator: Option<bool>,
    /// Companion values program.
    pub values: cadmpeg_core::text::NonBlankString,
}

#[derive(cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
pub(super) enum InlineTSplineSubtransformWire {
    /// Inline line-oriented T-spline program and companion values.
    Inline {
        /// Line-oriented topology and geometry program.
        program: String,
        /// Optional native separator boolean.
        #[serde(
            default,
            deserialize_with = "deserialize_inline_t_spline_subtransform_wire_separator"
        )]
        separator: Option<bool>,
        /// Companion values program.
        values: String,
    },
}

impl TryFrom<InlineTSplineSubtransformWire> for InlineTSplineSubtransform {
    type Error = &'static str;
    fn try_from(wire: InlineTSplineSubtransformWire) -> Result<Self, Self::Error> {
        let InlineTSplineSubtransformWire::Inline {
            program,
            separator,
            values,
        } = wire;
        Self::try_new(program, separator, values)
    }
}

impl InlineTSplineSubtransform {
    /// Admit a non-empty T-spline program and companion values.
    pub fn try_new(
        program: impl Into<String>,
        separator: Option<bool>,
        values: impl Into<String>,
    ) -> Result<Self, &'static str> {
        Ok(Self {
            program: cadmpeg_core::text::NonBlankString::new(program)
                .ok_or("T-spline program must not be empty")?,
            separator,
            values: cadmpeg_core::text::NonBlankString::new(values)
                .ok_or("T-spline values must not be empty")?,
        })
    }
}

impl crate::one_zero::OneZero for Arc<InlineTSplineSubtransform> {
    fn one_zero(&mut self) {}
}

impl RewriteIdentities for Arc<InlineTSplineSubtransform> {
    fn visit_identity_references(
        &self,
        ctx: &DecodeContext<'_>,
        visitor: &mut dyn FnMut(&str) -> Result<(), CodecError>,
    ) -> Result<(), CodecError> {
        self.as_ref().visit_identity_references(ctx, visitor)
    }

    fn visit_typed_references(
        &self,
        ctx: &DecodeContext<'_>,
        visitor: &mut dyn FnMut(&str, ReferenceKind) -> Result<(), CodecError>,
    ) -> Result<(), CodecError> {
        self.as_ref().visit_typed_references(ctx, visitor)
    }

    fn visit_local_members(
        &self,
        ctx: &DecodeContext<'_>,
        visitor: &mut dyn FnMut(&str) -> Result<(), CodecError>,
    ) -> Result<(), CodecError> {
        self.as_ref().visit_local_members(ctx, visitor)
    }

    /// Keeps the program shared unless the map changes its text.
    fn rewrite_identities(
        self,
        ctx: &DecodeContext<'_>,
        map: &mut IdentityMap<'_>,
    ) -> Result<Self, CodecError> {
        if map.replaces_text(self.program.as_str()) || map.replaces_text(self.values.as_str()) {
            return Arc::unwrap_or_clone(self)
                .rewrite_identities(ctx, map)
                .map(Arc::new);
        }
        let _depth = ctx.enter_nested("typed rewrite record")?;
        map.finish()?;
        Ok(self)
    }
}

/// Native T-spline subtransform storage form.
#[derive(Debug, Clone, PartialEq, Deserialize, cadmpeg_derive::StructuralOrd)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(try_from = "TSplineSubtransformWire")]
#[derive(cadmpeg_derive::Identities)]
pub enum TSplineSubtransform {
    /// Inline line-oriented T-spline program and companion values.
    Inline(InlineTSplineSubtransform),
    /// Resolved reference to an earlier subtype-table entry.
    Resolved {
        /// Native subtype-table index.
        index: SubtypeTableIndex,
        /// Program that every reference to the entry shares. The wire writes
        /// it in full at each reference.
        transform: Arc<InlineTSplineSubtransform>,
    },
}

#[derive(cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
pub(super) enum TSplineSubtransformWire {
    /// Inline line-oriented T-spline program and companion values.
    Inline {
        /// Line-oriented topology and geometry program.
        program: String,
        /// Optional native separator boolean.
        #[serde(default, deserialize_with = "deserialize_separator")]
        separator: Option<bool>,
        /// Companion values program.
        values: String,
    },
    /// Resolved reference to an earlier subtype-table entry.
    Reference {
        /// Native subtype-table index.
        index: SubtypeTableIndex,
        /// Resolved shared program.
        resolved: Box<InlineTSplineSubtransform>,
    },
}

impl TryFrom<TSplineSubtransformWire> for TSplineSubtransform {
    type Error = &'static str;
    fn try_from(wire: TSplineSubtransformWire) -> Result<Self, Self::Error> {
        match wire {
            TSplineSubtransformWire::Inline {
                program,
                separator,
                values,
            } => InlineTSplineSubtransform::try_new(program, separator, values).map(Self::Inline),
            TSplineSubtransformWire::Reference { index, resolved } => Ok(Self::Resolved {
                index,
                transform: resolved.into(),
            }),
        }
    }
}

impl Serialize for TSplineSubtransform {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        #[serde(tag = "kind", rename_all = "snake_case")]
        enum Wire<'a> {
            Reference {
                index: SubtypeTableIndex,
                resolved: &'a InlineTSplineSubtransform,
            },
        }
        match self {
            Self::Inline(inline) => inline.serialize(serializer),
            Self::Resolved { index, transform } => Wire::Reference {
                index: *index,
                resolved: transform,
            }
            .serialize(serializer),
        }
    }
}

impl TSplineSubtransform {
    /// Effective inline program, including resolved references.
    #[must_use]
    pub fn inline(&self) -> &InlineTSplineSubtransform {
        match self {
            Self::Inline(inline) => inline,
            Self::Resolved { transform, .. } => transform,
        }
    }
}

/// Complete native `t_spl_sur` wrapper.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::StructuralOrd)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(try_from = "TSplineSurfaceConstructionWire")]
#[derive(cadmpeg_derive::Identities)]
pub struct TSplineSurfaceConstruction {
    /// U and V native parameter intervals, `None` in a direction where the
    /// source records none.
    pub(super) parameter_ranges: [Option<crate::scalar::ParameterInterval>; 2],
    /// Native T-spline type integer.
    pub(super) type_code: i64,
    /// Inline or referenced shared subtransform object.
    pub(super) subtransform: TSplineSubtransform,
    /// Native trailing integer.
    pub(super) trailing_value: i64,
    /// Six ordered solved-surface discontinuity arrays.
    pub(super) discontinuities: [Vec<FiniteReal>; 6],
    /// Native discontinuity tail flag.
    pub(super) discontinuity_flag: bool,
    /// Cache contract: the revision-gated form, or the legacy solved-cache
    /// tolerance this construction states instead. Absent: it states
    /// neither. The revision layout stores the shared tail first, then four
    /// optional parameter values (`support_bounds`), the type code as an enum,
    /// the nested subtransform scope, and the trailing integer.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_contract"
    )]
    pub(super) cache: Option<CacheContract<RevisionSurfaceForm<Vec<bool>, FiniteReal>>>,
}

impl TSplineSurfaceConstruction {
    /// Admit finite ordered ranges, finite discontinuities, a valid revision
    /// cache, and a resolved subtransform.
    pub fn try_new(
        parameter_ranges: [Option<[f64; 2]>; 2],
        type_code: i64,
        subtransform: TSplineSubtransform,
        trailing_value: i64,
        discontinuities: [Vec<f64>; 6],
        discontinuity_flag: bool,
        cache: Option<CacheContract<RevisionSurfaceForm>>,
    ) -> Result<Self, ProceduralGeometryError> {
        let [u, v] = parameter_ranges.map(|range| {
            range
                .map(crate::scalar::ParameterInterval::new)
                .transpose()
                .map_err(ProceduralGeometryError::Payload)
        });
        let parameter_ranges = [u?, v?];
        let discontinuities = FiniteReal::admit(discontinuities).ok_or(
            ProceduralGeometryError::Payload("T-spline discontinuities must be finite"),
        )?;
        let cache = cache
            .map(|cache| {
                cache.admit_form(RevisionSurfaceForm::admit).ok_or(
                    ProceduralGeometryError::Payload("T-spline revision cache form is invalid"),
                )
            })
            .transpose()?;
        Ok(Self {
            parameter_ranges,
            type_code,
            subtransform,
            trailing_value,
            discontinuities,
            discontinuity_flag,
            cache,
        })
    }

    /// Return the recorded U and V intervals.
    pub fn parameter_ranges(&self) -> [Option<crate::scalar::ParameterInterval>; 2] {
        self.parameter_ranges
    }

    /// Return the native type code value.
    pub const fn type_code(&self) -> i64 {
        self.type_code
    }

    /// Return the native subtransform value.
    pub const fn subtransform(&self) -> &TSplineSubtransform {
        &self.subtransform
    }

    /// Return the native trailing integer.
    pub const fn trailing_value(&self) -> i64 {
        self.trailing_value
    }

    /// Return the native discontinuities value.
    pub const fn discontinuities(&self) -> &[Vec<FiniteReal>; 6] {
        &self.discontinuities
    }

    /// Return the native discontinuity flag value.
    pub const fn discontinuity_flag(&self) -> bool {
        self.discontinuity_flag
    }

    /// Return the native revision form value.
    pub fn revision_form(&self) -> Option<&RevisionSurfaceForm<Vec<bool>, FiniteReal>> {
        self.cache.as_ref().and_then(CacheContract::form)
    }
}

#[derive(Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[cfg_attr(feature = "schema", schemars(rename = "TSplineSurfaceConstruction"))]
#[serde(deny_unknown_fields)]
pub(super) struct TSplineSurfaceConstructionWire {
    /// U and V native parameter intervals, `None` in a direction where the
    /// source records none.
    pub(super) parameter_ranges: [Option<[f64; 2]>; 2],
    /// Native T-spline type integer.
    pub(super) type_code: i64,
    /// Inline or referenced shared subtransform object.
    pub(super) subtransform: TSplineSubtransform,
    /// Native trailing integer.
    pub(super) trailing_value: i64,
    /// Six ordered solved-surface discontinuity arrays.
    pub(super) discontinuities: [Vec<f64>; 6],
    /// Native discontinuity tail flag.
    pub(super) discontinuity_flag: bool,
    /// Cache contract: the revision-gated form, or the legacy solved-cache
    /// tolerance this construction states instead. Absent: it states
    /// neither. The revision layout stores the shared tail first, then four
    /// optional parameter values (`support_bounds`), the type code as an enum,
    /// the nested subtransform scope, and the trailing integer.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_contract"
    )]
    pub(super) cache: Option<CacheContract<RevisionSurfaceForm>>,
}

impl TryFrom<TSplineSurfaceConstructionWire> for TSplineSurfaceConstruction {
    type Error = ProceduralGeometryError;

    fn try_from(wire: TSplineSurfaceConstructionWire) -> Result<Self, Self::Error> {
        Self::try_new(
            wire.parameter_ranges,
            wire.type_code,
            wire.subtransform,
            wire.trailing_value,
            wire.discontinuities,
            wire.discontinuity_flag,
            wire.cache,
        )
    }
}

super::legacy_cache::owns_legacy_cache!(contract: TSplineSurfaceConstruction);

cadmpeg_core::named_optional_field!(deserialize_separator, bool, "separator");
cadmpeg_core::named_optional_field!(
    deserialize_inline_t_spline_subtransform_wire_separator,
    bool,
    "separator"
);
cadmpeg_core::named_optional_field!(deserialize_contract<F>, CacheContract<F>, "cache");
