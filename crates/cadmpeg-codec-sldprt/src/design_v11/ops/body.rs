// SPDX-License-Identifier: Apache-2.0
//! The operations of bodies and faces: combines, splits, deletions, moves,
//! scales, replacements and deformations.

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::construction::kinds;
use cadmpeg_ir::design::construction::Construction;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::{CodecName, NameKind, NativeName, NativeNameValue, TopoName};
use cadmpeg_ir::design::ops::body::{
    Combine, DeleteBodies, DeleteFaces, Flex, FlexKind, Heal, Kept, MoveFaces, PieceForm,
    ReplaceFaces, Retention, ScaleFactors, Split, SplitMethod, SplitMode, SplitTool,
    TransformBodies, TransformMode, TransformStep, Transformation,
};
use cadmpeg_ir::design::ops::dressup::{Offset, OffsetResult, OffsetSet};
use cadmpeg_ir::design::ops::shared::Locus;
use cadmpeg_ir::design::ops::sketch::{EntityDefinition, SpatialCurve};
use cadmpeg_ir::design::options::{BooleanOp, NativeOption, NativeOptions, ProjectionDirection};
use cadmpeg_ir::design::selection::{
    MemberOrder, Members, NativeOwner, PickDomain, PickTarget, Picked, Picks, PrincipalEntity,
    Selection, SetSelection,
};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::scalar::UnitVector3;
use cadmpeg_ir::scalar::{Angle, Length, NonZeroReal};

use super::super::names::body_copies;
use super::super::operation::principal;
use super::picks::{coincident, named, text};
use super::sizes::{ANGLE, LENGTH};
use super::Reader;
use crate::carchive::face_moves::FaceMotion;
use crate::carchive::reader::{WalkedEntity, WalkedSplitForm};
use crate::carchive::references::ReferenceList;
use crate::carchive::surface_words::PieceBox;
use crate::carchive::surface_words::SurfaceWords;
use crate::classification::FeatureClass;
use crate::history::project::modify::body_retention_mode;
use crate::records::classify;
use crate::records::{self, BodyRetention, FeatureContent, FeatureInputBodySelection};
use crate::resolved_features::profiles::ExactProfiles;
use crate::sole::sole;
use crate::stored::ScaleCenter;
use crate::stored::NATIVE_TO_IR;

impl Reader<'_> {
    /// The tools that `picks` name: a sole reference plane, or geometry.
    fn split_tool(&mut self, picks: Vec<Picked>) -> Option<SplitTool> {
        let picks = named(picks.into_iter().map(Some))?;
        Some(SplitTool::of(self.selection(picks), None))
    }

    /// The pieces of `targets` that the feature keeps, each by the body that
    /// it is part of and by the center of its box.
    fn piece_boxes<S>(&mut self, targets: &[Picked], result: PieceNumbers) -> Option<Kept<S>> {
        let boxes = self.context.read.kept_pieces(self.record);
        let owners = piece_owners(targets, boxes, result)?;
        let pieces = boxes.iter().zip(owners).map(|(piece, owner)| {
            let target = targets.get(owner)?;
            let [x, y, z] = piece.center_m.map(|value| value * NATIVE_TO_IR);
            Some(Picked {
                domain: Some(PickDomain::Containing(FinitePoint3::new(Point3::new(
                    x, y, z,
                ))?)),
                ..target.clone()
            })
        });
        let pieces = named(pieces)?;
        let keep = self.selection(pieces);
        // The walk can end before the last piece of the list.
        let count = boxes.first().and_then(|piece| piece.count);
        if count.map(usize::from) != Some(boxes.len()) {
            self.unread("some of the pieces that a trim keeps");
        }
        self.out.surface_words.push(self.feature.id.clone());
        Some(Kept::Pieces {
            keep: Some(Box::new(keep)),
            remove: None,
        })
    }

    fn body<O: MemberOrder>(&mut self, path: &str) -> Option<Selection<O>> {
        let resolved = crate::resolved_features::terminations::combine_path(
            path,
            self.record,
            &self.context.read.features,
            self.context.read.lanes,
        );
        let picked = resolved
            .and_then(|resolved| {
                let producer = self.context.features.get(&resolved.producer)?.clone();
                if !self.context.precedes(&producer, &self.feature.id) {
                    return None;
                }
                for native in &resolved.dependencies {
                    if let Some(dependency) = self.context.features.get(native) {
                        self.context.name(dependency, &self.feature.id);
                    }
                }
                let mut picked = Picked::new(PickTarget::Entity(TopoName::Generated {
                    kind: NameKind::Body,
                    feature: producer,
                    role: None,
                    generator: None,
                    index: None,
                }));
                picked.native = Some(NativeName::text(
                    cadmpeg_ir::codec_id!("sldprt"),
                    cadmpeg_core::text::NonBlankString::new(resolved.local_ids)?,
                ));
                Some(picked)
            })
            .or_else(|| text(path, None))?;
        let picks = named(std::iter::once(Some(picked)))?;
        let mut selection = self.selection(picks);
        selection.native = vec![path.to_owned()].try_into().ok();
        Some(selection)
    }

    pub(super) fn beside<O: MemberOrder>(
        &mut self,
        mut bodies: Selection<O>,
        stored: Option<String>,
    ) -> Selection<O> {
        if let Some(stored) = stored {
            bodies.native = vec![stored].try_into().ok();
            let feature = &self.feature.id;
            if self.out.named_bodies.last() != Some(feature) {
                self.out.named_bodies.push(feature.clone());
            }
        }
        bodies
    }

    pub(super) fn body_selection(&self) -> Option<&FeatureInputBodySelection> {
        sole(
            self.context
                .read
                .lanes
                .iter()
                .flat_map(|lane| &lane.body_selections)
                .filter(|selection| selection.feature_ref == self.record.id),
        )
    }

    pub(super) fn bodies(&mut self, selection: Option<&FeatureInputBodySelection>) -> SetSelection {
        let picks = selection.map(|selection| {
            selection
                .local_body_ids
                .iter()
                .map(|id| {
                    let mut picked = Picked::new(PickTarget::Native { within: None });
                    picked.native = Some(super::super::names::native(&[*id]));
                    picked
                })
                .collect()
        });
        if let Some(bodies) = self.walked_bodies() {
            let ids = selection.map(|selection| local_ids(&selection.local_body_ids));
            return self.beside(bodies, ids);
        }
        match picks.map(Members::new) {
            Some(Ok(picks)) => self.selection(Picks::Named(picks)),
            _ => self.unread_picks("the bodies"),
        }
    }
}

/// The places in `targets` of the bodies that the pieces `boxes` are part of. A
/// face of a piece can be the one that names its body. The pieces of one body
/// of the result have one number, and the numbers follow the order of the
/// targets, so the other pieces have the body of a piece of their number, the
/// body whose name shares the most hops with a face, or that at their number.
///
/// The pieces of a mutual trim join, so their number does not tell their bodies
/// apart: only a face gives the body of each.
fn piece_owners(
    targets: &[Picked],
    boxes: &[PieceBox],
    result: PieceNumbers,
) -> Option<Vec<usize>> {
    if boxes.is_empty() {
        return None;
    }
    if targets.len() == 1 {
        return Some(vec![0; boxes.len()]);
    }
    let lists = targets.iter().map(|target| match &target.native {
        Some(NativeName {
            value: NativeNameValue::Integers(values),
            ..
        }) => values.as_slice(),
        _ => &[],
    });
    let lists = lists.collect::<Vec<_>>();
    // How many leading words the name of each target shares with a face.
    let shared = |piece: &PieceBox, list: &[i64]| {
        let faces = piece.faces.iter().map(|face| {
            let pairs = list.iter().zip(face);
            let shared = pairs.take_while(|(own, word)| **own == i64::from(**word));
            shared.count()
        });
        faces.max().unwrap_or(0)
    };
    let named = |piece: &PieceBox| {
        let faces = piece.identities.iter().map(super::picks::identity_text);
        let faces = faces.collect::<Vec<_>>();
        let whole = |(place, (target, list)): (usize, (&Picked, &&[i64]))| {
            let whole = match &target.native {
                Some(NativeName {
                    value: NativeNameValue::Text(text),
                    ..
                }) => faces.iter().any(|face| face == text.as_str()),
                _ => !list.is_empty() && shared(piece, list) == list.len(),
            };
            whole.then_some(place)
        };
        crate::sole::sole(targets.iter().zip(&lists).enumerate().filter_map(whole))
    };
    let nearest = |piece: &PieceBox| {
        let shared = lists.iter().map(|list| shared(piece, list));
        let shared = shared.collect::<Vec<_>>();
        let most = *shared.iter().max()?;
        let near = shared
            .iter()
            .enumerate()
            .filter_map(|(place, own)| (*own == most).then_some(place));
        crate::sole::sole(near).filter(|_| most >= NAMED_MAKER)
    };
    let owner = |piece: &PieceBox| {
        if result == PieceNumbers::OfTheJoinedBody {
            return named(piece).or_else(|| nearest(piece));
        }
        let mut fellows = boxes.iter().filter(|other| other.number == piece.number);
        named(piece)
            .or_else(|| fellows.find_map(named))
            .or_else(|| nearest(piece))
            .or_else(|| {
                let place = usize::try_from(piece.number).ok()?.checked_sub(1)?;
                (place < targets.len()).then_some(place)
            })
    };
    boxes.iter().map(owner).collect()
}

/// What the number of a piece states.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PieceNumbers {
    /// The body of the result that comes from one trimmed body.
    OfABody,
    /// The body that the pieces of all elements join to.
    OfTheJoinedBody,
}

/// The leading words of a `FACE_ID_2001` list that name the feature of its first
/// hop.
const NAMED_MAKER: usize = 3;

pub(super) fn local_ids(ids: &[u32]) -> String {
    let ids = ids.iter().map(u32::to_string).collect::<Vec<_>>();
    format!("sldprt:feature-input:local-body-ids:{}", ids.join(","))
}

pub(super) fn combine(mut reader: Reader<'_>) -> FeatureOperation {
    let stored = reader.context.read.objects.combines.get(&reader.record.id);
    let (target, tools) = reader
        .walked_combine()
        .map_or((None, None), |(target, tools)| {
            let paths = stored.map(|stored| (stored.target.clone(), stored.tools.clone()));
            let (first, others) = paths.unzip();
            (
                Some(reader.beside(target, first)),
                tools.map(|tools| reader.beside(tools, others)),
            )
        });
    let target = Some(
        target
            .or_else(|| reader.body(&stored?.target))
            .unwrap_or_else(|| reader.unread_picks("the target body of a combine")),
    );
    let tools = tools
        .or_else(|| reader.body(&stored?.tools))
        .unwrap_or_else(|| reader.unread_picks("the tool bodies of a combine"));
    let source_op = super::swept::source_boolean(reader.record);
    let lane_op = match reader.context.read.combine_word(reader.record) {
        Some(0) => Some(BooleanOp::Join),
        Some(1) => Some(BooleanOp::Cut),
        _ => None,
    };
    if let (Some(source), Some(lane)) = (&source_op, &lane_op) {
        let agrees = matches!(source, super::swept::SourceBoolean::Apply(op) if op == lane);
        if !agrees {
            reader.configuration_conflict();
        }
    }
    let op = match source_op {
        Some(super::swept::SourceBoolean::Apply(op)) => Some(op),
        Some(super::swept::SourceBoolean::NewBody) => None,
        None => lane_op,
    };
    if op.is_none() {
        reader.unread("the combination of a combine");
    }
    FeatureOperation::Combine(Box::new(Combine {
        target,
        op,
        ..Combine::new(tools)
    }))
}

/// A trim whose object holds one list: its members trim each other.
fn mutual_trim(reader: &mut Reader<'_>) -> SplitMode {
    let elements = match reader
        .context
        .read
        .listed(reader.record, ExactProfiles::reference_lists)
    {
        [list] => list.items.as_deref().and_then(|items| reader.listed(items)),
        _ => None,
    };
    let distinct = elements.as_ref().and_then(|elements| {
        let picks = named(elements.iter().cloned().map(Some))?;
        let count = match &picks {
            Picks::Named(picks) => picks.as_slice().len(),
            _ => 0,
        };
        // Fewer than two bodies trim no other.
        (count >= 2).then_some((picks, count == elements.len()))
    });
    let joined = PieceNumbers::OfTheJoinedBody;
    let once = matches!(&distinct, Some((_, true)));
    let kept = elements
        .filter(|_| once)
        .and_then(|elements| reader.piece_boxes(&elements, joined));
    if kept.is_none() {
        reader.unread("the kept side of a trim or a cut");
    }
    let elements = distinct.map(|(elements, _)| elements);
    SplitMode::Mutual {
        elements: match elements {
            Some(elements) => reader.selection(elements),
            None => reader.unread_picks("the elements of a mutual trim"),
        },
        kept,
    }
}

/// A cut of solids by a surface.
fn surface_cut(reader: &mut Reader<'_>) -> SplitMode {
    let read = reader.context.read;
    let cut = read.held(reader.record, ExactProfiles::surface_cut);
    let targets = cut.and_then(|cut| {
        let targets = cut.targets.as_deref()?;
        // A component with no face reference and no identifier names no body.
        let absent = Some(WalkedEntity::BodyIds(Vec::new()));
        let targets = targets.iter().filter(|target| **target != absent);
        let targets = named(targets.map(|target| reader.entity(target.as_ref()?)))?;
        Some(reader.selection(targets))
    });
    let tool = cut.and_then(|cut| {
        let tool = reader.entity(cut.tool.as_ref()?)?;
        reader.split_tool(vec![tool])
    });
    let whole = targets.is_some() && tool.is_some();
    let stored = (!whole).then(|| stored_surface_cut(reader)).flatten();
    let (stored_target, stored_tool) = stored.unzip();
    let kept = cut.and_then(|cut| cut.reversed);
    if kept.is_some() {
        reader.out.surface_words.push(reader.feature.id.clone());
    } else {
        reader.unread("the kept side of a trim or a cut");
    }
    let target = targets.or(stored_target);
    let tools = tool.unwrap_or_else(|| SplitTool::Geometry {
        tools: stored_tool.unwrap_or_else(|| reader.unread_picks("the surface of a cut")),
        extend: None,
    });
    SplitMode::ByTools {
        targets: Some(target.unwrap_or_else(|| reader.unread_picks("the trimmed or cut bodies"))),
        tools,
        method: None,
        kept: kept.map(|reversed| Kept::Side {
            side: Dimension::Literal(reversed),
        }),
    }
}

/// The body and the surface that the selections of the lanes give for a cut.
fn stored_surface_cut(reader: &mut Reader<'_>) -> Option<(SetSelection, SetSelection)> {
    let selections = reader.context.read.faces(reader.record);
    let [target, tool] = selections.as_slice() else {
        return None;
    };
    let owner = target
        .owner
        .and_then(|owner| reader.context.features.get(owner))
        .filter(|owner| reader.context.precedes(owner, &reader.feature.id))
        .cloned()
        .map(NativeOwner::Feature);
    let target = text(&target.path, owner)
        .and_then(|pick| named(std::iter::once(Some(pick))))
        .map(|picks| reader.selection(picks));
    let tool = reader.faces([tool]);
    target.zip(tool)
}

struct BodySplit<'a> {
    tools: &'a [Option<WalkedEntity>],
    targets: &'a [Option<WalkedEntity>],
}

impl<'a> BodySplit<'a> {
    fn of(lists: &'a [ReferenceList]) -> Option<Self> {
        let [tools, targets, bodies] = lists else {
            return None;
        };
        let targets = targets.items.as_deref()?;
        let body = |item: &Option<WalkedEntity>| {
            matches!(
                item,
                Some(WalkedEntity::Body(_) | WalkedEntity::BodyBy(_) | WalkedEntity::BodyIds(_))
            )
        };
        let shaped = targets.iter().chain(bodies.items.as_deref()?).all(body);
        let tools = tools.items.as_deref()?;
        shaped.then_some(Self { tools, targets })
    }
}

/// The dimension that a projected split line can have beside those of its sketch.
const PROJECTION_LENGTH: &str = "D1";

/// A split line: the faces that its object names, divided by its sketch, which
/// is projected along its normal, or by the tools that cross them.
fn split_line(reader: &mut Reader<'_>, native_options: &mut NativeOptions) -> SplitMode {
    let read = reader.context.read;
    let walked = read.by_source(reader.record, ExactProfiles::split_line);
    let mut picked = |entities: &[Option<WalkedEntity>]| -> Option<SetSelection> {
        let picks = entities
            .iter()
            .map(|entity| reader.entity(entity.as_ref()?));
        let picks = Some(picks).filter(|picks| picks.len() > 0);
        let picks = picks.and_then(named)?;
        Some(reader.selection(picks))
    };
    let faces = walked.and_then(|line| picked(&line.faces));
    let crossed = walked.is_some_and(|line| line.form == WalkedSplitForm::Intersection);
    let (tools, method) = if crossed {
        let tools = walked.map_or(&[][..], |line| &line.tools);
        let tool = picked(tools).map(|tools| SplitTool::of(tools, None));
        (tool, Some(SplitMethod::Intersect))
    } else {
        let tool = read.objects.split_lines.get(&reader.record.id);
        if tool.is_none() && walked.is_none() {
            reader.unread("the kind of a split line");
        }
        let children = read.children(reader.record);
        let sole = match children[..] {
            [sketch] => Some(sketch),
            _ => None,
        };
        let child = sole.and_then(|sketch| reader.sketch(&sketch.id));
        let sketch = child.or_else(|| reader.sketch(tool?.as_deref()?));
        // A 3D sketch is no planar sketch of the design, so its curves are the tool.
        let spatial = sole.filter(|_| sketch.is_none()).and_then(|sketch| {
            let (_, feature) = reader.preceding(sketch.source_value()?)?;
            let mut sketches = reader.context.spatial.iter();
            let sketch = sketches.find(|spatial| spatial.sketch.owner == *feature)?;
            let curves = sketch.entities.iter().filter(|entity| {
                let point = matches!(
                    &entity.definition,
                    EntityDefinition::Free(SpatialCurve::Point(_))
                );
                !point && entity.construction != Some(true)
            });
            let curves = curves.map(|curve| PickTarget::SpatialSketchEntity(curve.id.clone()));
            let picks = named(curves.map(|curve| Some(Picked::new(curve))))?;
            Some(reader.selection(picks))
        });
        match walked.map(|line| line.form) {
            Some(WalkedSplitForm::Projection {
                one_way: Some(one_way),
            }) => {
                reader.out.split_line_ways.push(reader.feature.id.clone());
                if one_way {
                    native_options.insert(
                        cadmpeg_ir::codec_name!("sldprt:one_way_projection"),
                        NativeOption::Bool(Dimension::Literal(true)),
                    );
                }
            }
            _ => reader.unread("the direction of a split line"),
        }
        let read = reader.context.read;
        // The record lists its own dimension and that of its sketch under one name.
        let listed = reader.record.content.iter().filter(|content| {
            matches!(content, FeatureContent::Dimension(name) if name.as_str() == PROJECTION_LENGTH)
        });
        let own =
            listed.count() > 1 && !read.shows_sketch_dimension(reader.record, PROJECTION_LENGTH);
        let length = own
            .then(|| reader.named_size(PROJECTION_LENGTH, &LENGTH, Length::new))
            .flatten();
        if let Some(length) = length {
            native_options.insert(
                cadmpeg_ir::codec_name!("sldprt:projection_length"),
                NativeOption::Length(length),
            );
            reader
                .out
                .split_line_lengths
                .push(reader.feature.id.clone());
        }
        let method = sketch.is_some().then(|| {
            let direction = ProjectionDirection::SketchNormal;
            SplitMethod::Project(Box::new(direction))
        });
        let method = method.or_else(|| {
            // No plane of the sketch gives a direction.
            let direction = cadmpeg_core::nonblank_literal!("sldprt:spatial_sketch_projection");
            let direction = ProjectionDirection::Native(direction);
            spatial
                .is_some()
                .then(|| SplitMethod::Project(Box::new(direction)))
        });
        (
            sketch.or(spatial).map(|tools| SplitTool::of(tools, None)),
            method,
        )
    };
    let tools = tools
        .unwrap_or_else(|| SplitTool::of(reader.unread_picks("the tool of a split line"), None));
    let faces = faces.unwrap_or_else(|| reader.stored_faces("the faces of a split line"));
    SplitMode::ByTools {
        targets: Some(faces),
        tools,
        method,
        kept: Some(Kept::All { form: None }),
    }
}

/// The pieces that a body split names, in their order: the center of the box, the number of the
/// body, and the faces beside the edges of each. The split itself makes some of these faces, so a
/// face that no earlier feature names stands as its stored identity in a list of its own. CADIR gives a list of pieces only to a split that
/// removes the others.
fn split_pieces(reader: &mut Reader<'_>) -> Option<(CodecName, NativeOption)> {
    let mut complete = reader
        .record
        .properties
        .contains_key("SplitSurfaceReferenceCount");
    let pieces = reader.context.read.split_pieces(reader.record);
    let pieces = pieces.and_then(|pieces| {
        let pieces = pieces.iter().map(|piece| {
            let [x, y, z] = piece.center_m.map(|value| value * NATIVE_TO_IR);
            let center = FinitePoint3::new(Point3::new(x, y, z)).map(NativeOption::Point)?;
            let number = NativeOption::Integer(Dimension::Literal(piece.number.into()));
            let mut faces = Vec::new();
            let mut unnamed = Vec::new();
            let mut keep = |stored: Option<NativeOption>| {
                unnamed.extend(stored.filter(|stored| !unnamed.contains(stored)));
            };
            for list in piece.faces.iter().filter(|list| !list.is_empty()) {
                match reader.named_face(list) {
                    Some(face) => faces.push(Some(face)),
                    None => {
                        let words = list.iter().map(|word| {
                            NativeOption::Integer(Dimension::Literal(i64::from(*word)))
                        });
                        keep(Some(NativeOption::List(words.collect())));
                    }
                }
            }
            for hop in &piece.identities {
                match reader.entity(&WalkedEntity::Identity(Box::new(hop.clone()))) {
                    Some(face) => faces.push(Some(face)),
                    None => {
                        let text = NonBlankString::new(super::picks::identity_text(hop));
                        keep(text.map(|text| NativeOption::Text(Dimension::Literal(text))));
                    }
                }
            }
            complete &= !(faces.is_empty() && unnamed.is_empty());
            let faces = (!faces.is_empty())
                .then(|| named(faces.into_iter()))
                .flatten();
            let faces = faces.map(|faces| NativeOption::Selection(reader.selection(faces)));
            let unnamed = (!unnamed.is_empty()).then_some(NativeOption::List(unnamed));
            let values = [Some(center), Some(number), faces, unnamed];
            Some(NativeOption::List(values.into_iter().flatten().collect()))
        });
        pieces.collect::<Option<Vec<_>>>()
    });
    let name = CodecName::new(&cadmpeg_ir::codec_id!("sldprt"), "split_pieces");
    let option = name.zip(pieces.map(NativeOption::List));
    if option.is_none() || !complete {
        reader
            .out
            .split_pieces_unread
            .push(reader.feature.id.clone());
    }
    option
}

pub(super) fn split(mut reader: Reader<'_>) -> FeatureOperation {
    let read = reader.context.read;
    let mut native_options = NativeOptions::new();
    let body_split =
        reader.record.input_class.as_deref() == Some(super::super::operation::BODY_SPLIT_CLASS);
    if body_split {
        super::native_parents(reader.context, reader.feature, reader.record);
    }
    let mode = match classify(reader.record) {
        _ if body_split => {
            let walked = BodySplit::of(read.listed(reader.record, ExactProfiles::reference_lists));
            let [tools, targets] = walked.as_ref().map_or([None, None], |walked| {
                [walked.tools, walked.targets].map(|items| {
                    let picks = items.iter().map(|item| reader.entity(item.as_ref()?));
                    picks.collect::<Option<Vec<_>>>()
                })
            });
            let tools = tools
                .and_then(|tools| reader.split_tool(tools))
                .unwrap_or_else(|| SplitTool::Geometry {
                    tools: reader.unread_picks("the tools of a body split"),
                    extend: None,
                });
            native_options.extend(split_pieces(&mut reader));
            let targets = targets.and_then(|targets| named(targets.into_iter().map(Some)));
            let targets = match targets {
                Some(picks) => reader.selection(picks),
                None => reader.unread_picks("the bodies of a body split"),
            };
            let kept = if walked.is_some() {
                reader.out.split_pieces.push(reader.feature.id.clone());
                Some(Kept::All {
                    form: Some(PieceForm::Bodies),
                })
            } else {
                reader.unread("the pieces of a body split");
                None
            };
            SplitMode::ByTools {
                targets: Some(targets),
                tools,
                method: None,
                kept,
            }
        }
        Some(FeatureClass::SplitFace) => split_line(&mut reader, &mut native_options),
        Some(FeatureClass::CutWithSurface) => surface_cut(&mut reader),
        _ => {
            let lists = read.listed(reader.record, ExactProfiles::reference_lists);
            if lists.len() == 1 {
                mutual_trim(&mut reader)
            } else {
                let [tools, targets] = match lists {
                    [tools, targets] => [tools, targets]
                        .map(|list| list.items.as_deref().and_then(|items| reader.listed(items))),
                    _ => [None, None],
                };
                let kept = targets
                    .as_deref()
                    .and_then(|targets| reader.piece_boxes(targets, PieceNumbers::OfABody));
                if kept.is_none() {
                    reader.unread("the kept side of a trim or a cut");
                }
                let tools = tools
                    .and_then(|tools| reader.split_tool(tools))
                    .unwrap_or_else(|| SplitTool::Geometry {
                        tools: reader.stored_faces("the tools of a trim"),
                        extend: None,
                    });
                let targets = targets.and_then(|targets| named(targets.into_iter().map(Some)));
                let targets = match targets {
                    Some(picks) => reader.selection(picks),
                    None => reader.unread_picks("the trimmed or cut bodies"),
                };
                SplitMode::ByTools {
                    targets: Some(targets),
                    tools,
                    method: None,
                    kept,
                }
            }
        }
    };
    FeatureOperation::Split(Box::new(Split {
        native_options,
        ..Split::new(mode)
    }))
}

pub(super) fn delete_bodies(mut reader: Reader<'_>) -> FeatureOperation {
    let stored = reader.body_selection().cloned();
    let mode = match body_retention_mode(reader.record) {
        None | Some(BodyRetention::Unresolved) => reader.context.read.body_retention(reader.record),
        stated => stated,
    };
    let bodies = reader.bodies(stored.as_ref());
    let retain = match mode {
        Some(BodyRetention::DeleteSelected) => Some(Retention::DeleteSelected),
        Some(BodyRetention::KeepSelected) => Some(Retention::KeepSelected),
        None if bodies.picks != Picks::Unread => {
            reader.inferred("definition.operation.value.retain");
            reader.out.body_deletions.push(reader.feature.id.clone());
            Some(Retention::DeleteSelected)
        }
        Some(BodyRetention::Unresolved) | None => {
            reader.unread("which bodies a body deletion keeps");
            None
        }
    };
    FeatureOperation::DeleteBodies(Box::new(DeleteBodies {
        retain,
        ..DeleteBodies::new(bodies)
    }))
}

/// The faces that a deletion names: all face components of its object, which
/// holds one list for each group of them.
fn deleted_faces(reader: &mut Reader<'_>) -> SetSelection {
    let walked = reader
        .context
        .read
        .exact_in_span(reader.record, ExactProfiles::first_faces);
    let walked = walked.filter(|faces| !faces.is_empty());
    let faces = walked.map(|faces| faces.into_iter().map(|face| reader.entity(face)));
    match faces.and_then(named) {
        Some(faces) => reader.selection(faces),
        None => reader.stored_faces("the deleted faces"),
    }
}

pub(super) fn delete_faces(mut reader: Reader<'_>) -> FeatureOperation {
    let heal = match reader.context.read.surface_words(reader.record) {
        Some(SurfaceWords::Deletion { closes }) => {
            reader.out.surface_words.push(reader.feature.id.clone());
            Some(if closes { Heal::Extend } else { Heal::Open })
        }
        _ => {
            reader.unread("how a face deletion closes the gap");
            None
        }
    };
    FeatureOperation::DeleteFaces(Box::new(DeleteFaces {
        heal,
        ..DeleteFaces::new(deleted_faces(&mut reader))
    }))
}

/// A face replacement. Its object names the replaced faces and then the surface
/// bodies that replace them.
pub(super) fn replace_faces(mut reader: Reader<'_>) -> FeatureOperation {
    let entities = reader.context.read.walked_entities(reader.record);
    let entities = entities.unwrap_or_default();
    let count = entities
        .iter()
        .take_while(|entity| entity.names_face())
        .count();
    let (faces, surfaces) = entities.split_at(count);
    let faces = faces.iter().map(|face| reader.entity(face));
    let faces = named(faces).filter(|_| count != 0);
    let bodies = surfaces.iter().map(|surface| match surface {
        WalkedEntity::Body(_) | WalkedEntity::BodyBy(_) => reader.reached(surface),
        _ => None,
    });
    let bodies = named(bodies).filter(|_| !surfaces.is_empty());
    let (faces, replacement) = if let (Some(faces), Some(bodies)) = (faces, bodies) {
        (reader.selection(faces), reader.selection(bodies))
    } else {
        (
            reader.unread_picks("the replaced faces"),
            reader.unread_picks("the replacing faces"),
        )
    };
    FeatureOperation::ReplaceFaces(Box::new(ReplaceFaces::new(faces, replacement)))
}

/// The offset of faces in place that a face move of the kind states: along the
/// normals of its faces, or against them where it is reversed.
fn offset_faces(mut reader: Reader<'_>, faces: SetSelection, reversed: bool) -> FeatureOperation {
    let distance = reader.size(&LENGTH, Length::new, "the distance of a face move");
    reader.out.offset_sides.push(reader.feature.id.clone());
    FeatureOperation::Offset(Box::new(Offset {
        sets: vec![OffsetSet {
            distance: distance.and_then(|distance| super::surface::against(distance, reversed)),
            ..OffsetSet::new(faces)
        }],
        ..Offset::new(OffsetResult::Move {})
    }))
}

/// The translation `delta_m` along the axes of the model, in metres: its sole
/// component holds the dimension of the move where that has the same length.
fn translation(reader: &mut Reader<'_>, delta_m: [f64; 3]) -> TransformStep {
    let delta = delta_m.map(|value| Length::new(value * NATIVE_TO_IR));
    let along: Vec<_> = (0..3).filter(|axis| delta_m[*axis].abs() > 0.0).collect();
    let mut delta = delta.map(|value| value.map(Dimension::Literal));
    if let &[axis] = along.as_slice() {
        let length = delta_m[axis].abs() * NATIVE_TO_IR;
        let holds = reader.value("D1", &LENGTH, Length::new);
        let held = holds.and_then(|value| value.0);
        if held.is_some_and(|value| (value.get() - length).abs() <= EPS_MOVE_LENGTH) {
            let bound = reader.bind("D1", &LENGTH, held);
            delta[axis] =
                bound.and_then(|bound| super::surface::against(bound, delta_m[axis] < 0.0));
        }
    }
    TransformStep::Components { frame: None, delta }
}

/// How far the length of a translation can lie from its dimension, in
/// millimetres.
const EPS_MOVE_LENGTH: f64 = 1.0e-6;

/// A move of faces: an offset along their normals, a translation, or a
/// rotation where its dimension is an angle.
pub(super) fn move_faces(mut reader: Reader<'_>) -> FeatureOperation {
    let direction = reader
        .context
        .read
        .objects
        .face_moves
        .get(&reader.record.id);
    let walked = reader.context.read.face_move(reader.record);
    let dimensions = reader.dimensions();
    let holds = |kind| matches!(dimensions[..], [name] if reader.holds(name, kind));
    let (angle, distance) = (holds(&ANGLE), holds(&LENGTH));
    let faces = walked.and_then(|walked| {
        let picks = reader.listed(&walked.faces)?;
        named(picks.into_iter().map(Some))
    });
    let faces = match faces {
        Some(picks) => reader.selection(picks),
        None => reader.stored_faces("the moved faces"),
    };
    let motion = walked.and_then(|walked| walked.motion);
    // The line blocks of the object state the motion before its motion word.
    let offset = distance && direction.is_none();
    if let (Some(FaceMotion::Offset { reversed }), true) = (motion, offset) {
        return offset_faces(reader, faces, reversed);
    }
    let step = match direction {
        _ if angle => TransformStep::Rotate {
            axis: reader.unread_construction("the axis of a face rotation"),
            angle: reader.size(&ANGLE, Angle::new, "the angle of a face rotation"),
        },
        Some(direction) if distance => TransformStep::Translate {
            direction: resolved(Some(*direction), &mut reader),
            distance: reader.size(&LENGTH, Length::new, "the distance of a face move"),
        },
        _ => {
            if let Some(FaceMotion::Translation { delta_m }) = motion {
                translation(&mut reader, delta_m)
            } else {
                reader.unread("the motion of a face move");
                TransformStep::Native(cadmpeg_core::nonblank_literal!("sldprt:move-face"))
            }
        }
    };
    FeatureOperation::MoveFaces(Box::new(MoveFaces::new(
        faces,
        Transformation {
            steps: vec![step],
            ..Transformation::new()
        },
    )))
}

fn resolved(value: Option<UnitVector3>, reader: &mut Reader<'_>) -> Construction<kinds::Direction> {
    let mut direction = reader.unread_construction("the direction reference of a face move");
    direction.resolved = value;
    direction
}

fn scale_factors(record: &records::Feature) -> Option<ScaleFactors> {
    let text = record.properties.get("ScaleFactors")?;
    let mut parts = text.split(',').map(|part| part.parse::<f64>().ok());
    let factor = |value: Option<f64>| NonZeroReal::new(value?).map(Dimension::Literal);
    let x = factor(parts.next()?)?;
    let y = factor(parts.next()?)?;
    let z = factor(parts.next()?)?;
    if parts.next().is_some() {
        return None;
    }
    if x == y && y == z {
        return Some(ScaleFactors::Uniform(x));
    }
    Some(ScaleFactors::PerAxis {
        factors: [Some(x), Some(y), Some(z)],
        frame: None,
    })
}

/// The Origin feature before the feature of `reader`, which states the origin of the part.
fn origin_feature(reader: &Reader<'_>) -> Option<cadmpeg_ir::design::ids::FeatureId> {
    use crate::classification::TreeNodeRole;
    use crate::history::classify::HistoryRoles;

    let context = reader.context;
    let origin = sole(context.read.histories.iter().flat_map(|history| {
        let roles = HistoryRoles::new(&history.features);
        history
            .features
            .iter()
            .filter(move |record| roles.role(record) == Some(TreeNodeRole::ModelOrigin))
    }))?;
    let feature = context.features.get(&origin.id)?;
    context
        .precedes(feature, &reader.feature.id)
        .then(|| feature.clone())
}

fn scale_center(reader: &mut Reader<'_>) -> Option<Locus> {
    let text = reader.record.properties.get("ScaleCenter")?;
    let center = [ScaleCenter::Centroid, ScaleCenter::Origin]
        .into_iter()
        .find(|center| center.property() == text.as_str())?;
    Some(match center {
        ScaleCenter::Centroid => Locus::Centroid,
        ScaleCenter::Origin => {
            let origin = origin_feature(reader).and_then(|feature| {
                let target = PickTarget::Datum {
                    feature,
                    part: None,
                };
                named(std::iter::once(Some(Picked::new(target))))
            });
            Locus::Point(Box::new(match origin {
                Some(origin) => coincident(reader.selection(origin)),
                None => principal(PrincipalEntity::Origin),
            }))
        }
    })
}

pub(super) fn transform(mut reader: Reader<'_>) -> FeatureOperation {
    let stored = reader.body_selection().cloned();
    let scale = classify(reader.record) == Some(FeatureClass::Scale);
    let motion = reader
        .context
        .read
        .held(reader.record, ExactProfiles::body_motion);
    if let Some(motion) = motion.filter(|_| !scale) {
        let bodies = if motion.bodies == 0 {
            let none = named(std::iter::empty());
            none.map(|none| reader.selection(none))
        } else {
            None
        };
        let bodies = bodies.unwrap_or_else(|| reader.bodies(stored.as_ref()));
        let (transformation, mode) = super::body_move::motion(&mut reader, motion, &bodies);
        // The dimensions of a move that its mates place hold the distances of no motion.
        let placed = matches!(
            transformation.steps[..],
            [TransformStep::Constrained { .. }]
        );
        let kept = placed.then(|| reader.kept_dimensions());
        let stated = body_copies(reader.record);
        if stated.is_some_and(|stated| stated != motion.copies.unwrap_or(0)) {
            reader.configuration_conflict();
        }
        return FeatureOperation::TransformBodies(Box::new(TransformBodies {
            mode: Some(mode),
            native_options: kept.into_iter().flatten().collect(),
            ..TransformBodies::new(bodies, transformation)
        }));
    }
    let mode = match body_copies(reader.record) {
        Some(0) => Some(TransformMode::Move),
        Some(count) => {
            reader.unread("how the motion of a body move is divided over its copies");
            Some(TransformMode::Copy {
                count: Some(Dimension::Literal(count)),
                divisions: None,
            })
        }
        None if reader.record.properties.contains_key("Copies") => {
            reader.unread("the copies of a body move");
            None
        }
        None => None,
    };
    let step = if scale {
        let center = scale_center(&mut reader);
        match &center {
            None => reader.unread("the center of a scale"),
            Some(Locus::Centroid) => reader.out.centroid_centers.push(reader.feature.id.clone()),
            Some(Locus::Point(_)) => reader.out.origin_centers.push(reader.feature.id.clone()),
        }
        let mut factors = scale_factors(reader.record);
        match &mut factors {
            None => reader.unread("the factors of a scale"),
            // A scale about another center can have the axes of a coordinate system.
            Some(ScaleFactors::PerAxis { .. }) if center.is_none() => {
                reader.unread("the frame of a per-axis scale");
            }
            Some(ScaleFactors::PerAxis { frame, .. }) => {
                *frame = Some(Box::new(principal(PrincipalEntity::Frame)));
            }
            Some(ScaleFactors::Uniform(_)) => {}
        }
        TransformStep::Scale { center, factors }
    } else {
        match reader
            .context
            .read
            .objects
            .body_moves
            .get(&reader.record.id)
        {
            Some(delta) => TransformStep::Components {
                frame: None,
                delta: delta.map(|distance| Some(Dimension::Literal(distance))),
            },
            None => {
                reader.unread("the motion of a body move");
                TransformStep::Native(cadmpeg_core::nonblank_literal!("sldprt:move-body"))
            }
        }
    };
    FeatureOperation::TransformBodies(Box::new(TransformBodies {
        mode,
        ..TransformBodies::new(
            reader.bodies(stored.as_ref()),
            Transformation {
                steps: vec![step],
                ..Transformation::new()
            },
        )
    }))
}

/// A flex whose operands the walk does not read.
pub(super) fn flex(mut reader: Reader<'_>) -> FeatureOperation {
    reader.unread("the deformation and the trim planes of a flex");
    FeatureOperation::Flex(Box::new(Flex::new(
        reader.unread_picks("the bodies of a flex"),
        reader.unread_construction("the frame of a flex"),
        [None, None],
        FlexKind::Native(cadmpeg_core::nonblank_literal!("sldprt:flex")),
    )))
}

#[cfg(test)]
mod tests {
    use super::super::super::names::native;
    use super::{piece_owners, PieceBox, PieceNumbers};
    use crate::carchive::reader::WalkedFaceHop;
    use cadmpeg_core::text::NonBlankString;
    use cadmpeg_ir::design::names::{NativeName, NativeNameValue};
    use cadmpeg_ir::design::selection::{PickTarget, Picked};

    /// The owners of pieces, each with its number and the lists of its faces,
    /// among the bodies that `targets` name.
    fn owners(targets: &[&[u32]], pieces: &[(u32, &[&[u32]])]) -> Option<Vec<usize>> {
        owners_in(PieceNumbers::OfABody, targets, pieces)
    }

    fn owners_in(
        numbers: PieceNumbers,
        targets: &[&[u32]],
        pieces: &[(u32, &[&[u32]])],
    ) -> Option<Vec<usize>> {
        let targets = targets.iter().map(|list| {
            let mut target = Picked::new(PickTarget::Native { within: None });
            target.native = Some(native(list));
            target
        });
        let boxes = pieces.iter().map(|(number, faces)| PieceBox {
            at: 0,
            center_m: [0.0; 3],
            faces: faces.iter().map(|face| face.to_vec()).collect(),
            identities: Vec::new(),
            number: *number,
            count: None,
        });
        piece_owners(
            &targets.collect::<Vec<_>>(),
            &boxes.collect::<Vec<_>>(),
            numbers,
        )
    }

    #[test]
    fn a_piece_is_part_of_the_body_that_the_identity_of_its_face_names() {
        let hop = |fid| WalkedFaceHop {
            class: "moPLineSurfIdRep_c".into(),
            fid,
            ts: 34,
            own: vec![1, 0, 0, 0],
            wraps: None,
        };
        let target = |fid| {
            let mut target = Picked::new(PickTarget::Native { within: None });
            target.native = Some(NativeName {
                codec: cadmpeg_ir::codec_id!("sldprt"),
                value: NativeNameValue::Text(
                    NonBlankString::new(super::super::picks::identity_text(&hop(fid))).unwrap(),
                ),
            });
            target
        };
        let mut listed = Picked::new(PickTarget::Native { within: None });
        listed.native = Some(native(FIRST));
        let targets = [listed, target(7), target(8)];
        let owners = |identities| {
            let piece = PieceBox {
                at: 0,
                center_m: [0.0; 3],
                faces: Vec::new(),
                identities,
                number: 1,
                count: Some(1),
            };
            piece_owners(&targets, &[piece], PieceNumbers::OfTheJoinedBody)
        };
        assert_eq!(owners(vec![hop(8), hop(9), hop(8)]), Some(vec![2]));
        assert_eq!(owners(vec![hop(7), hop(8)]), None);
        assert_eq!(owners(vec![hop(9)]), None);
    }

    const FIRST: &[u32] = &[74, 5, 100, 0, 1];
    const SECOND: &[u32] = &[74, 7, 200, 0, 1];

    #[test]
    fn a_piece_is_part_of_the_body_that_its_face_names() {
        // The tools cut each body into two, which have numbers of their own.
        let pieces: [(u32, &[&[u32]]); 4] =
            [(1, &[FIRST]), (2, &[FIRST]), (3, &[SECOND]), (4, &[SECOND])];
        assert_eq!(owners(&[FIRST, SECOND], &pieces), Some(vec![0, 0, 1, 1]));
    }

    #[test]
    fn a_piece_without_the_named_face_takes_the_body_of_its_number() {
        let other: &[u32] = &[74, 9, 300, 0, 4];
        // Another piece of the same body names its face.
        let pieces: [(u32, &[&[u32]]); 3] = [(1, &[FIRST]), (2, &[FIRST]), (2, &[other])];
        assert_eq!(owners(&[FIRST, SECOND], &pieces), Some(vec![0, 0, 0]));
        // Another face of the feature that made the second body.
        let near: &[u32] = &[74, 7, 200, 0, 3];
        assert_eq!(owners(&[FIRST, SECOND], &[(1, &[near])]), Some(vec![1]));
        // Two bodies of one feature are equally near, so the number decides.
        let twin: &[u32] = &[74, 7, 200, 0, 2];
        assert_eq!(owners(&[SECOND, twin], &[(2, &[near])]), Some(vec![1]));
        assert_eq!(owners(&[FIRST, SECOND], &[(2, &[other])]), Some(vec![1]));
        assert_eq!(owners(&[FIRST, SECOND], &[(3, &[other])]), None);
        assert_eq!(owners(&[FIRST], &[(3, &[other])]), Some(vec![0]));
        assert_eq!(owners(&[FIRST], &[]), None);
    }

    #[test]
    fn the_number_of_a_joined_body_gives_no_piece_its_member() {
        let near: &[u32] = &[74, 7, 200, 0, 3];
        let other: &[u32] = &[74, 9, 300, 0, 4];
        let joined = |pieces: &[(u32, &[&[u32]])]| {
            owners_in(PieceNumbers::OfTheJoinedBody, &[FIRST, SECOND], pieces)
        };
        let pieces: [(u32, &[&[u32]]); 2] = [(1, &[near]), (1, &[FIRST])];
        assert_eq!(joined(&pieces), Some(vec![1, 0]));
        let pieces: [(u32, &[&[u32]]); 2] = [(1, &[FIRST]), (1, &[other])];
        assert_eq!(joined(&pieces), None);
    }
}
