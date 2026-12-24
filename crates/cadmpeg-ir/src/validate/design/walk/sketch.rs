// SPDX-License-Identifier: Apache-2.0
//! The walk over sketches (§6.1).

use cadmpeg_core::CodecError;

use crate::design::ops::sketch::{
    AngleOperands, BlockInstance, Derivation, DerivationMode, DistanceAxis, EntityDefinition,
    EntityForm, InterpolatedSpline, Operand, Sketch, SketchConstraint, SketchEntity, SketchOffset,
    SketchPattern, SketchPatternAxis, SketchPatternDirection, SketchPatternLayout, SketchPlane,
    SketchRelation, SketchSpace, SketchText, SpatialSketch, SplineHandle, TextContent,
};

use super::{Collect, Walk};

impl<S: SketchSpace> Walk for AngleOperands<S> {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        crate::walk_bound::walk_bound!(self, into, enum { Between(f0), Sweep(_), Points(_) })
    }
}

collect_fields! {
    struct BlockInstance { block, angle, scale, placement: _ }
    struct Derivation { mode, source, piece: _, link: _ }
    enum DerivationMode {
        OntoFaces { faces, direction },
        Offset { distance },
        Project,
        Include,
        Intersect,
        Silhouette,
        Native(_),
    }
}

impl<S: SketchSpace> Walk for DistanceAxis<S> {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        crate::walk_bound::walk_bound!(self, into, enum {
            Along(f0),
            Aligned,
            Horizontal,
            Vertical,
        })
    }
}

impl<S: SketchSpace> Walk for EntityDefinition<S> {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        crate::walk_bound::walk_bound!(self, into, enum { Defined { form, solved: _ }, Free(_) })
    }
}

impl<S: SketchSpace> Walk for EntityForm<S> {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        crate::walk_bound::walk_bound!(self, into, enum {
            Derived(f0),
            Interpolated(f0),
            Conic { rho },
            Text(f0),
            BlockInstance(f0),
            Instanced { instance: _, of: _ },
            Frame,
            Native(_),
        })
    }
}

impl<S: SketchSpace> Walk for InterpolatedSpline<S> {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        crate::walk_bound::walk_bound!(self, into, struct { degree: _, closed: _, handles })
    }
}

impl<S: SketchSpace> Walk for Operand<S> {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        crate::walk_bound::walk_bound!(self, into, enum { Model(f0), Entity(_), Frame(_) })
    }
}

collect_fields! {
    struct Sketch {
        id: _,
        owner,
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
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        crate::walk_bound::walk_bound!(self, into, struct {
            active,
            relation,
            native_options,
            source_settings,
            id: _,
            sketch: _,
            name: _,
            native_ref: _,
        })
    }
}

impl<S: SketchSpace> Walk for SketchEntity<S> {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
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

impl<S: SketchSpace> Walk for SketchOffset<S> {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        crate::walk_bound::walk_bound!(self, into, struct { pairs: _, distance })
    }
}

impl<S: SketchSpace> Walk for SketchPattern<S> {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        crate::walk_bound::walk_bound!(self, into, struct { seeds: _, layout, instances: _ })
    }
}

impl<S: SketchSpace> Walk for SketchPatternAxis<S> {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        crate::walk_bound::walk_bound!(self, into, struct { direction, spacing, sides })
    }
}

impl<S: SketchSpace> Walk for SketchPatternDirection<S> {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        crate::walk_bound::walk_bound!(self, into, enum { Along { line, reversed: _ }, Angle(f0) })
    }
}

impl<S: SketchSpace> Walk for SketchPatternLayout<S> {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        crate::walk_bound::walk_bound!(self, into, enum {
            Linear { directions },
            Circular { center, spacing, sides },
            Native(_),
        })
    }
}

collect_fields! {
    enum SketchPlane { Placed(f0), Block }
}

impl<S: SketchSpace> Walk for SketchRelation<S> {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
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
            Distance { value, a, b, doubled: _, along },
            Angle { value, sector: _, between },
            Pattern(f0),
            Pierce { point: _, curve },
            Native { kind: _, values, operands },
            Radial { of: _, measure: _, value },
            Length { of: _, value },
            Offset(f0),
            Weight { pole: _, value },
            Polygon(_),
            Slot(_),
            FixedLength { of: _ },
            FixedAngle { of: _ },
        })
    }
}

impl<S: SketchSpace> Walk for SketchText<S> {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        crate::walk_bound::walk_bound!(self, into, struct { text, layout: _ })
    }
}

collect_fields! {
    struct SpatialSketch {
        id: _,
        owner,
        name: _,
        solve: _,
        native_options,
        source_settings,
        native_ref: _,
    }
}

impl<S: SketchSpace> Walk for SplineHandle<S> {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        crate::walk_bound::walk_bound!(self, into, struct { direction: _, magnitude, curvature: _ })
    }
}

collect_fields! {
    struct TextContent {
        content: _,
        font: _,
        height,
        width_factor,
        angle,
        horizontal: _,
        vertical: _,
        horizontal_box: _,
        vertical_box: _,
        tracking,
        oblique,
        filled,
    }
}
