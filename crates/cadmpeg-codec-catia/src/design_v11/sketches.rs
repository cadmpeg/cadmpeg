// SPDX-License-Identifier: Apache-2.0
//! The part's sketches and their constraints (§6.1).

use std::collections::BTreeMap;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::construction::{Construction, ConstructionInput, InputReference};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::design::names::{CodecName, NativeName, NativeNameValue};
use cadmpeg_ir::design::ops::sketch::{
    Operand, Planar, Sketch, SketchConstraint, SketchPlane, SketchRelation, SketchSolve,
};
use cadmpeg_ir::design::options::{BlankText, NativeOption, NativeOptions};
use cadmpeg_ir::design::selection::{Anchor, PickTarget, Picked};
use cadmpeg_ir::native::native_record_id;

use super::selections;
use crate::sketch::record::{
    ConstraintOperand, ConstraintRecord, SketchFrame, SketchRecord, TypedConstraint,
};

/// The design sketch of `record`. Its plane is the frame the decoder reads,
/// or one input whose picks are unread, anchored `at` (§5.8).
pub(super) fn sketch(record: &SketchRecord, native_options: NativeOptions, at: Anchor) -> Sketch {
    let frame = record.frame.and_then(SketchFrame::design);
    let inputs = if frame.is_some() {
        Vec::new()
    } else {
        vec![ConstructionInput {
            role: None,
            reference: Some(InputReference::Picks(selections::unread(at))),
            value: None,
            reversed: None,
        }]
    };
    Sketch {
        loops: Vec::new(),
        id: record.id.clone(),
        owner: record.feature.clone(),
        name: None,
        plane: SketchPlane::Placed(Box::new(Construction {
            inputs,
            after: Vec::new(),
            solution: None,
            mode: None,
            resolved: frame,
            resolved_in: BTreeMap::default(),
        })),
        origin: None,
        solve: SketchSolve {
            state: None,
            status: EvaluationStatus::Current,
        },
        native_options,
        source_settings: BTreeMap::new(),
        native_ref: native_record_id(record.native_ref.clone()),
    }
}

/// A constraint the decoder reads. A typed compact constraint is a
/// horizontal, vertical, or parallel relation of transferred sketch
/// entities. Any other constraint is a `Native` relation `catia:<kind>`,
/// with one model operand for the stored operand. Each stored property is
/// its own text option. A blank property is a blank option. The operand's
/// class, field, and role are options. Its index is an option except where
/// that index is the pick's name.
pub(super) fn constraint(
    record: &ConstraintRecord,
    at: Anchor,
) -> Result<SketchConstraint<Planar>, CodecError> {
    if let Some(typed) = &record.typed {
        return Ok(SketchConstraint {
            id: record.id.clone(),
            sketch: record.sketch.clone(),
            relation: typed_relation(typed),
            name: None,
            active: None,
            native_options: NativeOptions::new(),
            source_settings: BTreeMap::new(),
            native_ref: record.native_ref.clone().and_then(native_record_id),
        });
    }
    let kind = NonBlankString::new(format!("catia:{}", record.kind.as_str()))
        .ok_or_else(|| CodecError::malformed("CATIA sketch constraint kind is blank"))?;
    let mut native_options = NativeOptions::new();
    for (name, text) in &record.properties {
        let key = name.strip_prefix("catia_").unwrap_or(name.as_str());
        let key = CodecName::new(&cadmpeg_ir::codec_id!("catia"), key).ok_or_else(|| {
            CodecError::malformed("CATIA sketch constraint property name is blank")
        })?;
        native_options.insert(key, text_option(text)?);
    }
    operand_options(&record.operand, &mut native_options)?;
    Ok(SketchConstraint {
        id: record.id.clone(),
        sketch: record.sketch.clone(),
        relation: SketchRelation::Native {
            kind,
            operands: vec![model_operand(&record.operand, at)?],
            values: Vec::new(),
        },
        name: None,
        active: None,
        native_options,
        source_settings: BTreeMap::new(),
        native_ref: record.native_ref.clone().and_then(native_record_id),
    })
}

fn typed_relation(typed: &TypedConstraint) -> SketchRelation<Planar> {
    match typed {
        TypedConstraint::Horizontal(line) => SketchRelation::Horizontal {
            a: Operand::Entity(line.clone()),
            b: None,
        },
        TypedConstraint::Vertical(line) => SketchRelation::Vertical {
            a: Operand::Entity(line.clone()),
            b: None,
        },
        TypedConstraint::Parallel(a, b) => SketchRelation::Parallel {
            a: Operand::Entity(a.clone()),
            b: Operand::Entity(b.clone()),
        },
    }
}

/// The stored operand as one `Model` pick. The pick's name is the operand's
/// record, else its object index. An operand with neither is unread: its
/// class is not a name, and stays the `operand.kind` option.
fn model_operand(operand: &ConstraintOperand, at: Anchor) -> Result<Operand<Planar>, CodecError> {
    let named = operand
        .native_ref
        .as_deref()
        .and_then(|text| NonBlankString::new(text.to_owned()));
    let Some(value) = named.clone().map(NativeNameValue::Text).or_else(|| {
        operand
            .object_index
            .map(|index| NativeNameValue::Integers(vec![i64::from(index)]))
    }) else {
        return Ok(Operand::Model(Box::new(selections::unread(at))));
    };
    let pick = Picked {
        native: Some(NativeName {
            codec: cadmpeg_ir::codec_id!("catia"),
            value,
        }),
        ..selections::picked(PickTarget::Native { within: None })
    };
    Ok(Operand::Model(Box::new(selections::named(at, vec![pick])?)))
}

/// Options for what the operand stores beside the pick's own name. The class
/// is always an option.
fn operand_options(
    operand: &ConstraintOperand,
    options: &mut NativeOptions,
) -> Result<(), CodecError> {
    let named = operand
        .native_ref
        .as_deref()
        .is_some_and(|text| NonBlankString::new(text.to_owned()).is_some());
    let pick_is_index = !named && operand.object_index.is_some();
    let mut entries = Vec::new();
    entries.push(("kind", text_option(operand.native_kind.as_str())?));
    if let Some(field) = &operand.field {
        entries.push((
            "field",
            NativeOption::Text(Dimension::Literal(field.clone())),
        ));
    }
    if let Some(role) = operand.role {
        entries.push((
            "role",
            NativeOption::Integer(Dimension::Literal(i64::from(role))),
        ));
    }
    if let Some(index) = operand.object_index.filter(|_| !pick_is_index) {
        entries.push((
            "index",
            NativeOption::Integer(Dimension::Literal(i64::from(index))),
        ));
    }
    for (name, value) in entries {
        let key = CodecName::new(&cadmpeg_ir::codec_id!("catia"), &format!("operand.{name}"))
            .ok_or_else(|| CodecError::malformed("CATIA sketch operand option name is blank"))?;
        options.insert(key, value);
    }
    Ok(())
}

fn text_option(text: &str) -> Result<NativeOption, CodecError> {
    match NonBlankString::new(text.to_owned()) {
        Some(text) => Ok(NativeOption::Text(Dimension::Literal(text))),
        None => BlankText::new(text.to_owned())
            .map(NativeOption::Blank)
            .ok_or_else(|| CodecError::malformed("CATIA sketch constraint text is blank")),
    }
}
