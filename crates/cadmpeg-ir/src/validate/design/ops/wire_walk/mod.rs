// SPDX-License-Identifier: Apache-2.0
//! Exhaustive typed walk over `Design` replacing whole-design JSON
//! serialization for `check_native_keys` and `check_regions`.
//!
//! Field traversal preserves the exact LIFO reverse-alphabetical-key,
//! reverse-sequence, and nearest-`"id"`-owner order of the legacy JSON walk.

/// Implements [`WireWalk`] for each listed type. An entry states the type's
/// fields, or its variants, as the patterns that destructure it: the walk
/// visits every name a pattern binds, in written order, and `_` skips a field.
/// That order decides the order of the findings, so do not sort the names.
///
/// `by_id` makes the value's `id` the owner of what it walks. `recorded` first
/// records the value's native options under the owner.
macro_rules! wire_fields {
    (@by_id $value:ident, $owner:ident, $out:ident) => {
        // discarded-value: the identity of the value replaces the owner that reached it.
        let _ = $owner;
        let $owner = $value.id.as_str();
    };
    (@recorded $value:ident, $owner:ident, $out:ident) => {
        $out.record_native_options($owner, &$value.native_options, &$value.source_settings);
    };
    ($($shape:ident $type:ty $(, $option:ident)* $(where $param:ident $(: $bound:path)?)? { $($body:tt)* })*) => {$(
        impl<$($param $(: $bound)?)?> WireWalk for $type {
            fn walk_wire<'a>(&'a self, owner: &'a str, out: &mut WireFound<'a>) {
                $(wire_fields!(@$option self, owner, out);)*
                crate::walk_bound::walk_bound!(self, walk_wire(owner, out), $shape { $($body)* });
            }
        }
    )*};
}
mod ops;
#[cfg(test)]
mod tests;

use std::collections::BTreeMap;

use crate::design::construction::{Construction, ConstructionKind};
use crate::design::expr::{Expression, Measure, MeasureTarget, Neutral};
use crate::design::ids::SketchId;
use crate::design::ops::datum::{Datum, DatumElement};
use crate::design::ops::sketch::{
    AngleOperands, Derivation, DerivationMode, DistanceAxis, EntityDefinition, EntityForm, Operand,
    Planar, Sketch, SketchConstraint, SketchEntity, SketchPattern, SketchPatternAxis,
    SketchPatternDirection, SketchPatternLayout, SketchPlane, SketchRelation, SketchSpace, Spatial,
    SpatialSketch,
};
use crate::design::options::NativeOptions;
use crate::design::selection::{
    MemberOrder, Members, PickDomain, PickTarget, Picked, Picks, RuleTerm, Selection, SketchRegion,
};
use crate::document::Design;

use crate::design::configuration::{
    Arrangement, ArrangementMove, DesignConfiguration, FeatureStateOverride, MaterialOverride,
    Overrides, ParameterOverride, Publication,
};
use crate::design::construction::{AnyConstruction, ConstructionInput, InputReference, SourceMode};
use crate::design::container::Container;
use crate::design::feature::{Feature, FeatureDefinition, FeatureOperation, Link, StoredOrigin};
use crate::design::options::{
    Boolean, NativeOption, ProjectionDirection, SectionCondition, SheetOutput, SolidOutput,
    Support, Targets,
};
use crate::design::parameter::{DesignParameter, ParameterDefinition};
use crate::design::program::{ParameterProgram, ProgramBody, Statement};
use crate::design::scope::{DesignScope, OccurrenceDesign};
use crate::design::selection::SelectionRule;

pub(super) struct WireFound<'a> {
    pub(super) native_keys: Vec<(&'a str, &'a NativeOptions, &'a NativeOptions)>,
    pub(super) sketch_regions: Vec<(&'a SketchId, &'a SketchRegion)>,
    pub(super) sketch_loop_regions: Vec<(&'a SketchId, u32, &'a [u32])>,
}

impl<'a> WireFound<'a> {
    pub(super) fn record_native_options(
        &mut self,
        owner: &'a str,
        native_options: &'a NativeOptions,
        source_settings: &'a NativeOptions,
    ) {
        if !native_options.is_empty() && !source_settings.is_empty() {
            self.native_keys
                .push((owner, native_options, source_settings));
        }
    }
}

pub(super) fn walk_design(design: &Design) -> WireFound<'_> {
    let mut out = WireFound {
        native_keys: Vec::new(),
        sketch_regions: Vec::new(),
        sketch_loop_regions: Vec::new(),
    };
    let Design {
        scopes,
        containers,
        features,
        sketches,
        sketch_entities,
        sketch_constraints,
        spatial_sketches,
        spatial_sketch_entities,
        spatial_sketch_constraints,
        parameters,
        spreadsheets: _,
        sheet_metal_rules,
        programs,
        configurations,
        arrangements,
        publications,
        evaluations: _,
        names: _,
    } = design;
    spatial_sketches.walk_wire("design", &mut out);
    spatial_sketch_entities.walk_wire("design", &mut out);
    spatial_sketch_constraints.walk_wire("design", &mut out);
    sketches.walk_wire("design", &mut out);
    sketch_entities.walk_wire("design", &mut out);
    sketch_constraints.walk_wire("design", &mut out);
    sheet_metal_rules.walk_wire("design", &mut out);
    scopes.walk_wire("design", &mut out);
    publications.walk_wire("design", &mut out);
    programs.walk_wire("design", &mut out);
    parameters.walk_wire("design", &mut out);
    features.walk_wire("design", &mut out);
    containers.walk_wire("design", &mut out);
    configurations.walk_wire("design", &mut out);
    arrangements.walk_wire("design", &mut out);
    out
}

pub(super) trait WireWalk {
    fn walk_wire<'a>(&'a self, owner: &'a str, out: &mut WireFound<'a>);
}

impl<T: WireWalk> WireWalk for Option<T> {
    fn walk_wire<'a>(&'a self, owner: &'a str, out: &mut WireFound<'a>) {
        if let Some(value) = self {
            value.walk_wire(owner, out);
        }
    }
}

impl<T: WireWalk + ?Sized> WireWalk for Box<T> {
    fn walk_wire<'a>(&'a self, owner: &'a str, out: &mut WireFound<'a>) {
        (**self).walk_wire(owner, out);
    }
}

impl<T: WireWalk> WireWalk for Vec<T> {
    fn walk_wire<'a>(&'a self, owner: &'a str, out: &mut WireFound<'a>) {
        for item in self.iter().rev() {
            item.walk_wire(owner, out);
        }
    }
}

impl<T: WireWalk, const N: usize> WireWalk for [T; N] {
    fn walk_wire<'a>(&'a self, owner: &'a str, out: &mut WireFound<'a>) {
        for item in self.iter().rev() {
            item.walk_wire(owner, out);
        }
    }
}

impl<T: WireWalk, O> WireWalk for Members<T, O> {
    fn walk_wire<'a>(&'a self, owner: &'a str, out: &mut WireFound<'a>) {
        for item in self.as_slice().iter().rev() {
            item.walk_wire(owner, out);
        }
    }
}

impl<K, V: WireWalk> WireWalk for BTreeMap<K, V> {
    fn walk_wire<'a>(&'a self, owner: &'a str, out: &mut WireFound<'a>) {
        for value in self.values().rev() {
            value.walk_wire(owner, out);
        }
    }
}

wire_fields! {
    struct Selection<O> where O: MemberOrder { at: _, picks, native: _ }
    enum Picks<O> where O: MemberOrder { Unread, Named(picks), Rule { terms, resolved, excluded } }
    struct Picked { witness: _, target, resolved: _, resolution: _, native: _, domain, context: _ }
}

impl WireWalk for PickTarget {
    fn walk_wire<'a>(&'a self, _owner: &'a str, out: &mut WireFound<'a>) {
        match self {
            Self::SketchRegion { sketch, region } => out.sketch_regions.push((sketch, region)),
            Self::SketchLoopRegion {
                sketch,
                outer,
                holes,
            } => out.sketch_loop_regions.push((sketch, *outer, holes)),
            Self::Entity(_)
            | Self::Native { .. }
            | Self::Sketch(_)
            | Self::SketchEntity(_)
            | Self::SpatialSketchEntity(_)
            | Self::SketchFrame { .. }
            | Self::Datum { .. }
            | Self::Principal { .. }
            | Self::Feature(_)
            | Self::FeatureResult(_)
            | Self::ContainerResult(_)
            | Self::TemplateInput { .. }
            | Self::Component
            | Self::Publication(_) => {}
        }
    }
}

impl<R> WireWalk for Expression<R> {
    fn walk_wire<'a>(&'a self, owner: &'a str, out: &mut WireFound<'a>) {
        match self {
            Self::Neutral(neutral) => neutral.walk_wire(owner, out),
            Self::Source { .. } => {}
        }
    }
}

impl<R> WireWalk for Neutral<R> {
    fn walk_wire<'a>(&'a self, owner: &'a str, out: &mut WireFound<'a>) {
        for measure in self.measures().into_iter().rev() {
            measure.walk_wire(owner, out);
        }
    }
}

wire_fields! {
    struct Measure { of, kind: _, cached: _ }
    enum MeasureTarget { Model, Selection(selection) }
    struct Construction<K> where K: ConstructionKind {
        solution: _,
        resolved_in: _,
        resolved: _,
        mode,
        inputs,
        after: _,
    }
}

trait SketchSpaceIds: SketchSpace {
    fn entity_id_str(id: &Self::Entity) -> &str;
    fn constraint_id_str(id: &Self::Constraint) -> &str;
}

impl SketchSpaceIds for Planar {
    fn entity_id_str(id: &Self::Entity) -> &str {
        id.as_str()
    }

    fn constraint_id_str(id: &Self::Constraint) -> &str {
        id.as_str()
    }
}

impl SketchSpaceIds for Spatial {
    fn entity_id_str(id: &Self::Entity) -> &str {
        id.as_str()
    }

    fn constraint_id_str(id: &Self::Constraint) -> &str {
        id.as_str()
    }
}

impl<S: SketchSpaceIds> WireWalk for SketchEntity<S> {
    fn walk_wire<'a>(&'a self, _owner: &'a str, out: &mut WireFound<'a>) {
        let Self {
            source_settings,
            sketch: _,
            roles: _,
            native_ref: _,
            native_options,
            native: _,
            id,
            definition,
            construction: _,
            centerline: _,
        } = self;
        let owner = S::entity_id_str(id);
        out.record_native_options(owner, native_options, source_settings);
        source_settings.walk_wire(owner, out);
        native_options.walk_wire(owner, out);
        definition.walk_wire(owner, out);
    }
}

impl<S: SketchSpaceIds> WireWalk for SketchConstraint<S> {
    fn walk_wire<'a>(&'a self, _owner: &'a str, out: &mut WireFound<'a>) {
        let Self {
            source_settings,
            sketch: _,
            relation,
            native_ref: _,
            native_options,
            name: _,
            id,
            active: _,
        } = self;
        let owner = S::constraint_id_str(id);
        out.record_native_options(owner, native_options, source_settings);
        source_settings.walk_wire(owner, out);
        relation.walk_wire(owner, out);
        native_options.walk_wire(owner, out);
    }
}

impl<S: SketchSpace> WireWalk for AngleOperands<S> {
    fn walk_wire<'a>(&'a self, owner: &'a str, out: &mut WireFound<'a>) {
        crate::walk_bound::walk_bound!(self, walk_wire(owner, out), enum {
            Between(v0),
            Sweep(_),
            Points(_),
        });
    }
}

wire_fields! {
    enum AnyConstruction { Point(v0), Direction(v0), Axis(v0), Plane(v0), Frame(v0), Curve(v0) }
    struct Arrangement, by_id {
        scope: _,
        overrides,
        nested: _,
        native_ref: _,
        name: _,
        moves,
        kind: _,
        id: _,
        configuration: _,
        appearances: _,
        unstated: _,
    }
    struct ArrangementMove { step, occurrences: _ }
    enum Boolean { NewBody, Apply { targets, op: _ } }
    struct ConstructionInput { value: _, role: _, reversed: _, reference }
}

impl WireWalk for Container {
    fn walk_wire<'a>(&'a self, _owner: &'a str, out: &mut WireFound<'a>) {
        match self {
            Self::Ordered {
                rollback: _,
                placement,
                members: _,
                kind: _,
                id,
                folders: _,
                name: _,
            } => {
                let owner = id.as_str();
                placement.walk_wire(owner, out);
            }
            Self::Unordered {
                members: _,
                kind: _,
                id: _,
                name: _,
            }
            | Self::Unstated { members: _, id: _ } => {}
        }
    }
}

wire_fields! {
    struct Datum, recorded { source_settings, native_options, link, element }
    enum DatumElement { Points(v0), Axis(v0), Plane(v0), Frame(v0) }
    struct Derivation { source, piece: _, mode, link: _ }
    enum DerivationMode {
        Project,
        Include,
        Intersect,
        Silhouette,
        Offset { distance: _ },
        OntoFaces { faces, direction },
        Native(_),
    }
    struct DesignConfiguration, by_id {
        scope: _,
        parent: _,
        overrides,
        native_ref: _,
        name: _,
        position: _,
        materials,
        id: _,
        comment: _,
        active_arrangements: _,
        unstated: _,
    }
    struct DesignParameter, by_id, recorded {
        value: _,
        unit: _,
        tolerance: _,
        decimals: _,
        source_settings,
        scope: _,
        owner: _,
        position: _,
        native_ref: _,
        native_options,
        name: _,
        kind: _,
        id: _,
        display: _,
        definition,
        comment: _,
    }
    struct DesignScope {
        unproduced: _,
        roots: _,
        occurrences,
        definition: _,
        current: _,
        active_configuration: _,
        active_arrangements: _,
        unstated: _,
    }
}

impl<S: SketchSpace> WireWalk for DistanceAxis<S> {
    fn walk_wire<'a>(&'a self, owner: &'a str, out: &mut WireFound<'a>) {
        crate::walk_bound::walk_bound!(self, walk_wire(owner, out), enum {
            Aligned,
            Horizontal,
            Vertical,
            Along(v0),
        });
    }
}

impl<S: SketchSpace> WireWalk for EntityDefinition<S> {
    fn walk_wire<'a>(&'a self, owner: &'a str, out: &mut WireFound<'a>) {
        crate::walk_bound::walk_bound!(self, walk_wire(owner, out), enum {
            Free(_),
            Defined { solved: _, form },
        });
    }
}

impl<S: SketchSpace> WireWalk for EntityForm<S> {
    fn walk_wire<'a>(&'a self, owner: &'a str, out: &mut WireFound<'a>) {
        crate::walk_bound::walk_bound!(self, walk_wire(owner, out), enum {
            Interpolated(_),
            Conic { rho: _ },
            Derived(v0),
            Text(_),
            BlockInstance(_),
            Instanced { of: _, instance: _ },
            Frame,
            Native(_),
        });
    }
}

wire_fields! {
    struct Feature, by_id {
        suppressed: _,
        placement,
        native_ref: _,
        name: _,
        id: _,
        definition,
        component: _,
        driven_by: _,
        unstated: _,
    }
    struct FeatureDefinition { refine: _, operation, fuzzy_tolerance: _, assembly }
}

impl WireWalk for FeatureOperation {
    fn walk_wire<'a>(&'a self, owner: &'a str, out: &mut WireFound<'a>) {
        match self {
            Self::Sketch(_) => {}
            Self::SpatialSketch(_) => {}
            Self::Spreadsheet(_) => {}
            Self::Datum(v0) => {
                v0.walk_wire(owner, out);
            }
            Self::Extrude(v0) => {
                v0.walk_wire(owner, out);
            }
            Self::Revolve(v0) => {
                v0.walk_wire(owner, out);
            }
            Self::Sweep(v0) => {
                v0.walk_wire(owner, out);
            }
            Self::HelicalSweep(v0) => {
                v0.walk_wire(owner, out);
            }
            Self::Rib(v0) => {
                v0.walk_wire(owner, out);
            }
            Self::Primitive(v0) => {
                v0.walk_wire(owner, out);
            }
            Self::Loft(v0) => {
                v0.walk_wire(owner, out);
            }
            Self::Fillet(v0) => {
                v0.walk_wire(owner, out);
            }
            Self::Chamfer(v0) => {
                v0.walk_wire(owner, out);
            }
            Self::Shell(v0) => {
                v0.walk_wire(owner, out);
            }
            Self::Draft(v0) => {
                v0.walk_wire(owner, out);
            }
            Self::Thicken(v0) => {
                v0.walk_wire(owner, out);
            }
            Self::Offset(v0) => {
                v0.walk_wire(owner, out);
            }
            Self::Hole(v0) => {
                v0.walk_wire(owner, out);
            }
            Self::Thread(v0) => {
                v0.walk_wire(owner, out);
            }
            Self::Emboss(v0) => {
                v0.walk_wire(owner, out);
            }
            Self::Dome(v0) => {
                v0.walk_wire(owner, out);
            }
            Self::Decal(v0) => {
                v0.walk_wire(owner, out);
            }
            Self::Pattern(v0) => {
                v0.walk_wire(owner, out);
            }
            Self::TemplateInstance(v0) => {
                v0.walk_wire(owner, out);
            }
            Self::Combine(v0) => {
                v0.walk_wire(owner, out);
            }
            Self::Split(v0) => {
                v0.walk_wire(owner, out);
            }
            Self::DeleteBodies(v0) => {
                v0.walk_wire(owner, out);
            }
            Self::ReverseBodies(v0) => {
                v0.walk_wire(owner, out);
            }
            Self::Extract(v0) => {
                v0.walk_wire(owner, out);
            }
            Self::TransformBodies(v0) => {
                v0.walk_wire(owner, out);
            }
            Self::Flex(v0) => {
                v0.walk_wire(owner, out);
            }
            Self::MoveFaces(v0) => {
                v0.walk_wire(owner, out);
            }
            Self::DeleteFaces(v0) => {
                v0.walk_wire(owner, out);
            }
            Self::ReplaceFaces(v0) => {
                v0.walk_wire(owner, out);
            }
            Self::Graft(v0) => {
                v0.walk_wire(owner, out);
            }
            Self::Patch(v0) => {
                v0.walk_wire(owner, out);
            }
            Self::Knit(v0) => {
                v0.walk_wire(owner, out);
            }
            Self::Unsew(v0) => {
                v0.walk_wire(owner, out);
            }
            Self::UnsewFaces(v0) => {
                v0.walk_wire(owner, out);
            }
            Self::Extend(v0) => {
                v0.walk_wire(owner, out);
            }
            Self::ImplicitSweep(v0) => {
                v0.walk_wire(owner, out);
            }
            Self::BoundaryFill(v0) => {
                v0.walk_wire(owner, out);
            }
            Self::Curve(v0) => {
                v0.walk_wire(owner, out);
            }
            Self::Form(v0) => {
                v0.walk_wire(owner, out);
            }
            Self::SheetMetal(v0) => {
                v0.walk_wire(owner, out);
            }
            Self::Mesh(v0) => {
                v0.walk_wire(owner, out);
            }
            Self::Place(v0) => {
                v0.walk_wire(owner, out);
            }
            Self::PlaceSet(v0) => {
                v0.walk_wire(owner, out);
            }
            Self::Joint(v0) => {
                v0.walk_wire(owner, out);
            }
            Self::RigidGroup(v0) => {
                v0.walk_wire(owner, out);
            }
            Self::ComponentPattern(v0) => {
                v0.walk_wire(owner, out);
            }
            Self::MirrorComponents(v0) => {
                v0.walk_wire(owner, out);
            }
            Self::MaterialRemoval => {}
            Self::Stored {
                tessellations: _,
                source_settings,
                origin,
                native_options,
                bodies: _,
            } => {
                out.record_native_options(owner, native_options, source_settings);
                source_settings.walk_wire(owner, out);
                origin.walk_wire(owner, out);
                native_options.walk_wire(owner, out);
            }
            Self::Unresolved {
                source_settings,
                native_options,
                family: _,
            }
            | Self::Native {
                source_settings,
                native_options,
                kind: _,
                marker: _,
            } => {
                out.record_native_options(owner, native_options, source_settings);
                source_settings.walk_wire(owner, out);
                native_options.walk_wire(owner, out);
            }
        }
    }
}

wire_fields! {
    struct FeatureStateOverride { suppressed: _, definition }
    enum InputReference { Picks(v0), Built(v0) }
    struct Link {
        transform: _,
        state: _,
        source,
        scale: _,
        native_ref: _,
        document: _,
        associative: _,
    }
    struct MaterialOverride { target, material: _ }
}

impl WireWalk for NativeOption {
    fn walk_wire<'a>(&'a self, owner: &'a str, out: &mut WireFound<'a>) {
        let mut pending = vec![self];
        while let Some(value) = pending.pop() {
            match value {
                Self::Selection(v0) => v0.walk_wire(owner, out),
                Self::OrderedSelection(v0) => v0.walk_wire(owner, out),
                Self::List(values) => pending.extend(values.iter().rev()),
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
    }
}

wire_fields! {
    struct OccurrenceDesign {
        parameters,
        grounded: _,
        flexible: _,
        configuration: _,
        arrangements: _,
    }
}

impl<S: SketchSpace> WireWalk for Operand<S> {
    fn walk_wire<'a>(&'a self, owner: &'a str, out: &mut WireFound<'a>) {
        crate::walk_bound::walk_bound!(self, walk_wire(owner, out), enum {
            Entity(_),
            Frame(_),
            Model(v0),
        });
    }
}

wire_fields! {
    struct Overrides { parameters, occurrences: _, features, definitions: _ }
    enum ParameterDefinition { Expression(v0), Driven, Assigned(_), Unset }
    struct ParameterOverride { value: _, expression }
    struct ParameterProgram, by_id { stage: _, scope: _, owner: _, name: _, id: _, body }
    enum PickDomain {
        EdgeInterval { start: _, end: _ },
        Limits { start, end },
        Fragment(_),
        Containing(_),
    }
    enum ProgramBody { Neutral(v0), Source { tokens: _, dialect: _ } }
    enum ProjectionDirection { SurfaceNormal, SketchNormal, Along(v0), Native(_) }
    struct Publication, by_id { target, scope: _, name: _, id: _ }
    struct RuleTerm<O> where O: MemberOrder { seeds, rule, propagation: _ }
    enum SectionCondition {
        Free { support },
        Default,
        Direction { weight: _, direction, angle: _ },
        NormalToProfile { weight: _, angle: _ },
        Tangent { weight: _, support, flip: _ },
        Curvature { weight: _, support, flip: _ },
        Native(_),
    }
    enum SelectionRule {
        Explicit,
        All { kind: _ },
        Of { kind: _ },
        LoopEdges,
        Boundary,
        Chain { end },
        Region { boundary },
        Intersection { with },
        Affected,
        Native(_),
    }
    struct SheetOutput { solid: _, boolean }
    struct Sketch, by_id, recorded {
        source_settings,
        solve: _,
        loops: _,
        plane,
        origin: _,
        owner: _,
        native_ref: _,
        native_options,
        name: _,
        id: _,
    }
}

impl<S: SketchSpace> WireWalk for SketchPattern<S> {
    fn walk_wire<'a>(&'a self, owner: &'a str, out: &mut WireFound<'a>) {
        crate::walk_bound::walk_bound!(self, walk_wire(owner, out), struct {
            seeds: _,
            layout,
            instances: _,
        });
    }
}

impl<S: SketchSpace> WireWalk for SketchPatternAxis<S> {
    fn walk_wire<'a>(&'a self, owner: &'a str, out: &mut WireFound<'a>) {
        crate::walk_bound::walk_bound!(self, walk_wire(owner, out), struct {
            spacing,
            sides,
            direction,
        });
    }
}

impl<S: SketchSpace> WireWalk for SketchPatternDirection<S> {
    fn walk_wire<'a>(&'a self, owner: &'a str, out: &mut WireFound<'a>) {
        crate::walk_bound::walk_bound!(self, walk_wire(owner, out), enum {
            Along { reversed: _, line },
            Angle(_),
        });
    }
}

impl<S: SketchSpace> WireWalk for SketchPatternLayout<S> {
    fn walk_wire<'a>(&'a self, owner: &'a str, out: &mut WireFound<'a>) {
        crate::walk_bound::walk_bound!(self, walk_wire(owner, out), enum {
            Linear { directions },
            Circular { spacing, sides, center },
            Native(_),
        });
    }
}

wire_fields! {
    enum SketchPlane { Placed(v0), Block }
}

impl WireWalk for SketchRegion {
    fn walk_wire<'a>(&'a self, _owner: &'a str, _out: &mut WireFound<'a>) {
        let Self { outer: _, holes: _ } = self;
    }
}

impl<S: SketchSpace> WireWalk for SketchRelation<S> {
    fn walk_wire<'a>(&'a self, owner: &'a str, out: &mut WireFound<'a>) {
        crate::walk_bound::walk_bound!(self, walk_wire(owner, out), enum {
            Coincident { b, a },
            Concentric { b, a },
            Collinear { b, a },
            Parallel { b, a },
            Perpendicular { b, a },
            Tangent { contact: _, b, a },
            Curvature { contact: _, b, a },
            Horizontal { b, a },
            Vertical { b, a },
            Midpoint { point: _, of },
            Symmetric { b, about, a },
            Equal { members },
            EqualDistance { second, first },
            Fixed { of },
            Distance { value: _, doubled: _, b, along, a },
            Angle { value: _, sector: _, between },
            Radial { value: _, of: _, measure: _ },
            Length { value: _, of: _ },
            Offset(_),
            Pattern(v0),
            Polygon(_),
            Slot(_),
            Pierce { point: _, curve },
            Weight { value: _, pole: _ },
            FixedLength { of: _ },
            FixedAngle { of: _ },
            Native { values: _, operands, kind: _ },
        });
    }
}

wire_fields! {
    struct SolidOutput { boolean, body: _ }
    struct SourceMode, recorded { source_settings, native_options, method: _, codec: _ }
    struct SpatialSketch, by_id, recorded {
        source_settings,
        solve: _,
        owner: _,
        native_ref: _,
        native_options,
        name: _,
        id: _,
    }
    enum Statement { Assign { value, target: _ }, If { then, otherwise, condition } }
    enum StoredOrigin { Base {}, Imported {}, Snapshot {}, Linked(v0) }
    enum Support { Faces(v0), Computed }
    enum Targets { All, Selected(v0) }
}
