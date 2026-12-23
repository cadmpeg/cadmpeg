// SPDX-License-Identifier: Apache-2.0
//! Rips and corner closures (§6.6).

use cadmpeg_ir::design::construction::{
    kinds, Construction, ConstructionInput, Relation, ScalarDimension, Subject,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::sheet_metal::{
    CornerRelief, CornerSeamForm, KerfSide, Rip, RipPath, RipWidth, SheetMetalKind,
};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::units::Quantity;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::Length;
use cadmpeg_ir::units::FinitePoint3;

use super::{length, length_option, rule, sheet_metal, MM_PER_CM};
use crate::design_v11::body::{self, Source};
use crate::records::feature::sheet_metal::seam::{
    DesignCornerClosureOperation, DesignCornerRelief, DesignRipOperation, DesignRipPoint,
};

/// The alignment word and the two control bytes of a closure whose walls keep
/// the alignment that Fusion gives them.
const DEFAULT_ALIGNMENT: (u32, [bool; 2]) = (0, [true, false]);

/// A point of a rip: its stored position, and the vertex or the edge that it
/// is picked on.
fn point(stored: &DesignRipPoint, source: &mut Source<'_>) -> Construction<kinds::Point> {
    let [x, y, z] = stored.position.value.map(|value| value.get() * MM_PER_CM);
    let pick = source.read.pick(source.scope, stored.selection);
    let selection = source.selection(vec![pick], "a point of the rip");
    let offset = stored.offset_owner.as_ref().and_then(|owner| {
        source.scalar(owner.value, Quantity::LENGTH, |value| {
            Length::new(value * MM_PER_CM)
        })
    });
    if offset.is_some() {
        source.unstated("the end of the edge that the offset of a point runs from");
    } else if stored.offset_owner.is_some() {
        source.unstated("the offset of a point");
    }
    let relation = if offset.is_some() {
        Relation::AtParameter
    } else {
        Relation::Coincident
    };
    let input = ConstructionInput {
        value: offset.map(ScalarDimension::Length),
        ..body::input(selection, Some((Subject::Whole, relation)))
    };
    body::construction(vec![input], FinitePoint3::new(Point3::new(x, y, z)))
}

/// A rip. A cut between two points runs straight between them, and its gap is
/// centred on that line.
pub(in crate::design_v11) fn rip(
    stored: &DesignRipOperation,
    source: &mut Source<'_>,
) -> FeatureOperation {
    let face = source.listed([stored.face_group.value], "the face of the rip");
    let rip = match &stored.cut {
        None => Rip::Faces { faces: face },
        Some(cut) => {
            let gap = length(cut.gap_owner.value, source);
            if gap.is_none() {
                source.unstated("the gap");
            }
            let [from, to] = &cut.points;
            Rip::Along {
                path: RipPath::Line {
                    face,
                    from: Box::new(point(from, source)),
                    to: Box::new(point(to, source)),
                },
                width: RipWidth::Gap {
                    gap,
                    side: Some(KerfSide::Centered),
                },
            }
        }
    };
    sheet_metal(SheetMetalKind::Rip(rip), NativeOptions::new())
}

fn word(value: u32) -> NativeOption {
    NativeOption::Integer(Dimension::Literal(i64::from(value)))
}

fn corner_relief(
    stored: &DesignCornerRelief,
    native_options: &mut NativeOptions,
    source: &mut Source<'_>,
) -> CornerRelief {
    let size = stored.size_owner.as_ref().and_then(|owner| {
        let size = length(owner.value, source);
        if size.is_none() {
            source.unstated("the size of the corner relief");
        }
        size
    });
    if stored.control != 0 {
        native_options.insert(
            cadmpeg_ir::codec_name!("f3d:corner_relief_control"),
            word(stored.control),
        );
        source.unstated("the word before the shape of the corner relief");
    }
    match (stored.shape, size) {
        (1, size) => {
            if stored.size_owner.is_none() {
                source.unstated("the size of the corner relief");
            }
            CornerRelief::Square { width: size }
        }
        (2, None) => CornerRelief::Tear,
        (3, None) => CornerRelief::TrimToBend,
        (shape, size) => {
            native_options.insert(
                cadmpeg_ir::codec_name!("f3d:corner_relief_shape"),
                word(shape),
            );
            if let Some(size) = size {
                native_options.insert(
                    cadmpeg_ir::codec_name!("f3d:corner_relief_size"),
                    length_option(size),
                );
            }
            source.unstated("the shape of the corner relief");
            CornerRelief::Native(cadmpeg_core::nonblank_literal!("f3d:corner_relief"))
        }
    }
}

/// A corner closure. Its walls keep square ends, which no typed seam form
/// describes, so the form and the gap are native options.
pub(in crate::design_v11) fn corner_closure(
    stored: &DesignCornerClosureOperation,
    source: &mut Source<'_>,
) -> FeatureOperation {
    let corner = [
        source.listed([stored.dominant_group.value], "the dominant edge"),
        source.listed([stored.submissive_group.value], "the submissive edge"),
    ];
    let mut native_options = NativeOptions::from([
        (
            cadmpeg_ir::codec_name!("f3d:corner_closure_type"),
            word(stored.closure_type),
        ),
        (
            cadmpeg_ir::codec_name!("f3d:corner_bend_transition"),
            word(stored.bend_transition),
        ),
    ]);
    source.unstated("the form of the seam");
    if stored.bend_transition != 0 {
        source.unstated("the bend transition");
    }
    if (stored.alignment, stored.controls) != DEFAULT_ALIGNMENT {
        source.unstated("the alignment of the walls");
    }
    if let Some(owner) = &stored.gap_owner {
        match length(owner.value, source) {
            Some(gap) => {
                native_options.insert(
                    cadmpeg_ir::codec_name!("f3d:corner_closure_gap"),
                    length_option(gap),
                );
            }
            None => source.unstated("the gap"),
        }
    }
    let relief = stored
        .relief
        .as_ref()
        .map(|relief| corner_relief(relief, &mut native_options, source));
    sheet_metal(
        SheetMetalKind::CornerSeam {
            corners: vec![corner],
            seam: CornerSeamForm::Native(cadmpeg_core::nonblank_literal!("f3d:corner_closure")),
            relief,
            rule: rule(Some(stored.settings.value), source),
        },
        native_options,
    )
}
