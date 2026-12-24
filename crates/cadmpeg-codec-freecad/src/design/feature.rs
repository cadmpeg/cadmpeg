// SPDX-License-Identifier: Apache-2.0
//! One design object as its properties store it.

use std::collections::BTreeMap;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FiniteReal, PositiveLength};

use super::operation::ReadOperation;
use super::{NamedProperty, PropertyRecord};
use crate::loss::FreecadLossCode;

/// The boolean tolerance `FuzzyTolerance` stores.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum ReadFuzzy {
    KernelDefault,
    Automatic,
    Explicit(PositiveLength),
}

/// One design object.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ReadFeature {
    pub(super) id: FeatureId,
    pub(super) object: String,
    /// The class of the object.
    pub(super) kind: String,
    /// The object's `Label`.
    pub(super) name: Option<String>,
    /// The place of the object in dependency order.
    pub(super) ordinal: u64,
    pub(super) suppressed: Option<bool>,
    /// `Refine`, where it is stored.
    pub(super) refine: Option<bool>,
    /// `FuzzyTolerance`, where it is stored.
    pub(super) fuzzy: Option<ReadFuzzy>,
    pub(super) operation: ReadOperation,
    /// The scalar state properties, by name.
    pub(super) state: BTreeMap<NonBlankString, String>,
    /// The bodies of the object's shape.
    pub(super) outputs: Vec<BodyId>,
    pub(super) dependencies: Vec<FeatureId>,
}

impl ReadFeature {
    /// The loss of a feature kept native, or in a cycle of dependencies.
    pub(super) fn native_loss(&self, cyclic: bool) -> Option<LossNote> {
        if !cyclic {
            if let ReadOperation::BendWall(read) = &self.operation {
                let reason = *read.wall.as_ref().err()?;
                return Some(super::document_loss(
                    FreecadLossCode::FeatureSheetMetalWallNotTransferred,
                    format!(
                        "FCStd design object {:?} is a sheet metal wall that remains native: {reason}",
                        self.object
                    ),
                    Some(&self.object),
                ));
            }
            if let ReadOperation::Clone(read) = &self.operation {
                let reason = *read.copy.as_ref().err()?;
                return Some(super::document_loss(
                    FreecadLossCode::FeatureCloneNotTransferred,
                    format!(
                        "FCStd design object {:?} is a Draft clone that remains native: {reason}",
                        self.object
                    ),
                    Some(&self.object),
                ));
            }
            if !matches!(self.operation, ReadOperation::Native(_)) {
                return None;
            }
        }
        let (code, suffix) = if cyclic {
            (
                FreecadLossCode::FeatureCyclicHistory,
                " is in a cycle of dependencies, and its operands in the cycle name their source with no resolved entity",
            )
        } else if super::is_revolution(&self.kind) {
            (
                FreecadLossCode::FeatureRevolutionNotTransferred,
                " has an unsupported revolution type, axis, selection, flag, or angular extent and remains native",
            )
        } else {
            (
                FreecadLossCode::FeatureNativeKindRetained,
                " is retained natively but has no neutral semantics",
            )
        };
        let message = format!(
            "FCStd design object {:?} operation {}{suffix}",
            self.object, self.kind
        );
        Some(super::document_loss(code, message, Some(&self.object)))
    }
}

/// The shape-cleanup controls an object stores.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(super) struct ReadCleanup {
    pub(super) refine: Option<bool>,
    pub(super) fuzzy: Option<ReadFuzzy>,
}

/// The controls of `properties`. `None` where one is stored in a form that
/// holds no value.
pub(super) fn read_cleanup(
    ctx: &DecodeContext<'_>,
    properties: &[&PropertyRecord],
) -> Result<Option<ReadCleanup>, CodecError> {
    let refine = match super::unique_named_property(properties, "Refine") {
        NamedProperty::Present(property) => {
            Some(required!(super::direct_bool_value(ctx, property)?))
        }
        NamedProperty::Absent => None,
        NamedProperty::Duplicate => return Ok(None),
    };
    let fuzzy = match super::unique_named_property(properties, "FuzzyTolerance") {
        NamedProperty::Present(property) => Some(required!(read_fuzzy(ctx, property)?)),
        NamedProperty::Absent => None,
        NamedProperty::Duplicate => return Ok(None),
    };
    Ok(Some(ReadCleanup { refine, fuzzy }))
}

fn read_fuzzy(
    ctx: &DecodeContext<'_>,
    property: &PropertyRecord,
) -> Result<Option<ReadFuzzy>, CodecError> {
    if property.type_name != "App::PropertyFloatConstraint" {
        return Ok(None);
    }
    let value = required!(required!(super::direct_root_value(
        ctx,
        property,
        "Float",
        "value",
        str::parse::<f64>
    )?)
    .ok()
    .and_then(FiniteReal::new));
    Ok(Some(match PositiveLength::from_assigned_real(value) {
        Some(explicit) => ReadFuzzy::Explicit(explicit),
        None if value.get() < 0.0 => ReadFuzzy::Automatic,
        None => ReadFuzzy::KernelDefault,
    }))
}
