// SPDX-License-Identifier: Apache-2.0
//! Mirrored, scaled, and offset copies of an object's shape, stated from the
//! records their properties stored.

use std::collections::BTreeMap;

use cadmpeg_ir::design::construction::PlaneValue;
use cadmpeg_ir::design::ops::body::{
    Pattern, PatternInstances, PatternSeeds, ScaleFactors, TransformBodies, TransformMode,
    TransformStep, Transformation,
};
use cadmpeg_ir::design::ops::dressup::{Offset, OffsetResult, OffsetSet};
use cadmpeg_ir::design::ops::shared::{Locus, MirrorLayout, PatternLayout};
use cadmpeg_ir::design::options::SheetOutput;
use cadmpeg_ir::scalar::NonZeroReal;

use crate::design::shape_copy::{ReadFactors, ReadMirror, ReadOffset, ReadOffsetExtent, ReadScale};

use super::dressup::{face_meeting, offset_join, offset_settings};
use super::{
    across, kinds, unread, Boolean, Construction, ConstructionInput, Dimension, FeatureOperation,
    FinitePoint3, InputReference, Length, LossNote, NativeOption, Stating,
};

/// The design mirror of `read`, and whether a stored operand is not in it.
pub(super) fn mirror(
    read: &ReadMirror,
    stating: &Stating<'_>,
    losses: &mut Vec<LossNote>,
) -> (FeatureOperation, bool) {
    let picks = stating.picks(&read.source);
    let mut dropped = Vec::new();
    if picks.is_none() {
        dropped.push("mirror source");
    }
    let resolved = across(read.normal).map(|x_axis| PlaneValue {
        origin: read.origin,
        normal: read.normal,
        x_axis,
    });
    if resolved.is_none() {
        dropped.push("mirror plane frame");
    }
    stating.note(&dropped, losses);
    let plane = Construction::<kinds::Plane> {
        inputs: read
            .plane
            .iter()
            .map(|property| ConstructionInput {
                role: None,
                reference: Some(InputReference::Picks(unread(
                    Some(property),
                    &stating.anchor,
                ))),
                value: None,
                reversed: None,
            })
            .collect(),
        after: Vec::new(),
        solution: None,
        mode: None,
        resolved,
        resolved_in: BTreeMap::new(),
    };
    let operation = FeatureOperation::Pattern(Box::new(Pattern {
        seeds: PatternSeeds::Bodies {
            bodies: stating.selection(picks, &read.source.property),
            join: Some(false),
        },
        layout: PatternLayout::Mirror(MirrorLayout {
            plane,
            stitch_tolerance: None,
        }),
        instances: PatternInstances::Implicit(Vec::new()),
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    }));
    (operation, false)
}

/// The design scale of `read`, and whether a stored operand is not in it.
/// `None` for a reflection, which is no scale.
pub(super) fn scale(
    read: &ReadScale,
    stating: &Stating<'_>,
    losses: &mut Vec<LossNote>,
) -> Option<(FeatureOperation, bool)> {
    let factors = match read.factors {
        ReadFactors::Uniform(factor) => {
            ScaleFactors::Uniform(stating.dimension("UniformScale", factor, factor.get()))
        }
        ReadFactors::PerAxis(factors) => {
            let signs = factors.map(NonZeroReal::get);
            if signs.iter().all(|factor| factor.abs() == 1.0)
                && signs.iter().filter(|factor| **factor < 0.0).count() == 1
            {
                stating.note(&["scale"], losses);
                return None;
            }
            let [x, y, z] = factors;
            ScaleFactors::PerAxis {
                factors: [
                    Some(stating.dimension("XScale", x, x.get())),
                    Some(stating.dimension("YScale", y, y.get())),
                    Some(stating.dimension("ZScale", z, z.get())),
                ],
                frame: None,
            }
        }
    };
    let picks = stating.picks(&read.base);
    if picks.is_none() {
        stating.note(&["scale base"], losses);
    }
    let center = Construction::<kinds::Point> {
        inputs: Vec::new(),
        after: Vec::new(),
        solution: None,
        mode: None,
        resolved: Some(FinitePoint3::ZERO),
        resolved_in: BTreeMap::new(),
    };
    let operation = FeatureOperation::TransformBodies(Box::new(TransformBodies {
        bodies: stating.selection(picks, &read.base.property),
        transformation: Transformation {
            steps: vec![TransformStep::Scale {
                center: Some(Locus::Point(Box::new(center))),
                factors: Some(factors),
            }],
            resolved: None,
        },
        mode: Some(TransformMode::Copy {
            count: Some(Dimension::Literal(1)),
            divisions: Some(Dimension::Literal(1)),
        }),
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    }));
    Some((operation, false))
}

/// The design offset of `read`, and whether a stored operand is not in it.
/// `None` for the offset of a wire in its plane, which moves no face.
pub(super) fn offset(
    read: &ReadOffset,
    stating: &Stating<'_>,
    losses: &mut Vec<LossNote>,
) -> Option<(FeatureOperation, bool)> {
    if read.extent == ReadOffsetExtent::Planar {
        return None;
    }
    let picks = stating.picks(&read.source);
    if picks.is_none() {
        stating.note(&["offset source"], losses);
    }
    let distance = Length::from(read.distance);
    let operation = FeatureOperation::Offset(Box::new(Offset {
        sets: vec![OffsetSet {
            faces: stating.selection(picks, &read.source.property),
            distance: Some(stating.dimension("Value", distance, distance.get())),
        }],
        result: OffsetResult::Copy(SheetOutput {
            solid: None,
            boolean: Some(Boolean::NewBody),
        }),
        join: Some(offset_join(read.join)),
        face_meeting: Some(face_meeting(read.intersection)),
        native_options: BTreeMap::from([(
            cadmpeg_ir::codec_name!("fcstd:Fill"),
            NativeOption::Bool(stating.flag("Fill", read.fill)),
        )]),
        source_settings: offset_settings(read.mode, read.self_intersection, stating),
    }));
    Some((operation, false))
}
