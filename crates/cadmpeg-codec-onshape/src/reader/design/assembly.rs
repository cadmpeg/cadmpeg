// SPDX-License-Identifier: Apache-2.0
//! The design scope of an Onshape Assembly (§5.1, §6.7).
//!
//! The root assembly definition is one scope whose ordered timeline holds a
//! `Joint` feature for each mate, in the order the assemblies list them, and
//! whose occurrences state which are fixed. Each connector is the mate's
//! solved coordinate system in the coordinates of the mated occurrence's
//! prototype: a `Whole` `Coincident` input on that occurrence's component,
//! moved by the solved frame. Onshape mates move along and about the
//! connector's z axis.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::construction::{
    kinds, Construction, ConstructionInput, FrameValue, InputReference, InputRole, PostStep,
    Relation, Subject,
};
use cadmpeg_ir::design::container::Container;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::expr::Expression;
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation};
use cadmpeg_ir::design::ops::shared::{Joint, JointConnector, JointKind, JointOffset};
use cadmpeg_ir::design::options::NativeOptions;
use cadmpeg_ir::design::parameter::ParameterDefinition;
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::design::scope::{DesignScope, OccurrenceDesign};
use cadmpeg_ir::design::selection::{
    Anchor, Members, OccurrencePath, PathStep, PickContext, PickTarget, Picked, Picks, Selection,
    StepRef,
};
use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::Unstated;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::UnitVector3;
use cadmpeg_ir::CadIr;

use crate::loss::OnshapeLossCode;
use crate::reader::assembly::mates::Mate;

/// A mate whose occurrence paths every placement of the assembly resolves.
#[derive(Debug)]
pub(in crate::reader) struct StatedMate {
    pub(in crate::reader) mate: Mate,
    pub(in crate::reader) connectors: [Vec<OccurrenceId>; 2],
    pub(in crate::reader) component: Option<ProductDefinitionId>,
}

/// Project the design scope of the root assembly `root` of `ir` from its
/// mate records and the occurrences the assembly marks fixed. An assembly
/// with no mate and no fixed occurrence states no scope. A connector whose
/// frame the design check refuses states no resolved frame, and `notes` takes
/// the loss.
///
/// # Errors
///
/// A resource refusal, or a design record the IR refuses.
pub(in crate::reader) fn project(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    root: &ProductDefinitionId,
    mates: &[StatedMate],
    grounded: &BTreeSet<OccurrenceId>,
    notes: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let mut features = Vec::new();
    for stated in mates {
        let connector = |index: usize| -> Result<JointConnector, CodecError> {
            let frame = &stated.mate.frames[index];
            let resolved = Some(frame_value(frame)?)
                .filter(|resolved| resolved.is_orthonormal(&ir.tolerances));
            frame_connector(frame, resolved, &stated.connectors[index])
        };
        let connectors = [connector(0)?, connector(1)?];
        if connectors.iter().any(|connector| {
            matches!(connector, JointConnector::Frame(frame) if frame.resolved.is_none())
        }) {
            notes.push(OnshapeLossCode::MateFrameUnresolved.note(format!(
                "the axes of a mate frame are not orthonormal within the document tolerance; the connector states no resolved frame; subject: {}",
                stated.mate.id
            )));
        }
        for parameter in &stated.mate.parameters {
            let projected = super::parameters::project_one(parameter, None, root, &|_| None);
            if matches!(
                projected.definition,
                ParameterDefinition::Expression(Expression::Source { .. })
            ) {
                super::note(
                    notes,
                    OnshapeLossCode::ParameterExpressionText,
                    projected.id.as_str(),
                    "the parameter's expression stays Onshape source text",
                );
            }
            ir.design.parameters.push(projected);
        }
        let feature = joint_feature(&stated.mate.id)?;
        features.push(Feature {
            unstated: stated.mate.unread.then_some(Unstated::Members),
            id: feature,
            name: None,
            suppressed: Some(Dimension::Literal(stated.mate.suppressed)),
            definition: FeatureDefinition {
                operation: FeatureOperation::Joint(Box::new(Joint {
                    connectors,
                    kind: JointKind::Motion {
                        motion: stated.mate.motion.clone(),
                        axes: None,
                        offset: JointOffset {
                            x: None,
                            y: None,
                            z: None,
                            angle: None,
                        },
                        limits: stated.mate.limits.clone(),
                        drives: Vec::new(),
                    },
                    alignment: stated.mate.alignment.clone(),
                    native_options: NativeOptions::new(),
                    source_settings: NativeOptions::new(),
                })),
                assembly: None,
                refine: None,
                fuzzy_tolerance: None,
            },
            placement: None,
            component: stated.component.clone(),
            driven_by: None,
            native_ref: None,
        });
    }
    if features.is_empty() && grounded.is_empty() {
        return Ok(());
    }
    ctx.charge_entities(
        cadmpeg_core::decode::u64_from_index(features.len()) + 2,
        "Onshape assembly design",
    )?;
    let container = super::super::id("container", "Assembly");
    let container_id: cadmpeg_ir::design::ids::ContainerId = container
        .clone()
        .try_into()
        .map_err(|_| CodecError::malformed("the assembly container id is not an id"))?;
    let roots = if features.is_empty() {
        Vec::new()
    } else {
        ir.design.containers.push(Container::Ordered {
            name: None,
            id: container_id.clone(),
            kind: cadmpeg_ir::design::container::OrderedKind::Timeline,
            members: features
                .iter()
                .map(|feature| Member::Feature(feature.id.clone()))
                .collect(),
            folders: Vec::new(),
            rollback: None,
            placement: None,
        });
        vec![container_id]
    };
    let assembly_features_start = ir.design.features.len();
    ir.design.features.extend(features);
    let spanned = ir.spanned_definitions(root);
    let spans_several = spanned.len() > 1;
    let unproduced = ir
        .model
        .product_definitions
        .iter()
        .filter(|definition| spanned.contains(definition.id.as_str()))
        .flat_map(|definition| definition.bodies.iter().cloned())
        .collect();
    if spans_several {
        for feature in &mut ir.design.features[assembly_features_start..] {
            if feature.component.is_none() {
                feature.component = Some(root.clone());
            }
        }
    }
    let occurrences = grounded
        .iter()
        .map(|occurrence| {
            (
                occurrence.clone(),
                OccurrenceDesign {
                    configuration: None,
                    arrangements: Vec::new(),
                    grounded: Some(true),
                    flexible: None,
                    parameters: BTreeMap::new(),
                },
            )
        })
        .collect();
    ir.design.scopes.push(DesignScope {
        definition: root.clone(),
        roots,
        active_configuration: None,
        active_arrangements: BTreeSet::new(),
        occurrences,
        current: Vec::new(),
        unproduced,
        unstated: None,
    });
    Ok(())
}

/// The design feature id of the mate `joint`: the joint's own key.
fn joint_feature(
    joint: &cadmpeg_ir::products::JointId,
) -> Result<cadmpeg_ir::design::ids::FeatureId, CodecError> {
    cadmpeg_ir::design::ids::FeatureId::mint(joint.as_str())
        .map_err(|_| CodecError::malformed("the mate id is not a feature id"))
}

/// The frame connector at `frame` in the prototype at the end of `path`.
fn frame_connector(
    frame: &Transform,
    resolved: Option<FrameValue>,
    path: &[OccurrenceId],
) -> Result<JointConnector, CodecError> {
    let component = Picked {
        target: PickTarget::Component,
        context: Some(PickContext::Occurrence(OccurrencePath(
            path.iter()
                .map(|occurrence| PathStep {
                    occurrence: StepRef::Occurrence(occurrence.clone()),
                    configuration: None,
                })
                .collect(),
        ))),
        native: None,
        domain: None,
        witness: None,
        resolved: None,
        resolution: None,
    };
    Ok(JointConnector::Frame(Construction::<kinds::Frame> {
        inputs: vec![ConstructionInput {
            role: Some(InputRole {
                subject: Subject::Whole,
                relation: Relation::Coincident,
            }),
            reference: Some(InputReference::Picks(Selection {
                at: Anchor::Input,
                picks: Picks::Named(
                    Members::new(vec![component])
                        .map_err(|reason| CodecError::malformed(reason.to_owned()))?,
                ),
                native: None,
            })),
            value: None,
            reversed: None,
        }],
        after: vec![PostStep::Fixed(*frame)],
        solution: None,
        mode: None,
        resolved,
        resolved_in: BTreeMap::new(),
    }))
}

/// The frame of a rigid transform: its translation and its rotated axes.
fn frame_value(frame: &Transform) -> Result<FrameValue, CodecError> {
    let rows = frame.affine_rows();
    let axis = |column: usize| {
        UnitVector3::normalized(cadmpeg_ir::math::Vector3::new(
            rows[0][column],
            rows[1][column],
            rows[2][column],
        ))
        .ok_or_else(|| CodecError::malformed("the mate frame axis is degenerate"))
    };
    Ok(FrameValue {
        origin: cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
            "x": rows[0][3], "y": rows[1][3], "z": rows[2][3]
        }))
        .map_err(|_| CodecError::malformed("the mate frame origin is not finite"))?,
        x_axis: axis(0)?,
        y_axis: axis(1)?,
        z_axis: axis(2)?,
    })
}
