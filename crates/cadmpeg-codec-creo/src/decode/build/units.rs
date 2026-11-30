// SPDX-License-Identifier: Apache-2.0
//! Conversion of neutral Creo values into the canonical IR length unit.
//!
//! The PSB scanner keeps source values in their stored unit so native records
//! remain faithful to the file. Admission routes use these operations to
//! convert model lengths before insertion into the IR.
//! Unit directions, angles, ratios, and source-native arenas are not scaled.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::features::geometry::FiniteVector3;
use cadmpeg_ir::geometry::scaling::ScaleRefusal;
use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::{Length, PositiveReal};

fn scale_point3(point: &mut Point3, scale: PositiveReal) {
    point.x *= scale.get();
    point.y *= scale.get();
    point.z *= scale.get();
}

pub(in crate::decode) fn scale_finite_point3(
    point: &mut cadmpeg_ir::features::geometry::FinitePoint3,
    scale: PositiveReal,
) -> Result<(), CodecError> {
    *point = point
        .scaled(scale)
        .ok_or_else(|| CodecError::malformed("Creo scaled feature point must be finite"))?;
    Ok(())
}

fn scale_vector3(vector: &mut Vector3, scale: PositiveReal) {
    vector.x *= scale.get();
    vector.y *= scale.get();
    vector.z *= scale.get();
}

pub(in crate::decode) fn scale_length(
    length: &mut Length,
    scale: PositiveReal,
) -> Result<(), CodecError> {
    *length = Length::new(length.get() * scale.get())
        .ok_or_else(|| CodecError::malformed("Creo scaled length must be finite"))?;
    Ok(())
}

pub(in crate::decode) fn scale_positive_length(
    length: &mut cadmpeg_ir::scalar::PositiveLength,
    scale: PositiveReal,
) -> Result<(), CodecError> {
    *length = cadmpeg_ir::scalar::PositiveLength::new(length.get() * scale.get())
        .ok_or_else(|| CodecError::malformed("Creo scaled length must be positive and finite"))?;
    Ok(())
}

pub(in crate::decode) fn scale_nonzero_length(
    length: &mut cadmpeg_ir::scalar::NonZeroLength,
    scale: PositiveReal,
) -> Result<(), CodecError> {
    *length = cadmpeg_ir::scalar::NonZeroLength::new(length.get() * scale.get())
        .ok_or_else(|| CodecError::malformed("Creo scaled length must be finite and nonzero"))?;
    Ok(())
}

pub(in crate::decode) fn scale_surface_geometry(
    ctx: &DecodeContext<'_>,
    geometry: &mut SolvedSurfaceGeometry,
    scale: PositiveReal,
) -> Result<(), CodecError> {
    let owned = std::mem::replace(geometry, SolvedSurfaceGeometry::Unknown { record: None });
    *geometry = owned
        .scaled_owned(ctx, scale)?
        .map_err(|refusal| scale_refusal(refusal, "surface", scale))?;
    Ok(())
}

pub(in crate::decode) fn scale_curve_geometry(
    ctx: &DecodeContext<'_>,
    geometry: &mut SolvedCurveGeometry,
    scale: PositiveReal,
) -> Result<(), CodecError> {
    let owned = std::mem::replace(geometry, SolvedCurveGeometry::Unknown { record: None });
    *geometry = owned
        .scaled_owned(ctx, scale)?
        .map_err(|refusal| scale_refusal(refusal, "curve", scale))?;
    Ok(())
}

/// The codec error for a solved carrier's refusal of the unit scaling.
/// `carrier` names the carrier family in a control-point refusal.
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

/// Refusal of a scaled revolution-axis origin that is not finite. The text is
/// the one both revolution constructions give for an axis they do not admit.
const SCALED_REVOLUTION_AXIS_REFUSAL: cadmpeg_ir::geometry::legacy_cache::ProceduralGeometryError =
    cadmpeg_ir::geometry::legacy_cache::ProceduralGeometryError::Payload(
        "revolution axis_origin and axis_direction must be finite, with unit axis_direction",
    );

/// Refusal of a scaled extrusion direction that is not finite. The text is
/// the one the extrusion construction gives for a direction it does not
/// admit.
const SCALED_EXTRUSION_DIRECTION_REFUSAL:
    cadmpeg_ir::geometry::legacy_cache::ProceduralGeometryError =
    cadmpeg_ir::geometry::legacy_cache::ProceduralGeometryError::Payload(
        "Extrusion.direction is not finite",
    );

/// Refusal of a scaled extrusion native position that is not finite. The
/// text is the one the extrusion construction gives for a position it does
/// not admit.
const SCALED_EXTRUSION_POSITION_REFUSAL:
    cadmpeg_ir::geometry::legacy_cache::ProceduralGeometryError =
    cadmpeg_ir::geometry::legacy_cache::ProceduralGeometryError::Payload(
        "Extrusion.native_position is not finite",
    );

/// Refusal of a scaled sum basepoint that is not finite. The text is the one
/// the sum construction gives for a basepoint it does not admit.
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
                let direction = cadmpeg_ir::units::DirectionAboveEpsilon::new(direction).ok_or(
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
                    cadmpeg_ir::features::geometry::FinitePoint3::new(axis_origin)
                        .ok_or(SCALED_REVOLUTION_AXIS_REFUSAL)?,
                );
            }
            ProceduralSurfaceDefinition::AxisRevolution(payload) => {
                let mut axis_origin = payload.axis_origin().get();
                scale_point3(&mut axis_origin, scale);
                payload.set_axis_origin(
                    cadmpeg_ir::features::geometry::FinitePoint3::new(axis_origin)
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

pub(in crate::decode) fn scale_procedural_surface(
    procedural: &mut cadmpeg_ir::geometry::ProceduralSurface,
    scale: PositiveReal,
) -> Result<(), CodecError> {
    procedural
        .edit_definition(|definition| definition.scale_lengths(scale))
        .map_err(|error| CodecError::NotImplemented(error.to_string()))?;
    procedural
        .scale_cache_fit_tolerance(scale)
        .map_err(|error| CodecError::NotImplemented(error.to_string()))?;
    Ok(())
}

pub(in crate::decode) fn scale_procedural_curve(
    procedural: &mut cadmpeg_ir::geometry::ProceduralCurve,
    scale: PositiveReal,
) -> Result<(), CodecError> {
    procedural
        .edit_definition(|definition| definition.scale_lengths(scale))
        .map_err(|error| CodecError::NotImplemented(error.to_string()))?;
    procedural
        .scale_cache_fit_tolerance(scale)
        .map_err(|error| CodecError::NotImplemented(error.to_string()))?;
    Ok(())
}

/// The scale of a curve's parameter under the unit scaling. A line is
/// parameterized by length. A conic's parameter is dimensionless, so the
/// scaling keeps it, and the other carriers state no parameter scale.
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

#[cfg(test)]
mod tests {

    use super::{scale_curve_geometry, scale_surface_geometry};
    use cadmpeg_core::CodecError;
    use cadmpeg_ir::document::CadIr;
    use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
    use cadmpeg_ir::geometry::{
        CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
    };
    use cadmpeg_ir::math::{Point2, Point3, Vector3};
    use cadmpeg_ir::scalar::Length;

    const EPS_UNIT_SCALE: f64 = f64::EPSILON * 4096.0;

    fn positive(scale: f64) -> cadmpeg_ir::scalar::PositiveReal {
        cadmpeg_ir::scalar::PositiveReal::new(scale).expect("a positive scale fixture")
    }

    fn positive_length(value: f64) -> cadmpeg_ir::scalar::PositiveLength {
        cadmpeg_ir::scalar::PositiveLength::new(value).expect("a positive length fixture")
    }

    fn model_point_ir(position: Point3) -> Result<CadIr, CodecError> {
        let mut ir = CadIr::empty();
        {
            crate::decode::source_carriers::SourceUnitCarriers::new(Some(positive(25.4)))
                .admit_point(
                    &mut ir,
                    cadmpeg_ir::topology::Point::new(
                        cadmpeg_ir::ids::PointId::mint("test:model:entity#point")
                            .expect("identity grammar"),
                        cadmpeg_ir::features::geometry::FinitePoint3::new(position)
                            .expect("finite point fixture"),
                        None,
                    ),
                )
        }?;
        Ok(ir)
    }

    #[test]
    fn model_points_of_an_inch_model_are_converted_to_millimetres() {
        let ir =
            model_point_ir(Point3::new(1.0, -2.0, 0.5)).expect("valid millimeter point admission");
        assert_point3(ir.geometry.points[0].position().get(), [25.4, -50.8, 12.7]);
    }

    #[test]
    fn a_model_point_that_overflows_in_millimetres_is_refused() {
        let error = model_point_ir(Point3::new(0.0, f64::MAX, 0.0))
            .expect_err("an overflowing point has no position")
            .to_string();
        assert!(
            error.contains("scaled model point must be finite"),
            "{error}"
        );
    }

    #[test]
    fn rejects_nurbs_unit_overflow_without_committing_nonfinite_poles() {
        let curve_id = cadmpeg_ir::ids::CurveId::mint("test:model:entity#overflow-curve")
            .expect("identity grammar");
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
                    cadmpeg_ir::geometry::Curve {
                        parameter_range: None,
                        id: curve_id,
                        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)),
                        source_object: None,
                        native_ref: None,
                    },
                )
        })
        .expect_err("overflow must refuse");
        assert!(matches!(error, CodecError::NotImplemented(_)));
        assert!(ir.geometry.curves.is_empty());
    }

    #[test]
    // These checked constructors must accept the explicit test fixtures.
    fn scales_procedural_model_lengths_and_cache_tolerances() {
        let mut ir = CadIr::empty();
        let mut source_carriers =
            crate::decode::source_carriers::SourceUnitCarriers::new(Some(positive(25.4)));
        let surface_id = cadmpeg_ir::ids::SurfaceId::mint("test:model:entity#surface")
            .expect("identity grammar");
        crate::decode::with_service_context(|ctx| {
            source_carriers.admit_surface(
                ctx,
                &mut ir,
                cadmpeg_ir::geometry::Surface {
                    id: surface_id.clone(),
                    geometry: cadmpeg_ir::geometry::SurfaceGeometry::Solved(
                        SolvedSurfaceGeometry::Unknown { record: None },
                    ),
                    source_object: None,
                    native_ref: None,
                },
            )
        })
        .expect("surface admission");
        let mut surface_definition =
            cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::Extrusion(
                cadmpeg_ir::geometry::surface_payloads::ExtrusionSurfaceConstruction::try_new(
                    cadmpeg_ir::ids::CurveId::mint("test:model:entity#directrix")
                        .expect("identity grammar"),
                    Some([1.0, 2.0]),
                    Vector3::new(1.0, 2.0, 3.0),
                    Some(Point3::new(4.0, 5.0, 6.0)),
                    cadmpeg_ir::geometry::legacy_cache::CacheContract::from_form(None),
                )
                .unwrap(),
            );
        surface_definition
            .set_legacy_cache(Some(
                cadmpeg_ir::geometry::legacy_cache::LegacyCache::try_new(7.0).unwrap(),
            ))
            .unwrap();
        let surface = cadmpeg_ir::geometry::ProceduralSurface::new(
            cadmpeg_ir::ids::ProceduralSurfaceId::mint("test:model:entity#surface-construction")
                .expect("identity grammar"),
            surface_definition,
            Some(
                cadmpeg_ir::geometry::RecordBounds::try_new([Some(8.0), None, Some(9.0), None])
                    .unwrap(),
            ),
        );
        source_carriers
            .admit_procedural_surface(&mut ir, &surface_id, surface)
            .expect("surface construction admission");
        let curve_id =
            cadmpeg_ir::ids::CurveId::mint("test:model:entity#curve").expect("identity grammar");
        crate::decode::with_service_context(|ctx| {
            source_carriers.admit_curve(
                ctx,
                &mut ir,
                cadmpeg_ir::geometry::Curve {
                    parameter_range: None,
                    id: curve_id.clone(),
                    geometry: cadmpeg_ir::geometry::CurveGeometry::Solved(
                        SolvedCurveGeometry::Unknown { record: None },
                    ),
                    source_object: None,
                    native_ref: None,
                },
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
            cadmpeg_ir::ids::ProceduralCurveId::mint("test:model:entity#curve-construction")
                .expect("identity grammar"),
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
            parameter_interval.map(cadmpeg_ir::units::FiniteVector::get),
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

    /// The length scale is any finite positive value the file states, so a
    /// finite extrusion direction or sum basepoint can overflow; the rebuilt
    /// payload refuses it with the construction's own text.
    #[test]
    // These checked constructors must accept the explicit test fixtures.
    fn scaled_procedural_vectors_that_overflow_are_refused() {
        let directrix = cadmpeg_ir::ids::CurveId::mint("test:model:entity#directrix")
            .expect("identity grammar");
        let payloads = [
            (
                cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::Extrusion(
                    cadmpeg_ir::geometry::surface_payloads::ExtrusionSurfaceConstruction::try_new(
                        directrix.clone(),
                        None,
                        Vector3::new(f64::MAX, 0.0, 0.0),
                        None,
                        cadmpeg_ir::geometry::legacy_cache::CacheContract::from_form(None),
                    )
                    .unwrap(),
                ),
                "Extrusion.direction is not finite",
            ),
            (
                cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::Extrusion(
                    cadmpeg_ir::geometry::surface_payloads::ExtrusionSurfaceConstruction::try_new(
                        directrix.clone(),
                        None,
                        Vector3::new(1.0, 0.0, 0.0),
                        Some(Point3::new(0.0, f64::MAX, 0.0)),
                        cadmpeg_ir::geometry::legacy_cache::CacheContract::from_form(None),
                    )
                    .unwrap(),
                ),
                "Extrusion.native_position is not finite",
            ),
            (
                cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::Sum(
                    cadmpeg_ir::geometry::surface_payloads::SumSurfaceConstruction::try_new(
                        directrix.clone(),
                        directrix,
                        Vector3::new(0.0, 0.0, -f64::MAX),
                        cadmpeg_ir::geometry::legacy_cache::CacheContract::from_form(None),
                    )
                    .unwrap(),
                ),
                "sum basepoint must be finite",
            ),
        ];
        for (definition, refusal) in payloads {
            let mut ir = CadIr::empty();
            let mut source_carriers =
                crate::decode::source_carriers::SourceUnitCarriers::new(Some(positive(25.4)));
            let surface_id = cadmpeg_ir::ids::SurfaceId::mint("test:model:entity#surface")
                .expect("identity grammar");
            ir.geometry.surfaces.push(cadmpeg_ir::geometry::Surface {
                id: surface_id.clone(),
                geometry: cadmpeg_ir::geometry::SurfaceGeometry::Solved(
                    SolvedSurfaceGeometry::Unknown { record: None },
                ),
                source_object: None,
                native_ref: None,
            });
            let surface = cadmpeg_ir::geometry::ProceduralSurface::new(
                cadmpeg_ir::ids::ProceduralSurfaceId::mint(
                    "test:model:entity#surface-construction",
                )
                .expect("identity grammar"),
                definition,
                None,
            );
            let error = source_carriers
                .admit_procedural_surface(&mut ir, &surface_id, surface)
                .expect_err("an overflowing scaled vector has no payload")
                .to_string();
            assert!(error.contains(refusal), "{error}");
        }
    }

    #[test]
    fn scales_pcurve_coordinates_per_surface_axis() {
        let mut geometry = PcurveGeometry::Line(
            cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(
                Point2::new(1.0, 2.0),
                Point2::new(3.0, 4.0),
            )
            .expect("valid LinePcurve fixture"),
        );

        assert!(geometry.try_scale_coordinates([25.4, 1.0]).is_ok());
        let PcurveGeometry::Line(line_pcurve) = geometry else {
            panic!("test pcurve changed family");
        };
        let origin = line_pcurve.origin().as_raw();
        let direction = line_pcurve.direction().as_raw();
        assert_point2(*origin, [25.4, 2.0]);
        assert_point2(*direction, [76.2, 4.0]);
    }

    #[test]
    fn scales_analytic_surface_and_curve_without_scaling_directions() {
        let mut surface = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
            cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
                Point3::new(1.0, 2.0, 3.0),
                cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0),
                cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
                4.0,
            )
            .expect("valid CylinderSurface fixture"),
        ));
        let mut curve = CurveGeometry::Solved(SolvedCurveGeometry::Circle(
            cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
                Point3::new(2.0, 3.0, 4.0),
                cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0),
                cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
                5.0,
            )
            .expect("valid CircleCurve fixture"),
        ));

        let SurfaceGeometry::Solved(surface_solved) = &mut surface else {
            panic!("test surface changed family");
        };
        crate::decode::with_service_context(|ctx| {
            scale_surface_geometry(ctx, surface_solved, positive(25.4))
        })
        .expect("finite surface scaling");
        let CurveGeometry::Solved(curve_solved) = &mut curve else {
            panic!("test curve changed family");
        };
        crate::decode::with_service_context(|ctx| {
            scale_curve_geometry(ctx, curve_solved, positive(25.4))
        })
        .expect("finite curve scaling");

        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder_surface)) = surface
        else {
            panic!("test surface changed family");
        };
        let origin = cylinder_surface.origin().get();
        let axis = cylinder_surface.frame().axis().as_raw();
        let radius = cylinder_surface.radius().get();
        assert_point3(origin, [25.4, 50.8, 76.2]);
        assert_eq!(*axis, cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0));
        assert_close(radius, 101.6);
        let CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle_curve)) = curve else {
            panic!("test curve changed family");
        };
        let center = circle_curve.center().get();
        let axis = circle_curve.frame().axis().as_raw();
        let radius = circle_curve.radius().get();
        assert_point3(center, [50.8, 76.2, 101.6]);
        assert_eq!(*axis, cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0));
        assert_close(radius, 127.0);
    }

    fn assert_close(actual: f64, expected: f64) {
        assert!((actual - expected).abs() <= EPS_UNIT_SCALE);
    }

    fn assert_point2(actual: Point2, expected: [f64; 2]) {
        assert_close(actual.u, expected[0]);
        assert_close(actual.v, expected[1]);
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

    fn assert_scaling_malformed(result: Result<(), CodecError>, text: &str) {
        assert!(matches!(result, Err(CodecError::Malformed(message)) if message == text));
    }

    #[test]
    fn scalar_scaling_refusals_name_each_failure() {
        assert_scaling_malformed(
            super::scale_length(&mut Length::new(f64::MAX).expect("length"), positive(2.0)),
            "Creo scaled length must be finite",
        );
        assert_scaling_malformed(
            super::scale_positive_length(&mut positive_length(f64::MAX), positive(2.0)),
            "Creo scaled length must be positive and finite",
        );
        assert_scaling_malformed(
            super::scale_nonzero_length(
                &mut cadmpeg_ir::scalar::NonZeroLength::new(f64::MAX).expect("length"),
                positive(2.0),
            ),
            "Creo scaled length must be finite and nonzero",
        );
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
                Box::new(SolvedSurfaceGeometry::Plane(
                    cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                        Point3::new(0.0, 0.0, 0.0),
                        Vector3::new(0.0, 0.0, 1.0),
                        Vector3::new(1.0, 0.0, 0.0),
                    )
                    .expect("plane"),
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
}
