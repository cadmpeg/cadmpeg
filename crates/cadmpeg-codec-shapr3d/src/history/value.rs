// SPDX-License-Identifier: Apache-2.0
//! Typed parameter values decoded from `Shapr3D` history literal nodes.
//!
//! Numeric lengths are stored in metres and angles in radians in the source
//! file; conversions to canonical CADIR units happen when emitting IR records.

use std::collections::BTreeMap;

use cadmpeg_ir::design::construction::FrameValue;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::{Angle, FiniteReal, Length};
use cadmpeg_ir::units::{FinitePoint3, FiniteVector3, UnitVector3};

/// Unit conversion from source metres to canonical CADIR millimetres.
pub(crate) const METRES_TO_MM: f64 = 1000.0;

/// Origin, normal, and in-plane reference direction frame in metres.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct RawFrame {
    pub(crate) origin: [f64; 3],
    pub(crate) normal: [f64; 3],
    pub(crate) u_dir: [f64; 3],
}

/// Typed literal value carried by a `HistoryTreeNodes` type-3 node.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum TypedValue {
    /// Unset / null value (JSON tag 6, `MessagePack` tag 0).
    Unset,
    /// Boolean flag (JSON tag 1, `MessagePack` tag 1).
    Bool(bool),
    /// Signed integer (JSON tag 4, `MessagePack` tag 2).
    Int(i64),
    /// Untyped floating-point value (JSON tag 3, `MessagePack` tag 3).
    ///
    /// JSON literals and pre-v62 `MessagePack` literals omit unit tags; callers
    /// interpret them as metres, radians, or dimensionless reals by parameter
    /// slot.
    RawFloat(f64),
    /// Dimensionless quantity (`MessagePack` tag 12, unit `(0, 0)`).
    Real(f64),
    /// Length quantity in metres (`MessagePack` tag 12, unit `(1, 1)`).
    Length(f64),
    /// Angle quantity in radians (`MessagePack` tag 12, unit `(2, 1)`).
    Angle(f64),
    /// 3D vector: position in metres or dimensionless direction vector depending
    /// on the enclosing map key (JSON tag 8, `MessagePack` tag 5).
    Vec3([f64; 3]),
    /// Frame value in metres (`MessagePack` tag 6).
    Frame(RawFrame),
    /// Persistent topology name identifier (`HistoryNames.NameID`).
    NameId(u64),
    /// Sketch identifier (`SketchControllers.SketchID`).
    SketchId(u64),
    /// Imported body identifier (`HistoryImportedBodies.ImportedBodyID`).
    ImportedBodyId(u64),
    /// Ordered list of typed values (JSON tag 0, `MessagePack` tag 9).
    List(Vec<TypedValue>),
    /// String-keyed map of typed values (JSON tag 10, `MessagePack` tag 4).
    Map(BTreeMap<String, TypedValue>),
}

impl TypedValue {
    /// Returns `true` when this value is `Unset`.
    pub(crate) const fn is_unset(&self) -> bool {
        matches!(self, Self::Unset)
    }

    /// Returns a boolean value.
    pub(crate) const fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(v) => Some(*v),
            _ => None,
        }
    }

    /// Returns an integer value.
    pub(crate) const fn as_int(&self) -> Option<i64> {
        match self {
            Self::Int(v) => Some(*v),
            _ => None,
        }
    }

    /// Returns a length in metres from a tagged length or untyped float.
    pub(crate) const fn as_length_m(&self) -> Option<f64> {
        match self {
            Self::Length(v) | Self::RawFloat(v) => Some(*v),
            _ => None,
        }
    }

    /// Returns an angle in radians from a tagged angle or untyped float.
    pub(crate) const fn as_angle_rad(&self) -> Option<f64> {
        match self {
            Self::Angle(v) | Self::RawFloat(v) => Some(*v),
            _ => None,
        }
    }

    /// Returns a dimensionless real from a tagged real or untyped float.
    pub(crate) fn as_real(&self) -> Option<f64> {
        match self {
            Self::Real(v) | Self::RawFloat(v) => Some(*v),
            Self::Int(v) => int_to_f64(*v),
            _ => None,
        }
    }

    /// Returns a 3D vector/position in metres.
    pub(crate) const fn as_vec3(&self) -> Option<[f64; 3]> {
        match self {
            Self::Vec3(v) => Some(*v),
            _ => None,
        }
    }

    /// Returns a `HistoryNames.NameID`.
    pub(crate) const fn as_name_id(&self) -> Option<u64> {
        match self {
            Self::NameId(id) => Some(*id),
            _ => None,
        }
    }

    /// Returns a `SketchID`.
    pub(crate) const fn as_sketch_id(&self) -> Option<u64> {
        match self {
            Self::SketchId(id) => Some(*id),
            _ => None,
        }
    }

    /// Returns an `ImportedBodyID`.
    pub(crate) const fn as_imported_body_id(&self) -> Option<u64> {
        match self {
            Self::ImportedBodyId(id) => Some(*id),
            _ => None,
        }
    }

    /// Returns a list slice.
    pub(crate) fn as_list(&self) -> Option<&[Self]> {
        match self {
            Self::List(items) => Some(items.as_slice()),
            _ => None,
        }
    }

    /// Returns a map reference.
    pub(crate) const fn as_map(&self) -> Option<&BTreeMap<String, Self>> {
        match self {
            Self::Map(map) => Some(map),
            _ => None,
        }
    }

    /// Returns all `NameID` entries from a list literal (in order).
    pub(crate) fn as_name_list(&self) -> Option<Vec<u64>> {
        let items = self.as_list()?;
        let mut out = Vec::with_capacity(items.len());
        for item in items {
            out.push(item.as_name_id()?);
        }
        Some(out)
    }

    /// Returns all `ImportedBodyID` entries from a list literal (in order).
    pub(crate) fn as_imported_body_list(&self) -> Option<Vec<u64>> {
        let items = self.as_list()?;
        let mut out = Vec::with_capacity(items.len());
        for item in items {
            out.push(item.as_imported_body_id()?);
        }
        Some(out)
    }

    /// Converts this value into a CADIR [`NativeOption`] for retention on
    /// native/unresolved operations. Maps flatten to key-sorted list entries.
    /// `Vec3` values stay raw because untyped 3-tuples carry either positions
    /// in metres or dimensionless unit direction vectors; typed callers convert
    /// positions via [`build_frame_value`].
    pub(crate) fn to_native_option(&self) -> Option<NativeOption> {
        match self {
            Self::Unset => None,
            Self::Bool(v) => Some(NativeOption::Bool(Dimension::Literal(*v))),
            Self::Int(v) => Some(NativeOption::Integer(Dimension::Literal(*v))),
            Self::RawFloat(v) | Self::Real(v) => {
                FiniteReal::new(*v).map(|r| NativeOption::Real(Dimension::Literal(r)))
            }
            Self::Length(v) => {
                Length::new(*v * METRES_TO_MM).map(|l| NativeOption::Length(Dimension::Literal(l)))
            }
            Self::Angle(v) => Angle::new(*v).map(|a| NativeOption::Angle(Dimension::Literal(a))),
            Self::Vec3(v) => FiniteVector3::new(Vector3 {
                x: v[0],
                y: v[1],
                z: v[2],
            })
            .map(NativeOption::Vector),
            Self::Frame(frame) => {
                build_frame_value(frame.origin, frame.normal, frame.u_dir).map(NativeOption::Frame)
            }
            Self::NameId(id) => Some(NativeOption::text(format!("name:{id}"))),
            Self::SketchId(id) => Some(NativeOption::text(format!("sketch:{id}"))),
            Self::ImportedBodyId(id) => Some(NativeOption::text(format!("import:{id}"))),
            Self::List(items) => {
                let mut out = Vec::with_capacity(items.len());
                for item in items {
                    if let Some(opt) = item.to_native_option() {
                        out.push(opt);
                    }
                }
                Some(NativeOption::List(out))
            }
            Self::Map(map) => {
                let mut out = Vec::with_capacity(map.len());
                for (key, value) in map {
                    let mut entry = vec![NativeOption::text(key.clone())];
                    if let Some(opt) = value.to_native_option() {
                        entry.push(opt);
                    }
                    out.push(NativeOption::List(entry));
                }
                Some(NativeOption::List(out))
            }
        }
    }
}

/// Build a right-handed orthonormal CADIR [`FrameValue`] from origin
/// (metres), normal (`z_axis`), and in-plane reference direction (`x` hint).
pub(crate) fn build_frame_value(
    origin_m: [f64; 3],
    normal: [f64; 3],
    x_hint: [f64; 3],
) -> Option<FrameValue> {
    let origin = FinitePoint3::new(Point3 {
        x: origin_m[0] * METRES_TO_MM,
        y: origin_m[1] * METRES_TO_MM,
        z: origin_m[2] * METRES_TO_MM,
    })?;
    let z_axis = UnitVector3::normalized(Vector3 {
        x: normal[0],
        y: normal[1],
        z: normal[2],
    })?;
    let x_axis = z_axis.perpendicular_direction(Vector3 {
        x: x_hint[0],
        y: x_hint[1],
        z: x_hint[2],
    })?;
    let z_vec: Vector3 = z_axis.into();
    let x_vec: Vector3 = x_axis.into();
    let y_axis = UnitVector3::normalized(z_vec.cross(x_vec))?;
    Some(FrameValue {
        origin,
        x_axis,
        y_axis,
        z_axis,
    })
}

/// Parse a history frame map (`center.position`, `axis.coordinates`,
/// `referenceDirection.coordinates`) into a right-handed [`FrameValue`] in
/// millimetres.
pub(crate) fn parse_frame_map(map: &BTreeMap<String, TypedValue>) -> Option<FrameValue> {
    let pos = map
        .get("center")
        .and_then(TypedValue::as_map)
        .and_then(|center| center.get("position"))
        .and_then(TypedValue::as_vec3)?;
    let axis = map
        .get("axis")
        .and_then(TypedValue::as_map)
        .and_then(|a| a.get("coordinates"))
        .and_then(TypedValue::as_vec3)?;
    let ref_dir = map
        .get("referenceDirection")
        .and_then(TypedValue::as_map)
        .and_then(|r| r.get("coordinates"))
        .and_then(TypedValue::as_vec3)?;

    build_frame_value(pos, axis, ref_dir)
}

/// Inserts a key-value pair into `options` using the `shapr3d:` namespace.
pub(crate) fn insert_native_option(options: &mut NativeOptions, key: &str, value: NativeOption) {
    let codec = cadmpeg_ir::design::names::CodecId::new(crate::dialect::registry_ids::FORMAT);
    if let Some(codec) = codec {
        if let Some(name) = CodecName::new(&codec, key) {
            options.insert(name, value);
        }
    }
}

/// Convert an integer to `f64` only when representable without lossy cast.
pub(crate) fn int_to_f64(value: i64) -> Option<f64> {
    const EXACT_LIMIT: i64 = 1_i64 << 53;
    if (-EXACT_LIMIT..=EXACT_LIMIT).contains(&value) {
        let hi = i32::try_from(value.div_euclid(1_i64 << 32)).ok()?;
        let lo = u32::try_from(value.rem_euclid(1_i64 << 32)).ok()?;
        Some(f64::from(hi) * 4_294_967_296.0 + f64::from(lo))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_length_and_angle_units_to_canonical_ir() {
        let length = TypedValue::Length(0.025).to_native_option().unwrap();
        assert!(matches!(
            length,
            NativeOption::Length(Dimension::Literal(l)) if (l.get() - 25.0).abs() < 1e-9
        ));
        let angle = TypedValue::Angle(std::f64::consts::FRAC_PI_2)
            .to_native_option()
            .unwrap();
        assert!(matches!(
            angle,
            NativeOption::Angle(Dimension::Literal(a))
                if (a.get() - std::f64::consts::FRAC_PI_2).abs() < 1e-12
        ));
        assert!(TypedValue::Unset.to_native_option().is_none());
    }

    #[test]
    fn builds_right_handed_frame_value_in_millimetres() {
        let frame = build_frame_value([0.01, -0.02, 0.03], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0])
            .expect("valid frame");
        let o = frame.origin.get();
        let x: Vector3 = frame.x_axis.into();
        let y: Vector3 = frame.y_axis.into();
        let z: Vector3 = frame.z_axis.into();
        assert!((o.x - 10.0).abs() < 1e-9);
        assert!((o.y + 20.0).abs() < 1e-9);
        assert!((o.z - 30.0).abs() < 1e-9);
        assert!((x.x - 1.0).abs() < 1e-12);
        assert!((y.y - 1.0).abs() < 1e-12);
        assert!((z.z - 1.0).abs() < 1e-12);
    }
}
