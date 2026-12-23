// SPDX-License-Identifier: Apache-2.0
//! The walk over the design root records, configurations, parameters, programs, and the shared option types.

use cadmpeg_core::CodecError;

use crate::design::configuration::{
    Arrangement, ArrangementAppearance, ArrangementMove, ArrangementRef, DesignConfiguration,
    InstanceAppearance, MaterialOverride, MaterialRef, NestedArrangement, OccurrenceOverride,
    Overrides, ParameterOverride, Publication,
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

collect_fields! {
    struct Arrangement, scoped {
        configuration,
        appearances,
        nested,
        overrides,
        moves,
        id: _,
        scope: _,
        name: _,
        kind: _,
        native_ref: _,
        unstated: _,
    }
    struct ArrangementMove { occurrences: _, step }
    struct DesignConfiguration, scoped {
        parent,
        active_arrangements,
        overrides,
        materials,
        id: _,
        scope: _,
        name: _,
        position: _,
        comment: _,
        native_ref: _,
        unstated: _,
    }
    struct MaterialOverride { material, target }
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
        features.keys().try_for_each(|key| key.walk(into))?;
        Ok(())
    }
}

collect_fields! {
    struct ParameterOverride { expression, value: _ }
    struct Publication, scoped { id: _, scope: _, name: _, target }
    struct SourceMode { codec: _, method: _, native_options, source_settings }
    enum Container {
        Ordered { name: _, id: _, kind: _, members, folders: _, rollback: _, placement },
        Unordered { name: _, id: _, kind: _, members },
        Unstated { id: _, members },
    }
    struct Feature {
        component,
        driven_by,
        suppressed,
        definition,
        placement,
        id: _,
        name: _,
        unstated: _,
        native_ref: _,
    }
    struct FeatureDefinition { fuzzy_tolerance, operation, assembly, refine: _ }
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
            Self::ReverseBodies(f0) => f0.walk(into),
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
                marker: _,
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

collect_fields! {
    struct Link {
        document,
        source,
        transform: _,
        scale: _,
        associative: _,
        state: _,
        native_ref: _,
    }
    enum StoredOrigin { Linked(f0), Base {}, Imported {}, Snapshot {} }
    enum Boolean { Apply { op: _, targets }, NewBody }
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

collect_fields! {
    enum ProjectionDirection { Along(f0), SurfaceNormal, SketchNormal, Native(_) }
    enum SectionCondition {
        Free { support },
        Direction { angle, weight, direction },
        Tangent { weight, flip, support },
        Curvature { weight, flip, support },
        NormalToProfile { angle, weight },
        Default,
        Native(_),
    }
    struct SheetOutput { solid: _, boolean }
    struct SolidOutput { body, boolean }
    enum Support { Faces(f0), Computed }
    enum Targets { Selected(f0), All }
    struct DesignParameter, scoped {
        id: _,
        scope: _,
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
    }
    enum ParameterDefinition { Expression(f0), Assigned(program), Driven, Unset }
    struct ParameterProgram, scoped { id: _, scope: _, owner, stage: _, name: _, body }
    enum ProgramBody {
        Neutral(f0),
        Source { dialect: _, tokens: _ },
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

collect_fields! {
    enum BodyForm { Thin(f0), Solid, Sheet }
    enum CornerRound { Round(f0), Sharp }
    enum FuzzyTolerance { Explicit(f0), KernelDefault, Automatic }
    enum LimitOffset {
        Distance(f0),
        Translated(f0),
        Angle(f0),
    }
    enum Thickness {
        OneSide { value => "Thickness::OneSide.value", side: _ },
        Symmetric(f0),
        Offsets { outside => "Thickness::Offsets.outside", inside => "Thickness::Offsets.inside" },
        Native(_),
    }
    enum ThinEnds { Capped(f0), Merged }
    struct ThinWall { thickness, start, ends, corner_round }
    struct ArrangementAppearance { path: _, appearance, transparency: _ }
    struct InstanceAppearance { appearance, precedence: _ }
    struct NestedArrangement { path: _, arrangement }
    enum ArrangementRef { Local(arrangement), Named(_) }
    enum ConfigurationRef { Local(configuration), Named(_) }
    enum MaterialRef { Material(material), Named(_) }
    struct OccurrenceOverride {
        suppressed: _,
        visible: _,
        representation: _,
        transform: _,
        configuration,
        prototype,
        grounded: _,
        flexible: _,
        nested: _,
    }
    struct DefinitionRef { definition, configuration }
    enum Member { Feature(feature), Container(container) }
    enum Driver { Feature(feature), Native(_) }
    enum ParameterOwner { Feature(feature), Container(container), Attribute(_) }
}
