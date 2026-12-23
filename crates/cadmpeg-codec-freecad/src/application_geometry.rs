// SPDX-License-Identifier: Apache-2.0
//! Transfer of application-owned mesh and point payloads.

use cadmpeg_core::decode::{BoundedCount, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::PointId;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::{FiniteBinary32, FiniteReal};
use cadmpeg_ir::tessellation::{Meshed, Tessellation};
use cadmpeg_ir::topology::Point;
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_ir::SourceObjectAssociation;

pub(crate) mod mesh_placement;

use crate::layout::mesh_facet;
use crate::layout::mesh_kernel_side_entry_header as mesh_hdr;
use crate::native::{EntryRecord, PropertyRecord};

// resource-cap: MAX_ELEMENTS = 2
const MAX_ELEMENTS: usize = 1_000_000;
const MESH_MAGIC: u32 = mesh_hdr::MAGIC_VALUE;
const MESH_VERSION: u32 = mesh_hdr::VERSION_VALUE;

pub(crate) fn transfer(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    properties: &[PropertyRecord],
    entries: &[EntryRecord],
    admitted_entities: &mut u64,
) -> Result<bool, CodecError> {
    let mut transferred = false;
    let by_name = entries
        .iter()
        .rev()
        .map(|entry| (entry.name(), entry))
        .collect::<std::collections::HashMap<_, _>>();
    for property in properties {
        let geometry_kind = match property.type_name.as_str() {
            "Mesh::PropertyMeshKernel" => GeometryKind::Mesh,
            "Points::PropertyPointKernel" => GeometryKind::Points,
            _ => continue,
        };
        if property.side_entries().len() > 1 {
            return Err(CodecError::malformed(format_args!(
                "geometry property {} references more than one side entry",
                property.id
            )));
        }
        let root_entry = validate_value_root(ctx, property, geometry_kind.value_tag())?;
        let side_entry_matches_root = property.side_entries().len()
            == usize::from(root_entry.is_some())
            && property.side_entries().first() == root_entry.as_ref();
        if !side_entry_matches_root {
            return Err(CodecError::Malformed(
                "geometry property has an unowned side-entry reference".into(),
            ));
        }
        let Some(entry_name) = root_entry else {
            continue;
        };
        let Some(&entry) = by_name.get(entry_name.as_str()) else {
            return Err(CodecError::malformed(format_args!(
                "geometry property {} references missing side entry {entry_name}",
                property.id
            )));
        };
        if geometry_kind == GeometryKind::Mesh {
            ir.model
                .tessellations
                .push(parse_mesh(property, entry.data())?);
            transferred = true;
        } else if geometry_kind == GeometryKind::Points {
            let points = parse_points(
                ctx,
                property,
                entry.data(),
                cadmpeg_core::decode::u64_from_index(ir.entity_count()),
                admitted_entities,
            )?;
            ir.geometry.points.extend(points);
            transferred = true;
        }
    }
    Ok(transferred)
}

/// The side entry a mesh or point-cloud property names on its value root.
pub(crate) fn payload_entry(
    ctx: &DecodeContext<'_>,
    property: &PropertyRecord,
) -> Result<Option<String>, CodecError> {
    let geometry_kind = match property.type_name.as_str() {
        "Mesh::PropertyMeshKernel" => GeometryKind::Mesh,
        "Points::PropertyPointKernel" => GeometryKind::Points,
        _ => return Ok(None),
    };
    validate_value_root(ctx, property, geometry_kind.value_tag())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum GeometryKind {
    Mesh,
    Points,
}

impl GeometryKind {
    fn value_tag(self) -> &'static str {
        match self {
            Self::Mesh => "Mesh",
            Self::Points => "Points",
        }
    }
}

fn validate_value_root(
    ctx: &DecodeContext<'_>,
    property: &PropertyRecord,
    expected_tag: &str,
) -> Result<Option<String>, CodecError> {
    let document = ctx
        .parse_xml(property.xml.text(), "FreeCAD XML tree")
        .map_err(|error| {
            let CodecError::Malformed(error) = error else {
                return error;
            };
            CodecError::malformed(format_args!(
                "invalid geometry property XML {}: {error}",
                property.id
            ))
        })?;
    let mut roots = document
        .root_element()
        .children()
        .filter(|node| node.is_element() && node.has_tag_name(expected_tag));
    let root = roots.next();
    let extra = roots.next().is_some();
    let Some(root) = root.filter(|_| !extra) else {
        return Err(CodecError::malformed(format_args!(
            "geometry property {} must contain exactly one {expected_tag} value root, found {}",
            property.id,
            document
                .root_element()
                .children()
                .filter(|node| node.is_element() && node.has_tag_name(expected_tag))
                .count()
        )));
    };
    Ok(root
        .attribute("file")
        .filter(|value| !value.is_empty())
        .map(str::to_owned))
}

pub(crate) fn association(owner: &str) -> Result<SourceObjectAssociation, CodecError> {
    Ok(SourceObjectAssociation {
        geometry_role: None,
        format: cadmpeg_ir::codec_id!("fcstd"),
        object_id: cadmpeg_core::text::NonBlankString::new(owner.to_owned())
            .ok_or_else(|| CodecError::malformed("source object_id must not be empty"))?,
        instance_path: Vec::new(),
    })
}

fn parse_mesh(property: &PropertyRecord, bytes: &[u8]) -> Result<Tessellation, CodecError> {
    let mut reader = Reader::new(bytes);
    let byte_order = reader.mesh_byte_order(&property.id)?;
    reader.skip(mesh_hdr::LEN - mesh_hdr::INFORMATION)?;
    let point_count = reader.count(byte_order, "mesh point count")?;
    let facet_count = reader.count(byte_order, "mesh facet count")?;
    let vertex_bytes = point_count
        .checked_mul(12)
        .and_then(|len| {
            facet_count
                .checked_mul(mesh_facet::LEN)
                .and_then(|facets| len.checked_add(facets))
        })
        .and_then(|len| len.checked_add(24))
        .ok_or_else(|| CodecError::malformed("mesh population extent overflows"))?;
    if reader.remaining() < vertex_bytes {
        return Err(CodecError::malformed(
            "mesh population exceeds remaining payload",
        ));
    }
    let mut vertices = Vec::new();
    for _ in 0..point_count {
        vertices.push(reader.point3(byte_order, "mesh point")?);
    }
    // Each facet consumes three point indices and three neighbour indices (24 bytes),
    // so the declared count cannot exceed the unread payload.
    reader
        .counted(
            cadmpeg_core::decode::u64_from_index(facet_count),
            mesh_facet::LEN,
        )
        .ok_or_else(|| {
            CodecError::Malformed("mesh facet count exceeds remaining payload".into())
        })?;
    let mut triangles = Vec::new();
    for _ in 0..facet_count {
        let triangle = [
            reader.index(byte_order, point_count, "mesh facet point")?,
            reader.index(byte_order, point_count, "mesh facet point")?,
            reader.index(byte_order, point_count, "mesh facet point")?,
        ];
        // The three facet padding words are skipped, not read.
        for _ in 0..3 {
            reader.skip(4)?;
        }
        triangles.push(triangle);
    }
    for _ in 0..6 {
        let value = reader.f32(byte_order)?;
        if !value.is_finite() {
            return Err(CodecError::Malformed(
                "FCStd mesh bounding box contains a non-finite value".into(),
            ));
        }
    }
    reader.finish("mesh payload")?;
    Ok(Tessellation::from_parts(
        cadmpeg_ir::tessellation::TessellationId::mint(format!("{}:mesh", property.id))
            .map_err(|error| CodecError::malformed(error.to_string()))?,
        cadmpeg_ir::tessellation::TessellationMesh::List {
            vertices,
            triangles,
        },
        Vec::new(),
    )
    .map_err(|err| CodecError::Malformed(err.to_string()))?
    .with_of(Meshed::definition(crate::product::document_definition_id()?))
    .with_source_object(Some(association(&property.owner)?)))
}

fn parse_points(
    ctx: &DecodeContext<'_>,
    property: &PropertyRecord,
    bytes: &[u8],
    current_entities: u64,
    admitted_entities: &mut u64,
) -> Result<Vec<Point>, CodecError> {
    let mut reader = Reader::new(bytes);
    let count = reader.count(ByteOrder::Little, "point-cloud point count")?;
    reader
        .counted(cadmpeg_core::decode::u64_from_index(count), 12)
        .ok_or_else(|| CodecError::malformed("point-cloud count exceeds remaining payload"))?;
    let population = current_entities
        .checked_add(cadmpeg_core::decode::u64_from_index(count))
        .ok_or_else(|| CodecError::malformed("FreeCAD point-cloud entity count overflows"))?;
    ctx.admit_entities(
        population,
        admitted_entities,
        "FreeCAD point-cloud entities",
    )?;
    let transform = point_transform(ctx, property)?;
    let mut points = Vec::new();
    for index in 0..count {
        let position = reader.point3(ByteOrder::Little, "point-cloud point")?;
        points.push(Point::new(
            PointId::mint(crate::native::model_id(
                "point",
                &property.id,
                index.to_string(),
            ))
            .map_err(CodecError::malformed)?,
            transform_point(transform, position)?,
            Some(association(&property.owner)?),
        ));
    }
    reader.finish("point-cloud payload")?;
    Ok(points)
}

fn point_transform(
    ctx: &DecodeContext<'_>,
    property: &PropertyRecord,
) -> Result<[[FiniteReal; 4]; 4], CodecError> {
    let document = ctx
        .parse_xml(property.xml.text(), "FreeCAD XML tree")
        .map_err(|error| {
            let CodecError::Malformed(error) = error else {
                return error;
            };
            CodecError::malformed(format_args!(
                "invalid point property XML {}: {error}",
                property.id
            ))
        })?;
    let Some(text) = document
        .root_element()
        .children()
        .find(|node| node.is_element() && node.has_tag_name("Points"))
        .and_then(|node| node.attribute("mtrx"))
    else {
        return Ok(identity());
    };
    let mut values = [0.0_f64; 16];
    let mut count = 0_usize;
    for token in text.split_whitespace() {
        let value = token
            .parse::<f64>()
            .map_err(|_| CodecError::Malformed("invalid point-cloud transform scalar".into()))?;
        if count < values.len() {
            values[count] = value;
        }
        count = count.checked_add(1).ok_or_else(|| {
            CodecError::Malformed("point-cloud transform must contain 16 finite scalars".into())
        })?;
    }
    if count != values.len() {
        return Err(CodecError::Malformed(
            "point-cloud transform must contain 16 finite scalars".into(),
        ));
    }
    let mut finite = [FiniteReal::ZERO; 16];
    for (index, value) in values.into_iter().enumerate() {
        finite[index] = FiniteReal::new(value).ok_or_else(|| {
            CodecError::Malformed("point-cloud transform must contain 16 finite scalars".into())
        })?;
    }
    Ok(std::array::from_fn(|row| {
        std::array::from_fn(|column| finite[row * 4 + column])
    }))
}

fn identity() -> [[FiniteReal; 4]; 4] {
    std::array::from_fn(|row| {
        std::array::from_fn(|column| {
            if row == column {
                FiniteReal::ONE
            } else {
                FiniteReal::ZERO
            }
        })
    })
}

/// Places a finite point with a finite transform.
///
/// Finite operands still multiply and add to a non-finite coordinate, which
/// states no position, so the transformed position carries its own test.
fn transform_point(
    transform: [[FiniteReal; 4]; 4],
    point: FinitePoint3,
) -> Result<FinitePoint3, CodecError> {
    let transform = transform.map(|row| row.map(FiniteReal::get));
    let point = point.get();
    let values: [f64; 3] = std::array::from_fn(|row| {
        transform[row][0] * point.x
            + transform[row][1] * point.y
            + transform[row][2] * point.z
            + transform[row][3]
    });
    FinitePoint3::new(Point3::new(values[0], values[1], values[2])).ok_or_else(|| {
        CodecError::Malformed(
            "transformed point-cloud point contains a non-finite coordinate".into(),
        )
    })
}

#[derive(Clone, Copy)]
enum ByteOrder {
    Little,
    Big,
}

struct Reader<'a> {
    view: View<'a>,
}

impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self {
            view: View::over_retained(bytes),
        }
    }

    fn remaining(&self) -> usize {
        self.view.remaining()
    }

    fn counted(&self, count: u64, min_element_size: usize) -> Option<usize> {
        self.view
            .counted(count, min_element_size)
            .map(BoundedCount::get)
    }

    fn skip(&mut self, count: usize) -> Result<(), CodecError> {
        self.view.req_take(count)?;
        Ok(())
    }

    fn mesh_byte_order(&mut self, property_id: &str) -> Result<ByteOrder, CodecError> {
        let start = self.view.position();
        self.view.req_take(mesh_hdr::INFORMATION)?;
        self.view
            .seek(start)
            .ok_or_else(|| CodecError::Malformed("mesh header window is inconsistent".into()))?;
        if self.view.u32_le() == Some(MESH_MAGIC) && self.view.u32_le() == Some(MESH_VERSION) {
            return Ok(ByteOrder::Little);
        }
        self.view
            .seek(start)
            .ok_or_else(|| CodecError::Malformed("mesh header window is inconsistent".into()))?;
        if self.view.u32_be() == Some(MESH_MAGIC) && self.view.u32_be() == Some(MESH_VERSION) {
            return Ok(ByteOrder::Big);
        }
        Err(CodecError::NotImplemented(format!(
            "FCStd mesh payload {property_id} has an unsupported header or version"
        )))
    }

    fn u32(&mut self, order: ByteOrder) -> Result<u32, CodecError> {
        Ok(match order {
            ByteOrder::Little => self.view.req_u32_le()?,
            ByteOrder::Big => self.view.req_u32_be()?,
        })
    }

    fn f32(&mut self, order: ByteOrder) -> Result<f32, CodecError> {
        Ok(match order {
            ByteOrder::Little => self.view.req_f32_le()?,
            ByteOrder::Big => self.view.req_f32_be()?,
        })
    }

    fn count(&mut self, order: ByteOrder, label: &str) -> Result<usize, CodecError> {
        let count = usize::try_from(self.u32(order)?)
            .map_err(|_| CodecError::malformed(format_args!("{label} does not fit usize")))?;
        if count > MAX_ELEMENTS {
            return Err(CodecError::malformed(format_args!("{label} exceeds limit")));
        }
        Ok(count)
    }

    fn index(
        &mut self,
        order: ByteOrder,
        point_count: usize,
        label: &str,
    ) -> Result<u32, CodecError> {
        let index = self.u32(order)?;
        if usize::try_from(index).map_or(true, |index| index >= point_count) {
            return Err(CodecError::malformed(format_args!(
                "{label} is out of bounds"
            )));
        }
        Ok(index)
    }

    fn point3(&mut self, order: ByteOrder, label: &str) -> Result<FinitePoint3, CodecError> {
        let values = [self.f32(order)?, self.f32(order)?, self.f32(order)?];
        let [Some(x), Some(y), Some(z)] = values.map(FiniteBinary32::new) else {
            return Err(CodecError::malformed(format_args!(
                "{label} contains a non-finite coordinate"
            )));
        };
        Ok(FinitePoint3::from_coordinates(x.into(), y.into(), z.into()))
    }

    fn finish(&self, label: &str) -> Result<(), CodecError> {
        if !self.view.is_empty() {
            return Err(CodecError::malformed(format_args!(
                "{label} has {} trailing bytes",
                self.remaining()
            )));
        }
        Ok(())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::{parse_mesh, parse_points, ByteOrder, Reader};
    use crate::layout::mesh_kernel_side_entry_header as mesh_hdr;
    use crate::native::{PropertyBody, PropertyFamily, PropertyRecord, RetainedXml};
    use crate::test_support::test_archive::archive_entries;
    use crate::FcstdCodec;
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    use cadmpeg_core::CodecError;
    use cadmpeg_ir::{Codec, DecodeOptions};
    use std::io::Cursor;

    fn resource_test_property() -> PropertyRecord {
        PropertyRecord {
            id: "fcstd:native:property#Geometry".to_owned(),
            owner: "fcstd:native:object#Geometry".to_owned(),
            name: "Geometry".to_owned(),
            type_name: "Points::PropertyPointKernel".to_owned(),
            family: PropertyFamily::Unknown,
            status: None,
            body: PropertyBody::Transient,
            order: 0,
            xml: RetainedXml::from_text("<Property><Points/></Property>".to_owned(), 0)
                .expect("valid XML span"),
        }
    }

    #[test]
    fn point_cloud_entities_refuse_before_records_and_are_not_admitted_twice() {
        let mut bytes = 2_u32.to_le_bytes().to_vec();
        bytes.extend_from_slice(&[0; 24]);
        let arena = DecodeArena::new();
        let mut policy = DecodePolicy::service();
        policy.limits.max_entities = 1;
        let (ctx, _) =
            DecodeContext::from_root_bytes(&bytes, &arena, &policy).expect("test context");
        let mut admitted = 0;
        assert!(
            matches!(parse_points(&ctx, &resource_test_property(), &bytes, 0, &mut admitted),
            Err(CodecError::ResourceLimit(limit)) if limit.dimension == cadmpeg_core::decode::ResourceDimension::Entities && limit.additional == 2)
        );
        assert_eq!(admitted, 0);
        policy.limits.max_entities = 2;
        let (ctx, _) =
            DecodeContext::from_root_bytes(&bytes, &arena, &policy).expect("test context");
        assert_eq!(
            parse_points(&ctx, &resource_test_property(), &bytes, 0, &mut admitted)
                .expect("admitted points")
                .len(),
            2
        );
        ctx.admit_entities(2, &mut admitted, "aggregate")
            .expect("already admitted");
        assert!(matches!(
            ctx.charge_entities(1, "next entity"),
            Err(CodecError::ResourceLimit(_))
        ));
    }

    #[test]
    fn truncated_mesh_is_malformed() {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&0xa0b0_c0d0_u32.to_le_bytes());
        bytes.extend_from_slice(&0x0001_0000_u32.to_le_bytes());
        bytes.extend_from_slice(&[0; mesh_hdr::LEN - mesh_hdr::INFORMATION]);
        bytes.extend_from_slice(&1_000_000_u32.to_le_bytes());
        bytes.extend_from_slice(&0_u32.to_le_bytes());
        assert!(matches!(parse_mesh(&resource_test_property(), &bytes),
            Err(CodecError::Malformed(message)) if message == "mesh population exceeds remaining payload"));
    }

    #[test]
    fn truncated_point_cloud_is_malformed() {
        let bytes = 1_000_000_u32.to_le_bytes();
        crate::test_support::with_service_context(&bytes, |ctx| {
            assert!(
                matches!(parse_points(ctx, &resource_test_property(), &bytes, 0, &mut 0),
                Err(CodecError::Malformed(message))
                    if message == "point-cloud count exceeds remaining payload")
            );
        });
    }

    #[test]
    fn bounded_application_geometry_reader_rejects_counts_indices_and_truncation() {
        let excessive_bytes = u32::MAX.to_le_bytes();
        let mut excessive = Reader::new(&excessive_bytes);
        assert!(excessive
            .count(ByteOrder::Little, "application count")
            .is_err());

        let invalid_index_bytes = 3_u32.to_le_bytes();
        let mut invalid_index = Reader::new(&invalid_index_bytes);
        assert!(invalid_index
            .index(ByteOrder::Little, 3, "application index")
            .is_err());

        let mut truncated = Reader::new(&[0; 11]);
        assert!(truncated
            .point3(ByteOrder::Little, "application point")
            .is_err());
    }

    #[test]
    pub(crate) fn transfers_application_mesh_and_transformed_point_cloud_payloads() {
        let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2">
 <Object type="Mesh::Feature" name="Mesh" id="1"/>
 <Object type="Points::Feature" name="Cloud" id="2"/>
</Objects>
<ObjectData Count="2">
 <Object name="Mesh"><Properties Count="1"><Property name="Mesh" type="Mesh::PropertyMeshKernel"><Mesh file="MeshKernel.bms"/></Property></Properties></Object>
 <Object name="Cloud"><Properties Count="1"><Property name="Points" type="Points::PropertyPointKernel"><Points file="Cloud" mtrx="1 0 0 10 0 1 0 20 0 0 1 30 0 0 0 1"/></Property></Properties></Object>
</ObjectData></Document>"#;
        let mut mesh = Vec::new();
        mesh.extend_from_slice(&0xa0b0_c0d0_u32.to_le_bytes());
        mesh.extend_from_slice(&0x0001_0000_u32.to_le_bytes());
        mesh.extend_from_slice(&[0; mesh_hdr::LEN - mesh_hdr::INFORMATION]);
        mesh.extend_from_slice(&3_u32.to_le_bytes());
        mesh.extend_from_slice(&1_u32.to_le_bytes());
        for value in [0.0_f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0] {
            mesh.extend_from_slice(&value.to_le_bytes());
        }
        for value in [0_u32, 1, 2, u32::MAX, u32::MAX, u32::MAX] {
            mesh.extend_from_slice(&value.to_le_bytes());
        }
        for value in [0.0_f32, 1.0, 0.0, 1.0, 0.0, 0.0] {
            mesh.extend_from_slice(&value.to_le_bytes());
        }
        let mut points = 2_u32.to_le_bytes().to_vec();
        for value in [1.0_f32, 2.0, 3.0, -1.0, -2.0, -3.0] {
            points.extend_from_slice(&value.to_le_bytes());
        }
        let result = FcstdCodec
            .decode(
                &mut Cursor::new(archive_entries(&[
                    ("Document.xml", document.as_bytes()),
                    ("MeshKernel.bms", &mesh),
                    ("Cloud", &points),
                ])),
                &DecodeOptions::default(),
            )
            .expect("application geometry");
        assert_eq!(result.ir().model.tessellations.len(), 1);
        let mesh = &result.ir().model.tessellations[0];
        assert_eq!(mesh.triangles(), [[0, 1, 2]]);
        assert_eq!(
            mesh.source_object
                .as_ref()
                .map(|source| source.object_id.as_str()),
            Some("fcstd:native:object#Mesh")
        );
        assert_eq!(result.ir().geometry.points.len(), 2);
        assert_eq!(
            result.ir().geometry.points[0].position().get(),
            cadmpeg_ir::math::Point3::new(11.0, 22.0, 33.0)
        );
        assert_eq!(
            result.ir().geometry.points[1].position().get(),
            cadmpeg_ir::math::Point3::new(9.0, 18.0, 27.0)
        );
        assert!(result.report().geometry_transferred());
        assert!(result.report().losses.is_empty());
    }

    #[test]
    fn authored_application_payloads_keep_mesh_and_point_cloud_geometry() {
        const COORDINATE_TOLERANCE: f64 = 1.0e-12;
        let bytes =
            include_bytes!("../../../corpus/freecad_fcstd/fixtures/application_payloads.FCStd");
        let decoded = FcstdCodec
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
            .unwrap();
        let model = &decoded.ir().model;
        let geometry = &decoded.ir().geometry;
        assert_eq!(model.tessellations.len(), 1);
        let mesh = &model.tessellations[0];
        assert_eq!(
            mesh.source_object.as_ref().unwrap().object_id.as_str(),
            "fcstd:native:object#Mesh"
        );
        assert_eq!(mesh.triangle_count(), 2);
        let vertices = mesh.vertices();
        let triangles = mesh.triangles();
        let expected = [
            [[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 10.0, 0.0]],
            [[10.0, 0.0, 0.0], [10.0, 10.0, 0.0], [0.0, 10.0, 0.0]],
        ];
        let same = |point: cadmpeg_ir::math::Point3, expected: [f64; 3]| {
            [point.x, point.y, point.z]
                .into_iter()
                .zip(expected)
                .all(|(a, b)| (a - b).abs() < COORDINATE_TOLERANCE)
        };
        for expected_triangle in expected {
            assert!(triangles.iter().any(|triangle| {
                (0..3).any(|start| {
                    (0..3).all(|offset| {
                        let index = usize::try_from(triangle[(start + offset) % 3]).unwrap();
                        same(vertices[index].get(), expected_triangle[offset])
                    })
                })
            }));
        }
        assert_eq!(geometry.points.len(), 3);
        for expected in [[1.0, 2.0, 3.0], [4.0, 5.0, 6.0], [-1.0, 0.0, 2.0]] {
            assert!(geometry.points.iter().any(|point| {
                point.source_object.as_ref().is_some_and(|source| {
                    source.object_id.as_str() == "fcstd:native:object#PointCloud"
                }) && same(point.position().get(), expected)
            }));
        }
    }

    #[test]
    fn refuses_a_transformed_point_cloud_position_that_overflows_to_non_finite() {
        let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Points::Feature" name="Cloud" id="1"/></Objects>
<ObjectData Count="1">
 <Object name="Cloud"><Properties Count="1"><Property name="Points" type="Points::PropertyPointKernel"><Points file="Cloud" mtrx="1e300 0 0 0 0 1 0 0 0 0 1 0 0 0 0 1"/></Property></Properties></Object>
</ObjectData></Document>"#;
        let mut points = 1_u32.to_le_bytes().to_vec();
        for value in [1e30_f32, 0.0, 0.0] {
            points.extend_from_slice(&value.to_le_bytes());
        }
        let error = FcstdCodec
            .decode(
                &mut Cursor::new(archive_entries(&[
                    ("Document.xml", document.as_bytes()),
                    ("Cloud", &points),
                ])),
                &DecodeOptions::default(),
            )
            .expect_err("transformed point-cloud position");

        assert!(matches!(
            error,
            cadmpeg_ir::DecodeFailure::Codec(cadmpeg_core::CodecError::Malformed(message))
                if message == "transformed point-cloud point contains a non-finite coordinate"
        ));
    }

    #[test]
    fn rejects_multiple_side_entries_for_one_typed_geometry_property() {
        for (object_type, property_type, values) in [
            (
                "Mesh::Feature",
                "Mesh::PropertyMeshKernel",
                r#"<Mesh file="first"/><Mesh file="second"/>"#,
            ),
            (
                "Points::Feature",
                "Points::PropertyPointKernel",
                r#"<Points file="first"/><Points file="second"/>"#,
            ),
        ] {
            let document = format!(
                r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="{object_type}" name="Geometry"/></Objects>
<ObjectData Count="1"><Object name="Geometry"><Properties Count="1"><Property name="Geometry" type="{property_type}">{values}</Property></Properties></Object></ObjectData>
</Document>"#
            );
            let error = FcstdCodec
                .decode(
                    &mut Cursor::new(archive_entries(&[
                        ("Document.xml", document.as_bytes()),
                        ("first", b""),
                        ("second", b""),
                    ])),
                    &DecodeOptions::default(),
                )
                .expect_err("multiple typed geometry entries");

            assert!(matches!(
                error,
                cadmpeg_ir::DecodeFailure::Codec(cadmpeg_core::CodecError::Malformed(message))
                    if message.contains("references more than one side entry")
            ));
        }
    }

    #[test]
    fn rejects_unowned_side_entry_attributes() {
        for (object_type, property_type, values, entry) in [
            (
                "Mesh::Feature",
                "Mesh::PropertyMeshKernel",
                r#"<Mesh/><Extra file="payload"/>"#,
                "payload",
            ),
            (
                "Points::Feature",
                "Points::PropertyPointKernel",
                r#"<Points/><Extra file="payload"/>"#,
                "payload",
            ),
        ] {
            let document = format!(
                r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="{object_type}" name="Geometry"/></Objects>
<ObjectData Count="1"><Object name="Geometry"><Properties Count="1"><Property name="Geometry" type="{property_type}">{values}</Property></Properties></Object></ObjectData>
</Document>"#
            );
            let error = FcstdCodec
                .decode(
                    &mut Cursor::new(archive_entries(&[
                        ("Document.xml", document.as_bytes()),
                        (entry, b"payload"),
                    ])),
                    &DecodeOptions::default(),
                )
                .expect_err("unowned geometry side entry");

            assert!(matches!(
                error,
                cadmpeg_ir::DecodeFailure::Codec(cadmpeg_core::CodecError::Malformed(message))
                    if message.contains("unowned side-entry reference")
            ));
        }
    }

    #[test]
    fn rejects_multiple_value_roots_with_one_side_entry() {
        for (object_type, property_type, values, entry) in [
            (
                "Mesh::Feature",
                "Mesh::PropertyMeshKernel",
                r#"<Mesh/><Mesh file="payload"/>"#,
                "payload",
            ),
            (
                "Points::Feature",
                "Points::PropertyPointKernel",
                r#"<Points/><Points file="payload"/>"#,
                "payload",
            ),
        ] {
            let document = format!(
                r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="{object_type}" name="Geometry"/></Objects>
<ObjectData Count="1"><Object name="Geometry"><Properties Count="1"><Property name="Geometry" type="{property_type}">{values}</Property></Properties></Object></ObjectData>
</Document>"#
            );
            let error = FcstdCodec
                .decode(
                    &mut Cursor::new(archive_entries(&[
                        ("Document.xml", document.as_bytes()),
                        (entry, b""),
                    ])),
                    &DecodeOptions::default(),
                )
                .expect_err("multiple typed geometry value roots");

            assert!(matches!(
                error,
                cadmpeg_ir::DecodeFailure::Codec(cadmpeg_core::CodecError::Malformed(message))
                    if message.contains("must contain exactly one")
            ));
        }
    }

    #[test]
    fn does_not_decode_custom_runtime_names_as_application_geometry() {
        let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="App::FeaturePython" name="Geometry"/></Objects>
<ObjectData Count="1"><Object name="Geometry"><Properties Count="1"><Property name="Payload" type="Vendor::PropertyMeshKernelAndPropertyPointKernel"><Mesh file="payload"/></Property></Properties></Object></ObjectData>
</Document>"#;
        let result = FcstdCodec
            .decode(
                &mut Cursor::new(archive_entries(&[
                    ("Document.xml", document.as_bytes()),
                    ("payload", b"not a geometry payload"),
                ])),
                &DecodeOptions::default(),
            )
            .expect("custom application property is retained");
        assert!(result.ir().model.tessellations.is_empty());
        assert!(result.ir().geometry.points.is_empty());
        let property = result
            .ir()
            .native
            .namespace_any("fcstd")
            .expect("namespace")
            .arena_as::<crate::native::PropertyRecord>("properties")
            .expect("properties")
            .into_iter()
            .find(|property| property.name == "Payload")
            .expect("property");
        assert_eq!(property.family, crate::native::PropertyFamily::Unknown);
    }
}
