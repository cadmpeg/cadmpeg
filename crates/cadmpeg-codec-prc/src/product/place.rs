// SPDX-License-Identifier: Apache-2.0
//! Length unit of a stream, placements, and coordinate systems.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::design::units::{UnitSymbol, UnitSystem};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::Magnification;
use cadmpeg_ir::transform::Transform;

use crate::loss::PrcLossCode;
use crate::model::common::MiscTransformation;
use crate::model::PrcStreamModel;
use crate::space;

fn valid_unit(mm: f64) -> bool {
    mm.is_finite() && mm > 0.0
}

/// Millimetres per length unit of a stream.
///
/// One unit holds for all coordinates of the stream: an occurrence that places
/// a part authored in another unit carries the factor in its transformation.
/// The model file states the unit. When it does not take it from the CAD file,
/// the first occurrence that does so states it.
pub(crate) fn stream_unit_mm(
    stream: &PrcStreamModel,
    stream_idx: usize,
    losses: &mut Vec<LossNote>,
) -> f64 {
    let model = stream.model_file.as_ref();
    if let Some(model) = model {
        if model.units_from_cad_file && valid_unit(model.units_in_mm) {
            return model.units_in_mm;
        }
    }
    let occurrence = stream
        .file_structures
        .iter()
        .filter_map(|fs| fs.tree.as_ref())
        .flat_map(|tree| &tree.products)
        .map(|product| product.product_information)
        .find(|info| info.unit_from_cad_file && valid_unit(info.unit));
    if let Some(info) = occurrence {
        return info.unit;
    }
    let unit = model
        .map(|model| model.units_in_mm)
        .filter(|unit| valid_unit(*unit))
        .unwrap_or(1.0);
    losses.push(PrcLossCode::TreeUnitUnstated.note(format!(
        "PRC stream {stream_idx} takes no length unit from a CAD file; using {unit} mm"
    )));
    unit
}

const MM_PER_NM: f64 = 1.0e-6;

/// Relative difference within which a stated factor is a named unit.
const UNIT_MATCH_TOL: f64 = 1.0e-6;

/// The unit system of a CAD unit stated in millimetres, when it has a symbol.
pub(super) fn unit_system(mm: f64) -> Option<UnitSystem> {
    let symbol = [
        (MM_PER_NM, UnitSymbol::Nm),
        (1.0e-3, UnitSymbol::Um),
        (1.0, UnitSymbol::Mm),
        (10.0, UnitSymbol::Cm),
        (Magnification::MILLIMETERS_PER_METER.get(), UnitSymbol::M),
        (1_000_000.0, UnitSymbol::Km),
        (25.4, UnitSymbol::In),
        (304.8, UnitSymbol::Ft),
        (914.4, UnitSymbol::Yd),
        (1_609_344.0, UnitSymbol::Mi),
    ]
    .into_iter()
    .find(|(factor, _)| (mm - factor).abs() <= factor * UNIT_MATCH_TOL)?
    .1;
    Some(UnitSystem::new(symbol))
}

/// A placement with its translation in millimetres. A projective or
/// non-finite one is a loss.
pub(super) fn placement(
    transform: &MiscTransformation,
    unit_mm: f64,
    owner: &dyn std::fmt::Display,
    losses: &mut Vec<LossNote>,
) -> Option<Transform> {
    match space::misc_transform_to_ir(transform, unit_mm) {
        Ok(transform) => Some(transform),
        Err(error) => {
            losses.push(
                PrcLossCode::TreeTransformUnsupported
                    .note(format!("{owner}: placement is not applied: {error}")),
            );
            None
        }
    }
}

/// The coordinate system at the biased index `index` of the globals of file
/// structure `fs`; `None` for index 0.
pub(super) fn coordinate_system(
    stream: &PrcStreamModel,
    fs: usize,
    index: u32,
    unit_mm: f64,
    losses: &mut Vec<LossNote>,
) -> Option<Transform> {
    let position = usize::try_from(index.checked_sub(1)?).ok()?;
    let system = stream
        .file_structures
        .get(fs)
        .and_then(|fs| fs.globals.as_ref())
        .and_then(|globals| globals.reference_coordinate_systems.get(position));
    let Some(system) = system else {
        losses.push(PrcLossCode::TreeReferenceUnresolved.note(format!(
            "PRC file structure {fs} has no coordinate system {index}"
        )));
        return None;
    };
    let owner = format_args!("PRC coordinate system {index} of file structure {fs}");
    placement(&system.transform, unit_mm, &owner, losses)
}

/// The composition of two optional placements, `local` applied first. One that
/// has no finite product is a loss, and `owner` is not placed.
pub(super) fn compose(
    parent: Option<Transform>,
    local: Option<Transform>,
    owner: &dyn std::fmt::Display,
    losses: &mut Vec<LossNote>,
) -> Option<Transform> {
    match (parent, local) {
        (Some(parent), Some(local)) => match parent.compose(local) {
            Ok(composed) => Some(composed),
            Err(error) => {
                losses.push(
                    PrcLossCode::TreeTransformUnsupported
                        .note(format!("{owner}: placement is not applied: {error}")),
                );
                None
            }
        },
        (parent, local) => parent.or(local),
    }
}
