// SPDX-License-Identifier: Apache-2.0
//! NX sketches (§6.1): the sketch each `SKETCH` operation owns, with the
//! entities the decoder reads.
//!
//! An entity states its native class in the `nx` namespace with no solved
//! curve: the decoder reads each NX sketch entity as a native point record. It
//! reads no sketch support, so the plane states one input with no role and an
//! `Unread` selection of the support (§5.9).

use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ops::sketch::{
    EntityDefinition, EntityForm, Planar, Sketch, SketchEntity, SketchPlane, SketchSolve,
};
use cadmpeg_ir::design::options::NativeOptions;
use cadmpeg_ir::native::native_record_id;

use super::operation::resolved_construction;
use crate::native::operation::SketchRecord;

/// The design sketch of `record`, which `owner` owns, with its entities.
pub(super) fn state(
    owner: &FeatureId,
    record: &SketchRecord,
) -> Result<(Sketch, Vec<SketchEntity<Planar>>), CodecError> {
    let sketch = Sketch {
        loops: Vec::new(),
        id: record.id.clone(),
        owner: owner.clone(),
        name: None,
        plane: SketchPlane::Placed(Box::new(resolved_construction(None))),
        origin: None,
        solve: SketchSolve {
            state: None,
            status: EvaluationStatus::Current,
        },
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
        native_ref: native_record_id(record.native_ref.clone()),
    };
    let entities = record
        .entities
        .iter()
        .map(|entity| {
            let kind = NonBlankString::new(format!("nx:{}", entity.kind.name()))
                .ok_or_else(|| CodecError::malformed("NX sketch entity kind is blank"))?;
            Ok(SketchEntity::<Planar> {
                id: entity.id.clone(),
                sketch: record.id.clone(),
                definition: EntityDefinition::Defined {
                    form: Box::new(EntityForm::Native(kind)),
                    solved: None,
                },
                roles: Vec::new(),
                construction: None,
                centerline: None,
                native: None,
                native_options: NativeOptions::new(),
                source_settings: NativeOptions::new(),
                native_ref: native_record_id(entity.native_ref.clone()),
            })
        })
        .collect::<Result<Vec<_>, CodecError>>()?;
    Ok((sketch, entities))
}

#[cfg(test)]
mod tests;
