// SPDX-License-Identifier: Apache-2.0
//! Sweeps, lofts and ribs.

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::swept::{
    Loft, LoftShape, Rib, Section, SectionForm, SectionShape, SpineLimits, Sweep, SweepControls,
    SweepSection,
};
use cadmpeg_ir::design::options::{
    BodyForm, Boolean, BooleanOp, NativeOptions, SolidOutput, Targets, Thickness,
};
use cadmpeg_ir::design::selection::{Anchor, MemberOrder, PickTarget, Selection};
use cadmpeg_ir::design::units::Quantity;
use cadmpeg_ir::scalar::PositiveLength;

use super::Reader;
use crate::classification::{classify, FeatureClass};
use crate::history::literals::parse_positive_dimension_length_mm;
use crate::records;

impl Reader<'_> {
    /// The sketch or the curve of the history record `record`.
    fn chain<O: MemberOrder>(&self, record: &str) -> Option<Selection<O>> {
        let context = self.context;
        self.sketch(record).or_else(|| {
            let feature = context.features.get(record)?;
            context
                .precedes(feature, &self.feature.id)
                .then(|| Self::picked(PickTarget::FeatureResult(feature.clone())))
        })
    }

    /// The sketches that the record owns, in the order it lists them.
    fn owned_sketches(&self) -> Vec<&records::Feature> {
        let Some(children) = self.record.properties.get("DissectableChildren") else {
            return Vec::new();
        };
        children
            .split(',')
            .filter_map(|source| {
                self.context
                    .read
                    .record_of_source(source.trim().parse().ok()?)
            })
            .filter(|child| classify(child) == Some(FeatureClass::Sketch))
            .collect()
    }

    /// The result of a class that cuts, makes a sheet or adds material, the
    /// last where the record states that it `joins`.
    fn output(&mut self, joins: bool) -> SolidOutput {
        let class = self.record.input_class.as_deref().unwrap_or_default();
        let apply = |op| Boolean::Apply {
            op,
            targets: Some(Targets::unread(Anchor::Input)),
        };
        let (body, boolean) = if class.contains("RefSurface") {
            (BodyForm::Sheet, None)
        } else if class.contains("Cut") {
            (BodyForm::Solid, Some(apply(BooleanOp::Cut)))
        } else if joins && self.body {
            (BodyForm::Solid, Some(apply(BooleanOp::Join)))
        } else {
            (BodyForm::Solid, (!self.body).then_some(Boolean::NewBody))
        };
        if boolean.is_none() {
            self.unread("how the result combines with the bodies");
        }
        SolidOutput {
            body: Some(body),
            boolean,
        }
    }
}

pub(super) fn sweep(mut reader: Reader<'_>) -> FeatureOperation {
    let context = reader.context;
    let objects = &context.read.objects;
    let stored = objects.sweeps.get(&reader.record.id);
    let path = stored.and_then(|stored| stored.path.as_deref());
    let section = match stored.and_then(|stored| stored.radius) {
        Some(radius) => SweepSection::Generated {
            shape: SectionShape::Circle {
                diameter: PositiveLength::new(2.0 * radius.get()).map(Dimension::Literal),
                inner_diameter: None,
            },
            turn: None,
        },
        None => {
            let owned = reader.owned_sketches();
            let mut profiles = owned
                .iter()
                .filter(|child| Some(child.id.as_str()) != path)
                .filter(|_| path.is_some());
            let profile = match (profiles.next(), profiles.next()) {
                (Some(profile), None) => reader.sketch(&profile.id),
                _ => None,
            };
            SweepSection::Profile(
                profile.unwrap_or_else(|| reader.unread_picks("the section of a sweep")),
            )
        }
    };
    let path = path
        .and_then(|path| reader.chain(path))
        .unwrap_or_else(|| reader.unread_picks("the path of a sweep"));
    reader.unread("the orientation and the twist of a sweep");
    FeatureOperation::Sweep(Box::new(Sweep {
        section,
        path,
        controls: SweepControls {
            orientation: None,
            twist: None,
            scaling: None,
        },
        guides: Vec::new(),
        extent: None,
        placement: None,
        limits: SpineLimits {
            start: None,
            end: None,
        },
        transition: None,
        output: reader.output(objects.joined_sweeps.contains(&reader.record.id)),
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
}

pub(super) fn loft(mut reader: Reader<'_>) -> FeatureOperation {
    let unread = [(); 2].map(|()| Section {
        form: SectionForm::Profile(reader.unread_picks("the sections of a loft")),
        flip: None,
        seam: None,
        condition: None,
        trim_support: None,
        spine_point: None,
    });
    FeatureOperation::Loft(Box::new(Loft {
        start: None,
        sections: unread.to_vec(),
        end: None,
        cross: Vec::new(),
        spine: None,
        guides: Vec::new(),
        correspondence: None,
        shape: LoftShape {
            style: None,
            max_degree: None,
            rebuild: None,
            ruled: None,
            closed: None,
            relimit: None,
            merge_tangent_faces: None,
            smoothing: None,
            section_law: None,
        },
        output: reader.output(false),
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
}

pub(super) fn rib(mut reader: Reader<'_>) -> FeatureOperation {
    let owned = reader.owned_sketches();
    let profile = match &owned[..] {
        [profile] => reader.sketch(&profile.id),
        _ => None,
    };
    reader.unread("the side, the direction and the extent of a rib");
    FeatureOperation::Rib(Box::new(Rib {
        profile: profile.unwrap_or_else(|| reader.unread_picks("the sketch of a rib")),
        thickness: Some(Thickness::OneSide {
            value: reader.size(
                Quantity::LENGTH,
                parse_positive_dimension_length_mm,
                "the thickness of a rib",
            ),
            side: None,
        }),
        growth: None,
        flipped: None,
        extent: None,
        draft: None,
        thickness_at: None,
        root_fillet: None,
        extend_profile: None,
        boolean: Some(Boolean::Apply {
            op: BooleanOp::Join,
            targets: Some(Targets::unread(Anchor::Input)),
        }),
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
}
