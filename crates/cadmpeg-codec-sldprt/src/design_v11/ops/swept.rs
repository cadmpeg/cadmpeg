// SPDX-License-Identifier: Apache-2.0
//! Sweeps, lofts and ribs.

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::design::ops::swept::{
    Guide, Loft, LoftShape, Rib, Section, SectionForm, SectionShape, SpineLimits, Sweep,
    SweepControls, SweepOrientation, SweepSection, Twist,
};
use cadmpeg_ir::design::options::{
    BodyForm, Boolean, BooleanOp, NativeOptions, ProfileRef, SolidOutput, Targets, Thickness,
    ThinWall, WallSide,
};
use cadmpeg_ir::design::selection::{
    Anchor, MemberOrder, NativeOwner, OrderedSelection, PickTarget, Picked, Picks, Selection,
};
use cadmpeg_ir::ids::Identity;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Angle, Length, PositiveLength};

use super::super::profile_check::{Difference, Unchecked};
use super::super::swept::profile;
use super::picks::{named, text};
use super::sizes::LENGTH;
use super::{sketch_chain, Out, Reader};
use crate::carchive::reader::WalkedSweepCurve;
use crate::classification::{classify, makes_curve, FeatureClass};
use crate::history::classify::matches_alnum_ascii;
use crate::loss::SldprtLossCode;
use crate::records;
use crate::resolved_features::lofts::MIN_SECTIONS;

/// A Boolean explicitly named by the feature's history record.
pub(super) enum SourceBoolean {
    NewBody,
    Apply(BooleanOp),
}

pub(super) fn source_boolean(record: &crate::records::Feature) -> Option<SourceBoolean> {
    let value = record.properties.get("Operation")?;
    if value.eq_ignore_ascii_case("newbody") || value.eq_ignore_ascii_case("new_body") {
        Some(SourceBoolean::NewBody)
    } else if value.eq_ignore_ascii_case("join") {
        Some(SourceBoolean::Apply(BooleanOp::Join))
    } else if value.eq_ignore_ascii_case("cut") {
        Some(SourceBoolean::Apply(BooleanOp::Cut))
    } else if value.eq_ignore_ascii_case("intersect") {
        Some(SourceBoolean::Apply(BooleanOp::Intersect))
    } else {
        None
    }
}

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
        class.contains("Thin_c")
            || matches_alnum_ascii(&self.record.kind, b"cutextrudethin")
            || self.thin_sweep().is_some()
    }

    /// The wall type of a sweep whose options state a wall.
    fn thin_sweep(&self) -> Option<u32> {
        self.context.read.walked_sweep(self.record)?.options?.thin
    }

    /// The wall of a thin feature, by the wall type of its object and its
    /// thickness dimension. A wall on one side lies outside a closed profile
    /// (type `0`) or inside it (type `1`); the side of an open profile is that
    /// of the source.
    fn wall(&mut self) -> Option<ThinWall> {
        let sweep = self.thin_sweep();
        let kind = sweep.or_else(|| self.context.read.thin_wall(self.record))?;
        let class = self.record.input_class.as_deref().unwrap_or_default();
        let number = match sweep {
            Some(_) => "D1",
            None if class.contains("Rev") => "D3",
            None => "D5",
        };
        let name = ["Thickness", number]
            .into_iter()
            .find(|name| self.record.parameters.contains_key(*name))?;
        let sketch = self.profile_sketch();
        let circle = self
            .context
            .read
            .walked_sweep(self.record)
            .is_some_and(|sweep| {
                let options = sweep.options;
                options.is_some_and(|options| options.diameter_m.is_some())
            });
        let closed = circle
            || sketch
                .and_then(|sketch| self.context.stored.get(&sketch))
                .is_some_and(|stored| !stored.loops.is_empty());
        let side = match (kind, closed) {
            (0, true) => WallSide::Outside,
            (1, true) => WallSide::Inside,
            (0, false) => WallSide::Native(cadmpeg_core::nonblank_literal!("sldprt:one_direction")),
            (1, false) => WallSide::Native(cadmpeg_core::nonblank_literal!(
                "sldprt:one_direction_reverse"
            )),
            (2, _) => {
                let value = self.named_size(name, &LENGTH, PositiveLength::new)?;
                return Some(ThinWall::new(Thickness::Symmetric(value)));
            }
            (3, false) if name == "D5" => return self.wall_of_two_sides(),
            _ => return None,
        };
        let value = self.named_size(name, &LENGTH, PositiveLength::new)?;
        Some(ThinWall::new(Thickness::OneSide {
            value: Some(value),
            side: Some(side),
        }))
    }

    /// The wall of a thin extrude with the thickness `D5` on one side of an open
    /// profile and `D6` on the other, where the solid shows the sides. The left
    /// side of the profile is the outside.
    fn wall_of_two_sides(&mut self) -> Option<ThinWall> {
        let mut names = ["D5", "D6"];
        let [first, second] = names.map(|name| self.value(name, &LENGTH, PositiveLength::new));
        let thicknesses = [first?.0?.get(), second?.0?.get()];
        let sketch = self.profile_sketch()?;
        if !super::wall_witness::first_on_left(self, &sketch, thicknesses)? {
            names.reverse();
        }
        let [outside, inside] = names.map(|name| self.named_size(name, &LENGTH, Length::new));
        self.inferred("definition.operation.value.output.body.thickness");
        Some(ThinWall::new(Thickness::Offsets { outside, inside }))
    }

    /// The form of a result that is a `sheet` or a solid.
    pub(super) fn form(&mut self, sheet: bool) -> Option<BodyForm> {
        if self.thin() {
            let wall = self.wall();
            if wall.is_none() {
                self.unread("the wall of a thin feature");
            }
            return wall.map(BodyForm::Thin);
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
        let sheet = class.contains("RefSurface")
            || matches_alnum_ascii(&self.record.kind, b"surfacesweep")
            || matches_alnum_ascii(&self.record.kind, b"surfaceloft");
        let op = if class.contains("Cut") {
            Some(BooleanOp::Cut)
        } else {
            joins.then_some(BooleanOp::Join)
        };
        self.output(sheet, op.as_ref(), true)
    }

    /// The result of a loft. The merge word of a solid loft is `0` where its
    /// result is a body of its own, and `1` or `2` where it joins the bodies.
    fn lofted(&mut self) -> SolidOutput {
        match self.context.read.loft_merge(self.record) {
            Some(0) => SolidOutput {
                body: self.form(false),
                boolean: Some(Boolean::NewBody),
            },
            word => self.swept(matches!(word, Some(1 | 2))),
        }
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
                self.unread(UNREAD_BOOLEAN);
                None
            }
        }
    }

    fn first_body(&mut self) -> Boolean {
        self.inferred(BOOLEAN_FIELD);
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
        found
            .picked
            .push((feature.clone(), name.clone(), sketch.clone()));
        match profile.differences {
            Ok(differs) if !differs.is_empty() => found.differs.push((feature, name, differs)),
            Ok(_) => {}
            Err(why) => found.unchecked.push((feature, name, why)),
        }
        Some(profile.picks)
    }
}

/// The Boolean operation of a feature, from the feature.
pub(in crate::design_v11) const BOOLEAN_FIELD: &str = "definition.operation.value.output.boolean";

/// The operand that the output of a result of unread Boolean operation lacks.
pub(in crate::design_v11) const UNREAD_BOOLEAN: &str = "how the result combines with the bodies";

/// What the check of the profile sketches of a family finds.
#[derive(Default)]
pub(super) struct Profiles {
    /// The features whose sketch's closed regions differ from the profile
    /// loops of the stored records, with their name and how they differ.
    pub(super) differs: Vec<(FeatureId, Option<String>, Vec<Difference>)>,
    /// The features whose sketch's closed regions the check did not compare
    /// with the stored profile, with their name and why.
    pub(super) unchecked: Vec<(FeatureId, Option<String>, Unchecked)>,
    /// The features that pick a sketch, with their name and the sketch.
    pub(super) picked: Vec<(FeatureId, Option<String>, SketchId)>,
}

impl Reader<'_> {
    /// The curves of the sketch `record`, planar or spatial, that the path of
    /// the sweep names, in the order of the path. An alias `<base><n>` of a sketch names the
    /// curves of its base.
    fn stated_chain(&mut self, record: &records::Feature) -> Option<OrderedSelection> {
        let context = self.context;
        let record = context.read.repeated(record).unwrap_or(record);
        let feature = context.features.get(&record.id)?;
        if !context.precedes(feature, &self.feature.id) {
            return None;
        }
        let chain = context.read.sweep_chain(self.record, record)?;
        let sketch = self.sketch_of(&record.id);
        let planar = |curve: &str| {
            let mut entities = context.entities.iter();
            let entity = entities.find(|entity| {
                Some(&entity.sketch) == sketch.as_ref()
                    && entity.native_ref.as_ref().map(Identity::as_str) == Some(curve)
            })?;
            Some(PickTarget::SketchEntity(entity.id.clone()))
        };
        let spatial = |curve: &str| {
            let mut sketches = context.spatial.iter();
            let sketch = sketches.find(|sketch| sketch.sketch.owner == *feature)?;
            let mut entities = sketch.entities.iter();
            let entity = entities
                .find(|entity| entity.native_ref.as_ref().map(Identity::as_str) == Some(curve))?;
            Some(PickTarget::SpatialSketchEntity(entity.id.clone()))
        };
        let picks = chain.into_iter().map(|curve| {
            let target = planar(curve).or_else(|| spatial(curve))?;
            Some(Picked::new(target))
        });
        let picks = named(picks)?;
        Some(self.selection(picks))
    }

    /// The curves of the sketch `record` that are no construction, where they
    /// make one chain, in the order of the chain.
    fn sketch_path(&mut self, record: &str) -> Option<OrderedSelection> {
        let sketch = self.sketch_of(record)?;
        let (entities, curves): (Vec<_>, Vec<_>) = self
            .context
            .entities
            .iter()
            .filter(|entity| entity.sketch == sketch && entity.construction != Some(true))
            .filter_map(|entity| {
                let curve = sketch_chain::curve(&entity.definition);
                let point = curve.is_some_and(|curve| matches!(curve, PlanarCurve::Point(_)));
                (!point).then_some((entity, curve))
            })
            .unzip();
        let curves = curves.into_iter().collect::<Option<Vec<_>>>()?;
        let (order, along) = sketch_chain::order(&curves)?;
        if !along {
            self.out.sweep_paths.push(self.feature.id.clone());
        }
        let picks = order.into_iter().map(|index| {
            let entity = entities[index].id.clone();
            Some(Picked::new(PickTarget::SketchEntity(entity)))
        });
        Some(self.selection(named(picks)?))
    }
}

impl Reader<'_> {
    /// The diameter `diameter_mm` of a generated section: the dimension `D3`
    /// where that holds the value.
    fn section_diameter(&mut self, diameter_mm: f64) -> Option<Dimension<PositiveLength>> {
        let holds = self
            .value("D3", &LENGTH, PositiveLength::new)
            .and_then(|value| value.0)
            .is_some_and(|value| (value.get() - diameter_mm).abs() <= EPS_SECTION_DIAMETER_MM);
        let diameter = PositiveLength::new(diameter_mm);
        if holds {
            return self.bind("D3", &LENGTH, diameter);
        }
        diameter.map(Dimension::Literal)
    }
}

/// How far the stored diameter of a generated section can lie from the
/// dimension that holds it, in millimetres.
const EPS_SECTION_DIAMETER_MM: f64 = 1.0e-6;

pub(super) fn sweep(mut reader: Reader<'_>) -> FeatureOperation {
    let context = reader.context;
    let objects = &context.read.objects;
    let stored = objects.sweeps.get(&reader.record.id);
    let [walked_section, walked_path] = context.read.sweep_sources(reader.record);
    let path = stored
        .and_then(|stored| stored.path.as_deref())
        .or_else(|| {
            context
                .read
                .property_record(reader.record, "Path")
                .map(|record| record.id.as_str())
        });
    let walked = context.read.walked_sweep(reader.record);
    let diameter = stored
        .and_then(|stored| stored.radius)
        .map(|radius| 2.0 * radius.get())
        .or_else(|| Some(walked?.options?.diameter_m? * 1000.0));
    let section = match diameter {
        Some(diameter) => SweepSection::Generated {
            shape: SectionShape::Circle {
                diameter: reader.section_diameter(diameter),
                inner_diameter: None,
            },
            turn: None,
        },
        None => {
            use crate::design_read::nodes::Profile;
            let from_node = match context.stated_profiles.get(&reader.record.id) {
                Some(Profile::Sketch(sketch)) => {
                    Some(Reader::picked(PickTarget::Sketch(sketch.clone())))
                }
                Some(Profile::Record(record)) => reader
                    .sketch(record)
                    .or_else(|| reader.profile_feature())
                    .or_else(|| reader.sketch(&walked_section?.id))
                    .or_else(|| {
                        if context.features.contains_key(record) {
                            return None;
                        }
                        let picks = named(std::iter::once(text(record, None)))?;
                        Some(reader.selection(picks))
                    }),
                Some(Profile::Unread) | None => reader
                    .context
                    .read
                    .profile(reader.record)
                    .and_then(|record| reader.sketch(record))
                    .or_else(|| reader.profile_feature()),
            };
            let profile = from_node.or_else(|| {
                let owned = context.read.children(reader.record);
                let mut profiles = owned
                    .iter()
                    .filter(|child| Some(child.id.as_str()) != path)
                    .filter(|_| path.is_some());
                match (profiles.next(), profiles.next()) {
                    (Some(profile), None) => reader.sketch(&profile.id),
                    _ => None,
                }
            });
            SweepSection::Profile(
                profile
                    .or_else(|| reader.sketch(&walked_section?.id))
                    .unwrap_or_else(|| reader.unread_picks("the section of a sweep")),
            )
        }
    };
    let path_record = path;
    let path = path.and_then(|path| {
        use crate::design_read::SweepPath;
        match context.sweep_paths.get(&reader.record.id) {
            Some(SweepPath::Planar(ids)) => {
                let picks = ids.iter().map(|id| {
                    let id = context
                        .merged
                        .iter()
                        .find(|(dropped, _)| dropped.id == *id)
                        .map_or(id, |(_, kept)| kept);
                    context
                        .entities
                        .iter()
                        .any(|entity| entity.id == *id)
                        .then(|| Picked::new(PickTarget::SketchEntity(id.clone())))
                });
                Some(named(picks).map(|picks| reader.selection(picks)))
            }
            Some(SweepPath::Spatial(ids)) => {
                let picks = ids.iter().map(|id| {
                    context
                        .spatial
                        .iter()
                        .flat_map(|sketch| &sketch.entities)
                        .any(|entity| entity.id == *id)
                        .then(|| Picked::new(PickTarget::SpatialSketchEntity(id.clone())))
                });
                Some(named(picks).map(|picks| reader.selection(picks)))
            }
            Some(SweepPath::Unread) => Some(None),
            Some(SweepPath::Direct) => reader.chain(path).map(Some),
            None if stored.is_some()
                && (reader.sketch_of(path).is_some()
                    || context.spatial.iter().any(|sketch| {
                        context.features.get(path) == Some(&sketch.sketch.owner)
                    })) =>
            {
                Some(None)
            }
            None => reader.chain(path).map(Some),
        }
    });
    // The path that the walk read: a curve feature, or the one chain that the curves of a sketch
    // make. Another sketch can hold more than the path.
    let unsettled = walked_path.filter(|_| !matches!(path, Some(Some(_))));
    let curve = unsettled
        .filter(|record| makes_curve(record))
        .and_then(|record| reader.chain(&record.id))
        .or_else(|| reader.stated_chain(unsettled?))
        .or_else(|| reader.sketch_path(&unsettled?.id));
    let path = match (path, curve) {
        (Some(Some(path)), _) | (_, Some(path)) => Some(path),
        (Some(None), None) => None,
        (None, None) => objects
            .sweep_paths
            .get(&reader.record.id)
            .and_then(|stated| {
                let mut named_features = Vec::new();
                for record in &stated.records {
                    if let Some(feature) = context.features.get(record) {
                        if context.precedes(feature, &reader.feature.id) {
                            named_features.push(feature.clone());
                        }
                    }
                }
                let within = match named_features.as_slice() {
                    [feature] => Some(NativeOwner::Feature(feature.clone())),
                    _ => None,
                };
                let picks = named(std::iter::once(text(&stated.native, within)))?;
                Some(reader.selection(picks))
            }),
    }
    .unwrap_or_else(|| reader.unread_picks("the path of a sweep"));
    let helix = walked_path
        .or_else(|| context.read.record_of_id(path_record?))
        .filter(|record| classify(record) == Some(FeatureClass::Helix));
    // A generated circle stands about the path and normal to it.
    let follows = if matches!(section, SweepSection::Generated { .. }) {
        Some(true)
    } else {
        helix.and_then(|record| super::sweep_witness::follows_helix(&reader, record))
    };
    let shown = follows == Some(true);
    // The curve of the options is that of the path where the path is a curve feature.
    let plain = walked.is_some_and(|sweep| {
        sweep.options.is_some()
            && match &sweep.curve {
                WalkedSweepCurve::Unread => false,
                WalkedSweepCurve::None => true,
                WalkedSweepCurve::Class(class) => {
                    walked_path.is_some_and(|path| path.input_class.as_ref() == Some(class))
                }
            }
    });
    let orientation = (shown || plain && follows.is_none()).then_some(SweepOrientation::FollowPath);
    if orientation.is_some() {
        reader.inferred("definition.operation.value.controls.orientation");
        reader.inferred("definition.operation.value.controls.twist");
        if !shown {
            reader.out.sweep_laws.push(reader.feature.id.clone());
        }
    } else {
        reader.unread("the orientation and the twist of a sweep");
    }
    if reader.record.input_class.is_some() {
        reader.out.sweep_options.push(reader.feature.id.clone());
        if walked.is_none_or(|sweep| sweep.options.is_none()) {
            reader.out.sweep_walls.push(reader.feature.id.clone());
        }
    }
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
        reader.inferred(BOOLEAN_FIELD);
    }
    let twist = orientation
        .as_ref()
        .and_then(|_| Angle::new(0.0))
        .map(|angle| Twist::Angle(Dimension::Literal(angle)));
    FeatureOperation::Sweep(Box::new(Sweep {
        section,
        path,
        controls: SweepControls {
            orientation,
            twist,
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

/// A structural member (`moWeldMemberFeat_c`): a library profile swept along path segments.
pub(super) fn member(mut reader: Reader<'_>) -> FeatureOperation {
    let section = SweepSection::Profile(reader.unread_picks("the profile of a structural member"));
    let path = reader.unread_picks("the path segments of a structural member");
    reader
        .unread("the profile placement, the trims and the merged segments of a structural member");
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
        output: reader.swept(false),
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
}

/// What the loft readers state besides the lofts.
#[derive(Default)]
pub(super) struct LoftLosses {
    /// The lofts that keep sections unread, and which and why.
    sections: Vec<(FeatureId, String)>,
    /// The lofts of three or more sections, with their count.
    order: Vec<(FeatureId, usize)>,
    /// The lofts that keep no guide curves, and why.
    guides: Vec<(FeatureId, String)>,
    /// The lofts whose sections or guides read through an unconfirmed
    /// component-source form.
    short_forms: Vec<FeatureId>,
    /// The lofts that name a guide sketch from a component-profile source.
    guide_profiles: Vec<FeatureId>,
}

impl LoftLosses {
    pub(super) fn notes(&self) -> Vec<LossNote> {
        let sections = self.sections.iter().map(|(feature, clause)| {
            SldprtLossCode::FeatureLoftSectionsUnresolved.note(format!("{feature} {clause}."))
        });
        let order = self.order.iter().map(|(feature, count)| {
            SldprtLossCode::FeatureLoftSectionOrderAssumed.note(format!(
                "{feature} takes its {count} sections in stored order."
            ))
        });
        let guides = self.guides.iter().map(|(feature, reason)| {
            SldprtLossCode::FeatureLoftGuidesUnresolved
                .note(format!("{feature} keeps no guide curves: {reason}."))
        });
        let short_forms = self.short_forms.iter().map(|feature| {
            SldprtLossCode::FeatureComponentSourceFormAssumed.note(format!(
                "{feature} reads a section or a guide through a component source record at child prefix +41, a section tail or a guide tail of eight zero bytes, the component-reference tail, or the header-word source placement."
            ))
        });
        let guide_profiles = self.guide_profiles.iter().map(|feature| {
            SldprtLossCode::FeatureLoftGuideProfileAssumed.note(format!(
                "{feature} names a loft guide from a component profile source."
            ))
        });
        sections
            .chain(order)
            .chain(guides)
            .chain(short_forms)
            .chain(guide_profiles)
            .collect()
    }
}

fn section(profile: ProfileRef) -> Section {
    Section {
        form: SectionForm::Profile(profile),
        flip: None,
        seam: None,
        condition: None,
        trim_support: None,
        spine_point: None,
    }
}

/// Whether `path` names a sketch. A feature result is not a guide curve.
fn names_a_sketch<O: MemberOrder>(path: &Selection<O>) -> bool {
    let Picks::Named(picks) = &path.picks else {
        return false;
    };
    picks
        .as_slice()
        .iter()
        .any(|pick| matches!(pick.target, PickTarget::Sketch(_)))
}

/// The sections and guides that the lanes of the loft store. A section that
/// names no sketch of the design stays unread.
fn stored_loft(reader: &mut Reader<'_>) -> Option<(Vec<Section>, Vec<Guide>)> {
    let context = reader.context;
    let stored = context.read.objects.lofts.get(&reader.record.id)?;
    let feature = reader.feature.id.clone();
    let records = match &stored.sections {
        Ok(records) => records,
        Err(reason) => {
            let clause = format!("keeps no sections: {reason}");
            reader.out.lofts.sections.push((feature.clone(), clause));
            reader.out.lofts.guides.push((feature, reason.clone()));
            return None;
        }
    };
    if stored.short_form {
        reader.out.lofts.short_forms.push(feature.clone());
    }
    let mut sections = Vec::with_capacity(records.len());
    let mut unread = Vec::new();
    for (index, record) in records.iter().enumerate() {
        let profile = match record {
            Ok(record) => reader
                .sketch(record)
                .ok_or_else(|| format!("section record {record} names no sketch of the design")),
            Err(reason) => Err(reason.clone()),
        };
        sections.push(section(profile.unwrap_or_else(|reason| {
            unread.push(format!("section {}: {reason}", index + 1));
            reader.unread_picks("the sections of a loft")
        })));
    }
    if !unread.is_empty() {
        let clause = format!(
            "keeps {} of its {} sections unread: {}",
            unread.len(),
            records.len(),
            unread.join("; ")
        );
        reader.out.lofts.sections.push((feature.clone(), clause));
    }
    if sections.len() > usize::from(MIN_SECTIONS) {
        reader
            .out
            .lofts
            .order
            .push((feature.clone(), sections.len()));
    }
    let guides = match &stored.guides {
        Ok(records) => {
            let mut named_profile = false;
            let guides = records
                .iter()
                .map(|record| {
                    let path = match record {
                        Some(Ok(sketch)) => match reader.chain(sketch) {
                            Some(path) if names_a_sketch(&path) => {
                                named_profile = true;
                                path
                            }
                            _ => reader.unread_picks("the guide curves of a loft"),
                        },
                        Some(Err(_)) | None => reader.unread_picks("the guide curves of a loft"),
                    };
                    Guide {
                        path,
                        tangency: None,
                        influence: None,
                    }
                })
                .collect();
            if named_profile {
                reader.out.lofts.guide_profiles.push(feature);
            }
            guides
        }
        Err(reason) => {
            reader
                .out
                .lofts
                .guides
                .push((feature, (*reason).to_owned()));
            Vec::new()
        }
    };
    Some((sections, guides))
}

pub(super) fn loft(mut reader: Reader<'_>) -> FeatureOperation {
    let (sections, guides) = stored_loft(&mut reader).unwrap_or_else(|| {
        let unread = section(reader.unread_picks("the sections of a loft"));
        (vec![unread.clone(), unread], Vec::new())
    });
    if reader.record.input_class.as_deref() == Some("moNetBlend_c") {
        reader.unread("the second-direction curves of a boundary feature");
    }
    FeatureOperation::Loft(Box::new(Loft {
        start: None,
        sections,
        end: None,
        cross: Vec::new(),
        spine: None,
        guides,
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
        output: reader.lofted(),
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
}

pub(super) fn rib(mut reader: Reader<'_>) -> FeatureOperation {
    let profile = reader
        .profile_sketch()
        .map(|sketch| Reader::picked(PickTarget::Sketch(sketch)));
    reader.unread("the side, the direction and the extent of a rib");
    let boolean = match source_boolean(reader.record) {
        Some(SourceBoolean::NewBody) => Some(Boolean::NewBody),
        Some(SourceBoolean::Apply(op)) => Some(Boolean::Apply {
            op,
            targets: Some(Targets::unread(Anchor::Input)),
        }),
        None if reader.record.properties.contains_key("Operation") => {
            reader.unread("the operation of a rib");
            None
        }
        None => Some(Boolean::Apply {
            op: BooleanOp::Join,
            targets: Some(Targets::unread(Anchor::Input)),
        }),
    };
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
        boolean,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
}
