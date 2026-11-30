// SPDX-License-Identifier: Apache-2.0
//! One design object as its properties store it.

use std::collections::BTreeMap;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::features::evaluation::FeatureEvaluation;
use cadmpeg_ir::features::operation_settings::FuzzyTolerance;
use cadmpeg_ir::features::selections::DistinctMembers;
use cadmpeg_ir::features::{Feature, FeatureContent, FeatureDefinition, FeatureId};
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

/// What the feature arena keeps of an object in place of its operation: of an
/// object in a cycle, and of an operation it refuses.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct ReadArenaCopy {
    pub(super) operation: ReadOperation,
    /// Whether it keeps the shape-cleanup controls and the dependencies.
    pub(super) cleanup: bool,
}

/// One design object.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ReadFeature {
    pub(super) id: FeatureId,
    pub(super) object: String,
    /// The class of the object.
    pub(super) kind: String,
    pub(super) name: String,
    /// The place of the object in dependency order.
    pub(super) ordinal: u64,
    pub(super) suppressed: Option<bool>,
    /// `Refine`, where it is stored.
    pub(super) refine: Option<bool>,
    /// `FuzzyTolerance`, where it is stored.
    pub(super) fuzzy: Option<ReadFuzzy>,
    pub(super) operation: ReadOperation,
    pub(super) arena_copy: Option<ReadArenaCopy>,
    /// The scalar state properties, by name.
    pub(super) state: BTreeMap<NonBlankString, String>,
    /// The bodies of the object's shape.
    pub(super) outputs: Vec<BodyId>,
    pub(super) dependencies: Vec<FeatureId>,
}

impl ReadFeature {
    /// The feature-arena copy.
    pub(super) fn arena(&self) -> Result<Feature, CodecError> {
        let (operation, cleanup) = match &self.arena_copy {
            Some(copy) => (&copy.operation, copy.cleanup),
            None => (&self.operation, true),
        };
        let operation = operation
            .arena(&self.kind)
            .ok_or_else(|| CodecError::malformed("feature arena refuses a read operation"))?;
        let definition = if !cleanup || (self.refine.is_none() && self.fuzzy.is_none()) {
            FeatureDefinition::Operation(operation)
        } else {
            FeatureDefinition::PostProcess {
                operation,
                refine: self.refine.unwrap_or(false),
                fuzzy_tolerance: match self.fuzzy {
                    None | Some(ReadFuzzy::KernelDefault) => FuzzyTolerance::KernelDefault,
                    Some(ReadFuzzy::Automatic) => FuzzyTolerance::Automatic,
                    Some(ReadFuzzy::Explicit(value)) => FuzzyTolerance::Explicit(value),
                },
            }
        };
        let mut dependencies = DistinctMembers::default();
        if cleanup {
            dependencies.extend(self.dependencies.iter().cloned());
        }
        Ok(Feature {
            product_definition: None,
            id: self.id.clone(),
            ordinal: self.ordinal,
            name: Some(self.name.clone()),
            suppressed: self.suppressed,
            dependencies,
            source_properties: self.state.clone(),
            source_tag: Some(self.kind.clone()),
            source_text: None,
            source_content: FeatureContent::default(),
            evaluation: FeatureEvaluation::new(
                definition,
                DistinctMembers::try_from(self.outputs.clone()).map_err(CodecError::from)?,
            ),
            native_ref: Some(self.object.clone()),
        })
    }

    /// The loss of a feature kept native, or whose feature-arena copy is
    /// native with no dependencies.
    pub(super) fn native_loss(&self, cyclic: bool) -> Option<LossNote> {
        if !cyclic && !matches!(self.operation, ReadOperation::Native(_)) {
            return None;
        }
        let (code, suffix) = if cyclic {
            (
                FreecadLossCode::FeatureCyclicHistory,
                " is in a cycle of dependencies or parameters, and the feature arena keeps it native with no dependencies",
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
        let message = ["FCStd design operation ", &self.kind, suffix].concat();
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
