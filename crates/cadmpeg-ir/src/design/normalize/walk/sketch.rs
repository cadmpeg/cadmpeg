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
        match self {
            Self::Between(f0) => f0.walk(into),
            Self::Sweep(_) | Self::Points(_) => Ok(()),
        }
    }
}

normalize_fields! {
    struct Derivation { mode, source, piece: _, link: _ }
}

impl Walk for DerivationMode {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        match self {
            Self::OntoFaces { faces, direction } => {
                faces.walk(into)?;
                direction.walk(into)?;
                Ok(())
            }
            Self::Project
            | Self::Include
            | Self::Intersect
            | Self::Silhouette
            | Self::Offset { distance: _ }
            | Self::Native(_) => Ok(()),
        }
    }
}

impl<S: SketchSpace> Walk for DistanceAxis<S> {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        match self {
            Self::Along(f0) => f0.walk(into),
            Self::Aligned | Self::Horizontal | Self::Vertical => Ok(()),
        }
    }
}

impl<S: SketchSpace> Walk for EntityDefinition<S> {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        match self {
            Self::Defined { form, solved: _ } => form.walk(into),
            Self::Free(_) => Ok(()),
        }
    }
}

impl<S: SketchSpace> Walk for EntityForm<S> {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        match self {
            Self::Derived(f0) => f0.walk(into),
            Self::Interpolated(_)
            | Self::Conic { rho: _ }
            | Self::Text(_)
            | Self::BlockInstance(_)
            | Self::Instanced { instance: _, of: _ }
            | Self::Frame
            | Self::Native(_) => Ok(()),
        }
    }
}

impl<S: SketchSpace> Walk for Operand<S> {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        match self {
            Self::Model(f0) => f0.walk(into),
            Self::Entity(_) | Self::Frame(_) => Ok(()),
        }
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
        let Self {
            seeds: _,
            layout,
            instances: _,
        } = self;
        layout.walk(into)?;
        Ok(())
    }
}

impl<S: SketchSpace> Walk for SketchPatternAxis<S> {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        crate::walk_bound::walk_bound!(self, into, struct { direction, spacing, sides })
    }
}

impl<S: SketchSpace> Walk for SketchPatternDirection<S> {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        match self {
            Self::Along { line, reversed: _ } => line.walk(into),
            Self::Angle(_) => Ok(()),
        }
    }
}

impl<S: SketchSpace> Walk for SketchPatternLayout<S> {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        match self {
            Self::Linear { directions } => directions.walk(into),
            Self::Circular {
                center,
                spacing,
                sides,
            } => {
                center.walk(into)?;
                spacing.walk(into)?;
                sides.walk(into)?;
                Ok(())
            }
            Self::Native(_) => Ok(()),
        }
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
