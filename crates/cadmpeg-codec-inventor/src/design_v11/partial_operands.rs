// SPDX-License-Identifier: Apache-2.0
//! What the partial loft and the partial sweep share: the native features of
//! one kind, their source records, and every slot the record fills.

use cadmpeg_core::decode::{unique_index, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::options::{Boolean, NativeOption, NativeOptions};
use cadmpeg_ir::CadIr;

use super::feature_options::parameter_option;
use super::operations::boolean;
use crate::design::{PmDcParameter, ReadParameter};
use crate::feature::operation::BodyBoolean;
use crate::feature::{
    FeatureInventory, PmDcFeature, PmDcFeatureProperty, PmDcFeaturePropertyKind,
    PmDcFeatureReferenceFamily,
};
use crate::pmdc::PmDcReference;

/// The property records that the references of one feature record name.
pub(super) struct Operands<'a, P> {
    pub(super) source: &'a PmDcFeature,
    /// The property record at a record ordinal.
    pub(super) property: P,
}

impl<'a, P: Fn(u32) -> Option<&'a PmDcFeatureProperty>> Operands<'a, P> {
    /// The record that a qualified reference names. It has the segment and the
    /// segment version of the feature.
    pub(super) fn record(&self, reference: PmDcReference) -> Option<&'a PmDcFeatureProperty> {
        let ordinal = reference
            .record_ordinal()
            .filter(|_| reference.qualified())?;
        (self.property)(ordinal).filter(|record| {
            record.identity.segment_token == self.source.identity.segment_token
                && record.save_version_major == self.source.save_version_major()
        })
    }

    /// The part operation of a feature whose result slot names a type-2
    /// collection of one body.
    pub(super) fn boolean(
        &self,
        operation: PmDcReference,
        result: PmDcReference,
    ) -> Option<Boolean> {
        let result = self.record(result)?;
        result.sole_result()?;
        let collection = result.listed(PmDcFeatureReferenceFamily::ObjectCollection)?;
        if collection.marker() != 2 {
            return None;
        }
        self.record(operation)?
            .part_operation()
            .and_then(BodyBoolean::from_code)
            .map(boolean)
    }
}

/// The names one feature kind states.
pub(super) struct Kind {
    /// The kind of the native operation.
    pub(super) native: &'static str,
    /// The first word of the option keys.
    pub(super) word: &'static str,
    /// The operation of the entity charge.
    pub(super) charge: &'static str,
}

/// One native feature whose operands were read in part.
pub(super) struct Partial<'s, 'a, P> {
    pub(super) source: &'a PmDcFeature,
    pub(super) operands: P,
    /// The native options, with every filled slot written.
    pub(super) options: NativeOptions,
    pub(super) source_settings: NativeOptions,
    /// The read parameter that a record ordinal of the source's segment names.
    pub(super) parameter: &'s dyn Fn(u32) -> Option<&'s ReadParameter>,
}

/// The read records of the document.
#[derive(Clone, Copy)]
pub(super) struct Records<'a, 'r> {
    pub(super) inventory: &'a FeatureInventory,
    pub(super) parameters: &'r [PmDcParameter],
    pub(super) reads: &'r [ReadParameter],
}

/// Gives each native feature of `kind` that `admit` reads in part the
/// operation that `operation` builds. `None` leaves the feature native.
pub(super) fn project<'a, P>(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    records: Records<'a, '_>,
    kind: &Kind,
    admit: impl Fn(&'a PmDcFeature, &dyn Fn(u32) -> Option<&'a PmDcFeatureProperty>) -> Option<P>,
    mut operation: impl FnMut(Partial<'_, 'a, P>) -> Result<Option<FeatureOperation>, CodecError>,
) -> Result<(), CodecError> {
    let Records {
        inventory,
        parameters,
        reads,
    } = records;
    let sources = unique_index(
        inventory
            .features
            .iter()
            .map(|source| (source.id(), source)),
    );
    let properties = unique_index(inventory.properties.iter().map(|property| {
        (
            (
                property.identity.segment_token.as_str(),
                property.identity.record_ordinal,
            ),
            property,
        )
    }));
    let parameters = unique_index(parameters.iter().map(|parameter| {
        (
            (
                parameter.identity.segment_token.as_str(),
                parameter.identity.record_ordinal,
            ),
            parameter,
        )
    }));
    let reads = unique_index(
        reads
            .iter()
            .map(|parameter| (parameter.native_ref.as_str(), parameter)),
    );
    for feature in &mut ir.design.features {
        let FeatureOperation::Native {
            kind: native,
            native_options,
            source_settings,
            ..
        } = &feature.definition.operation
        else {
            continue;
        };
        if native.as_str() != kind.native {
            continue;
        }
        let Some(source) = feature
            .native_ref
            .as_ref()
            .and_then(|id| sources.get(id.as_str()))
            .and_then(Option::as_ref)
            .copied()
        else {
            continue;
        };
        let token = source.identity.segment_token.as_str();
        let property = |ordinal| {
            properties
                .get(&(token, ordinal))
                .and_then(Option::as_ref)
                .copied()
        };
        let Some(operands) = admit(source, &property) else {
            continue;
        };
        ctx.charge_entities(1, kind.charge)?;
        let parameter = |ordinal| {
            parameters
                .get(&(token, ordinal))
                .and_then(Option::as_ref)
                .and_then(|raw| reads.get(raw.id().as_str()))
                .and_then(Option::as_ref)
                .copied()
        };
        let mut options = native_options.clone();
        for (slot, reference) in source.properties.references().iter().enumerate() {
            let Some(ordinal) = reference.record_ordinal().filter(|_| reference.qualified()) else {
                continue;
            };
            let key = cadmpeg_ir::design::names::CodecName::new(
                &cadmpeg_ir::codec_id!("inventor"),
                &format!("{}_slot_{slot}", kind.word),
            )
            .ok_or_else(|| CodecError::malformed("Inventor feature slot key is blank"))?;
            let value = parameter(ordinal).map(parameter_option).or_else(|| {
                property(ordinal).and_then(|record| match record.kind {
                    PmDcFeaturePropertyKind::Boolean { value, .. } => {
                        Some(NativeOption::Bool(Dimension::Literal(value)))
                    }
                    PmDcFeaturePropertyKind::Enumeration { value, .. } => {
                        Some(NativeOption::Integer(Dimension::Literal(i64::from(value))))
                    }
                    _ => cadmpeg_core::text::NonBlankString::new(record.id())
                        .map(|id| NativeOption::Text(Dimension::Literal(id))),
                })
            });
            if let Some(value) = value {
                ctx.charge_entities(1, "retain Inventor feature operand")?;
                options.insert(key, value);
            }
        }
        let partial = Partial {
            source,
            operands,
            options,
            source_settings: source_settings.clone(),
            parameter: &parameter,
        };
        if let Some(read) = operation(partial)? {
            feature.definition.operation = read;
        }
    }
    Ok(())
}
