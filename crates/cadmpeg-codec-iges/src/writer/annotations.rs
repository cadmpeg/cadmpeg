// SPDX-License-Identifier: Apache-2.0
//! Annotation synthesis from semantic values and planar displays.

use super::{
    reference_marker, with_references, DirectoryColor, Entity, EntityStatus, Placement,
    NO_COORDINATES,
};
use crate::{loss::IgesLossCode, IgesVersion};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::parameter::Tolerance;
use cadmpeg_ir::geometry::Curve;
use cadmpeg_ir::ids::{CurveId, PmiId};
use cadmpeg_ir::pmi::{
    DimensionDisplay, HorizontalAnchor, Placement as PmiPlacement, PmiAnnotation, PmiDefinition,
    PmiDimension, PmiDimensionKind, PmiQuantity, Presentation, PresentationForm, VerticalAnchor,
};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;
use std::collections::{BTreeMap, BTreeSet};

const NOMINAL_ROUNDING_RELATIVE_TOLERANCE: f64 = 1.0e-12;
/// The distance between the baselines of text lines, in text heights.
const LINE_PITCH: f64 = 1.5;

pub(super) fn version_admits(version: IgesVersion, kind: u32, form: i64) -> bool {
    let table = match version {
        IgesVersion::V4_0 => crate::global::GlobalTable::V4_0,
        IgesVersion::V5_0 => crate::global::GlobalTable::V5_0,
        _ => crate::global::GlobalTable::V5Later,
    };
    crate::profile::envelope_a_admits(i64::from(kind), form, table)
}

fn number(value: f64) -> String {
    if value == 0.0 {
        "0".into()
    } else {
        format!("{value:.16e}").replace('e', "D")
    }
}

fn option<'a>(annotation: &'a PmiAnnotation, name: &str) -> Option<&'a NativeOption> {
    annotation
        .native_options
        .iter()
        .find_map(|(key, value)| (key.as_str() == name).then_some(value))
}

fn integer(annotation: &PmiAnnotation, name: &str) -> Option<i64> {
    match option(annotation, name)? {
        NativeOption::Integer(Dimension::Literal(value)) => Some(*value),
        _ => None,
    }
}

fn length(annotation: &PmiAnnotation, name: &str) -> Option<f64> {
    match option(annotation, name)? {
        NativeOption::Length(Dimension::Literal(value)) => Some(value.get()),
        _ => None,
    }
}

fn angle(annotation: &PmiAnnotation, name: &str) -> Option<f64> {
    match option(annotation, name)? {
        NativeOption::Angle(Dimension::Literal(value)) => Some(value.get()),
        _ => None,
    }
}

fn boolean(annotation: &PmiAnnotation, name: &str) -> bool {
    matches!(
        option(annotation, name),
        Some(NativeOption::Bool(Dimension::Literal(true)))
    )
}

fn point(annotation: &PmiAnnotation, name: &str) -> Option<[f64; 2]> {
    match option(annotation, name)? {
        NativeOption::Point(value) => {
            let p = value.get();
            (p.z == 0.0).then_some([p.x, p.y])
        }
        _ => None,
    }
}

fn plane(presentation: &Presentation) -> Result<Transform, &'static str> {
    match &presentation.placement {
        Some(PmiPlacement::Plane { plane, .. }) if plane.is_proper_rigid() => Ok(*plane),
        Some(PmiPlacement::Drawing { .. }) => Err("sheet placement requires Type 404 output"),
        _ => Err("no proper rigid annotation plane"),
    }
}

/// The Directory transformation of an annotation plane. None is the identity.
fn placement(plane: Transform) -> Result<Option<Placement>, &'static str> {
    if plane == Transform::identity() {
        return Ok(None);
    }
    let row = |values: [f64; 4]| -> Result<[FiniteReal; 4], &'static str> {
        let [first, second, third, fourth] = values.map(FiniteReal::new);
        Ok([
            first.ok_or("non-finite plane coefficient")?,
            second.ok_or("non-finite plane coefficient")?,
            third.ok_or("non-finite plane coefficient")?,
            fourth.ok_or("non-finite plane coefficient")?,
        ])
    };
    let [x_row, y_row, z_row] = plane.affine_rows();
    Ok(Some(Placement {
        rows: [row(x_row)?, row(y_row)?, row(z_row)?],
        reflected: false,
    }))
}

fn entity(
    kind: u32,
    form: i64,
    body: String,
    extent: Vec<[f64; 3]>,
    annotation: &PmiAnnotation,
) -> Entity {
    Entity {
        type_code: kind,
        form,
        label: "PMI",
        status: EntityStatus::Annotation,
        parameter_body: body.into_bytes(),
        extent,
        transform: None,
        restates: vec![annotation.id.to_string()],
        spline_claims: None,
    }
}

fn loss(
    losses: &mut Vec<LossNote>,
    code: IgesLossCode,
    annotation: &PmiAnnotation,
    why: impl std::fmt::Display,
) {
    losses.push(code.note(format!("annotation {}: {why}", annotation.id)));
}

fn fields_lost(annotation: &PmiAnnotation, used: &[&str], losses: &mut Vec<LossNote>) {
    let options = annotation
        .native_options
        .keys()
        .filter(|key| !used.contains(&key.as_str()))
        .map(cadmpeg_ir::design::names::CodecName::as_str)
        .collect::<Vec<_>>();
    if annotation
        .name
        .as_deref()
        .is_some_and(|name| !super::writable_name(name))
    {
        loss(
            losses,
            IgesLossCode::WriterAnnotationFieldNotRepresented,
            annotation,
            "name cannot be encoded as a Type 406 Form 15 ASCII name",
        );
    }
    if !options.is_empty() || !annotation.source_settings.is_empty() {
        loss(
            losses,
            IgesLossCode::WriterAnnotationFieldNotRepresented,
            annotation,
            format_args!(
                "native options {} and source settings are not restated",
                options.join(", ")
            ),
        );
    }
    if !annotation.targets.is_empty() {
        loss(
            losses,
            IgesLossCode::WriterAnnotationFieldNotRepresented,
            annotation,
            "measured targets have no written Type 402 relation",
        );
    }
    if annotation.unstated.is_some() {
        loss(
            losses,
            IgesLossCode::WriterAnnotationFieldNotRepresented,
            annotation,
            "unstated members have no written representation",
        );
    }
}

fn latin1_pairs(text: &str) -> Option<String> {
    text.chars()
        .map(|character| {
            let value = u8::try_from(u32::from(character)).ok()?;
            if value < 160 && !(b' '..=b'~').contains(&value) {
                return None;
            }
            let pair = if value < 128 {
                [b' ', value]
            } else {
                [b'.', value - 128]
            };
            Some(pair.map(char::from).iter().collect::<String>())
        })
        .collect()
}

const NOTE_OPTIONS: &[&str] = &[
    "iges:box_width",
    "iges:font_code",
    "iges:slant_angle",
    "iges:mirror_flag",
    "iges:vertical_text",
];

fn note(
    annotation: &PmiAnnotation,
    presentation: &Presentation,
    text: &str,
    version: IgesVersion,
    losses: &mut Vec<LossNote>,
) -> Result<Entity, &'static str> {
    let transform = plane(presentation)?;
    for key in NOTE_OPTIONS {
        if let Some(value) = option(annotation, key) {
            let literal = matches!(
                (*key, value),
                (
                    "iges:box_width",
                    NativeOption::Length(Dimension::Literal(_))
                ) | (
                    "iges:slant_angle",
                    NativeOption::Angle(Dimension::Literal(_))
                ) | (
                    "iges:font_code" | "iges:mirror_flag",
                    NativeOption::Integer(Dimension::Literal(_))
                ) | (
                    "iges:vertical_text",
                    NativeOption::Bool(Dimension::Literal(_))
                )
            );
            if !literal {
                return Err("note option is not a literal of its stated unit");
            }
        }
    }
    if length(annotation, "iges:box_width").is_some_and(|w| w < 0.0) {
        return Err("box width is negative");
    }
    let Some(PmiPlacement::Plane {
        at: Some(at),
        rotation,
        ..
    }) = &presentation.placement
    else {
        return Err("note has no start point");
    };
    let lines = text
        .split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
        .collect::<Vec<_>>();
    if lines.iter().all(|line| line.is_empty()) {
        return Err("empty text has no positive Type 212 character count");
    }
    let latin1_font = integer(annotation, "iges:font_code") == Some(3001)
        && presentation
            .text_style
            .as_ref()
            .is_none_or(|style| style.font_family.is_none());
    let printable = lines
        .iter()
        .flat_map(|line| line.bytes())
        .all(|byte| (b' '..=b'~').contains(&byte));
    let (font, lines) = if !latin1_font && printable {
        let style_font = presentation
            .text_style
            .as_ref()
            .and_then(|style| style.font_family.as_deref());
        let font = match style_font {
            Some("LeRoy") => 2,
            Some("Futura") => 3,
            Some("Comp 80") => 6,
            Some("News Gothic") => 12,
            Some("Lightline Gothic") => 13,
            Some("Simplex Roman") => 14,
            Some("Century Schoolbook") => 17,
            Some("Helvetica") => 18,
            Some("OCR-B") => 19,
            Some(_) => {
                loss(
                    losses,
                    IgesLossCode::WriterAnnotationFieldNotRepresented,
                    annotation,
                    "text_style.font_family uses standard ASCII font 1",
                );
                1
            }
            None => integer(annotation, "iges:font_code")
                .filter(|code| matches!(code, 1 | 2 | 3 | 6 | 12 | 13 | 14 | 17 | 18 | 19))
                .unwrap_or(1),
        };
        (font, lines.into_iter().map(str::to_owned).collect())
    } else {
        if matches!(version, IgesVersion::V4_0 | IgesVersion::V5_0) {
            return Err("non-ASCII text requires font 3001, absent before IGES 5.1");
        }
        if presentation
            .text_style
            .as_ref()
            .is_some_and(|style| style.font_family.is_some())
        {
            loss(
                losses,
                IgesLossCode::WriterAnnotationFieldNotRepresented,
                annotation,
                "font 3001 replaces text_style.font_family for Latin-1 characters",
            );
        }
        (
            3001,
            lines
                .into_iter()
                .map(latin1_pairs)
                .collect::<Option<Vec<_>>>()
                .ok_or("text has characters outside printable ASCII and ISO 8859-1")?,
        )
    };
    if let Some(code) = integer(annotation, "iges:font_code") {
        if code != font
            && presentation
                .text_style
                .as_ref()
                .is_none_or(|style| style.font_family.is_none())
        {
            loss(
                losses,
                IgesLossCode::WriterAnnotationFieldNotRepresented,
                annotation,
                "native font code does not select the edited text and uses standard ASCII font 1",
            );
        }
    }
    let height = presentation
        .text_style
        .as_ref()
        .and_then(|style| style.height)
        .map(cadmpeg_ir::scalar::PositiveLength::get)
        .ok_or("note has no text_style.height")?;
    let width = length(annotation, "iges:box_width").filter(|width| *width >= 0.0);
    if width.is_none() {
        loss(
            losses,
            IgesLossCode::WriterAnnotationFieldNotRepresented,
            annotation,
            "no box width; the Type 212 width field uses its zero default",
        );
    }
    if presentation.anchor.is_some_and(|anchor| {
        anchor.horizontal != HorizontalAnchor::Left || anchor.vertical != VerticalAnchor::Baseline
    }) {
        loss(
            losses,
            IgesLossCode::WriterAnnotationFieldNotRepresented,
            annotation,
            "text anchor uses the Type 212 left baseline origin",
        );
    }
    if !presentation.curves.is_empty() || !presentation.assets.is_empty() {
        loss(
            losses,
            IgesLossCode::WriterAnnotationFieldNotRepresented,
            annotation,
            "note curves and assets are not note components",
        );
    }
    let mirror = integer(annotation, "iges:mirror_flag").unwrap_or(0);
    if !(0..=2).contains(&mirror) {
        return Err("mirror flag is outside 0 through 2");
    }
    let [x, y] = at.get();
    let rotation = rotation.map_or(0.0, cadmpeg_ir::scalar::Angle::get);
    let vertical = boolean(annotation, "iges:vertical_text");
    if lines.len() > 1 {
        loss(
            losses,
            IgesLossCode::WriterAnnotationFieldNotRepresented,
            annotation,
            format_args!(
                "the distance between text lines is not stated; {LINE_PITCH} text heights are \
                 written"
            ),
        );
    }
    let mut strings = Vec::new();
    let mut starts = Vec::new();
    for (line, text) in lines.iter().enumerate() {
        if text.is_empty() {
            continue;
        }
        let pitch = LINE_PITCH
            * height
            * cadmpeg_core::convert::f64_from_index(line).ok_or("note has too many lines")?;
        // The next line of horizontal text is below, and that of vertical text
        // is to the right.
        let (sine, cosine) = rotation.sin_cos();
        let [across, up] = if vertical {
            [pitch * cosine, pitch * sine]
        } else {
            [pitch * sine, -pitch * cosine]
        };
        let start = [x + across, y + up];
        if start.iter().any(|value| !value.is_finite()) {
            return Err("text line overflows in file units");
        }
        starts.push([start[0], start[1], 0.0]);
        strings.push(format!(
            "{},{},{},{},{},{},{},{},{},{},0,{}H{}",
            text.len(),
            width.map(number).unwrap_or_default(),
            number(height),
            font,
            number(angle(annotation, "iges:slant_angle").unwrap_or(std::f64::consts::FRAC_PI_2)),
            number(rotation),
            mirror,
            u8::from(vertical),
            number(start[0]),
            number(start[1]),
            text.len(),
            text
        ));
    }
    let body = format!("{},{};", strings.len(), strings.join(","));
    let mut written = entity(212, 0, body, starts, annotation);
    written.transform = placement(transform)?;
    fields_lost(annotation, NOTE_OPTIONS, losses);
    Ok(written)
}

const LEADER_OPTIONS: &[&str] = &[
    "iges:arrowhead_form",
    "iges:arrowhead_height",
    "iges:arrowhead_width",
];

fn leader(
    annotation: &PmiAnnotation,
    presentation: &Presentation,
    path: &[[f64; 2]],
    version: IgesVersion,
    losses: &mut Vec<LossNote>,
) -> Result<Entity, &'static str> {
    let transform = plane(presentation)?;
    for key in LEADER_OPTIONS {
        if let Some(value) = option(annotation, key) {
            if !matches!(
                (*key, value),
                (
                    "iges:arrowhead_height" | "iges:arrowhead_width",
                    NativeOption::Length(Dimension::Literal(_))
                ) | (
                    "iges:arrowhead_form",
                    NativeOption::Integer(Dimension::Literal(_))
                )
            ) {
                return Err("leader option is not a literal of its stated unit");
            }
        }
    }
    if path.len() < 2 {
        return Err("leader has fewer than two points");
    }
    let form = integer(annotation, "iges:arrowhead_form").unwrap_or(4);
    if !version_admits(version, 214, form) {
        return Err("leader form is absent from the target version");
    }
    let height = length(annotation, "iges:arrowhead_height").unwrap_or(0.0);
    let width = length(annotation, "iges:arrowhead_width").unwrap_or(0.0);
    let valid = if form == 4 {
        height == 0.0 && width == 0.0
    } else if matches!(form, 5 | 6 | 12) {
        height > 0.0 && height == width
    } else {
        height > 0.0 && width > 0.0
    };
    if !valid && version != IgesVersion::V4_0 {
        return Err("leader arrowhead metrics disagree with its form");
    }
    let mut body = format!("{},{},{},0", path.len() - 1, number(height), number(width));
    for p in path {
        for value in p {
            body.push(',');
            body.push_str(&number(*value));
        }
    }
    body.push(';');
    let points = path.iter().map(|[x, y]| [*x, *y, 0.0]).collect();
    let mut written = entity(214, form, body, points, annotation);
    written.transform = placement(transform)?;
    fields_lost(annotation, LEADER_OPTIONS, losses);
    if presentation.text.is_some()
        || !presentation.curves.is_empty()
        || !presentation.assets.is_empty()
    {
        loss(
            losses,
            IgesLossCode::WriterAnnotationFieldNotRepresented,
            annotation,
            "leader text, curves, or assets are not Type 214 fields",
        );
    }
    Ok(written)
}

fn witness(annotation: &PmiAnnotation, points: &[[f64; 2]]) -> Result<Entity, &'static str> {
    if points.len() < 3 || points.len() % 2 != 1 {
        return Err("witness line needs a foot followed by point pairs");
    }
    let mut body = format!("1,{},0", points.len());
    for p in points {
        for value in p {
            body.push(',');
            body.push_str(&number(*value));
        }
    }
    body.push(';');
    let points = points.iter().map(|[x, y]| [*x, *y, 0.0]).collect();
    Ok(entity(106, 40, body, points, annotation))
}

fn witnesses(
    annotation: &PmiAnnotation,
    display: &DimensionDisplay,
) -> Result<Vec<Vec<[f64; 2]>>, &'static str> {
    let mut paths = match option(annotation, "iges:witness_lines") {
        None => Vec::new(),
        Some(NativeOption::List(lines)) => lines
            .iter()
            .map(|line| {
                let NativeOption::List(points) = line else {
                    return Err("witness path is not a list");
                };
                points
                    .iter()
                    .map(|point| match point {
                        NativeOption::Point(p) if p.get().z == 0.0 => Ok([p.get().x, p.get().y]),
                        _ => Err("witness point is not in its display plane"),
                    })
                    .collect::<Result<Vec<_>, _>>()
            })
            .collect::<Result<Vec<_>, _>>()?,
        Some(_) => return Err("witness lines are not a list"),
    };
    if paths.len() != display.anchors.len() {
        return Err("witness paths and neutral anchors have different counts");
    }
    for (path, anchor) in paths.iter_mut().zip(&display.anchors) {
        let first = path.first_mut().ok_or("witness path is empty")?;
        *first = anchor.get();
    }
    Ok(paths)
}

fn validate_witness_curves(
    curves: &BTreeMap<&CurveId, &Curve>,
    presentation: &Presentation,
    paths: &[Vec<[f64; 2]>],
) -> Result<(), &'static str> {
    if presentation.curves.is_empty() {
        return Ok(());
    }
    let transform = plane(presentation)?;
    let mut expected = paths
        .iter()
        .flat_map(|path| path[1..].chunks_exact(2))
        .filter(|pair| pair[0] != pair[1])
        .map(|pair| {
            let point = |[x, y]: [f64; 2]| {
                transform
                    .apply_point(cadmpeg_ir::math::Point3::new(x, y, 0.0))
                    .map(cadmpeg_ir::scalar::FinitePoint3::get)
                    .ok_or("witness point overflows in model units")
            };
            Ok([point(pair[0])?, point(pair[1])?])
        })
        .collect::<Result<Vec<_>, &'static str>>()?;
    if expected.len() != presentation.curves.len() {
        return Err("neutral display curves disagree with witness paths");
    }
    for id in &presentation.curves {
        let curve = curves.get(id).ok_or("display curve is absent")?;
        let Some(cadmpeg_ir::geometry::SolvedCurveGeometry::Nurbs(nurbs)) = curve.geometry.solved()
        else {
            return Err("display curve is not a linear NURBS segment");
        };
        let controls = nurbs.control_points();
        if nurbs.degree() != 1 || controls.len() != 2 {
            return Err("display curve is not one line segment");
        }
        let matched = expected.iter().position(|pair| {
            controls.iter().zip(pair).all(|(point, expected)| {
                let actual = point.get();
                [
                    actual.x - expected.x,
                    actual.y - expected.y,
                    actual.z - expected.z,
                ]
                .iter()
                .all(|d| d.is_finite() && d.abs() <= super::EPS_WRITE_POSITION)
            })
        });
        let Some(index) = matched else {
            return Err("edited neutral display curves disagree with retained witness paths");
        };
        expected.remove(index);
    }
    Ok(())
}

fn add_component(entities: &mut Vec<Entity>, mut component: Entity) -> usize {
    component.status = EntityStatus::AnnotationComponent;
    component.transform = None;
    let index = entities.len();
    entities.push(component);
    index
}

fn property(
    entities: &mut Vec<Entity>,
    annotation: &PmiAnnotation,
    form: i64,
    body: String,
    extent: Vec<[f64; 3]>,
) -> usize {
    let mut property = entity(406, form, body, extent, annotation);
    property.status = EntityStatus::PhysicallyDependent;
    let index = entities.len();
    entities.push(property);
    index
}

fn kind_name(kind: &PmiDimensionKind) -> &'static str {
    match kind {
        PmiDimensionKind::Size => "size",
        PmiDimensionKind::Location => "location",
        PmiDimensionKind::DirectedLocation => "directed location",
        PmiDimensionKind::Linear => "linear",
        PmiDimensionKind::Ordinate => "ordinate",
        PmiDimensionKind::Extent => "extent",
        PmiDimensionKind::AngularSize => "angular size",
        PmiDimensionKind::AngularLocation => "angular location",
        PmiDimensionKind::Angular => "angular",
        PmiDimensionKind::Diameter => "diameter",
        PmiDimensionKind::Radius => "radius",
        PmiDimensionKind::SphericalDiameter => "spherical diameter",
        PmiDimensionKind::SphericalRadius => "spherical radius",
        PmiDimensionKind::CurveLength { .. } => "curve length",
        PmiDimensionKind::Area { .. } => "area",
        PmiDimensionKind::Native(_) => "native",
    }
}

struct DimensionParts<'a> {
    display: &'a PmiAnnotation,
    presentation: &'a Presentation,
    format: &'a DimensionDisplay,
    note: &'a PmiAnnotation,
    text: &'a Presentation,
    leaders: Vec<(&'a PmiAnnotation, &'a Presentation)>,
}

fn dimension_parts<'a>(
    ir: &'a CadIr,
    annotation: &PmiAnnotation,
) -> Result<DimensionParts<'a>, &'static str> {
    let related = ir
        .model
        .pmi
        .iter()
        .filter_map(|a| match &a.definition {
            PmiDefinition::Presentation(p) if p.semantics.contains(&annotation.id) => Some((a, p)),
            _ => None,
        })
        .collect::<Vec<_>>();
    if related.iter().any(|(_, p)| p.semantics.len() != 1) {
        return Err("its note or a line display belongs to several semantic records");
    }
    let displays = related
        .iter()
        .filter(|(_, p)| matches!(p.form, Some(PresentationForm::Dimension(_))))
        .collect::<Vec<_>>();
    let notes = related
        .iter()
        .filter(|(_, p)| matches!(p.form, Some(PresentationForm::Note)))
        .collect::<Vec<_>>();
    let ([(display, presentation)], [(note, text)]) = (displays.as_slice(), notes.as_slice())
    else {
        return Err("dimension needs exactly one line display and one note");
    };
    let Some(PresentationForm::Dimension(format)) = &presentation.form else {
        return Err("dimension display form changed");
    };
    let leaders = related
        .iter()
        .filter(|(_, p)| matches!(p.form, Some(PresentationForm::Leader { .. })))
        .copied()
        .collect::<Vec<_>>();
    if related.len() != leaders.len() + 2 {
        return Err("dimension has unsupported display components");
    }
    let display_plane = plane(presentation)?;
    if related
        .iter()
        .any(|(_, p)| plane(p).ok() != Some(display_plane))
    {
        return Err("dimension components do not share one plane");
    }
    Ok(DimensionParts {
        display,
        presentation,
        format,
        note,
        text,
        leaders,
    })
}

/// A number that a text writes, with its sign.
struct WrittenNumber {
    range: std::ops::Range<usize>,
    value: f64,
    decimals: i32,
}

/// The numbers of `text`: digits with at most one point or comma between
/// them. A sign belongs to its number where it does not follow a digit.
fn written_numbers(text: &str) -> Vec<WrittenNumber> {
    let bytes = text.as_bytes();
    let digit = |index: usize| bytes.get(index).is_some_and(u8::is_ascii_digit);
    let mut numbers = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        let leads = matches!(bytes[index], b'.' | b',') && digit(index + 1);
        if !digit(index) && !leads {
            index += 1;
            continue;
        }
        let digits = index;
        while digit(index) {
            index += 1;
        }
        let mut decimals = 0_usize;
        if matches!(bytes.get(index), Some(b'.' | b',')) && digit(index + 1) {
            index += 1;
            while digit(index) {
                index += 1;
                decimals += 1;
            }
        }
        let signed = digits
            .checked_sub(1)
            .filter(|sign| matches!(bytes[*sign], b'+' | b'-'))
            .filter(|sign| sign.checked_sub(1).is_none_or(|before| !digit(before)));
        let start = signed.unwrap_or(digits);
        let value = text[start..index].replace(',', ".").parse::<f64>();
        if let (Ok(value), Ok(decimals)) = (value, i32::try_from(decimals)) {
            numbers.push(WrittenNumber {
                range: start..index,
                value,
                decimals,
            });
        }
    }
    numbers
}

/// The text of the note of a dimension of `value`, which `number` states, and
/// whether the text states the value. A text that states the value within the
/// rounding of its number stays. The one number of another text is replaced.
/// A text with no number, or with several, stays.
fn dimension_text(before: Option<&str>, number: &str, value: f64) -> (String, bool) {
    let Some(before) = before else {
        return (number.to_owned(), true);
    };
    let numbers = written_numbers(before);
    let states = |written: &WrittenNumber| {
        let rounding = 0.5 * 10.0_f64.powi(-written.decimals);
        (written.value - value).abs()
            <= rounding + NOMINAL_ROUNDING_RELATIVE_TOLERANCE * value.abs()
    };
    if numbers.iter().any(states) {
        return (before.to_owned(), true);
    }
    match numbers.as_slice() {
        [WrittenNumber { range, .. }] => {
            let mut text = before.to_owned();
            text.replace_range(range.clone(), number);
            (text, true)
        }
        _ => (before.to_owned(), false),
    }
}

fn dimension(
    ir: &CadIr,
    curves: &BTreeMap<&CurveId, &Curve>,
    annotation: &PmiAnnotation,
    dimension: &PmiDimension,
    version: IgesVersion,
    entities: &mut Vec<Entity>,
    losses: &mut Vec<LossNote>,
) -> Result<Vec<String>, &'static str> {
    let mut kind = match dimension.dimension {
        PmiDimensionKind::Angular => 202,
        PmiDimensionKind::Diameter => 206,
        PmiDimensionKind::Linear => 216,
        PmiDimensionKind::Ordinate => 218,
        PmiDimensionKind::Radius => 222,
        _ => return Err("dimension kind has no implemented IGES entity"),
    };
    let parts = dimension_parts(ir, annotation)?;
    if matches!(kind, 206 | 222)
        && parts.leaders.len() == 2
        && point(parts.display, "iges:arc_center").is_none()
    {
        kind = 216;
    }
    let linear_form = match dimension.dimension {
        PmiDimensionKind::Diameter => 1,
        PmiDimensionKind::Radius => 2,
        _ => 0,
    };
    let nominal = dimension
        .literal_nominal()
        .ok_or("dimension nominal is absent or parameter bound")?;
    if dimension.nominal_disagrees_with_kind() {
        return Err("nominal quantity disagrees with dimension kind");
    }
    let unit = if nominal.quantity == PmiQuantity::Angle {
        cadmpeg_ir::design::units::UnitSymbol::Deg.canonical().0
    } else {
        1.0
    };
    let value = nominal.value.get() / unit;
    if !value.is_finite() {
        return Err("nominal overflows in file units");
    }
    let decimals = parts
        .format
        .number_format
        .as_ref()
        .and_then(|format| format.decimals)
        .or(dimension.decimals);
    let text = if let Some(decimals) = decimals {
        format!("{:.*}", usize::from(decimals), value)
    } else {
        value.to_string()
    };
    let rounding = decimals.map_or(0.0, |d| 0.5 * 10.0_f64.powi(-i32::from(d)) * unit);
    if (text
        .parse::<f64>()
        .map_err(|_| "formatted nominal is not numeric")?
        * unit
        - nominal.value.get())
    .abs()
        > NOMINAL_ROUNDING_RELATIVE_TOLERANCE * nominal.value.get().abs().max(1.0)
    {
        loss(
            losses,
            IgesLossCode::WriterAnnotationFieldNotRepresented,
            annotation,
            format_args!(
                "display decimals round the nominal with a bound of {rounding} canonical units"
            ),
        );
    }
    if parts.format.negated == Some(true)
        || parts.format.line_directions.is_some()
        || parts.format.number_format.as_ref().is_some_and(|f| {
            f.prefix.is_some()
                || f.suffix.is_some()
                || f.trim_zeros.is_some()
                || f.round_to.is_some()
                || f.unit_shown.is_some()
        })
    {
        loss(
            losses,
            IgesLossCode::WriterAnnotationFieldNotRepresented,
            parts.display,
            "number-format fields other than decimals and line directions have no written property",
        );
    }
    if !dimension.modifiers.is_empty()
        || dimension.measured.is_some()
        || dimension.along.is_some()
        || dimension.angle_selection.is_some()
        || dimension.first_side.is_some()
    {
        loss(
            losses,
            IgesLossCode::WriterAnnotationFieldNotRepresented,
            annotation,
            "dimension modifiers and measurement selection have no written IGES field",
        );
    }
    let (note_text, states_value) = dimension_text(parts.text.text.as_deref(), &text, value);
    if !states_value {
        loss(
            losses,
            IgesLossCode::WriterPmiMeaningNotRepresented,
            annotation,
            "the value is not written: its note has no number or several, and none is the value",
        );
    }
    let note_index = add_component(
        entities,
        note(parts.note, parts.text, &note_text, version, losses)?,
    );
    let mut leader_indexes = Vec::new();
    for (index, (source, leader_display)) in parts.leaders.iter().enumerate() {
        let Some(PresentationForm::Leader { path }) = &leader_display.form else {
            return Err("leader display form changed");
        };
        let path = path.iter().map(|point| point.get()).collect::<Vec<_>>();
        if index == 0 {
            if let Some(at) = parts.format.line_at {
                if *path.first().ok_or("leader path is empty")? != at.get() {
                    return Err("line_at and first leader tip disagree");
                }
            }
        }
        leader_indexes.push(add_component(
            entities,
            leader(source, leader_display, &path, version, losses)?,
        ));
    }
    let witness_paths = witnesses(parts.display, parts.format)?;
    let leader_lines = parts.leaders.iter().any(|(_, p)| match &p.form {
        Some(PresentationForm::Leader { path }) => path.windows(2).any(|pair| pair[0] != pair[1]),
        _ => false,
    });
    let witness_lines = witness_paths.iter().any(|path| {
        path.get(1..)
            .is_some_and(|points| points.chunks_exact(2).any(|pair| pair[0] != pair[1]))
    });
    if !leader_lines && !witness_lines {
        return Err("dimension has no nonzero display line");
    }
    let mut witness_indexes = Vec::new();
    for path in &witness_paths {
        witness_indexes.push(add_component(entities, witness(parts.display, path)?));
    }
    let centre = point(parts.display, "iges:arc_center");
    let component_ref = |indexes: &[usize], slot| {
        indexes
            .get(slot)
            .map_or_else(|| "0".into(), |index| reference_marker(*index))
    };
    let note_ref = reference_marker(note_index);
    let leader_ref = |slot| component_ref(&leader_indexes, slot);
    let witness_ref = |slot| component_ref(&witness_indexes, slot);
    let (form, body) = match kind {
        216 if leader_indexes.len() == 2 && witness_indexes.len() <= 2 => (
            linear_form,
            format!(
                "{note_ref},{},{},{},{}",
                leader_ref(0),
                leader_ref(1),
                witness_ref(0),
                witness_ref(1)
            ),
        ),
        206 if (1..=2).contains(&leader_indexes.len()) && witness_indexes.is_empty() => {
            let [x, y] = centre.ok_or("diameter display has no arc center")?;
            (
                0,
                format!(
                    "{note_ref},{},{},{},{}",
                    leader_ref(0),
                    leader_ref(1),
                    number(x),
                    number(y)
                ),
            )
        }
        222 if (1..=2).contains(&leader_indexes.len()) && witness_indexes.is_empty() => {
            let [x, y] = centre.ok_or("radius display has no arc center")?;
            if leader_indexes.len() == 2 && entities[leader_indexes[1]].form != 4 {
                return Err("second radius leader must have form 4");
            }
            let mut body = format!("{note_ref},{},{},{}", leader_ref(0), number(x), number(y));
            if leader_indexes.len() == 2 {
                body.push(',');
                body.push_str(&leader_ref(1));
            }
            (i64::from(leader_indexes.len() == 2), body)
        }
        202 if leader_indexes.len() == 2 && witness_indexes.len() <= 2 => {
            let [x, y] = centre.ok_or("angular display has no vertex")?;
            let radius = length(parts.display, "iges:leader_arc_radius")
                .ok_or("angular display has no leader arc radius")?;
            if radius <= 0.0 {
                return Err("leader arc radius is not positive");
            }
            (
                0,
                format!(
                    "{note_ref},{},{},{},{},{},{},{}",
                    witness_ref(0),
                    witness_ref(1),
                    number(x),
                    number(y),
                    number(radius),
                    leader_ref(0),
                    leader_ref(1)
                ),
            )
        }
        218 if leader_indexes.len() == 1 && witness_indexes.is_empty() => {
            (0, format!("{note_ref},{}", leader_ref(0)))
        }
        218 if leader_indexes.is_empty() && witness_indexes.len() == 1 => {
            (0, format!("{note_ref},{}", witness_ref(0)))
        }
        218 if leader_indexes.len() == 1
            && witness_indexes.len() == 1
            && version != IgesVersion::V4_0 =>
        {
            (
                1,
                format!("{note_ref},{},{}", witness_ref(0), leader_ref(0)),
            )
        }
        _ => return Err("display lines do not satisfy the dimension's IGES component counts"),
    };
    if !version_admits(version, kind, form) {
        return Err("dimension form is absent from the target version");
    }
    validate_witness_curves(curves, parts.presentation, &witness_paths)?;
    let mut properties = Vec::new();
    if matches!(version, IgesVersion::V4_0 | IgesVersion::V5_0) {
        if dimension.tolerance.is_some() || decimals.is_some() {
            loss(losses,IgesLossCode::WriterAnnotationFieldNotRepresented,annotation,"Type 406 Forms 28, 29 and 31 are absent before IGES 5.1; tolerance and decimal property are omitted");
        }
    } else {
        properties.push(property(
            entities,
            annotation,
            28,
            format!(
                "6,0,{},1,1H ,0,{};",
                if nominal.quantity == PmiQuantity::Angle {
                    100
                } else {
                    2
                },
                decimals.map_or_else(
                    || text
                        .split_once('.')
                        .map_or(0, |(_, fraction)| fraction.len()),
                    usize::from
                )
            ),
            NO_COORDINATES,
        ));
        match &dimension.tolerance {
            Some(Tolerance::Basic) => {
                loss(losses,IgesLossCode::WriterAnnotationFieldNotRepresented,annotation,"CADIR has no basic-box corner member; Form 31 corners use the note box metrics");
                let Some(PmiPlacement::Plane {
                    at: Some(at),
                    rotation,
                    ..
                }) = &parts.text.placement
                else {
                    return Err("basic dimension has no text origin");
                };
                let width = length(parts.note, "iges:box_width")
                    .filter(|w| *w > 0.0)
                    .ok_or("basic dimension has no positive box width")?;
                let height = parts
                    .text
                    .text_style
                    .as_ref()
                    .and_then(|style| style.height)
                    .ok_or("basic dimension has no text height")?
                    .get();
                let (sine, cosine) = rotation
                    .map_or(0.0, cadmpeg_ir::scalar::Angle::get)
                    .sin_cos();
                let [x, y] = at.get();
                let mut body = String::from("8");
                let mut corners = Vec::new();
                for [horizontal, vertical] in
                    [[0.0, 0.0], [width, 0.0], [width, height], [0.0, height]]
                {
                    let corner = [
                        x + horizontal * cosine - vertical * sine,
                        y + horizontal * sine + vertical * cosine,
                    ];
                    corners.push([corner[0], corner[1], 0.0]);
                    for value in corner {
                        if !value.is_finite() {
                            return Err("basic dimension box overflows in file units");
                        }
                        body.push(',');
                        body.push_str(&number(value));
                    }
                }
                body.push(';');
                properties.push(property(entities, annotation, 31, body, corners));
            }
            Some(Tolerance::Deviations(deviations)) => {
                let upper = deviations.upper.get() / unit;
                let lower = deviations.lower.get() / unit;
                if !upper.is_finite() || !lower.is_finite() {
                    return Err("tolerance overflows in file units");
                }
                if lower > upper {
                    return Err("tolerance lower deviation exceeds upper deviation");
                }
                properties.push(property(
                    entities,
                    annotation,
                    29,
                    format!(
                        "8,0,2,2,{},{},0,0,{};",
                        number(upper),
                        number(lower),
                        decimals.unwrap_or(0)
                    ),
                    NO_COORDINATES,
                ));
            }
            Some(_) => loss(
                losses,
                IgesLossCode::WriterAnnotationFieldNotRepresented,
                annotation,
                "limits and fits tolerance has no written Type 406 Form 29 representation",
            ),
            None => {}
        }
    }
    if let Some(name) = annotation
        .name
        .as_deref()
        .filter(|name| super::writable_name(name))
    {
        properties.push(property(
            entities,
            annotation,
            15,
            format!("1,{}H{};", name.len(), name),
            NO_COORDINATES,
        ));
    }
    let components: Vec<usize> = [note_index]
        .into_iter()
        .chain(leader_indexes.iter().copied())
        .chain(witness_indexes.iter().copied())
        .chain(properties.iter().copied())
        .collect();
    let mut body = body;
    if !properties.is_empty() {
        body.push_str(",0,");
        body.push_str(&properties.len().to_string());
        for index in properties {
            body.push(',');
            body.push_str(&reference_marker(index));
        }
    }
    body.push(';');
    let mut extent = match (kind, centre) {
        (202, Some([x, y])) => {
            let radius = length(parts.display, "iges:leader_arc_radius").unwrap_or(0.0);
            vec![[x - radius, y - radius, 0.0], [x + radius, y + radius, 0.0]]
        }
        (206 | 222, Some([x, y])) => vec![[x, y, 0.0]],
        _ => NO_COORDINATES,
    };
    for index in components {
        extent.append(&mut entities[index].extent);
    }
    let mut parent = entity(kind, form, body, extent, annotation);
    parent.transform = placement(plane(parts.presentation)?)?;
    entities.push(parent);
    fields_lost(annotation, &[], losses);
    let mut used = vec!["iges:witness_lines"];
    if matches!(kind, 202 | 206 | 222) {
        used.push("iges:arc_center");
    }
    if kind == 202 {
        used.push("iges:leader_arc_radius");
    }
    fields_lost(parts.display, &used, losses);
    if parts.display.name != annotation.name || parts.display.visible != annotation.visible {
        loss(
            losses,
            IgesLossCode::WriterAnnotationFieldNotRepresented,
            parts.display,
            "line-display name or visibility differs from its semantic owner",
        );
    }
    if parts.presentation.anchor.is_some() || parts.presentation.text_style.is_some() {
        loss(
            losses,
            IgesLossCode::WriterAnnotationFieldNotRepresented,
            parts.display,
            "line-display anchor and text style have no IGES field",
        );
    }
    if parts.presentation.text.is_some() || !parts.presentation.assets.is_empty() {
        loss(
            losses,
            IgesLossCode::WriterAnnotationFieldNotRepresented,
            parts.display,
            "line-display text or assets have no dimension field",
        );
    }
    let mut consumed = vec![
        annotation.id.to_string(),
        parts.display.id.to_string(),
        parts.note.id.to_string(),
    ];
    consumed.extend(parts.leaders.iter().map(|(a, _)| a.id.to_string()));
    Ok(consumed)
}

/// Makes each curve that a presentation draws, and that no written entity
/// names, an independent entity.
fn free_drawn_segments(
    ir: &CadIr,
    entities: &mut [Entity],
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let mut drawn = BTreeMap::new();
    for annotation in &ir.model.pmi {
        if let PmiDefinition::Presentation(presentation) = &annotation.definition {
            for curve in &presentation.curves {
                drawn.entry(curve.as_str()).or_insert(annotation);
            }
        }
    }
    if drawn.is_empty() {
        return Ok(());
    }
    let mut named = BTreeSet::new();
    for entity in entities.iter() {
        with_references(&entity.parameter_body, |index| {
            named.insert(index);
            Ok(reference_marker(index))
        })?;
    }
    for (index, entity) in entities.iter_mut().enumerate() {
        if !entity.status.is_physically_dependent() || named.contains(&index) {
            continue;
        }
        let annotation = entity.restates.iter().find_map(|id| drawn.get(id.as_str()));
        if let Some(annotation) = annotation {
            entity.status = EntityStatus::Independent;
            loss(
                losses,
                IgesLossCode::WriterAnnotationFieldNotRepresented,
                annotation,
                "drawn segment also uses an independent geometry entity",
            );
        }
    }
    Ok(())
}

pub(super) fn append(
    ir: &CadIr,
    version: IgesVersion,
    entities: &mut Vec<Entity>,
    presentations: &mut BTreeMap<usize, super::Presentation>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    if ir.model.pmi.is_empty() {
        return Ok(());
    }
    let start = entities.len();
    free_drawn_segments(ir, entities, losses)?;
    let curves = ir
        .geometry
        .curves
        .iter()
        .map(|curve| (&curve.id, curve))
        .collect();
    let mut consumed = BTreeSet::new();
    for annotation in &ir.model.pmi {
        if let PmiDefinition::Dimension(value) = &annotation.definition {
            let (start, reported) = (entities.len(), losses.len());
            match dimension(ir, &curves, annotation, value, version, entities, losses) {
                Ok(ids) => {
                    consumed.extend(ids);
                }
                Err(why) => {
                    entities.truncate(start);
                    losses.truncate(reported);
                    loss(
                        losses,
                        IgesLossCode::WriterDimensionOmitted,
                        annotation,
                        format_args!("{} dimension: {why}", kind_name(&value.dimension)),
                    );
                }
            }
        }
    }
    for annotation in &ir.model.pmi {
        if consumed.contains(annotation.id.as_str()) {
            continue;
        }
        match &annotation.definition {
            PmiDefinition::Dimension(_) => {}
            PmiDefinition::Presentation(p) => {
                let written = match &p.form {
                    Some(PresentationForm::Note) | None if p.text.is_some() => note(
                        annotation,
                        p,
                        p.text.as_deref().unwrap_or_default(),
                        version,
                        losses,
                    ),
                    Some(PresentationForm::Leader { path }) => leader(
                        annotation,
                        p,
                        &path.iter().map(|p| p.get()).collect::<Vec<_>>(),
                        version,
                        losses,
                    ),
                    _ if integer(annotation,"iges:line_form")==Some(40) => Err("standalone witness presentation has no foot member; its segments remain geometry"),
                    _ => Err("presentation form requires annotation output outside notes and leaders"),
                };
                match written {
                    Ok(written) => {
                        let index = entities.len();
                        entities.push(written);
                        let mut display = super::named_presentation(
                            annotation.name.as_deref(),
                            (DirectoryColor::Standard(0), None),
                        );
                        display.visible = annotation.visible;
                        presentations.insert(index, display);
                        if !p.semantics.is_empty() {
                            loss(
                                losses,
                                IgesLossCode::WriterPmiMeaningNotRepresented,
                                annotation,
                                "presentation is written without its semantic links",
                            );
                        }
                    }
                    Err(why) => loss(
                        losses,
                        if p.text.is_some() {
                            IgesLossCode::WriterAnnotationTextNotRepresented
                        } else {
                            IgesLossCode::WriterAnnotationOmitted
                        },
                        annotation,
                        why,
                    ),
                }
            }
            definition => loss(
                losses,
                IgesLossCode::WriterPmiMeaningNotRepresented,
                annotation,
                match definition {
                    PmiDefinition::Datum { .. } => {
                        "datum identification has no semantic IGES entity"
                    }
                    PmiDefinition::DatumSystem { .. } => "datum system has no semantic IGES entity",
                    PmiDefinition::DatumTarget { .. } => "datum target has no semantic IGES entity",
                    PmiDefinition::GeometricTolerance { .. } => {
                        "geometric tolerance has no semantic IGES entity"
                    }
                    _ => "semantic note has no placed graphical display",
                },
            ),
        }
    }
    let annotations = ir.model.pmi.iter();
    let annotations = annotations
        .map(|annotation| (annotation.id.as_str(), annotation))
        .collect::<BTreeMap<_, _>>();
    for (index, entity) in entities
        .iter()
        .enumerate()
        .skip(start)
        .filter(|(_, entity)| matches!(entity.type_code, 202 | 206 | 212 | 214 | 216 | 218 | 222))
    {
        for id in &entity.restates {
            if let Some(annotation) = annotations.get(id.as_str()) {
                let mut display = super::named_presentation(
                    annotation.name.as_deref(),
                    (DirectoryColor::Standard(0), None),
                );
                display.visible = annotation.visible;
                if !matches!(entity.type_code, 212 | 214) {
                    display.name = None;
                }
                presentations.insert(index, display);
            }
        }
    }
    let drawn = ir
        .model
        .pmi
        .iter()
        .filter_map(|annotation| match &annotation.definition {
            PmiDefinition::Presentation(p) if !p.curves.is_empty() => Some(&p.semantics),
            _ => None,
        })
        .flatten()
        .map(PmiId::as_str)
        .collect::<BTreeSet<_>>();
    for entity in &mut entities[start..] {
        let geometric_owner = entity.restates.iter().any(|id| drawn.contains(id.as_str()));
        if matches!(entity.type_code, 212 | 214) || !geometric_owner {
            entity.restates.clear();
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::dimension_text;

    #[test]
    fn a_dimension_keeps_a_text_that_states_its_value() {
        for (before, value, text, states) in [
            (None, 10.0, "10", true),
            (Some("10.00"), 10.0, "10.00", true),
            (Some("2X 10.0 DIA."), 10.0, "2X 10.0 DIA.", true),
            (Some("10 +0.2/-0.1"), 10.0, "10 +0.2/-0.1", true),
            (Some("12,5"), 12.5, "12,5", true),
            (Some("DIA. 9 mm"), 10.0, "DIA. 10 mm", true),
            (Some("-4.0"), -10.0, "-10", true),
            (Some("5-10"), 7.0, "5-10", false),
            (Some("SEE NOTE"), 10.0, "SEE NOTE", false),
        ] {
            assert_eq!(
                dimension_text(before, &value.to_string(), value),
                (text.to_owned(), states),
                "{before:?}"
            );
        }
    }
}
