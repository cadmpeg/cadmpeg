// SPDX-License-Identifier: Apache-2.0
//! The native options of Rhino records: one named key for each stored value
//! (`docs/formats/rhino_3dm.md`, Native feature options).

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::construction::FrameValue;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::names::{CodecName, NativeName, NativeNameValue};
use cadmpeg_ir::design::options::{BlankText, NativeOption, NativeOptions};
use cadmpeg_ir::design::selection::{Anchor, Members, PickTarget, Picked, Picks, Selection};
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoleGrid, NurbsPoles3, NurbsSurface};
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::{Angle, FiniteReal, Length};
use cadmpeg_ir::units::{FinitePoint3, FiniteVector3, RightHandedUnitCoordinateFrame};

use crate::curves::DecodedCurve;
use crate::settings::{MillimeterScale, Xform};
use crate::surfaces::{DecodedSurface, TypedSurface};
use crate::wire::{scaled_point, Uuid};

/// `ON_UNSET_VALUE`. Its negation, `ON_UNSET_POSITIVE_VALUE`, is also unset.
const UNSET_MAGNITUDE: f64 = 1.234_321_012_343_21e308;

pub(crate) fn is_unset(value: f64) -> bool {
    value.abs() == UNSET_MAGNITUDE
}

/// The space the coordinates of a curve lie in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Space {
    /// Model space: a position is a `Point`, a radius a `Length`.
    Model,
    /// The parameter space of a surface: a position is a list of `u` and
    /// `v`, a radius a `Real`.
    Parameter,
}

/// The options of one feature under construction.
pub(crate) struct Options<'c, 'd> {
    pub(super) ctx: &'c DecodeContext<'d>,
    map: NativeOptions,
}

impl<'c, 'd> Options<'c, 'd> {
    pub(crate) fn new(ctx: &'c DecodeContext<'d>) -> Self {
        Self {
            ctx,
            map: NativeOptions::default(),
        }
    }

    pub(crate) fn into_map(self) -> NativeOptions {
        self.map
    }

    pub(crate) fn set(&mut self, key: &str, value: NativeOption) -> Result<(), CodecError> {
        self.ctx.charge_entities(
            cadmpeg_core::decode::u64_from_index(value_count(&value)),
            "project Rhino v11 native option",
        )?;
        self.map.insert(codec_name(key)?, value);
        Ok(())
    }

    pub(crate) fn bool(&mut self, key: &str, value: bool) -> Result<(), CodecError> {
        self.set(key, boolean(value))
    }

    pub(crate) fn integer(&mut self, key: &str, value: i32) -> Result<(), CodecError> {
        self.set(key, integer(i64::from(value)))
    }

    pub(super) fn count(&mut self, key: &str, value: usize) -> Result<(), CodecError> {
        self.set(key, index(value)?)
    }

    pub(crate) fn text(&mut self, key: &str, value: &str) -> Result<(), CodecError> {
        self.set(key, text_or_blank(value.to_owned()))
    }

    pub(crate) fn length(&mut self, key: &str, value: FiniteReal) -> Result<(), CodecError> {
        self.set(key, length(value))
    }

    pub(super) fn angle(&mut self, key: &str, value: FiniteReal) -> Result<(), CodecError> {
        self.set(
            key,
            NativeOption::Angle(Dimension::Literal(Angle::from_assigned_real(value))),
        )
    }

    /// A real. An unset value states no key.
    pub(crate) fn scalar(&mut self, key: &str, value: f64) -> Result<(), CodecError> {
        match scalar(value) {
            Some(option) => self.set(key, option),
            None => Ok(()),
        }
    }

    /// The bounds of an interval, `<key>.start` and `<key>.end`.
    pub(super) fn interval(&mut self, key: &str, value: [f64; 2]) -> Result<(), CodecError> {
        self.scalar(&format!("{key}.start"), value[0])?;
        self.scalar(&format!("{key}.end"), value[1])
    }

    /// The type and index of a component, `<key>component_type` and
    /// `<key>component_index`.
    pub(super) fn component(&mut self, prefix: &str, value: [i32; 2]) -> Result<(), CodecError> {
        self.integer(&format!("{prefix}.component_type"), value[0])?;
        self.integer(&format!("{prefix}.component_index"), value[1])
    }

    /// A position in file units, in millimetres. An unset position states no
    /// key; a position with no millimetre value states `<key>.file_units`.
    pub(super) fn point(
        &mut self,
        key: &str,
        value: [f64; 3],
        scale: Option<MillimeterScale>,
    ) -> Result<(), CodecError> {
        if value.into_iter().any(is_unset) {
            return Ok(());
        }
        match millimetres(value, scale) {
            Some(point) => self.set(key, NativeOption::Point(point)),
            None => self.set(&format!("{key}.file_units"), reals(value)),
        }
    }

    /// Positions in file units, in millimetres and in stored order. An unset
    /// position is an empty list; an array with a position that has no
    /// millimetre value states `<key>.file_units`.
    pub(super) fn points(
        &mut self,
        key: &str,
        values: &[[f64; 3]],
        scale: Option<MillimeterScale>,
    ) -> Result<(), CodecError> {
        self.lengths(
            key,
            values,
            |value| millimetres(value, scale).map(NativeOption::Point),
            reals,
        )
    }

    /// A row-major transform of positions in file units, as a transform of
    /// positions in millimetres, under the keys [`Self::point`] states.
    pub(super) fn transform(
        &mut self,
        key: &str,
        value: &Xform,
        scale: Option<MillimeterScale>,
    ) -> Result<(), CodecError> {
        let entries = value.0.get();
        if entries.into_iter().any(is_unset) {
            return Ok(());
        }
        match scale.and_then(|scale| value.to_millimetres(scale)) {
            Some(value) => self.set(key, transform_option(&value)),
            None => self.set(&format!("{key}.file_units"), reals(entries)),
        }
    }

    /// Transforms in stored order, under the keys [`Self::points`] states.
    pub(super) fn transforms(
        &mut self,
        key: &str,
        values: &[Xform],
        scale: Option<MillimeterScale>,
    ) -> Result<(), CodecError> {
        let entries = values.iter().map(|value| value.0.get()).collect::<Vec<_>>();
        self.lengths(
            key,
            &entries,
            |value| {
                let value = Xform(cadmpeg_ir::units::FiniteVector::new(value)?);
                Some(transform_option(&value.to_millimetres(scale?)?))
            },
            reals,
        )
    }

    fn lengths<const N: usize>(
        &mut self,
        key: &str,
        values: &[[f64; N]],
        millimetres: impl Fn([f64; N]) -> Option<NativeOption>,
        file_units: impl Fn([f64; N]) -> NativeOption,
    ) -> Result<(), CodecError> {
        let list = |element: &dyn Fn([f64; N]) -> Option<NativeOption>| {
            values
                .iter()
                .map(|value| {
                    if value.iter().copied().any(is_unset) {
                        Some(unset())
                    } else {
                        element(*value)
                    }
                })
                .collect::<Option<Vec<_>>>()
        };
        match list(&millimetres) {
            Some(stated) => self.set(key, NativeOption::List(stated)),
            None => {
                let stored = list(&|value| Some(file_units(value))).unwrap_or_default();
                self.set(&format!("{key}.file_units"), NativeOption::List(stored))
            }
        }
    }

    /// A pick of one entity of this document by its identity key.
    pub(super) fn carrier(&mut self, key: &str, carrier: &str) -> Result<(), CodecError> {
        let picks =
            Members::new(vec![pick(carrier.to_owned(), None)?]).map_err(CodecError::malformed)?;
        self.set(
            key,
            NativeOption::Selection(Selection {
                at: Anchor::Current,
                picks: Picks::Named(picks),
                native: None,
            }),
        )
    }

    /// A curve, under `<prefix>.form` and the keys of its form.
    pub(super) fn curve(
        &mut self,
        prefix: &str,
        curve: &DecodedCurve,
        space: Space,
    ) -> Result<(), CodecError> {
        match curve {
            DecodedCurve::Leaf { geometry, .. } => match geometry {
                CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)) => {
                    self.nurbs_curve(prefix, nurbs, space)
                }
                CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)) => {
                    self.text(&format!("{prefix}.form"), "circle")?;
                    self.set(
                        &format!("{prefix}.center"),
                        position(circle.center(), space),
                    )?;
                    self.direction(&format!("{prefix}.axis"), circle.frame().axis().as_raw())?;
                    self.direction(
                        &format!("{prefix}.reference"),
                        circle.frame().reference().as_raw(),
                    )?;
                    let radius = Length::from(circle.radius()).magnitude();
                    self.set(
                        &format!("{prefix}.radius"),
                        match space {
                            Space::Model => length(radius),
                            Space::Parameter => real(radius),
                        },
                    )
                }
                _ => Err(CodecError::malformed(
                    "a Rhino curve leaf is neither a NURBS curve nor a circle",
                )),
            },
            DecodedCurve::Compound {
                children,
                end_parameter,
                ..
            } => {
                let _nested = self.ctx.enter_nested("Rhino v11 curve option tree")?;
                self.text(&format!("{prefix}.form"), "compound")?;
                self.count(&format!("{prefix}.piece.count"), children.len())?;
                self.scalar(&format!("{prefix}.end_parameter"), end_parameter.get())?;
                for (index, (start, child)) in children.iter().enumerate() {
                    let piece = format!("{prefix}.piece.{index}");
                    self.scalar(&format!("{piece}.start_parameter"), start.get())?;
                    self.curve(&piece, child, space)?;
                }
                Ok(())
            }
        }
    }

    pub(super) fn nurbs_curve(
        &mut self,
        prefix: &str,
        curve: &NurbsCurve,
        space: Space,
    ) -> Result<(), CodecError> {
        let (degree, knots, poles, periodic) = curve.clone().into_parts();
        self.text(&format!("{prefix}.form"), "nurbs")?;
        self.set(&format!("{prefix}.degree"), integer(i64::from(degree)))?;
        self.set(&format!("{prefix}.knots"), stored_knots(knots.as_slice()))?;
        self.bool(&format!("{prefix}.periodic"), periodic)?;
        match poles {
            NurbsPoles3::Polynomial { points } => self.set(
                &format!("{prefix}.control_points"),
                NativeOption::List(
                    points
                        .into_iter()
                        .map(|point| position(point, space))
                        .collect(),
                ),
            ),
            NurbsPoles3::Rational { points } => self.set(
                &format!("{prefix}.weighted_control_points"),
                NativeOption::List(
                    points
                        .into_iter()
                        .map(|pole| weighted(position(pole.point, space), pole.weight.into()))
                        .collect(),
                ),
            ),
        }
    }

    /// A surface, under `<prefix>.form` and the keys of its form, of a document
    /// whose unit is `scale`.
    pub(super) fn surface(
        &mut self,
        prefix: &str,
        surface: &DecodedSurface,
        scale: MillimeterScale,
    ) -> Result<(), CodecError> {
        match surface {
            DecodedSurface::Typed {
                geometry:
                    TypedSurface::Plane {
                        plane,
                        parameterization,
                    },
                ..
            } => {
                self.text(&format!("{prefix}.form"), "plane")?;
                self.set(
                    &format!("{prefix}.origin"),
                    NativeOption::Point(plane.origin()),
                )?;
                self.direction(&format!("{prefix}.normal"), plane.frame().axis().as_raw())?;
                self.direction(
                    &format!("{prefix}.reference"),
                    plane.frame().reference().as_raw(),
                )?;
                for (axis, domain, extents) in parameterization.axes() {
                    self.interval(&format!("{prefix}.{axis}_domain"), domain)?;
                    for (bound, stored) in ["start", "end"].into_iter().zip(extents) {
                        let key = format!("{prefix}.{axis}_extent.{bound}");
                        match FiniteReal::new(stored * scale.value()) {
                            Some(value) => self.length(&key, value)?,
                            None => self.scalar(&format!("{key}.file_units"), stored)?,
                        }
                    }
                }
                Ok(())
            }
            DecodedSurface::Typed {
                geometry: TypedSurface::Nurbs(geometry),
                ..
            }
            | DecodedSurface::Procedural { geometry, .. } => self.nurbs_surface(prefix, geometry),
        }
    }

    pub(super) fn nurbs_surface(
        &mut self,
        prefix: &str,
        surface: &NurbsSurface,
    ) -> Result<(), CodecError> {
        self.text(&format!("{prefix}.form"), "nurbs")?;
        for (axis, degree, knots, periodic) in [
            (
                "u",
                surface.u_degree(),
                surface.u_knots(),
                surface.u_periodic(),
            ),
            (
                "v",
                surface.v_degree(),
                surface.v_knots(),
                surface.v_periodic(),
            ),
        ] {
            self.set(
                &format!("{prefix}.{axis}_degree"),
                integer(i64::from(degree)),
            )?;
            self.set(
                &format!("{prefix}.{axis}_knots"),
                stored_knots(knots.as_slice()),
            )?;
            self.bool(&format!("{prefix}.{axis}_periodic"), periodic)?;
        }
        match surface.pole_grid() {
            NurbsPoleGrid::Polynomial { rows } => self.set(
                &format!("{prefix}.control_points"),
                NativeOption::List(
                    rows.iter()
                        .map(|row| {
                            NativeOption::List(
                                row.iter().copied().map(NativeOption::Point).collect(),
                            )
                        })
                        .collect(),
                ),
            ),
            NurbsPoleGrid::Rational { rows } => self.set(
                &format!("{prefix}.weighted_control_points"),
                NativeOption::List(
                    rows.iter()
                        .map(|row| {
                            NativeOption::List(
                                row.iter()
                                    .map(|pole| {
                                        weighted(
                                            NativeOption::Point(pole.point),
                                            pole.weight.into(),
                                        )
                                    })
                                    .collect(),
                            )
                        })
                        .collect(),
                ),
            ),
        }
    }

    /// The bounds of an interval of lengths in millimetres.
    pub(super) fn extent(&mut self, key: &str, value: [f64; 2]) -> Result<(), CodecError> {
        for (bound, value) in ["start", "end"].into_iter().zip(value) {
            if let Some(value) = FiniteReal::new(value) {
                self.length(&format!("{key}.{bound}"), value)?;
            }
        }
        Ok(())
    }

    fn direction(&mut self, key: &str, value: &Vector3) -> Result<(), CodecError> {
        match FiniteVector3::new(*value) {
            Some(vector) => self.set(key, NativeOption::Vector(vector)),
            None => Ok(()),
        }
    }
}

fn millimetres(value: [f64; 3], scale: Option<MillimeterScale>) -> Option<FinitePoint3> {
    scaled_point(value, scale?).ok()
}

fn position(point: FinitePoint3, space: Space) -> NativeOption {
    match space {
        Space::Model => NativeOption::Point(point),
        Space::Parameter => {
            let point = point.get();
            real_list(&[point.x, point.y])
        }
    }
}

pub(super) fn weighted(point: NativeOption, weight: FiniteReal) -> NativeOption {
    NativeOption::List(vec![point, real(weight)])
}

pub(crate) fn boolean(value: bool) -> NativeOption {
    NativeOption::Bool(Dimension::Literal(value))
}

pub(super) fn integer(value: i64) -> NativeOption {
    NativeOption::Integer(Dimension::Literal(value))
}

pub(super) fn index(value: usize) -> Result<NativeOption, CodecError> {
    i64::try_from(cadmpeg_core::decode::u64_from_index(value))
        .map(integer)
        .map_err(|_| CodecError::malformed("Rhino index exceeds i64"))
}

pub(super) fn real(value: FiniteReal) -> NativeOption {
    NativeOption::Real(Dimension::Literal(value))
}

pub(crate) fn length(value: FiniteReal) -> NativeOption {
    NativeOption::Length(Dimension::Literal(Length::from_assigned_real(value)))
}

/// An array element the source stores unset.
pub(super) fn unset() -> NativeOption {
    NativeOption::List(Vec::new())
}

/// A real, its text where it is not finite, and nothing where it is unset.
pub(super) fn scalar(value: f64) -> Option<NativeOption> {
    (!is_unset(value))
        .then(|| FiniteReal::new(value).map_or_else(|| text_or_blank(value.to_string()), real))
}

fn reals<const N: usize>(values: [f64; N]) -> NativeOption {
    real_list(&values)
}

pub(crate) fn real_list(values: &[f64]) -> NativeOption {
    NativeOption::List(
        values
            .iter()
            .map(|value| scalar(*value).unwrap_or_else(unset))
            .collect(),
    )
}

/// The knots the file stores of a NURBS carrier: every one but the first and
/// the last, which the reader adds.
fn stored_knots(knots: &[f64]) -> NativeOption {
    match knots {
        [_, stored @ .., _] => real_list(stored),
        _ => real_list(knots),
    }
}

pub(super) fn transform_option(value: &Xform) -> NativeOption {
    frame(value).map_or_else(|| reals(value.0.get()), NativeOption::Frame)
}

fn frame(value: &Xform) -> Option<FrameValue> {
    let m = value.0.get();
    if m[12] != 0.0 || m[13] != 0.0 || m[14] != 0.0 || m[15] != 1.0 {
        return None;
    }
    let frame = RightHandedUnitCoordinateFrame::new(
        Point3::new(m[3], m[7], m[11]),
        Vector3::new(m[0], m[4], m[8]),
        Vector3::new(m[1], m[5], m[9]),
        Vector3::new(m[2], m[6], m[10]),
    )?;
    Some(FrameValue {
        origin: frame.origin(),
        x_axis: frame.x_axis(),
        y_axis: frame.y_axis(),
        z_axis: frame.z_axis(),
    })
}

pub(super) fn text_or_blank(value: String) -> NativeOption {
    match NonBlankString::new(value.clone()) {
        Some(value) => NativeOption::Text(Dimension::Literal(value)),
        None => BlankText::new(value).map_or_else(unset, NativeOption::Blank),
    }
}

/// A pick by a native name, with the entities it resolves to.
pub(super) fn pick(
    name: String,
    resolved: Option<Vec<cadmpeg_ir::design::refs::EntityRef>>,
) -> Result<Picked, CodecError> {
    let name = NonBlankString::new(name)
        .ok_or_else(|| CodecError::malformed("Rhino v11 native name is blank"))?;
    Ok(Picked {
        target: PickTarget::Native { within: None },
        context: None,
        native: Some(NativeName {
            codec: cadmpeg_ir::codec_id!("rhino"),
            value: NativeNameValue::Text(name),
        }),
        domain: None,
        witness: None,
        resolved,
        resolution: None,
    })
}

pub(super) fn uuid(value: &Uuid) -> NativeOption {
    text_or_blank(value.to_string())
}

/// The values an option holds, itself included.
pub(super) fn value_count(option: &NativeOption) -> usize {
    match option {
        NativeOption::List(values) => 1 + values.iter().map(value_count).sum::<usize>(),
        _ => 1,
    }
}

/// A native option key or operation kind, `rhino:<name>` (§2.7).
pub(super) fn codec_name(name: &str) -> Result<CodecName, CodecError> {
    CodecName::new(&cadmpeg_ir::codec_id!("rhino"), name)
        .ok_or_else(|| CodecError::malformed("Rhino v11 native name is blank"))
}
