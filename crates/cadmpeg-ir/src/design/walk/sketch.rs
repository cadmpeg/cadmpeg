// SPDX-License-Identifier: Apache-2.0
//! The walk over sketches (§6.1).

use crate::design::ops::sketch::{
    AngleOperands, BlockInstance, Derivation, DerivationMode, DistanceAxis, EntityDefinition,
    EntityForm, InterpolatedSpline, Operand, Sketch, SketchConstraint, SketchEntity, SketchOffset,
    SketchPattern, SketchPatternAxis, SketchPatternDirection, SketchPatternLayout, SketchPlane,
    SketchRelation, SketchSpace, SketchText, SpatialSketch, SplineHandle, TextContent,
};

walk_fields! {
    enum AngleOperands<S> where S: SketchSpace { Between(f0), Sweep(_), Points(_) }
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
    enum DistanceAxis<S> where S: SketchSpace {
            Along(f0),
            Aligned,
            Horizontal,
            Vertical,
        }
    enum EntityDefinition<S> where S: SketchSpace { Defined { form, solved: _ }, Free(_) }
    enum EntityForm<S> where S: SketchSpace {
            Derived(f0),
            Interpolated(f0),
            Conic { rho },
            Text(f0),
            BlockInstance(f0),
            Instanced { instance: _, of: _ },
            Frame,
            Native(_),
        }
    struct InterpolatedSpline<S> where S: SketchSpace { degree: _, closed: _, handles }
    enum Operand<S> where S: SketchSpace { Model(f0), Entity(_), Frame(_) }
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
    struct SketchConstraint<S> where S: SketchSpace {
            active,
            relation,
            native_options,
            source_settings,
            id: _,
            sketch: _,
            name: _,
            native_ref: _,
        }
    struct SketchEntity<S> where S: SketchSpace {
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
        }
    struct SketchOffset<S> where S: SketchSpace { pairs: _, distance }
    struct SketchPattern<S> where S: SketchSpace { seeds: _, layout, instances: _ }
    struct SketchPatternAxis<S> where S: SketchSpace { direction, spacing, sides }
    enum SketchPatternDirection<S> where S: SketchSpace { Along { line, reversed: _ }, Angle(f0) }
    enum SketchPatternLayout<S> where S: SketchSpace {
            Linear { directions },
            Circular { center, spacing, sides },
            Native(_),
        }
    enum SketchPlane { Placed(f0), Block }
    enum SketchRelation<S> where S: SketchSpace {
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
            Distance { value, a, b, doubled: _, sides: _, along },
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
        }
    struct SketchText<S> where S: SketchSpace { text, layout: _ }
    struct SpatialSketch {
        id: _,
        owner,
        name: _,
        solve: _,
        native_options,
        source_settings,
        native_ref: _,
    }
    struct SplineHandle<S> where S: SketchSpace { direction: _, magnitude, curvature: _ }
    struct TextContent {
        content: _,
        font: _,
        height,
        width_factor,
        angle,
        mirror: _,
        horizontal: _,
        vertical: _,
        horizontal_box: _,
        vertical_box: _,
        tracking,
        oblique,
        filled,
    }
}
