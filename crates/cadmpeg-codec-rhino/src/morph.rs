// SPDX-License-Identifier: Apache-2.0
//! Morph-control payload decoding.

use std::fmt;
use std::ops::Range;

use serde::{Deserialize, Serialize};

use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsSurface};
use cadmpeg_ir::scalar::NonNegativeReal;
use cadmpeg_ir::units::FiniteVector;

use crate::cage::Cage;
use crate::chunks::{checked_count_bytes, ArchiveVersion, BoundedReader};
use crate::curves::GeometryError;
use crate::mesh::MeshExpand;
use crate::settings::{interval, point, vector, xform, MillimeterScale, Xform};
use crate::wire::{anonymous_record, scaled_coordinate, uuid, Unscaled, Uuid};

// resource-cap: MAX_LOCALIZERS = 2
const MAX_LOCALIZERS: usize = 1 << 16;
// resource-cap: MAX_CAPTIVES = 2
const MAX_CAPTIVES: usize = 1 << 20;
pub(crate) const CLASS: Uuid = Uuid::from_canonical([
    0xd3, 0x79, 0xe6, 0xd8, 0x7c, 0x31, 0x44, 0x07, 0xa9, 0x13, 0xe3, 0xb7, 0x04, 0x0d, 0x03, 0x4a,
]);

#[derive(Debug, Clone)]
pub(crate) enum Control {
    Curve {
        start: NurbsCurve,
        end: NurbsCurve,
    },
    Surface {
        start: NurbsSurface,
        end: NurbsSurface,
    },
    Cage {
        start_transform: Xform,
        end: Cage,
    },
}

/// Localizer code as written by Rhino; the file may carry values outside the
/// documented table, which decode unchanged.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub(crate) struct LocalizerKind(pub(crate) i32);

impl LocalizerKind {
    const NONE: Self = Self(0);
    const SPHERE: Self = Self(1);
    const PLANE: Self = Self(2);
    const CYLINDER: Self = Self(3);
    const CURVE: Self = Self(4);
    const SURFACE: Self = Self(5);
    const DISTANCE: Self = Self(6);
}

impl fmt::Debug for LocalizerKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = match *self {
            Self::NONE => "None",
            Self::SPHERE => "Sphere",
            Self::PLANE => "Plane",
            Self::CYLINDER => "Cylinder",
            Self::CURVE => "Curve",
            Self::SURFACE => "Surface",
            Self::DISTANCE => "Distance",
            Self(code) => return write!(f, "LocalizerKind({code})"),
        };
        f.write_str(name)
    }
}

impl fmt::Display for LocalizerKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Localizer {
    pub(crate) kind: LocalizerKind,
    pub(crate) point: FiniteVector<3>,
    pub(crate) vector: FiniteVector<3>,
    pub(crate) interval: FiniteVector<2>,
    pub(crate) curve: Option<NurbsCurve>,
    pub(crate) surface: Option<NurbsSurface>,
}

#[derive(Debug, Clone)]
pub(crate) struct Morph {
    pub(crate) control: Control,
    pub(crate) captive_ids: Vec<Uuid>,
    pub(crate) localizers: Vec<Localizer>,
    /// `None` where the record version stores no settings.
    pub(crate) settings: Option<MorphSettings>,
}

#[derive(Debug, Clone)]
pub(crate) struct MorphSettings {
    pub(crate) tolerance: NonNegativeReal,
    pub(crate) quick_preview: bool,
    pub(crate) preserve_structure: bool,
}

fn count(
    reader: &mut BoundedReader<'_>,
    element_size: usize,
    cap: usize,
) -> Result<usize, GeometryError> {
    let offset = reader.position();
    let value = reader.i32()?;
    checked_count_bytes(value, element_size, reader.remaining(), cap, offset)?;
    usize::try_from(value)
        .map_err(|_| GeometryError::malformed(offset, "morph-control count overflows"))
}

fn captive_ids(
    data: &[u8],
    reader: &mut BoundedReader<'_>,
    archive: ArchiveVersion,
) -> Result<Vec<Uuid>, GeometryError> {
    versioned_child(
        data,
        reader,
        archive,
        "captive UUID list",
        "captive UUID-list",
        |ids| {
            let count = count(ids, 16, MAX_CAPTIVES)?;
            let mut values = Vec::new();
            for _ in 0..count {
                values.push(uuid(ids)?);
            }
            Ok(values)
        },
    )
}

fn scale_point(
    value: crate::settings::Point3,
    scale: MillimeterScale,
    offset: usize,
) -> Result<FiniteVector<3>, GeometryError> {
    let invalid = || GeometryError::malformed(offset, "scaled morph-control coordinate is invalid");
    let [x, y, z] = value
        .0
        .get()
        .map(|coordinate| scaled_coordinate(coordinate, scale));
    Ok(FiniteVector::from([
        x.map_err(|unscaled| unscaled.charge(invalid()))?,
        y.map_err(|unscaled| unscaled.charge(invalid()))?,
        z.map_err(|unscaled| unscaled.charge(invalid()))?,
    ]))
}

fn scale_interval(
    value: [f64; 2],
    scale: MillimeterScale,
    offset: usize,
) -> Result<FiniteVector<2>, GeometryError> {
    let start = scaled_coordinate(value[0], scale).map_err(|unscaled| {
        unscaled.charge(GeometryError::malformed(
            offset,
            "scaled localizer interval is invalid",
        ))
    })?;
    let end = scaled_coordinate(value[1], scale).map_err(|unscaled| {
        unscaled.charge(GeometryError::malformed(
            offset + 8,
            "scaled localizer interval is invalid",
        ))
    })?;
    Ok(FiniteVector::from([start, end]))
}

fn optional_localizer<T>(
    data: &[u8],
    reader: &mut BoundedReader<'_>,
    archive: ArchiveVersion,
    kind: &str,
    parse: impl FnOnce(&mut BoundedReader<'_>) -> Result<T, GeometryError>,
) -> Result<Option<T>, GeometryError> {
    versioned_child(
        data,
        reader,
        archive,
        &format!("localizer {kind}"),
        format_args!("localizer-{kind}"),
        |child| child.bool()?.then(|| parse(child)).transpose(),
    )
}

fn localizer(
    data: &[u8],
    reader: &mut BoundedReader<'_>,
    scale: MillimeterScale,
    archive: ArchiveVersion,
) -> Result<Localizer, GeometryError> {
    versioned_child(data, reader, archive, "localizer", "localizer", |value| {
        let kind = LocalizerKind(value.i32()?);
        let offset = value.position();
        let point = scale_point(point(value)?, scale, offset)?;
        let vector = vector(value)?.0;
        let offset = value.position();
        let interval = scale_interval(interval(value)?.0.get(), scale, offset)?;
        let curve = optional_localizer(data, value, archive, "curve", |child| {
            crate::surfaces::read_nurbs_curve(child, scale)
        })?;
        let surface = optional_localizer(data, value, archive, "surface", |child| {
            crate::surfaces::read_nurbs_surface(child, scale)
        })?;
        Ok(Localizer {
            kind,
            point,
            vector,
            interval,
            curve,
            surface,
        })
    })
}

fn control_child<T>(
    data: &[u8],
    reader: &mut BoundedReader<'_>,
    archive: ArchiveVersion,
    label: &str,
    read: impl FnOnce(&mut BoundedReader<'_>) -> Result<T, GeometryError>,
) -> Result<T, GeometryError> {
    versioned_child(data, reader, archive, label, label, read)
}

/// Reads one anonymous child of major version one and advances past it. A
/// version refusal calls the child `version_name`.
fn versioned_child<T>(
    data: &[u8],
    reader: &mut BoundedReader<'_>,
    archive: ArchiveVersion,
    family: &str,
    version_name: impl fmt::Display,
    read: impl FnOnce(&mut BoundedReader<'_>) -> Result<T, GeometryError>,
) -> Result<T, GeometryError> {
    let (mut child, next, major, minor) =
        anonymous_record(data, reader.position(), reader.end(), archive, family)?;
    if major != 1 || minor < 0 {
        return Err(GeometryError::UnsupportedVersion {
            offset: child.position() - 8,
            message: format!("unsupported {version_name} version {major}.{minor}"),
        });
    }
    let value = read(&mut child)?;
    child.skip_remaining()?;
    reader.skip(next - reader.position())?;
    Ok(value)
}

fn scaled_transform(
    reader: &mut BoundedReader<'_>,
    scale: MillimeterScale,
) -> Result<Xform, GeometryError> {
    xform(reader)?.to_millimetres(scale).ok_or_else(|| {
        Unscaled::Overflow.charge(GeometryError::malformed(
            reader.position() - 128,
            "scaled cage transform is invalid",
        ))
    })
}

fn cage_at(
    expand: MeshExpand<'_>,
    reader: &mut BoundedReader<'_>,
    scale: MillimeterScale,
    archive: ArchiveVersion,
) -> Result<Cage, GeometryError> {
    let (cage, next) =
        crate::cage::decode_at(expand, reader.position(), reader.end(), scale, archive)?;
    reader.skip(next - reader.position())?;
    Ok(cage)
}

pub(crate) fn decode(
    expand: MeshExpand<'_>,
    range: Range<usize>,
    scale: MillimeterScale,
    archive: ArchiveVersion,
) -> Result<Morph, GeometryError> {
    let data = expand.data();
    let (mut outer, _next, major, minor) =
        anonymous_record(data, range.start, range.end, archive, "morph control")?;
    if !matches!(major, 1 | 2) || minor < 0 {
        return Err(GeometryError::UnsupportedVersion {
            offset: range.start,
            message: format!("unsupported morph-control version {major}.{minor}"),
        });
    }
    if major == 1 {
        let end = cage_at(expand, &mut outer, scale, archive)?;
        let captive_ids = captive_ids(data, &mut outer, archive)?;
        let start_transform = scaled_transform(&mut outer, scale)?;
        outer.skip_remaining()?;
        return Ok(Morph {
            control: Control::Cage {
                start_transform,
                end,
            },
            captive_ids,
            localizers: Vec::new(),
            settings: None,
        });
    }

    let control = match outer.i32()? {
        1 => Control::Curve {
            start: control_child(data, &mut outer, archive, "morph start control", |reader| {
                crate::surfaces::read_nurbs_curve(reader, scale)
            })?,
            end: control_child(data, &mut outer, archive, "morph end control", |reader| {
                crate::surfaces::read_nurbs_curve(reader, scale)
            })?,
        },
        2 => Control::Surface {
            start: control_child(data, &mut outer, archive, "morph start control", |reader| {
                crate::surfaces::read_nurbs_surface(reader, scale)
            })?,
            end: control_child(data, &mut outer, archive, "morph end control", |reader| {
                crate::surfaces::read_nurbs_surface(reader, scale)
            })?,
        },
        3 => Control::Cage {
            start_transform: control_child(
                data,
                &mut outer,
                archive,
                "morph start control",
                |reader| scaled_transform(reader, scale),
            )?,
            end: control_child(data, &mut outer, archive, "morph end control", |reader| {
                cage_at(expand, reader, scale, archive)
            })?,
        },
        _ => {
            return Err(GeometryError::malformed(
                outer.position() - 4,
                "invalid morph-control variant",
            ))
        }
    };
    let captive_ids = captive_ids(data, &mut outer, archive)?;

    let localizers = localizers(data, &mut outer, scale, archive)?;
    let settings = if minor >= 1 {
        let raw_tolerance = outer.f64()?;
        let offset = outer.position() - 8;
        let invalid = || GeometryError::malformed(offset, "invalid morph tolerance");
        let tolerance = scaled_coordinate(raw_tolerance, scale)
            .map_err(|unscaled| unscaled.charge(invalid()))
            .and_then(|value| NonNegativeReal::from_finite(value).ok_or_else(invalid))?;
        Some(MorphSettings {
            tolerance,
            quick_preview: outer.bool()?,
            preserve_structure: outer.bool()?,
        })
    } else {
        None
    };
    outer.skip_remaining()?;
    Ok(Morph {
        control,
        captive_ids,
        localizers,
        settings,
    })
}

fn localizers(
    data: &[u8],
    outer: &mut BoundedReader<'_>,
    scale: MillimeterScale,
    archive: ArchiveVersion,
) -> Result<Vec<Localizer>, GeometryError> {
    versioned_child(
        data,
        outer,
        archive,
        "morph localizers",
        "morph-localizer-list",
        |list| {
            let localizer_count = count(list, 12, MAX_LOCALIZERS)?;
            let mut localizers = Vec::new();
            for _ in 0..localizer_count {
                localizers.push(localizer(data, list, scale, archive)?);
            }
            Ok(localizers)
        },
    )
}

#[cfg(test)]
mod tests {
    use super::{decode, localizer, Control, LocalizerKind};
    use crate::chunks::{ArchiveVersion, BoundedReader};
    use crate::curves::GeometryError;
    use crate::settings::MillimeterScale;
    use crate::test_support::test_dump::versioned_anonymous_chunk;
    use crate::test_support::test_dump::{
        object_record_with_payload, scan_with_objects, set_test_units,
    };
    use crate::test_support::{
        cage_payload, integer_option, length_option, native_feature, native_option, option_picks,
        option_points, text_option,
    };
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::options::NativeOption;

    /// The document holding one morph object, decoded.
    fn decode_object(payload: &[u8]) -> cadmpeg_ir::codec::DecodeResult {
        let mut scan = scan_with_objects(&[object_record_with_payload(
            ArchiveVersion::V5,
            0x20_0000,
            super::CLASS.to_wire(),
            payload,
        )]);
        set_test_units(&mut scan, 10.0);
        crate::decode::decode_for_test(&scan)
    }

    fn curve(end: f64) -> Vec<u8> {
        let mut bytes = vec![0x11];
        for value in [3_i32, 0, 2, 2, 0, 0] {
            bytes.extend(value.to_le_bytes());
        }
        bytes.extend([0; 48]);
        bytes.extend(2_i32.to_le_bytes());
        bytes.extend(0.0_f64.to_le_bytes());
        bytes.extend(1.0_f64.to_le_bytes());
        bytes.extend(2_i32.to_le_bytes());
        for value in [0.0_f64, 0.0, 0.0, end, 0.0, 0.0] {
            bytes.extend(value.to_le_bytes());
        }
        bytes.push(0);
        bytes
    }

    /// A cage morph of the version `2.minor`, with the captives `captives`.
    fn cage_morph(minor: i32, captives: &[[u8; 16]]) -> Vec<u8> {
        let mut transform = Vec::new();
        for value in [
            1.0_f64, 0.0, 0.0, 2.0, 0.0, 1.0, 0.0, 3.0, 0.0, 0.0, 1.0, 4.0, 0.0, 0.0, 0.0, 1.0,
        ] {
            transform.extend(value.to_le_bytes());
        }
        let mut captive_body = i32::try_from(captives.len())
            .expect("fixture count")
            .to_le_bytes()
            .to_vec();
        captive_body.extend(captives.concat());
        let mut content = 3_i32.to_le_bytes().to_vec();
        content.extend(versioned_anonymous_chunk(
            ArchiveVersion::V5,
            1,
            0,
            &transform,
        ));
        content.extend(versioned_anonymous_chunk(
            ArchiveVersion::V5,
            1,
            0,
            &cage_payload(),
        ));
        content.extend(versioned_anonymous_chunk(
            ArchiveVersion::V5,
            1,
            0,
            &captive_body,
        ));
        content.extend(versioned_anonymous_chunk(
            ArchiveVersion::V5,
            1,
            0,
            &0_i32.to_le_bytes(),
        ));
        if minor >= 1 {
            content.extend(0.01_f64.to_le_bytes());
            content.extend([1, 0]);
        }
        versioned_anonymous_chunk(ArchiveVersion::V5, 2, minor, &content)
    }

    #[test]
    fn a_cage_morph_states_each_field_under_its_key() {
        let captive = [0x44; 16];
        let result = decode_object(&cage_morph(1, &[[0; 16], captive]));
        let feature = native_feature(result.ir(), "morph_control");
        assert_eq!(feature.unstated, None);
        assert_eq!(
            native_option(feature, "variant"),
            Some(&text_option("cage"))
        );
        assert_eq!(
            native_option(feature, "quick_preview"),
            Some(&NativeOption::Bool(Dimension::Literal(true)))
        );
        assert_eq!(
            native_option(feature, "preserve_structure"),
            Some(&NativeOption::Bool(Dimension::Literal(false)))
        );
        assert_eq!(
            native_option(feature, "tolerance"),
            Some(&length_option(0.1))
        );
        let Some(NativeOption::Frame(frame)) = native_option(feature, "start_transform") else {
            panic!("a rigid start transform is a frame");
        };
        assert_eq!(
            frame.origin.get(),
            cadmpeg_ir::math::Point3::new(20.0, 30.0, 40.0)
        );
        assert_eq!(
            option_points(native_option(feature, "end.control_points"))[7],
            [70.0, 0.0, 0.0]
        );
        assert_eq!(
            native_option(feature, "localizer.count"),
            Some(&integer_option(0))
        );
        assert_eq!(
            option_picks(native_option(feature, "captives")),
            [crate::wire::Uuid::from_wire(captive).to_string()]
        );
    }

    fn surface_payload(x: f64) -> Vec<u8> {
        let mut bytes = vec![0x10];
        for value in [3_i32, 1, 2, 2, 2, 2, 0, 0] {
            bytes.extend(value.to_le_bytes());
        }
        bytes.extend([0; 48]);
        for knots in [[5.0_f64, 6.0], [7.0, 9.0]] {
            bytes.extend(2_i32.to_le_bytes());
            bytes.extend(knots.into_iter().flat_map(f64::to_le_bytes));
        }
        bytes.extend(4_i32.to_le_bytes());
        for pole in [
            [0.0, 0.0, 0.0, 1.0],
            [0.0, 1.0, 0.0, 1.0],
            [x, 0.0, 0.0, 1.0],
            [2.0 * x, 2.0, 0.0, 2.0],
        ] {
            bytes.extend(pole.into_iter().flat_map(f64::to_le_bytes));
        }
        bytes
    }

    /// A morph of the variant `code` between two children, with one localizer
    /// that stores a curve and a surface.
    fn variant_morph(code: i32, start: &[u8], end: &[u8]) -> Vec<u8> {
        let optional = |payload: &[u8]| {
            versioned_anonymous_chunk(ArchiveVersion::V5, 1, 0, &[&[1], payload].concat())
        };
        let mut localizer = 6_i32.to_le_bytes().to_vec();
        for value in [1.0_f64, 2.0, 3.0, 0.0, 0.0, 1.0, 4.0, 5.0] {
            localizer.extend(value.to_le_bytes());
        }
        localizer.extend(optional(&curve(3.0)));
        localizer.extend(optional(&surface_payload(4.0)));
        let mut localizers = 1_i32.to_le_bytes().to_vec();
        localizers.extend(versioned_anonymous_chunk(
            ArchiveVersion::V5,
            1,
            0,
            &localizer,
        ));
        let mut content = code.to_le_bytes().to_vec();
        content.extend(versioned_anonymous_chunk(ArchiveVersion::V5, 1, 0, start));
        content.extend(versioned_anonymous_chunk(ArchiveVersion::V5, 1, 0, end));
        content.extend(versioned_anonymous_chunk(
            ArchiveVersion::V5,
            1,
            0,
            &0_i32.to_le_bytes(),
        ));
        content.extend(versioned_anonymous_chunk(
            ArchiveVersion::V5,
            1,
            0,
            &localizers,
        ));
        versioned_anonymous_chunk(ArchiveVersion::V5, 2, 0, &content)
    }

    #[test]
    fn a_morph_states_the_carriers_of_its_variant_and_of_its_localizers() {
        use crate::test_support::real_option;
        use cadmpeg_ir::math::{Point3, Vector3};
        use cadmpeg_ir::units::{FinitePoint3, FiniteVector3};
        let list = |values: Vec<NativeOption>| NativeOption::List(values);
        let reals = |values: [f64; 2]| list(values.map(real_option).to_vec());
        let point = |x: f64, y: f64, z: f64| {
            NativeOption::Point(FinitePoint3::new(Point3::new(x, y, z)).expect("finite"))
        };
        let boolean = |value| NativeOption::Bool(Dimension::Literal(value));
        let curve_keys = |prefix: &str, end: f64| {
            [
                ("form", text_option("nurbs")),
                ("degree", integer_option(1)),
                ("knots", reals([0.0, 1.0])),
                ("periodic", boolean(false)),
                (
                    "control_points",
                    list(vec![point(0.0, 0.0, 0.0), point(end, 0.0, 0.0)]),
                ),
            ]
            .map(|(key, value)| (format!("{prefix}.{key}"), value))
            .to_vec()
        };
        let surface_keys = |prefix: &str, x: f64| {
            let pole = |point, weight| list(vec![point, real_option(weight)]);
            [
                ("form", text_option("nurbs")),
                ("u_degree", integer_option(1)),
                ("u_knots", reals([5.0, 6.0])),
                ("u_periodic", boolean(false)),
                ("v_degree", integer_option(1)),
                ("v_knots", reals([7.0, 9.0])),
                ("v_periodic", boolean(false)),
                (
                    "weighted_control_points",
                    list(vec![
                        list(vec![
                            pole(point(0.0, 0.0, 0.0), 1.0),
                            pole(point(0.0, 10.0, 0.0), 1.0),
                        ]),
                        list(vec![
                            pole(point(x, 0.0, 0.0), 1.0),
                            pole(point(x, 10.0, 0.0), 2.0),
                        ]),
                    ]),
                ),
            ]
            .map(|(key, value)| (format!("{prefix}.{key}"), value))
            .to_vec()
        };
        for (variant, payload, carriers) in [
            (
                "curve",
                variant_morph(1, &curve(1.0), &curve(2.0)),
                [curve_keys("start", 10.0), curve_keys("end", 20.0)].concat(),
            ),
            (
                "surface",
                variant_morph(2, &surface_payload(1.0), &surface_payload(2.0)),
                [surface_keys("start", 10.0), surface_keys("end", 20.0)].concat(),
            ),
        ] {
            let result = decode_object(&payload);
            let feature = native_feature(result.ir(), "morph_control");
            let localizer = [
                ("variant", text_option(variant)),
                ("localizer.count", integer_option(1)),
                ("localizer.0.type", integer_option(6)),
                ("localizer.0.point", point(10.0, 20.0, 30.0)),
                (
                    "localizer.0.vector",
                    NativeOption::Vector(
                        FiniteVector3::new(Vector3::new(0.0, 0.0, 1.0)).expect("finite"),
                    ),
                ),
                ("localizer.0.interval.start", length_option(40.0)),
                ("localizer.0.interval.end", length_option(50.0)),
            ]
            .map(|(key, value)| (key.to_owned(), value))
            .to_vec();
            let expected = [
                localizer,
                carriers,
                curve_keys("localizer.0.curve", 30.0),
                surface_keys("localizer.0.surface", 40.0),
            ]
            .concat()
            .into_iter()
            .map(|(key, value)| (format!("rhino:{key}"), value))
            .collect::<std::collections::BTreeMap<_, _>>();
            let cadmpeg_ir::design::feature::FeatureOperation::Native { native_options, .. } =
                &feature.definition.operation
            else {
                panic!("a native operation");
            };
            let stated = native_options
                .iter()
                .map(|(key, value)| (key.as_str().to_owned(), value.clone()))
                .collect::<std::collections::BTreeMap<_, _>>();
            assert_eq!(stated, expected, "{variant}");
        }
    }

    #[test]
    fn a_morph_of_minor_zero_states_no_setting() {
        let result = decode_object(&cage_morph(0, &[[0; 16]]));
        let feature = native_feature(result.ir(), "morph_control");
        for key in [
            "tolerance",
            "quick_preview",
            "preserve_structure",
            "captives",
        ] {
            assert_eq!(native_option(feature, key), None, "{key}");
        }
    }

    #[test]
    fn decodes_cage_morph_future_minor_and_unit_scaling() {
        let mut transform = Vec::new();
        for value in [
            1.0_f64, 0.0, 0.0, 2.0, 0.0, 1.0, 0.0, 3.0, 0.0, 0.0, 1.0, 4.0, 0.0, 0.0, 0.0, 1.0,
        ] {
            transform.extend(value.to_le_bytes());
        }
        let start = versioned_anonymous_chunk(ArchiveVersion::V5, 1, 0, &transform);
        let end = versioned_anonymous_chunk(ArchiveVersion::V5, 1, 0, &cage_payload());
        let mut captives = 1_i32.to_le_bytes().to_vec();
        captives.extend([0; 16]);
        let captives = versioned_anonymous_chunk(ArchiveVersion::V5, 1, 0, &captives);
        let localizers = versioned_anonymous_chunk(ArchiveVersion::V5, 1, 0, &0_i32.to_le_bytes());
        let mut content = 3_i32.to_le_bytes().to_vec();
        content.extend(start);
        content.extend(end);
        content.extend(captives);
        content.extend(localizers);
        content.extend(0.01_f64.to_le_bytes());
        content.extend([1, 0]);
        content.extend(0x1234_5678_i32.to_le_bytes());
        let bytes = versioned_anonymous_chunk(ArchiveVersion::V5, 2, 2, &content);

        let morph = crate::decode::with_expand_bytes(&bytes, |expand| {
            decode(
                expand,
                0..bytes.len(),
                crate::test_support::millimeter_scale(10.0),
                ArchiveVersion::V8,
            )
        })
        .expect("required invariant");
        assert_eq!(morph.captive_ids.len(), 1);
        let settings = morph.settings.as_ref().expect("minor 2 stores settings");
        assert_eq!(settings.tolerance.get(), 0.1);
        assert!(settings.quick_preview);
        assert!(!settings.preserve_structure);
        let Control::Cage {
            start_transform,
            end,
        } = &morph.control
        else {
            panic!("expected cage morph");
        };
        assert_eq!(start_transform.0[3], 20.0);
        assert_eq!(start_transform.0[7], 30.0);
        assert_eq!(start_transform.0[11], 40.0);
        assert_eq!(end.control_points[7][0].get(), 70.0);
    }

    #[test]
    fn rejects_unknown_morph_control_major() {
        let bytes = versioned_anonymous_chunk(ArchiveVersion::V5, 3, 0, &[]);
        let result = crate::decode::with_expand_bytes(&bytes, |expand| {
            decode(
                expand,
                0..bytes.len(),
                MillimeterScale::IDENTITY,
                ArchiveVersion::V8,
            )
        });
        assert!(matches!(
            result,
            Err(GeometryError::UnsupportedVersion { .. })
        ));
    }

    #[test]
    fn decodes_curve_morph_and_distance_localizer() {
        let start = versioned_anonymous_chunk(ArchiveVersion::V5, 1, 0, &curve(1.0));
        let end = versioned_anonymous_chunk(ArchiveVersion::V5, 1, 0, &curve(2.0));
        let captives = versioned_anonymous_chunk(ArchiveVersion::V5, 1, 0, &0_i32.to_le_bytes());
        let mut localizer = 6_i32.to_le_bytes().to_vec();
        for value in [1.0_f64, 2.0, 3.0, 0.0, 0.0, 1.0, 4.0, 5.0] {
            localizer.extend(value.to_le_bytes());
        }
        localizer.extend(versioned_anonymous_chunk(ArchiveVersion::V5, 1, 0, &[0]));
        localizer.extend(versioned_anonymous_chunk(ArchiveVersion::V5, 1, 0, &[0]));
        let localizer = versioned_anonymous_chunk(ArchiveVersion::V5, 1, 0, &localizer);
        let mut localizers = 1_i32.to_le_bytes().to_vec();
        localizers.extend(localizer);
        let localizers = versioned_anonymous_chunk(ArchiveVersion::V5, 1, 0, &localizers);
        let mut content = 1_i32.to_le_bytes().to_vec();
        content.extend(start);
        content.extend(end);
        content.extend(captives);
        content.extend(localizers);
        content.extend(0.0_f64.to_le_bytes());
        content.extend([0, 1]);
        let bytes = versioned_anonymous_chunk(ArchiveVersion::V5, 2, 1, &content);

        let morph = crate::decode::with_expand_bytes(&bytes, |expand| {
            decode(
                expand,
                0..bytes.len(),
                crate::test_support::millimeter_scale(10.0),
                ArchiveVersion::V8,
            )
        })
        .expect("required invariant");
        let Control::Curve { start, end } = &morph.control else {
            panic!("expected curve morph");
        };
        assert_eq!(start.control_points()[1].x, 10.0);
        assert_eq!(end.control_points()[1].x, 20.0);
        assert_eq!(morph.localizers[0].point.get(), [10.0, 20.0, 30.0]);
        assert_eq!(morph.localizers[0].vector.get(), [0.0, 0.0, 1.0]);
        assert_eq!(morph.localizers[0].interval.get(), [40.0, 50.0]);
        assert!(morph
            .settings
            .is_some_and(|settings| settings.preserve_structure));
    }

    #[test]
    fn localizer_geometry_presence_is_independent_of_its_kind() {
        let mut surface = vec![0x10];
        for value in [3_i32, 0, 2, 2, 2, 2, 0, 0] {
            surface.extend(value.to_le_bytes());
        }
        surface.extend([0; 48]);
        for _ in 0..2 {
            surface.extend(2_i32.to_le_bytes());
            surface.extend(0.0_f64.to_le_bytes());
            surface.extend(1.0_f64.to_le_bytes());
        }
        surface.extend(4_i32.to_le_bytes());
        for point in [
            [0.0_f64, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [1.0, 0.0, 0.0],
            [1.0, 1.0, 0.0],
        ] {
            for value in point {
                surface.extend(value.to_le_bytes());
            }
        }
        let mut curve_payload = vec![1];
        curve_payload.extend(curve(2.0));
        let mut surface_payload = vec![1];
        surface_payload.extend(surface);
        for kind in [
            LocalizerKind::NONE,
            LocalizerKind::SPHERE,
            LocalizerKind::CURVE,
            LocalizerKind::SURFACE,
            LocalizerKind(99),
        ] {
            let mut payload = kind.0.to_le_bytes().to_vec();
            for value in [0.0_f64, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 1.0] {
                payload.extend(value.to_le_bytes());
            }
            payload.extend(versioned_anonymous_chunk(
                ArchiveVersion::V5,
                1,
                0,
                &curve_payload,
            ));
            payload.extend(versioned_anonymous_chunk(
                ArchiveVersion::V5,
                1,
                0,
                &surface_payload,
            ));
            let bytes = versioned_anonymous_chunk(ArchiveVersion::V5, 1, 0, &payload);
            let mut reader = BoundedReader::new(&bytes, 0, bytes.len()).expect("localizer bounds");
            let value = localizer(
                &bytes,
                &mut reader,
                MillimeterScale::IDENTITY,
                ArchiveVersion::V8,
            )
            .expect("localizer fields");
            assert_eq!(value.kind, kind);
            assert!(value.curve.is_some());
            assert!(value.surface.is_some());
            assert_eq!(reader.remaining(), 0);
        }
    }
}
