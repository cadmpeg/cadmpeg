// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::decode::{DecodeContext, DecodePolicy, View};
use cadmpeg_core::serde_erase::json;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{CodecBackend, Confidence, DecodeOptions, DecodeResult, Decoded, FormatId};
use cadmpeg_ir::examples::unit_cube;
use cadmpeg_ir::test_support::codec::{add_procedural_curve, decoded, deep_line, given_up};
use cadmpeg_ir::CadIr;
use cadmpeg_ir::Codec;
use cadmpeg_ir::ContainerSummary;
use std::io::Cursor;

struct CyclicModelCodec;

impl CodecBackend for CyclicModelCodec {
    const FORMAT: FormatId = cadmpeg_ir::format_id!("test");

    fn detect_impl(
        &self,
        _ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        _prefix: cadmpeg_core::decode::View<'_>,
    ) -> Result<Confidence, cadmpeg_core::CodecError> {
        Ok(Confidence::No)
    }

    fn inspect_impl(
        &self,
        _ctx: &DecodeContext<'_>,
        _root: View<'_>,
    ) -> Result<ContainerSummary, CodecError> {
        panic!("the cyclic decode test does not inspect")
    }

    fn decode_impl(
        &self,
        _ctx: &DecodeContext<'_>,
        _token: cadmpeg_ir::native::NativeToken,
        _root: View<'_>,
    ) -> Result<Decoded, CodecError> {
        Ok(decoded(
            cadmpeg_ir::test_support::evaluation_cycles::cyclic_model().0,
        ))
    }
}

#[test]
fn sealed_decode_keeps_a_cyclic_model_and_validation_reports_the_cycle() {
    let (_, curve, surface) = cadmpeg_ir::test_support::evaluation_cycles::cyclic_model();
    let result = CyclicModelCodec
        .decode(
            &mut Cursor::new(vec![1u8, 2, 3, 4]),
            &DecodeOptions::default(),
        )
        .expect("a cycle between records does not refuse the decode");
    assert_eq!(result.ir().geometry.curves.len(), 1);
    assert_eq!(result.ir().geometry.surfaces.len(), 2);
    let report =
        crate::validate::validate_neutral(result.ir()).expect("validate the decoded model");
    let expected = format!("malformed curve/surface reference cycle: {curve}, {surface}");
    assert!(report
        .findings
        .iter()
        .any(|finding| finding.entity.as_deref() == Some(curve.as_str())
            && finding.message == expected));
}

fn deep_pcurve() -> cadmpeg_ir::geometry::pcurve::PcurveGeometry {
    use cadmpeg_ir::geometry::pcurve::{LinePcurve, PcurveGeometry, PlacedPcurve};
    (0..cadmpeg_ir::bounds::MAX_DOCUMENT_DEPTH).fold(
        PcurveGeometry::Line(LinePcurve::U_AXIS),
        |basis, _| {
            PcurveGeometry::Transformed(
                PlacedPcurve::try_new(
                    Box::new(basis),
                    cadmpeg_ir::transform::Transform2::identity(),
                )
                .unwrap(),
            )
        },
    )
}

fn add_procedural_surface(
    ir: &mut CadIr,
    key: &str,
    pcurve: Option<cadmpeg_ir::geometry::pcurve::PcurveGeometry>,
) {
    use cadmpeg_ir::geometry::procedural_surfaces::{
        ProceduralSurfaceDefinition, TaperSurfaceKind,
    };
    use cadmpeg_ir::geometry::surface_payloads::TaperSurfaceConstruction;
    use cadmpeg_ir::geometry::{ProceduralSurface, Surface, SurfaceGeometry};
    use cadmpeg_ir::ids::{ProceduralSurfaceId, SurfaceId};
    let construction = ProceduralSurfaceId::mint(format!("test:model:construction#{key}")).unwrap();
    let taper = TaperSurfaceConstruction::try_new(
        ir.geometry.surfaces[0].id.clone(),
        ir.geometry.curves[0].id.clone(),
        pcurve,
        0.0,
        TaperSurfaceKind::Standard {},
        None,
    )
    .unwrap();
    ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
        construction.clone(),
        ProceduralSurfaceDefinition::Taper(taper),
        None,
    ));
    ir.geometry.surfaces.push(Surface {
        id: SurfaceId::mint(format!("test:model:surface#{key}")).unwrap(),
        geometry: SurfaceGeometry::Procedural {
            construction,
            cache: None,
        },
        source_object: None,
    });
}

fn assert_resolves(result: &DecodeResult) {
    let ir = result.ir();
    let constructions = ir
        .geometry
        .procedural_curves
        .iter()
        .map(|procedural| procedural.id.as_str())
        .chain(
            ir.geometry
                .procedural_surfaces
                .iter()
                .map(|procedural| procedural.id.as_str()),
        )
        .collect::<std::collections::BTreeSet<_>>();
    let mut owned = ir
        .geometry
        .curves
        .iter()
        .filter_map(|curve| curve.geometry.procedural_construction())
        .map(cadmpeg_ir::ids::ProceduralCurveId::as_str)
        .chain(
            ir.geometry
                .surfaces
                .iter()
                .filter_map(|surface| surface.geometry.procedural_construction())
                .map(cadmpeg_ir::ids::ProceduralSurfaceId::as_str),
        )
        .collect::<Vec<_>>();
    owned.sort_unstable();
    assert_eq!(owned, constructions.into_iter().collect::<Vec<_>>());
    let unresolved = crate::validate::validate_neutral(ir)
        .unwrap()
        .findings
        .into_iter()
        .filter(|finding| finding.check == cadmpeg_ir::report::check::Check::ReferentialIntegrity)
        .collect::<Vec<_>>();
    assert!(unresolved.is_empty(), "{unresolved:?}");
    let text = json::to_string(ir).unwrap();
    assert!(CadIr::from_json(&text).is_ok());
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::desktop()).unwrap();
    assert_eq!(
        result.source_fidelity().content_digest,
        Some(cadmpeg_ir::hash::content_digest(&ctx, ir).unwrap())
    );
}

fn given_up_record(message: &str) -> (String, std::collections::BTreeSet<String>) {
    let record = message
        .split_once(": record ")
        .and_then(|(_, tail)| tail.split_once(" of arena "))
        .map(|(record, _)| record.to_owned())
        .unwrap_or_default();
    let dropped = message
        .split_once("dropped=[")
        .and_then(|(_, tail)| tail.split_once(']'))
        .map(|(ids, _)| {
            ids.split(", ")
                .filter(|id| !id.is_empty())
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    (record, dropped)
}

#[track_caller]
fn give_up_one(ir: CadIr, arena: &str, record: &str, dropped: &[&str]) -> DecodeResult {
    let (result, unreadable) = given_up(ir);
    let [loss] = unreadable.as_slice() else {
        panic!("one loss for the one record: {unreadable:?}");
    };
    assert!(
        loss.message.contains(&format!("of arena {arena}")),
        "{}",
        loss.message
    );
    assert_eq!(
        given_up_record(&loss.message),
        (
            record.to_owned(),
            dropped.iter().map(|&id| id.to_owned()).collect()
        )
    );
    result
}

fn curve<'a>(result: &'a DecodeResult, id: &str) -> &'a cadmpeg_ir::geometry::Curve {
    result
        .ir()
        .geometry
        .curves
        .iter()
        .find(|curve| curve.id.as_str() == id)
        .expect("the curve keeps its id")
}

fn uncached_on(id: &str) -> cadmpeg_ir::geometry::CurveGeometry {
    cadmpeg_ir::geometry::CurveGeometry::Procedural {
        construction: cadmpeg_ir::ids::ProceduralCurveId::mint(id.to_owned()).unwrap(),
        cache: None,
    }
}

fn curve_ids(result: &DecodeResult) -> Vec<&str> {
    result
        .ir()
        .geometry
        .curves
        .iter()
        .map(|curve| curve.id.as_str())
        .collect()
}

#[test]
fn a_carrier_past_the_document_bound_keeps_its_construction() {
    let mut ir = unit_cube().unwrap();
    add_procedural_curve(&mut ir, "deep", None, Some(deep_line()));
    add_procedural_curve(&mut ir, "kept", None, None);
    let result = give_up_one(ir, "geometry.curves", "test:model:curve#deep", &[]);
    assert_eq!(
        curve(&result, "test:model:curve#deep").geometry,
        uncached_on("test:model:construction#deep")
    );
    assert!(curve_ids(&result).contains(&"test:model:curve#kept"));
    assert_resolves(&result);
}

#[test]
fn a_construction_past_the_document_bound_is_given_up_with_its_carrier() {
    let mut ir = unit_cube().unwrap();
    add_procedural_curve(&mut ir, "deep", Some(deep_pcurve()), None);
    add_procedural_curve(&mut ir, "kept", None, None);
    let result = give_up_one(
        ir,
        "geometry.procedural_curves",
        "test:model:construction#deep",
        &["test:model:construction#deep", "test:model:curve#deep"],
    );
    assert!(!curve_ids(&result).contains(&"test:model:curve#deep"));
    assert!(curve_ids(&result).contains(&"test:model:curve#kept"));
    assert_resolves(&result);
}

#[test]
fn a_surface_construction_past_the_document_bound_is_given_up_with_its_surface() {
    let mut ir = unit_cube().unwrap();
    add_procedural_surface(&mut ir, "deep", Some(deep_pcurve()));
    add_procedural_surface(&mut ir, "kept", None);
    let result = give_up_one(
        ir,
        "geometry.procedural_surfaces",
        "test:model:construction#deep",
        &["test:model:construction#deep", "test:model:surface#deep"],
    );
    let surfaces = result
        .ir()
        .geometry
        .surfaces
        .iter()
        .map(|surface| surface.id.as_str())
        .collect::<Vec<_>>();
    assert!(!surfaces.contains(&"test:model:surface#deep"));
    assert!(surfaces.contains(&"test:model:surface#kept"));
    assert_resolves(&result);
}

#[test]
fn an_edge_on_a_carrier_past_the_document_bound_keeps_it_as_unknown() {
    let mut ir = unit_cube().unwrap();
    add_procedural_curve(&mut ir, "deep", None, Some(deep_line()));
    let deep = cadmpeg_ir::ids::CurveId::mint("test:model:curve#deep").unwrap();
    ir.geometry.edges[0].carrier =
        cadmpeg_ir::topology::EdgeCarrier::new(Some(deep.clone()), None).unwrap();
    let edges = ir.geometry.edges.clone();
    let (result, unreadable) = given_up(ir);
    let [loss] = unreadable.as_slice() else {
        panic!("one loss for the one record: {unreadable:?}");
    };
    assert!(
        loss.message
            .ends_with("dropped=[]; marked=[test:model:curve#deep]"),
        "{}",
        loss.message
    );
    assert_eq!(
        curve(&result, deep.as_str()).geometry,
        uncached_on("test:model:construction#deep")
    );
    assert_eq!(result.ir().geometry.edges, edges);
    assert_resolves(&result);
}

#[test]
fn records_past_the_bound_in_one_walk_are_each_given_up_at_their_place() {
    let mut ir = unit_cube().unwrap();
    add_procedural_curve(&mut ir, "a", Some(deep_pcurve()), None);
    add_procedural_curve(&mut ir, "b", None, Some(deep_line()));
    add_procedural_curve(&mut ir, "c", None, None);
    let (result, unreadable) = given_up(ir);
    let mut named = unreadable
        .iter()
        .map(|loss| given_up_record(&loss.message))
        .collect::<Vec<_>>();
    named.sort();
    assert_eq!(
        named,
        [
            (
                "test:model:construction#a".to_owned(),
                ["test:model:construction#a", "test:model:curve#a"]
                    .map(str::to_owned)
                    .into()
            ),
            (
                "test:model:curve#b".to_owned(),
                std::collections::BTreeSet::new()
            ),
        ]
    );
    assert!(curve_ids(&result).contains(&"test:model:curve#c"));
    assert!(result
        .ir()
        .geometry
        .procedural_curves
        .iter()
        .any(|procedural| procedural.id.as_str() == "test:model:construction#c"));
    assert_resolves(&result);
}
