// SPDX-License-Identifier: Apache-2.0
//! Notes as the `semantic text` of a part or a shape aspect.

use cadmpeg_ir::pmi::{PmiAnnotation, PmiTarget};

use super::Writer;
use crate::pmi_words::{is_dimension_label, SEMANTIC_TEXT};
use crate::writer::{refs, string, Ref};

impl<'a> Writer<'_, 'a> {
    pub(super) fn semantic_text(&mut self, annotation: &'a PmiAnnotation, text: &str) {
        let of_part = annotation.targets.iter().all(|target| {
            matches!(target.entity, PmiTarget::Product { .. })
                && target.path.is_none()
                && target.state.is_none()
        });
        let (owner, shape) = if of_part {
            match self.owner(annotation, &annotation.targets) {
                Ok(shape) => (shape, shape),
                Err(why) => return self.charges.not_written(annotation, why),
            }
        } else {
            match self.target_side(annotation) {
                Ok(side) => (self.target_aspect(annotation, &side), side.shape),
                Err(why) => return self.charges.not_written(annotation, why),
            }
        };
        if annotation.targets.is_empty() {
            self.charges
                .reduced(annotation, "a target; the note is on the part");
        }
        let mut name = Self::name(annotation);
        if is_dimension_label(name) {
            self.charges
                .reduced(annotation, "its name, which is that of a dimension");
            name = "";
        }
        let name = string(name);
        let emitter = &mut self.b.emitter;
        let property = emitter.emit(
            "PROPERTY_DEFINITION",
            &format!("'{SEMANTIC_TEXT}','',{owner}"),
        );
        let lines = text.split('\n').map(|line| {
            emitter.emit(
                "DESCRIPTIVE_REPRESENTATION_ITEM",
                &format!("{name},{}", string(line)),
            )
        });
        let lines = lines.collect::<Vec<_>>();
        let representation = emitter.emit(
            "REPRESENTATION",
            &format!("'',{},{}", refs(&lines), self.context),
        );
        emitter.emit(
            "PROPERTY_DEFINITION_REPRESENTATION",
            &format!("{property},{representation}"),
        );
        let general = self.general_property();
        self.b.emitter.emit(
            "GENERAL_PROPERTY_ASSOCIATION",
            &format!("'',$,{general},{property}"),
        );
        self.record(annotation, property, shape);
    }

    fn general_property(&mut self) -> Ref {
        let emitter = &mut self.b.emitter;
        *self.text_property.get_or_insert_with(|| {
            emitter.emit("GENERAL_PROPERTY", &format!("'','{SEMANTIC_TEXT}',$"))
        })
    }
}
