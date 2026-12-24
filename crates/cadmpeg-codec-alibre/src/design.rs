// SPDX-License-Identifier: Apache-2.0
//! Projection of the Alibre feature history into the design layer: one scope,
//! one ordered timeline, one feature for each state, sketches, and parameters.

use std::collections::{BTreeMap, BTreeSet};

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
use cadmpeg_ir::design::dimension::{ParameterRef, RefTarget};
use cadmpeg_ir::design::evaluation::{CurrentState, EvaluationStatus};
use cadmpeg_ir::design::expr::{Expression, MulOp, Neutral, Node};
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation};
use cadmpeg_ir::design::ids::{
    ContainerId, FeatureId, ParameterId, SheetMetalRuleId, SketchConstraintId, SketchEntityId,
    SketchId, SpatialSketchEntityId, SpatialSketchId,
};
use cadmpeg_ir::design::names::{CodecName, NameTable};
use cadmpeg_ir::design::ops::datum::{Datum, DatumElement};
use cadmpeg_ir::design::ops::dressup::{
    Along, BlendControls, Bore, Chamfer, ChamferSet, ChamferSize, Fillet, FilletSection, FilletSet,
    FilletSize, Hole, HoleHead, HolePositions, HoleShape, StationAt, Stations, ValueStation,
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
    LoftShape, LoftStyle, PathExtent, Revolve, ScalingLaw, Section, SectionForm, SpineLimits,
    Sweep, SweepControls, SweepOrientation, SweepSection, Twist,
};
use cadmpeg_ir::design::options::{
    BodyForm, Boolean, NativeOption, NativeOptions, SectionCondition, SolidOutput,
};
use cadmpeg_ir::design::parameter::{
    DesignParameter, DimensionDisplay, ParameterDefinition, ParameterOwner, ParameterValue,
};
use cadmpeg_ir::design::refs::{Member, Position};
use cadmpeg_ir::design::scope::DesignScope;
use cadmpeg_ir::design::selection::{
    Anchor, MemberOrder, Members, PickTarget, Picked, Picks, PrincipalEntity, Selection,
};
use cadmpeg_ir::design::units::{Quantity, Unit, UnitSymbol, ValueKind};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::eval::blend_rails::BlendRails;
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{
    Angle, FiniteReal, Fraction, Length, NonNegativeLength, NonNegativeReal, PositiveLength,
};
use cadmpeg_ir::units::{FinitePoint2, FinitePoint3, UnitVector3};

use cadmpeg_ir::geometry::analytic::LineCurve;
use cadmpeg_ir::geometry::InlineCurve;
use cadmpeg_ir::topology::IncreasingParameterInterval;

use crate::autograph::Autograph;
use crate::history::{
    parse_equation, Constraint, Curve, End, Feature as HistoryFeature, Frame, History, Operation,
    Parameter, ParameterKind, PointRole, Sketch as HistorySketch, SketchAxis, Support, Vec3,
};
use crate::loft_shape;
use crate::loss::AlibreLossCode;
use crate::part21::Value;
use crate::radius_law::{self, Radius, Stored};
use crate::selections::Selections;
use crate::stored_body::{faces_of, Unproven};
use crate::sweep_shape::{self, SweepShape};

fn invalid(what: &str) -> CodecError {
    CodecError::malformed(format_args!("STEP_DATA feature model: {what}"))
}

pub(crate) fn mint<I: TryFrom<String, Error = cadmpeg_ir::ids::IdentityError>>(
    kind: &str,
    record: impl std::fmt::Display,
) -> Result<I, CodecError> {
    I::try_from(format!("alibre:step:{kind}#{record}"))
        .map_err(|_| invalid("a generated identity is invalid"))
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

fn picked(target: PickTarget) -> Picked {
    Picked {
        target,
        context: None,
        native: None,
        domain: None,
        witness: None,
        resolved: None,
        resolution: None,
    }
}

fn named<O: MemberOrder>(targets: Vec<PickTarget>) -> Result<Selection<O>, CodecError> {
    picks_of(targets.into_iter().map(picked).collect(), Vec::new())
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
        at: Anchor::Input,
        picks: Picks::Unread,
        native,
    })
}

/// A selection of `picks`, with the source's own text of the selection.
fn picks_of<O: MemberOrder>(
    picks: Vec<Picked>,
    native: Vec<String>,
) -> Result<Selection<O>, CodecError> {
    let native = native_text(native)?;
    Ok(Selection {
        at: Anchor::Input,
        picks: Picks::Named(
            Members::new(picks).map_err(|_| invalid("a selection holds a repeated member"))?,
        ),
        native,
    })
}

fn signature_text(signature: &str) -> String {
    format!("alibre:topology-signature:{signature}")
}

/// The attributes of an operation record, as the text of one native option.
fn attribute_text(attributes: &[Value]) -> Result<NativeOption, CodecError> {
    Ok(NativeOption::Text(Dimension::Literal(
        NonBlankString::new(format!("{attributes:?}"))
            .ok_or_else(|| invalid("operation attributes are empty"))?,
    )))
}

/// What the stored faces show of the settings of each loft and sweep, by the
/// position of its feature, or why they show nothing.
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
                    let sketch = |section: usize| match &history.features[section].operation {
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

    /// One note for each loft and sweep, whose attributes no record explains.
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

    /// The fields that only the stored faces state.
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

/// The proof, or the reason why there is none. A refusal of the decode session
/// ends the decode.
fn settled<T>(proof: Result<T, Unproven>) -> Result<Result<T, &'static str>, CodecError> {
    match proof {
        Ok(shape) => Ok(Ok(shape)),
        Err(Unproven::Reason(reason)) => Ok(Err(reason)),
        Err(Unproven::Limit(limit)) => Err(CodecError::ResourceLimit(limit)),
    }
}

/// The condition that the side faces prove at a section. A normal end keeps
/// its weight open: no record is known to state it.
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
    annotations: BTreeMap<usize, Vec<&'a crate::history::DimensionAnnotation>>,
    history: &'a History,
    features: Vec<FeatureId>,
    parameters: Vec<ParameterId>,
    sketches: BTreeMap<usize, SketchId>,
    scope: ProductDefinitionId,
    /// The faces that the topology signatures select, where the part stores
    /// them.
    selections: Option<Selections>,
    stored: StoredShapes,
    /// What the blend of each variable fillet proves, or why it proves
    /// nothing, by the position of the fillet.
    radii: BTreeMap<usize, Result<Radius, &'static str>>,
}

impl Projection<'_> {
    /// A loft joins its sections in list order. Its attributes after the
    /// section list stay native, and the stored faces state what they prove.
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
                    connectors: Vec::new(),
                });
            }
            if !shape.straight {
                style = Some(LoftStyle::Native(native("alibre:not-straight")?));
            }
        }
        Ok(Loft {
            start: None,
            sections: sections
                .iter()
                .enumerate()
                .map(|(index, sketch)| {
                    Ok(Section {
                        form: SectionForm::Profile(self.sketch_pick(*sketch)?),
                        flip: None,
                        seam: None,
                        condition: shape
                            .and_then(|shape| shape.ends.get(index))
                            .and_then(|end| section_condition(*end)),
                        trim_support: None,
                        spine_point: None,
                    })
                })
                .collect::<Result<Vec<_>, CodecError>>()?,
            end: None,
            cross: Vec::new(),
            spine: None,
            guides: Vec::new(),
            correspondence,
            shape: LoftShape {
                style,
                max_degree: None,
                rebuild: None,
                ruled: shape.map(|shape| Dimension::Literal(shape.straight)),
                closed: None,
                relimit: None,
                merge_tangent_faces: None,
                smoothing: None,
                section_law: None,
            },
            output,
            native_options,
            source_settings: BTreeMap::new(),
        })
    }

    /// The controls of the sweep at `at` that the stored faces prove: how the
    /// section moves, the part of the path, and the sharp corners.
    fn sweep_controls(
        &self,
        at: usize,
    ) -> Result<(SweepControls, Option<PathExtent>, Option<CornerTransition>), CodecError> {
        let Some(Ok(shape)) = self.stored.sweeps.get(&at) else {
            let open = SweepControls {
                orientation: None,
                twist: None,
                scaling: None,
            };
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
            },
            Some(PathExtent {
                along: Some(Dimension::Literal(whole)),
                against: None,
            }),
            (shape.corners > 0).then_some(CornerTransition::Mitre),
        ))
    }

    fn dimension<T>(&self, parameter: usize) -> Dimension<T> {
        Dimension::Parameter(self.parameters[parameter].clone())
    }

    /// The face that `signature` selects for a sketch with `frame`.
    fn face_pick(&self, signature: &str, frame: &Frame) -> Option<Picked> {
        self.selections
            .as_ref()
            .and_then(|selections| selections.face(signature, Some(frame)))
    }

    /// The edges of every signature of a fillet, where each one resolves.
    fn edge_picks(&self, signatures: &[String]) -> Option<Vec<Picked>> {
        let selections = self.selections.as_ref()?;
        let picks = signatures
            .iter()
            .map(|signature| selections.edge(signature))
            .collect::<Option<Vec<_>>>()?;
        (!picks.is_empty()).then_some(picks)
    }

    /// The start of the variable fillet at `at` with the edges `signatures`:
    /// the end that its blend shows to have the first radius, or the end that
    /// the records give.
    fn fillet_start(&self, at: usize, signatures: &[String]) -> Option<Picked> {
        self.shown_start(at)
            .cloned()
            .or_else(|| self.recorded_start(signatures))
    }

    /// The radius that the blend of the variable fillet at `at` proves.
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

    /// What the blend of each variable fillet proves in `ir`.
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

    /// The fields of the variable fillets that the geometry proves and no
    /// record states.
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

    /// The selection of the face `signature` for a sketch with `frame`: the
    /// face of the body where it resolves, else the signature as text.
    fn face_selection<O: MemberOrder>(
        &self,
        signature: &str,
        frame: &Frame,
    ) -> Result<Selection<O>, CodecError> {
        let native = vec![signature_text(signature)];
        match self.face_pick(signature, frame) {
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
            reversed: None,
        }
    }

    fn sketch(
        &self,
        sketch: &HistorySketch,
        id: &SketchId,
        owner: &FeatureId,
    ) -> Result<Sketch, CodecError> {
        let reference = match &sketch.support {
            Support::Plane(feature) => self.datum_pick(*feature)?,
            Support::Face(signature) => self.face_selection(signature, &sketch.frame)?,
        };
        Ok(Sketch {
            loops: Vec::new(),
            id: id.clone(),
            owner: owner.clone(),
            name: None,
            plane: SketchPlane::Placed(Box::new(Construction::<kinds::Frame> {
                inputs: vec![Self::input(Relation::Coincident, reference, None)],
                resolved: Some(frame_value(&sketch.frame)?),
                ..Construction::default()
            })),
            origin: None,
            solve: SketchSolve {
                state: None,
                status: EvaluationStatus::Current,
            },
            native_options: BTreeMap::new(),
            source_settings: BTreeMap::new(),
            native_ref: None,
        })
    }

    fn entities(sketch: &HistorySketch, id: &SketchId) -> Result<SketchRecords, CodecError> {
        let entity = |record: u32, definition, roles| -> Result<SketchEntity<Planar>, CodecError> {
            Ok(SketchEntity {
                id: mint::<SketchEntityId>("sketch-entity", record)?,
                sketch: id.clone(),
                definition,
                roles,
                construction: None,
                centerline: None,
                native: None,
                native_options: BTreeMap::new(),
                source_settings: BTreeMap::new(),
                native_ref: None,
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
                    let angle = |at: [f64; 2]| {
                        Angle::new((at[1] - center[1]).portable_atan2(at[0] - center[0]))
                            .ok_or_else(|| invalid("an arc angle is not finite"))
                    };
                    PlanarCurve::Arc {
                        center: point2(center)?,
                        radius: PositiveLength::new(radius)
                            .ok_or_else(|| invalid("an arc radius is not positive"))?,
                        start: angle(start)?,
                        end: angle(end)?,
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
            constraints.push(SketchConstraint {
                id: mint::<SketchConstraintId>("sketch-constraint", record)?,
                sketch: id.clone(),
                relation,
                name: None,
                active: None,
                native_options: BTreeMap::new(),
                source_settings: BTreeMap::new(),
                native_ref: None,
            });
        }
        Ok((entities, constraints))
    }

    fn operation(
        &self,
        at: usize,
        feature: &HistoryFeature,
    ) -> Result<FeatureOperation, CodecError> {
        // A state that does not read may have made a body, so only a feature
        // whose earlier states all read can be a new body.
        let all_read = self.history.first_unread.is_none_or(|first| first > at);
        let new_body = all_read && initial_solid(&self.history.features[..at]);
        let output = || SolidOutput {
            body: self
                .history
                .solid_outputs
                .contains(&feature.record)
                .then_some(BodyForm::Solid),
            boolean: new_body.then_some(Boolean::NewBody),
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
                profile: self.sketch_pick(*sketch)?,
                loops: None,
                direction: Some(ExtrudeDirection::ProfileNormal {
                    reversed: Some(Dimension::Literal(*reversed)),
                }),
                origin: Some(ExtrudeOrigin::ProfilePlane),
                span: Some(Span::one_side(self.limit(*end))),
                draft: None,
                fit: None,
                outside: None,
                sheet_cut: None,
                output: if cut.is_some() {
                    solid_output(*cut)
                } else {
                    output()
                },
                native_options: BTreeMap::new(),
                source_settings: BTreeMap::new(),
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
                    profile: self.sketch_pick(*sketch)?,
                    loops: None,
                    axis: Some(Construction::<kinds::Axis> {
                        inputs,
                        resolved: Some(AxisValue {
                            origin: point3(*axis_origin)?,
                            direction: unit3(*axis_direction)?,
                        }),
                        ..Construction::default()
                    }),
                    span: Some(Span::one_side(Limit::Amount(self.dimension(*angle)))),
                    fit: None,
                    output: output(),
                    native_options: BTreeMap::new(),
                    source_settings: BTreeMap::new(),
                }))
            }
            Operation::Fillet {
                radius,
                end_radius,
                edge_signatures,
            } => FeatureOperation::Fillet(Box::new(Fillet {
                sets: vec![FilletSet::Edges {
                    edges: {
                        let native = edge_signatures
                            .iter()
                            .map(|text| signature_text(text))
                            .collect();
                        match self.edge_picks(edge_signatures) {
                            Some(picks) => picks_of(picks, native)?,
                            None => unread(native)?,
                        }
                    },
                    section: FilletSection {
                        size: Some(match end_radius {
                            None => FilletSize::Radius(self.dimension(*radius)),
                            Some(end) => FilletSize::Variable(Stations {
                                points: [(0.0, *radius), (1.0, *end)]
                                    .into_iter()
                                    .map(|(at, parameter)| {
                                        Ok(ValueStation {
                                            at: StationAt::Parameter {
                                                along: Along::Chain {},
                                                fraction: Some(Dimension::Literal(
                                                    Fraction::new(at).ok_or_else(|| {
                                                        invalid("a station lies outside the chain")
                                                    })?,
                                                )),
                                            },
                                            value: Some(self.dimension(parameter)),
                                        })
                                    })
                                    .collect::<Result<_, CodecError>>()?,
                                law: self.proven(at).map(|radius| radius.law.clone()),
                                chain_start: self
                                    .fillet_start(at, edge_signatures)
                                    .map(|pick| picks_of(vec![pick], Vec::new()))
                                    .transpose()?,
                            }),
                        }),
                        profile: None,
                        weight: None,
                    },
                    spine: None,
                    hold: [None, None],
                }],
                controls: BlendControls {
                    corner_style: None,
                    corners: Vec::new(),
                    limits: Vec::new(),
                    keep: None,
                    transitions: Vec::new(),
                    overflow: None,
                    keep_features: None,
                    round_corners: None,
                },
                native_options: BTreeMap::new(),
                source_settings: BTreeMap::new(),
            })),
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
                let edges = match self.edge_picks(edge_signatures) {
                    Some(picks) => picks_of(picks, native)?,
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
                        edges,
                        size: Some(size),
                        reference: None,
                        flip: None,
                        measure: None,
                    }],
                    controls: BlendControls {
                        corner_style: None,
                        corners: Vec::new(),
                        limits: Vec::new(),
                        keep: None,
                        transitions: Vec::new(),
                        overflow: None,
                        keep_features: None,
                        round_corners: None,
                    },
                    native_options: BTreeMap::from([(
                        cadmpeg_ir::codec_name!("alibre:step-data-attributes"),
                        attribute_text(attributes)?,
                    )]),
                    source_settings: BTreeMap::new(),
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
                        Some(self.face_selection(signature, &hole_sketch.frame)?)
                    }
                    Support::Plane(_) => None,
                };
                FeatureOperation::Hole(Box::new(Hole {
                    positions: HolePositions::Points {
                        points,
                        centers: None,
                    },
                    start,
                    direction: None,
                    shape: HoleShape::Bore(Bore {
                        diameter: Some(self.dimension(*diameter)),
                        head: head.map(|(diameter, depth)| HoleHead::Counterbore {
                            diameter: Some(self.dimension(diameter)),
                            depth: Some(self.dimension(depth)),
                        }),
                        taper: None,
                        bottom: None,
                        near_chamfer: None,
                        neck_chamfer: None,
                        far_chamfer: None,
                    }),
                    extent: Some(self.limit(*end)),
                    standard: None,
                    thread: None,
                    targets: Some(cadmpeg_ir::design::options::Targets::unread(
                        cadmpeg_ir::design::selection::Anchor::Input,
                    )),
                    series: Vec::new(),
                    native_options: BTreeMap::new(),
                    source_settings: BTreeMap::new(),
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
                    section: SweepSection::Profile(self.sketch_pick(*profile)?),
                    path: named(
                        path.iter()
                            .map(|sketch| match &self.history.features[*sketch].operation {
                                Operation::SpatialSketch(spatial) => spatial
                                    .entities
                                    .iter()
                                    .filter(|(_, curve)| {
                                        matches!(curve, crate::history::SpatialCurve::Line { .. })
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
                                        invalid("an operation names a state that holds no sketch")
                                    }),
                            })
                            .collect::<Result<Vec<_>, CodecError>>()?
                            .into_iter()
                            .flatten()
                            .collect(),
                    )?,
                    controls,
                    guides: Vec::new(),
                    extent,
                    placement: None,
                    limits: SpineLimits {
                        start: None,
                        end: None,
                    },
                    transition,
                    output: output(),
                    native_options,
                    source_settings: BTreeMap::new(),
                }))
            }
            Operation::Unmapped(name) => FeatureOperation::Native {
                kind: CodecName::new(&cadmpeg_ir::codec_id!("alibre"), &name.to_ascii_lowercase())
                    .ok_or_else(|| invalid("an operation record has no name"))?,
                marker: None,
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

    /// The index of the parameter with this name.
    fn parameter_named(&self, name: &str) -> Option<usize> {
        self.parameter_by_name.get(name).copied()
    }

    /// The expression of a parameter that states an equation of another
    /// parameter of its own kind, or `None` where it states none or states one
    /// the decoder does not translate.
    fn equation(&self, at: usize, parameter: &Parameter) -> Option<Expression> {
        let equation = parse_equation(parameter.equation.as_deref()?)?;
        let target = self.parameter_named(&equation.name)?;
        let own = std::mem::discriminant(&parameter.kind);
        let translated = matches!(parameter.kind, ParameterKind::Length | ParameterKind::Real)
            && target != at
            && std::mem::discriminant(&self.history.parameters[target].kind) == own;
        if !translated {
            return None;
        }
        let reference = Node::Reference(ParameterRef {
            target: RefTarget::Parameter(self.parameters[target].clone()),
            through: None,
        });
        let node = match equation.scale {
            None => reference,
            Some((divides, factor)) => Node::Product {
                first: Box::new(reference),
                rest: vec![(
                    if divides {
                        MulOp::Divide
                    } else {
                        MulOp::Multiply
                    },
                    Node::Number {
                        value: NonNegativeReal::new(factor)?,
                        unit: Unit(Vec::new()),
                    },
                )],
            },
        };
        Some(Expression::Neutral(Neutral(node)))
    }

    /// The parameter with this name, where its kind satisfies `kind`. A
    /// parameter of another kind is named in `unread`.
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

    /// A length that binds the parameter with this name. A parameter that is
    /// no length, or whose value `admits` refuses, is named in `unread`.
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

    /// The sheet-metal rule of the root definition, where `STEP_DATA` declares
    /// the `AD_Thickness` parameter of a sheet-metal part.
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
            shape: None,
            width,
            width_ratio: None,
            depth,
        });
        Ok(Some(SheetMetalRule {
            id: mint::<SheetMetalRuleId>(
                "sheet-metal-rule",
                self.history.parameters[thickness_at].record,
            )?,
            scope: definition.clone(),
            name: None,
            thickness,
            bend: BendSpec {
                radius,
                radius_side: None,
                relief,
            },
            allowance,
            native_options,
            source_settings: NativeOptions::new(),
            native_ref: None,
        }))
    }

    fn parameter(
        &self,
        at: usize,
        parameter: &Parameter,
        equation: Option<Expression>,
    ) -> Result<DesignParameter, CodecError> {
        let (kind, symbol) = match parameter.kind {
            ParameterKind::Length => (ValueKind::Quantity(Quantity::LENGTH), Some(UnitSymbol::Mm)),
            ParameterKind::Angle => (ValueKind::Quantity(Quantity::ANGLE), Some(UnitSymbol::Rad)),
            ParameterKind::Real => (ValueKind::Quantity(Quantity::REAL), None),
            ParameterKind::Integer(_) => (ValueKind::Integer, None),
        };
        let unit = symbol.map(Unit::from);
        let value = FiniteReal::new(parameter.value)
            .ok_or_else(|| invalid("a parameter value is not finite"))?;
        let definition = match equation {
            Some(expression) => expression,
            None => Node::stored(parameter.value, unit.clone().unwrap_or_default())
                .map(|literal| Expression::Neutral(Neutral(literal)))
                .ok_or_else(|| invalid("a parameter value is not finite"))?,
        };
        let owner = self
            .owners
            .get(&at)
            .map(|&feature| ParameterOwner::Feature(self.features[feature].clone()));
        let diameter = self.diameters.contains(&at);
        let mut source_settings = NativeOptions::new();
        if let Some(guid) = parameter.guid.as_deref().and_then(NonBlankString::new) {
            source_settings.insert(
                cadmpeg_ir::codec_name!("alibre:guid"),
                NativeOption::Text(Dimension::Literal(guid)),
            );
        }
        let annotations = self
            .annotations
            .get(&at)
            .into_iter()
            .flatten()
            .map(|annotation| {
                let mut values = vec![NativeOption::Frame(frame_value(&annotation.plane)?)];
                for point in annotation.points {
                    values.push(NativeOption::Point(point3([point[0], point[1], 0.0])?));
                }
                Ok(NativeOption::List(values))
            })
            .collect::<Result<Vec<_>, CodecError>>()?;
        let mut native_options = NativeOptions::new();
        if !annotations.is_empty() {
            native_options.insert(
                cadmpeg_ir::codec_name!("alibre:dimension-placements"),
                NativeOption::List(annotations),
            );
        }
        Ok(DesignParameter {
            id: self.parameters[at].clone(),
            scope: self.scope.clone(),
            owner,
            position: None,
            name: NonBlankString::new(parameter.name.clone()),
            kind: Some(kind),
            unit,
            definition: ParameterDefinition::Expression(definition),
            value: Some(match parameter.kind {
                ParameterKind::Integer(number) => ParameterValue::Integer(number),
                _ => ParameterValue::Number(value),
            }),
            display: diameter.then_some(DimensionDisplay::Diameter),
            tolerance: None,
            decimals: None,
            comment: None,
            native_options,
            source_settings,
            native_ref: None,
        })
    }
}

fn initial_solid(features: &[HistoryFeature]) -> bool {
    features.iter().all(|feature| {
        matches!(
            feature.operation,
            Operation::Origin(_)
                | Operation::Axis { .. }
                | Operation::Plane { .. }
                | Operation::OffsetPlane { .. }
                | Operation::Sketch(_)
                | Operation::SpatialSketch(_)
        )
    })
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
    FeatureOperation::Datum(Box::new(Datum {
        element,
        link: None,
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    }))
}

/// States the design scope of the root definition: its timeline in state
/// order, its features, its sketches, and its parameters. The result names the
/// fields of the features that the geometry proves and no record states.
pub(crate) fn project(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    history: &History,
    autograph: Option<Autograph>,
    definition: &ProductDefinitionId,
    losses: &mut Vec<LossNote>,
) -> Result<Vec<(FeatureId, FieldName)>, CodecError> {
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
    notes.push(AlibreLossCode::HistoryPresentationUnmapped.note(
        if history.length_unit.is_some() {
            "document profile pairs other than subType and the primary length unit, measurement format controls, font, hatch, configuration, and version records are not mapped"
        } else {
            "document profile pairs other than subType, measurement format, font, hatch, configuration, and version records are not mapped"
        },
    ));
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
    let mut annotations = BTreeMap::new();
    for annotation in &history.dimension_annotations {
        annotations
            .entry(annotation.parameter)
            .or_insert_with(Vec::new)
            .push(annotation);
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
        annotations,
        history,
        features: Vec::new(),
        parameters: Vec::new(),
        sketches: BTreeMap::new(),
        scope: definition.clone(),
        selections: None,
        stored,
        radii: BTreeMap::new(),
    };
    for feature in &history.features {
        projection.features.push(mint("feature", feature.record)?);
    }
    projection.selections =
        autograph.map(|autograph| Selections::new(ir, autograph, history, &projection.features));
    projection.radii = projection.variable_radii(ir)?;
    for feature in &history.features {
        match &feature.operation {
            Operation::Sketch(sketch) => {
                if let Support::Face(signature) = &sketch.support {
                    if projection.face_pick(signature, &sketch.frame).is_none() {
                        let split = projection
                            .selections
                            .as_ref()
                            .and_then(|selections| selections.split_into(signature));
                        notes.push(AlibreLossCode::HistoryFaceSelectionUnresolved.note(match split {
                            Some(pieces) => format!(
                                "sketch {} lies on the face that topology signature {signature} names, which a later feature split into {pieces} faces of the body",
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
            } if projection.edge_picks(edge_signatures).is_none() => {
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
    ctx.charge_entities(
        cadmpeg_core::decode::u64_from_index(history.features.len() + history.parameters.len() + 2),
        "project Alibre design records",
    )?;
    let mut features = Vec::new();
    let mut sketches = Vec::new();
    let mut spatial_sketches = Vec::new();
    let mut spatial_entities = Vec::new();
    let mut sketch_entities = Vec::new();
    let mut sketch_constraints = Vec::new();
    let mut parameters = Vec::new();
    for (at, feature) in history.features.iter().enumerate() {
        if let Operation::SpatialSketch(sketch) = &feature.operation {
            let id = mint::<SpatialSketchId>("spatial-sketch", sketch.record)?;
            let source_name = match NonBlankString::new(sketch.name.clone()) {
                Some(name) => NativeOption::Text(Dimension::Literal(name)),
                None => NativeOption::Blank(
                    cadmpeg_ir::design::options::BlankText::new(sketch.name.clone())
                        .ok_or_else(|| invalid("a spatial sketch name has invalid text"))?,
                ),
            };
            spatial_sketches.push(SpatialSketch {
                id: id.clone(),
                owner: projection.features[at].clone(),
                name: None,
                solve: SketchSolve {
                    state: None,
                    status: EvaluationStatus::Current,
                },
                native_options: BTreeMap::from([(
                    cadmpeg_ir::codec_name!("alibre:sketch-name"),
                    source_name,
                )]),
                source_settings: BTreeMap::new(),
                native_ref: None,
            });
            ctx.charge_entities(
                cadmpeg_core::decode::u64_from_index(sketch.entities.len() + 1),
                "project Alibre spatial sketch records",
            )?;
            for (record, curve) in &sketch.entities {
                let curve = match curve {
                    crate::history::SpatialCurve::Point(at) => SpatialCurve::Point(point3(*at)?),
                    crate::history::SpatialCurve::Line { start, end } => {
                        let along =
                            Vector3::new(end[0] - start[0], end[1] - start[1], end[2] - start[2]);
                        let range = IncreasingParameterInterval::new([0.0, along.norm()])
                            .ok_or_else(|| invalid("a spatial sketch line has no length"))?;
                        SpatialCurve::Bounded(BoundedCurve {
                            carrier: InlineCurve::Line(LineCurve::new(
                                point3(*start)?,
                                unit3([along.x, along.y, along.z])?,
                            )),
                            range: Some(range),
                        })
                    }
                };
                spatial_entities.push(SketchEntity::<Spatial> {
                    id: mint::<SpatialSketchEntityId>("spatial-sketch-entity", record)?,
                    sketch: id.clone(),
                    definition: EntityDefinition::Free(curve),
                    roles: Vec::new(),
                    construction: None,
                    centerline: None,
                    native: None,
                    native_options: BTreeMap::new(),
                    source_settings: BTreeMap::new(),
                    native_ref: None,
                });
            }
        }
        if let Operation::Sketch(sketch) = &feature.operation {
            let id = &projection.sketches[&at];
            sketches.push(projection.sketch(sketch, id, &projection.features[at])?);
            let (entities, constraints) = Projection::entities(sketch, id)?;
            ctx.charge_entities(
                cadmpeg_core::decode::u64_from_index(entities.len() + constraints.len()),
                "project Alibre sketch records",
            )?;
            sketch_entities.extend(entities);
            sketch_constraints.extend(constraints);
        }
        features.push(Feature {
            unstated: None,
            id: projection.features[at].clone(),
            name: Some(feature.name.clone()),
            suppressed: None,
            definition: FeatureDefinition {
                operation: projection.operation(at, feature)?,
                refine: None,
                fuzzy_tolerance: None,
                assembly: None,
            },
            placement: None,
            component: None,
            driven_by: None,
            native_ref: None,
        });
    }
    for (at, parameter) in history.parameters.iter().enumerate() {
        let translated = projection.equation(at, parameter);
        let unmapped = translated.is_none();
        parameters.push(projection.parameter(at, parameter, translated)?);
        if let Some(equation) = &parameter.equation {
            if unmapped {
                notes.push(AlibreLossCode::HistoryParameterEquationUnmapped.note(format!(
                    "parameter {} states the equation {equation:?}, which is not translated; the parameter keeps its value",
                    parameter.name
                )));
            }
        }
    }
    let rule = projection.sheet_metal_rule(definition, &mut notes)?;
    let timeline: ContainerId = mint("container", "timeline")?;
    let members = features
        .iter()
        .map(|feature| Member::Feature(feature.id.clone()))
        .collect::<Vec<_>>();
    let at = members.last().map_or_else(
        || Position::Start(timeline.clone()),
        |last| Position::After(last.clone()),
    );
    let bodies = ir
        .model
        .product_definitions
        .iter()
        .filter(|candidate| candidate.id == *definition)
        .flat_map(|candidate| candidate.bodies.iter().cloned())
        .collect();
    if let Some(length) = history.length_unit {
        if let Some(product) = ir
            .model
            .product_definitions
            .iter_mut()
            .find(|p| p.id == *definition)
        {
            product.units = Some(cadmpeg_ir::design::units::UnitSystem {
                length,
                angle: None,
                mass: None,
                time: None,
            });
        }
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
    ir.design.features.extend(features);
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
        definition: definition.clone(),
        roots: vec![timeline],
        active_configuration: None,
        active_arrangements: BTreeSet::new(),
        occurrences: BTreeMap::new(),
        current: vec![CurrentState {
            at,
            bodies,
            poses: BTreeMap::new(),
            status: EvaluationStatus::Current,
            native_ref: None,
        }],
        unproduced: BTreeSet::default(),
        unstated: None,
    });
    ir.design.features.sort_by(|a, b| a.id.cmp(&b.id));
    ir.design.sketches.sort_by(|a, b| a.id.cmp(&b.id));
    ir.design.sketch_entities.sort_by(|a, b| a.id.cmp(&b.id));
    ir.design.sketch_constraints.sort_by(|a, b| a.id.cmp(&b.id));
    ir.design.parameters.sort_by(|a, b| a.id.cmp(&b.id));
    let mut derived = projection.stored.derived(&projection.features);
    derived.extend(projection.derived_fields());
    Ok(derived)
}
