// SPDX-License-Identifier: Apache-2.0
//! Sweeps, lofts and ribs.

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::design::ops::shared::Limit;
use cadmpeg_ir::design::ops::sketch::{Planar, SketchEntity};
use cadmpeg_ir::design::ops::swept::{
    Guide, Loft, LoftShape, Rib, RibGrowth, Section, SectionForm, SectionShape, SpineLimits, Sweep,
    SweepControls, SweepOrientation, SweepSection, Twist,
};
use cadmpeg_ir::design::options::{
    BodyForm, Boolean, BooleanOp, NativeOptions, ProfileRef, SolidOutput, Targets, Thickness,
    ThinWall, WallSide,
};
use cadmpeg_ir::design::selection::{
    Anchor, MemberOrder, NativeOwner, OrderedSelection, PickTarget, Picks, Selection,
};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Angle, Length, PositiveLength};
use cadmpeg_ir::units::UnitVector3;

use super::super::profile_check::{Difference, Unchecked};
use super::super::swept::profile;
use super::datum::resolved;
use super::picks::{named, text};
use super::sizes::{ANGLE, LENGTH};
use super::{Out, Reader};
use crate::classification::{classify, FeatureClass};
use crate::history::classify::matches_alnum_ascii;
use crate::history::extrude_direction::{points, Curve};
use crate::loss::SldprtLossCode;
use crate::resolved_features::lofts::MIN_SECTIONS;
use crate::resolved_features::transforms::Frame;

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
        class.contains("Thin_c") || matches_alnum_ascii(&self.record.kind, b"cutextrudethin")
    }

    /// The wall of a thin feature, by the wall type of its object and its
    /// thickness dimension. A wall on one side lies outside a closed profile
    /// (type `0`) or inside it (type `1`); the side of an open profile is that
    /// of the source.
    fn wall(&mut self) -> Option<ThinWall> {
        let kind = self.context.read.thin_wall(self.record)?;
        let class = self.record.input_class.as_deref().unwrap_or_default();
        let number = if class.contains("Rev") { "D3" } else { "D5" };
        let name = ["Thickness", number]
            .into_iter()
            .find(|name| self.record.parameters.contains_key(*name))?;
        let sketch = self.profile_sketch();
        let closed = sketch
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
            _ => return None,
        };
        let value = self.named_size(name, &LENGTH, PositiveLength::new)?;
        Some(ThinWall::new(Thickness::OneSide {
            value: Some(value),
            side: Some(side),
        }))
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
    let section = match stored.and_then(|stored| stored.radius) {
        Some(radius) => SweepSection::Generated {
            shape: SectionShape::Circle {
                diameter: PositiveLength::new(2.0 * radius.get()).map(Dimension::Literal),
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
                        .then(|| super::super::sketch::pick(PickTarget::SketchEntity(id.clone())))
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
                        .then(|| {
                            super::super::sketch::pick(PickTarget::SpatialSketchEntity(id.clone()))
                        })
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
    // The path that the walk read, where it is a curve feature. A sketch can hold more than the
    // path.
    let curve = walked_path
        .filter(|record| {
            matches!(
                classify(record),
                Some(
                    FeatureClass::Helix
                        | FeatureClass::ProjectedCurve
                        | FeatureClass::CompositeCurve
                        | FeatureClass::EquationCurve
                )
            )
        })
        .and_then(|record| reader.chain(&record.id));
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
    let orientation = helix
        .filter(|record| super::sweep_witness::follows_helix(&reader, record))
        .map(|_| SweepOrientation::FollowPath);
    if orientation.is_some() {
        reader.inferred("definition.operation.value.controls.orientation");
        reader.inferred("definition.operation.value.controls.twist");
    } else {
        reader.unread("the orientation and the twist of a sweep");
    }
    if reader.record.input_class.is_some() {
        reader.out.sweep_options.push(reader.feature.id.clone());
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
    // A section whose lines keep together about the axis has no twist.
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
        output: reader.swept(false),
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
}

/// The wall of a rib as the points of its thickness dimension place it
/// against the plane of its sketch.
#[derive(Debug, Clone, PartialEq)]
enum RibWall {
    /// The thickness lies in the sketch plane, so the wall grows along the
    /// normal of that plane.
    InPlane,
    /// The thickness lies along the normal of the sketch plane, on both sides
    /// of the plane or on the one `side` of it.
    Across { side: Option<WallSide> },
}

/// Where the points `start` and `end`, in millimetres, place the wall of a rib
/// whose sketch has the frame `frame`. The normal of the frame states the
/// outer side.
fn rib_wall(start: Point3, end: Point3, (origin, normal, _): Frame) -> Option<RibWall> {
    let normal = normal.get();
    let normal = normal.scale(normal.norm().recip());
    let span = end.vector_from(start);
    let across = span.dot(normal);
    if across.abs() <= EPS_RIB_POINTS {
        return Some(RibWall::InPlane);
    }
    if span.cross(normal).norm() > EPS_RIB_POINTS {
        return None;
    }
    let [start, end] = [start, end].map(|point| point.vector_from(origin.get()).dot(normal));
    let side = if (start + end).abs() <= EPS_RIB_POINTS {
        None
    } else if start.abs().min(end.abs()) <= EPS_RIB_POINTS {
        Some(if start + end > 0.0 {
            WallSide::Outside
        } else {
            WallSide::Inside
        })
    } else {
        return None;
    };
    Some(RibWall::Across { side })
}

/// The millimetres in a metre, the unit of the points of a dimension.
const MM_PER_M: f64 = 1000.0;

/// The largest distance, in millimetres, of a point of a thickness dimension
/// from the place that it is read to have.
const EPS_RIB_POINTS: f64 = 1.0e-6;

/// The points, in millimetres, between which the thickness dimension `name` of
/// a rib is measured, where every lane that writes them holds the same ones.
fn rib_points(reader: &Reader<'_>, name: &str) -> Option<[Point3; 2]> {
    let mut lanes = reader
        .context
        .read
        .measured(reader.record, name)
        .into_iter()
        .map(|(start, end)| {
            [start, end].map(|[x, y, z]| Point3::new(x * MM_PER_M, y * MM_PER_M, z * MM_PER_M))
        });
    let first = lanes.next()?;
    lanes
        .all(|[start, end]| {
            start.distance(first[0]) <= EPS_RIB_POINTS && end.distance(first[1]) <= EPS_RIB_POINTS
        })
        .then_some(first)
}

/// The direction of the line `entity`, on a sketch with the frame `frame`,
/// where the points `start` and `end` of the thickness dimension of a rib are
/// measured across it: the dimension is measured at the middle of a line of
/// the rib's sketch, square to it. One of the points, or the middle of both,
/// is the middle of that line.
fn rib_line(
    frame: Frame,
    entity: &SketchEntity<Planar>,
    [start, end]: [Point3; 2],
) -> Option<Vector3> {
    if entity.construction == Some(true) {
        return None;
    }
    let curve @ Curve::Line(..) = super::extrude::curve(entity)? else {
        return None;
    };
    let [first, last, middle] = <[Point3; 3]>::try_from(points(frame, &[curve])?).ok()?;
    let line = last.vector_from(first);
    let span = end.vector_from(start);
    let square = line.dot(span).abs() <= EPS_RIB_POINTS * line.norm();
    let at_middle = [start, start.translated(span, 0.5), end]
        .iter()
        .any(|place| place.distance(middle) <= EPS_RIB_POINTS);
    (square && at_middle && line.norm() > 0.0).then(|| line.scale(line.norm().recip()))
}

/// The one sketch before the rib with a line across which the points
/// `measured` of its thickness dimension lie.
fn rib_measured_sketch(reader: &Reader<'_>, measured: [Point3; 2]) -> Option<SketchId> {
    let context = reader.context;
    let mut found: Option<&SketchId> = None;
    for entity in context.entities {
        if found == Some(&entity.sketch) {
            continue;
        }
        let Some(frame) = context.stored.get(&entity.sketch).and_then(|s| s.frame) else {
            continue;
        };
        if rib_line(frame, entity, measured).is_none() {
            continue;
        }
        let mut features = context
            .sketch_of
            .iter()
            .filter(|(_, sketch)| **sketch == entity.sketch)
            .map(|(feature, _)| feature);
        if !features
            .any(|feature| context.order.get(feature) < context.order.get(&reader.feature.id))
        {
            continue;
        }
        if found.is_some() {
            return None;
        }
        found = Some(&entity.sketch);
    }
    found.cloned()
}

/// The thickness and the growth of a rib of the sketch `sketch`. The points
/// `measured` of the thickness dimension give the side of the sketch plane that
/// the wall lies on. The middle of those points lies on the open face of the
/// wall, so the face that the solid stores there, square to the line of the
/// sketch, gives the side of the curves that the wall grows to: against the
/// outward normal of that face.
fn rib_thickness(
    reader: &mut Reader<'_>,
    sketch: Option<&SketchId>,
    measured: Option<[Point3; 2]>,
) -> (Thickness, Option<RibGrowth>) {
    let value = reader.size(&LENGTH, PositiveLength::new, "the thickness of a rib");
    let context = reader.context;
    let frame = sketch.and_then(|sketch| context.stored.get(sketch)?.frame);
    let length = value.as_ref().and_then(|value| {
        let value = match value {
            Dimension::Literal(value) => Dimension::Literal(Length::new(value.get())?),
            Dimension::Parameter(parameter) => Dimension::Parameter(parameter.clone()),
            Dimension::Negated(_) => return None,
        };
        reader.amount(&value)
    });
    let placed = measured.zip(frame).and_then(|([start, end], frame)| {
        let span = end.vector_from(start);
        let held = length.is_none_or(|length| (span.norm() - length.get()).abs() <= EPS_RIB_POINTS);
        let wall = rib_wall(start, end, frame).filter(|_| held)?;
        Some(((wall, start.translated(span, 0.5)), frame))
    });
    let unplaced = |value| Thickness::OneSide { value, side: None };
    let Some(((wall, middle), frame)) = placed else {
        reader.unread("the side of the sketch plane that the wall of a rib lies on");
        reader.unread("the direction of a rib");
        return (unplaced(value), None);
    };
    let (_, normal, _) = frame;
    let normal = normal.get();
    let normal = normal.scale(normal.norm().recip());
    let line = sketch.zip(measured).and_then(|(sketch, measured)| {
        context
            .entities
            .iter()
            .filter(|entity| entity.sketch == *sketch)
            .find_map(|entity| rib_line(frame, entity, measured))
    });
    let across = matches!(wall, RibWall::Across { .. });
    let outward = context.solid.outward(middle, |outward| {
        let along = outward.dot(normal).abs();
        if across {
            let square = line.is_some_and(|line| outward.dot(line).abs() <= EPS_RIB_FACE);
            along <= EPS_RIB_FACE && square
        } else {
            along >= 1.0 - EPS_RIB_FACE
        }
    });
    let growth = outward
        .and_then(|outward| UnitVector3::new(outward.scale(-1.0)))
        .map(|direction| RibGrowth::Along(resolved(direction)));
    if growth.is_some() {
        reader.inferred("definition.operation.value.growth");
    } else {
        reader.unread("the side of its curves that a rib grows to");
    }
    match wall {
        RibWall::InPlane => {
            reader.unread("the side of its curves that the wall of a rib lies on");
            (unplaced(value), Some(growth.unwrap_or(RibGrowth::Normal)))
        }
        RibWall::Across { side } => {
            let thickness = match (side, value) {
                (None, Some(value)) => Thickness::Symmetric(value),
                (side, value) => Thickness::OneSide { value, side },
            };
            (thickness, Some(growth.unwrap_or(RibGrowth::InPlane)))
        }
    }
}

/// How far from exact the cosine between the open face of a rib's wall and the
/// normal of the sketch plane can lie.
const EPS_RIB_FACE: f64 = 1.0e-8;

/// The draft angle of a rib: its one angle dimension.
fn rib_draft(reader: &mut Reader<'_>) -> Option<Dimension<Angle>> {
    let mut names = reader.dimensions();
    names.retain(|name| reader.holds(name, &ANGLE));
    let draft = match names[..] {
        [] => return None,
        [name] => reader.named_size(name, &ANGLE, Angle::new),
        _ => None,
    };
    reader.unread(if draft.is_some() {
        "the sense of the draft of a rib and the end that its thickness is stated at"
    } else {
        "the draft of a rib"
    });
    draft
}

/// The operation of a rib. No record of it holds an extent: a rib fills the
/// space between its curves and the material that it meets.
pub(super) fn rib(mut reader: Reader<'_>) -> FeatureOperation {
    let measured = reader
        .size_name()
        .and_then(|name| rib_points(&reader, name));
    let sketch = reader.profile_sketch().or_else(|| {
        let sketch = rib_measured_sketch(&reader, measured?)?;
        reader.inferred("definition.operation.value.profile");
        Some(sketch)
    });
    let (thickness, growth) = rib_thickness(&mut reader, sketch.as_ref(), measured);
    let draft = rib_draft(&mut reader);
    let profile = sketch.map(|sketch| Reader::picked(PickTarget::Sketch(sketch)));
    reader.inferred("definition.operation.value.extent");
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
        thickness: Some(thickness),
        growth,
        flipped: None,
        extent: Some(Limit::Next),
        draft,
        thickness_at: None,
        root_fillet: None,
        extend_profile: None,
        boolean,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
}
