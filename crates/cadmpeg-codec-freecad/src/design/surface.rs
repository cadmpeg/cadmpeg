// SPDX-License-Identifier: Apache-2.0
//! Faces made from wires and ruled surfaces as their properties store them.
//!
//! `arena` is the feature-arena copy. The design statement matches the record.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::features::operation_settings::RuledCurveOrientation;
use cadmpeg_ir::features::profiles::PathRef;
use cadmpeg_ir::features::selections::BodySelection;
use cadmpeg_ir::features::sweeps::FaceMaker;
use cadmpeg_ir::features::FeatureOperation;

use super::operand::{Links, ReadSelection};
use super::PropertyRecord;

/// A `Part::Face`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ReadFace {
    pub(super) sources: ReadSelection,
    pub(super) face_maker: String,
}

impl ReadFace {
    /// The feature-arena copy. `None` where the arena refuses the class.
    pub(super) fn arena(&self) -> Option<FeatureOperation> {
        Some(FeatureOperation::FaceFromShapes {
            sources: BodySelection::Native(self.sources.property.clone()),
            face_maker: FaceMaker::new(self.face_maker.clone())?,
        })
    }
}

pub(super) fn read_face(
    ctx: &DecodeContext<'_>,
    properties: &[&PropertyRecord],
    links: &Links<'_>,
) -> Result<Option<ReadFace>, CodecError> {
    let class = match super::property(properties, "FaceMakerClass") {
        Some(property) => super::string_property_value(ctx, property)?,
        None => None,
    };
    let sources = required!(super::property(properties, "Sources"));
    if sources.links().is_empty() {
        return Ok(None);
    }
    Ok(Some(ReadFace {
        sources: links.selection(sources),
        face_maker: required!(super::operand::face_maker_class(class)),
    }))
}

/// How a ruled surface matches the directions of its two curves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ReadRuledOrientation {
    Automatic,
    Forward,
    Reversed,
}

/// A `Part::RuledSurface`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ReadRuled {
    pub(super) curves: [ReadSelection; 2],
    pub(super) orientation: ReadRuledOrientation,
}

impl ReadRuled {
    /// The feature-arena copy.
    pub(super) fn arena(&self) -> FeatureOperation {
        let [first, second] = &self.curves;
        FeatureOperation::RuledBetweenCurves {
            first: PathRef::Native(first.property.clone()),
            second: PathRef::Native(second.property.clone()),
            orientation: match self.orientation {
                ReadRuledOrientation::Automatic => RuledCurveOrientation::Automatic,
                ReadRuledOrientation::Forward => RuledCurveOrientation::Forward,
                ReadRuledOrientation::Reversed => RuledCurveOrientation::Reversed,
            },
        }
    }
}

pub(super) fn read_ruled(
    ctx: &DecodeContext<'_>,
    properties: &[&PropertyRecord],
    links: &Links<'_>,
) -> Result<Option<ReadRuled>, CodecError> {
    let curve = |name: &str| {
        super::property(properties, name)
            .filter(|property| property.links().len() == 1)
            .map(|property| links.selection(property))
    };
    let curves = [required!(curve("Curve1")), required!(curve("Curve2"))];
    let orientation = match super::integer_property(ctx, properties, "Orientation")?.unwrap_or(0) {
        0 => ReadRuledOrientation::Automatic,
        1 => ReadRuledOrientation::Forward,
        2 => ReadRuledOrientation::Reversed,
        _ => return Ok(None),
    };
    Ok(Some(ReadRuled {
        curves,
        orientation,
    }))
}
