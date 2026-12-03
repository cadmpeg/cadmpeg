// SPDX-License-Identifier: Apache-2.0
//! Shared synthetic 3DM byte-fixture builders for `#[cfg(test)]` suites.
//!
//! Helpers hand-build archive bytes only; owner suites own the assertions.

pub(crate) mod test_archive;
pub(crate) mod test_dump;

/// A finite fixture scalar.
pub(crate) fn finite(value: f64) -> cadmpeg_ir::scalar::FiniteReal {
    cadmpeg_ir::scalar::FiniteReal::new(value).expect("finite fixture scalar")
}

/// A finite fixture array.
pub(crate) fn finite_array<const N: usize>(
    values: [f64; N],
) -> [cadmpeg_ir::scalar::FiniteReal; N] {
    values.map(finite)
}

/// A positive fixture scalar.
pub(crate) fn positive(value: f64) -> cadmpeg_ir::scalar::PositiveReal {
    cadmpeg_ir::scalar::PositiveReal::new(value).expect("positive fixture scalar")
}

/// An open cage of two quads that share the edge from vertex 1 to vertex 4.
/// Its components state every vertex and edge tag and unequal end sharpness.
pub(crate) fn two_quad_cage() -> cadmpeg_ir::subd::SubdCage {
    use cadmpeg_ir::subd::{
        SubdCage, SubdEdge, SubdEdgeTag, SubdEdgeUse, SubdFace, SubdVertex, SubdVertexTag,
    };
    let vertex = |x: f64, y: f64, tag| {
        SubdVertex::new(cadmpeg_ir::math::Point3::new(x, y, 0.25 * x), tag, None).unwrap()
    };
    let vertices = vec![
        vertex(0.0, 0.0, SubdVertexTag::Corner),
        vertex(1.0, 0.0, SubdVertexTag::Crease),
        vertex(2.0, 0.0, SubdVertexTag::Corner),
        vertex(0.0, 1.0, SubdVertexTag::Dart),
        vertex(1.0, 1.0, SubdVertexTag::Smooth),
        vertex(2.0, 1.0, SubdVertexTag::Corner),
    ];
    let edge = |ends, sharpness, tag, coefficients| {
        SubdEdge::new(ends, sharpness, tag, None, coefficients).unwrap()
    };
    let edges = vec![
        edge([0, 1], [0.0, 0.0], SubdEdgeTag::Crease, [0.0, 0.0]),
        edge([1, 2], [0.0, 0.0], SubdEdgeTag::Crease, [0.0, 0.0]),
        edge([2, 5], [0.0, 0.0], SubdEdgeTag::Crease, [0.0, 0.0]),
        edge([5, 4], [0.0, 0.0], SubdEdgeTag::SmoothX, [0.0, 0.5]),
        edge([4, 3], [0.0, 0.0], SubdEdgeTag::Crease, [0.0, 0.0]),
        edge([3, 0], [0.0, 0.0], SubdEdgeTag::Crease, [0.0, 0.0]),
        edge([1, 4], [0.5, 1.5], SubdEdgeTag::Smooth, [0.25, 0.75]),
    ];
    let face = |uses: [(u32, bool); 4]| {
        SubdFace::from_edge_uses(
            uses.map(|(edge, reversed)| SubdEdgeUse { edge, reversed })
                .to_vec(),
        )
        .unwrap()
    };
    let faces = vec![
        face([(0, false), (6, false), (4, false), (5, false)]),
        face([(1, false), (2, false), (3, false), (6, true)]),
    ];
    SubdCage::new(vertices, edges, faces, Vec::new()).unwrap()
}

/// `cage` as an archive before version 80 holds it: each edge with its start
/// sharpness at both ends.
pub(crate) fn start_sharpness_cage(
    cage: &cadmpeg_ir::subd::SubdCage,
) -> cadmpeg_ir::subd::SubdCage {
    let mut expected = cage.clone();
    expected
        .edit_edges(|edges| {
            for edge in edges.iter_mut() {
                let [start, _] = edge
                    .sharpness()
                    .map(cadmpeg_ir::scalar::NonNegativeReal::get);
                *edge = cadmpeg_ir::subd::SubdEdge::new(
                    edge.vertices(),
                    [start, start],
                    edge.tag,
                    None,
                    edge.sector_coefficients()
                        .map(|values| values.map(cadmpeg_ir::scalar::FiniteReal::get)),
                )?;
            }
            Ok(())
        })
        .expect("the edges stay valid");
    expected
}

/// A positive fixture angle.
pub(crate) fn positive_angle(value: f64) -> cadmpeg_ir::scalar::PositiveAngle {
    cadmpeg_ir::scalar::PositiveAngle::new(value).expect("positive fixture angle")
}

/// A finite fixture point.
pub(crate) fn point3(coordinates: [f64; 3]) -> crate::settings::Point3 {
    crate::settings::Point3(
        cadmpeg_ir::units::FiniteVector::new(coordinates).expect("finite fixture point"),
    )
}

/// The millimetre scale a fixture states, bound through the custom unit route
/// a scanned document uses.
pub(crate) fn millimeter_scale(millimeters_per_unit: f64) -> crate::settings::MillimeterScale {
    let unit = crate::settings::UnitSystem::custom(
        millimeters_per_unit / 1000.0,
        "fixture unit".to_owned(),
    )
    .expect("test millimetre scale");
    let units = crate::settings::UnitsAndTolerances {
        unit,
        absolute_tolerance: crate::test_support::positive(0.01),
        absolute_tolerance_millimeters: cadmpeg_ir::scalar::PositiveLength::new(
            0.01 * millimeters_per_unit,
        ),
        angular_tolerance: crate::test_support::positive_angle(0.1),
        relative_tolerance: crate::test_support::positive(0.01),
        distance_display: None,
    };
    let crate::settings::UnitBinding::Millimeters(scale) =
        crate::settings::UnitBinding::from_units(Some(&units))
    else {
        panic!("a custom unit binds a millimetre scale");
    };
    scale
}

/// Plans a write at one archive version, the request the command line builds
/// for an explicit target.
///
/// The suites assert what the writer produces at a version, not how the request
/// that names it is spelled, so the spelling lives in one place. `Inherit` is a
/// different question — it resolves against the source and cannot be pinned per
/// version — and `writer/tests/targets.rs` owns it.
pub(crate) fn plan_at(
    version: crate::RhinoArchiveVersion,
    ir: &cadmpeg_ir::document::CadIr,
) -> Result<cadmpeg_ir::codec::write::ExportPlan, cadmpeg_ir::codec::write::EncodeError> {
    use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};

    crate::RhinoCodec.plan(
        EncodeInput::new(ir, None)
            .with_target(TargetRequest::Explicit(version.descriptor().id.as_str())),
    )
}

/// The start and end positions of `coedge` in its own direction.
pub(crate) fn coedge_ends(
    ir: &cadmpeg_ir::CadIr,
    coedge: &cadmpeg_ir::topology::Coedge,
) -> [cadmpeg_ir::math::Point3; 2] {
    let geometry = &ir.geometry;
    let edge = geometry
        .edges
        .iter()
        .find(|edge| edge.id == coedge.edge)
        .expect("coedge edge");
    let [start, end] = [edge.start(), edge.end()].map(|id| {
        let id = id.expect("edge vertex");
        let vertex = geometry
            .vertices
            .iter()
            .find(|vertex| vertex.id == *id)
            .expect("vertex");
        geometry
            .points
            .iter()
            .find(|point| point.id == vertex.point)
            .expect("vertex point")
            .position()
            .get()
    });
    if coedge.sense == cadmpeg_ir::topology::Sense::Reversed {
        [end, start]
    } else {
        [start, end]
    }
}

/// Twice the area of the polygon through the start of each coedge of
/// `loop_`, about `normal`: positive where the loop runs counterclockwise
/// about `normal`, and exact for a loop of straight edges.
pub(crate) fn loop_twice_area_about(
    ir: &cadmpeg_ir::CadIr,
    loop_: &cadmpeg_ir::topology::Loop,
    normal: cadmpeg_ir::math::Vector3,
) -> f64 {
    let corners = loop_
        .coedges()
        .iter()
        .map(|id| {
            let coedge = ir
                .geometry
                .coedges
                .iter()
                .find(|coedge| coedge.id == *id)
                .expect("loop coedge");
            coedge_ends(ir, coedge)[0]
        })
        .collect::<Vec<_>>();
    let origin = corners[0];
    corners
        .iter()
        .zip(corners.iter().cycle().skip(1))
        .map(|(point, next)| {
            point
                .vector_from(origin)
                .cross(next.vector_from(origin))
                .dot(normal)
        })
        .sum()
}

/// The one native feature of `ir` whose kind is `rhino:<kind>`.
pub(crate) fn native_feature<'a>(
    ir: &'a cadmpeg_ir::CadIr,
    kind: &str,
) -> &'a cadmpeg_ir::design::feature::Feature {
    let mut features = native_features(ir, kind);
    assert_eq!(features.len(), 1, "one {kind} feature");
    features.remove(0)
}

/// The native features of `ir` whose kind is `rhino:<kind>`, in source order.
pub(crate) fn native_features<'a>(
    ir: &'a cadmpeg_ir::CadIr,
    kind: &str,
) -> Vec<&'a cadmpeg_ir::design::feature::Feature> {
    ir.design
        .features
        .iter()
        .filter(|feature| {
            matches!(
                &feature.definition.operation,
                cadmpeg_ir::design::feature::FeatureOperation::Native { kind: stated, .. }
                    if stated.as_str() == format!("rhino:{kind}")
            )
        })
        .collect()
}

/// The option `rhino:<key>` of a native feature.
pub(crate) fn native_option<'a>(
    feature: &'a cadmpeg_ir::design::feature::Feature,
    key: &str,
) -> Option<&'a cadmpeg_ir::design::options::NativeOption> {
    let cadmpeg_ir::design::feature::FeatureOperation::Native { native_options, .. } =
        &feature.definition.operation
    else {
        panic!("a native operation");
    };
    native_options
        .iter()
        .find(|(name, _)| name.as_str() == format!("rhino:{key}"))
        .map(|(_, value)| value)
}

/// The values of a list option of points.
pub(crate) fn option_points(
    option: Option<&cadmpeg_ir::design::options::NativeOption>,
) -> Vec<[f64; 3]> {
    let Some(cadmpeg_ir::design::options::NativeOption::List(points)) = option else {
        panic!("a list of points: {option:?}");
    };
    points
        .iter()
        .map(|point| {
            let cadmpeg_ir::design::options::NativeOption::Point(point) = point else {
                panic!("a point: {point:?}");
            };
            let point = point.get();
            [point.x, point.y, point.z]
        })
        .collect()
}

/// The names a selection option picks.
pub(crate) fn option_picks(
    option: Option<&cadmpeg_ir::design::options::NativeOption>,
) -> Vec<String> {
    use cadmpeg_ir::design::selection::Picks;
    let Some(cadmpeg_ir::design::options::NativeOption::Selection(selection)) = option else {
        panic!("a selection: {option:?}");
    };
    let Picks::Named(picks) = &selection.picks else {
        panic!("named picks: {selection:?}");
    };
    picks
        .as_slice()
        .iter()
        .map(
            |pick| match pick.native.as_ref().map(|native| &native.value) {
                Some(cadmpeg_ir::design::names::NativeNameValue::Text(text)) => text.to_string(),
                name => panic!("a text name: {name:?}"),
            },
        )
        .collect()
}

/// A text option.
pub(crate) fn text_option(value: &str) -> cadmpeg_ir::design::options::NativeOption {
    cadmpeg_ir::design::options::NativeOption::Text(
        cadmpeg_ir::design::dimension::Dimension::Literal(
            cadmpeg_core::text::NonBlankString::new(value.to_owned()).expect("fixture text"),
        ),
    )
}

/// An integer option.
pub(crate) fn integer_option(value: i64) -> cadmpeg_ir::design::options::NativeOption {
    cadmpeg_ir::design::options::NativeOption::Integer(
        cadmpeg_ir::design::dimension::Dimension::Literal(value),
    )
}

/// A dimensionless real option.
pub(crate) fn real_option(value: f64) -> cadmpeg_ir::design::options::NativeOption {
    cadmpeg_ir::design::options::NativeOption::Real(
        cadmpeg_ir::design::dimension::Dimension::Literal(finite(value)),
    )
}

/// A length option, in millimetres.
pub(crate) fn length_option(value: f64) -> cadmpeg_ir::design::options::NativeOption {
    cadmpeg_ir::design::options::NativeOption::Length(
        cadmpeg_ir::design::dimension::Dimension::Literal(
            cadmpeg_ir::scalar::Length::new(value).expect("fixture length"),
        ),
    )
}

/// The payload of a trivariate cage of degree one whose control point `n` is
/// `(n, 0, 0)`.
pub(crate) fn cage_payload() -> Vec<u8> {
    let mut body = 1_i32.to_le_bytes().to_vec();
    body.extend(0_i32.to_le_bytes());
    body.extend(3_i32.to_le_bytes());
    body.extend(0_i32.to_le_bytes());
    for _ in 0..6 {
        body.extend(2_i32.to_le_bytes());
    }
    for _ in 0..3 {
        body.extend(0.0_f64.to_le_bytes());
        body.extend(1.0_f64.to_le_bytes());
    }
    for index in 0..8 {
        for coordinate in [f64::from(index), 0.0, 0.0] {
            body.extend(coordinate.to_le_bytes());
        }
    }
    test_dump::crc_chunk(crate::chunks::ArchiveVersion::V5, 0x4000_8000, &body)
}

/// The one dimension of `ir`.
pub(crate) fn dimension(
    ir: &cadmpeg_ir::CadIr,
) -> (
    &cadmpeg_ir::pmi::PmiAnnotation,
    &cadmpeg_ir::pmi::PmiDimension,
) {
    let mut found = ir
        .model
        .pmi
        .iter()
        .filter_map(|annotation| match &annotation.definition {
            cadmpeg_ir::pmi::PmiDefinition::Dimension(dimension) => Some((annotation, dimension)),
            _ => None,
        });
    let dimension = found.next().expect("a dimension");
    assert!(found.next().is_none(), "one dimension");
    dimension
}

/// The one presentation of `ir`.
pub(crate) fn presentation(
    ir: &cadmpeg_ir::CadIr,
) -> (
    &cadmpeg_ir::pmi::PmiAnnotation,
    &cadmpeg_ir::pmi::Presentation,
) {
    let mut found = ir
        .model
        .pmi
        .iter()
        .filter_map(|annotation| match &annotation.definition {
            cadmpeg_ir::pmi::PmiDefinition::Presentation(shown) => Some((annotation, shown)),
            _ => None,
        });
    let presentation = found.next().expect("a presentation");
    assert!(found.next().is_none(), "one presentation");
    presentation
}
