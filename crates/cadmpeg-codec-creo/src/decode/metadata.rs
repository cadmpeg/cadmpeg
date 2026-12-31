// SPDX-License-Identifier: Apache-2.0
//! Stored part properties and parameters.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

mod fields;
mod mass;
mod parameters;
mod symbols;

use crate::container::ContainerScan;
use crate::loss::CreoLossCode;
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::loss::LossNote;

fn section<'a>(scan: &'a ContainerScan<'_>, name: &str) -> Option<View<'a>> {
    let section = cadmpeg_core::decode::exactly_one(
        scan.framing
            .sections
            .iter()
            .filter(|section| section.name() == name),
    )?;
    View::over_retained(&scan.framing.data).child(section.offset(), section.end())
}

/// The count of source rows behind each reported reason: a file states one
/// note for a reason.
#[derive(Default)]
struct Notes(BTreeMap<(CreoLossCode, &'static str), usize>);

impl Notes {
    fn add(&mut self, code: CreoLossCode, reason: &'static str) {
        let count = self.0.entry((code, reason)).or_default();
        if let Some(next) = count.checked_add(1) {
            *count = next;
        }
    }

    fn into_losses(self) -> impl Iterator<Item = LossNote> {
        self.0
            .into_iter()
            .map(|((code, reason), count)| code.note(format!("{reason} ({count})")))
    }
}

/// The materials and mass records the model holds. The root definition is not
/// among them: stating it charges its own entity.
fn added_records(ir: &CadIr) -> Result<usize, CodecError> {
    ir.model
        .physical_materials
        .len()
        .checked_add(ir.model.mass_properties.len())
        .ok_or_else(|| CodecError::malformed("Creo metadata record count overflow"))
}

pub(super) fn transfer(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
    attributes: Option<&crate::attributes::AttributeTable<'_>>,
) -> Result<(), CodecError> {
    let before = added_records(ir)?;
    let mut notes = Notes::default();
    for name in ["BasicText", "NeuPrtSld"] {
        if scan
            .framing
            .sections
            .iter()
            .filter(|section| section.name() == name)
            .take(2)
            .count()
            > 1
        {
            notes.add(
                CreoLossCode::MetadataUnread,
                "Metadata sections are repeated and are not read",
            );
        }
    }
    mass::transfer(ctx, scan, ir, &mut notes, attributes)?;
    losses.extend(notes.into_losses());
    let added = added_records(ir)?
        .checked_sub(before)
        .ok_or_else(|| CodecError::malformed("Creo metadata removed entities"))?;
    ctx.charge_entities(cadmpeg_core::decode::u64_from_index(added), "Creo metadata")
}

/// States the design parameters. The features that own them must already be in
/// the model.
pub(super) fn transfer_parameters(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let before = ir.design.parameters.len();
    let mut notes = Notes::default();
    if scan
        .framing
        .sections
        .iter()
        .filter(|section| section.name() == "LargeText")
        .take(2)
        .count()
        > 1
    {
        notes.add(
            CreoLossCode::MetadataUnread,
            "Parameter sections are repeated and are not read",
        );
    }
    parameters::transfer(ctx, scan, ir, &mut notes)?;
    losses.extend(notes.into_losses());
    let added = ir
        .design
        .parameters
        .len()
        .checked_sub(before)
        .ok_or_else(|| CodecError::malformed("Creo metadata removed parameters"))?;
    ctx.charge_entities(
        cadmpeg_core::decode::u64_from_index(added),
        "Creo parameters",
    )
}
