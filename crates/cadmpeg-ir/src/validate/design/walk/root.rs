// SPDX-License-Identifier: Apache-2.0
//! The walk over the design root records, configurations, parameters, programs, and the shared option types.

use cadmpeg_core::CodecError;

use crate::design::configuration::{
    Arrangement, ArrangementAppearance, ArrangementMove, ArrangementRef, DesignConfiguration,
    FeatureStateOverride, InstanceAppearance, MaterialOverride, MaterialRef, NestedArrangement,
    OccurrenceOverride, Overrides, ParameterOverride, Publication,
};
use crate::design::construction::SourceMode;
use crate::design::container::Container;
use crate::design::feature::{
    Driver, Feature, FeatureDefinition, FeatureOperation, FuzzyTolerance, Link, StoredOrigin,
};
use crate::design::options::{
    BodyForm, Boolean, CornerRound, LimitOffset, NativeOption, ProjectionDirection,
    SectionCondition, SheetOutput, SolidOutput, Support, Targets, Thickness, ThinEnds, ThinWall,
};
use crate::design::parameter::{DesignParameter, ParameterDefinition, ParameterOwner};
use crate::design::program::{ParameterProgram, ProgramBody, Statement};
use crate::design::refs::{ConfigurationRef, Member};
use crate::design::scope::{DesignScope, OccurrenceDesign};
use crate::design::selection::DefinitionRef;

use super::{Collect, Walk};

impl Walk for Arrangement {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        let Self {
            id: _,
            scope,
            name: _,
            kind: _,
            configuration,
            overrides,
            appearances,
            moves,
            nested,
            native_ref: _,
            unstated: _,
        } = self;
        into.scope(scope);
        configuration.walk(into)?;
        appearances.walk(into)?;
        nested.walk(into)?;
        overrides.walk(into)?;
        moves.walk(into)?;
        Ok(())
    }
}

impl Walk for ArrangementMove {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        let Self {
            occurrences: _,
            step,
        } = self;
        step.walk(into)?;
        Ok(())
    }
}

impl Walk for DesignConfiguration {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        let Self {
            id: _,
            scope,
            name: _,
            position: _,
            parent,
            comment: _,
            overrides,
            active_arrangements,
            materials,
            native_ref: _,
            unstated: _,
        } = self;
        into.scope(scope);
        parent.walk(into)?;
        active_arrangements.walk(into)?;
        overrides.walk(into)?;
        materials.walk(into)?;
        Ok(())
    }
}

impl Walk for FeatureStateOverride {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        let Self {
            suppressed: _,
            definition,
        } = self;
        definition.walk(into)?;
        Ok(())
    }
}

impl Walk for MaterialOverride {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        let Self { target, material } = self;
        material.walk(into)?;
        target.walk(into)?;
        Ok(())
    }
}

impl Walk for Overrides {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        let Self {
            parameters,
            features,
            occurrences,
            definitions,
        } = self;
        occurrences.keys().try_for_each(|key| key.walk(into))?;
        occurrences.walk(into)?;
        definitions.keys().try_for_each(|key| key.walk(into))?;
        parameters.keys().try_for_each(|key| key.walk(into))?;
        parameters.walk(into)?;
        for (feature, state) in features {
            feature.walk(into)?;
            into.configured = Some(feature.as_str());
            state.walk(into)?;
        }
        into.configured = None;
        Ok(())
    }
}

impl Walk for ParameterOverride {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        let Self {
            expression,
            value: _,
        } = self;
        expression.walk(into)?;
        Ok(())
    }
}

impl Walk for Publication {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        let Self {
            id: _,
            scope,
            name: _,
            target,
        } = self;
        into.scope(scope);
        target.walk(into)?;
        Ok(())
    }
}

impl Walk for SourceMode {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        let Self {
            codec: _,
            method: _,
            native_options,
            source_settings,
        } = self;
        native_options.walk(into)?;
        source_settings.walk(into)?;
        Ok(())
    }
}

impl Walk for Container {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        match self {
            Self::Ordered {
                id: _,
                kind: _,
                members,
                folders: _,
                rollback: _,
                placement,
            } => {
                members.walk(into)?;
                placement.walk(into)
            }
            Self::Unordered {
                id: _,
                kind: _,
                members,
            }
            | Self::Unstated { id: _, members } => members.walk(into),
        }
    }
}

impl Walk for Feature {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        let Self {
            id: _,
            name: _,
            suppressed,
            definition,
            placement,
            component,
            driven_by,
            unstated: _,
            native_ref: _,
        } = self;
        component.walk(into)?;
        driven_by.walk(into)?;
        suppressed.walk(into)?;
        definition.walk(into)?;
        placement.walk(into)?;
        Ok(())
    }
}

impl Walk for FeatureDefinition {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        let Self {
            operation,
            assembly,
            refine: _,
            fuzzy_tolerance,
        } = self;
        fuzzy_tolerance.walk(into)?;
        operation.walk(into)?;
        assembly.walk(into)?;
        Ok(())
    }
}

impl Walk for FeatureOperation {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        let _depth = into.enter("FeatureOperation")?;
        match self {
            Self::Datum(f0) => f0.walk(into),
            Self::Extrude(f0) => f0.walk(into),
            Self::Revolve(f0) => f0.walk(into),
            Self::Sweep(f0) => f0.walk(into),
            Self::HelicalSweep(f0) => f0.walk(into),
            Self::Rib(f0) => f0.walk(into),
            Self::Primitive(f0) => f0.walk(into),
            Self::Loft(f0) => f0.walk(into),
            Self::Fillet(f0) => f0.walk(into),
            Self::Chamfer(f0) => f0.walk(into),
            Self::Shell(f0) => f0.walk(into),
            Self::Draft(f0) => f0.walk(into),
            Self::Thicken(f0) => f0.walk(into),
            Self::Offset(f0) => f0.walk(into),
            Self::Hole(f0) => f0.walk(into),
            Self::Thread(f0) => f0.walk(into),
            Self::Emboss(f0) => f0.walk(into),
            Self::Dome(f0) => f0.walk(into),
            Self::Decal(f0) => f0.walk(into),
            Self::Pattern(f0) => f0.walk(into),
            Self::TemplateInstance(f0) => f0.walk(into),
            Self::Combine(f0) => f0.walk(into),
            Self::Split(f0) => f0.walk(into),
            Self::DeleteBodies(f0) => f0.walk(into),
            Self::Extract(f0) => f0.walk(into),
            Self::TransformBodies(f0) => f0.walk(into),
            Self::Flex(f0) => f0.walk(into),
            Self::MoveFaces(f0) => f0.walk(into),
            Self::DeleteFaces(f0) => f0.walk(into),
            Self::ReplaceFaces(f0) => f0.walk(into),
            Self::Graft(f0) => f0.walk(into),
            Self::Patch(f0) => f0.walk(into),
            Self::Knit(f0) => f0.walk(into),
            Self::Unsew(f0) => f0.walk(into),
            Self::UnsewFaces(f0) => f0.walk(into),
            Self::Extend(f0) => f0.walk(into),
            Self::ImplicitSweep(f0) => f0.walk(into),
            Self::BoundaryFill(f0) => f0.walk(into),
            Self::Curve(f0) => f0.walk(into),
            Self::Form(f0) => f0.walk(into),
            Self::SheetMetal(f0) => f0.walk(into),
            Self::Mesh(f0) => f0.walk(into),
            Self::Place(f0) => f0.walk(into),
            Self::PlaceSet(f0) => f0.walk(into),
            Self::Joint(f0) => f0.walk(into),
            Self::RigidGroup(f0) => f0.walk(into),
            Self::ComponentPattern(f0) => f0.walk(into),
            Self::MirrorComponents(f0) => f0.walk(into),
            Self::Stored {
                bodies: _,
                tessellations,
                origin,
                native_options,
                source_settings,
            } => {
                tessellations.walk(into)?;
                origin.walk(into)?;
                native_options.walk(into)?;
                source_settings.walk(into)?;
                Ok(())
            }
            Self::Unresolved {
                family: _,
                native_options,
                source_settings,
            }
            | Self::Native {
                kind: _,
                native_options,
                source_settings,
            } => {
                native_options.walk(into)?;
                source_settings.walk(into)?;
                Ok(())
            }
            Self::Sketch(f0) => f0.walk(into),
            Self::SpatialSketch(f0) => f0.walk(into),
            Self::Spreadsheet(f0) => f0.walk(into),
            Self::MaterialRemoval => Ok(()),
        }
    }
}

impl Walk for Link {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        let Self {
            source,
            document,
            transform: _,
            scale: _,
            associative: _,
            state: _,
            native_ref: _,
        } = self;
        document.walk(into)?;
        source.walk(into)?;
        Ok(())
    }
}

impl Walk for StoredOrigin {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        match self {
            Self::Linked(f0) => f0.walk(into),
            Self::Base {} | Self::Imported {} | Self::Snapshot {} => Ok(()),
        }
    }
}

impl Walk for Boolean {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        match self {
            Self::Apply { op: _, targets } => targets.walk(into),
            Self::NewBody => Ok(()),
        }
    }
}

impl Walk for NativeOption {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        let mut pending = vec![self];
        while let Some(value) = pending.pop() {
            match value {
                Self::Selection(f0) => f0.walk(into)?,
                Self::OrderedSelection(f0) => f0.walk(into)?,
                Self::Bool(f0) => f0.walk(into)?,
                Self::Integer(f0) => f0.walk(into)?,
                Self::Real(f0) => f0.walk(into)?,
                Self::Length(f0) => f0.walk(into)?,
                Self::Angle(f0) => f0.walk(into)?,
                Self::Text(f0) => f0.walk(into)?,
                Self::List(values) => pending.extend(values.iter().rev()),
                Self::Frame(frame) => into.native_frames.push(frame),
                Self::Blank(_) | Self::Point(_) | Self::Vector(_) => {}
            }
        }
        Ok(())
    }
}

impl Walk for ProjectionDirection {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        match self {
            Self::Along(f0) => f0.walk(into),
            Self::SurfaceNormal | Self::SketchNormal | Self::Native(_) => Ok(()),
        }
    }
}

impl Walk for SectionCondition {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        match self {
            Self::Free { support } => support.walk(into),
            Self::Direction {
                direction,
                angle,
                weight,
            } => {
                angle.walk(into)?;
                weight.walk(into)?;
                direction.walk(into)
            }
            Self::Tangent {
                support,
                weight,
                flip,
            } => {
                weight.walk(into)?;
                flip.walk(into)?;
                support.walk(into)
            }
            Self::Curvature {
                support,
                weight,
                flip,
            } => {
                weight.walk(into)?;
                flip.walk(into)?;
                support.walk(into)
            }
            Self::NormalToProfile { angle, weight } => {
                angle.walk(into)?;
                weight.walk(into)?;
                Ok(())
            }
            Self::Default | Self::Native(_) => Ok(()),
        }
    }
}

impl Walk for SheetOutput {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        let Self { solid: _, boolean } = self;
        boolean.walk(into)?;
        Ok(())
    }
}

impl Walk for SolidOutput {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        let Self { body, boolean } = self;
        body.walk(into)?;
        boolean.walk(into)?;
        Ok(())
    }
}

impl Walk for Support {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        match self {
            Self::Faces(f0) => f0.walk(into),
            Self::Computed => Ok(()),
        }
    }
}

impl Walk for Targets {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        match self {
            Self::Selected(f0) => f0.walk(into),
            Self::All => Ok(()),
        }
    }
}

impl Walk for DesignParameter {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        let Self {
            id: _,
            scope,
            owner,
            position: _,
            name: _,
            kind: _,
            unit: _,
            definition,
            value: _,
            display: _,
            tolerance: _,
            decimals: _,
            comment: _,
            native_options,
            source_settings,
            native_ref: _,
        } = self;
        into.scope(scope);
        owner.walk(into)?;
        definition.walk(into)?;
        native_options.walk(into)?;
        source_settings.walk(into)?;
        Ok(())
    }
}

impl Walk for ParameterDefinition {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        match self {
            Self::Expression(f0) => f0.walk(into),
            Self::Assigned(program) => program.walk(into),
            Self::Driven | Self::Unset => Ok(()),
        }
    }
}

impl Walk for ParameterProgram {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        let Self {
            id: _,
            scope,
            owner,
            stage: _,
            name: _,
            body,
            native_ref: _,
        } = self;
        into.scope(scope);
        owner.walk(into)?;
        body.walk(into)?;
        Ok(())
    }
}

impl Walk for ProgramBody {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        match self {
            Self::Neutral(f0) => f0.walk(into),
            Self::Source {
                dialect: _,
                tokens: _,
            } => Ok(()),
        }
    }
}

impl Walk for Statement {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        let _depth = into.enter("Statement")?;
        match self {
            Self::Assign { target: _, value } => value.walk(into),
            Self::If {
                condition,
                then,
                otherwise,
            } => {
                condition.walk(into)?;
                then.walk(into)?;
                otherwise.walk(into)?;
                Ok(())
            }
        }
    }
}

impl Walk for DesignScope {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        let Self {
            definition,
            roots,
            active_configuration,
            active_arrangements,
            occurrences,
            current: _,
            unproduced: _,
            unstated: _,
        } = self;
        definition.walk(into)?;
        roots.walk(into)?;
        active_configuration.walk(into)?;
        active_arrangements.walk(into)?;
        occurrences.keys().try_for_each(|key| key.walk(into))?;
        occurrences.walk(into)?;
        Ok(())
    }
}

impl Walk for OccurrenceDesign {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        let Self {
            configuration,
            arrangements,
            grounded: _,
            flexible: _,
            parameters,
        } = self;
        configuration.walk(into)?;
        arrangements.walk(into)?;
        parameters.keys().try_for_each(|key| key.walk(into))?;
        parameters.walk(into)?;
        Ok(())
    }
}

impl Walk for BodyForm {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        match self {
            Self::Thin(f0) => f0.walk(into),
            Self::Solid | Self::Sheet => Ok(()),
        }
    }
}

impl Walk for CornerRound {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        match self {
            Self::Round(f0) => f0.walk(into),
            Self::Sharp => Ok(()),
        }
    }
}

impl Walk for FuzzyTolerance {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        match self {
            Self::Explicit(f0) => f0.walk(into),
            Self::KernelDefault | Self::Automatic => Ok(()),
        }
    }
}

impl Walk for LimitOffset {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        match self {
            Self::Distance(f0) => f0.walk(into),
            Self::Translated(f0) => f0.walk(into),
            Self::Angle(f0) => f0.walk(into),
        }
    }
}

impl Walk for Thickness {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        match self {
            Self::OneSide { value, side: _ } => {
                into.operand(value.as_ref(), "Thickness::OneSide.value")
            }
            Self::Symmetric(f0) => f0.walk(into),
            Self::Offsets { outside, inside } => {
                into.operand(outside.as_ref(), "Thickness::Offsets.outside")?;
                into.operand(inside.as_ref(), "Thickness::Offsets.inside")?;
                Ok(())
            }
            Self::Native(_) => Ok(()),
        }
    }
}

impl Walk for ThinEnds {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        match self {
            Self::Capped(f0) => f0.walk(into),
            Self::Merged => Ok(()),
        }
    }
}

impl Walk for ThinWall {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        let Self {
            thickness,
            ends,
            corner_round,
        } = self;
        thickness.walk(into)?;
        ends.walk(into)?;
        corner_round.walk(into)?;
        Ok(())
    }
}

impl Walk for ArrangementAppearance {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        let Self {
            path: _,
            appearance,
            transparency: _,
        } = self;
        appearance.walk(into)
    }
}

impl Walk for InstanceAppearance {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        let Self {
            appearance,
            precedence: _,
        } = self;
        appearance.walk(into)
    }
}

impl Walk for NestedArrangement {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        let Self {
            path: _,
            arrangement,
        } = self;
        arrangement.walk(into)
    }
}

impl Walk for ArrangementRef {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        match self {
            Self::Local(arrangement) => arrangement.walk(into),
            Self::Named(_) => Ok(()),
        }
    }
}

impl Walk for ConfigurationRef {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        match self {
            Self::Local(configuration) => configuration.walk(into),
            Self::Named(_) => Ok(()),
        }
    }
}

impl Walk for MaterialRef {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        match self {
            Self::Material(material) => material.walk(into),
            Self::Named(_) => Ok(()),
        }
    }
}

impl Walk for OccurrenceOverride {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        let Self {
            suppressed: _,
            visible: _,
            representation: _,
            transform: _,
            configuration,
            prototype,
            grounded: _,
            flexible: _,
            nested: _,
        } = self;
        configuration.walk(into)?;
        prototype.walk(into)
    }
}

impl Walk for DefinitionRef {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        let Self {
            definition,
            configuration,
        } = self;
        definition.walk(into)?;
        configuration.walk(into)
    }
}

impl Walk for Member {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        match self {
            Self::Feature(feature) => feature.walk(into),
            Self::Container(container) => container.walk(into),
        }
    }
}

impl Walk for Driver {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        match self {
            Self::Feature(feature) => feature.walk(into),
            Self::Native(_) => Ok(()),
        }
    }
}

impl Walk for ParameterOwner {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        match self {
            Self::Feature(feature) => feature.walk(into),
            Self::Container(container) => container.walk(into),
            Self::Attribute(_) => Ok(()),
        }
    }
}
