// SPDX-License-Identifier: Apache-2.0
//! The walk over the design root records, configurations, parameters, programs, and the shared option types.

use cadmpeg_core::CodecError;

use crate::design::configuration::{
    Arrangement, ArrangementMove, DesignConfiguration, FeatureStateOverride, MaterialOverride,
    Overrides, ParameterOverride, Publication,
};
use crate::design::construction::SourceMode;
use crate::design::container::Container;
use crate::design::feature::{Feature, FeatureDefinition, FeatureOperation, Link, StoredOrigin};
use crate::design::options::{
    Boolean, NativeOption, ProjectionDirection, SectionCondition, SheetOutput, SolidOutput,
    Support, Targets,
};
use crate::design::parameter::{DesignParameter, ParameterDefinition};
use crate::design::program::{ParameterProgram, ProgramBody, Statement};
use crate::design::scope::{DesignScope, OccurrenceDesign};

use super::{Visit, Walk};

normalize_fields! {
    struct Arrangement {
        id: _,
        scope: _,
        name: _,
        kind: _,
        configuration: _,
        overrides,
        appearances: _,
        moves,
        nested: _,
        native_ref: _,
        unstated: _,
    }
    struct ArrangementMove { occurrences: _, step }
    struct DesignConfiguration {
        id: _,
        scope: _,
        name: _,
        position: _,
        parent: _,
        comment: _,
        overrides,
        active_arrangements: _,
        materials,
        native_ref: _,
        unstated: _,
    }
    struct FeatureStateOverride { suppressed: _, definition }
    struct MaterialOverride { target, material: _ }
    struct Overrides { parameters, features, occurrences: _, definitions: _ }
    struct ParameterOverride { expression, value: _ }
    struct Publication { id: _, scope: _, name: _, target }
    struct SourceMode { codec: _, method: _, native_options, source_settings }
    enum Container {
        Ordered { name: _, id: _, kind: _, members: _, folders: _, rollback: _, placement },
        Unordered { name: _, id: _, kind: _, members: _ },
        Unstated { id: _, members: _ },
    }
    struct Feature {
        id: _,
        name: _,
        suppressed: _,
        definition,
        placement,
        component: _,
        driven_by: _,
        unstated: _,
        native_ref: _,
    }
    struct FeatureDefinition { operation, assembly, refine: _, fuzzy_tolerance: _ }
}

impl Walk for FeatureOperation {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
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
                tessellations: _,
                origin,
                native_options,
                source_settings,
            } => {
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
            Self::Sketch(_)
            | Self::SpatialSketch(_)
            | Self::Spreadsheet(_)
            | Self::MaterialRemoval => Ok(()),
        }
    }
}

normalize_fields! {
    struct Link {
        source,
        document: _,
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
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        let mut pending = vec![self];
        while let Some(value) = pending.pop() {
            match value {
                Self::Selection(f0) => f0.walk(into)?,
                Self::OrderedSelection(f0) => f0.walk(into)?,
                Self::List(values) => pending.extend(values.iter_mut().rev()),
                Self::Bool(_)
                | Self::Integer(_)
                | Self::Real(_)
                | Self::Length(_)
                | Self::Angle(_)
                | Self::Text(_)
                | Self::Blank(_)
                | Self::Point(_)
                | Self::Vector(_)
                | Self::Frame(_) => {}
            }
        }
        Ok(())
    }
}

normalize_fields! {
    enum ProjectionDirection { Along(f0), SurfaceNormal, SketchNormal, Native(_) }
    enum SectionCondition {
        Free { support },
        Direction { direction, angle: _, weight: _ },
        Tangent { support, weight: _, flip: _ },
        Curvature { support, weight: _, flip: _ },
        Default,
        NormalToProfile { angle: _, weight: _ },
        Native(_),
    }
    struct SheetOutput { solid: _, boolean }
    struct SolidOutput { body: _, boolean }
    enum Support {
        Faces(f0),
        Computed,
    }
    enum Targets {
        Selected(f0),
        All,
    }
    struct DesignParameter {
        id: _,
        scope: _,
        owner: _,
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
    enum ParameterDefinition { Expression(f0), Driven, Assigned(_), Unset }
    struct ParameterProgram { id: _, scope: _, owner: _, stage: _, name: _, body }
    enum ProgramBody {
        Neutral(f0),
        Source { dialect: _, tokens: _ },
    }
}

impl Walk for Statement {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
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

normalize_fields! {
    struct DesignScope {
        definition: _,
        roots: _,
        active_configuration: _,
        active_arrangements: _,
        occurrences,
        current: _,
        unproduced: _,
        unstated: _,
    }
    struct OccurrenceDesign {
        configuration: _,
        arrangements: _,
        grounded: _,
        flexible: _,
        parameters,
    }
}
