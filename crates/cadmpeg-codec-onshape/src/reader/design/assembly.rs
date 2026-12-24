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

use std::collections::BTreeSet;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::container::Container;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation};
use cadmpeg_ir::design::ops::shared::{Joint, JointConnector, JointKind, JointOffset};
use cadmpeg_ir::design::options::NativeOptions;
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::design::scope::{DesignScope, OccurrenceDesign};
use cadmpeg_ir::design::selection::Anchor;
use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::Unstated;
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
        let mut connectors = [0, 1].map(|index| {
            JointConnector::on_component(
                Some(stated.connectors[index].iter().cloned().collect()),
                Anchor::Input,
                stated.mate.frames[index],
            )
        });
        let mut skewed = false;
        for connector in &mut connectors {
            if let JointConnector::Frame(frame) = connector {
                skewed |= frame
                    .resolved
                    .take_if(|resolved| !resolved.is_orthonormal(&ir.tolerances))
                    .is_some();
            }
        }
        if skewed {
            notes.push(OnshapeLossCode::MateFrameUnresolved.note(format!(
                "the axes of a mate frame are not orthonormal within the document tolerance; the connector states no resolved frame; subject: {}",
                stated.mate.id
            )));
        }
        ir.design.parameters.extend(
            stated
                .mate
                .parameters
                .iter()
                .map(|parameter| super::parameters::project_one(parameter, None, root, &|_| None)),
        );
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
    if ir.spanned_definitions(root).len() > 1 {
        for feature in &mut features {
            feature.component.get_or_insert_with(|| root.clone());
        }
    }
    let occurrences = grounded
        .iter()
        .map(|occurrence| (occurrence.clone(), OccurrenceDesign::grounded()))
        .collect();
    let mut scope = DesignScope {
        definition: root.clone(),
        roots,
        active_configuration: None,
        active_arrangements: BTreeSet::new(),
        occurrences,
        current: Vec::new(),
        unproduced: BTreeSet::new(),
        unstated: None,
    };
    scope.unproduced = ir.unproduced_bodies(&scope);
    ir.design.features.extend(features);
    ir.design.scopes.push(scope);
    Ok(())
}

/// The design feature id of the mate `joint`: the joint's own key.
fn joint_feature(
    joint: &cadmpeg_ir::products::JointId,
) -> Result<cadmpeg_ir::design::ids::FeatureId, CodecError> {
    cadmpeg_ir::design::ids::FeatureId::mint(joint.as_str())
        .map_err(|_| CodecError::malformed("the mate id is not a feature id"))
}
