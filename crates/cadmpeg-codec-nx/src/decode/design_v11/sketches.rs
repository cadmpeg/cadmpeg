// SPDX-License-Identifier: Apache-2.0
//! NX sketches (§6.1): the sketch each `SKETCH` operation owns, with the
//! entities and resolved plane frame the decoder reads.
//!
//! Solved planar entities from the `model` OM section state `Free` curves on
//! the resolved sketch plane frame (`SketchOrigin::Stored`). Fallback native
//! point records from `feature_history` state their native class in the `nx`
//! namespace with no solved curve.

use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ops::sketch::{
    EntityDefinition, EntityForm, Planar, Sketch, SketchEntity, SketchOrigin, SketchPlane,
    SketchSolve,
};
use cadmpeg_ir::design::options::NativeOptions;
use cadmpeg_ir::native::native_record_id;

use super::operation::resolved_construction;
use crate::native::operation::{SketchEntityContent, SketchRecord};

pub(super) fn state(
    owner: &FeatureId,
    record: &SketchRecord,
) -> Result<(Sketch, Vec<SketchEntity<Planar>>), CodecError> {
    let sketch = Sketch {
        loops: Vec::new(),
        id: record.id.clone(),
        owner: owner.clone(),
        name: record.name.clone(),
        plane: SketchPlane::Placed(Box::new(resolved_construction(record.plane.clone()))),
        origin: record.plane.as_ref().map(|_| SketchOrigin::Stored),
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
            let definition = match &entity.content {
                SketchEntityContent::Solved(curve) => EntityDefinition::Free(curve.clone()),
                SketchEntityContent::Native(kind) => {
                    let kind = NonBlankString::new(format!("nx:{}", kind.name()))
                        .ok_or_else(|| CodecError::malformed("NX sketch entity kind is blank"))?;
                    EntityDefinition::Defined {
                        form: Box::new(EntityForm::Native(kind)),
                        solved: None,
                    }
                }
            };
            Ok(SketchEntity::<Planar> {
                id: entity.id.clone(),
                sketch: record.id.clone(),
                definition,
                roles: Vec::new(),
                construction: None,
                centerline: None,
                native: None,
                native_options: NativeOptions::new(),
                source_settings: NativeOptions::new(),
                native_ref: entity.native_ref.clone().and_then(native_record_id),
            })
        })
        .collect::<Result<Vec<_>, CodecError>>()?;
    Ok((sketch, entities))
}

#[cfg(test)]
mod tests;
