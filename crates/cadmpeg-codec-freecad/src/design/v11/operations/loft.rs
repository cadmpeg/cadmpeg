// SPDX-License-Identifier: Apache-2.0
//! A loft stated from the record its properties stored.

use std::collections::BTreeMap;

use cadmpeg_ir::design::ops::swept::{Loft, LoftShape, Section, SectionForm};

use crate::design::loft::ReadLoft;

use super::{
    stated_boolean, BodyForm, FeatureOperation, LossNote, NativeOption, SolidOutput, Stating,
};

pub(super) fn state(
    read: &ReadLoft,
    stating: &Stating<'_>,
    losses: &mut Vec<LossNote>,
) -> (FeatureOperation, bool) {
    let mut sections = Vec::new();
    for section in &read.sections {
        let (selection, partial) = stating.profile(section);
        if partial {
            stating.note(&["loft profile"], losses);
        }
        sections.push(Section::new(SectionForm::Profile(selection)));
    }
    let mut source_settings = BTreeMap::new();
    if let Some(linearize) = read.curve.linearize {
        source_settings.insert(
            cadmpeg_ir::codec_name!("fcstd:Linearize"),
            NativeOption::Bool(stating.flag("Linearize", linearize)),
        );
    }
    let mut native_options = BTreeMap::new();
    if let Some(allow) = read.allow_multi.stored() {
        native_options.insert(
            cadmpeg_ir::codec_name!("fcstd:AllowMultiFace"),
            NativeOption::Bool(stating.flag("AllowMultiFace", allow)),
        );
    }
    let operation = FeatureOperation::Loft(Box::new(Loft {
        sections,
        native_options,
        source_settings,
        ..Loft::new(
            LoftShape {
                max_degree: read
                    .max_degree
                    .map(|degree| stating.dimension("MaxDegree", degree, f64::from(degree.get()))),
                ruled: Some(stating.flag("Ruled", read.curve.ruled)),
                closed: Some(stating.flag("Closed", read.curve.closed)),
                ..LoftShape::new()
            },
            SolidOutput {
                body: Some(if read.solid {
                    BodyForm::Solid
                } else {
                    BodyForm::Sheet
                }),
                boolean: Some(stated_boolean(read.boolean, &stating.anchor)),
                ..SolidOutput::new()
            },
        )
    }));
    (operation, false)
}
