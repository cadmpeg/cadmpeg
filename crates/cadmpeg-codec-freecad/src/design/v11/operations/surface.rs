// SPDX-License-Identifier: Apache-2.0
//! Faces and ruled surfaces stated from the records their properties stored.

use std::collections::BTreeMap;

use cadmpeg_ir::design::ops::surface::{Patch, PatchBounds};
use cadmpeg_ir::design::ops::swept::{Loft, LoftShape, Section, SectionForm};
use cadmpeg_ir::design::options::{NativeOptions, SheetOutput};

use crate::design::surface::{ReadFace, ReadRuled, ReadRuledOrientation};

use super::{
    BodyForm, Boolean, Dimension, FeatureOperation, LossNote, Members, NativeOption,
    NonBlankString, SolidOutput, Stating,
};

/// The design face of `read`, and whether a stored operand is not in it.
pub(super) fn face(
    read: &ReadFace,
    stating: &Stating<'_>,
    losses: &mut Vec<LossNote>,
) -> (FeatureOperation, bool) {
    let picks = stating
        .curves(&read.sources)
        .and_then(|picks| Members::new(picks).ok());
    if picks.is_none() {
        stating.note(&["face sources"], losses);
    }
    let class = NonBlankString::new(read.face_maker.clone())
        .map(|class| NativeOption::Text(Dimension::Literal(class)));
    let operation = FeatureOperation::Patch(Box::new(Patch {
        bounds: PatchBounds::Profile(stating.selection(picks, &read.sources.property)),
        passing: None,
        planar: None,
        simplified: None,
        output: SheetOutput {
            solid: None,
            boolean: Some(Boolean::NewBody),
        },
        native_options: class
            .map(|class| (cadmpeg_ir::codec_name!("fcstd:FaceMakerClass"), class))
            .into_iter()
            .collect(),
        source_settings: NativeOptions::new(),
    }));
    (operation, false)
}

/// The design loft of the two curves of `read`, and whether a stored operand
/// is not in it. Orientation 0 lets the modeler pick the second curve's sense.
pub(super) fn ruled(
    read: &ReadRuled,
    stating: &Stating<'_>,
    losses: &mut Vec<LossNote>,
) -> (FeatureOperation, bool) {
    let flips = [
        None,
        match read.orientation {
            ReadRuledOrientation::Automatic => None,
            ReadRuledOrientation::Forward => Some(Dimension::Literal(false)),
            ReadRuledOrientation::Reversed => Some(Dimension::Literal(true)),
        },
    ];
    let sections = read
        .curves
        .iter()
        .zip(flips)
        .map(|(curve, flip)| {
            let picks = stating
                .curves(curve)
                .and_then(|picks| Members::new(picks).ok());
            if picks.is_none() {
                stating.note(&["ruled surface curve"], losses);
            }
            Section {
                form: SectionForm::Profile(stating.selection(picks, &curve.property)),
                flip,
                seam: None,
                condition: None,
                trim_support: None,
                spine_point: None,
            }
        })
        .collect();
    let operation = FeatureOperation::Loft(Box::new(Loft {
        start: None,
        sections,
        end: None,
        cross: Vec::new(),
        spine: None,
        guides: Vec::new(),
        correspondence: None,
        shape: LoftShape {
            style: None,
            max_degree: None,
            rebuild: None,
            ruled: Some(Dimension::Literal(true)),
            closed: Some(Dimension::Literal(false)),
            relimit: None,
            merge_tangent_faces: None,
            smoothing: None,
            section_law: None,
        },
        output: SolidOutput {
            body: Some(BodyForm::Sheet),
            boolean: Some(Boolean::NewBody),
        },
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    }));
    (operation, false)
}
