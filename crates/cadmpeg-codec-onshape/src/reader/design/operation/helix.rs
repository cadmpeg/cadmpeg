// SPDX-License-Identifier: Apache-2.0
use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use super::{picks, Assumption, Context};
use crate::loss::OnshapeLossCode;
use crate::reader::design::Source;
use crate::reader::features;
use crate::reader::refusal::Reading;
use cadmpeg_ir::design::construction::Construction;
use cadmpeg_ir::design::construction::FrameValue;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::surface::{CurveDefinition, CurveFeature};
use cadmpeg_ir::design::ops::swept::{
    HelicalSection, HelicalSweep, Helix, HelixLaw, HelixShape, HelixStart,
};
use cadmpeg_ir::design::options::Hand;
use cadmpeg_ir::design::options::{BodyForm, NativeOptions, SolidOutput};
use cadmpeg_ir::scalar::{PositiveLength, PositiveReal};
use cadmpeg_ir::units::{FinitePoint3, FiniteVector3, UnitVector3};

pub(super) fn standalone(
    source: &Source<'_>,
    context: &Context<'_, '_>,
) -> Reading<(FeatureOperation, Option<Assumption>)> {
    let (helix, assumed) = decode(source, context)?;
    Ok((
        FeatureOperation::Curve(Box::new(CurveFeature {
            definition: CurveDefinition::Helix(helix),
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        })),
        assumed,
    ))
}

pub(super) fn decode(
    source: &Source<'_>,
    context: &Context<'_, '_>,
) -> Reading<(Helix, Option<Assumption>)> {
    super::distinct_parameters(source.record)?;
    if source.tag("axisType").is_none() && features::parameter(source.record, "entities").is_ok() {
        return on_face(source, context).map(|helix| {
            (
                helix,
                Some((
                    OnshapeLossCode::HelixFaceFrameAssumed,
                    crate::reader::helix::FACE_FRAME_ASSUMED,
                )),
            )
        });
    }
    if source.tag("axisType") != Some("AXIS") {
        return Err("helix axisType requires AXIS; SURFACE and CIRCLE are not supported".into());
    }
    if source.tag("startType") != Some("START_POINT") {
        return Err("helix startType requires START_POINT; START_ANGLE is not supported".into());
    }
    for key in [
        "endRadToggle",
        "roundUpPitch",
        "roundUpTurns",
        "oppositeOrigin",
    ] {
        if source.flag(key)? {
            return Err(format!("helix {key} is not supported").into());
        }
    }
    let law = match source.tag("pathType") {
        Some("TURNS_PITCH") => HelixLaw::PitchTurns {
            pitch: Some(Dimension::Literal(
                source.quantity("helicalPitch", PositiveLength::new)?,
            )),
            turns: Some(Dimension::Literal(
                source.quantity("revolutions", PositiveReal::new)?,
            )),
        },
        Some(kind @ ("TURNS" | "PITCH")) => {
            if source.tag("endType") != Some("HEIGHT") {
                return Err("helix endType requires HEIGHT; END_POINT is not supported".into());
            }
            let height = Some(Dimension::Literal(
                source.quantity("height", PositiveLength::new)?,
            ));
            if kind == "TURNS" {
                HelixLaw::HeightTurns {
                    height,
                    turns: Some(Dimension::Literal(
                        source.quantity("revolutions", PositiveReal::new)?,
                    )),
                }
            } else {
                HelixLaw::PitchHeight {
                    height,
                    pitch: Some(Dimension::Literal(
                        source.quantity("helicalPitch", PositiveLength::new)?,
                    )),
                }
            }
        }
        _ => return Err("helix pathType is not supported".into()),
    };
    let sketches = context.topology.sketches.borrow();
    let axis = features::sketch_axis(source.record, &sketches).or_else(|_| {
        features::load(context.topology, source.ordinal, source.record)?.axis(source.record, "axis")
    })?;
    source.usage.account(&["axis"]);
    let selected = features::sketch_entities_in_order(
        features::queries(source.record, "startPoint")?,
        &sketches,
        "VERTEX",
    )?;
    let [point] = selected.entities.as_slice() else {
        return Err("helix startPoint needs one point".into());
    };
    let sketch = sketches
        .iter()
        .find(|s| s.id == selected.sketch)
        .ok_or("helix startPoint sketch is missing")?;
    let point = sketch
        .entity(point.as_str())
        .ok_or("helix startPoint is missing")?
        .geometry
        .at("position")?;
    let frame = sketch.frame;
    let v = crate::reader::topology::cross(frame.normal, frame.u_axis);
    let start: [f64; 3] =
        std::array::from_fn(|i| frame.origin[i] + point.u * frame.u_axis[i] + point.v * v[i]);
    source.usage.account(&["startPoint"]);
    let reverse = source.flag("oppositeDirection")?;
    let z = crate::reader::topology::unit(axis.direction)?.map(|n| if reverse { -n } else { n });
    let delta = crate::reader::topology::sub(start, axis.origin);
    let axial: f64 = delta.iter().zip(z).map(|(a, b)| a * b).sum();
    let origin = std::array::from_fn(|i| axis.origin[i] + axial * z[i]);
    let radial = crate::reader::topology::sub(start, origin);
    let x = crate::reader::topology::unit(radial)?;
    let unit = |v: [f64; 3]| {
        FiniteVector3::new(v.into())
            .and_then(UnitVector3::normalized_nonzero)
            .ok_or("helix frame is degenerate")
    };
    let hand = hand(source)?;
    Ok((
        Helix {
            placement: Construction {
                inputs: Vec::new(),
                after: Vec::new(),
                solution: None,
                mode: None,
                resolved: Some(FrameValue {
                    origin: FinitePoint3::new(origin.into()).ok_or("helix origin is not finite")?,
                    x_axis: unit(x)?,
                    y_axis: unit(crate::reader::topology::cross(z, x))?,
                    z_axis: unit(z)?,
                }),
                resolved_in: BTreeMap::new(),
            },
            start: Some(HelixStart::Point(Construction {
                inputs: Vec::new(),
                after: Vec::new(),
                solution: None,
                mode: None,
                resolved: Some(FinitePoint3::new(start.into()).ok_or("helix start is not finite")?),
                resolved_in: BTreeMap::new(),
            })),
            shape: HelixShape::Helix {
                law: Some(law),
                taper: None,
            },
            hand: Some(Dimension::Literal(hand)),
        },
        None,
    ))
}

fn hand(source: &Source<'_>) -> Reading<Hand> {
    match source.tag("handedness") {
        Some("CW") => Ok(Hand::Right),
        Some("CCW") => Ok(Hand::Left),
        _ => Err("helix handedness requires CW or CCW".into()),
    }
}

fn on_face(source: &Source<'_>, context: &Context<'_, '_>) -> Reading<Helix> {
    if source.tag("helixType") != Some("TURNS") {
        return Err("helix helixType requires TURNS when a cylindrical face is the axis".into());
    }
    for key in [
        "endRadToggle",
        "roundUpPitch",
        "roundUpTurns",
        "oppositeOrigin",
    ] {
        if source.flag(key)? {
            return Err(format!("helix {key} is not supported").into());
        }
    }
    if features::parameter(source.record, "startAngle").is_ok()
        && source.quantity("startAngle", Some)? != 0.0
    {
        return Err("helix startAngle other than zero is not supported".into());
    }
    let reverse = source.flag("oppositeDirection")?;
    let hand = hand(source)?;
    let face =
        crate::reader::helix::on_face(source.record, source.ordinal, context.topology, reverse)?;
    source.usage.account(&["entities"]);
    source.usage.remark(
        "helicalPitch",
        "a helix on a cylindrical face takes its height from the face, so the pitch states no value",
    );
    let turns = source.quantity("revolutions", PositiveReal::new)?;
    let height = PositiveLength::new(face.height).ok_or("helix face height is not positive")?;
    let unit = |v: [f64; 3]| {
        FiniteVector3::new(v.into())
            .and_then(UnitVector3::normalized_nonzero)
            .ok_or("helix frame is degenerate")
    };
    let y = crate::reader::topology::cross(face.z, face.x);
    Ok(Helix {
        placement: Construction {
            inputs: Vec::new(),
            after: Vec::new(),
            solution: None,
            mode: None,
            resolved: Some(FrameValue {
                origin: FinitePoint3::new(face.origin.into())
                    .ok_or("helix origin is not finite")?,
                x_axis: unit(face.x)?,
                y_axis: unit(y)?,
                z_axis: unit(face.z)?,
            }),
            resolved_in: BTreeMap::new(),
        },
        start: Some(HelixStart::Point(Construction {
            inputs: Vec::new(),
            after: Vec::new(),
            solution: None,
            mode: None,
            resolved: Some(
                FinitePoint3::new(face.start().into()).ok_or("helix start is not finite")?,
            ),
            resolved_in: BTreeMap::new(),
        })),
        shape: HelixShape::Helix {
            law: Some(HelixLaw::HeightTurns {
                height: Some(Dimension::Literal(height)),
                turns: Some(super::bound(context.owned(source, "Turns"), turns)),
            }),
            taper: None,
        },
        hand: Some(Dimension::Literal(hand)),
    })
}

pub(super) fn sweep(
    source: &Source<'_>,
    context: &Context<'_, '_>,
) -> Reading<Option<(FeatureOperation, Option<Assumption>)>> {
    let Some(owners) = source.dependencies.get("path") else {
        return Ok(None);
    };
    let owners: BTreeSet<_> = owners.values().collect();
    if owners.len() != 1 {
        return Ok(None);
    }
    let Some(helix) = context.sources.features.iter().find(|s| {
        owners
            .iter()
            .any(|owner| crate::reader::id("feature", owner) == s.id)
            && s.kind() == Some("helix")
            && s.ordinal < source.ordinal
            && s.suppressed != Some(true)
    }) else {
        return Ok(None);
    };
    for query in features::queries(source.record, "path")? {
        for leaf in crate::reader::query::resolved_leaves(query)? {
            let native = helix
                .record
                .get("featureId")
                .and_then(Value::as_str)
                .ok_or("helix feature id is missing")?;
            let operations = leaf.get("operationId").and_then(Value::as_array);
            if leaf.get("entityType").and_then(Value::as_str) != Some("EDGE")
                || !operations.is_some_and(|ids| {
                    ids.len() == 1
                        && ids[0].as_str().is_some_and(|id| {
                            [".wireOp", ".opHelix"]
                                .iter()
                                .any(|suffix| id.strip_suffix(suffix) == Some(native))
                        })
                })
            {
                return Err("helix sweep path requires an edge selection".into());
            }
        }
    }
    if source.flag("pathOppositeDirection")?
        || source.flag("hasTwist")?
        || source.flag("hasScale")?
        || source.flag("keepProfileOrientation")?
        || !matches!(source.tag("profileControl"), None | Some("NONE"))
    {
        return Ok(None);
    }
    let (helix, assumed) = decode(helix, context)?;
    let profile = features::profile(source.record, "profiles", context.topology)?;
    source.usage.account(&["profiles", "path"]);
    Ok(Some((
        FeatureOperation::HelicalSweep(Box::new(HelicalSweep {
            section: HelicalSection::Profile(picks::profile(&profile, context)?),
            helix,
            output: SolidOutput {
                body: Some(BodyForm::Solid),
                boolean: Some(super::boolean(source)?),
            },
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        })),
        assumed,
    )))
}
