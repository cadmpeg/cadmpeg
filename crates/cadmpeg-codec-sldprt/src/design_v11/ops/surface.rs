// SPDX-License-Identifier: Apache-2.0
//! The operations of surfaces and curves: thickens, offsets, extensions,
//! knits, patches, ruled surfaces, and curve features.

use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::dressup::{Offset, OffsetResult, OffsetSet, Thicken};
use cadmpeg_ir::design::ops::surface::{
    CurveDefinition, CurveFeature, Extend, ExtendLimit, ImplicitSection, ImplicitSweep, Knit,
    Patch, PatchBounds, PatchEdge,
};
use cadmpeg_ir::design::ops::swept::{Helix, HelixLaw, HelixShape, HelixStart, SpineLimits};
use cadmpeg_ir::design::options::{BodyForm, NativeOptions, SheetOutput, SolidOutput, Thickness};
use cadmpeg_ir::design::units::Quantity;
use cadmpeg_ir::scalar::PositiveReal;

use super::Reader;
use crate::classification::{classify, FeatureClass};
use crate::history::literals::{
    parse_angle_rad, parse_dimension_length_mm, parse_positive_dimension_length_mm,
};

const UNREAD_OUTPUT: SheetOutput = SheetOutput {
    solid: None,
    boolean: None,
};

pub(super) fn thicken(mut reader: Reader<'_>) -> FeatureOperation {
    reader.unread("the side and the boolean of a thicken");
    FeatureOperation::Thicken(Box::new(Thicken {
        faces: reader.stored_faces("the thickened faces"),
        thickness: Some(Thickness::OneSide {
            value: reader.size(
                Quantity::LENGTH,
                parse_positive_dimension_length_mm,
                "the thickness of a thicken",
            ),
            side: None,
        }),
        boolean: None,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
}

pub(super) fn offset(mut reader: Reader<'_>) -> FeatureOperation {
    FeatureOperation::Offset(Box::new(Offset {
        sets: vec![OffsetSet {
            faces: reader.stored_faces("the faces of a surface offset"),
            distance: reader.size(
                Quantity::LENGTH,
                parse_dimension_length_mm,
                "the distance of a surface offset",
            ),
        }],
        result: OffsetResult::Copy(UNREAD_OUTPUT),
        join: None,
        face_meeting: None,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
}

pub(super) fn extend(mut reader: Reader<'_>) -> FeatureOperation {
    reader.unread("the method of a surface extension");
    FeatureOperation::Extend(Box::new(Extend {
        edges: reader.unread_picks("the edges of a surface extension"),
        limit: reader
            .size(
                Quantity::LENGTH,
                parse_dimension_length_mm,
                "the distance of a surface extension",
            )
            .map(ExtendLimit::Distance),
        method: None,
        output: None,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
}

pub(super) fn ruled(mut reader: Reader<'_>) -> FeatureOperation {
    reader.unread("the section and the edges of a ruled surface");
    FeatureOperation::ImplicitSweep(Box::new(ImplicitSweep {
        section: ImplicitSection::Native(cadmpeg_core::nonblank_literal!("sldprt:ruled-surface")),
        spine: None,
        limits: SpineLimits {
            start: None,
            end: None,
        },
        solution: None,
        corner: None,
        output: SolidOutput {
            body: Some(BodyForm::Sheet),
            boolean: None,
        },
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
}

pub(super) fn knit(mut reader: Reader<'_>) -> FeatureOperation {
    // One stored selection is not yet the set that a knit joins.
    let elements = if reader.context.read.faces(reader.record).len() < 2 {
        reader.unread_picks("the elements of a knit")
    } else {
        reader.stored_faces("the elements of a knit")
    };
    FeatureOperation::Knit(Box::new(Knit {
        elements,
        tolerance: None,
        simplify: None,
        healing: None,
        federation: None,
        output: UNREAD_OUTPUT,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
}

pub(super) fn patch(mut reader: Reader<'_>) -> FeatureOperation {
    let stored = reader.context.read.edges(reader.record);
    let curve = stored
        .and_then(|stored| reader.edges(&stored.edges, &stored.native))
        .unwrap_or_else(|| reader.unread_picks("the boundary of a patch"));
    FeatureOperation::Patch(Box::new(Patch {
        bounds: PatchBounds::Loops {
            outer: vec![PatchEdge {
                curve,
                condition: None,
            }],
            inner: Vec::new(),
        },
        passing: None,
        planar: None,
        simplified: None,
        output: UNREAD_OUTPUT,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
}

pub(super) fn curve(mut reader: Reader<'_>) -> FeatureOperation {
    let definition = match classify(reader.record) {
        Some(FeatureClass::Helix) => helix(&mut reader),
        Some(FeatureClass::ProjectedCurve) => CurveDefinition::Projection {
            source: reader.unread_picks("the source of a projected curve"),
            onto: reader.unread_picks("the faces of a projected curve"),
            direction: None,
        },
        class => {
            reader.unread("the operands of a composite or equation curve");
            CurveDefinition::Native(if class == Some(FeatureClass::EquationCurve) {
                cadmpeg_core::nonblank_literal!("sldprt:equation-curve")
            } else {
                cadmpeg_core::nonblank_literal!("sldprt:composite-curve")
            })
        }
    };
    FeatureOperation::Curve(Box::new(CurveFeature {
        definition,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
}

/// A helix: its pitch `D4` and its turns `D5`, or the height `D3` and the
/// turns of a record without a pitch, and its start angle `D7`.
fn helix(reader: &mut Reader<'_>) -> CurveDefinition {
    let pitch = reader.named_size("D4", Quantity::LENGTH, parse_positive_dimension_length_mm);
    let turns = reader.named_size("D5", Quantity::REAL, |text| {
        PositiveReal::new(text.trim().parse().ok()?)
    });
    let law = match pitch {
        Some(_) => HelixLaw::PitchTurns { pitch, turns },
        None => HelixLaw::HeightTurns {
            height: reader.named_size("D3", Quantity::LENGTH, parse_positive_dimension_length_mm),
            turns,
        },
    };
    reader.unread("the radius and the hand of a helix");
    CurveDefinition::Helix(Helix {
        placement: reader.unread_construction("the frame of a helix"),
        start: Some(HelixStart::Radius {
            radius: None,
            angle: reader.named_size("D7", Quantity::ANGLE, parse_angle_rad),
        }),
        shape: HelixShape::Helix {
            law: Some(law),
            taper: None,
        },
        hand: None,
    })
}
