// SPDX-License-Identifier: Apache-2.0
//! The arenas of the earlier design model, copied from the records of the file.
//!
//! Conversion reads them. Nothing in this decoder does.

use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;

use super::source_carriers::SourceUnitCarriers;

/// Copies the records of the file to the arenas.
pub(super) fn fill(carriers: &SourceUnitCarriers, ir: &mut CadIr) -> Result<(), CodecError> {
    for feature in carriers.features() {
        ir.model.features.push(feature.arena()?);
    }
    for feature in carriers.features() {
        if let Some(parent) = &feature.copy.regeneration_parent {
            ir.model
                .set_feature_regeneration_parent(&feature.id, parent)?;
        }
    }
    for result in carriers.results() {
        ir.model.feature_result_topologies.push(result.arena()?);
    }
    for parameter in carriers.parameters() {
        ir.model.parameters.push(parameter.arena()?);
    }
    for section in carriers.sections() {
        ir.model.sketch_entities.extend(section.arena_entities()?);
        ir.model.sketches.push(section.arena_sketch()?);
        for relation in &section.relations {
            ir.model.sketch_constraints.push(relation.arena(section)?);
        }
    }
    Ok(())
}
