// SPDX-License-Identifier: Apache-2.0
//! The walk over the design root records, configurations, parameters, programs, and the shared option types.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;

use super::{Visit, VisitMut, Walk, WalkMut};
use crate::design::configuration::{
    Arrangement, ArrangementAppearance, ArrangementMove, ArrangementRef, DesignConfiguration,
    FeatureStateOverride, InstanceAppearance, MaterialOverride, MaterialRef, NestedArrangement,
    OccurrenceOverride, Overrides, ParameterOverride, Publication,
};
use crate::design::construction::SourceMode;
use crate::design::container::Container;
use crate::design::evaluation::CurrentState;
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

walk_fields! {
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
    struct ArrangementMove { occurrences, step }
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
    struct Overrides { occurrences, definitions, parameters, features }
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
    enum FeatureOperation, nested {
        Datum(f0),
        Extrude(f0),
        Revolve(f0),
        Sweep(f0),
        HelicalSweep(f0),
        Rib(f0),
        Primitive(f0),
        Loft(f0),
        Fillet(f0),
        Chamfer(f0),
        Shell(f0),
        Draft(f0),
        Thicken(f0),
        Offset(f0),
        Hole(f0),
        Thread(f0),
        Emboss(f0),
        Dome(f0),
        Decal(f0),
        Pattern(f0),
        TemplateInstance(f0),
        Combine(f0),
        Split(f0),
        DeleteBodies(f0),
        ReverseBodies(f0),
        Extract(f0),
        TransformBodies(f0),
        Flex(f0),
        CellField(f0),
        LivingHinge(f0),
        PlateJoint(f0),
        MoveFaces(f0),
        DeleteFaces(f0),
        ReplaceFaces(f0),
        Graft(f0),
        Patch(f0),
        Knit(f0),
        Unsew(f0),
        UnsewFaces(f0),
        Extend(f0),
        ImplicitSweep(f0),
        BoundaryFill(f0),
        Curve(f0),
        Form(f0),
        SheetMetal(f0),
        Mesh(f0),
        Place(f0),
        PlaceSet(f0),
        Joint(f0),
        RigidGroup(f0),
        ComponentPattern(f0),
        MirrorComponents(f0),
        Sketch(f0),
        SpatialSketch(f0),
        Spreadsheet(f0),
        MaterialRemoval,
        Stored { bodies: _, tessellations, origin, native_options, source_settings },
        Unresolved { family: _, native_options, source_settings },
        Native { kind: _, marker: _, geometry: _, native_options, source_settings },
    }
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
        Source { dialect: _, tokens },
    }
    enum Statement, nested { Assign { target, value }, If { condition, then, otherwise } }
    struct DesignScope {
        definition,
        roots,
        active_configuration,
        active_arrangements,
        occurrences,
        current,
        unproduced: _,
        unstated: _,
    }
    struct OccurrenceDesign {
        configuration,
        arrangements,
        grounded: _,
        flexible: _,
        parameters,
    }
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
    struct ArrangementAppearance { path, appearance, transparency: _ }
    struct InstanceAppearance { appearance, precedence: _ }
    struct NestedArrangement { path, arrangement }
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

impl Walk for CurrentState {
    fn walk<'a, V: Visit<'a>>(
        &'a self,
        _: &DecodeContext<'_>,
        visit: &mut V,
    ) -> Result<(), CodecError> {
        self.poses
            .keys()
            .try_for_each(|path| visit.occurrence_path(path))
    }
}

impl WalkMut for CurrentState {
    fn walk_mut<V: VisitMut>(
        &mut self,
        _: &DecodeContext<'_>,
        _: &mut V,
    ) -> Result<(), CodecError> {
        Ok(())
    }
}

/// The definition of an override belongs to the feature it overrides, so the
/// caller walks it as that feature's.
impl Walk for FeatureStateOverride {
    fn walk<'a, V: Visit<'a>>(
        &'a self,
        _: &DecodeContext<'_>,
        _: &mut V,
    ) -> Result<(), CodecError> {
        Ok(())
    }
}

walk_mut_fields! {
    struct FeatureStateOverride { suppressed: _, definition }
}

impl Walk for NativeOption {
    fn walk<'a, V: Visit<'a>>(
        &'a self,
        ctx: &DecodeContext<'_>,
        visit: &mut V,
    ) -> Result<(), CodecError> {
        let mut pending = vec![self];
        while let Some(value) = pending.pop() {
            match value {
                Self::Selection(f0) => f0.walk(ctx, visit)?,
                Self::OrderedSelection(f0) => f0.walk(ctx, visit)?,
                Self::Bool(f0) => f0.walk(ctx, visit)?,
                Self::Integer(f0) => f0.walk(ctx, visit)?,
                Self::Real(f0) => f0.walk(ctx, visit)?,
                Self::Length(f0) => f0.walk(ctx, visit)?,
                Self::Angle(f0) => f0.walk(ctx, visit)?,
                Self::Area(f0) => f0.walk(ctx, visit)?,
                Self::Text(f0) => f0.walk(ctx, visit)?,
                Self::List(values) => pending.extend(values.iter().rev()),
                Self::Frame(frame) => visit.frame(frame)?,
                Self::Blank(_) | Self::Point(_) | Self::Vector(_) => {}
            }
        }
        Ok(())
    }
}

impl WalkMut for NativeOption {
    fn walk_mut<V: VisitMut>(
        &mut self,
        ctx: &DecodeContext<'_>,
        visit: &mut V,
    ) -> Result<(), CodecError> {
        let mut pending = vec![self];
        while let Some(value) = pending.pop() {
            match value {
                Self::Selection(f0) => f0.walk_mut(ctx, visit)?,
                Self::OrderedSelection(f0) => f0.walk_mut(ctx, visit)?,
                Self::List(values) => pending.extend(values.iter_mut().rev()),
                Self::Bool(_)
                | Self::Integer(_)
                | Self::Real(_)
                | Self::Length(_)
                | Self::Angle(_)
                | Self::Area(_)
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
