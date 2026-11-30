// SPDX-License-Identifier: Apache-2.0
//! A loft stated from the record its properties stored.

use std::collections::BTreeMap;

use cadmpeg_ir::design::ops::swept::{Loft, LoftShape, Section, SectionForm};

use crate::design::extrude::as_profile_ref;
use crate::design::loft::ReadLoft;

use super::{
    flag, profile, stated_boolean, Anchor, BodyForm, Feature, FeatureOperation, FreecadLossCode,
    LossNote, NativeOption, SolidOutput,
};

/// The design loft of `read`. Every operand the record holds has a field.
pub(super) fn state(
    read: &ReadLoft,
    feature: &Feature,
    ordered: bool,
    parameters: &[super::DesignParameter],
    sketches: &[super::Sketch],
    losses: &mut Vec<LossNote>,
) -> FeatureOperation {
    let anchor = if ordered {
        Anchor::Input
    } else {
        Anchor::Current
    };
    let mut sections = Vec::new();
    for section in &read.sections {
        let (selection, partial) = profile(&as_profile_ref(section), sketches, &anchor);
        if partial {
            losses.push(FreecadLossCode::FeatureOperandNotTransferred.note(format!(
                "{}: loft profile has no complete design projection",
                feature.id
            )));
        }
        sections.push(Section {
            form: SectionForm::Profile(selection),
            flip: None,
            seam: None,
            condition: None,
            trim_support: None,
            spine_point: None,
        });
    }
    let mut source_settings = BTreeMap::new();
    source_settings.insert(
        cadmpeg_ir::codec_name!("fcstd:Linearize"),
        NativeOption::Bool(flag(feature, parameters, "Linearize", read.curve.linearize)),
    );
    let mut native_options = BTreeMap::new();
    if let Some(allow) = read.allow_multi {
        native_options.insert(
            cadmpeg_ir::codec_name!("fcstd:AllowMultiFace"),
            NativeOption::Bool(flag(feature, parameters, "AllowMultiFace", allow)),
        );
    }
    FeatureOperation::Loft(Box::new(Loft {
        start: None,
        sections,
        end: None,
        cross: Vec::new(),
        spine: None,
        guides: Vec::new(),
        correspondence: None,
        shape: LoftShape {
            style: None,
            max_degree: read.max_degree.map(|degree| {
                super::dimension(
                    feature,
                    parameters,
                    "MaxDegree",
                    degree,
                    f64::from(degree.get()),
                )
            }),
            rebuild: None,
            ruled: Some(flag(feature, parameters, "Ruled", read.curve.ruled)),
            closed: Some(flag(feature, parameters, "Closed", read.curve.closed)),
            relimit: None,
            merge_tangent_faces: None,
            smoothing: None,
            section_law: None,
        },
        output: SolidOutput {
            body: Some(if read.solid {
                BodyForm::Solid
            } else {
                BodyForm::Sheet
            }),
            boolean: Some(stated_boolean(read.boolean, &anchor)),
        },
        native_options,
        source_settings,
    }))
}
