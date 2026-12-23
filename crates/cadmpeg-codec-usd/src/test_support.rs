// SPDX-License-Identifier: Apache-2.0
//! Synthetic layers and helpers for crate tests.

use std::io::Cursor;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};
use cadmpeg_ir::codec::{Codec, DecodeOptions, DecodeResult};
use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::physics::solver::SolverValue;
use cadmpeg_ir::CadIr;
use cadmpeg_measure::{MeasureInput, MeasureOptions, Measurer, Selection};

use crate::layout::usdc_bootstrap as bootstrap;
use crate::UsdCodec;

/// The 88-byte USDC bootstrap header of version `version` (spec §9).
pub(crate) fn usdc_header(version: [u8; 3]) -> Vec<u8> {
    let mut bytes = vec![0_u8; 88];
    bytes[bootstrap::IDENTIFIER..bootstrap::MAJOR].copy_from_slice(&bootstrap::IDENTIFIER_VALUE);
    bytes[bootstrap::MAJOR] = version[0];
    bytes[bootstrap::MINOR] = version[1];
    bytes[bootstrap::PATCH] = version[2];
    bytes
}

/// Decodes `text` as a layer.
pub(crate) fn decode(text: &str) -> DecodeResult {
    UsdCodec
        .decode(&mut Cursor::new(text.as_bytes()), &DecodeOptions::default())
        .unwrap_or_else(|error| panic!("decode failed: {error}\n{text}"))
}

/// Companion layers by path, each anchored at the directory of the input.
#[derive(Debug)]
pub(crate) struct Files(pub(crate) Vec<(&'static str, &'static [u8])>);

impl cadmpeg_core::decode::Companions for Files {
    fn open(
        &self,
        _anchor: Option<&str>,
        path: &str,
        _max_bytes: u64,
    ) -> Result<cadmpeg_core::decode::Companion, String> {
        let name = path.strip_prefix("./").unwrap_or(path);
        self.0
            .iter()
            .find(|(candidate, _)| *candidate == name)
            .map(|(candidate, bytes)| cadmpeg_core::decode::Companion {
                id: (*candidate).to_owned(),
                bytes: bytes.to_vec(),
            })
            .ok_or_else(|| format!("{name}: not found"))
    }

    fn locate(&self, _anchor: Option<&str>, path: &str) -> Result<String, String> {
        let name = path.strip_prefix("./").unwrap_or(path);
        self.0
            .iter()
            .find(|(candidate, _)| *candidate == name)
            .map(|(candidate, _)| (*candidate).to_owned())
            .ok_or_else(|| format!("{name}: not found"))
    }
}

/// Decodes `text` with the companion files of `files`.
pub(crate) fn decode_with(
    text: &str,
    files: &dyn cadmpeg_core::decode::Companions,
) -> DecodeResult {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, root) =
        DecodeContext::from_root_bytes(text.as_bytes(), &arena, &policy).expect("context");
    let ctx = ctx.with_companions(files);
    let result = UsdCodec
        .decode_with_context(
            &ctx,
            root,
            &cadmpeg_ir::report::strictness::Strictness::default(),
            cadmpeg_ir::codec::ContentDigest::Record,
        )
        .unwrap_or_else(|failure| panic!("decode failed: {failure:?}\n{text}"));
    ctx.finish_session().expect("session");
    result
}

/// A written layer and its report.
pub(crate) type Written = (String, cadmpeg_ir::report::export::ExportReport);

/// Writes `ir` as a USDA layer of the target `request` resolves; for a
/// package target, the text is its root layer.
pub(crate) fn try_encode(
    ir: &cadmpeg_ir::CadIr,
    request: TargetRequest<'_>,
) -> Result<Written, cadmpeg_ir::codec::write::EncodeError> {
    let plan = UsdCodec.plan(EncodeInput::new(ir, None).with_target(request))?;
    let mut bytes = Vec::new();
    let report = plan.write_to(&mut bytes)?;
    if bytes.starts_with(b"PXR-USDC") {
        // A crate layer is written from the text layer of the same model.
        let text = try_encode(ir, TargetRequest::Explicit("usda-1.0"))?.0;
        return Ok((text, report));
    }
    if crate::usdz::is_archive(&bytes) {
        bytes = with_root(&bytes, |ctx, root| {
            crate::usdz::open(ctx, root)
                .expect("open the written package")
                .root
                .window()
                .to_vec()
        });
    }
    Ok((
        String::from_utf8(bytes).expect("USDA text is UTF-8"),
        report,
    ))
}

/// The USDA 1.0 text that `ir` writes with the scene options `scene`.
pub(crate) fn encode_with(
    ir: &cadmpeg_ir::CadIr,
    scene: cadmpeg_ir::codec::write::SceneOptions,
) -> Written {
    let plan = UsdCodec
        .plan(
            EncodeInput::new(ir, None)
                .with_scene(scene)
                .with_target(TargetRequest::Explicit("usda-1.0")),
        )
        .expect("plan the write");
    let mut bytes = Vec::new();
    let report = plan.write_to(&mut bytes).expect("write the layer");
    (
        String::from_utf8(bytes).expect("USDA text is UTF-8"),
        report,
    )
}

/// The bytes that `ir` writes as for the target `request` resolves.
pub(crate) fn encode_bytes(ir: &cadmpeg_ir::CadIr, request: TargetRequest<'_>) -> Vec<u8> {
    let plan = UsdCodec
        .plan(EncodeInput::new(ir, None).with_target(request))
        .expect("plan the write");
    let mut bytes = Vec::new();
    plan.write_to(&mut bytes).expect("write");
    bytes
}

/// Decodes `bytes`: a layer or a package.
pub(crate) fn decode_bytes(bytes: &[u8]) -> DecodeResult {
    UsdCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap_or_else(|error| panic!("decode failed: {error}"))
}

/// Writes `ir` as a USDA 1.0 layer.
pub(crate) fn encode(ir: &cadmpeg_ir::CadIr) -> Written {
    try_encode(ir, TargetRequest::Explicit("usda-1.0")).expect("write the layer")
}

/// Runs `run` with a decode context and the root view over `bytes`, and
/// finishes the session.
pub(crate) fn with_root<T>(
    bytes: &[u8],
    run: impl for<'a> FnOnce(&DecodeContext<'a>, cadmpeg_core::decode::View<'a>) -> T,
) -> T {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, root) = DecodeContext::from_root_bytes(bytes, &arena, &policy).expect("context");
    let value = run(&ctx, root);
    ctx.finish_session().expect("session");
    value
}

/// Runs `run` with a decode context over `bytes` and finishes the session.
pub(crate) fn with_context<T>(bytes: &[u8], run: impl FnOnce(&DecodeContext<'_>) -> T) -> T {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(bytes, &arena, &policy).expect("context");
    let value = run(&ctx);
    ctx.finish_session().expect("session");
    value
}

/// A layer with one prim body, `body`, under `def Xform "A"`.
pub(crate) fn prim_layer(body: &str) -> String {
    format!("#usda 1.0\ndef Xform \"A\"\n{{\n{body}\n}}\n")
}

/// A compressed buffer of one LZ4 block of literals (spec §9.3).
pub(crate) fn usdc_literal_buffer(bytes: &[u8]) -> Vec<u8> {
    let mut out = vec![0_u8];
    let length = bytes.len();
    if length < 15 {
        out.push(u8::try_from(length).expect("length") << 4);
    } else {
        out.push(0xF0);
        let mut rest = length - 15;
        while rest >= 255 {
            out.push(255);
            rest -= 255;
        }
        out.push(u8::try_from(rest).expect("length"));
    }
    out.extend_from_slice(bytes);
    out
}

/// A compressed 32-bit integer sequence with its byte size (spec §9.4),
/// with every difference coded in 32 bits.
pub(crate) fn usdc_compressed_ints(values: &[i32]) -> Vec<u8> {
    let mut coded = 0_i32.to_le_bytes().to_vec();
    coded.resize(coded.len() + values.len().div_ceil(4), 0xFF);
    let mut previous = 0_i32;
    for value in values {
        coded.extend_from_slice(&(value - previous).to_le_bytes());
        previous = *value;
    }
    let buffer = usdc_literal_buffer(&coded);
    let mut out = u64::try_from(buffer.len())
        .expect("size")
        .to_le_bytes()
        .to_vec();
    out.extend_from_slice(&buffer);
    out
}

/// The export loss codes and messages of the USD write of `ir`.
pub(crate) fn losses(ir: &CadIr) -> Vec<(String, String)> {
    UsdCodec
        .plan(EncodeInput::new(ir, None).with_target(TargetRequest::Explicit("usda-1.0")))
        .unwrap()
        .report()
        .losses
        .iter()
        .map(|loss| (loss.code.to_string(), loss.message.clone()))
        .collect()
}

pub(crate) fn has(losses: &[(String, String)], code: &str) -> bool {
    losses.iter().any(|(found, _)| found.ends_with(code))
}

/// `ir` written to USD under `target` and read back.
pub(crate) fn round_trip(ir: &CadIr, target: &str) -> CadIr {
    decode_bytes(&encode_bytes(ir, TargetRequest::Explicit(target)))
        .ir()
        .clone()
}

/// The area of the body of `ir`.
pub(crate) fn area(ir: &CadIr) -> f64 {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let ctx = DecodeContext::for_loaded_input(&arena, &policy, 0).unwrap();
    let report = Measurer::new(
        MeasureInput {
            ir,
            fidelity: None,
            geometry_transferred: true,
        },
        MeasureOptions::default(),
    )
    .measure(&ctx, &Selection::default())
    .unwrap();
    let [body] = report.bodies().as_slice() else {
        panic!("one body")
    };
    let area = body.area().as_ref().unwrap();
    area.measured()
        .unwrap_or_else(|| panic!("{area:?}"))
        .value()
        .value
        .get()
}

/// Relative agreement of a source area with its closed form.
const RATIO: f64 = 1e-6;
/// Agreement of a written angle knot with the end it covers, over the slack
/// the writer adds to a parameter box.
const KNOT_SLACK: f64 = 1e-5;

/// The domain of parameter `axis` (`0` for `u`, `1` for `v`) of the one
/// NURBS surface of `ir`. The knots of an angle are angles (spec §17.3), so
/// this is the interval of that angle the face was written on.
fn angle_domain(ir: &CadIr, axis: usize) -> [f64; 2] {
    let [surface] = ir.geometry.surfaces.as_slice() else {
        panic!("one surface")
    };
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)) = &surface.geometry else {
        panic!("a NURBS surface")
    };
    let (knots, degree) = if axis == 0 {
        (nurbs.u_knots().as_slice(), nurbs.u_degree())
    } else {
        (nurbs.v_knots().as_slice(), nurbs.v_degree())
    };
    let degree = usize::try_from(degree).unwrap();
    [knots[degree], knots[knots.len() - 1 - degree]]
}

/// The face is written, the source face has area `expected_area`, and read
/// back the written surface spans `range` of parameter `axis`, with each
/// trim curve inside it.
#[track_caller]
pub(crate) fn assert_written_on(ir: &CadIr, expected_area: f64, axis: usize, range: [f64; 2]) {
    let losses = losses(ir);
    assert!(!has(&losses, "export.brep-not-written"), "{losses:?}");
    assert!(!has(&losses, "export.face-not-written"), "{losses:?}");
    let area = area(ir);
    assert!(
        (area - expected_area).abs() <= RATIO * area,
        "{area} {expected_area}"
    );
    let read = round_trip(ir, "usda-1.0");
    let domain = angle_domain(&read, axis);
    for (got, want) in domain.into_iter().zip(range) {
        assert!((got - want).abs() <= KNOT_SLACK, "{domain:?} {range:?}");
    }
    let mut trims = 0;
    for pcurve in &read.geometry.pcurves {
        let PcurveGeometry::Nurbs { nurbs } = &pcurve.geometry else {
            continue;
        };
        trims += 1;
        for point in nurbs.control_points() {
            let at = if axis == 0 {
                point.get().u
            } else {
                point.get().v
            };
            assert!(
                at >= domain[0] - KNOT_SLACK && at <= domain[1] + KNOT_SLACK,
                "{at} {domain:?}"
            );
        }
    }
    assert!(trims > 0);
}

/// The value of `name` in the solver settings of `schema`.
pub(crate) fn solver_value(ir: &CadIr, schema: &str, name: &str) -> Option<SolverValue> {
    ir.model
        .solver_settings
        .iter()
        .filter(|settings| settings.schema == schema)
        .find_map(|settings| settings.values.get(name).cloned())
}
