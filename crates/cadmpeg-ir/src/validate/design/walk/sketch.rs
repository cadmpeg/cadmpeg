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
        match self {
            Self::Between(f0) => f0.walk(into),
            Self::Sweep(_) | Self::Points(_) => Ok(()),
        }
    }
}

impl Walk for BlockInstance {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        let Self {
            block,
            angle,
            scale,
            placement: _,
        } = self;
        block.walk(into)?;
        angle.walk(into)?;
        scale.walk(into)?;
        Ok(())
    }
}

collect_fields! {
    struct Derivation { mode, source, piece: _, link: _ }
}

impl Walk for DerivationMode {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        match self {
            Self::OntoFaces { faces, direction } => {
                faces.walk(into)?;
                direction.walk(into)?;
                Ok(())
            }
            Self::Offset { distance } => distance.walk(into),
            Self::Project
            | Self::Include
            | Self::Intersect
            | Self::Silhouette
            | Self::Native(_) => Ok(()),
        }
    }
}

impl<S: SketchSpace> Walk for DistanceAxis<S> {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        match self {
            Self::Along(f0) => f0.walk(into),
            Self::Aligned | Self::Horizontal | Self::Vertical => Ok(()),
        }
    }
}

impl<S: SketchSpace> Walk for EntityDefinition<S> {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        match self {
            Self::Defined { form, solved: _ } => form.walk(into),
            Self::Free(_) => Ok(()),
        }
    }
}

impl<S: SketchSpace> Walk for EntityForm<S> {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        match self {
            Self::Derived(f0) => f0.walk(into),
            Self::Interpolated(f0) => f0.walk(into),
            Self::Conic { rho } => rho.walk(into),
            Self::Text(f0) => f0.walk(into),
            Self::BlockInstance(f0) => f0.walk(into),
            Self::Instanced { instance: _, of: _ } | Self::Frame | Self::Native(_) => Ok(()),
        }
    }
}

impl<S: SketchSpace> Walk for InterpolatedSpline<S> {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        let Self {
            degree: _,
            closed: _,
            handles,
        } = self;
        handles.walk(into)?;
        Ok(())
    }
}

impl<S: SketchSpace> Walk for Operand<S> {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        match self {
            Self::Model(f0) => f0.walk(into),
            Self::Entity(_) | Self::Frame(_) => Ok(()),
        }
    }
}

impl Walk for Sketch {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        let Self {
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
        } = self;
        owner.walk(into)?;
        plane.walk(into)?;
        native_options.walk(into)?;
        source_settings.walk(into)?;
        Ok(())
    }
}

impl<S: SketchSpace> Walk for SketchConstraint<S> {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        let Self {
            id: _,
            sketch: _,
            relation,
            name: _,
            active,
            native_options,
            source_settings,
            native_ref: _,
        } = self;
        active.walk(into)?;
        relation.walk(into)?;
        native_options.walk(into)?;
        source_settings.walk(into)?;
        Ok(())
    }
}

impl<S: SketchSpace> Walk for SketchEntity<S> {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        let Self {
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
        } = self;
        definition.walk(into)?;
        native_options.walk(into)?;
        source_settings.walk(into)?;
        Ok(())
    }
}

impl<S: SketchSpace> Walk for SketchOffset<S> {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        let Self { pairs: _, distance } = self;
        distance.walk(into)?;
        Ok(())
    }
}

impl<S: SketchSpace> Walk for SketchPattern<S> {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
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
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        crate::walk_bound::walk_bound!(self, into, struct { direction, spacing, sides })
    }
}

impl<S: SketchSpace> Walk for SketchPatternDirection<S> {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        match self {
            Self::Along { line, reversed: _ } => line.walk(into),
            Self::Angle(f0) => f0.walk(into),
        }
    }
}

impl<S: SketchSpace> Walk for SketchPatternLayout<S> {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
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

impl Walk for SketchPlane {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        match self {
            Self::Placed(f0) => f0.walk(into),
            Self::Block => Ok(()),
        }
    }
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
        let Self { text, layout: _ } = self;
        text.walk(into)?;
        Ok(())
    }
}

impl Walk for SpatialSketch {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        let Self {
            id: _,
            owner,
            name: _,
            solve: _,
            native_options,
            source_settings,
            native_ref: _,
        } = self;
        owner.walk(into)?;
        native_options.walk(into)?;
        source_settings.walk(into)?;
        Ok(())
    }
}

impl<S: SketchSpace> Walk for SplineHandle<S> {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        let Self {
            direction: _,
            magnitude,
            curvature: _,
        } = self;
        magnitude.walk(into)?;
        Ok(())
    }
}

impl Walk for TextContent {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        let Self {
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
        } = self;
        height.walk(into)?;
        width_factor.walk(into)?;
        angle.walk(into)?;
        tracking.walk(into)?;
        oblique.walk(into)?;
        filled.walk(into)?;
        Ok(())
    }
}
