// SPDX-License-Identifier: Apache-2.0
//! The features of a part as a design of the document.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::CodecError;
use cadmpeg_ir::design::construction::{Construction, FrameValue};
use cadmpeg_ir::design::container::{Container, OrderedKind, Rollback};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::evaluation::{CurrentState, EvaluationStatus};
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation};
use cadmpeg_ir::design::ids::{ContainerId, FeatureId, SketchEntityId, SketchId};
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::sketch::{
    EntityDefinition, PlanarCurve, Sketch, SketchEntity, SketchPlane, SketchSolve,
};
use cadmpeg_ir::design::ops::swept::{Extrude, ExtrudeDirection};
use cadmpeg_ir::design::options::{BodyForm, Boolean, BooleanOp, SolidOutput};
use cadmpeg_ir::design::refs::{Member, Position};
use cadmpeg_ir::design::scope::DesignScope;
use cadmpeg_ir::design::selection::{Anchor, Members, PickTarget, Picked, Picks, Selection};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{BodyId, IdentityKey, ProductDefinitionId};
use cadmpeg_ir::math::array::scale;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::{Angle, Length, PositiveLength};
use cadmpeg_ir::units::{FinitePoint2, FinitePoint3, UnitVector3};

use super::outline::{far, Segment};
use super::{layers, Frame, Part, Sweep};

fn refused(message: impl std::fmt::Display) -> CodecError {
    CodecError::InvalidInput(format!("a recognized feature is not valid: {message}"))
}

macro_rules! record {
    ($type:ident, $kind:literal, $key:expr) => {
        $type::compose(
            &cadmpeg_ir::identity_namespace!("mesh", "design", $kind),
            $key,
        )
    };
}

fn point(p: [f64; 2]) -> Result<FinitePoint2, CodecError> {
    FinitePoint2::new(Point2::new(p[0], p[1])).ok_or_else(|| refused("a sketch point"))
}

fn curve(segment: &Segment) -> Result<PlanarCurve, CodecError> {
    let Some((center, sweep)) = segment.arc else {
        return Ok(PlanarCurve::Line {
            start: point(segment.from)?,
            end: point(segment.to)?,
        });
    };
    let radius =
        PositiveLength::new(far(center, segment.from)).ok_or_else(|| refused("a radius"))?;
    if segment.is_circle() {
        return Ok(PlanarCurve::Circle {
            center: point(center)?,
            radius,
        });
    }
    let segment = if sweep < 0.0 {
        segment.reversed()
    } else {
        *segment
    };
    let start = (segment.from[1] - center[1]).atan2(segment.from[0] - center[0]);
    let angle = |value: f64| Angle::new(value).ok_or_else(|| refused("an angle"));
    Ok(PlanarCurve::Arc {
        center: point(center)?,
        radius,
        start: angle(start)?,
        end: angle(start + sweep.abs())?,
    })
}

fn placed(frame: &Frame, level: f64) -> Result<FrameValue, CodecError> {
    let unit = |v: [f64; 3]| {
        UnitVector3::new(Vector3::new(v[0], v[1], v[2])).ok_or_else(|| refused("a direction"))
    };
    let [x, y, z] = scale(frame.z, level);
    Ok(FrameValue {
        origin: FinitePoint3::new(Point3::new(x, y, z)).ok_or_else(|| refused("an origin"))?,
        x_axis: unit(frame.x)?,
        y_axis: unit(frame.y)?,
        z_axis: unit(frame.z)?,
    })
}

struct Writer<'a> {
    ir: &'a mut CadIr,
    sketches: usize,
    pads: usize,
    pockets: usize,
}

impl Writer<'_> {
    fn sketch(
        &mut self,
        frame: &Frame,
        sweep: &Sweep,
    ) -> Result<(SketchId, FeatureId), CodecError> {
        let at = self.sketches;
        self.sketches += 1;
        let id = record!(SketchId, "sketch", at);
        let owner = record!(
            FeatureId,
            "feature",
            cadmpeg_ir::identity_key!("sketch").colon(at)
        );
        let name = format!("Sketch{}", at + 1);
        self.ir.design.sketches.push(Sketch {
            name: Some(name.clone()),
            ..Sketch::new(
                id.clone(),
                owner.clone(),
                SketchPlane::Placed(Box::new(Construction::new(
                    Vec::new(),
                    Some(placed(frame, sweep.level)?),
                ))),
                SketchSolve::new(EvaluationStatus::Current),
            )
        });
        for (index, segment) in sweep.outlines.iter().flatten().enumerate() {
            self.ir.design.sketch_entities.push(SketchEntity::new(
                record!(
                    SketchEntityId,
                    "sketch-entity",
                    IdentityKey::from(at).colon(index)
                ),
                id.clone(),
                EntityDefinition::Free(curve(segment)?),
            ));
        }
        self.ir.design.features.push(Feature {
            name: Some(name),
            ..Feature::new(
                owner.clone(),
                FeatureDefinition::new(FeatureOperation::Sketch(id.clone())),
            )
        });
        Ok((id, owner))
    }

    fn sweep(&mut self, frame: &Frame, sweep: &Sweep) -> Result<[FeatureId; 2], CodecError> {
        let at = self.sketches;
        let (sketch, sketch_feature) = self.sketch(frame, sweep)?;
        let (count, label) = if sweep.cut {
            (&mut self.pockets, "Pocket")
        } else {
            (&mut self.pads, "Pad")
        };
        *count += 1;
        let name = format!("{label}{count}");
        let length = Length::new(sweep.length.abs()).ok_or_else(|| refused("a length"))?;
        let picks = Members::new(vec![Picked::new(PickTarget::Sketch(sketch))])
            .map_err(|_| refused("a profile"))?;
        let boolean = if sweep.cut {
            Boolean::Apply {
                op: BooleanOp::Cut,
                targets: None,
            }
        } else {
            Boolean::NewBody
        };
        let extrude = Extrude {
            direction: Some(ExtrudeDirection::ProfileNormal {
                reversed: Some(Dimension::Literal(sweep.length < 0.0)),
            }),
            span: Some(Span::Between {
                start: Box::new(Limit::AtOrigin),
                end: Box::new(Limit::Amount(Dimension::Literal(length))),
            }),
            ..Extrude::new(
                Selection::new(Anchor::Input, Picks::Named(picks)),
                SolidOutput {
                    body: Some(BodyForm::Solid),
                    boolean: Some(boolean),
                    ..SolidOutput::new()
                },
            )
        };
        let id = record!(
            FeatureId,
            "feature",
            cadmpeg_ir::identity_key!("sweep").colon(at)
        );
        self.ir.design.features.push(Feature {
            name: Some(name),
            ..Feature::new(
                id.clone(),
                FeatureDefinition::new(FeatureOperation::Extrude(Box::new(extrude))),
            )
        });
        Ok([sketch_feature, id])
    }

    fn body(&mut self, at: usize, part: &Part) -> Result<(ContainerId, FeatureId), CodecError> {
        let mut members = Vec::new();
        let mut last = None;
        for sweep in &part.sweeps {
            let [sketch, feature] = self.sweep(&part.frame, sweep)?;
            members.extend([Member::Feature(sketch), Member::Feature(feature.clone())]);
            last = Some(feature);
        }
        let id = ContainerId::mint(format!("mesh:design:container#{at}")).map_err(refused)?;
        self.ir.design.containers.push(Container::Ordered {
            name: None,
            id: id.clone(),
            kind: OrderedKind::Body,
            members,
            folders: Vec::new(),
            rollback: Some(Rollback::End),
            placement: None,
        });
        Ok((id, last.ok_or_else(|| refused("a body without features"))?))
    }
}

/// States a history for the bodies of `ir`, which `definition` owns, where all
/// of them are extrusions with cuts along the same direction. Returns the
/// count of extrusions and cuts, or zero where the document stays as it is.
pub(crate) fn state(ir: &mut CadIr, definition: &ProductDefinitionId) -> Result<usize, CodecError> {
    let Some(parts) = layers::parts(&ir.geometry).filter(|parts| !parts.is_empty()) else {
        return Ok(0);
    };
    let bodies: Vec<BodyId> = parts.iter().map(|(id, _)| id.clone()).collect();
    let mut writer = Writer {
        ir,
        sketches: 0,
        pads: 0,
        pockets: 0,
    };
    let mut roots = Vec::new();
    let mut end = None;
    for (at, (_, part)) in parts.iter().enumerate() {
        let (root, last) = writer.body(at, part)?;
        roots.push(root);
        end = Some(last);
    }
    let count = writer.pads + writer.pockets;
    let end = end.ok_or_else(|| refused("no body"))?;
    ir.design.scopes.push(DesignScope {
        definition: definition.clone(),
        roots,
        active_configuration: None,
        active_arrangements: BTreeSet::new(),
        occurrences: BTreeMap::new(),
        current: vec![CurrentState {
            bodies,
            ..CurrentState::new(
                Position::After(Member::Feature(end)),
                EvaluationStatus::Current,
            )
        }],
        unproduced: BTreeSet::new(),
        unstated: None,
    });
    Ok(count)
}
