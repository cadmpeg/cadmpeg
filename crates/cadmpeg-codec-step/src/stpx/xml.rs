// SPDX-License-Identifier: Apache-2.0
//! Bounded XML helpers for AP242 BO-Model and Domain Model documents.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::design::units::{UnitSymbol, UnitSystem};
use cadmpeg_ir::scalar::Magnification;
use cadmpeg_ir::transform::Transform;
use roxmltree::Node;

/// XML Schema Instance namespace URI.
pub(crate) const XSI_NS: &str = "http://www.w3.org/2001/XMLSchema-instance";

/// Number of entries in a 3x3 rotation matrix.
const MATRIX_COORDS: usize = 9;
/// Minimum vector norm treated as a meaningful direction.
const MIN_DIRECTION_NORM: f64 = 1e-12;
/// Conversion factor from nanometres to millimetres.
const NANOMETRES_TO_MM: f64 = 1e-6;

/// Local name of an element node, ignoring any namespace prefix.
pub(super) fn local_name<'a>(node: Node<'a, 'a>) -> &'a str {
    node.tag_name().name()
}

/// Returns the first direct child element with the given local name.
pub(crate) fn child<'a, 'input>(node: Node<'a, 'input>, name: &str) -> Option<Node<'a, 'input>> {
    node.children()
        .find(|child| child.is_element() && child.tag_name().name() == name)
}

/// Iterates direct child elements with the given local name.
pub(crate) fn children<'a, 'input>(
    node: Node<'a, 'input>,
    name: &'a str,
) -> impl Iterator<Item = Node<'a, 'input>> + 'a {
    node.children()
        .filter(move |child| child.is_element() && child.tag_name().name() == name)
}

/// Local name of an element's `xsi:type` attribute, stripping any prefix.
///
/// Only for callers that do not dispatch on AP242 schema types; schema-level
/// dispatch must use [`resolve_ap242_xsi_type`].
#[cfg(test)]
pub(super) fn xsi_type_local<'a>(node: Node<'a, '_>) -> Option<&'a str> {
    let raw = node
        .attribute((XSI_NS, "type"))
        .or_else(|| node.attribute("xsi:type"))?;
    Some(raw.rsplit_once(':').map_or(raw, |(_, local)| local))
}

/// Foreign or unbound `xsi:type` `QName` encountered during namespace-qualified
/// AP242 type resolution.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct ForeignXsiType<'a> {
    pub(super) raw: &'a str,
    pub(super) namespace: Option<&'a str>,
}

/// Namespace URI of the root `<Uos>` element when present.
pub(crate) fn root_ap242_namespace<'a>(root_el: Node<'a, '_>) -> Option<&'a str> {
    root_el.tag_name().namespace()
}

/// Resolves an element's `xsi:type` attribute against in-scope `xmlns:*`
/// declarations and verifies that it belongs to `expected_ns`.
///
/// - Absent `xsi:type` returns `Ok(None)`.
/// - Prefixed `xsi:type="p:Local"` resolves `p` in scope:
///   - bound to `expected_ns` -> `Ok(Some("Local"))`;
///   - bound to a different namespace or unbound -> `Err(ForeignXsiType)`.
/// - Unprefixed `xsi:type="Local"` checks the in-scope default namespace:
///   - bound to a different namespace -> `Err(ForeignXsiType)`;
///   - bound to `expected_ns` or absent -> `Ok(Some("Local"))`.
pub(super) fn resolve_ap242_xsi_type<'a>(
    node: Node<'a, '_>,
    expected_ns: Option<&str>,
) -> Result<Option<&'a str>, ForeignXsiType<'a>> {
    let Some(raw) = node
        .attribute((XSI_NS, "type"))
        .or_else(|| node.attribute("xsi:type"))
    else {
        return Ok(None);
    };
    let raw = raw.trim();
    if let Some((prefix, local)) = raw.split_once(':') {
        let resolved_ns = node.lookup_namespace_uri(Some(prefix));
        match (resolved_ns, expected_ns) {
            (Some(actual), Some(expected)) if actual == expected => Ok(Some(local)),
            (Some(actual), None) if !actual.is_empty() => Ok(Some(local)),
            _ => Err(ForeignXsiType {
                raw,
                namespace: resolved_ns,
            }),
        }
    } else {
        let default_ns = node.lookup_namespace_uri(None);
        match (default_ns, expected_ns) {
            (Some(actual), Some(expected)) if actual != expected => Err(ForeignXsiType {
                raw,
                namespace: Some(actual),
            }),
            _ => Ok(Some(raw)),
        }
    }
}

/// Returns the trimmed non-empty `uid` attribute of an element.
pub(super) fn uid<'a>(node: Node<'a, '_>) -> Option<&'a str> {
    node.attribute("uid")
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

/// Returns the trimmed non-empty `uidRef` attribute of an element.
pub(super) fn uid_ref<'a>(node: Node<'a, '_>) -> Option<&'a str> {
    node.attribute("uidRef")
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

/// Returns the trimmed non-empty text content of a node.
pub(super) fn non_empty_text<'a>(node: Node<'a, '_>) -> Option<&'a str> {
    node.text().map(str::trim).filter(|value| !value.is_empty())
}

/// Filters CAx-IF placeholder strings that mean no value was supplied.
pub(super) fn meaningful(value: &str) -> Option<&str> {
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed == "/NULL" {
        None
    } else {
        Some(trimmed)
    }
}

/// Extracts an `Id` element value (`@id` or first `Identifier/@id`).
pub(super) fn read_id<'a>(node: Node<'a, '_>) -> Option<&'a str> {
    let id_el = child(node, "Id")?;
    id_el.attribute("id").and_then(meaningful).or_else(|| {
        children(id_el, "Identifier").find_map(|ident| ident.attribute("id").and_then(meaningful))
    })
}

/// Extracts a `DescriptorSelect` or `MultiLingualStringSelect` string from a
/// child element such as `Name` or `Description`.
pub(super) fn read_text_select(node: Node<'_, '_>) -> Option<String> {
    if let Some(s) = child(node, "CharacterString").and_then(non_empty_text) {
        return meaningful(s).map(str::to_owned);
    }
    if let Some(s) = children(node, "LocalizedString").find_map(non_empty_text) {
        return meaningful(s).map(str::to_owned);
    }
    if let Some(desc) = child(node, "Descriptor") {
        if let Some(text) = child(desc, "Text") {
            return read_text_select(text);
        }
    }
    non_empty_text(node).and_then(meaningful).map(str::to_owned)
}

/// Extracts a `ClassSelect` or `PartClassSelect` string value.
pub(super) fn read_class_select(node: Node<'_, '_>) -> Option<String> {
    child(node, "ClassString")
        .or_else(|| child(node, "PartCategoryEnum"))
        .and_then(non_empty_text)
        .and_then(meaningful)
        .map(str::to_owned)
}

/// Extracts the primary `Name` text from a `NameAndAddress` header element.
pub(super) fn read_name_and_address(node: Node<'_, '_>) -> Option<String> {
    child(node, "Name")
        .and_then(non_empty_text)
        .map(str::to_owned)
}

/// Parses up to `expected` finite `f64` values separated by ASCII whitespace
/// or commas.
pub(super) fn parse_floats(text: &str, expected: usize) -> Option<[f64; MATRIX_COORDS]> {
    debug_assert!(expected <= MATRIX_COORDS);
    let mut out = [0.0; MATRIX_COORDS];
    let mut count = 0usize;
    for token in text.split(|c: char| c.is_ascii_whitespace() || c == ',') {
        if token.is_empty() {
            continue;
        }
        if count >= expected {
            return None;
        }
        let value = token.parse::<f64>().ok()?;
        if !value.is_finite() {
            return None;
        }
        out[count] = value;
        count = count.checked_add(1_usize)?;
    }
    (count == expected).then_some(out)
}

/// Parsed `CartesianTransformation` element.
#[derive(Debug, Clone, Copy)]
pub(super) struct ParsedCartesian {
    pub(super) rotation: [f64; 9],
    pub(super) translation: [f64; 3],
    pub(super) scale: f64,
}

pub(super) fn parse_cartesian_transformation(node: Node<'_, '_>) -> Option<ParsedCartesian> {
    let rotation_text = child(node, "RotationMatrix").and_then(non_empty_text)?;
    let translation_text = child(node, "TranslationVector").and_then(non_empty_text)?;
    let rotation = parse_floats(rotation_text, 9)?;
    let translation_full = parse_floats(translation_text, 3)?;
    let scale = match child(node, "Scale").and_then(non_empty_text) {
        Some(text) => {
            let value = text.parse::<f64>().ok()?;
            if !value.is_finite() || value == 0.0 {
                return None;
            }
            value
        }
        None => 1.0,
    };
    Some(ParsedCartesian {
        rotation,
        translation: [
            translation_full[0],
            translation_full[1],
            translation_full[2],
        ],
        scale,
    })
}

impl ParsedCartesian {
    /// Converts this transformation to a millimetre-scaled row-major `Transform`.
    ///
    /// Per ISO/TS 10303-4442 / MBx-IF AP242 XML Assembly Structure, `RotationMatrix`
    /// holds `xx xy xz yx yy yz zx zy zz` in row-major order.
    pub(super) fn to_transform(self, length_scale_to_mm: f64) -> Option<Transform> {
        let r = self.rotation;
        let s = self.scale;
        let t = self.translation;
        Transform::affine([
            [r[0] * s, r[1] * s, r[2] * s, t[0] * length_scale_to_mm],
            [r[3] * s, r[4] * s, r[5] * s, t[1] * length_scale_to_mm],
            [r[6] * s, r[7] * s, r[8] * s, t[2] * length_scale_to_mm],
        ])
    }
}

/// Defect encountered while parsing or constructing an `AxisPlacement` frame.
#[derive(Debug, Clone)]
pub(super) struct AxisPlacementError {
    pub(super) field: &'static str,
    pub(super) reason: String,
}

impl AxisPlacementError {
    fn new(field: &'static str, reason: impl Into<String>) -> Self {
        Self {
            field,
            reason: reason.into(),
        }
    }
}

/// Parsed `AxisPlacement` item (position, optional axis, optional ref direction).
#[derive(Debug, Clone, Copy)]
pub(super) struct ParsedAxisPlacement {
    pub(super) position: [f64; 3],
    pub(super) axis: [f64; 3],
    pub(super) ref_direction: Option<[f64; 3]>,
}

pub(super) fn parse_axis_placement(
    node: Node<'_, '_>,
) -> Result<ParsedAxisPlacement, AxisPlacementError> {
    let pos_el = child(node, "Position")
        .ok_or_else(|| AxisPlacementError::new("Position", "missing element"))?;
    let pos_text = non_empty_text(pos_el)
        .ok_or_else(|| AxisPlacementError::new("Position", "empty element"))?;
    let pos = parse_floats(pos_text, 3).ok_or_else(|| {
        AxisPlacementError::new(
            "Position",
            format!("malformed or non-finite vector '{pos_text}'"),
        )
    })?;
    let axis = match child(node, "Axis") {
        Some(axis_el) => {
            let text = non_empty_text(axis_el)
                .ok_or_else(|| AxisPlacementError::new("Axis", "empty element"))?;
            let vals = parse_floats(text, 3).ok_or_else(|| {
                AxisPlacementError::new("Axis", format!("malformed or non-finite vector '{text}'"))
            })?;
            let vec = [vals[0], vals[1], vals[2]];
            if vec_normalize(vec).is_none() {
                return Err(AxisPlacementError::new(
                    "Axis",
                    format!("zero or degenerate vector '{text}'"),
                ));
            }
            vec
        }
        None => [0.0, 0.0, 1.0],
    };
    let ref_direction = match child(node, "RefDirection") {
        Some(ref_el) => {
            let text = non_empty_text(ref_el)
                .ok_or_else(|| AxisPlacementError::new("RefDirection", "empty element"))?;
            let vals = parse_floats(text, 3).ok_or_else(|| {
                AxisPlacementError::new(
                    "RefDirection",
                    format!("malformed or non-finite vector '{text}'"),
                )
            })?;
            let vec = [vals[0], vals[1], vals[2]];
            let Some(unit_ref) = vec_normalize(vec) else {
                return Err(AxisPlacementError::new(
                    "RefDirection",
                    format!("zero or degenerate vector '{text}'"),
                ));
            };
            let z = vec_normalize(axis)
                .ok_or_else(|| AxisPlacementError::new("Axis", "zero or degenerate vector"))?;
            let proj = vec_dot(unit_ref, z);
            let ortho_x = [
                unit_ref[0] - proj * z[0],
                unit_ref[1] - proj * z[1],
                unit_ref[2] - proj * z[2],
            ];
            if vec_normalize(ortho_x).is_none() {
                return Err(AxisPlacementError::new(
                    "RefDirection",
                    format!("vector '{text}' is parallel to Axis"),
                ));
            }
            Some(vec)
        }
        None => None,
    };
    Ok(ParsedAxisPlacement {
        position: [pos[0], pos[1], pos[2]],
        axis,
        ref_direction,
    })
}

fn vec_norm(v: [f64; 3]) -> f64 {
    (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()
}

fn vec_normalize(v: [f64; 3]) -> Option<[f64; 3]> {
    let n = vec_norm(v);
    if !n.is_finite() || n <= MIN_DIRECTION_NORM {
        return None;
    }
    Some([v[0] / n, v[1] / n, v[2] / n])
}

fn vec_dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn vec_cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// Builds an orthonormal right-handed basis `(x, y, z)` and position in mm.
fn axis_placement_frame(
    placement: ParsedAxisPlacement,
    length_scale_to_mm: f64,
) -> Result<([[f64; 3]; 3], [f64; 3]), AxisPlacementError> {
    let z = vec_normalize(placement.axis)
        .ok_or_else(|| AxisPlacementError::new("Axis", "zero or degenerate vector"))?;
    let raw_x = match placement.ref_direction {
        Some(dir) => vec_normalize(dir)
            .ok_or_else(|| AxisPlacementError::new("RefDirection", "zero or degenerate vector"))?,
        None => cadmpeg_ir::scalar::UnitVector3::normalized(z.into())
            .map(|unit| {
                *cadmpeg_ir::scalar::reference::ReferenceRule::STEP_STPX
                    .direction(unit)
                    .as_raw()
            })
            .map(|v| [v.x, v.y, v.z])
            .ok_or_else(|| AxisPlacementError::new("Axis", "zero or degenerate vector"))?,
    };
    let proj = vec_dot(raw_x, z);
    let ortho_x = [
        raw_x[0] - proj * z[0],
        raw_x[1] - proj * z[1],
        raw_x[2] - proj * z[2],
    ];
    let x = vec_normalize(ortho_x).ok_or_else(|| {
        let field = if placement.ref_direction.is_some() {
            "RefDirection"
        } else {
            "Axis"
        };
        AxisPlacementError::new(field, "vector is parallel to Axis")
    })?;
    let y = vec_normalize(vec_cross(z, x))
        .ok_or_else(|| AxisPlacementError::new("Axis", "failed to construct orthonormal frame"))?;
    let t = [
        placement.position[0] * length_scale_to_mm,
        placement.position[1] * length_scale_to_mm,
        placement.position[2] * length_scale_to_mm,
    ];
    if !t[0].is_finite() || !t[1].is_finite() || !t[2].is_finite() {
        return Err(AxisPlacementError::new(
            "Position",
            "scaled position is non-finite",
        ));
    }
    // Columns of the rotation matrix are (x, y, z), stored row-major.
    let rot = [[x[0], y[0], z[0]], [x[1], y[1], z[1]], [x[2], y[2], z[2]]];
    Ok((rot, t))
}

/// Computes `target * inverse(origin)` for two rigid `AxisPlacement` frames.
pub(super) fn placement_pair_transform(
    origin: ParsedAxisPlacement,
    target: ParsedAxisPlacement,
    length_scale_to_mm: f64,
) -> Result<Transform, (&'static str, AxisPlacementError)> {
    let (r_o, t_o) = axis_placement_frame(origin, length_scale_to_mm).map_err(|e| ("origin", e))?;
    let (r_t, t_t) = axis_placement_frame(target, length_scale_to_mm).map_err(|e| ("target", e))?;
    // inverse(origin) = (R_o^T, -R_o^T * t_o)
    let mut r_o_inv_t = [0.0; 3];
    for (col, out) in r_o_inv_t.iter_mut().enumerate() {
        *out = -(r_o[0][col] * t_o[0] + r_o[1][col] * t_o[1] + r_o[2][col] * t_o[2]);
    }
    let m_target = Transform::affine([
        [r_t[0][0], r_t[0][1], r_t[0][2], t_t[0]],
        [r_t[1][0], r_t[1][1], r_t[1][2], t_t[1]],
        [r_t[2][0], r_t[2][1], r_t[2][2], t_t[2]],
    ])
    .ok_or_else(|| {
        (
            "target",
            AxisPlacementError::new("Position", "non-finite target placement matrix"),
        )
    })?;
    let m_origin_inv = Transform::affine([
        [r_o[0][0], r_o[1][0], r_o[2][0], r_o_inv_t[0]],
        [r_o[0][1], r_o[1][1], r_o[2][1], r_o_inv_t[1]],
        [r_o[0][2], r_o[1][2], r_o[2][2], r_o_inv_t[2]],
    ])
    .ok_or_else(|| {
        (
            "origin",
            AxisPlacementError::new("Position", "non-finite origin placement matrix"),
        )
    })?;
    m_target.compose(m_origin_inv).map_err(|_| {
        (
            "placement",
            AxisPlacementError::new("AxisPlacement", "failed to compose rigid placement frames"),
        )
    })
}

/// Parsed length or angle unit from a `Unit` element.
#[derive(Debug, Clone, Copy)]
pub(super) enum ParsedUnit {
    Length {
        symbol: UnitSymbol,
        scale_to_mm: f64,
    },
    Angle(UnitSymbol),
}

pub(super) fn parse_unit(node: Node<'_, '_>) -> Option<ParsedUnit> {
    let quantity = child(node, "Quantity")
        .and_then(read_class_select)
        .map(|s| s.to_ascii_lowercase());
    let name = child(node, "Name")
        .and_then(read_class_select)
        .map(|s| s.to_ascii_lowercase())?;
    let prefix = child(node, "Prefix")
        .and_then(read_class_select)
        .map(|s| s.to_ascii_lowercase());

    match quantity.as_deref() {
        Some("plane angle" | "angle") => {
            return match name.as_str() {
                "radian" => Some(ParsedUnit::Angle(UnitSymbol::Rad)),
                "degree" => Some(ParsedUnit::Angle(UnitSymbol::Deg)),
                _ => None,
            };
        }
        Some(q) if q != "length" => return None,
        _ => {}
    }

    match (prefix.as_deref(), name.as_str()) {
        (Some("nano"), "metre" | "meter") | (None, "nanometre" | "nanometer") => {
            Some(ParsedUnit::Length {
                symbol: UnitSymbol::Nm,
                scale_to_mm: NANOMETRES_TO_MM,
            })
        }
        (Some("micro"), "metre" | "meter") | (None, "micrometre" | "micrometer") => {
            Some(ParsedUnit::Length {
                symbol: UnitSymbol::Um,
                scale_to_mm: 1e-3,
            })
        }
        (Some("milli"), "metre" | "meter") | (None, "millimetre" | "millimeter") => {
            Some(ParsedUnit::Length {
                symbol: UnitSymbol::Mm,
                scale_to_mm: 1.0,
            })
        }
        (Some("centi"), "metre" | "meter") | (None, "centimetre" | "centimeter") => {
            Some(ParsedUnit::Length {
                symbol: UnitSymbol::Cm,
                scale_to_mm: 10.0,
            })
        }
        (Some("deci"), "metre" | "meter") | (None, "decimetre" | "decimeter") => {
            Some(ParsedUnit::Length {
                symbol: UnitSymbol::Mm,
                scale_to_mm: 100.0,
            })
        }
        (None, "metre" | "meter") => Some(ParsedUnit::Length {
            symbol: UnitSymbol::M,
            scale_to_mm: Magnification::MILLIMETERS_PER_METER.get(),
        }),
        (Some("kilo"), "metre" | "meter") | (None, "kilometre" | "kilometer") => {
            Some(ParsedUnit::Length {
                symbol: UnitSymbol::Km,
                scale_to_mm: UnitSymbol::Km.canonical().0,
            })
        }
        (None, "inch" | "inches") => Some(ParsedUnit::Length {
            symbol: UnitSymbol::In,
            scale_to_mm: UnitSymbol::In.canonical().0,
        }),
        (None, "foot" | "feet") => Some(ParsedUnit::Length {
            symbol: UnitSymbol::Ft,
            scale_to_mm: UnitSymbol::Ft.canonical().0,
        }),
        (None, "yard") => Some(ParsedUnit::Length {
            symbol: UnitSymbol::Yd,
            scale_to_mm: UnitSymbol::Yd.canonical().0,
        }),
        (None, "mile") => Some(ParsedUnit::Length {
            symbol: UnitSymbol::Mi,
            scale_to_mm: UnitSymbol::Mi.canonical().0,
        }),
        (None, "radian") => Some(ParsedUnit::Angle(UnitSymbol::Rad)),
        (None, "degree") => Some(ParsedUnit::Angle(UnitSymbol::Deg)),
        _ => None,
    }
}

pub(super) fn unit_system(length: UnitSymbol, angle: Option<UnitSymbol>) -> UnitSystem {
    UnitSystem {
        angle,
        ..UnitSystem::new(length)
    }
}
