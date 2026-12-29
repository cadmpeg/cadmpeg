// SPDX-License-Identifier: Apache-2.0
//! Conversion of neutral Creo values into the canonical IR length unit.
//!
//! The PSB scanner keeps source values in their stored unit so native records
//! remain faithful to the file. Admission routes use these operations to
//! convert model lengths before insertion into the IR.
//! Unit directions, angles, ratios, and source-native arenas are not scaled.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::scaling::ScaleRefusal;
use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::FiniteVector3;
use cadmpeg_ir::scalar::{Length, PositiveReal};

fn scale_point3(point: &mut Point3, scale: PositiveReal) {
    point.x *= scale.get();
    point.y *= scale.get();
    point.z *= scale.get();
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::decode) struct LengthScaleOverflow(&'static str);

impl LengthScaleOverflow {
    pub(in crate::decode) fn into_error(self) -> CodecError {
        CodecError::malformed(self.0)
    }

    pub(in crate::decode) const fn reason(self) -> &'static str {
        self.0
    }
}

pub(in crate::decode) trait ScaledScalar: Copy {
    const REFUSAL: &'static str;
    fn scaled_by(self, scale: PositiveReal) -> Option<Self>;
}

impl ScaledScalar for cadmpeg_ir::scalar::FinitePoint3 {
    const REFUSAL: &'static str = "Creo scaled feature point must be finite";

    fn scaled_by(self, scale: PositiveReal) -> Option<Self> {
        self.scaled(scale)
    }
}

impl ScaledScalar for Length {
    const REFUSAL: &'static str = "Creo scaled length must be finite";

    fn scaled_by(self, scale: PositiveReal) -> Option<Self> {
        Self::new(self.get() * scale.get())
    }
}

impl ScaledScalar for cadmpeg_ir::scalar::PositiveLength {
    const REFUSAL: &'static str = "Creo scaled length must be positive and finite";

    fn scaled_by(self, scale: PositiveReal) -> Option<Self> {
        Self::new(self.get() * scale.get())
    }
}

impl ScaledScalar for cadmpeg_ir::scalar::NonZeroLength {
    const REFUSAL: &'static str = "Creo scaled length must be finite and nonzero";

    fn scaled_by(self, scale: PositiveReal) -> Option<Self> {
        Self::new(self.get() * scale.get())
    }
}

pub(in crate::decode) fn scale_checked<T: ScaledScalar>(
    value: &mut T,
    scale: PositiveReal,
) -> Result<(), LengthScaleOverflow> {
    *value = value
        .scaled_by(scale)
        .ok_or(LengthScaleOverflow(T::REFUSAL))?;
    Ok(())
}

fn scale_vector3(vector: &mut Vector3, scale: PositiveReal) {
    vector.x *= scale.get();
    vector.y *= scale.get();
    vector.z *= scale.get();
}

pub(in crate::decode) trait ScaledSolvedGeometry: Sized {
    const CARRIER: &'static str;
    fn unknown() -> Self;
    fn scaled_owned(
        self,
        ctx: &DecodeContext<'_>,
        scale: PositiveReal,
    ) -> Result<Result<Self, ScaleRefusal>, CodecError>;
}

impl ScaledSolvedGeometry for SolvedSurfaceGeometry {
    const CARRIER: &'static str = "surface";

    fn unknown() -> Self {
        Self::Unknown { record: None }
    }

    fn scaled_owned(
        self,
        ctx: &DecodeContext<'_>,
        scale: PositiveReal,
    ) -> Result<Result<Self, ScaleRefusal>, CodecError> {
        Self::scaled_owned(self, ctx, scale)
    }
}

impl ScaledSolvedGeometry for SolvedCurveGeometry {
    const CARRIER: &'static str = "curve";

    fn unknown() -> Self {
        Self::Unknown { record: None }
    }

    fn scaled_owned(
        self,
        ctx: &DecodeContext<'_>,
        scale: PositiveReal,
    ) -> Result<Result<Self, ScaleRefusal>, CodecError> {
        Self::scaled_owned(self, ctx, scale)
    }
}

pub(in crate::decode) fn scale_solved_geometry<G: ScaledSolvedGeometry>(
    ctx: &DecodeContext<'_>,
    geometry: &mut G,
    scale: PositiveReal,
) -> Result<(), CodecError> {
    let owned = std::mem::replace(geometry, G::unknown());
    *geometry = owned
        .scaled_owned(ctx, scale)?
        .map_err(|refusal| scale_refusal(refusal, G::CARRIER, scale))?;
    Ok(())
}

fn scale_refusal(refusal: ScaleRefusal, carrier: &str, scale: PositiveReal) -> CodecError {
    match refusal {
        ScaleRefusal::Field(message) => CodecError::malformed(message),
        ScaleRefusal::ControlPoints(error) => CodecError::malformed(format_args!(
            "Creo {carrier} unit normalization produced invalid NURBS control points: {error}"
        )),
        ScaleRefusal::Samples(error) => CodecError::malformed(error),
        ScaleRefusal::Translation => CodecError::malformed(format_args!(
            "Creo length scale {} drives a transform translation the carrier refuses",
            scale.get()
        )),
    }
}

const SCALED_REVOLUTION_AXIS_REFUSAL: cadmpeg_ir::geometry::legacy_cache::ProceduralGeometryError =
    cadmpeg_ir::geometry::legacy_cache::ProceduralGeometryError::Payload(
        "revolution axis_origin and axis_direction must be finite, with unit axis_direction",
    );

const SCALED_EXTRUSION_DIRECTION_REFUSAL:
    cadmpeg_ir::geometry::legacy_cache::ProceduralGeometryError =
    cadmpeg_ir::geometry::legacy_cache::ProceduralGeometryError::Payload(
        "Extrusion.direction is not finite",
    );

const SCALED_EXTRUSION_POSITION_REFUSAL:
    cadmpeg_ir::geometry::legacy_cache::ProceduralGeometryError =
    cadmpeg_ir::geometry::legacy_cache::ProceduralGeometryError::Payload(
        "Extrusion.native_position is not finite",
    );

const SCALED_SUM_BASEPOINT_REFUSAL: cadmpeg_ir::geometry::legacy_cache::ProceduralGeometryError =
    cadmpeg_ir::geometry::legacy_cache::ProceduralGeometryError::Payload(
        "sum basepoint must be finite",
    );

trait ScaleProceduralLengths {
    fn scale_lengths(
        &mut self,
        scale: PositiveReal,
    ) -> Result<(), cadmpeg_ir::geometry::legacy_cache::ProceduralGeometryError>;
}

impl ScaleProceduralLengths
    for cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition
{
    fn scale_lengths(
        &mut self,
        scale: PositiveReal,
    ) -> Result<(), cadmpeg_ir::geometry::legacy_cache::ProceduralGeometryError> {
        use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;

        match self {
            ProceduralSurfaceDefinition::Extrusion(payload) => {
                let direction = FiniteVector3::new(payload.direction().scale(scale.get()))
                    .ok_or(SCALED_EXTRUSION_DIRECTION_REFUSAL)?;
                let native_position = payload
                    .native_position()
                    .map(|position| {
                        position
                            .scaled(scale)
                            .ok_or(SCALED_EXTRUSION_POSITION_REFUSAL)
                    })
                    .transpose()?;
                payload.set_direction(direction);
                payload.set_native_position(native_position);
            }
            ProceduralSurfaceDefinition::LinearSweep(payload) => {
                let mut direction = payload.direction().get();
                scale_vector3(&mut direction, scale);
                let direction = cadmpeg_ir::scalar::DirectionAboveEpsilon::new(direction).ok_or(
                    cadmpeg_ir::geometry::legacy_cache::ProceduralGeometryError::Payload(
                        "invalid linear-sweep direction",
                    ),
                )?;
                payload.set_direction(direction);
            }
            ProceduralSurfaceDefinition::Revolution(payload) => {
                let mut axis_origin = payload.axis_origin().get();
                scale_point3(&mut axis_origin, scale);
                payload.set_axis_origin(
                    cadmpeg_ir::scalar::FinitePoint3::new(axis_origin)
                        .ok_or(SCALED_REVOLUTION_AXIS_REFUSAL)?,
                );
            }
            ProceduralSurfaceDefinition::AxisRevolution(payload) => {
                let mut axis_origin = payload.axis_origin().get();
                scale_point3(&mut axis_origin, scale);
                payload.set_axis_origin(
                    cadmpeg_ir::scalar::FinitePoint3::new(axis_origin)
                        .ok_or(SCALED_REVOLUTION_AXIS_REFUSAL)?,
                );
            }
            ProceduralSurfaceDefinition::Sum(payload) => {
                payload.set_basepoint(
                    FiniteVector3::new(payload.basepoint().scale(scale.get()))
                        .ok_or(SCALED_SUM_BASEPOINT_REFUSAL)?,
                );
            }
            _ => {}
        }
        Ok(())
    }
}

impl ScaleProceduralLengths for cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition {
    fn scale_lengths(
        &mut self,
        scale: PositiveReal,
    ) -> Result<(), cadmpeg_ir::geometry::legacy_cache::ProceduralGeometryError> {
        if let Self::Helix(helix) = self {
            helix
                .try_scale_lengths(scale.get())
                .map_err(cadmpeg_ir::geometry::legacy_cache::ProceduralGeometryError::Payload)?;
        }
        Ok(())
    }
}

pub(in crate::decode) trait ScaledProceduralGeometry {
    fn scale_definition(
        &mut self,
        scale: PositiveReal,
    ) -> Result<(), cadmpeg_ir::geometry::legacy_cache::ProceduralGeometryError>;
    fn scale_tolerance(
        &mut self,
        scale: PositiveReal,
    ) -> Result<(), cadmpeg_ir::geometry::legacy_cache::ProceduralGeometryError>;
}

impl ScaledProceduralGeometry for cadmpeg_ir::geometry::ProceduralSurface {
    fn scale_definition(
        &mut self,
        scale: PositiveReal,
    ) -> Result<(), cadmpeg_ir::geometry::legacy_cache::ProceduralGeometryError> {
        self.edit_definition(|definition| definition.scale_lengths(scale))
    }

    fn scale_tolerance(
        &mut self,
        scale: PositiveReal,
    ) -> Result<(), cadmpeg_ir::geometry::legacy_cache::ProceduralGeometryError> {
        self.scale_cache_fit_tolerance(scale)
    }
}

impl ScaledProceduralGeometry for cadmpeg_ir::geometry::ProceduralCurve {
    fn scale_definition(
        &mut self,
        scale: PositiveReal,
    ) -> Result<(), cadmpeg_ir::geometry::legacy_cache::ProceduralGeometryError> {
        self.edit_definition(|definition| definition.scale_lengths(scale))
    }

    fn scale_tolerance(
        &mut self,
        scale: PositiveReal,
    ) -> Result<(), cadmpeg_ir::geometry::legacy_cache::ProceduralGeometryError> {
        self.scale_cache_fit_tolerance(scale)
    }
}

pub(in crate::decode) fn scale_procedural_geometry<P: ScaledProceduralGeometry>(
    procedural: &mut P,
    scale: PositiveReal,
) -> Result<(), CodecError> {
    procedural
        .scale_definition(scale)
        .map_err(CodecError::malformed)?;
    procedural
        .scale_tolerance(scale)
        .map_err(CodecError::malformed)?;
    Ok(())
}

pub(in crate::decode) fn curve_parameter_scale(
    ctx: &DecodeContext<'_>,
    geometry: &SolvedCurveGeometry,
    length_scale_mm: PositiveReal,
) -> Result<Option<PositiveReal>, CodecError> {
    Ok(match geometry {
        SolvedCurveGeometry::Line(_) => Some(length_scale_mm),
        SolvedCurveGeometry::Transformed(placed) => {
            let _depth = ctx.enter_nested("creo curve parameter scale nesting")?;
            curve_parameter_scale(ctx, placed.basis(), length_scale_mm)?
        }
        SolvedCurveGeometry::Circle(_)
        | SolvedCurveGeometry::Ellipse(_)
        | SolvedCurveGeometry::Parabola(_)
        | SolvedCurveGeometry::Hyperbola(_)
        | SolvedCurveGeometry::Nurbs { .. }
        | SolvedCurveGeometry::Degenerate(_)
        | SolvedCurveGeometry::Composite { .. }
        | SolvedCurveGeometry::Polyline(_)
        | SolvedCurveGeometry::Unknown { .. } => None,
    })
}

pub(in crate::decode) fn surface_parameter_scales(
    ctx: &DecodeContext<'_>,
    geometry: &SolvedSurfaceGeometry,
    length_scale_mm: f64,
) -> Result<[f64; 2], CodecError> {
    Ok(match geometry {
        SolvedSurfaceGeometry::Plane(_) => [length_scale_mm, length_scale_mm],
        SolvedSurfaceGeometry::Cylinder(_) => [1.0, length_scale_mm],
        SolvedSurfaceGeometry::Cone(_) => [1.0, length_scale_mm],
        SolvedSurfaceGeometry::Sphere(_) => [1.0, 1.0],
        SolvedSurfaceGeometry::Torus(_) => [1.0, 1.0],
        SolvedSurfaceGeometry::Transformed(placed) => {
            let _depth = ctx.enter_nested("creo surface parameter scale nesting")?;
            surface_parameter_scales(ctx, placed.basis(), length_scale_mm)?
        }
        SolvedSurfaceGeometry::Nurbs { .. }
        | SolvedSurfaceGeometry::Polygonal(_)
        | SolvedSurfaceGeometry::Unknown { .. } => [1.0, 1.0],
    })
}

fn directrix_parameter_scale(
    ctx: &DecodeContext<'_>,
    ir: &cadmpeg_ir::document::CadIr,
    source_carriers: &crate::decode::source_carriers::SourceUnitCarriers,
    directrix: &cadmpeg_ir::ids::CurveId,
    length_scale_mm: PositiveReal,
) -> Result<f64, CodecError> {
    let scale = source_carriers
        .curve_geometry_by_id(ir, directrix)
        .and_then(cadmpeg_ir::geometry::CurveGeometry::solved)
        .map(|geometry| curve_parameter_scale(ctx, geometry, length_scale_mm))
        .transpose()?
        .flatten();
    Ok(scale.map_or(1.0, PositiveReal::get))
}

fn procedural_definition_parameter_scales(
    ctx: &DecodeContext<'_>,
    ir: &cadmpeg_ir::document::CadIr,
    source_carriers: &crate::decode::source_carriers::SourceUnitCarriers,
    definition: &cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition,
    length_scale_mm: PositiveReal,
) -> Result<Option<[f64; 2]>, CodecError> {
    use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;

    let directrix = |id| directrix_parameter_scale(ctx, ir, source_carriers, id, length_scale_mm);
    let support = match definition {
        // Sweep direction vectors are already scaled by length_scale_mm in
        // scale_procedural_surface, so only the directrix parameter scales.
        ProceduralSurfaceDefinition::Extrusion(payload) => {
            return Ok(Some([directrix(payload.directrix())?, 1.0]));
        }
        ProceduralSurfaceDefinition::LinearSweep(payload) => {
            return Ok(Some([directrix(payload.directrix())?, 1.0]));
        }
        ProceduralSurfaceDefinition::AxisRevolution(payload) => {
            return Ok(Some([1.0, directrix(payload.directrix())?]));
        }
        ProceduralSurfaceDefinition::Revolution(payload) => {
            let scale = directrix(payload.directrix())?;
            return Ok(Some(if *payload.transposed() {
                [1.0, scale]
            } else {
                [scale, 1.0]
            }));
        }
        ProceduralSurfaceDefinition::Offset(payload) => payload.support(),
        ProceduralSurfaceDefinition::ParallelOffset(payload) => payload.support(),
        ProceduralSurfaceDefinition::Subset(payload) => payload.support(),
        ProceduralSurfaceDefinition::SubSurface(payload) => payload.support(),
        ProceduralSurfaceDefinition::CurveBounded { support, .. } => support,
        ProceduralSurfaceDefinition::Replica { source, .. } => source,
        _ => return Ok(None),
    };
    let _depth = ctx.enter_nested("creo surface parameter scale nesting")?;
    let Some(surface) = ir.geometry.surfaces.iter().find(|item| item.id == *support) else {
        return Ok(None);
    };
    surface_geometry_parameter_scales(ctx, ir, surface, source_carriers, length_scale_mm)
}

pub(in crate::decode) fn surface_geometry_parameter_scales(
    ctx: &DecodeContext<'_>,
    ir: &cadmpeg_ir::document::CadIr,
    surface: &cadmpeg_ir::geometry::Surface,
    source_carriers: &crate::decode::source_carriers::SourceUnitCarriers,
    length_scale_mm: PositiveReal,
) -> Result<Option<[f64; 2]>, CodecError> {
    if let Some(construction_id) = surface.geometry.procedural_construction() {
        if let Some(procedural) = ir
            .geometry
            .procedural_surfaces
            .iter()
            .find(|item| item.id == *construction_id)
        {
            if let Some(scales) = procedural_definition_parameter_scales(
                ctx,
                ir,
                source_carriers,
                procedural.definition(),
                length_scale_mm,
            )? {
                return Ok(Some(scales));
            }
        }
    }
    source_carriers
        .surface_geometry(surface)
        .solved()
        .map(|geometry| surface_parameter_scales(ctx, geometry, length_scale_mm.get()))
        .transpose()
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::CodecError;
    use cadmpeg_ir::document::CadIr;
    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry};
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_test_support::ids::mint;

    const EPS_UNIT_SCALE: f64 = f64::EPSILON * 4096.0;

    fn positive(scale: f64) -> cadmpeg_ir::scalar::PositiveReal {
        cadmpeg_ir::scalar::PositiveReal::new(scale).expect("a positive scale fixture")
    }

    #[test]
    fn rejects_nurbs_unit_overflow_without_committing_nonfinite_poles() {
        let curve_id = mint::<cadmpeg_ir::ids::CurveId>("test:model:entity#overflow-curve");
        let curve = cadmpeg_ir::geometry::nurbs::NurbsCurve::from_lanes(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![Point3::new(f64::MAX, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0)],
            None,
            false,
        )
        .expect("finite NURBS fixture");
        let mut ir = CadIr::empty();
        let error = crate::decode::with_service_context(|ctx| {
            crate::decode::source_carriers::SourceUnitCarriers::new(Some(positive(25.4)))
                .admit_curve(
                    ctx,
                    &mut ir,
                    cadmpeg_ir::geometry::Curve::new(
                        curve_id,
                        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)),
                    ),
                )
        })
        .expect_err("overflow must refuse");
        assert!(matches!(error, CodecError::NotImplemented(_)));
        assert!(ir.geometry.curves.is_empty());
    }

    #[test]
    fn scales_procedural_model_lengths_and_cache_tolerances() {
        let mut ir = CadIr::empty();
        let mut source_carriers =
            crate::decode::source_carriers::SourceUnitCarriers::new(Some(positive(25.4)));
        let surface_id = mint::<cadmpeg_ir::ids::SurfaceId>("test:model:entity#surface");
        crate::decode::with_service_context(|ctx| {
            source_carriers.admit_surface(
                ctx,
                &mut ir,
                cadmpeg_ir::geometry::Surface::new(
                    surface_id.clone(),
                    cadmpeg_ir::geometry::SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown {
                        record: None,
                    }),
                ),
            )
        })
        .expect("surface admission");
        let mut surface_definition =
            cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::Extrusion(
                cadmpeg_ir::geometry::surface_payloads::ExtrusionSurfaceConstruction::try_new(
                    mint::<cadmpeg_ir::ids::CurveId>("test:model:entity#directrix"),
                    Some([1.0, 2.0]),
                    Vector3::new(1.0, 2.0, 3.0),
                    Some(Point3::new(4.0, 5.0, 6.0)),
                    None,
                )
                .unwrap(),
            );
        surface_definition
            .set_legacy_cache(Some(
                cadmpeg_ir::geometry::legacy_cache::LegacyCache::try_new(7.0).unwrap(),
            ))
            .unwrap();
        let surface = cadmpeg_ir::geometry::ProceduralSurface::new(
            mint::<cadmpeg_ir::ids::ProceduralSurfaceId>("test:model:entity#surface-construction"),
            surface_definition,
            Some(
                cadmpeg_ir::geometry::RecordBounds::try_new([Some(8.0), None, Some(9.0), None])
                    .unwrap(),
            ),
        );
        source_carriers
            .admit_procedural_surface(&mut ir, &surface_id, surface)
            .expect("surface construction admission");
        let curve_id = mint::<cadmpeg_ir::ids::CurveId>("test:model:entity#curve");
        crate::decode::with_service_context(|ctx| {
            source_carriers.admit_curve(
                ctx,
                &mut ir,
                cadmpeg_ir::geometry::Curve::new(
                    curve_id.clone(),
                    cadmpeg_ir::geometry::CurveGeometry::Solved(SolvedCurveGeometry::Unknown {
                        record: None,
                    }),
                ),
            )
        })
        .expect("curve admission");
        let mut curve_definition =
            cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition::Helix(
                cadmpeg_ir::geometry::helix::HelixCurveConstruction::try_new(
                    [0.0, 1.0],
                    cadmpeg_ir::geometry::helix::HelixFrame {
                        center: Point3::new(1.0, 2.0, 3.0),
                        major: Vector3::new(4.0, 5.0, 6.0),
                        minor: Vector3::new(-5.0, 4.0, 6.0),
                        pitch: Vector3::new(10.0, 11.0, 12.0),
                        axis: Vector3::new(0.0, 0.0, 1.0),
                    },
                    0.25,
                    None,
                )
                .unwrap(),
            );
        curve_definition
            .set_legacy_cache(
                cadmpeg_ir::geometry::legacy_cache::LegacyCache::try_new(13.0).unwrap(),
            )
            .unwrap();
        let curve = cadmpeg_ir::geometry::ProceduralCurve::new(
            mint::<cadmpeg_ir::ids::ProceduralCurveId>("test:model:entity#curve-construction"),
            curve_definition,
        );
        source_carriers
            .admit_procedural_curve(&mut ir, &curve_id, curve)
            .expect("curve construction admission");

        let surface = &ir.geometry.procedural_surfaces[0];
        let cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::Extrusion(
            definition_payload,
        ) = surface.definition()
        else {
            panic!("test surface construction changed family");
        };
        let direction = definition_payload.direction();
        let native_position = definition_payload.native_position();
        let parameter_interval = definition_payload.parameter_interval();
        assert_vector3(direction.get(), [25.4, 50.8, 76.2]);
        assert_point3(
            native_position
                .as_ref()
                .expect("test native position")
                .get(),
            [101.6, 127.0, 152.4],
        );
        assert_eq!(
            parameter_interval.map(cadmpeg_ir::scalar::IncreasingParameterInterval::endpoints),
            Some([1.0, 2.0])
        );
        assert_close(
            surface
                .cache_fit_tolerance()
                .expect("test surface tolerance")
                .get(),
            177.8,
        );
        assert_eq!(
            surface
                .record_bounds()
                .map(cadmpeg_ir::geometry::RecordBounds::get),
            Some([Some(8.0), None, Some(9.0), None])
        );

        let curve = &ir.geometry.procedural_curves[0];
        let cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition::Helix(
            helix_payload,
        ) = curve.definition()
        else {
            panic!("test curve construction changed family");
        };
        let center = helix_payload.center().as_raw();
        let major = helix_payload.major();
        let minor = helix_payload.minor();
        let pitch = helix_payload.pitch();
        let apex_factor = helix_payload.apex_factor();
        let axis = helix_payload.axis();

        assert_point3(*center, [25.4, 50.8, 76.2]);
        assert_vector3(major.get(), [101.6, 127.0, 152.4]);
        assert_vector3(minor.get(), [-127.0, 101.6, 152.4]);
        assert_vector3(pitch.get(), [254.0, 279.4, 304.8]);
        assert_eq!(*axis, Vector3::new(0.0, 0.0, 1.0));
        assert_close(apex_factor.get(), 0.25);
        assert_close(
            curve
                .cache_fit_tolerance()
                .expect("test curve tolerance")
                .get(),
            330.2,
        );
    }

    fn assert_close(actual: f64, expected: f64) {
        assert!((actual - expected).abs() <= EPS_UNIT_SCALE);
    }

    fn assert_point3(actual: Point3, expected: [f64; 3]) {
        assert_close(actual.x, expected[0]);
        assert_close(actual.y, expected[1]);
        assert_close(actual.z, expected[2]);
    }

    fn assert_vector3(actual: Vector3, expected: [f64; 3]) {
        assert_close(actual.x, expected[0]);
        assert_close(actual.y, expected[1]);
        assert_close(actual.z, expected[2]);
    }

    #[test]
    fn parameter_scale_traversals_refuse_nesting_beyond_the_depth_limit() {
        let curve = SolvedCurveGeometry::Transformed(
            cadmpeg_ir::geometry::PlacedCurve::try_new(
                Box::new(SolvedCurveGeometry::Line(
                    cadmpeg_ir::geometry::analytic::LineCurve::try_new(
                        Point3::new(0.0, 0.0, 0.0),
                        Vector3::new(1.0, 0.0, 0.0),
                    )
                    .expect("line"),
                )),
                cadmpeg_ir::transform::Transform::identity(),
            )
            .expect("placed"),
        );
        let surface = SolvedSurfaceGeometry::Transformed(
            cadmpeg_ir::geometry::PlacedSurface::try_new(
                Box::new(crate::test_support::plane_geometry(
                    [0.0, 0.0, 0.0],
                    [0.0, 0.0, 1.0],
                    [1.0, 0.0, 0.0],
                )),
                cadmpeg_ir::transform::Transform::identity(),
            )
            .expect("placed"),
        );
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let mut policy = cadmpeg_core::decode::DecodePolicy::service();
        policy.limits.max_recursion_depth = 0;
        let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(&[], &arena, &policy)
            .expect("root");
        let error = super::curve_parameter_scale(&ctx, &curve, positive(2.0)).expect_err("limit");
        assert!(
            matches!(error, CodecError::ResourceLimit(resource) if resource.operation == "creo curve parameter scale nesting")
        );
        let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(&[], &arena, &policy)
            .expect("root");
        let error = super::surface_parameter_scales(&ctx, &surface, 2.0).expect_err("limit");
        assert!(
            matches!(error, CodecError::ResourceLimit(resource) if resource.operation == "creo surface parameter scale nesting")
        );
        assert_eq!(
            crate::decode::with_service_context(|ctx| super::curve_parameter_scale(
                ctx,
                &curve,
                positive(2.0)
            ))
            .expect("service"),
            Some(positive(2.0))
        );
        assert_eq!(
            crate::decode::with_service_context(|ctx| super::surface_parameter_scales(
                ctx, &surface, 2.0
            ))
            .expect("service"),
            [2.0, 2.0]
        );
    }

    #[test]
    fn procedural_extrusion_surface_scales_line_directrix_axis_only() {
        let mut ir = CadIr::empty();
        let mut source_carriers =
            crate::decode::source_carriers::SourceUnitCarriers::new(Some(positive(25.4)));
        let curve_id = mint::<cadmpeg_ir::ids::CurveId>("test:model:entity#line-directrix");
        let surface_id = mint::<cadmpeg_ir::ids::SurfaceId>("test:model:entity#proc-extrusion");
        crate::decode::with_service_context(|ctx| {
            source_carriers.admit_curve(
                ctx,
                &mut ir,
                cadmpeg_ir::geometry::Curve::new(
                    curve_id.clone(),
                    CurveGeometry::Solved(SolvedCurveGeometry::Line(
                        cadmpeg_ir::geometry::analytic::LineCurve::try_new(
                            Point3::new(0.0, 0.0, 0.0),
                            Vector3::new(1.0, 0.0, 0.0),
                        )
                        .expect("line"),
                    )),
                ),
            )?;
            source_carriers.admit_surface(
                ctx,
                &mut ir,
                cadmpeg_ir::geometry::Surface::new(
                    surface_id.clone(),
                    cadmpeg_ir::geometry::SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown {
                        record: None,
                    }),
                ),
            )
        })
        .expect("admissions");
        let definition =
            cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::Extrusion(
                cadmpeg_ir::geometry::surface_payloads::ExtrusionSurfaceConstruction::try_new(
                    curve_id,
                    Some([0.0, 1.0]),
                    Vector3::new(0.0, 0.0, 1.0),
                    None,
                    None,
                )
                .expect("extrusion"),
            );
        source_carriers
            .admit_procedural_surface(
                &mut ir,
                &surface_id,
                cadmpeg_ir::geometry::ProceduralSurface::new(
                    mint::<cadmpeg_ir::ids::ProceduralSurfaceId>(
                        "test:model:entity#proc-extrusion-def",
                    ),
                    definition,
                    None,
                ),
            )
            .expect("procedural admission");
        let surface = &ir.geometry.surfaces[0];
        let scales = crate::decode::with_service_context(|ctx| {
            super::surface_geometry_parameter_scales(
                ctx,
                &ir,
                surface,
                &source_carriers,
                positive(25.4),
            )
        })
        .expect("scales");
        assert_eq!(scales, Some([25.4, 1.0]));
    }

    #[test]
    fn procedural_surface_overflow_returns_malformed() {
        let mut procedural = cadmpeg_ir::geometry::ProceduralSurface::new(
            mint::<cadmpeg_ir::ids::ProceduralSurfaceId>("test:model:entity#overflow-proc"),
            cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::Extrusion(
                cadmpeg_ir::geometry::surface_payloads::ExtrusionSurfaceConstruction::try_new(
                    mint::<cadmpeg_ir::ids::CurveId>("test:model:entity#directrix"),
                    Some([0.0, 1.0]),
                    Vector3::new(f64::MAX, 0.0, 0.0),
                    None,
                    None,
                )
                .expect("extrusion"),
            ),
            None,
        );
        let error = super::scale_procedural_geometry(&mut procedural, positive(25.4))
            .expect_err("overflow must fail");
        assert!(
            matches!(error, CodecError::Malformed(_)),
            "expected Malformed, got {error:?}"
        );
    }
}
