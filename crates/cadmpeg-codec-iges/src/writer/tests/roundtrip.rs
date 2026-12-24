// SPDX-License-Identifier: Apache-2.0
//! Lossless write round-trip invariant over the committed IGES fixtures.
//!
//! An export whose report carries no losses must decode back to an IR that
//! [`cadmpeg_ir::diff`] reports as empty against the pre-write document.
use cadmpeg_test_support::{edit, EditableDecodeResult};

use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry};

use cadmpeg_ir::codec::write::target::TargetRequest;
use std::io::Cursor;

use super::super::records::TopologyIndex;
use super::write_at;
use crate::test_support::decode;
use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::ProceduralSurface;
use cadmpeg_ir::ids::SurfaceId;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::SourceFidelity;
use cadmpeg_test_support::golden::Harness;

use crate::test_support::test_curves_and_surfaces::polynomial_nurbs_curve_file;
use crate::test_support::test_procedural_surfaces::cacheless_line_tabulated_surface_file;
use crate::test_support::test_surface_fixtures::{
    degree_zero_nurbs_surface_file, hyperbola_surface_of_revolution_file,
    line_surface_of_revolution_file, multispan_degree_zero_nurbs_surface_file,
    tabulated_hyperbola_file, trimmed_surface_of_revolution_file,
};
use crate::test_support::test_tabulated_surfaces::{
    placed_tabulated_hyperbola_file, placed_tabulated_line_file,
};
use crate::{IgesCodec, IgesVersion};

/// Extension of the committed fixture inputs (matches `golden_tests`).
const FIXTURE_EXTENSION: &str = "igs";

/// Crate-relative regeneration hint used by the shared harness constructor.
const REGENERATE: &str = "UPDATE_GOLDEN=1 cargo test -p cadmpeg-codec-iges golden";

fn harness() -> Harness {
    Harness::new(env!("CARGO_MANIFEST_DIR"), FIXTURE_EXTENSION, REGENERATE)
}

fn construction_owns_surface(
    ir: &CadIr,
    construction: &ProceduralSurface,
    surface: &SurfaceId,
) -> bool {
    ir.geometry.procedural_surface_owner(&construction.id) == Some(surface)
}

fn surface_construction<'a>(ir: &'a CadIr, surface: &SurfaceId) -> Option<&'a ProceduralSurface> {
    ir.geometry
        .procedural_surfaces
        .iter()
        .find(|construction| construction_owns_surface(ir, construction, surface))
}

/// Asserts that `decoded` projects every entity and that its neutral model is
/// valid.
#[track_caller]
fn assert_projected_and_valid(decoded: &DecodeResult, version: IgesVersion) {
    assert!(
        decoded
            .report()
            .losses
            .iter()
            .all(|loss| loss.code != crate::loss::IgesLossCode::EntityNotProjected.kind()),
        "{version:?}: {:#?}",
        decoded.report().losses
    );
    let validation =
        cadmpeg_ir::validate_neutral(decoded.ir()).expect("validate the neutral model");
    assert!(
        validation.is_ok(),
        "{version:?}: {:#?}",
        validation.findings
    );
}

/// A construction of one swept kind, with the parameter interval it states.
struct Swept(Option<[f64; 2]>);

/// A construction as one swept kind, and `None` for every other kind.
type SweptKind = fn(&ProceduralSurfaceDefinition) -> Option<Swept>;

fn extrusion(definition: &ProceduralSurfaceDefinition) -> Option<Swept> {
    match definition {
        ProceduralSurfaceDefinition::Extrusion(payload) => Some(Swept(
            payload
                .parameter_interval()
                .map(cadmpeg_ir::units::FiniteVector::get),
        )),
        _ => None,
    }
}

fn revolution(definition: &ProceduralSurfaceDefinition) -> Option<Swept> {
    match definition {
        ProceduralSurfaceDefinition::Revolution(payload) => {
            Some(Swept(payload.parameter_interval().map(
                cadmpeg_ir::topology::IncreasingParameterInterval::endpoints,
            )))
        }
        _ => None,
    }
}

/// The points of the first swept surface of `decoded` that `kind` accepts, at
/// each `(fraction, v)` of its own parameter interval.
#[track_caller]
fn sweep_points(decoded: &DecodeResult, kind: SweptKind, samples: &[(f64, f64)]) -> Vec<Point3> {
    let ir = decoded.ir();
    let surface = ir
        .geometry
        .surfaces
        .iter()
        .find(|surface| {
            ir.geometry.procedural_surfaces.iter().any(|procedural| {
                construction_owns_surface(ir, procedural, &surface.id)
                    && kind(procedural.definition()).is_some()
            })
        })
        .unwrap_or_else(|| panic!("no swept surface; losses={:#?}", decoded.report().losses));
    let range = surface_construction(ir, &surface.id)
        .and_then(|procedural| kind(procedural.definition())?.0)
        .expect("the swept surface states its parameter interval");
    let index = cadmpeg_ir::index::ModelIndex::build(ir);
    samples
        .iter()
        .map(|&(fraction, v)| {
            cadmpeg_ir::eval::model_surface_point_by_id(
                cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
                &index,
                &surface.id,
                range[0] + fraction * (range[1] - range[0]),
                v,
            )
            .expect("the swept surface evaluates")
            .get()
        })
        .collect()
}

/// Asserts that the swept surfaces of `original` and `round_trip` agree within
/// `tolerance` at each `(fraction, v)`.
#[track_caller]
fn assert_sweeps_agree(
    original: &DecodeResult,
    round_trip: &DecodeResult,
    kind: SweptKind,
    samples: &[(f64, f64)],
    tolerance: f64,
    version: IgesVersion,
) {
    for (source_point, round_point) in sweep_points(original, kind, samples)
        .into_iter()
        .zip(sweep_points(round_trip, kind, samples))
    {
        assert!(
            source_point.distance(round_point) < tolerance,
            "{version:?}: source={source_point:?} round_trip={round_point:?}"
        );
    }
}

fn try_lossless_round_trip(
    stem: &str,
    original: &CadIr,
    ir: &CadIr,
    fidelity: Option<&SourceFidelity>,
) -> bool {
    let Ok(plan) = Encoder::plan(
        &IgesCodec,
        EncodeInput::new(ir, fidelity).with_target(TargetRequest::Explicit(
            IgesVersion::V5_3.descriptor().id.as_str(),
        )),
    ) else {
        return false;
    };
    let mut produced = Vec::new();
    let Ok(report) = plan.write_to(&mut produced) else {
        return false;
    };
    if !report.losses.is_empty() {
        return false;
    }
    let round_trip = IgesCodec
        .decode(&mut Cursor::new(produced), &DecodeOptions::default())
        .unwrap_or_else(|e| panic!("{stem}: written file failed to decode: {e}"));
    let validation =
        cadmpeg_ir::validate_neutral(round_trip.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "{stem}: {:#?}", validation.findings);
    let d = cadmpeg_ir::diff::diff(original, round_trip.ir());
    assert!(d.is_empty(), "{stem}: no-loss export drifted: {d:#?}");
    true
}

#[test]
fn lossless_exports_round_trip_to_identical_ir() {
    let harness = harness();
    let mut written_any = false;
    for (stem, bytes) in harness.fixture_inputs() {
        let Ok(decoded) =
            IgesCodec.decode(&mut Cursor::new(bytes.clone()), &DecodeOptions::default())
        else {
            continue;
        };
        let decoded = EditableDecodeResult::from(decoded);
        if try_lossless_round_trip(&stem, decoded.ir(), decoded.ir(), None)
            || try_lossless_round_trip(
                &stem,
                decoded.ir(),
                decoded.ir(),
                Some(decoded.source_fidelity()),
            )
        {
            written_any = true;
        }
    }
    assert!(
        written_any,
        "no fixture took the lossless write path — test is vacuous"
    );
}

#[test]
fn semantic_writer_emits_type120_for_cacheless_hyperbola_revolution() {
    for version in [IgesVersion::V4_0, IgesVersion::V5_0, IgesVersion::V5_3] {
        assert_type120_round_trip(version);
    }
}

#[test]
fn semantic_writer_round_trips_a_normalized_line_generatrix() {
    const EPS_LINE_REVOLUTION_ROUND_TRIP: f64 = 1.0e-10;

    for version in [IgesVersion::V4_0, IgesVersion::V5_0, IgesVersion::V5_3] {
        let original = decode(line_surface_of_revolution_file());
        let (report, produced) = write_at(original.ir(), version);
        assert!(
            report.losses.iter().all(|loss| {
                loss.code.taxonomy()
                    != cadmpeg_ir::report::loss::LossTaxonomy::GeometryNotTransferred
            }),
            "{version:?}: {:#?}",
            report.losses
        );
        let round_trip = decode(produced);
        let procedural = round_trip
            .ir()
            .geometry
            .procedural_surfaces
            .iter()
            .find(|procedural| {
                matches!(
                    procedural.definition(),
                    cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::Revolution(_)
                )
            })
            .expect("line revolution construction");
        let cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::Revolution(
            definition_payload_0,
        ) = procedural.definition()
        else {
            panic!("expected a revolution definition");
        };
        let Some(parameter_interval) = &definition_payload_0
            .parameter_interval()
            .map(cadmpeg_ir::topology::IncreasingParameterInterval::endpoints)
        else {
            panic!("expected a revolution definition");
        };
        assert_eq!(*parameter_interval, [0.0, 1.0]);
        let source_surface = original
            .ir()
            .geometry
            .surfaces
            .iter()
            .find(|surface| {
                original
                    .ir()
                    .geometry
                    .procedural_surfaces
                    .iter()
                    .any(|procedural| {
                        construction_owns_surface(original.ir(), procedural, &surface.id)
                            && matches!(
                                procedural.definition(),
                                cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::Revolution(_)
                            )
                    })
            })
            .expect("source line revolution surface");
        let source_carrier_end = surface_construction(original.ir(), &source_surface.id)
            .and_then(cadmpeg_ir::geometry::ProceduralSurface::record_bounds)
            .map(cadmpeg_ir::geometry::RecordBounds::get)
            .and_then(|bounds| bounds[1])
            .expect("source line carrier interval");
        let round_carrier_end = procedural
            .record_bounds()
            .map(cadmpeg_ir::geometry::RecordBounds::get)
            .and_then(|bounds| bounds[1])
            .expect("round-trip line carrier interval");
        assert!((source_carrier_end - round_carrier_end).abs() < EPS_LINE_REVOLUTION_ROUND_TRIP);
        let round_surface = round_trip
            .ir()
            .geometry
            .surfaces
            .iter()
            .find(|surface| construction_owns_surface(round_trip.ir(), procedural, &surface.id))
            .expect("round-trip revolution surface");
        let source_index = cadmpeg_ir::index::ModelIndex::build(original.ir());
        let round_index = cadmpeg_ir::index::ModelIndex::build(round_trip.ir());
        let source_point = cadmpeg_ir::eval::model_surface_point_by_id(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            &source_index,
            &source_surface.id,
            1.0,
            0.7,
        )
        .expect("source line revolution evaluates")
        .get();
        let round_point = cadmpeg_ir::eval::model_surface_point_by_id(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            &round_index,
            &round_surface.id,
            1.0,
            0.7,
        )
        .expect("round-trip line revolution evaluates")
        .get();
        assert!(
            source_point.distance(round_point) < EPS_LINE_REVOLUTION_ROUND_TRIP,
            "{version:?}"
        );
        let validation =
            cadmpeg_ir::validate_neutral(round_trip.ir()).expect("validate the neutral model");
        assert!(
            validation.is_ok(),
            "{version:?}: {:#?}",
            validation.findings
        );
    }
}

#[test]
fn semantic_writer_round_trips_a_normalized_line_directrix() {
    const EPS_LINE_EXTRUSION_ROUND_TRIP: f64 = 1.0e-10;

    for version in [IgesVersion::V4_0, IgesVersion::V5_0, IgesVersion::V5_3] {
        let original = decode(cacheless_line_tabulated_surface_file());
        let source_surface = original
            .ir()
            .geometry
            .surfaces
            .iter()
            .find(|surface| {
                original
                    .ir()
                    .geometry
                    .procedural_surfaces
                    .iter()
                    .any(|procedural| {
                        construction_owns_surface(original.ir(), procedural, &surface.id)
                            && matches!(
                                procedural.definition(),
                                cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::Extrusion(_)
                            )
                    })
            })
            .expect("source line extrusion surface");
        let source_procedural = surface_construction(original.ir(), &source_surface.id)
            .expect("source line extrusion construction");
        let source_carrier_end = source_procedural
            .record_bounds()
            .map(cadmpeg_ir::geometry::RecordBounds::get)
            .and_then(|bounds| bounds[1])
            .expect("source line carrier interval");
        let (report, produced) = write_at(original.ir(), version);
        assert!(
            report.losses.iter().all(|loss| loss.code.taxonomy()
                != cadmpeg_ir::report::loss::LossTaxonomy::GeometryNotTransferred),
            "{version:?}: {:#?}",
            report.losses
        );
        let round_trip = decode(produced);
        let round_procedural = round_trip
            .ir()
            .geometry
            .procedural_surfaces
            .iter()
            .find(|procedural| {
                matches!(
                    procedural.definition(),
                    cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::Extrusion(_)
                )
            })
            .expect("round-trip line extrusion construction");
        let round_carrier_end = round_procedural
            .record_bounds()
            .map(cadmpeg_ir::geometry::RecordBounds::get)
            .and_then(|bounds| bounds[1])
            .expect("round-trip line carrier interval");
        assert!((source_carrier_end - round_carrier_end).abs() < EPS_LINE_EXTRUSION_ROUND_TRIP);
        let cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::Extrusion(
            definition_payload_0,
        ) = round_procedural.definition()
        else {
            panic!("expected an extrusion definition");
        };
        let Some(parameter_interval) = &definition_payload_0.parameter_interval() else {
            panic!("expected an extrusion definition");
        };
        assert_eq!(parameter_interval.get(), [0.0, 1.0]);
        let round_surface = round_trip
            .ir()
            .geometry
            .surfaces
            .iter()
            .find(|surface| {
                construction_owns_surface(round_trip.ir(), round_procedural, &surface.id)
            })
            .expect("round-trip extrusion surface");
        let source_index = cadmpeg_ir::index::ModelIndex::build(original.ir());
        let round_index = cadmpeg_ir::index::ModelIndex::build(round_trip.ir());
        let source_point = cadmpeg_ir::eval::model_surface_point_by_id(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            &source_index,
            &source_surface.id,
            source_carrier_end * 0.5,
            0.25,
        )
        .expect("source line extrusion evaluates")
        .get();
        let round_point = cadmpeg_ir::eval::model_surface_point_by_id(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            &round_index,
            &round_surface.id,
            round_carrier_end * 0.5,
            0.25,
        )
        .expect("round-trip line extrusion evaluates")
        .get();
        assert!(
            source_point.distance(round_point) < EPS_LINE_EXTRUSION_ROUND_TRIP,
            "{version:?}"
        );
        let validation =
            cadmpeg_ir::validate_neutral(round_trip.ir()).expect("validate the neutral model");
        assert!(
            validation.is_ok(),
            "{version:?}: {:#?}",
            validation.findings
        );
    }
}

#[test]
fn semantic_writer_maps_a_normalized_line_generatrix_pcurve_to_source_domain() {
    const EPS_PCURVE_SOURCE_DOMAIN: f64 = 1.0e-12;
    test_ctx!(ctx);

    let mut original = decode(trimmed_surface_of_revolution_file()).ir().clone();
    for surface in &mut original.geometry.surfaces {
        if let SurfaceGeometry::Procedural { cache, .. } = &mut surface.geometry {
            *cache = None;
        }
    }
    let pcurve = original
        .geometry
        .pcurves
        .first()
        .expect("procedural line generatrix pcurve");
    let source = super::super::source_pcurve(&ctx, &TopologyIndex::new(&original), pcurve)
        .expect("procedural pcurve source-domain mapping");
    let cadmpeg_ir::geometry::pcurve::PcurveGeometry::Nurbs { nurbs } = &source.geometry else {
        panic!("expected a NURBS source pcurve");
    };
    assert!((nurbs.control_points()[0].u - 0.5).abs() < EPS_PCURVE_SOURCE_DOMAIN);
    assert!((nurbs.control_points()[0].v - 0.3).abs() < EPS_PCURVE_SOURCE_DOMAIN);

    let mut source_without_record_bounds = original.clone();
    for procedural in &mut source_without_record_bounds.geometry.procedural_surfaces {
        {
            let replacement: Option<[Option<f64>; 4]> = None;
            edit::replace(procedural, |previous| {
                replacement
                    .map(cadmpeg_ir::geometry::RecordBounds::try_from)
                    .transpose()
                    .map(|bounds| {
                        cadmpeg_ir::geometry::ProceduralSurface::new(
                            previous.id.clone(),
                            previous.definition().clone(),
                            bounds,
                        )
                    })
            })
        }
        .expect("clearing record bounds");
    }
    let pcurve = source_without_record_bounds
        .geometry
        .pcurves
        .first()
        .expect("procedural line generatrix pcurve without record bounds");
    let source = super::super::source_pcurve(
        &ctx,
        &TopologyIndex::new(&source_without_record_bounds),
        pcurve,
    )
    .expect("derive the line carrier interval from its edge");
    let cadmpeg_ir::geometry::pcurve::PcurveGeometry::Nurbs { nurbs } = &source.geometry else {
        panic!("expected a NURBS source pcurve");
    };
    assert!((nurbs.control_points()[0].u - 0.5).abs() < EPS_PCURVE_SOURCE_DOMAIN);
    assert!((nurbs.control_points()[0].v - 0.3).abs() < EPS_PCURVE_SOURCE_DOMAIN);
}

#[test]
fn semantic_writer_round_trips_a_degree_zero_bspline_curve() {
    let original = decode(polynomial_nurbs_curve_file(
        b"126,0,0,0,1,1,0,0,1,1,1,2,3,0,1;",
    ));

    for version in [IgesVersion::V4_0, IgesVersion::V5_0, IgesVersion::V5_3] {
        let (report, produced) = write_at(original.ir(), version);
        assert!(
            report.losses.iter().all(|loss| loss.code.taxonomy()
                != cadmpeg_ir::report::loss::LossTaxonomy::GeometryNotTransferred),
            "{version:?}: {:#?}",
            report.losses
        );

        let round_trip = decode(produced);
        let Some(SolvedCurveGeometry::Nurbs(nurbs)) =
            round_trip.ir().geometry.curves[0].geometry.solved()
        else {
            panic!("{version:?}: expected a NURBS carrier");
        };
        assert_eq!(nurbs.degree(), 0, "{version:?}");
        assert_eq!(nurbs.control_points().len(), 1, "{version:?}");
        assert_eq!(
            round_trip.ir().geometry.curves[0].geometry,
            original.ir().geometry.curves[0].geometry,
            "{version:?}"
        );
        assert_eq!(
            round_trip.ir().geometry.edges[0]
                .param_range()
                .map(cadmpeg_ir::units::FiniteVector::get),
            Some([0.0, 1.0])
        );
        assert_projected_and_valid(&round_trip, version);
    }
}

fn assert_degree_zero_surface_round_trip(input: Vec<u8>, expected_counts: (usize, usize)) {
    let original = decode(input);

    for version in [IgesVersion::V4_0, IgesVersion::V5_0, IgesVersion::V5_3] {
        let (report, produced) = write_at(original.ir(), version);
        assert!(
            report.losses.iter().all(|loss| loss.code.taxonomy()
                != cadmpeg_ir::report::loss::LossTaxonomy::GeometryNotTransferred),
            "{version:?}: {:#?}",
            report.losses
        );

        let round_trip = decode(produced);
        let Some(SolvedSurfaceGeometry::Nurbs(surface)) =
            round_trip.ir().geometry.surfaces[0].geometry.solved()
        else {
            panic!("{version:?}: expected a NURBS surface carrier");
        };
        assert_eq!(
            (surface.u_degree(), surface.v_degree()),
            (0, 0),
            "{version:?}"
        );
        assert_eq!(
            (surface.u_count(), surface.v_count()),
            expected_counts,
            "{version:?}"
        );
        assert_eq!(
            round_trip.ir().geometry.surfaces[0].geometry,
            original.ir().geometry.surfaces[0].geometry,
            "{version:?}"
        );
        assert_projected_and_valid(&round_trip, version);
    }
}

#[test]
fn semantic_writer_round_trips_a_degree_zero_bspline_surface() {
    assert_degree_zero_surface_round_trip(degree_zero_nurbs_surface_file(), (1, 1));
}

#[test]
fn semantic_writer_round_trips_a_multispan_degree_zero_bspline_surface() {
    assert_degree_zero_surface_round_trip(multispan_degree_zero_nurbs_surface_file(), (2, 1));
}

#[test]
fn semantic_writer_emits_type122_for_cacheless_hyperbola_extrusion() {
    const EPS_EXTRUSION_ROUND_TRIP: f64 = 1.0e-10;

    for version in [IgesVersion::V4_0, IgesVersion::V5_0, IgesVersion::V5_3] {
        let original = decode(tabulated_hyperbola_file());
        let (report, produced) = write_at(original.ir(), version);
        assert!(
            report.losses.iter().all(|loss| {
                loss.code != crate::loss::IgesLossCode::ProceduralReduced.kind()
                    && loss.code.taxonomy()
                        != cadmpeg_ir::report::loss::LossTaxonomy::GeometryNotTransferred
            }),
            "{version:?}: {:#?}",
            report.losses
        );
        let round_trip = decode(produced);
        assert!(
            round_trip
                .ir()
                .native
                .namespace_any("iges")
                .and_then(|namespace| namespace.arenas().get("entities"))
                .is_some_and(|entities| {
                    entities.iter().any(|entity| {
                        entity.field("entity_type").and_then(|value| value.as_i64()) == Some(122)
                    })
                }),
            "{version:?}: output has no Type 122 entity"
        );
        assert_sweeps_agree(
            &original,
            &round_trip,
            extrusion,
            &[(0.25, 1.0), (0.75, 1.0)],
            EPS_EXTRUSION_ROUND_TRIP,
            version,
        );
        assert_projected_and_valid(&round_trip, version);
    }
}

#[test]
fn semantic_writer_round_trips_a_placed_type122_directrix() {
    const EPS_PLACED_EXTRUSION_ROUND_TRIP: f64 = 1.0e-10;

    for version in [IgesVersion::V4_0, IgesVersion::V5_0, IgesVersion::V5_3] {
        let original = decode(placed_tabulated_hyperbola_file());
        let (report, produced) = write_at(original.ir(), version);
        assert!(
            report.losses.iter().all(|loss| {
                loss.code != crate::loss::IgesLossCode::ProceduralReduced.kind()
                    && loss.code.taxonomy()
                        != cadmpeg_ir::report::loss::LossTaxonomy::GeometryNotTransferred
            }),
            "{version:?}: {:#?}",
            report.losses
        );
        let round_trip = decode(produced);
        assert_sweeps_agree(
            &original,
            &round_trip,
            extrusion,
            &[(0.25, 1.0), (0.5, 1.0), (0.75, 1.0)],
            EPS_PLACED_EXTRUSION_ROUND_TRIP,
            version,
        );
        assert_projected_and_valid(&round_trip, version);
    }
}

#[test]
fn semantic_writer_writes_a_placed_nurbs_type122_directrix() {
    for version in [IgesVersion::V4_0, IgesVersion::V5_0, IgesVersion::V5_3] {
        let original = decode(placed_tabulated_line_file());
        let (report, produced) = write_at(original.ir(), version);
        // The Type 128 output has no directrix, so the physically dependent
        // source directrix has no written parent.
        let withheld = report
            .losses
            .iter()
            .filter(|loss| {
                loss.code.taxonomy()
                    == cadmpeg_ir::report::loss::LossTaxonomy::GeometryNotTransferred
            })
            .collect::<Vec<_>>();
        assert_eq!(withheld.len(), 1);
        assert_eq!(
            withheld[0].code,
            crate::loss::IgesLossCode::WriterSupportGeometryNotRepresented.kind()
        );
        let round_trip = decode(produced);
        assert!(
            round_trip
                .ir()
                .geometry
                .surfaces
                .iter()
                .any(|surface| matches!(
                    surface.geometry.solved(),
                    Some(SolvedSurfaceGeometry::Nurbs(_))
                )),
            "{version:?}: no NURBS tabulated surface"
        );
        assert_projected_and_valid(&round_trip, version);
    }
}

fn assert_type120_round_trip(version: IgesVersion) {
    const EPS_REVOLUTION_ROUND_TRIP: f64 = 1.0e-10;

    let original = decode(hyperbola_surface_of_revolution_file());
    let (report, produced) = write_at(original.ir(), version);
    assert!(
        report
            .losses
            .iter()
            .all(|loss| loss.code != crate::loss::IgesLossCode::ProceduralReduced.kind()),
        "{version:?}: {:#?}",
        report.losses
    );
    let round_trip = decode(produced);
    assert_eq!(
        round_trip
            .report()
            .dialects()
            .expect("Type 120 output has a dialect declaration")
            .primary()
            .declared()["effective_version"],
        version.name()
    );
    assert_sweeps_agree(
        &original,
        &round_trip,
        revolution,
        &[(0.25, 0.0), (0.75, 0.7)],
        EPS_REVOLUTION_ROUND_TRIP,
        version,
    );
    assert!(
        round_trip
            .report()
            .losses
            .iter()
            .all(|loss| loss.code != crate::loss::IgesLossCode::EntityNotProjected.kind()),
        "{:#?}",
        round_trip.report().losses
    );
}
