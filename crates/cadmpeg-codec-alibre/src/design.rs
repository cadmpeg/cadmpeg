// SPDX-License-Identifier: Apache-2.0
//! Projection of the Alibre feature history into the design layer: one scope,
//! one ordered timeline, one feature for each state, sketches, and parameters.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::FieldName;
use cadmpeg_ir::design::construction::{
    kinds, AxisValue, Construction, ConstructionInput, FrameValue, InputReference, InputRole,
    PlaneValue, Relation, ScalarDimension, Subject,
};
use cadmpeg_ir::design::container::{Container, OrderedKind, Rollback};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::evaluation::{CurrentState, EvaluationStatus};
use cadmpeg_ir::design::expr::Expression;
use cadmpeg_ir::design::feature::{BooleanField, Feature, FeatureDefinition, FeatureOperation};
use cadmpeg_ir::design::ids::{
    ContainerId, FeatureId, ParameterId, SheetMetalRuleId, SketchConstraintId, SketchEntityId,
    SketchId, SpatialSketchEntityId, SpatialSketchId,
};
use cadmpeg_ir::design::names::{CodecName, NameTable};
use cadmpeg_ir::design::ops::datum::{Datum, DatumElement};
use cadmpeg_ir::design::ops::dressup::{
    Along, BlendControls, Bore, Chamfer, ChamferSet, ChamferSize, Fillet, FilletSection, FilletSet,
    FilletSize, Hole, HoleHead, HolePositions, HoleShape, Stations,
};
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::sheet_metal::{BendAllowance, BendSpec, Relief, SheetMetalRule};
use cadmpeg_ir::design::ops::sketch::{
    BoundedCurve, DefiningRole, DistanceAxis, EntityDefinition, EntityRole, Operand, Planar,
    PlanarCurve, Sketch, SketchConstraint, SketchEntity, SketchPlane, SketchRelation, SketchSolve,
    Spatial, SpatialCurve, SpatialSketch,
};
use cadmpeg_ir::design::ops::swept::{
    CornerTransition, Correspondence, CouplingMode, Extrude, ExtrudeDirection, ExtrudeOrigin, Loft,
    LoftShape, LoftStyle, PathExtent, Revolve, ScalingLaw, Section, SpineLimits, Sweep,
    SweepControls, SweepOrientation, SweepSection, Twist,
};
use cadmpeg_ir::design::options::{
    BodyForm, Boolean, NativeOption, NativeOptions, SectionCondition, SolidOutput,
};
use cadmpeg_ir::design::parameter::{DesignParameter, DimensionDisplay, ParameterOwner};
use cadmpeg_ir::design::refs::{Member, Position};
use cadmpeg_ir::design::scope::DesignScope;
use cadmpeg_ir::design::selection::{
    Anchor, MemberOrder, Members, PickTarget, Picked, Picks, PrincipalEntity, Selection,
};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::eval::blend_rails::BlendRails;
use cadmpeg_ir::ids::{PmiId, ProductDefinitionId};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::numeric::planar::ccw_range;
use cadmpeg_ir::pmi::{
    DimensionDisplay as PmiDimensionDisplay, MeasuredAlong, MeasuredIn, Placement, PmiAnnotation,
    PmiDefinition, PmiDimension, PmiDimensionKind, PmiTarget, Presentation, PresentationForm,
    TextStyle,
};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Angle, Fraction, Length, NonNegativeLength, PositiveLength};
use cadmpeg_ir::scalar::{FinitePoint2, FinitePoint3, FiniteVector, NonzeroVector, UnitVector3};
use cadmpeg_ir::transform::Transform;

use crate::autograph::Autograph;
use crate::dimension_check::DimensionAnnotation;
use crate::equation;
use crate::frame::{Frame, Vec2, Vec3};
use crate::history::{End, Feature as HistoryFeature, History, Operation, Parameter};
use crate::ids::mint;
use crate::loft_shape;
use crate::loss::AlibreLossCode;
use crate::parameters::design_parameter;
use crate::part21::Value;
use crate::radius_law::{self, Radius, Stored};
use crate::selections::Selections;
use crate::sketch::{Constraint, Curve, PointRole, Sketch as HistorySketch, SketchAxis, Support};
use crate::stored_body::{faces_of, Unproven};
use crate::sweep_shape::{self, SweepShape};
use crate::units::ParameterKind;

fn invalid(what: &str) -> CodecError {
    CodecError::malformed(format_args!("STEP_DATA feature model: {what}"))
}

fn point3(value: Vec3) -> Result<FinitePoint3, CodecError> {
    FinitePoint3::new(Point3 {
        x: value[0],
        y: value[1],
        z: value[2],
    })
    .ok_or_else(|| invalid("a coordinate is not finite"))
}

fn unit3(value: Vec3) -> Result<UnitVector3, CodecError> {
    UnitVector3::normalized(Vector3::new(value[0], value[1], value[2]))
        .ok_or_else(|| invalid("a direction has no length"))
}

fn point2(value: [f64; 2]) -> Result<FinitePoint2, CodecError> {
    FinitePoint2::new(Point2 {
        u: value[0],
        v: value[1],
    })
    .ok_or_else(|| invalid("a sketch coordinate is not finite"))
}

fn frame_value(frame: &Frame) -> Result<FrameValue, CodecError> {
    Ok(FrameValue {
        origin: point3(frame.origin)?,
        x_axis: unit3(frame.x)?,
        y_axis: unit3(frame.y)?,
        z_axis: unit3(frame.z)?,
    })
}

fn named<O: MemberOrder>(targets: Vec<PickTarget>) -> Result<Selection<O>, CodecError> {
    picks_of(targets.into_iter().map(Picked::new).collect(), Vec::new())
}

fn native_text<T: TryFrom<Vec<String>>>(native: Vec<String>) -> Result<Option<T>, CodecError> {
    (!native.is_empty())
        .then(|| {
            native
                .try_into()
                .map_err(|_| invalid("a native selection text is not admitted"))
        })
        .transpose()
}

fn unread<O: MemberOrder>(native: Vec<String>) -> Result<Selection<O>, CodecError> {
    let native = native_text(native)?;
    Ok(Selection {
        native,
        ..Selection::new(Anchor::Input, Picks::Unread)
    })
}

fn picks_of<O: MemberOrder>(
    picks: Vec<Picked>,
    native: Vec<String>,
) -> Result<Selection<O>, CodecError> {
    let native = native_text(native)?;
    Ok(Selection {
        native,
        ..Selection::new(
            Anchor::Input,
            Picks::Named(
                Members::new(picks).map_err(|_| invalid("a selection holds a repeated member"))?,
            ),
        )
    })
}

fn signature_text(signature: &str) -> String {
    format!("alibre:topology-signature:{signature}")
}

fn attribute_text(attributes: &[Value]) -> Result<NativeOption, CodecError> {
    Ok(NativeOption::Text(Dimension::Literal(
        NonBlankString::new(format!("{attributes:?}"))
            .ok_or_else(|| invalid("operation attributes are empty"))?,
    )))
}

#[derive(Default)]
struct StoredShapes {
    lofts: BTreeMap<usize, Result<loft_shape::LoftShape, &'static str>>,
    sweeps: BTreeMap<usize, Result<SweepShape, &'static str>>,
}

impl StoredShapes {
    fn read(ctx: &DecodeContext<'_>, ir: &CadIr, history: &History) -> Result<Self, CodecError> {
        let resolution = ir.tolerances.linear.get();
        let mut shapes = Self::default();
        for (at, feature) in history.features.iter().enumerate() {
            match &feature.operation {
                Operation::Loft { sections, .. } => {
                    let sketch = |section: usize| match &history.features.get(section)?.operation {
                        Operation::Sketch(sketch) => Some(&**sketch),
                        _ => None,
                    };
                    let sketches = match sections.as_slice() {
                        [first, last] => sketch(*first).zip(sketch(*last)),
                        _ => None,
                    };
                    let shape = sketches
                        .ok_or(Unproven::Reason(
                            "the loft does not have two sketch sections",
                        ))
                        .and_then(|(first, last)| {
                            let faces = faces_of(ir, history, at)?;
                            loft_shape::prove(ctx, &faces, [first, last], resolution)
                        });
                    shapes.lofts.insert(at, settled(shape)?);
                }
                Operation::Sweep { profile, path, .. } => {
                    let shape = faces_of(ir, history, at).and_then(|faces| {
                        sweep_shape::prove(&faces, history, *profile, path, resolution)
                    });
                    shapes.sweeps.insert(at, settled(shape)?);
                }
                _ => {}
            }
        }
        Ok(shapes)
    }

    fn notes(&self, history: &History) -> Vec<LossNote> {
        let shown = |shape: Result<String, &str>| match shape {
            Ok(text) => text,
            Err(reason) => {
                format!("the stored faces are not compared with the settings, because {reason}")
            }
        };
        let mut notes = Vec::new();
        for (at, feature) in history.features.iter().enumerate() {
            let name = &feature.name;
            if let Some(shape) = self.lofts.get(&at) {
                let shown = shown(
                    shape
                        .as_ref()
                        .map(loft_shape::LoftShape::describe)
                        .map_err(|reason| *reason),
                );
                notes.push(AlibreLossCode::HistoryLoftSettingsUnmapped.note(format!(
                    "state {name} holds loft settings after the section list, which the history does not map; {shown}"
                )));
            }
            if let Some(shape) = self.sweeps.get(&at) {
                let shown = shown(
                    shape
                        .as_ref()
                        .map(SweepShape::describe)
                        .map_err(|reason| *reason),
                );
                let record = match &feature.operation {
                    Operation::Sweep {
                        condition: Some(class),
                        ..
                    } => format!(", and a condition record {class},"),
                    _ => String::new(),
                };
                notes.push(AlibreLossCode::HistorySweepSettingsUnmapped.note(format!(
                    "state {name} holds sweep attributes{record} that the history does not map; {shown}"
                )));
            }
        }
        notes
    }

    fn derived(&self, features: &[FeatureId]) -> Vec<(FeatureId, FieldName)> {
        let mut derived = Vec::new();
        for (at, shape) in &self.lofts {
            let Ok(shape) = shape else { continue };
            let mut fields = vec![
                cadmpeg_ir::field_name!("definition.operation.value.shape.ruled"),
                cadmpeg_ir::field_name!(
                    "definition.operation.value.native_options.alibre:loft-joints"
                ),
            ];
            if !shape.straight {
                fields.push(cadmpeg_ir::field_name!(
                    "definition.operation.value.shape.style"
                ));
            }
            if shape.is_unmatched() {
                fields.push(cadmpeg_ir::field_name!(
                    "definition.operation.value.correspondence"
                ));
            }
            let conditions = [
                cadmpeg_ir::field_name!("definition.operation.value.sections.0.condition"),
                cadmpeg_ir::field_name!("definition.operation.value.sections.1.condition"),
            ];
            for (field, end) in conditions.into_iter().zip(shape.ends) {
                if section_condition(end).is_some() {
                    fields.push(field);
                }
            }
            derived.extend(
                fields
                    .into_iter()
                    .map(|field| (features[*at].clone(), field)),
            );
        }
        for (at, shape) in &self.sweeps {
            let Ok(shape) = shape else { continue };
            let mut fields = vec![
                cadmpeg_ir::field_name!("definition.operation.value.controls.scaling"),
                cadmpeg_ir::field_name!("definition.operation.value.extent"),
            ];
            if shape.turns {
                fields.push(cadmpeg_ir::field_name!(
                    "definition.operation.value.controls.orientation"
                ));
            }
            if shape.twist_shows {
                fields.push(cadmpeg_ir::field_name!(
                    "definition.operation.value.controls.twist"
                ));
            }
            if shape.corners > 0 {
                fields.push(cadmpeg_ir::field_name!(
                    "definition.operation.value.transition"
                ));
            }
            derived.extend(
                fields
                    .into_iter()
                    .map(|field| (features[*at].clone(), field)),
            );
        }
        derived
    }
}

fn settled<T>(proof: Result<T, Unproven>) -> Result<Result<T, &'static str>, CodecError> {
    match proof {
        Ok(shape) => Ok(Ok(shape)),
        Err(Unproven::Reason(reason)) => Ok(Err(reason)),
        Err(Unproven::Limit(limit)) => Err(CodecError::ResourceLimit(limit)),
    }
}

fn section_condition(end: loft_shape::End) -> Option<SectionCondition> {
    match end {
        loft_shape::End::Free => Some(SectionCondition::Free { support: None }),
        loft_shape::End::Normal { .. } => Some(SectionCondition::NormalToProfile {
            angle: Some(Dimension::Literal(Angle::ZERO)),
            weight: None,
        }),
        loft_shape::End::OneDirection | loft_shape::End::Slanted | loft_shape::End::Other => None,
    }
}

type SketchRecords = (Vec<SketchEntity<Planar>>, Vec<SketchConstraint<Planar>>);

struct Projection<'a> {
    parameter_by_name: BTreeMap<&'a str, usize>,
    owners: BTreeMap<usize, usize>,
    diameters: std::collections::BTreeSet<usize>,
    history: &'a History,
    features: Vec<FeatureId>,
    parameters: Vec<ParameterId>,
    sketches: BTreeMap<usize, SketchId>,
    scope: ProductDefinitionId,
    selections: Option<Selections>,
    stored: StoredShapes,
    radii: BTreeMap<usize, Result<Radius, &'static str>>,
    unread_sections: std::cell::Cell<usize>,
}

impl Projection<'_> {
    fn loft(
        &self,
        at: usize,
        sections: &[usize],
        attributes: &[Value],
        output: SolidOutput,
    ) -> Result<Loft, CodecError> {
        let shape = self
            .stored
            .lofts
            .get(&at)
            .and_then(|shape| shape.as_ref().ok());
        let native = |text: &str| {
            NonBlankString::new(text).ok_or_else(|| invalid("a loft control has no name"))
        };
        let mut native_options = NativeOptions::from([(
            cadmpeg_ir::codec_name!("alibre:step-data-attributes"),
            attribute_text(attributes)?,
        )]);
        let mut correspondence = None;
        let mut style = None;
        if let Some(shape) = shape {
            let joints = shape
                .joints
                .iter()
                .map(|joint| {
                    let points = joint
                        .iter()
                        .map(|point| Ok(NativeOption::Point(point3((*point).into())?)))
                        .collect::<Result<_, CodecError>>()?;
                    Ok(NativeOption::List(points))
                })
                .collect::<Result<_, CodecError>>()?;
            native_options.insert(
                cadmpeg_ir::codec_name!("alibre:loft-joints"),
                NativeOption::List(joints),
            );
            if shape.is_unmatched() {
                correspondence = Some(Correspondence {
                    mode: Some(CouplingMode::Native(native("alibre:loft-joints")?)),
                    ..Correspondence::new()
                });
            }
            if !shape.straight {
                style = Some(LoftStyle::Native(native("alibre:not-straight")?));
            }
        }
        let mut loft_sections = Vec::with_capacity(sections.len());
        let mut readable = false;
        let mut unread = 0_usize;
        for (index, sketch) in sections.iter().enumerate() {
            let selection = match self.sketch_pick(*sketch) {
                Ok(selection) => {
                    readable = true;
                    selection
                }
                Err(_) => {
                    if let Some(next) = unread.checked_add(1) {
                        unread = next;
                    }
                    Selection::new(Anchor::Input, Picks::Unread)
                }
            };
            loft_sections.push(Section {
                condition: shape
                    .and_then(|shape| shape.ends.get(index))
                    .and_then(|end| section_condition(*end)),
                ..Section::of(selection)
            });
        }
        if !readable {
            return Err(invalid("a loft names no sketch that reads"));
        }
        if unread > 0 {
            if let Some(total) = self.unread_sections.get().checked_add(unread) {
                self.unread_sections.set(total);
            }
        }
        Ok(Loft {
            sections: loft_sections,
            correspondence,
            native_options,
            ..Loft::new(
                LoftShape {
                    style,
                    ruled: shape.map(|shape| Dimension::Literal(shape.straight)),
                    ..LoftShape::new()
                },
                output,
            )
        })
    }

    fn sweep_controls(
        &self,
        at: usize,
    ) -> Result<(SweepControls, Option<PathExtent>, Option<CornerTransition>), CodecError> {
        let Some(Ok(shape)) = self.stored.sweeps.get(&at) else {
            let open = SweepControls::new();
            return Ok((open, None, None));
        };
        let whole = Fraction::new(1.0).ok_or_else(|| invalid("a path has no whole"))?;
        Ok((
            SweepControls {
                orientation: shape.turns.then_some(SweepOrientation::FollowPath),
                twist: shape
                    .twist_shows
                    .then_some(Twist::Angle(Dimension::Literal(Angle::ZERO))),
                scaling: Some(ScalingLaw::Taper(Dimension::Literal(Angle::ZERO))),
                ..SweepControls::new()
            },
            Some(PathExtent {
                along: Some(Dimension::Literal(whole)),
                ..PathExtent::new()
            }),
            (shape.corners > 0).then_some(CornerTransition::Mitre),
        ))
    }

    fn dimension<T>(&self, parameter: usize) -> Dimension<T> {
        Dimension::Parameter(self.parameters[parameter].clone())
    }

    fn face_pick(&self, signature: &str, frame: &Frame, at: usize) -> Option<Picked> {
        self.selections
            .as_ref()
            .and_then(|selections| selections.face(signature, Some(frame), at))
    }

    fn edge_picks(&self, signatures: &[String], at: usize) -> Option<(Vec<Picked>, bool)> {
        let selections = self.selections.as_ref()?;
        let mut picks = Vec::with_capacity(signatures.len());
        let mut any_read = false;
        let mut any_unread = false;
        for signature in signatures {
            match selections.edge(signature, at) {
                Some(pick) => {
                    any_read = true;
                    picks.push(pick);
                }
                None => {
                    any_unread = true;
                    let mut pick = Picked::new(PickTarget::Native { within: None });
                    pick.native = NonBlankString::new(signature_text(signature)).map(|value| {
                        cadmpeg_ir::design::names::NativeName {
                            codec: cadmpeg_ir::codec_id!("alibre"),
                            value: cadmpeg_ir::design::names::NativeNameValue::Text(value),
                        }
                    });
                    picks.push(pick);
                }
            }
        }
        any_read.then_some((picks, any_unread))
    }

    fn fillet_start(&self, at: usize, signatures: &[String]) -> Option<Picked> {
        self.shown_start(at)
            .cloned()
            .or_else(|| self.recorded_start(signatures))
    }

    fn proven(&self, at: usize) -> Option<&Radius> {
        self.radii.get(&at)?.as_ref().ok()
    }

    fn shown_start(&self, at: usize) -> Option<&Picked> {
        self.proven(at)?.start.as_ref()
    }

    fn recorded_start(&self, signatures: &[String]) -> Option<Picked> {
        let [signature] = signatures else {
            return None;
        };
        self.selections.as_ref()?.fillet_start(signature)
    }

    fn variable_radii(
        &self,
        ir: &CadIr,
    ) -> Result<BTreeMap<usize, Result<Radius, &'static str>>, CodecError> {
        let mut radii = BTreeMap::new();
        let mut rails = None;
        for (at, feature) in self.history.features.iter().enumerate() {
            let Operation::Fillet {
                radius,
                end_radius: Some(end_radius),
                edge_signatures,
            } = &feature.operation
            else {
                continue;
            };
            let Some(selections) = &self.selections else {
                radii.insert(at, Err("the part stores no topology signatures"));
                continue;
            };
            let stored = Stored {
                fillet: &self.features[at],
                earlier: &self.features[..at],
                signatures: edge_signatures,
                radii: [*radius, *end_radius]
                    .map(|parameter| self.history.parameters[parameter].value),
            };
            let shown = radius_law::prove(
                rails.get_or_insert_with(|| BlendRails::new(&ir.geometry)),
                selections,
                stored,
                ir.tolerances.linear.get(),
            )
            .map_err(CodecError::ResourceLimit)?;
            radii.insert(at, shown);
        }
        Ok(radii)
    }

    fn derived_fields(&self) -> Vec<(FeatureId, FieldName)> {
        let mut fields = Vec::new();
        for (at, feature) in self.history.features.iter().enumerate() {
            let Operation::Fillet {
                edge_signatures, ..
            } = &feature.operation
            else {
                continue;
            };
            let Some(radius) = self.proven(at) else {
                continue;
            };
            fields.push((
                self.features[at].clone(),
                cadmpeg_ir::field_name!("definition.operation.value.sets.0.section.size.value.law"),
            ));
            if radius.start.is_some() && radius.start != self.recorded_start(edge_signatures) {
                fields.push((
                    self.features[at].clone(),
                    cadmpeg_ir::field_name!(
                        "definition.operation.value.sets.0.section.size.value.chain_start"
                    ),
                ));
            }
        }
        fields
    }

    fn face_selection<O: MemberOrder>(
        &self,
        signature: &str,
        frame: &Frame,
        at: usize,
    ) -> Result<Selection<O>, CodecError> {
        let native = vec![signature_text(signature)];
        match self.face_pick(signature, frame, at) {
            Some(pick) => picks_of(vec![pick], native),
            None => unread(native),
        }
    }

    fn sketch_pick<O: MemberOrder>(&self, feature: usize) -> Result<Selection<O>, CodecError> {
        let sketch = self
            .sketches
            .get(&feature)
            .ok_or_else(|| invalid("an operation names a state that holds no sketch"))?;
        named(vec![PickTarget::Sketch(sketch.clone())])
    }

    fn datum_pick(
        &self,
        feature: usize,
    ) -> Result<Selection<cadmpeg_ir::design::selection::Ordered>, CodecError> {
        named(vec![PickTarget::Datum {
            feature: self.features[feature].clone(),
            part: None,
        }])
    }

    fn input(
        relation: Relation,
        reference: Selection<cadmpeg_ir::design::selection::Ordered>,
        value: Option<ScalarDimension>,
    ) -> ConstructionInput {
        ConstructionInput {
            role: Some(InputRole {
                subject: Subject::Whole,
                relation,
            }),
            reference: Some(InputReference::Picks(reference)),
            value,
            ..ConstructionInput::new()
        }
    }

    fn sketch(
        &self,
        at: usize,
        sketch: &HistorySketch,
        id: &SketchId,
        owner: &FeatureId,
    ) -> Result<Sketch, CodecError> {
        let reference = match &sketch.support {
            Support::Plane(feature) => self.datum_pick(*feature)?,
            Support::Face(signature) => self.face_selection(signature, &sketch.frame, at)?,
        };
        Ok(Sketch::new(
            id.clone(),
            owner.clone(),
            SketchPlane::Placed(Box::new(Construction::<kinds::Frame> {
                inputs: vec![Self::input(Relation::Coincident, reference, None)],
                resolved: Some(frame_value(&sketch.frame)?),
                ..Construction::default()
            })),
            SketchSolve::new(EvaluationStatus::Current),
        ))
    }

    fn entities(sketch: &HistorySketch, id: &SketchId) -> Result<SketchRecords, CodecError> {
        let entity = |record: u32, definition, roles| -> Result<SketchEntity<Planar>, CodecError> {
            Ok(SketchEntity {
                roles,
                ..SketchEntity::new(
                    mint::<SketchEntityId>("sketch-entity", record)?,
                    id.clone(),
                    definition,
                )
            })
        };
        let mut entities = Vec::new();
        for primitive in &sketch.primitives {
            let curve = match primitive.curve {
                Curve::Point(at) => PlanarCurve::Point(point2(at)?),
                Curve::Line { start, end } => PlanarCurve::Line {
                    start: point2(start)?,
                    end: point2(end)?,
                },
                Curve::Circle { center, radius } => PlanarCurve::Circle {
                    center: point2(center)?,
                    radius: PositiveLength::new(radius)
                        .ok_or_else(|| invalid("a circle radius is not positive"))?,
                },
                Curve::Arc {
                    center,
                    radius,
                    start,
                    end,
                } => {
                    let center = point2(center)?;
                    let [start, end] =
                        ccw_range(center.get(), point2(start)?.get(), point2(end)?.get())
                            .ok_or_else(|| invalid("an arc angle is not finite"))?;
                    PlanarCurve::Arc {
                        center,
                        radius: PositiveLength::new(radius)
                            .ok_or_else(|| invalid("an arc radius is not positive"))?,
                        start,
                        end,
                    }
                }
            };
            entities.push(entity(
                primitive.record,
                EntityDefinition::Free(curve),
                Vec::new(),
            )?);
        }
        for point in &sketch.points {
            let roles = match point.owner {
                Some((owner, role)) => vec![EntityRole {
                    of: mint("sketch-entity", owner)?,
                    role: match role {
                        PointRole::Start => DefiningRole::Start,
                        PointRole::End => DefiningRole::End,
                        PointRole::Center => DefiningRole::Center,
                    },
                }],
                None => Vec::new(),
            };
            entities.push(entity(
                point.record,
                EntityDefinition::Free(PlanarCurve::Point(point2(point.position)?)),
                roles,
            )?);
        }
        let mut constraints = Vec::new();
        for constraint in &sketch.constraints {
            let (record, relation) = match *constraint {
                Constraint::Distance {
                    record,
                    a,
                    b,
                    value,
                } => (
                    record,
                    SketchRelation::Distance {
                        a: Operand::Entity(mint("sketch-entity", a)?),
                        b: Operand::Entity(mint("sketch-entity", b)?),
                        along: Some(DistanceAxis::Aligned),
                        doubled: None,
                        value: Dimension::Literal(
                            Length::new(value)
                                .ok_or_else(|| invalid("a sketch distance is not finite"))?,
                        ),
                    },
                ),
                Constraint::Coincident { record, a, b } => (
                    record,
                    SketchRelation::Coincident {
                        a: Operand::Entity(mint("sketch-entity", a)?),
                        b: Operand::Entity(mint("sketch-entity", b)?),
                    },
                ),
                Constraint::Parallel { record, line, axis } => (
                    record,
                    SketchRelation::Parallel {
                        a: Operand::Entity(mint("sketch-entity", line)?),
                        b: Operand::Frame(match axis {
                            SketchAxis::X => PrincipalEntity::XAxis,
                            SketchAxis::Y => PrincipalEntity::YAxis,
                        }),
                    },
                ),
            };
            constraints.push(SketchConstraint::new(
                mint::<SketchConstraintId>("sketch-constraint", record)?,
                id.clone(),
                relation,
            ));
        }
        Ok((entities, constraints))
    }

    fn operation(
        &self,
        at: usize,
        feature: &HistoryFeature,
        no_body: bool,
    ) -> Result<FeatureOperation, CodecError> {
        let all_read = self.history.first_unread.is_none_or(|first| first > at);
        let new_body = all_read && no_body;
        let output = || SolidOutput {
            body: self
                .history
                .solid_outputs
                .contains(&feature.record)
                .then_some(BodyForm::Solid),
            boolean: new_body.then_some(Boolean::NewBody),
            ..SolidOutput::new()
        };
        let solid_output = |cut: Option<bool>| SolidOutput {
            boolean: match cut {
                Some(true) if all_read => Some(Boolean::Apply {
                    op: cadmpeg_ir::design::options::BooleanOp::Cut,
                    targets: Some(cadmpeg_ir::design::options::Targets::All),
                }),
                Some(false) if new_body => Some(Boolean::NewBody),
                Some(false) if all_read => Some(Boolean::Apply {
                    op: cadmpeg_ir::design::options::BooleanOp::Join,
                    targets: Some(cadmpeg_ir::design::options::Targets::All),
                }),
                _ => None,
            },
            ..output()
        };
        Ok(match &feature.operation {
            Operation::Origin(position) => {
                datum(DatumElement::Points(vec![Construction::<kinds::Point> {
                    resolved: Some(point3(*position)?),
                    ..Construction::default()
                }]))
            }
            Operation::Axis { origin, direction } => {
                datum(DatumElement::Axis(Construction::<kinds::Axis> {
                    resolved: Some(AxisValue {
                        origin: point3(*origin)?,
                        direction: unit3(*direction)?,
                    }),
                    ..Construction::default()
                }))
            }
            Operation::Plane { frame } => {
                datum(DatumElement::Plane(Construction::<kinds::Plane> {
                    resolved: Some(plane_value(frame)?),
                    ..Construction::default()
                }))
            }
            Operation::OffsetPlane {
                base,
                offset,
                frame,
            } => datum(DatumElement::Plane(Construction::<kinds::Plane> {
                inputs: vec![Self::input(
                    Relation::Offset,
                    self.datum_pick(*base)?,
                    Some(ScalarDimension::Length(self.dimension(*offset))),
                )],
                resolved: Some(plane_value(frame)?),
                ..Construction::default()
            })),
            Operation::SpatialSketch(sketch) => {
                FeatureOperation::SpatialSketch(mint::<SpatialSketchId>(
                    "spatial-sketch",
                    sketch.record,
                )?)
            }
            Operation::Sketch(_) => FeatureOperation::Sketch(
                self.sketches
                    .get(&at)
                    .cloned()
                    .ok_or_else(|| invalid("a sketch state has no sketch identity"))?,
            ),
            Operation::Extrude {
                cut,
                sketch,
                end,
                reversed,
            } => FeatureOperation::Extrude(Box::new(Extrude {
                direction: Some(ExtrudeDirection::ProfileNormal {
                    reversed: Some(Dimension::Literal(*reversed)),
                }),
                origin: Some(ExtrudeOrigin::ProfilePlane),
                span: Some(Span::one_side(self.limit(*end))),
                ..Extrude::new(
                    self.sketch_pick(*sketch)?,
                    if cut.is_some() {
                        solid_output(*cut)
                    } else {
                        output()
                    },
                )
            })),
            Operation::Revolve {
                sketch,
                axis_origin,
                axis_direction,
                axis_feature,
                angle,
            } => {
                let inputs = match axis_feature {
                    Some(axis) => vec![Self::input(
                        Relation::Coincident,
                        self.datum_pick(*axis)?,
                        None,
                    )],
                    None => Vec::new(),
                };
                FeatureOperation::Revolve(Box::new(Revolve {
                    axis: Some(Construction::<kinds::Axis> {
                        inputs,
                        resolved: Some(AxisValue {
                            origin: point3(*axis_origin)?,
                            direction: unit3(*axis_direction)?,
                        }),
                        ..Construction::default()
                    }),
                    span: Some(Span::one_side(Limit::Amount(self.dimension(*angle)))),
                    ..Revolve::new(self.sketch_pick(*sketch)?, output())
                }))
            }
            Operation::Fillet {
                radius,
                end_radius,
                edge_signatures,
            } => FeatureOperation::Fillet(Box::new(Fillet::single_set(FilletSet::Edges {
                edges: {
                    let native = edge_signatures
                        .iter()
                        .map(|text| signature_text(text))
                        .collect();
                    match self.edge_picks(edge_signatures, at) {
                        Some((picks, _)) => picks_of(picks, native)?,
                        None => unread(native)?,
                    }
                },
                section: FilletSection {
                    size: Some(match end_radius {
                        None => FilletSize::Radius(self.dimension(*radius)),
                        Some(end) => FilletSize::Variable(Stations {
                            law: self.proven(at).map(|radius| radius.law.clone()),
                            chain_start: self
                                .fillet_start(at, edge_signatures)
                                .map(|pick| picks_of(vec![pick], Vec::new()))
                                .transpose()?,
                            ..Stations::between(
                                Along::Chain {},
                                [Some(self.dimension(*radius)), Some(self.dimension(*end))],
                            )
                        }),
                    }),
                    ..FilletSection::new()
                },
                spine: None,
                hold: [None, None],
            }))),
            Operation::Chamfer {
                first,
                second,
                angle,
                edge_signatures,
                attributes,
            } => {
                let native = edge_signatures
                    .iter()
                    .map(|text| signature_text(text))
                    .collect();
                let edges = match self.edge_picks(edge_signatures, at) {
                    Some((picks, _)) => picks_of(picks, native)?,
                    None => unread(native)?,
                };
                let size = match (second, angle) {
                    (_, Some(angle)) => ChamferSize::DistanceAngle {
                        distance: Some(self.dimension(*first)),
                        angle: Some(self.dimension(*angle)),
                    },
                    (Some(second), None) => ChamferSize::Distances {
                        first: Some(self.dimension(*first)),
                        second: Some(self.dimension(*second)),
                    },
                    (None, None) => ChamferSize::Distance(self.dimension(*first)),
                };
                FeatureOperation::Chamfer(Box::new(Chamfer {
                    sets: vec![ChamferSet {
                        size: Some(size),
                        ..ChamferSet::new(edges)
                    }],
                    native_options: BTreeMap::from([(
                        cadmpeg_ir::codec_name!("alibre:step-data-attributes"),
                        attribute_text(attributes)?,
                    )]),
                    ..Chamfer::new(BlendControls::new())
                }))
            }
            Operation::Hole {
                sketch,
                diameter,
                head,
                end,
            } => {
                let Operation::Sketch(hole_sketch) = &self.history.features[*sketch].operation
                else {
                    return Err(invalid("a hole names a state that holds no sketch"));
                };
                let centers = hole_sketch
                    .primitives
                    .iter()
                    .filter(|primitive| matches!(primitive.curve, Curve::Point(_)))
                    .map(|primitive| {
                        Ok(PickTarget::SketchEntity(mint(
                            "sketch-entity",
                            primitive.record,
                        )?))
                    })
                    .collect::<Result<Vec<_>, CodecError>>()?;
                let points = if centers.is_empty() {
                    unread(Vec::new())?
                } else {
                    named(centers)?
                };
                let start = match &hole_sketch.support {
                    Support::Face(signature) => {
                        Some(self.face_selection(signature, &hole_sketch.frame, at)?)
                    }
                    Support::Plane(_) => None,
                };
                FeatureOperation::Hole(Box::new(Hole {
                    start,
                    extent: Some(self.limit(*end)),
                    targets: Some(cadmpeg_ir::design::options::Targets::unread(
                        cadmpeg_ir::design::selection::Anchor::Input,
                    )),
                    ..Hole::new(
                        HolePositions::Points {
                            points,
                            centers: None,
                        },
                        HoleShape::Bore(Bore {
                            diameter: Some(self.dimension(*diameter)),
                            head: head.map(|(diameter, depth)| HoleHead::Counterbore {
                                diameter: Some(self.dimension(diameter)),
                                depth: Some(self.dimension(depth)),
                            }),
                            ..Bore::new()
                        }),
                    )
                }))
            }
            Operation::Loft {
                sections,
                attributes,
            } => FeatureOperation::Loft(Box::new(self.loft(
                at,
                sections,
                attributes,
                SolidOutput {
                    body: Some(BodyForm::Solid),
                    ..output()
                },
            )?)),
            Operation::Sweep {
                profile,
                path,
                attributes,
                condition,
            } => {
                let (controls, extent, transition) = self.sweep_controls(at)?;
                let mut native_options = NativeOptions::from([(
                    cadmpeg_ir::codec_name!("alibre:step-data-attributes"),
                    attribute_text(attributes)?,
                )]);
                if let Some(class) = condition.clone().and_then(NonBlankString::new) {
                    native_options.insert(
                        cadmpeg_ir::codec_name!("alibre:path-condition"),
                        NativeOption::Text(Dimension::Literal(class)),
                    );
                }
                FeatureOperation::Sweep(Box::new(Sweep {
                    extent,
                    transition,
                    native_options,
                    ..Sweep::new(
                        SweepSection::Profile(self.sketch_pick(*profile)?),
                        named(
                            path.iter()
                                .map(|sketch| match &self.history.features[*sketch].operation {
                                    Operation::SpatialSketch(spatial) => spatial
                                        .entities
                                        .iter()
                                        .filter(|(_, curve)| {
                                            matches!(
                                                curve,
                                                crate::history::SpatialCurve::Line { .. }
                                            )
                                        })
                                        .map(|(record, _)| {
                                            Ok(PickTarget::SpatialSketchEntity(mint(
                                                "spatial-sketch-entity",
                                                record,
                                            )?))
                                        })
                                        .collect::<Result<Vec<_>, CodecError>>(),
                                    _ => self
                                        .sketches
                                        .get(sketch)
                                        .cloned()
                                        .map(|id| vec![PickTarget::Sketch(id)])
                                        .ok_or_else(|| {
                                            invalid(
                                                "an operation names a state that holds no sketch",
                                            )
                                        }),
                                })
                                .collect::<Result<Vec<_>, CodecError>>()?
                                .into_iter()
                                .flatten()
                                .collect(),
                        )?,
                        controls,
                        SpineLimits::new(),
                        output(),
                    )
                }))
            }
            Operation::Unmapped(name) => FeatureOperation::Native {
                kind: CodecName::new(&cadmpeg_ir::codec_id!("alibre"), &name.to_ascii_lowercase())
                    .ok_or_else(|| invalid("an operation record has no name"))?,
                marker: None,
                geometry: None,
                native_options: BTreeMap::new(),
                source_settings: BTreeMap::new(),
            },
        })
    }

    fn limit<Q>(&self, end: End) -> Limit<Q> {
        match end {
            End::Blind(parameter) => Limit::Amount(self.dimension(parameter)),
            End::ThroughAll => Limit::ThroughAll,
        }
    }

    fn parameter_named(&self, name: &str) -> Option<usize> {
        self.parameter_by_name.get(name).copied()
    }

    fn typed(
        &self,
        name: &str,
        kind: impl Fn(ParameterKind) -> bool,
        unread: &mut Vec<String>,
    ) -> Option<usize> {
        let at = self.parameter_named(name)?;
        if kind(self.history.parameters[at].kind) {
            Some(at)
        } else {
            unread.push(name.to_owned());
            None
        }
    }

    fn length<T>(
        &self,
        name: &str,
        admits: impl Fn(f64) -> Option<T>,
        unread: &mut Vec<String>,
    ) -> Option<Dimension<T>> {
        let at = self.parameter_named(name)?;
        let parameter = &self.history.parameters[at];
        if parameter.kind == ParameterKind::Length && admits(parameter.value).is_some() {
            Some(Dimension::Parameter(self.parameters[at].clone()))
        } else {
            unread.push(name.to_owned());
            None
        }
    }

    fn sheet_metal_rule(
        &self,
        definition: &ProductDefinitionId,
        losses: &mut Vec<LossNote>,
    ) -> Result<Option<SheetMetalRule>, CodecError> {
        let Some(thickness_at) = self.parameter_named("AD_Thickness") else {
            return Ok(None);
        };
        let mut unread = Vec::new();
        let thickness = self.length("AD_Thickness", PositiveLength::new, &mut unread);
        let radius = self.length("AD_GlobalBendRadius", NonNegativeLength::new, &mut unread);
        let width = self.length("AD_BendReliefWidth", PositiveLength::new, &mut unread);
        let depth = self.length("AD_BendReliefDepth", PositiveLength::new, &mut unread);
        let bound = |at: usize| self.parameters[at].clone();
        let allowance = self
            .typed(
                "AD_KFactor",
                |kind| kind == ParameterKind::Real,
                &mut unread,
            )
            .map(|at| BendAllowance::KFactor(Dimension::Parameter(bound(at))));
        let mut native_options = NativeOptions::new();
        if let Some(at) = self.typed(
            "AD_MinimumBendRadius",
            |kind| kind == ParameterKind::Length,
            &mut unread,
        ) {
            native_options.insert(
                cadmpeg_ir::codec_name!("alibre:minimum-bend-radius"),
                NativeOption::Length(Dimension::Parameter(bound(at))),
            );
        }
        if let Some(at) = self.typed(
            "AD_MINIMUM_RIP_WIDTH",
            |kind| kind == ParameterKind::Length,
            &mut unread,
        ) {
            native_options.insert(
                cadmpeg_ir::codec_name!("alibre:minimum-rip-width"),
                NativeOption::Length(Dimension::Parameter(bound(at))),
            );
        }
        if let Some(at) = self.typed(
            "AD_BendReliefType",
            |kind| matches!(kind, ParameterKind::Integer(_)),
            &mut unread,
        ) {
            native_options.insert(
                cadmpeg_ir::codec_name!("alibre:bend-relief-type"),
                NativeOption::Integer(Dimension::Parameter(bound(at))),
            );
            if let ParameterKind::Integer(code) = self.history.parameters[at].kind {
                losses.push(AlibreLossCode::HistorySheetMetalSettingsUnmapped.note(format!(
                    "the bend relief type code {code} stays the native option alibre:bend-relief-type; no relief shape is mapped from it"
                )));
            }
        }
        if !unread.is_empty() {
            losses.push(
                AlibreLossCode::HistorySheetMetalSettingsUnmapped.note(format!(
                    "the sheet-metal parameters {} are not of their expected kind (a positive length, a length of at least 0 for AD_GlobalBendRadius, a unitless real for AD_KFactor, an integer for AD_BendReliefType) and are not projected",
                    unread.join(", ")
                )),
            );
        }
        let relief = (width.is_some() || depth.is_some()).then_some(Relief {
            width,
            depth,
            ..Relief::new()
        });
        Ok(Some(SheetMetalRule {
            thickness,
            allowance,
            native_options,
            ..SheetMetalRule::new(
                mint::<SheetMetalRuleId>(
                    "sheet-metal-rule",
                    self.history.parameters[thickness_at].record,
                )?,
                definition.clone(),
                BendSpec {
                    radius,
                    relief,
                    ..BendSpec::new()
                },
            )
        }))
    }

    fn parameter(
        &self,
        at: usize,
        parameter: &Parameter,
        equation: Option<Expression>,
    ) -> Result<DesignParameter, CodecError> {
        let owner = self
            .owners
            .get(&at)
            .map(|&feature| ParameterOwner::Feature(self.features[feature].clone()));
        let diameter = self.diameters.contains(&at);
        let mut stated = design_parameter(
            parameter,
            self.parameters[at].clone(),
            self.scope.clone(),
            owner,
            equation,
            self.history.display_units,
        )?;
        stated.display = diameter.then_some(DimensionDisplay::Diameter);
        Ok(stated)
    }

    /// The dimension at `record` and the presentation that draws it. A plane
    /// that is no right-handed frame gives the dimension alone, with a note.
    fn dimension_annotation(
        &self,
        record: u32,
        stored: &DimensionAnnotation,
        notes: &mut Vec<LossNote>,
    ) -> Result<Vec<PmiAnnotation>, CodecError> {
        let Frame { x, y, .. } = stored.plane;
        let mut value = PmiDimension::new(PmiDimensionKind::Linear);
        value.nominal = stored.length.map(|_| self.dimension(stored.parameter));
        value.measured = Some(MeasuredIn::Model);
        value.along = stored
            .direction
            .and_then(|[u, v]| NonzeroVector::new(std::array::from_fn(|at| u * x[at] + v * y[at])))
            .map(MeasuredAlong::Direction);
        let id: PmiId = mint("dimension", record)?;
        let dimension = PmiAnnotation::new(
            id.clone(),
            vec![PmiTarget::Feature {
                feature: self.features[stored.feature].clone(),
            }
            .into()],
            PmiDefinition::Dimension(value),
        );
        let Some(plane) = plane_transform(&stored.plane) else {
            notes.push(AlibreLossCode::HistoryDimensionAnnotationUnmapped.note(format!(
                "the plane of dimension #{record} is not a right-handed frame, so its placement is not stated"
            )));
            return Ok(vec![dimension]);
        };
        let [first, second, line] = stored.points;
        let mut shown = Presentation::new(None, Some(Placement::plane(plane)), vec![id]);
        shown.form = Some(PresentationForm::Dimension(PmiDimensionDisplay {
            number_format: None,
            negated: None,
            line_directions: None,
            anchors: vec![planar(first)?, planar(second)?],
            line_at: Some(planar(line)?),
        }));
        shown.text_style = stored.font.clone().map(|family| TextStyle {
            font_family: Some(family),
            ..TextStyle::new()
        });
        let presentation = PmiAnnotation::new(
            mint("dimension-presentation", record)?,
            Vec::new(),
            PmiDefinition::Presentation(shown),
        );
        Ok(vec![dimension, presentation])
    }
}

fn plane_transform(frame: &Frame) -> Option<Transform> {
    let row = |at: usize| [frame.x[at], frame.y[at], frame.z[at], frame.origin[at]];
    Transform::affine([row(0), row(1), row(2)]).filter(Transform::is_proper_rigid)
}

fn planar(value: Vec2) -> Result<FiniteVector<2>, CodecError> {
    FiniteVector::new(value).ok_or_else(|| invalid("a dimension point is not finite"))
}

fn parameter_uses(operation: &Operation, mut add: impl FnMut(usize, bool)) {
    match operation {
        Operation::OffsetPlane { offset, .. } => add(*offset, false),
        Operation::Extrude {
            end: End::Blind(at),
            ..
        } => add(*at, false),
        Operation::Revolve { angle, .. } => add(*angle, false),
        Operation::Fillet {
            radius, end_radius, ..
        } => {
            add(*radius, false);
            if let Some(at) = end_radius {
                add(*at, false);
            }
        }
        Operation::Chamfer {
            first,
            second,
            angle,
            ..
        } => {
            add(*first, false);
            for at in second.iter().chain(angle) {
                add(*at, false);
            }
        }
        Operation::Hole {
            diameter,
            head,
            end,
            ..
        } => {
            add(*diameter, true);
            if let Some((diameter, depth)) = head {
                add(*diameter, true);
                add(*depth, false);
            }
            if let End::Blind(at) = end {
                add(*at, false);
            }
        }
        _ => {}
    }
}

fn plane_value(frame: &Frame) -> Result<PlaneValue, CodecError> {
    Ok(PlaneValue {
        origin: point3(frame.origin)?,
        normal: unit3(frame.z)?,
        x_axis: unit3(frame.x)?,
    })
}

fn datum(element: DatumElement) -> FeatureOperation {
    FeatureOperation::Datum(Box::new(Datum::new(element)))
}

/// The feature fields that no record states, by how each was reached.
#[derive(Default)]
pub(crate) struct ProjectedFields {
    pub(crate) derived: Vec<(FeatureId, FieldName)>,
    pub(crate) inferred: Vec<(FeatureId, &'static str)>,
}

pub(crate) fn project(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    history: &History,
    autograph: Option<Autograph>,
    definition: &ProductDefinitionId,
    losses: &mut Vec<LossNote>,
) -> Result<ProjectedFields, CodecError> {
    let stored = StoredShapes::read(ctx, ir, history)?;
    let mut notes = history.losses.clone();
    notes.extend(stored.notes(history));
    for feature in &history.features {
        if let Operation::Hole { sketch, .. } = &feature.operation {
            let placed = matches!(
                &history.features[*sketch].operation,
                Operation::Sketch(hole_sketch)
                    if hole_sketch
                        .primitives
                        .iter()
                        .any(|primitive| matches!(primitive.curve, Curve::Point(_)))
            );
            if !placed {
                notes.push(AlibreLossCode::HistoryHolePositionUnresolved.note(format!(
                    "hole {} has a sketch with no point, so its positions are not read",
                    feature.name
                )));
            }
        }
    }
    let mut owners = BTreeMap::new();
    let mut diameters = std::collections::BTreeSet::new();
    for (index, feature) in history.features.iter().enumerate() {
        parameter_uses(&feature.operation, |at, diameter| {
            owners.entry(at).or_insert(index);
            if diameter {
                diameters.insert(at);
            }
        });
    }
    let mut projection = Projection {
        parameter_by_name: history
            .parameters
            .iter()
            .enumerate()
            .rev()
            .map(|(at, p)| (p.name.as_str(), at))
            .collect(),
        owners,
        diameters,
        history,
        features: Vec::new(),
        parameters: Vec::new(),
        sketches: BTreeMap::new(),
        scope: definition.clone(),
        selections: None,
        unread_sections: std::cell::Cell::new(0),
        stored,
        radii: BTreeMap::new(),
    };
    for feature in &history.features {
        projection.features.push(mint("feature", feature.record)?);
    }
    projection.selections =
        autograph.map(|autograph| Selections::new(ir, autograph, history, &projection.features));
    projection.radii = projection.variable_radii(ir)?;
    for (at, feature) in history.features.iter().enumerate() {
        match &feature.operation {
            Operation::Sketch(sketch) => {
                if let Support::Face(signature) = &sketch.support {
                    if projection.face_pick(signature, &sketch.frame, at).is_none() {
                        let split = projection
                            .selections
                            .as_ref()
                            .and_then(|selections| selections.split_into(signature));
                        notes.push(AlibreLossCode::HistoryFaceSelectionUnresolved.note(match split {
                            Some(pieces) => format!(
                                "sketch {} lies on the face that topology signature {signature} names, which was split into {pieces} faces of the body",
                                sketch.name
                            ),
                            None => format!(
                                "sketch {} lies on the face that topology signature {signature} names, which no single face of the body carries in the plane of the sketch",
                                sketch.name
                            ),
                        }));
                    }
                }
            }
            Operation::Fillet {
                edge_signatures, ..
            }
            | Operation::Chamfer {
                edge_signatures, ..
            } if projection
                .edge_picks(edge_signatures, at)
                .is_none_or(|(_, any_unread)| any_unread) =>
            {
                notes.push(AlibreLossCode::HistoryEdgeSelectionUnresolved.note(format!(
                    "state {} selects its edges by topology signature, which names no edge between two faces of the body",
                    feature.name
                )));
            }
            _ => {}
        }
    }
    let variable = history
        .features
        .iter()
        .enumerate()
        .filter(|(at, feature)| {
            matches!(
                &feature.operation,
                Operation::Fillet {
                    end_radius: Some(_),
                    edge_signatures,
                    ..
                } if projection.fillet_start(*at, edge_signatures).is_none()
            )
        })
        .map(|(_, feature)| feature.name.as_str())
        .collect::<Vec<_>>();
    if !variable.is_empty() {
        notes.push(AlibreLossCode::HistoryVariableFilletDirectionAssumed.note(format!(
            "variable fillet(s) {} take the radius at attribute 3 at the start of the edge chain, in the stored direction of the first picked edge, which neither a record nor the decoded blend checks",
            variable.join(", ")
        )));
    }
    let unproven = projection
        .radii
        .iter()
        .filter_map(|(at, shown)| {
            let reason = shown.as_ref().err()?;
            Some(format!("{} ({reason})", history.features[*at].name))
        })
        .collect::<Vec<_>>();
    if !unproven.is_empty() {
        notes.push(AlibreLossCode::HistoryVariableFilletLawUnproven.note(format!(
            "variable fillet(s) state a radius at each end and no law between them, because no record stores the law and the decoded blend proves none: {}",
            unproven.join(", ")
        )));
    }
    for parameter in &history.parameters {
        projection
            .parameters
            .push(mint("parameter", parameter.record)?);
    }
    for (at, feature) in history.features.iter().enumerate() {
        if let Operation::Sketch(sketch) = &feature.operation {
            projection
                .sketches
                .insert(at, mint("sketch", sketch.record)?);
        }
    }
    let record_count = cadmpeg_core::decode::u64_from_index(history.features.len())
        .checked_add(cadmpeg_core::decode::u64_from_index(
            history.parameters.len(),
        ))
        .and_then(|sum| sum.checked_add(2))
        .ok_or_else(|| invalid("Alibre design record count overflows"))?;
    ctx.charge_entities(record_count, "project Alibre design records")?;
    let mut features = Vec::new();
    let mut inferred = Vec::new();
    let mut sketches = Vec::new();
    let mut spatial_sketches = Vec::new();
    let mut spatial_entities = Vec::new();
    let mut sketch_entities = Vec::new();
    let mut sketch_constraints = Vec::new();
    let mut parameters = Vec::new();
    for (at, feature) in history.features.iter().enumerate() {
        if let Operation::SpatialSketch(sketch) = &feature.operation {
            let id = mint::<SpatialSketchId>("spatial-sketch", sketch.record)?;
            let source_name = NativeOption::text(sketch.name.as_str());
            spatial_sketches.push(SpatialSketch {
                native_options: BTreeMap::from([(
                    cadmpeg_ir::codec_name!("alibre:sketch-name"),
                    source_name,
                )]),
                ..SpatialSketch::new(
                    id.clone(),
                    projection.features[at].clone(),
                    SketchSolve::new(EvaluationStatus::Current),
                )
            });
            let spatial_count = cadmpeg_core::decode::u64_from_index(sketch.entities.len())
                .checked_add(1)
                .ok_or_else(|| invalid("Alibre spatial sketch record count overflows"))?;
            ctx.charge_entities(spatial_count, "project Alibre spatial sketch records")?;
            for (record, curve) in &sketch.entities {
                let curve = match curve {
                    crate::history::SpatialCurve::Point(at) => SpatialCurve::Point(point3(*at)?),
                    crate::history::SpatialCurve::Line { start, end } => {
                        let start = point3(*start)?;
                        match BoundedCurve::segment(start, point3(*end)?) {
                            Some(segment) => SpatialCurve::Bounded(segment),
                            None => {
                                notes.push(AlibreLossCode::HistorySpatialGeometryUnmapped.note(
                                    format!(
                                        "Alibre spatial sketch line #{record} has no length and is stated as a point"
                                    ),
                                ));
                                SpatialCurve::Point(start)
                            }
                        }
                    }
                };
                spatial_entities.push(SketchEntity::<Spatial>::new(
                    mint::<SpatialSketchEntityId>("spatial-sketch-entity", record)?,
                    id.clone(),
                    EntityDefinition::Free(curve),
                ));
            }
        }
        if let Operation::Sketch(sketch) = &feature.operation {
            let id = &projection.sketches[&at];
            sketches.push(projection.sketch(at, sketch, id, &projection.features[at])?);
            let (entities, constraints) = Projection::entities(sketch, id)?;
            let sketch_count = cadmpeg_core::decode::u64_from_index(entities.len())
                .checked_add(cadmpeg_core::decode::u64_from_index(constraints.len()))
                .ok_or_else(|| invalid("Alibre sketch record count overflows"))?;
            ctx.charge_entities(sketch_count, "project Alibre sketch records")?;
            sketch_entities.extend(entities);
            sketch_constraints.extend(constraints);
        }
        let no_body = features.iter().all(Feature::is_stateless);
        let operation = projection.operation(at, feature, no_body)?;
        // Only the order of the features says that one creates the body.
        if operation.boolean() == BooleanField::Stated(&Boolean::NewBody) {
            if let Some(field) = operation.boolean_field_path() {
                inferred.push((projection.features[at].clone(), field));
            }
        }
        features.push(Feature {
            name: Some(feature.name.clone()),
            ..Feature::new(
                projection.features[at].clone(),
                FeatureDefinition::new(operation),
            )
        });
    }
    let equations = equation::read(&history.parameters, &projection.parameters, &ir.tolerances)?;
    for ((at, parameter), equation) in history.parameters.iter().enumerate().zip(equations) {
        let expression = equation::expression(parameter, equation, &mut notes);
        parameters.push(projection.parameter(at, parameter, expression)?);
    }
    let rule = projection.sheet_metal_rule(definition, &mut notes)?;
    let mut dimensions = Vec::new();
    for (record, dimension) in &history.dimension_annotations {
        ctx.charge_entities(2, "project Alibre dimension records")?;
        dimensions.extend(projection.dimension_annotation(*record, dimension, &mut notes)?);
    }
    let timeline: ContainerId = mint("container", "timeline")?;
    let members = features
        .iter()
        .map(|feature| Member::Feature(feature.id.clone()))
        .collect::<Vec<_>>();
    let at = Position::after_members(&timeline, &members);
    let bodies = ir
        .model
        .product_definitions
        .iter()
        .filter(|candidate| candidate.id == *definition)
        .flat_map(|candidate| candidate.bodies.iter().cloned())
        .collect();
    if let Some(system) = history.display_units.system() {
        if let Some(product) = ir
            .model
            .product_definitions
            .iter_mut()
            .find(|p| p.id == *definition)
        {
            product.units = Some(system);
        }
    }
    if projection.unread_sections.get() > 0 {
        notes.push(AlibreLossCode::HistoryOperationUnmapped.note(format!(
            "{} loft section(s) named a state without a sketch and were kept as unread",
            projection.unread_sections.get()
        )));
    }
    losses.append(&mut notes);
    if let Some(kind) = history.document_kind() {
        if let Some(root) = ir
            .model
            .product_definitions
            .iter_mut()
            .find(|candidate| candidate.id == *definition)
        {
            root.kind.get_or_insert(kind);
        }
    }
    ir.design.spatial_sketches.extend(spatial_sketches);
    ir.design.spatial_sketch_entities.extend(spatial_entities);
    ir.design.sketches.extend(sketches);
    ir.design.sketch_entities.extend(sketch_entities);
    ir.design.sketch_constraints.extend(sketch_constraints);
    ir.design.parameters.extend(parameters);
    ir.design.sheet_metal_rules.extend(rule);
    losses.extend(
        cadmpeg_ir::design::ops::sheet_metal::refuse_k_factors_outside_sheet(
            &mut ir.design.sheet_metal_rules,
            &ir.design.parameters,
        )
        .into_iter()
        .map(|refused| AlibreLossCode::HistorySheetMetalSettingsUnmapped.note(refused)),
    );
    ir.design.features.extend(features);
    ir.model.pmi.extend(dimensions);
    if let Some(selections) = &projection.selections {
        let mut names = ir.design.names.entries().clone();
        names.extend(selections.entries());
        ir.design.names = NameTable::from(names);
    }
    ir.design.containers.push(Container::Ordered {
        name: None,
        id: timeline.clone(),
        kind: OrderedKind::Timeline,
        members,
        folders: Vec::new(),
        rollback: Some(Rollback::End),
        placement: None,
    });
    ir.design.scopes.push(DesignScope {
        roots: vec![timeline],
        current: vec![CurrentState {
            bodies,
            ..CurrentState::new(at, EvaluationStatus::Current)
        }],
        ..DesignScope::new(definition.clone())
    });
    ir.separate_unproduced_bodies();
    ir.design.features.sort_by(|a, b| a.id.cmp(&b.id));
    ir.design.sketches.sort_by(|a, b| a.id.cmp(&b.id));
    ir.design.sketch_entities.sort_by(|a, b| a.id.cmp(&b.id));
    ir.design.sketch_constraints.sort_by(|a, b| a.id.cmp(&b.id));
    ir.design.parameters.sort_by(|a, b| a.id.cmp(&b.id));
    let mut derived = projection.stored.derived(&projection.features);
    derived.extend(projection.derived_fields());
    Ok(ProjectedFields { derived, inferred })
}
