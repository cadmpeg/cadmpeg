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
use cadmpeg_ir::design::selection::{Anchor, MemberOrder, OrderedSelection, PickTarget, Selection};
use cadmpeg_ir::features::FeatureId;
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::sketches::SketchId;

use super::super::profile_check::{Difference, Unchecked};
use super::super::swept::profile;
use super::sizes::LENGTH;
use super::{Out, Reader};
use crate::history::classify::matches_alnum_ascii;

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

    /// Whether the feature sweeps a wall about its profile.
    pub(super) fn thin(&self) -> bool {
        let class = self.record.input_class.as_deref().unwrap_or_default();
        class.contains("Thin_c") || matches_alnum_ascii(&self.record.kind, b"cutextrudethin")
    }

    /// The form of a result that is a `sheet` or a solid.
    fn form(&mut self, sheet: bool) -> Option<BodyForm> {
        if self.thin() {
            self.unread("the wall of a thin feature");
            return None;
        }
        Some(if sheet {
            BodyForm::Sheet
        } else {
            BodyForm::Solid
        })
    }

    /// The result of the feature, whose record states `op`. A `sheet` is a
    /// body of its own.
    pub(super) fn output(
        &mut self,
        sheet: bool,
        op: Option<&BooleanOp>,
        adds: bool,
    ) -> SolidOutput {
        SolidOutput {
            body: self.form(sheet),
            boolean: if sheet {
                Some(Boolean::NewBody)
            } else {
                self.boolean(op, adds)
            },
        }
    }

    /// The result of a class that cuts, makes a sheet or adds material, the
    /// last where the record states that it `joins`.
    fn swept(&mut self, joins: bool) -> SolidOutput {
        let class = self.record.input_class.as_deref().unwrap_or_default();
        let sheet = class.contains("RefSurface");
        let op = if class.contains("Cut") {
            Some(BooleanOp::Cut)
        } else {
            joins.then_some(BooleanOp::Join)
        };
        self.output(sheet, op.as_ref(), true)
    }

    /// How the result of the feature, whose record states `op`, combines with
    /// the bodies. A join into a part that holds no body is a new body, as is
    /// the result of a class that `adds` material and states no operation.
    fn boolean(&mut self, op: Option<&BooleanOp>, adds: bool) -> Option<Boolean> {
        match op {
            Some(BooleanOp::Join) if !self.body => Some(self.first_body()),
            Some(op) => Some(Boolean::Apply {
                op: op.clone(),
                targets: Some(Targets::unread(Anchor::Input)),
            }),
            None if adds && !self.body => Some(self.first_body()),
            None => {
                self.unread("how the result combines with the bodies");
                None
            }
        }
    }

    fn first_body(&mut self) -> Boolean {
        self.inferred("definition.operation.value.output.boolean");
        Boolean::NewBody
    }

    /// The pick of the profile `sketch`, whose regions are checked against
    /// the stored profile, with what the check finds in `profiles`.
    pub(super) fn profile(
        &mut self,
        sketch: &SketchId,
        solid: bool,
        profiles: impl FnOnce(&mut Out) -> &mut Profiles,
    ) -> Option<OrderedSelection> {
        let profile = profile(sketch, self.context, solid).ok()?;
        let (feature, name) = (self.feature.id.clone(), self.feature.name.clone());
        let found = profiles(self.out);
        match profile.differences {
            Ok(differs) if !differs.is_empty() => found.differs.push((feature, name, differs)),
            Ok(_) => {}
            Err(why) => found.unchecked.push((feature, name, why)),
        }
        Some(profile.picks)
    }
}

/// What the check of the profile sketches of a family finds.
#[derive(Default)]
pub(super) struct Profiles {
    /// The features whose sketch's closed regions differ from the profile
    /// loops of the stored records, with their name and how they differ.
    pub(super) differs: Vec<(FeatureId, Option<String>, Vec<Difference>)>,
    /// The features whose sketch's closed regions the check did not compare
    /// with the stored profile, with their name and why.
    pub(super) unchecked: Vec<(FeatureId, Option<String>, Unchecked)>,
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
            let owned = context.read.children(reader.record);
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
    let joined = objects.joined_sweeps.contains(&reader.record.id);
    let generated = matches!(section, SweepSection::Generated { .. });
    let class = reader.record.input_class.as_deref().unwrap_or_default();
    if generated
        && !joined
        && reader.body
        && !class.contains("Cut")
        && !class.contains("RefSurface")
    {
        let feature = reader.feature.id.clone();
        reader.out.sweep_merges.push(feature);
        reader.inferred("definition.operation.value.output.boolean");
    }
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
        output: reader.swept(joined || generated),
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
        output: reader.swept(false),
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
}

pub(super) fn rib(mut reader: Reader<'_>) -> FeatureOperation {
    let owned = reader.context.read.children(reader.record);
    let profile = match &owned[..] {
        [profile] => reader.sketch(&profile.id),
        _ => None,
    };
    reader.unread("the side, the direction and the extent of a rib");
    FeatureOperation::Rib(Box::new(Rib {
        profile: profile.unwrap_or_else(|| reader.unread_picks("the sketch of a rib")),
        thickness: Some(Thickness::OneSide {
            value: reader.size(&LENGTH, PositiveLength::new, "the thickness of a rib"),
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
