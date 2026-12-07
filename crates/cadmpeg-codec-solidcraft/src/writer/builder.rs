// SPDX-License-Identifier: Apache-2.0
//! Source-less generation: a `solidcraft/57` design written from the neutral
//! model alone.
//!
//! The builder writes the design parameters and the primitive features (box,
//! cylinder, cone, sphere, torus) in timeline order. It never writes a
//! `cache/`: `SolidCraft` evaluates the history on open and rebuilds it. Any
//! other feature, and geometry that no feature builds, has no serializer yet
//! and is refused by name instead of dropped. A feature's dimensions are
//! numbers in millimetres, so they do not follow a parameter.

use std::f64::consts::{FRAC_PI_2, PI, TAU};
use std::io::{Cursor, Write};

use cadmpeg_core::decode::u64_from_index;
use cadmpeg_core::json;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::{
    ArenaCoverage, ArenaDisposition, ArenaDispositions, Consumption, DesignArenaDispositions,
    EncodeInput, ExportBody, NativeDispositions, ProcessArenaDispositions, WritePath,
};
use cadmpeg_ir::design::container::{Container, OrderedKind};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ops::shared::RadialDimension;
use cadmpeg_ir::design::ops::swept::{Primitive, PrimitiveShape};
use cadmpeg_ir::design::options::{Boolean, BooleanOp, Targets};
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::design::selection::Anchor;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::export::{CensusBasis, EntityCensus};
use serde_json::{Map, Value};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, System, ZipWriter};

use crate::dialect::CURRENT_FORMAT;
use crate::package::{CONTAINER_FORMAT, DOCUMENT_MEMBER, MARKER_MEMBER};

/// How far a partial primitive's bound may be from the full range and still
/// count as the full one.
const FULL_RANGE_ROUNDING: f64 = 1.0e-9;
/// The name a design takes when the model records none.
const DEFAULT_NAME: &str = "Design";

/// The encoding of a generated design.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Encoding {
    /// A version 1 container.
    Container,
    /// A plain JSON document.
    Json,
}

fn refuse(reason: impl Into<String>) -> CodecError {
    CodecError::NotImplemented(reason.into())
}

/// A length as the expression text `SolidCraft` reads.
fn mm(value: f64) -> Value {
    Value::String(format!("{value} mm"))
}

fn near(value: f64, target: f64) -> bool {
    (value - target).abs() <= FULL_RANGE_ROUNDING
}

fn point(values: [f64; 3]) -> Value {
    json!([values[0], values[1], values[2]])
}

/// The value of a dimension: its literal, or the value of its parameter.
fn amount<T: Copy>(
    ir: &CadIr,
    dimension: Option<&Dimension<T>>,
    literal: impl Fn(T) -> f64,
    what: &str,
) -> Result<f64, CodecError> {
    let number = |id: &cadmpeg_ir::design::ids::ParameterId| {
        ir.design
            .parameters
            .iter()
            .find(|parameter| parameter.id == *id)
            .and_then(|parameter| match parameter.value.as_ref()? {
                cadmpeg_ir::design::parameter::ParameterValue::Number(value) => Some(value.get()),
                _ => None,
            })
    };
    match dimension {
        Some(Dimension::Literal(value)) => Some(literal(*value)),
        Some(Dimension::Parameter(id)) => number(id),
        Some(Dimension::Negated(id)) => number(id).map(|value| -value),
        None => None,
    }
    .ok_or_else(|| refuse(format!("a primitive has no numeric {what}")))
}

/// The value of a radius stated as a radius or a diameter.
fn radius<T: Copy>(
    ir: &CadIr,
    dimension: Option<&RadialDimension<T>>,
    literal: impl Fn(T) -> f64,
    what: &str,
) -> Result<f64, CodecError> {
    match dimension {
        Some(RadialDimension::Radius(value)) => amount(ir, Some(value), literal, what),
        Some(RadialDimension::Diameter(value)) => Ok(amount(ir, Some(value), literal, what)? / 2.0),
        None => Err(refuse(format!("a primitive has no numeric {what}"))),
    }
}

/// The `SolidCraft` boolean of a primitive. A record names no targets.
fn operation(primitive: &Primitive, label: &str) -> Result<&'static str, CodecError> {
    let unstated = Targets::unread(Anchor::Input);
    let unnamed =
        |targets: &Option<Targets>| targets.as_ref().is_none_or(|targets| *targets == unstated);
    Ok(match &primitive.output.boolean {
        Some(Boolean::NewBody) => "new_body",
        Some(Boolean::Apply { op, targets }) if unnamed(targets) => match op {
            BooleanOp::Join => "join",
            BooleanOp::Cut => "cut",
            BooleanOp::Intersect => "intersect",
            _ => {
                return Err(refuse(format!(
                    "{label} has a primitive operation which has no serializer"
                )))
            }
        },
        _ => {
            return Err(refuse(format!(
                "{label} has a primitive operation which has no serializer"
            )))
        }
    })
}

/// The `SolidCraft` feature record of one neutral feature.
fn feature(ir: &CadIr, neutral: &Feature, id: u64, index: usize) -> Result<Value, CodecError> {
    let name = neutral.name.as_deref();
    let label = name.map_or_else(|| format!("feature {index}"), str::to_owned);
    let FeatureOperation::Primitive(primitive) = &neutral.definition.operation else {
        return Err(refuse(format!(
            "{label} is not a primitive: this writer has a serializer for primitives only"
        )));
    };
    // An absent placement is the model frame.
    let (origin, [x, y, z]) = match &primitive.placement {
        None => (
            [0.0; 3],
            [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        ),
        Some(placement) => {
            let frame = placement
                .resolved
                .as_ref()
                .ok_or_else(|| refuse(format!("{label} has an unresolved placement")))?;
            let origin = frame.origin.get();
            (
                [origin.x, origin.y, origin.z],
                [frame.x_axis, frame.y_axis, frame.z_axis].map(|axis| {
                    let axis = cadmpeg_ir::math::Vector3::from(axis);
                    [axis.x, axis.y, axis.z]
                }),
            )
        }
    };
    let upright = near(z[0], 0.0) && near(z[1], 0.0) && near(z[2], 1.0);
    let square = upright && near(x[0], 1.0) && near(y[1], 1.0);
    let suppressed = matches!(neutral.suppressed, Some(Dimension::Literal(true)));
    let kind = match &primitive.shape {
        PrimitiveShape::Box { .. } => "box",
        PrimitiveShape::Cylinder { .. } => "cylinder",
        PrimitiveShape::Cone { .. } => "cone",
        PrimitiveShape::Sphere { .. } => "sphere",
        PrimitiveShape::Torus { .. } => "torus",
        _ => {
            return Err(refuse(format!(
                "{label} is a primitive which has no serializer"
            )))
        }
    };
    let mut fields = Map::from_iter([
        ("id".to_owned(), json!(id)),
        (
            "name".to_owned(),
            json!(name.map_or_else(|| format!("{kind}{id}"), str::to_owned)),
        ),
        ("suppressed".to_owned(), json!(suppressed)),
        ("type".to_owned(), json!(kind)),
        ("operation".to_owned(), json!(operation(primitive, &label)?)),
    ]);
    let full = |value: Option<&Dimension<cadmpeg_ir::scalar::Angle>>, target: f64| {
        amount(ir, value, cadmpeg_ir::scalar::Angle::get, "angle").map(|value| near(value, target))
    };
    let partial = || {
        refuse(format!(
            "{label} is a partial {kind}, which has no serializer"
        ))
    };
    let tilted = || {
        refuse(format!(
            "{label} is a tilted {kind}, which has no serializer"
        ))
    };
    match &primitive.shape {
        PrimitiveShape::Box { size } => {
            if !square {
                return Err(refuse(format!(
                    "{label} is a rotated box, which has no serializer"
                )));
            }
            fields.insert("corner".into(), point(origin));
            for (key, side) in ["length", "width", "height"].iter().zip(size) {
                let side = amount(
                    ir,
                    side.as_ref(),
                    cadmpeg_ir::scalar::PositiveLength::get,
                    key,
                )?;
                fields.insert((*key).into(), mm(side));
            }
        }
        PrimitiveShape::Cylinder {
            radius: r,
            height,
            angle,
        } => {
            if !full(angle.as_ref(), TAU)? {
                return Err(partial());
            }
            fields.insert("base".into(), point(origin));
            fields.insert("axis".into(), point(z));
            let height = amount(
                ir,
                height.as_ref(),
                cadmpeg_ir::scalar::PositiveLength::get,
                "height",
            )?;
            fields.insert("height".into(), mm(height));
            let r = radius(
                ir,
                r.as_ref(),
                cadmpeg_ir::scalar::PositiveLength::get,
                "radius",
            )?;
            fields.insert("radius".into(), mm(r));
        }
        PrimitiveShape::Cone {
            radii,
            height,
            angle,
        } => {
            if !full(angle.as_ref(), TAU)? {
                return Err(partial());
            }
            fields.insert("base".into(), point(origin));
            fields.insert("axis".into(), point(z));
            let height = amount(
                ir,
                height.as_ref(),
                cadmpeg_ir::scalar::PositiveLength::get,
                "height",
            )?;
            fields.insert("height".into(), mm(height));
            for (key, r) in ["radius", "top_radius"].iter().zip(radii) {
                let r = radius(
                    ir,
                    r.as_ref(),
                    cadmpeg_ir::scalar::NonNegativeLength::get,
                    key,
                )?;
                fields.insert((*key).into(), mm(r));
            }
        }
        PrimitiveShape::Sphere {
            radius: r,
            latitudes,
            longitude,
        } => {
            let [low, high] = latitudes.as_ref().ok_or_else(partial)?;
            if !(full(low.as_ref(), -FRAC_PI_2)?
                && full(high.as_ref(), FRAC_PI_2)?
                && full(longitude.as_ref(), TAU)?)
            {
                return Err(partial());
            }
            if !upright {
                return Err(tilted());
            }
            fields.insert("center".into(), point(origin));
            let r = radius(
                ir,
                r.as_ref(),
                cadmpeg_ir::scalar::PositiveLength::get,
                "radius",
            )?;
            fields.insert("radius".into(), mm(r));
        }
        PrimitiveShape::Torus {
            radii,
            latitudes,
            longitude,
        } => {
            let [low, high] = latitudes.as_ref().ok_or_else(partial)?;
            if !(full(low.as_ref(), -PI)?
                && full(high.as_ref(), PI)?
                && full(longitude.as_ref(), TAU)?)
            {
                return Err(partial());
            }
            if !upright {
                return Err(tilted());
            }
            fields.insert("center".into(), point(origin));
            for (key, r) in ["major", "minor"].iter().zip(radii) {
                let r = radius(ir, r.as_ref(), cadmpeg_ir::scalar::PositiveLength::get, key)?;
                fields.insert((*key).into(), mm(r));
            }
        }
        _ => {}
    }
    Ok(Value::Object(fields))
}

/// The features in the order of the timelines, then any other feature.
fn ordered(ir: &CadIr) -> Vec<&Feature> {
    let members: Vec<_> = ir
        .design
        .containers
        .iter()
        .filter_map(|container| match container {
            Container::Ordered {
                kind: OrderedKind::Timeline,
                members,
                ..
            } => Some(members),
            _ => None,
        })
        .flatten()
        .filter_map(|member| match member {
            Member::Feature(id) => ir.design.features.iter().find(|feature| feature.id == *id),
            Member::Container(_) => None,
        })
        .collect();
    let rest = ir
        .design
        .features
        .iter()
        .filter(|feature| members.iter().all(|member| member.id != feature.id));
    members.iter().copied().chain(rest).collect()
}

/// The document of `ir`.
fn document(ir: &CadIr) -> Result<Value, CodecError> {
    let mut params = Vec::new();
    for parameter in &ir.design.parameters {
        let (name, expression) = super::parameter_text(ir, parameter)?;
        let mut record = json!({
            "name": name,
            "expr": expression,
            "model": false,
        });
        if let Some(unit) = super::unit_text(parameter) {
            record["unit"] = Value::String(unit.to_owned());
        }
        params.push(record);
    }
    let features = ordered(ir);
    if features.is_empty() && ir.census().values().any(|count| *count > 0) {
        return Err(refuse(
            "the model holds geometry or records but no feature history, and this writer \
             cannot generate a SolidCraft feature from a B-rep alone",
        ));
    }
    let records = features
        .iter()
        .enumerate()
        .map(|(index, neutral)| feature(ir, neutral, u64_from_index(index) + 1, index))
        .collect::<Result<Vec<_>, _>>()?;
    let name = ir
        .source
        .as_ref()
        .and_then(|source| source.attributes.get("document_name"))
        .map_or(DEFAULT_NAME, String::as_str);
    Ok(json!({
        "format": format!("{}{CURRENT_FORMAT}", crate::document::FORMAT_PREFIX),
        "name": name,
        "units": "mm",
        "params": params,
        "features": records,
        "appearances": {"bodies": {}},
    }))
}

fn zip_error(error: &zip::result::ZipError) -> CodecError {
    CodecError::malformed(format_args!("SolidCraft container: {error}"))
}

fn options(method: CompressionMethod) -> SimpleFileOptions {
    SimpleFileOptions::default()
        .compression_method(method)
        .system(System::Unix)
}

/// What the builder does with each arena: the parameters and features are
/// written; the rest is omitted and charged by the sealed wrapper.
///
/// The root product and its one occurrence are what every design has: a
/// design with only those is written whole, since `SolidCraft` makes them on
/// open. More than one is a component tree this writer has no serializer for.
fn coverage(ir: &CadIr) -> ArenaDispositions {
    use ArenaDisposition::{Omitted, Written};
    ArenaDispositions {
        bodies: Omitted,
        regions: Omitted,
        shells: Omitted,
        faces: Omitted,
        loops: Omitted,
        coedges: Omitted,
        edges: Omitted,
        vertices: Omitted,
        points: Omitted,
        surfaces: Omitted,
        curves: Omitted,
        subds: Omitted,
        pcurves: Omitted,
        procedural_surfaces: Omitted,
        procedural_curves: Omitted,
        assets: Omitted,
        product_definitions: if ir.model.product_definitions.len() <= 1 {
            Written
        } else {
            Omitted
        },
        occurrences: if ir.model.occurrences.len() <= 1 {
            Written
        } else {
            Omitted
        },
        drawings: Omitted,
        tessellations: Omitted,
        point_clouds: Omitted,
        appearances: Omitted,
        appearance_bindings: Omitted,
        attributes: Omitted,
        pmi: Omitted,
        presentation_layers: Omitted,
        physical_materials: Omitted,
        mass_properties: Omitted,
        rigid_bodies: Omitted,
        colliders: Omitted,
        articulations: Omitted,
        physics_scenes: Omitted,
        solver_settings: Omitted,
        declared_measures: Omitted,
        design: DesignArenaDispositions {
            scopes: Written,
            containers: Written,
            features: Written,
            parameters: Written,
            ..DesignArenaDispositions::uniform(Omitted)
        },
        process: ProcessArenaDispositions::uniform(Omitted),
    }
}

/// Generate a design of `encoding` from the model alone.
pub(super) fn write(
    input: EncodeInput<'_>,
    encoding: Encoding,
    consumption: Consumption,
) -> Result<ExportBody, CodecError> {
    let document = document(input.ir)?;
    let bytes = match encoding {
        Encoding::Json => {
            let mut out =
                serde_json::to_vec_pretty(&document).map_err(|error| refuse(error.to_string()))?;
            out.push(b'\n');
            out
        }
        Encoding::Container => {
            let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
            zip.start_file(MARKER_MEMBER, options(CompressionMethod::Stored))
                .map_err(|error| zip_error(&error))?;
            zip.write_all(format!("{{\"format\":\"{CONTAINER_FORMAT}\"}}").as_bytes())?;
            zip.start_file(DOCUMENT_MEMBER, options(CompressionMethod::Deflated))
                .map_err(|error| zip_error(&error))?;
            zip.write_all(
                &serde_json::to_vec(&document).map_err(|error| refuse(error.to_string()))?,
            )?;
            zip.finish()
                .map_err(|error| zip_error(&error))?
                .into_inner()
        }
    };
    let mut body = ExportBody::new(
        bytes,
        EntityCensus {
            basis: CensusBasis::IrArenas,
            counts: input.ir.census(),
        },
        WritePath::Synthesized { consumption },
        ArenaCoverage::Declared(coverage(input.ir)),
        NativeDispositions::dropped("is not written by SolidCraft generation"),
    );
    body.notes = vec![format!(
        "a {CURRENT_FORMAT} design was generated from {} parameters and {} features",
        input.ir.design.parameters.len(),
        input.ir.design.features.len()
    )];
    Ok(body)
}
