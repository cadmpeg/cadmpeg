// SPDX-License-Identifier: Apache-2.0
//! The operands of a feature, stated in the fields of its operation.

use cadmpeg_core::CodecError;
use cadmpeg_ir::design::construction::{
    kinds, Construction, ConstructionInput, ConstructionKind, InputReference, Relation,
    ScalarDimension, Subject,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::ops::body::{
    Kept, Pattern, PatternInstances, PatternSeeds, SplitMode, SplitTool,
};
use cadmpeg_ir::design::ops::dressup::{
    Bore, ChamferSet, DraftAngle, FilletSet, FilletSize, HolePositions, HoleShape, RoundSide,
    StationAt, Stations, ValueStation,
};
use cadmpeg_ir::design::ops::shared::{
    CircularLayout, Limit, LinearLayout, LinearRun, Locus, MirrorLayout, PatternLayout, Span,
};
use cadmpeg_ir::design::ops::swept::{ExtrudeOrigin, SweepSection};
use cadmpeg_ir::design::options::{
    BodyForm, LimitOffset, NativeOption, NativeOptions, SolidOutput, ThinWall,
};
use cadmpeg_ir::design::selection::{MemberOrder, PickTarget, Picked, PrincipalEntity, Selection};
use cadmpeg_ir::scalar::{FiniteReal, Length};
use cadmpeg_ir::units::UnitVector3;

use super::datums;
use super::selections::{self, construction, construction_on, Field, Reach};
use crate::operation::{
    BallRadius, DirectedRun, Drawn, EdgeSet, End, HoleDirection, Layout, Operands, PatternOperands,
    SketchPick, Slope, Target,
};

pub(super) mod shapes;
mod sheet_metal;

/// Fill the fields of `operation` that `operands` establishes.
pub(super) fn bind(
    operation: &mut FeatureOperation,
    operands: &Operands,
    reach: Reach<'_>,
) -> Result<(), CodecError> {
    match (&operands.shape, &operands.sheet) {
        (Some(shape), _) => shapes::bind(operation, shape, reach)?,
        (None, Some(kind)) => *operation = sheet_metal::state(kind, operands, reach)?,
        (None, None) => fields(operation, operands, reach)?,
    }
    shapes::hold(operation, shapes::options(&operands.options, reach)?);
    Ok(())
}

fn fields(
    operation: &mut FeatureOperation,
    operands: &Operands,
    reach: Reach<'_>,
) -> Result<(), CodecError> {
    match operation {
        FeatureOperation::Extrude(extrude) => {
            if drawn(
                &mut extrude.profile,
                operands.profile.as_ref(),
                Field::Profile,
                reach,
            )? {
                extrude.origin = Some(ExtrudeOrigin::ProfilePlane);
            }
            extrude.direction = operands
                .direction
                .as_ref()
                .map(|direction| shapes::course(direction, operands.reversed, reach))
                .transpose()?;
            thin(&mut extrude.output, operands);
            if let Some(ends) = &operands.ends {
                extrude.span = Some(Span::between(
                    limit(&ends.start, reach)?,
                    limit(&ends.end, reach)?,
                ));
            }
        }
        FeatureOperation::Revolve(revolve) => {
            drawn(
                &mut revolve.profile,
                operands.profile.as_ref(),
                Field::Profile,
                reach,
            )?;
            thin(&mut revolve.output, operands);
            match &operands.axis {
                Some(Drawn::Sketch(axis)) => {
                    revolve.axis = reach
                        .sketch(&axis.sketch, axis.target.clone())?
                        .map(construction_on);
                }
                Some(Drawn::Record(axis)) => revolve.axis = Some(on(axis, reach)?),
                None => {}
            }
            revolve.span.clone_from(&operands.turn);
        }
        FeatureOperation::Sweep(sweep) => {
            if let SweepSection::Profile(profile) = &mut sweep.section {
                drawn(profile, operands.profile.as_ref(), Field::Profile, reach)?;
            }
            drawn(&mut sweep.path, operands.path.as_ref(), Field::Path, reach)?;
        }
        FeatureOperation::Rib(rib) => {
            drawn(
                &mut rib.profile,
                operands.profile.as_ref(),
                Field::Profile,
                reach,
            )?;
            rib.thickness.clone_from(&operands.thickness);
        }
        FeatureOperation::Fillet(fillet) => {
            if let Some(round) = &operands.round {
                fillet.sets = vec![FilletSet::FullRound {
                    first: RoundSide::Faces(reach.one(&round.first, Field::Geometry)?),
                    center: reach.one(&round.center, Field::Geometry)?,
                    second: RoundSide::Faces(reach.one(&round.second, Field::Geometry)?),
                }];
            }
            fillet.sets = sets(&fillet.sets, &operands.fillets, |template, stated| {
                let mut set = template.clone();
                if let FilletSet::Edges { edges, section, .. } = &mut set {
                    records(edges, &stated.edges, reach)?;
                    section.size = stated
                        .size
                        .as_ref()
                        .map(|radius| ball(radius, reach))
                        .transpose()?;
                }
                Ok(set)
            })?;
        }
        FeatureOperation::Chamfer(chamfer) => {
            chamfer.sets = sets(
                &chamfer.sets,
                &operands.chamfers,
                |template: &ChamferSet, stated| {
                    let mut set = template.clone();
                    records(&mut set.edges, &stated.edges, reach)?;
                    set.size.clone_from(&stated.size);
                    Ok(set)
                },
            )?;
        }
        FeatureOperation::Hole(hole) => {
            if let HolePositions::Points { points, .. } = &mut hole.positions {
                let sketch = operands.hole_positions.clone();
                let sketch = sketch.map(|sketch| Drawn::Sketch(SketchPick::whole(sketch)));
                drawn(points, sketch.as_ref(), Field::Geometry, reach)?;
            }
            hole.direction = operands
                .hole_direction
                .as_ref()
                .map(|direction| hole_direction(direction, reach))
                .transpose()?
                .flatten();
            if let Some(section) = &operands.hole_section {
                if let Some(key) = CodecName::new(&cadmpeg_ir::codec_id!("catia"), "Profile") {
                    hole.native_options.insert(
                        key,
                        NativeOption::OrderedSelection(selections::named(
                            reach.place.anchor(),
                            vec![Picked::new(PickTarget::Sketch(section.clone()))],
                        )?),
                    );
                }
            }
            hole.extent = operands
                .hole_extent
                .as_ref()
                .map(|end| limit(end, reach))
                .transpose()?;
            hole.thread = operands.thread.as_deref().cloned();
            if let HoleShape::Bore(Bore {
                diameter,
                head,
                taper,
                bottom,
                neck_chamfer,
                ..
            }) = &mut hole.shape
            {
                *diameter = operands.hole_diameter.clone().map(Dimension::Parameter);
                head.clone_from(&operands.hole_recess.head);
                taper.clone_from(&operands.hole_recess.taper);
                neck_chamfer.clone_from(&operands.hole_recess.neck);
                bottom.clone_from(&operands.hole_bottom);
            }
        }
        FeatureOperation::Shell(shell) => {
            records(&mut shell.removed, &operands.faces, reach)?;
            shell.thickness.clone_from(&operands.thickness);
        }
        FeatureOperation::Draft(draft) => {
            let Some(slope) = &operands.slope else {
                return Ok(());
            };
            if let Some(set) = draft.sets.first_mut() {
                if let Some(faces) = &mut set.faces {
                    records(faces, &operands.faces, reach)?;
                }
                set.angle = slope.angle.clone().map(DraftAngle::One);
            }
            draft.pull = pull(slope);
            draft.neutral = built(slope.neutral.as_ref(), reach)?;
        }
        FeatureOperation::Thicken(thicken) => {
            thicken.thickness.clone_from(&operands.thickness);
            if let Some(tool) = &operands.tool {
                thicken.faces = reach.one(tool, Field::Geometry)?;
            }
        }
        FeatureOperation::Offset(offset) => {
            if let Some(set) = offset.sets.first_mut() {
                records(&mut set.faces, &operands.faces, reach)?;
                set.distance = operands.offset.clone().map(Dimension::Parameter);
            }
        }
        FeatureOperation::Thread(thread) => {
            records(&mut thread.face, &operands.faces, reach)?;
            thread.start = operands
                .thread_start
                .as_ref()
                .map(|start| reach.one(start, Field::Geometry))
                .transpose()?;
            if let Some(spec) = operands.thread.as_deref() {
                thread.spec.clone_from(spec);
            }
        }
        FeatureOperation::DeleteFaces(delete) => {
            records(&mut delete.faces, &operands.faces, reach)?;
        }
        FeatureOperation::Split(split) => {
            if let (SplitMode::ByTools { tools, kept, .. }, Some(tool)) =
                (&mut split.mode, &operands.tool)
            {
                *kept = operands.kept_against.map(|against| Kept::Side {
                    side: Dimension::Literal(against),
                });
                *tools = if tool.is_plane() {
                    SplitTool::Plane(Box::new(on(tool, reach)?))
                } else {
                    SplitTool::Geometry {
                        tools: reach.one(tool, Field::Geometry)?,
                        extend: None,
                    }
                };
            }
        }
        FeatureOperation::Combine(combine) => {
            if let Some(tool) = &operands.tool {
                combine.tools = reach.one(tool, Field::Body)?;
            }
        }
        FeatureOperation::Graft(graft) => {
            if let Some(tool) = &operands.tool {
                graft.sheet = reach.one(tool, Field::BodyOrFace)?;
            }
        }
        FeatureOperation::Knit(knit) => {
            if let Some(tool) = &operands.tool {
                knit.elements = reach.one(tool, Field::Geometry)?;
            }
        }
        FeatureOperation::Datum(datum) => {
            if let Some(definition) = &operands.datum {
                datums::define(&mut datum.element, definition, reach)?;
            }
        }
        FeatureOperation::Curve(curve) => {
            if let Some(definition) = &operands.datum {
                datums::define_line(&mut curve.definition, definition, reach)?;
            }
        }
        FeatureOperation::Unresolved { .. } => {
            if let Some(stated) = &operands.pattern {
                *operation = FeatureOperation::Pattern(Box::new(pattern(stated, reach)?));
            }
        }
        _ => {}
    }
    Ok(())
}

fn ball(radius: &BallRadius, reach: Reach<'_>) -> Result<FilletSize, CodecError> {
    Ok(match radius {
        BallRadius::Constant(radius) => FilletSize::Radius(Dimension::Parameter(radius.clone())),
        BallRadius::Variable(stations) => FilletSize::Variable(Stations {
            points: stations
                .iter()
                .map(|station| {
                    let mut at = shapes::on(&station.point, reach)?;
                    at.resolved = station.at;
                    Ok(ValueStation {
                        at: StationAt::Point(at),
                        value: station.radius.clone().map(Dimension::Parameter),
                    })
                })
                .collect::<Result<_, CodecError>>()?,
            law: None,
            chain_start: None,
        }),
    })
}

/// Select `target` in `selection`, and return whether a stated sketch holds the
/// target.
fn drawn<O: MemberOrder>(
    selection: &mut Selection<O>,
    target: Option<&Drawn>,
    field: Field,
    reach: Reach<'_>,
) -> Result<bool, CodecError> {
    match target {
        Some(Drawn::Sketch(pick)) => {
            let picked = reach.sketch(&pick.sketch, pick.target.clone())?;
            let stated = picked.is_some();
            if let Some(picked) = picked {
                *selection = picked;
            }
            Ok(stated)
        }
        Some(Drawn::Record(target)) => {
            *selection = reach.one(target, field)?;
            Ok(false)
        }
        None => Ok(false),
    }
}

/// The thin wall of a solid that a section sweeps.
fn thin(output: &mut SolidOutput, operands: &Operands) {
    output.body = operands
        .thickness
        .clone()
        .map(|thickness| BodyForm::Thin(ThinWall::new(thickness)))
        .or_else(|| output.body.take());
}

/// Select `targets` in `selection`, which stays unread where there are none.
fn records<O: MemberOrder>(
    selection: &mut Selection<O>,
    targets: &[Target],
    reach: Reach<'_>,
) -> Result<(), CodecError> {
    if !targets.is_empty() {
        *selection = reach.records(targets, Field::Geometry)?;
    }
    Ok(())
}

/// The construction on `target`.
fn on<K: ConstructionKind>(
    target: &Target,
    reach: Reach<'_>,
) -> Result<Construction<K>, CodecError> {
    reach.one(target, Field::Any).map(construction_on)
}

fn built<K: ConstructionKind>(
    target: Option<&Target>,
    reach: Reach<'_>,
) -> Result<Option<Construction<K>>, CodecError> {
    target.map(|target| on(target, reach)).transpose()
}

/// One set for each of `stated`, from the first of `sets`.
fn sets<T: Clone, S>(
    sets: &[T],
    stated: &[EdgeSet<S>],
    fill: impl Fn(&T, &EdgeSet<S>) -> Result<T, CodecError>,
) -> Result<Vec<T>, CodecError> {
    match sets.first() {
        Some(template) if !stated.is_empty() => {
            stated.iter().map(|stated| fill(template, stated)).collect()
        }
        _ => Ok(sets.to_vec()),
    }
}

fn limit(end: &End, reach: Reach<'_>) -> Result<Limit<Length>, CodecError> {
    Ok(match end {
        End::Limit(limit) => limit.clone(),
        End::Element {
            target,
            offset: None,
        } if target.datum.is_some() || target.is_plane() => Limit::ToPlane(on(target, reach)?),
        End::Element { target, offset } => Limit::ToGeometry {
            target: reach.one(target, Field::BodyOrFace)?,
            offset: offset
                .clone()
                .map(|offset| LimitOffset::Distance(Dimension::Parameter(offset))),
            extend: None,
            far: None,
        },
    })
}

/// The drilling direction of a hole.
fn hole_direction(
    direction: &HoleDirection,
    reach: Reach<'_>,
) -> Result<Option<Construction<kinds::Direction>>, CodecError> {
    let vector = |unit: UnitVector3| -> Option<Construction<kinds::Direction>> {
        let components = unit.as_raw();
        let x = Dimension::Literal(FiniteReal::new(components.x)?);
        let y = Dimension::Literal(FiniteReal::new(components.y)?);
        let z = Dimension::Literal(FiniteReal::new(components.z)?);
        let mut built = construction::<kinds::Direction>(ConstructionInput {
            role: Some(cadmpeg_ir::design::construction::InputRole {
                subject: Subject::Whole,
                relation: Relation::Coordinates,
            }),
            reference: None,
            value: Some(ScalarDimension::Components { x, y, z }),
            reversed: None,
        });
        built.resolved = Some(unit);
        Some(built)
    };
    Ok(match direction {
        HoleDirection::Vector(unit) => vector(*unit),
        HoleDirection::SketchNormal {
            sketch,
            reversed,
            resolved,
        } => {
            let pick = PickTarget::SketchFrame {
                sketch: sketch.clone(),
                entity: PrincipalEntity::XyPlane,
            };
            match reach.sketch(sketch, pick)? {
                Some(reference) => {
                    let mut built = construction::<kinds::Direction>(ConstructionInput {
                        role: Some(cadmpeg_ir::design::construction::InputRole {
                            subject: Subject::Whole,
                            relation: Relation::Perpendicular,
                        }),
                        reference: Some(InputReference::Picks(reference)),
                        value: None,
                        reversed: Some(*reversed),
                    });
                    built.resolved = *resolved;
                    Some(built)
                }
                None => resolved.and_then(vector),
            }
        }
    })
}

/// The stored pull direction.
fn pull<K: ConstructionKind<Value = cadmpeg_ir::units::UnitVector3>>(
    slope: &Slope,
) -> Option<Construction<K>> {
    slope.pull.map(|pull| Construction {
        inputs: Vec::new(),
        after: Vec::new(),
        solution: None,
        mode: None,
        resolved: Some(pull),
        resolved_in: std::collections::BTreeMap::new(),
    })
}

fn pattern(stated: &PatternOperands, reach: Reach<'_>) -> Result<Pattern, CodecError> {
    let seeds = if stated.seeds.is_empty() {
        PatternSeeds::Bodies {
            bodies: selections::own_body(reach.place)?,
            join: None,
        }
    } else {
        PatternSeeds::Features {
            features: reach.records(&stated.seeds, Field::Result)?,
            method: None,
        }
    };
    let directed = |directed: &DirectedRun| {
        Ok::<_, CodecError>(LinearRun {
            direction: on(&directed.direction, reach)?,
            run: directed.run.clone(),
        })
    };
    let layout = match &stated.layout {
        Layout::Rectangular { first, second } => PatternLayout::Linear(LinearLayout {
            first: directed(first)?,
            second: second.as_ref().map(directed).transpose()?,
            seed_only: None,
        }),
        Layout::Circular {
            axis,
            angular,
            radial,
        } => PatternLayout::Circular(CircularLayout {
            axis: on(axis, reach)?,
            angular: angular.clone(),
            radial: Some(radial.clone()),
            orientation: None,
        }),
        Layout::Mirror { plane } => PatternLayout::Mirror(MirrorLayout {
            plane: on(plane, reach)?,
            stitch_tolerance: None,
        }),
        Layout::Points { points, anchor } => PatternLayout::Points {
            points: reach.records(points, Field::Any)?,
            reference: anchor
                .as_ref()
                .map(|anchor| Ok::<_, CodecError>(Locus::Point(Box::new(on(anchor, reach)?))))
                .transpose()?,
        },
    };
    Ok(Pattern {
        seeds,
        layout,
        instances: PatternInstances::Implicit(Vec::new()),
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    })
}
