// SPDX-License-Identifier: Apache-2.0
//! The presentations and dimensions of the V1 annotation records. A V1
//! annotation has the fields of a V2 one, with points of three coordinates.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::AnnotationKey;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::IdentityKey;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::units::FiniteVector;
use cadmpeg_ir::{Annotations, Exactness};

use super::{V1AnnotationPayload, V1Plane, V1String};
use crate::annotations::{V2AnnotationPayload, V2Text};
use crate::chunks::{Chunk, FramingError};
use crate::dimensions::{self, V2Annotation, V2Family};
use crate::loss::RhinoLossCode;
use crate::settings::{CoordinateLane, MillimeterScale, Plane};
use crate::views::layouts::{Layouts, Space};
use crate::wire::{scaled_coordinate, Uuid};

/// The largest plane coordinate that a V1 annotation states. openNURBS puts the
/// default in place of a larger one.
const LARGEST_PLANE_COORDINATE: f64 = 1.0e10;

/// The V1 annotation types that measure along one direction of the plane, in
/// place of the direction between the points.
const DIRECTED_LINEAR_TYPES: [i32; 4] = [2, 3, 5, 10];
const DIAMETER_TYPE: i32 = 7;
const RADIUS_TYPE: i32 = 8;

/// A V1 annotation in the fields of a V2 one.
enum Shown {
    /// A text or a leader, with its V2 class.
    Note(Uuid, V2AnnotationPayload),
    Dimension(V2Annotation, V2Family),
}

/// Adds what the annotation record `id` shows to `ir`, and returns its losses.
pub(super) fn transfer(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    annotations: &mut Annotations,
    chunk: &Chunk,
    (id, key): (&str, &IdentityKey),
    payload: &V1AnnotationPayload,
    scale: MillimeterScale,
) -> Result<Vec<LossNote>, CodecError> {
    let offset = chunk.header_start;
    let Some(shown) = shown(payload, scale, offset).map_err(refusal)? else {
        return Ok(Vec::new());
    };
    match shown {
        Shown::Note(class, payload) => {
            ctx.charge_entities(1, "Rhino V1 annotation")?;
            let note = crate::annotations::v1_note(
                id.to_owned(),
                cadmpeg_core::decode::u64_from_index(offset),
                class,
                payload,
            )?;
            ir.model.pmi.push(note.annotation);
            Ok(note
                .unstated
                .into_iter()
                .map(|what| unstated(RhinoLossCode::DrawingFactUnstated, offset, what))
                .collect())
        }
        Shown::Dimension(annotation, family) => {
            let dimension =
                dimensions::v2_dimension(annotation, family, chunk.range()).map_err(refusal)?;
            let layouts = Layouts::without_pages();
            let projected = dimensions::project(
                ctx,
                &dimension,
                &dimensions::Site {
                    key,
                    name: "",
                    visible: None,
                    record: id,
                    space: Space::Model,
                    frame: layouts.frame(Space::Model, dimension.plane()),
                    detail: None,
                    one_unit: true,
                },
            )?;
            ctx.charge_entities(
                cadmpeg_core::decode::u64_from_index(projected.annotations.len()),
                "Rhino V1 annotation",
            )?;
            if let Some(dimension) = &projected.derived_nominal {
                annotations
                    .field_exactness(
                        AnnotationKey::from(dimension),
                        "definition.nominal",
                        Exactness::Derived,
                    )
                    .map_err(CodecError::malformed)?;
            }
            ir.model.pmi.extend(projected.annotations);
            Ok(projected
                .losses
                .into_iter()
                .map(|(code, what)| unstated(code, offset, what))
                .collect())
        }
    }
}

fn refusal(error: FramingError) -> CodecError {
    match error {
        FramingError::Resource(limit) => CodecError::ResourceLimit(limit),
        other => super::malformed(&other),
    }
}

fn unstated(code: RhinoLossCode, offset: usize, what: &str) -> LossNote {
    code.note(format_args!(
        "the V1 annotation at offset {offset} does not state {what}"
    ))
}

/// `payload` in millimetres. `None` where it shows nothing: a text without
/// characters, and a leader of fewer than two points.
fn shown(
    payload: &V1AnnotationPayload,
    scale: MillimeterScale,
    offset: usize,
) -> Result<Option<Shown>, FramingError> {
    let base = |kind,
                source: &V1Plane,
                source_points: &[[FiniteReal; 3]],
                [user_text, default_text]: [Option<&V1String>; 2],
                user_positioned_text| {
        let mut points = Vec::new();
        for [x, y, _] in source_points {
            points.push(dimensions::scaled_point([*x, *y].into(), scale, offset)?);
        }
        let text = |value: Option<&V1String>| value.map_or_else(String::new, |v| v.text.clone());
        Ok::<_, FramingError>(V2Annotation {
            kind,
            plane: plane(source, scale, offset)?,
            points,
            user_text: text(user_text),
            default_text: text(default_text),
            user_positioned_text,
        })
    };
    Ok(Some(match payload {
        V1AnnotationPayload::TextBlock(text) => {
            if text.user_text.text.is_empty() {
                return Ok(None);
            }
            Shown::Note(
                dimensions::V2_TEXT_OBJECT,
                V2AnnotationPayload {
                    base: base(7, &text.plane, &[], [Some(&text.user_text), None], false)?,
                    text: Some(V2Text {
                        face_name: text.face_name.text.clone(),
                        font_weight: text.face_weight,
                        text_height: scaled_coordinate(text.height.get(), scale).map_err(
                            |unscaled| {
                                unscaled.charge(FramingError::structural(
                                    offset,
                                    "scaled V1 text height is invalid",
                                ))
                            },
                        )?,
                    }),
                },
            )
        }
        V1AnnotationPayload::Leader(leader) => {
            if leader.points.len() < 2 {
                return Ok(None);
            }
            Shown::Note(
                dimensions::V2_LEADER,
                V2AnnotationPayload {
                    base: base(6, &leader.plane, &leader.points, [None, None], false)?,
                    text: None,
                },
            )
        }
        V1AnnotationPayload::LinearDimension(linear) => Shown::Dimension(
            base(
                if DIRECTED_LINEAR_TYPES.contains(&linear.annotation_type) {
                    1
                } else {
                    2
                },
                &linear.plane,
                &linear.points,
                [Some(&linear.user_text), Some(&linear.default_text)],
                linear.user_positioned_text != 0,
            )?,
            V2Family::Linear,
        ),
        V1AnnotationPayload::AngularDimension(angular) => Shown::Dimension(
            base(
                3,
                &angular.plane,
                &angular.points,
                [Some(&angular.user_text), Some(&angular.default_text)],
                angular.user_positioned_text != 0,
            )?,
            V2Family::angular(
                angular.angle.get(),
                angular.radius.get(),
                scale,
                offset,
                offset,
            )?,
        ),
        V1AnnotationPayload::RadialDimension(radial) => Shown::Dimension(
            base(
                match radial.annotation_type {
                    DIAMETER_TYPE => 4,
                    RADIUS_TYPE => 5,
                    _ => {
                        return Err(FramingError::structural(
                            offset,
                            "V1 radial dimension measures neither a radius nor a diameter",
                        ))
                    }
                },
                &radial.plane,
                &radial.points,
                [Some(&radial.user_text), Some(&radial.default_text)],
                radial.user_positioned_text != 0,
            )?,
            V2Family::Radial,
        ),
    }))
}

/// The entity plane `source` in millimetres, with unit axes.
fn plane(source: &V1Plane, scale: MillimeterScale, offset: usize) -> Result<Plane, FramingError> {
    let bounded = |values: [FiniteReal; 3], default: [f64; 3]| {
        std::array::from_fn(|axis| {
            let value = values[axis].get();
            if value.abs() > LARGEST_PLANE_COORDINATE {
                default[axis]
            } else {
                value
            }
        })
    };
    let axis = |values, default| {
        let [x, y, z] = bounded(values, default);
        Vector3::new(x, y, z).unit()
    };
    let origin: [f64; 3] = bounded(source.origin, [0.0; 3]);
    let axes = axis(source.x_axis, [1.0, 0.0, 0.0])
        .zip(axis(source.y_axis, [0.0, 1.0, 0.0]))
        .and_then(|(x, y)| Some([x, y, x.cross(y).unit()?]));
    let finite = |vector: Vector3| FiniteVector::new([vector.x, vector.y, vector.z]);
    let Some([Some(xaxis), Some(yaxis), Some(zaxis)]) = axes.map(|axes| axes.map(finite)) else {
        return Err(FramingError::structural(
            offset,
            "V1 annotation plane has no two directions",
        ));
    };
    let [a, b, c] = zaxis.get();
    Plane {
        origin: CoordinateLane::Derived(origin),
        xaxis,
        yaxis,
        zaxis,
        equation: CoordinateLane::Derived([
            a,
            b,
            c,
            -(a * origin[0] + b * origin[1] + c * origin[2]),
        ]),
    }
    .scaled(
        scale,
        offset,
        "scaled V1 annotation plane is invalid",
        "scaled V1 annotation plane is invalid",
    )
}
