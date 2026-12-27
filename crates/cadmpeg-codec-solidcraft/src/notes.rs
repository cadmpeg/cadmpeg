// SPDX-License-Identifier: Apache-2.0
//! Notes.
//!
//! A note is a text callout anchored to a point of the design. It decodes
//! to a PMI note at that point; a hidden note is not visible. The whole
//! `notes` section also stays a retained record, which each note names.

use cadmpeg_core::decode::u64_from_index;
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{Identity, IdentityKey, PmiId};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::pmi::{Placement, PmiAnnotation, PmiDefinition, Presentation, PresentationForm};
use cadmpeg_ir::units::FinitePoint3;
use serde_json::Value;

use crate::loss::SolidcraftLossCode;
use crate::section::SectionOutcome;

fn anchor(value: Option<&Value>) -> Option<FinitePoint3> {
    let value = value?;
    let coordinate = |index: usize, key: &str| match value.as_array() {
        Some(array) => array.get(index)?.as_f64(),
        None => value.get(key)?.as_f64(),
    };
    FinitePoint3::new(Point3::new(
        coordinate(0, "x")?,
        coordinate(1, "y")?,
        coordinate(2, "z")?,
    ))
}

pub(crate) fn notes(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    document: &serde_json::Map<String, Value>,
    ir: &mut CadIr,
) -> Result<SectionOutcome, CodecError> {
    let (mut outcome, records) = SectionOutcome::of(document, "notes");
    ctx.charge_entities(u64_from_index(records.len()), "decode notes")?;
    let namespace = cadmpeg_ir::identity_namespace!("solidcraft", "design", "note");
    let section = Identity::compose(
        &cadmpeg_ir::identity_namespace!("solidcraft", "native", "section"),
        IdentityKey::encode_segment("notes"),
    );
    for (index, record) in records.iter().enumerate() {
        outcome.expect_fields(record, &["id", "text", "anchor", "hidden"]);
        let key = record
            .get("id")
            .and_then(Value::as_u64)
            .map_or_else(|| index.to_string(), |id| id.to_string());
        let (Some(text), Some(at)) = (
            record.get("text").and_then(Value::as_str),
            anchor(record.get("anchor")),
        ) else {
            outcome.unread = true;
            outcome
                .losses
                .push(SolidcraftLossCode::DocumentSectionUndecoded.note(format!(
                    "note {key} has no text or anchor, so it stays in the retained section"
                )));
            continue;
        };
        let mut presentation = Presentation::new(
            Some(text.to_owned()),
            Some(Placement::Point(at)),
            Vec::new(),
        );
        presentation.form = Some(PresentationForm::Note);
        let mut annotation = PmiAnnotation::new(
            PmiId::compose(&namespace, IdentityKey::encode_segment(&key)),
            Vec::new(),
            PmiDefinition::Presentation(presentation),
        );
        annotation.name = Some(format!("note:{key}"));
        if record.get("hidden").and_then(Value::as_bool) == Some(true) {
            annotation.visible = Some(false);
        }
        annotation.native_ref = Some(section.clone());
        ir.model.pmi.push(annotation);
    }
    Ok(outcome)
}
