// SPDX-License-Identifier: Apache-2.0
//! The walk over sketches (§6.1).

use cadmpeg_core::CodecError;

use crate::design::ops::sketch::{
    AngleOperands, Derivation, DerivationMode, DistanceAxis, EntityDefinition, EntityForm, Operand,
    Sketch, SketchConstraint, SketchEntity, SketchPattern, SketchPatternAxis,
    SketchPatternDirection, SketchPatternLayout, SketchPlane, SketchRelation, SketchSpace,
    SpatialSketch,
};

use super::{Visit, Walk};

impl<S: SketchSpace> Walk for AngleOperands<S> {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        crate::walk_bound::walk_bound!(self, into, enum { Between(f0), Sweep(_), Points(_) })
    }
}

normalize_fields! {
    struct Derivation { mode, source, piece: _, link: _ }
    enum DerivationMode {
        OntoFaces { faces, direction },
        Project,
        Include,
        Intersect,
        Silhouette,
        Offset { distance: _ },
        Native(_),
    }
}

impl<S: SketchSpace> Walk for DistanceAxis<S> {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        crate::walk_bound::walk_bound!(self, into, enum {
            Along(f0),
            Aligned,
            Horizontal,
            Vertical,
        })
    }
}

impl<S: SketchSpace> Walk for EntityDefinition<S> {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        crate::walk_bound::walk_bound!(self, into, enum { Defined { form, solved: _ }, Free(_) })
    }
}

impl<S: SketchSpace> Walk for EntityForm<S> {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        crate::walk_bound::walk_bound!(self, into, enum {
            Derived(f0),
            Interpolated(_),
            Conic { rho: _ },
            Text(_),
            BlockInstance(_),
            Instanced { instance: _, of: _ },
            Frame,
            Native(_),
        })
    }
}

impl<S: SketchSpace> Walk for Operand<S> {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        crate::walk_bound::walk_bound!(self, into, enum { Model(f0), Entity(_), Frame(_) })
    }
}

normalize_fields! {
    struct Sketch {
        id: _,
        owner: _,
        name: _,
        plane,
        origin: _,
        solve: _,
        loops: _,
        native_options,
        source_settings,
        native_ref: _,
    }
}

impl<S: SketchSpace> Walk for SketchConstraint<S> {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        crate::walk_bound::walk_bound!(self, into, struct {
            id: _,
            sketch: _,
            relation,
            name: _,
            active: _,
            native_options,
            source_settings,
            native_ref: _,
        })
    }
}

impl<S: SketchSpace> Walk for SketchEntity<S> {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        crate::walk_bound::walk_bound!(self, into, struct {
            id: _,
            sketch: _,
            definition,
            roles: _,
            construction: _,
            centerline: _,
            native: _,
            native_options,
            source_settings,
            native_ref: _,
        })
    }
}

impl<S: SketchSpace> Walk for SketchPattern<S> {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        crate::walk_bound::walk_bound!(self, into, struct { seeds: _, layout, instances: _ })
    }
}

impl<S: SketchSpace> Walk for SketchPatternAxis<S> {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        crate::walk_bound::walk_bound!(self, into, struct { direction, spacing, sides })
    }
}

impl<S: SketchSpace> Walk for SketchPatternDirection<S> {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        crate::walk_bound::walk_bound!(self, into, enum { Along { line, reversed: _ }, Angle(_) })
    }
}

impl<S: SketchSpace> Walk for SketchPatternLayout<S> {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        crate::walk_bound::walk_bound!(self, into, enum {
            Linear { directions },
            Circular { center, spacing, sides },
            Native(_),
        })
    }
}

normalize_fields! {
    enum SketchPlane {
        Placed(f0),
        Block,
    }
}

impl<S: SketchSpace> Walk for SketchRelation<S> {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        crate::walk_bound::walk_bound!(self, into, enum {
            Coincident { a, b },
            Concentric { a, b },
            Collinear { a, b },
            Parallel { a, b },
            Perpendicular { a, b },
            Tangent { a, b, contact: _ },
            Curvature { a, b, contact: _ },
            Horizontal { a, b },
            Vertical { a, b },
            Midpoint { point: _, of },
            Symmetric { a, b, about },
            Equal { members },
            EqualDistance { first, second },
            Fixed { of },
            Distance { a, b, along, doubled: _, value: _ },
            Angle { between, sector: _, value: _ },
            Pattern(f0),
            Pierce { point: _, curve },
            Native { kind: _, operands, values: _ },
            Radial { of: _, measure: _, value: _ },
            Length { of: _, value: _ },
            Offset(_),
            Polygon(_),
            Slot(_),
            Weight { pole: _, value: _ },
            FixedLength { of: _ },
            FixedAngle { of: _ },
        })
    }
}

normalize_fields! {
    struct SpatialSketch {
        id: _,
        owner: _,
        name: _,
        solve: _,
        native_options,
        source_settings,
        native_ref: _,
    }
}
