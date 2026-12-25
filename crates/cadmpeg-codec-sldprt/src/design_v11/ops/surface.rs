// SPDX-License-Identifier: Apache-2.0
//! The operations of surfaces and curves: thickens, offsets, extensions,
//! knits, patches, ruled surfaces, boundary fills, and curve features.

use cadmpeg_ir::design::construction::FrameValue;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::{CodecName, NameKind};
use cadmpeg_ir::design::ops::dressup::{Offset, OffsetResult, OffsetSet, Thicken};
use cadmpeg_ir::design::ops::shared::{Law, RadialDimension};
use cadmpeg_ir::design::ops::sketch::{EntityDefinition, PlanarCurve};
use cadmpeg_ir::design::ops::surface::{
    BoundaryFill, CurveDefinition, CurveFeature, DirectionRelation, Extend, ExtendLimit,
    ExtendMethod, FaceReference, ImplicitSection, ImplicitSweep, Knit, LineLength, LineMode, Patch,
    PatchBounds, PatchEdge, SurfaceRelation,
};
use cadmpeg_ir::design::ops::swept::{
    Helix, HelixLaw, HelixShape, HelixStart, HelixTaper, SpineLimits,
};
use cadmpeg_ir::design::options::{
    BodyForm, Boolean, Hand, NativeOption, NativeOptions, PathRef, SectionCondition, SheetOutput,
    SolidOutput, Solidify, Support, Thickness,
};
use cadmpeg_ir::design::selection::{
    Members, OrderedSelection, PickTarget, Picks, RuleTerm, SelectionRule, SetSelection,
};
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::scalar::{
    Angle, FiniteReal, Length, NonNegativeLength, PositiveLength, PositiveReal,
};
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_ir::units::UnitVector3;

use super::picks;
use super::sizes::{ANGLE, LENGTH, REAL};
use super::Reader;
use crate::carchive::surface_words::SurfaceWords;
use crate::classification::{classify, FeatureClass};

const CONTACT_AT_EDGE: u32 = 0x10;

/// The kinds of a ruled surface: tangent to the face beside the edge, normal
/// to it, tapered to a direction and perpendicular to a direction.
const RULED_TANGENT: u32 = 0;
const RULED_NORMAL: u32 = 1;
const RULED_TAPERED: u32 = 2;
const RULED_PERPENDICULAR: u32 = 3;

const UNREAD_OUTPUT: SheetOutput = SheetOutput {
    solid: None,
    boolean: None,
};

pub(super) fn thicken(mut reader: Reader<'_>) -> FeatureOperation {
    reader.unread("the side and the boolean of a thicken");
    FeatureOperation::Thicken(Box::new(Thicken {
        faces: match reader.walked_list() {
            Some(faces) => faces,
            None => reader.stored_faces("the thickened faces"),
        },
        thickness: Some(Thickness::OneSide {
            value: reader.size(&LENGTH, PositiveLength::new, "the thickness of a thicken"),
            side: None,
        }),
        join: None,
        boolean: None,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
}

pub(super) fn offset(mut reader: Reader<'_>) -> FeatureOperation {
    let distance = reader.size(&LENGTH, Length::new, "the distance of a surface offset");
    let distance = match reader.context.read.surface_words(reader.record) {
        Some(SurfaceWords::Offset { reversed }) => {
            reader.out.offset_sides.push(reader.feature.id.clone());
            distance.and_then(|distance| match distance {
                Dimension::Literal(value) if reversed => {
                    Length::new(-value.get()).map(Dimension::Literal)
                }
                Dimension::Parameter(parameter) if reversed => Some(Dimension::Negated(parameter)),
                stated => Some(stated),
            })
        }
        _ => {
            reader.unread("the side of a surface offset");
            distance
        }
    };
    let faces = match reader.walked_list() {
        Some(faces) => faces,
        None => reader.stored_faces("the faces of a surface offset"),
    };
    FeatureOperation::Offset(Box::new(Offset {
        sets: vec![OffsetSet { faces, distance }],
        result: OffsetResult::Copy(UNREAD_OUTPUT),
        join: None,
        face_meeting: None,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
}

const UNTRIM_CLASS: &str = "moUnTrimRefSurf_c";

fn untrim(mut reader: Reader<'_>) -> FeatureOperation {
    let mut native_options = NativeOptions::new();
    let context = reader.context;
    let walked = context.read.extension(reader.record);
    let stored = walked.map_or(&[][..], |(walked, _)| &walked.edges);
    let whole_faces = stored
        .iter()
        .flatten()
        .filter(|entity| entity.names_face())
        .count();
    let picks = stored.iter().map(|entity| reader.entity(entity.as_ref()?));
    let picks = picks.collect::<Option<Vec<_>>>();
    let picks = picks.and_then(|picks| Members::new(picks).ok());
    let picks = picks.filter(|_| !stored.is_empty());
    let edges = match picks {
        Some(seeds) if whole_faces == stored.len() => reader.selection(Picks::Rule {
            terms: vec![RuleTerm {
                rule: SelectionRule::Of {
                    kind: NameKind::Edge,
                },
                seeds,
                propagation: None,
            }],
            excluded: Vec::new(),
            resolved: None,
        }),
        Some(edges) if whole_faces == 0 => {
            let percentage = context.read.untrim_percentage(reader.record);
            if let Some(percentage) = percentage.and_then(FiniteReal::new) {
                native_options.insert(
                    cadmpeg_ir::codec_name!("sldprt:untrim_distance"),
                    NativeOption::Real(Dimension::Literal(percentage)),
                );
            }
            reader.selection(Picks::Named(edges))
        }
        _ => reader.unread_picks("the edges of an untrimmed surface"),
    };
    FeatureOperation::Extend(Box::new(Extend {
        edges,
        limit: Some(ExtendLimit::Natural),
        method: Some(ExtendMethod::Natural),
        output: None,
        native_options,
        source_settings: NativeOptions::new(),
    }))
}

pub(super) fn extend(mut reader: Reader<'_>) -> FeatureOperation {
    if reader.record.input_class.as_deref() == Some(UNTRIM_CLASS) {
        return untrim(reader);
    }
    let mut native_options = NativeOptions::new();
    let walked = reader.context.read.extension(reader.record);
    let edges = walked.filter(|(walked, _)| !walked.edges.is_empty());
    let edges = edges.and_then(|(walked, _)| {
        let edges = walked.edges.iter();
        let edges = picks::named(edges.map(|edge| reader.entity(edge.as_ref()?)))?;
        Some(reader.selection(edges))
    });
    let edges = edges.unwrap_or_else(|| reader.unread_picks("the edges of a surface extension"));
    let limit = if let Some((_, target)) = walked.filter(|(walked, _)| walked.up_to) {
        let target = picks::named(std::iter::once(
            target.and_then(|target| reader.reached(target)),
        ));
        Some(ExtendLimit::UpTo(match target {
            Some(target) => reader.selection(target),
            None => reader.unread_picks("the end of a surface extension"),
        }))
    } else {
        let distance = reader.size(&LENGTH, Length::new, "the distance of a surface extension");
        let shown = |reader: &Reader<'_>, name: &str| {
            Some(reader.value(name, &LENGTH, Length::new)?.0?.get())
        };
        let first = shown(&reader, "D1");
        for name in reader.dimensions() {
            if name != "D1" && first.is_some() && shown(&reader, name) == first {
                native_options.extend(reader.kept(
                    name,
                    &LENGTH,
                    Length::new,
                    NativeOption::Length,
                ));
            }
        }
        distance.map(ExtendLimit::Distance)
    };
    let method = walked.map(|(walked, _)| {
        reader.out.extension_methods.push(reader.feature.id.clone());
        if walked.own_faces {
            ExtendMethod::Tangent
        } else {
            ExtendMethod::Natural
        }
    });
    if method.is_none() {
        reader.unread("the method of a surface extension");
    }
    FeatureOperation::Extend(Box::new(Extend {
        edges,
        limit,
        method,
        output: None,
        native_options,
        source_settings: NativeOptions::new(),
    }))
}

/// The options of a ruled surface, in stream order. `docs/cadir-v11.md` §6.6
/// names them.
const RULED_OPTIONS: [&str; 3] = ["ruled_option_b", "ruled_option_c", "ruled_option_d"];

/// A ruled surface: the edges that its lines leave, how they leave them, and
/// the distance that they run.
pub(super) fn ruled(mut reader: Reader<'_>) -> FeatureOperation {
    let mut native_options = NativeOptions::new();
    let mode = ruled_mode(&mut reader, &mut native_options);
    let section = if let Some(mode) = mode {
        let distance = reader.size(&LENGTH, Length::new, "the distance of a ruled surface");
        let distance = distance.map(|distance| LineLength::Law(Law::Constant(distance)));
        ImplicitSection::Line {
            mode,
            lengths: [distance, None],
        }
    } else {
        reader.unread("the section and the edges of a ruled surface");
        ImplicitSection::Native(cadmpeg_core::nonblank_literal!("sldprt:ruled-surface"))
    };
    FeatureOperation::ImplicitSweep(Box::new(ImplicitSweep {
        section,
        spine: None,
        limits: SpineLimits {
            start: None,
            end: None,
        },
        solution: None,
        corner: None,
        output: SolidOutput {
            body: Some(BodyForm::Sheet),
            boolean: None,
        },
        native_options,
        source_settings: NativeOptions::new(),
    }))
}

/// How the lines of a ruled surface leave its edges. The angle is an operand
/// of a surface that tapers to a direction only, and a native option of each
/// other one.
fn ruled_mode(reader: &mut Reader<'_>, native_options: &mut NativeOptions) -> Option<LineMode> {
    let read = reader.context.read;
    let Some(SurfaceWords::Ruled { kind, options }) = read.surface_words(reader.record) else {
        return None;
    };
    let named = read.walked_entities(reader.record)?;
    let (along, edges) = match kind {
        RULED_TANGENT | RULED_NORMAL => (None, &named[..]),
        RULED_TAPERED | RULED_PERPENDICULAR => {
            let (along, edges) = named.split_last()?;
            (Some(*along), edges)
        }
        _ => return None,
    };
    if edges.is_empty() || !edges.iter().all(|edge| edge.names_edge()) {
        return None;
    }
    let along = match along {
        Some(along) => Some(picks::named(std::iter::once(reader.entity(along)))?),
        None => None,
    };
    let guide = picks::named(edges.iter().map(|edge| reader.entity(edge)))?;
    let guide = reader.selection(guide);
    for (name, word) in RULED_OPTIONS.into_iter().zip(options) {
        if let Some(key) = CodecName::new(&cadmpeg_ir::codec_id!("sldprt"), name) {
            let value = NativeOption::Integer(Dimension::Literal(i64::from(word)));
            native_options.insert(key, value);
        }
    }
    if kind != RULED_TAPERED {
        native_options.extend(reader.kept("D2", &ANGLE, Angle::new, NativeOption::Angle));
    }
    let Some(along) = along else {
        return Some(LineMode::Surface {
            guide,
            reference: FaceReference::Adjacent { alternate: None },
            from: Some(if kind == RULED_NORMAL {
                SurfaceRelation::Normal
            } else {
                SurfaceRelation::Tangent
            }),
            angle: None,
        });
    };
    let direction = picks::along(reader.selection(along));
    let tapered = kind == RULED_TAPERED;
    let angle = tapered.then(|| reader.named_size("D2", &ANGLE, Angle::new));
    Some(LineMode::Direction {
        guide,
        direction,
        from: Some(if tapered {
            DirectionRelation::Parallel
        } else {
            DirectionRelation::Perpendicular
        }),
        angle: angle.flatten().map(Law::Constant),
    })
}

pub(super) fn knit(mut reader: Reader<'_>) -> FeatureOperation {
    let words = match reader.context.read.surface_words(reader.record) {
        Some(SurfaceWords::Knit {
            solid,
            merge,
            tolerance_m,
        }) => NonNegativeLength::new(tolerance_m * picks::NATIVE_TO_IR).map(|tolerance| {
            let solid = if solid {
                Solidify::IfClosed
            } else {
                Solidify::Sheet
            };
            (solid, merge, tolerance)
        }),
        _ => None,
    };
    if words.is_some() {
        reader.out.surface_words.push(reader.feature.id.clone());
    } else {
        reader.unread("the merge, the solid and the tolerance of a knit");
    }
    // One stored selection is not yet the set that a knit joins.
    let elements = match reader.walked_list() {
        Some(elements) => elements,
        None if reader.context.read.faces(reader.record).len() < 2 => {
            reader.unread_picks("the elements of a knit")
        }
        None => reader.stored_faces("the elements of a knit"),
    };
    FeatureOperation::Knit(Box::new(Knit {
        elements,
        tolerance: words.map(|(.., tolerance)| Dimension::Literal(tolerance)),
        simplify: words.map(|(_, merge, _)| Dimension::Literal(merge)),
        healing: None,
        federation: None,
        output: SheetOutput {
            solid: words.map(|(solid, ..)| solid),
            boolean: None,
        },
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
}

pub(super) fn boundary_fill(mut reader: Reader<'_>) -> FeatureOperation {
    reader.unread("the merge and the consumed surfaces of an intersect");
    FeatureOperation::BoundaryFill(Box::new(BoundaryFill {
        tools: reader.unread_picks("the tools of an intersect"),
        cells: vec![reader.unread_picks("the cells an intersect keeps")],
        regions: None,
        cap_planar: None,
        merge: None,
        tools_after: None,
        boolean: None,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
}

fn contact_condition(word: u32) -> Option<SectionCondition> {
    Some(match word & !CONTACT_AT_EDGE {
        0 => SectionCondition::Free { support: None },
        1 => SectionCondition::Tangent {
            support: Some(Support::Computed),
            weight: None,
            flip: None,
        },
        2 => SectionCondition::Curvature {
            support: Some(Support::Computed),
            weight: None,
            flip: None,
        },
        _ => return None,
    })
}

fn passing_curves(reader: &mut Reader<'_>) -> Option<SetSelection> {
    let read = reader.context.read;
    let last = read.curve_contacts(reader.record).last()?;
    let lists = read.reference_lists(reader.record).iter();
    let mut lists = lists.filter(|list| list.at > last.end);
    let list = lists.next()?;
    let picks = list.items.iter().filter(|_| lists.next().is_none());
    let picks = picks.flatten().map(|item| reader.entity(item.as_ref()?));
    Some(match picks::named(picks) {
        Some(picks) => reader.selection(picks),
        None => reader.unread_picks("the constraint curves of a patch"),
    })
}

pub(super) fn patch(mut reader: Reader<'_>) -> FeatureOperation {
    let contacts = reader.context.read.curve_contacts(reader.record);
    let mut outer = Vec::new();
    for contact in contacts {
        let condition = contact.condition.and_then(contact_condition);
        if condition.is_none() {
            reader.unread("the conditions of a patch at its boundary");
        }
        let curve = contact.curve.as_ref().map(|curve| reader.entity(curve));
        let curve = match picks::named(std::iter::once(curve.flatten())) {
            Some(curve) => reader.selection(curve),
            None => reader.unread_picks("the boundary of a patch"),
        };
        outer.push(PatchEdge { curve, condition });
    }
    let passing = passing_curves(&mut reader);
    if outer.is_empty() {
        reader.unread("the conditions of a patch at its boundary");
        let curve = edge_boundary(&mut reader)
            .unwrap_or_else(|| reader.unread_picks("the boundary of a patch"));
        outer.push(PatchEdge {
            curve,
            condition: None,
        });
    }
    FeatureOperation::Patch(Box::new(Patch {
        bounds: PatchBounds::Loops {
            outer,
            inner: Vec::new(),
        },
        passing,
        planar: None,
        simplified: None,
        output: UNREAD_OUTPUT,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
}

pub(super) fn planar(mut reader: Reader<'_>) -> FeatureOperation {
    super::native_parents(reader.context, reader.feature, reader.record);
    let curve = planar_boundary(&mut reader)
        .unwrap_or_else(|| reader.unread_picks("the boundary of a planar surface"));
    FeatureOperation::Patch(Box::new(Patch {
        bounds: PatchBounds::Loops {
            outer: vec![PatchEdge {
                curve,
                condition: None,
            }],
            inner: Vec::new(),
        },
        passing: None,
        planar: Some(Dimension::Literal(true)),
        simplified: None,
        output: SheetOutput {
            solid: Some(Solidify::Sheet),
            boolean: Some(Boolean::NewBody),
        },
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
}

fn edge_boundary(reader: &mut Reader<'_>) -> Option<PathRef> {
    reader
        .context
        .read
        .edges(reader.record)
        .and_then(|stored| reader.edges(&stored.edges, &stored.native))
}

fn planar_boundary(reader: &mut Reader<'_>) -> Option<PathRef> {
    if let Some(boundary) = edge_boundary(reader) {
        return Some(boundary);
    }
    let read = reader.context.read;
    if let [sketch] = read.children(reader.record)[..] {
        if let Some(sketch) = reader.sketch(&sketch.id) {
            return Some(sketch);
        }
    }
    let edges = read.surface_edges(reader.record);
    let edges = edges.filter(|edges| !edges.is_empty());
    let edges = edges.map(|edges| edges.into_iter().map(|edge| reader.entity(edge)));
    if let Some(edges) = edges.and_then(picks::named) {
        return Some(reader.selection(edges));
    }
    let stored = read.faces(reader.record);
    if stored.len() != 2 {
        return None;
    }
    let boundary = reader.faces(&stored)?;
    reader.out.planar_boundaries.push(reader.feature.id.clone());
    Some(boundary)
}

pub(super) fn curve(mut reader: Reader<'_>) -> FeatureOperation {
    let mut native_options = NativeOptions::new();
    let definition = match classify(reader.record) {
        Some(FeatureClass::Helix) => {
            let definition = helix(&mut reader);
            native_options.extend(helix_height(&mut reader, &definition));
            definition
        }
        Some(FeatureClass::ProjectedCurve) => CurveDefinition::Projection {
            source: reader.unread_picks("the source of a projected curve"),
            onto: reader.unread_picks("the faces of a projected curve"),
            direction: None,
        },
        class => {
            reader.unread("the operands of a composite or equation curve");
            CurveDefinition::Native(if class == Some(FeatureClass::EquationCurve) {
                cadmpeg_core::nonblank_literal!("sldprt:equation-curve")
            } else {
                cadmpeg_core::nonblank_literal!("sldprt:composite-curve")
            })
        }
    };
    FeatureOperation::Curve(Box::new(CurveFeature {
        definition,
        native_options,
        source_settings: NativeOptions::new(),
    }))
}

/// The turns `D5` of a helix whose records hold no value for them: the number that
/// the dimension shows, which has no unit.
fn shown_turns(reader: &mut Reader<'_>) -> Option<Dimension<PositiveReal>> {
    let shown = reader.record.parameters.get("D5")?.trim().parse().ok()?;
    let turns = PositiveReal::new(shown)?;
    reader.bind("D5", &REAL, Some(turns))
}

fn helix_pitch_name(reader: &Reader<'_>) -> Option<String> {
    let record = reader.record;
    if record.parameters.contains_key("D4") {
        return Some("D4".to_owned());
    }
    let mut renamed = record
        .parameters
        .keys()
        .map(cadmpeg_core::text::NonBlankString::as_str)
        .filter(|name| !crate::history::parameters::numbered_dimension(name));
    let name = renamed.next()?;
    (renamed.next().is_none() && helix_sizes_agree(reader, name)).then(|| name.to_owned())
}

const EPS_HELIX_HEIGHT: f64 = 1.0e-9;

fn helix_sizes_agree(reader: &Reader<'_>, pitch: &str) -> bool {
    let length = |name: &str| Some(reader.value(name, &LENGTH, Length::new)?.0?.get().abs());
    let turns = || Some(reader.value("D5", &REAL, PositiveReal::new)?.0?.get());
    length("D3")
        .zip(length(pitch))
        .zip(turns())
        .is_some_and(|((height, pitch), turns)| {
            (height - pitch * turns).abs() <= EPS_HELIX_HEIGHT * height
        })
}

fn helix(reader: &mut Reader<'_>) -> CurveDefinition {
    let fit = reader
        .context
        .read
        .objects
        .helix_fits
        .get(&reader.record.id)
        .and_then(|fit| fitted_frame(fit).map(|frame| (fit.clone(), frame)));
    let fit = fit.or_else(|| {
        let fit = worded_helix(reader)?;
        let frame = fitted_frame(&fit)?;
        reader.out.helix_frames.push(reader.feature.id.clone());
        Some((fit, frame))
    });
    let pitch_name = helix_pitch_name(reader);
    let stated_pitch = pitch_name.is_some();
    let renamed = reader
        .record
        .parameters
        .keys()
        .any(|name| !crate::history::parameters::numbered_dimension(name.as_str()));
    if !stated_pitch && renamed {
        reader.unread("a renamed dimension of a helix");
    }
    let pitch = pitch_name
        .and_then(|name| reader.named_size(&name, &LENGTH, PositiveLength::new))
        .or_else(|| {
            let (fit, _) = fit.as_ref().filter(|_| stated_pitch)?;
            reader.inferred(
                "definition.operation.value.definition.value.shape.value.law.value.pitch",
            );
            PositiveLength::new(fit.pitch.get().abs()).map(Dimension::Literal)
        });
    let turns = reader.named_size("D5", &REAL, PositiveReal::new);
    let turns = turns.or_else(|| shown_turns(reader));
    if let Some(Dimension::Parameter(parameter)) = &turns {
        reader.out.turns.push(parameter.clone());
    }
    let law = match pitch {
        Some(_) => HelixLaw::PitchTurns { pitch, turns },
        None => HelixLaw::HeightTurns {
            height: reader.named_size("D3", &LENGTH, PositiveLength::new),
            turns,
        },
    };
    let taper = fit
        .as_ref()
        .and_then(|(fit, _)| fit.taper)
        .map(|angle| helix_taper(reader, angle));
    let circle = defining_circle(reader);
    let named_circle = circle.is_some();
    let mut placement = match circle {
        Some(circle) => picks::construction(circle),
        None => reader.unread_construction("the frame of a helix"),
    };
    let hand = fit.as_ref().map(|(fit, _)| {
        reader.inferred("definition.operation.value.definition.value.hand");
        Dimension::Literal(if fit.clockwise {
            Hand::Left
        } else {
            Hand::Right
        })
    });
    let radius = fit.map(|(fit, frame)| {
        placement.resolved = Some(frame);
        reader.inferred("definition.operation.value.definition.value.placement.resolved");
        reader.inferred("definition.operation.value.definition.value.start.radius");
        RadialDimension::Radius(Dimension::Literal(fit.radius))
    });
    if radius.is_none() {
        if named_circle {
            reader.unread("the frame of a helix");
        }
        reader.unread("the radius and the hand of a helix");
    }
    CurveDefinition::Helix(Helix {
        placement,
        start: Some(HelixStart::Radius {
            radius,
            angle: reader.named_size("D7", &ANGLE, Angle::new),
        }),
        shape: HelixShape::Helix {
            law: Some(law),
            taper,
        },
        hand,
    })
}

fn helix_height(
    reader: &mut Reader<'_>,
    definition: &CurveDefinition,
) -> Option<(CodecName, NativeOption)> {
    let CurveDefinition::Helix(Helix {
        shape:
            HelixShape::Helix {
                law: Some(HelixLaw::PitchTurns { .. }),
                ..
            },
        ..
    }) = definition
    else {
        return None;
    };
    let pitch = helix_pitch_name(reader)?;
    helix_sizes_agree(reader, &pitch)
        .then(|| reader.kept("D3", &LENGTH, Length::new, NativeOption::Length))
        .flatten()
}

fn defining_circle(reader: &mut Reader<'_>) -> Option<OrderedSelection> {
    let record = reader.profile_record()?.to_owned();
    let Some(sketch) = reader.sketch_of(&record) else {
        return reader.profile_feature();
    };
    let mut circles = reader.context.entities.iter().filter(|entity| {
        entity.sketch == sketch
            && entity.construction != Some(true)
            && matches!(
                entity.definition,
                EntityDefinition::Free(PlanarCurve::Circle { .. })
            )
    });
    let target = match (circles.next(), circles.next()) {
        (Some(circle), None) => PickTarget::SketchEntity(circle.id.clone()),
        _ => PickTarget::Sketch(sketch),
    };
    Some(Reader::picked(target))
}

/// The cylindrical helix that the turn words of the record and its circle give
/// where no curve of the solid fits it. The start angle turns from the x axis of
/// the sketch about the normal of the sketch.
fn worded_helix(reader: &Reader<'_>) -> Option<crate::resolved_features::helix::Fit> {
    let context = reader.context;
    let words = context.read.helix_words(reader.record)?;
    if reader.record.parameters.contains_key("D6") {
        return None;
    }
    let sketch = reader.sketch_of(reader.profile_record()?)?;
    let (origin, normal, x_axis) = context.stored.get(&sketch)?.frame?;
    let circles = context
        .entities
        .iter()
        .filter(|entity| entity.sketch == sketch && entity.construction != Some(true));
    let circles = circles.filter_map(|entity| match entity.definition.solved_curve() {
        Some(PlanarCurve::Circle { center, radius }) => Some((*center, *radius)),
        _ => None,
    });
    let (center, radius) = crate::sole::sole(circles)?;
    let start_angle = reader.value("D7", &ANGLE, Angle::new)?.0?;
    let (normal, x_axis) = (*normal.as_raw(), *x_axis.as_raw());
    let y_axis = normal.cross(x_axis);
    let placed = |u: f64, v: f64| origin.get() + x_axis.scale(u) + y_axis.scale(v);
    let center = placed(center.u, center.v);
    let (sin, cos) = start_angle.get().portable_sin_cos();
    let first = center + (x_axis.scale(cos) + y_axis.scale(sin)).scale(radius.get());
    Some(crate::resolved_features::helix::Fit {
        origin: center,
        axis: normal.scale(if words.along_normal { 1.0 } else { -1.0 }),
        first,
        radius,
        pitch: cadmpeg_ir::scalar::NonZeroLength::new(words.pitch_m.abs() * picks::NATIVE_TO_IR)?,
        start_angle,
        // The sense about the advance.
        clockwise: words.clockwise == words.along_normal,
        taper: None,
    })
}

fn helix_taper(reader: &mut Reader<'_>, angle: Angle) -> HelixTaper {
    reader.inferred("definition.operation.value.definition.value.shape.value.taper");
    match reader.named_size("D6", &ANGLE, Angle::new) {
        Some(Dimension::Parameter(parameter)) if angle.get() < 0.0 => {
            HelixTaper::Angle(Dimension::Negated(parameter))
        }
        Some(bound @ Dimension::Parameter(_)) => HelixTaper::Angle(bound),
        _ => HelixTaper::Angle(Dimension::Literal(angle)),
    }
}

fn fitted_frame(fit: &crate::resolved_features::helix::Fit) -> Option<FrameValue> {
    let axis = UnitVector3::normalized(fit.axis)?;
    let z_axis = if fit.pitch.get() < 0.0 {
        axis.negated()
    } else {
        axis
    };
    let radial =
        UnitVector3::normalized(z_axis.perpendicular_part(fit.first.vector_from(fit.origin)))?;
    let (radial, side) = (*radial.as_raw(), z_axis.as_raw().cross(*radial.as_raw()));
    let (sin, cos) = fit.start_angle.get().portable_sin_cos();
    let x_axis = UnitVector3::normalized(radial.scale(cos) - side.scale(sin))?;
    FrameValue::from_axes(FinitePoint3::new(fit.origin)?, z_axis, x_axis)
}

#[cfg(test)]
mod fitted_helix_tests {
    use super::fitted_frame;
    use crate::resolved_features::helix::Fit;
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::scalar::{Angle, NonZeroLength, PositiveLength};

    const EPS_COORD: f64 = 1.0e-12;
    const EPS_ORTHO: f64 = 1.0e-12;

    #[test]
    fn fitted_frame_places_the_first_point_at_the_stated_angle() {
        for pitch in [2.0, -2.0] {
            let fit = Fit {
                origin: Point3::new(1.0, 2.0, 3.0),
                axis: Vector3::new(0.0, 0.0, 1.0),
                first: Point3::new(5.0, 2.0, 3.0),
                radius: PositiveLength::new(4.0).unwrap(),
                pitch: NonZeroLength::new(pitch).unwrap(),
                start_angle: Angle::new(std::f64::consts::FRAC_PI_2).unwrap(),
                clockwise: false,
                taper: None,
            };
            let frame = fitted_frame(&fit).unwrap();
            let x = Vector3::from(frame.x_axis);
            let y = Vector3::from(frame.y_axis);
            let z = Vector3::from(frame.z_axis);
            assert!((y.x - 1.0).abs() < EPS_COORD);
            assert!(y.y.abs() < EPS_COORD);
            assert!((z.z - pitch.signum()).abs() < EPS_COORD);
            assert!((x.cross(y).dot(z) - 1.0).abs() < EPS_ORTHO);
        }
    }
}
