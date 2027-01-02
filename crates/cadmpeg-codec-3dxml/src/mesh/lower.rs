// SPDX-License-Identifier: Apache-2.0
//! Carries a parsed representation into the model: a mesh for each body with
//! a group for each face, and a wire body for the lines of each bag.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::{AppearanceBinding, AppearanceTarget};
use cadmpeg_ir::brep::wire_body::WireBodyIds;
use cadmpeg_ir::geometry::sampled::{PolylineCurve, PolylineSamples};
use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::ids::{
    AppearanceBindingId, AppearanceId, BodyId, CurveId, EdgeId, PointId, ProductDefinitionId,
    RegionId, ShellId, TessellationId, VertexId,
};
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::members::NonEmptyMembers;
use cadmpeg_ir::scalar::{FinitePoint2, FinitePoint3, FiniteVector3, ParameterInterval};
use cadmpeg_ir::tessellation::{
    ChannelAddressing, Meshed, ShadedVertex, Tessellation, TessellationChannel, TessellationMesh,
    TessellationTriangleGroup, TextureCoordinateAddressing, TextureCoordinates,
};
use cadmpeg_ir::topology::{Edge, EdgeCarrier, EdgeEnds, Point, Vertex};

use crate::loss::ThreeDxmlLossCode;
use crate::materials::{MaterialCatalog, MaterialStats};
use crate::package::Sink;
use crate::tessellation::{
    LineStyle, MaterialUse, ParsedBody, ParsedWire, ParsedXmlRep, Surface, UvSet,
};
use crate::xml_util::{rgba_to_ir_color, RgbaColor};

/// A stated colour this close to the colour of the material is the same colour
/// written with fewer digits.
const COLOR_TOLERANCE: f64 = 1.0 / 512.0;

/// Lowers representations, sharing what their surfaces resolve to.
pub(crate) struct Lowering<'m> {
    pub(crate) catalog: &'m MaterialCatalog,
    pub(crate) materials: &'m mut MaterialStats,
    surfaces: BTreeMap<String, Option<AppearanceId>>,
}

fn invalid_id(error: impl std::fmt::Display) -> CodecError {
    CodecError::malformed(format!("invalid id: {error}"))
}

impl<'m> Lowering<'m> {
    pub(crate) fn new(catalog: &'m MaterialCatalog, materials: &'m mut MaterialStats) -> Self {
        Self {
            catalog,
            materials,
            surfaces: BTreeMap::new(),
        }
    }

    /// Adds the meshes and lines of `parsed` to the definition `owner`, under
    /// ids that start with `key`.
    pub(crate) fn lower(
        &mut self,
        ctx: &DecodeContext<'_>,
        parsed: ParsedXmlRep,
        owner: &ProductDefinitionId,
        key: &str,
        bodies: &mut Vec<BodyId>,
        sink: &mut Sink<'_>,
    ) -> Result<(), CodecError> {
        for body in parsed.bodies {
            self.mesh(ctx, body, owner, key, sink)?;
        }
        for wire in parsed.wires {
            if let Some(body) = Self::wire(ctx, wire, key, sink)? {
                bodies.push(body);
            }
        }
        Ok(())
    }

    /// The appearance of a surface: its material, in the colour stated for the
    /// surface where that differs, or else the colour alone.
    fn appearance(
        &mut self,
        ctx: &DecodeContext<'_>,
        surface: &Surface,
        sink: &mut Sink<'_>,
    ) -> Result<Option<AppearanceId>, CodecError> {
        let memo = format!("{surface:?}");
        if let Some(found) = self.surfaces.get(&memo) {
            return Ok(found.clone());
        }
        let mut found = None;
        if let Some(material) = &surface.material {
            found = self.material(ctx, material, surface.color, sink)?;
        }
        if found.is_none() {
            if let Some(color) = surface.color {
                found = sink.appearances.ensure_color(
                    sink.ir,
                    ctx,
                    "3DXMLRGBAColorType",
                    color,
                    None,
                )?;
            }
        }
        self.surfaces.insert(memo, found.clone());
        Ok(found)
    }

    /// The appearance of a named material, or `None` where the package does
    /// not hold it.
    pub(crate) fn material(
        &mut self,
        ctx: &DecodeContext<'_>,
        material: &MaterialUse,
        color: Option<RgbaColor>,
        sink: &mut Sink<'_>,
    ) -> Result<Option<AppearanceId>, CodecError> {
        let document = material
            .target
            .document
            .as_deref()
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();
        let fragment = &material.target.fragment;
        let (name, mut spec) = self
            .catalog
            .resolve_material(&document, fragment, self.materials);
        if name.is_none()
            && spec.color.is_none()
            && spec.properties.is_empty()
            && spec.textures.is_empty()
        {
            return Ok(None);
        }
        if let Some(color) = color {
            if spec.color.is_none_or(|stated| !same_color(stated, color)) {
                spec.color = Some(color);
            }
        }
        if let Some(channel) = material.channel {
            for texture in &mut spec.textures {
                texture.mapping.map_channel = Some(channel);
            }
        }
        for texture in &mut spec.textures {
            let channel = texture.mapping.map_channel.unwrap_or(0);
            texture.mapping.coordinates = NonBlankString::new(channel_name(channel));
        }
        let key = format!("{document}#{fragment}");
        sink.appearances
            .ensure_material(
                sink.ir,
                ctx,
                "3DXMLMaterialRef",
                &key,
                name.as_deref(),
                &spec,
            )
            .map(Some)
    }

    fn mesh(
        &mut self,
        ctx: &DecodeContext<'_>,
        body: ParsedBody,
        owner: &ProductDefinitionId,
        key: &str,
        sink: &mut Sink<'_>,
    ) -> Result<(), CodecError> {
        let label = format!("{key}_m{}", body.key);
        let id = TessellationId::mint(format!("3dxml:model:tessellation#{label}"))
            .map_err(invalid_id)?;
        let mut groups = Vec::with_capacity(body.faces.len());
        let mut looks = Vec::with_capacity(body.faces.len());
        for face in &body.faces {
            looks.push(self.appearance(ctx, &face.surface, sink)?);
            groups.push(TessellationTriangleGroup::new(
                Some(face.source_id.clone()),
                face.triangles.clone().collect(),
            ));
        }
        let mesh = match body.normals {
            Some(normals) => TessellationMesh::ShadedList {
                vertices: body
                    .positions
                    .into_iter()
                    .zip(normals)
                    .map(|(position, normal)| ShadedVertex { position, normal })
                    .collect(),
                triangles: body.triangles,
            },
            None => TessellationMesh::List {
                vertices: body.positions,
                triangles: body.triangles,
            },
        };
        let lowered = match build_mesh(id.clone(), mesh, body.uvs, groups) {
            Ok(tessellation) => {
                let mut tessellation = tessellation.with_of(Meshed::Definition {
                    definition: owner.clone(),
                    name: body.name.and_then(NonBlankString::new),
                    color: None,
                    visible: None,
                });
                if let Err(error) = tessellation.set_chordal_deflection(body.accuracy) {
                    sink.losses.push(
                        ThreeDxmlLossCode::TessellationInvalid
                            .note(format!("{label}: invalid accuracy: {error}")),
                    );
                }
                tessellation
            }
            Err(error) => {
                sink.losses.push(
                    ThreeDxmlLossCode::TessellationInvalid
                        .note(format!("{label}: tessellation rejected: {error}")),
                );
                return Ok(());
            }
        };
        ctx.charge_entities(1, "3DXML tessellation")?;
        sink.ir.model.tessellations.push(lowered);

        let uniform = looks.windows(2).all(|pair| pair.first() == pair.last());
        if uniform {
            if let Some(Some(appearance)) = looks.into_iter().next() {
                bind(
                    ctx,
                    sink,
                    &label,
                    AppearanceTarget::Tessellation(id),
                    appearance,
                )?;
            }
            return Ok(());
        }
        for (face, appearance) in body.faces.into_iter().zip(looks) {
            let Some(appearance) = appearance else {
                continue;
            };
            let binding = format!("{label}_{}", face.source_id);
            bind(
                ctx,
                sink,
                &binding,
                AppearanceTarget::TriangleGroup {
                    tessellation: id.clone(),
                    group: face.source_id,
                },
                appearance,
            )?;
        }
        Ok(())
    }

    fn wire(
        ctx: &DecodeContext<'_>,
        wire: ParsedWire,
        key: &str,
        sink: &mut Sink<'_>,
    ) -> Result<Option<BodyId>, CodecError> {
        let label = format!("{key}_w{}", wire.key);
        let mut edges = Vec::with_capacity(wire.lines.len());
        let mut styles: Vec<LineStyle> = Vec::with_capacity(wire.lines.len());
        for (ordinal, line) in wire.lines.into_iter().enumerate() {
            let label = format!("{label}_{ordinal}");
            let (Some(&first), Some(&last)) = (line.points.first(), line.points.last()) else {
                continue;
            };
            let Some(segments) = line.points.len().checked_sub(1) else {
                continue;
            };
            let Ok(range) =
                ParameterInterval::new([0.0, f64::from(u32::try_from(segments).unwrap_or(1))])
            else {
                continue;
            };
            let samples: Vec<Point3> = line.points.iter().map(|point| point.get()).collect();
            let Ok(samples) = NonEmptyMembers::try_from(samples) else {
                continue;
            };
            let curve =
                match PolylineCurve::new(PolylineSamples::Unparameterized { points: samples }, 0.0)
                {
                    Ok(curve) => curve,
                    Err(error) => {
                        sink.losses.push(
                            ThreeDxmlLossCode::TessellationInvalid
                                .note(format!("{label}: polyline rejected: {error}")),
                        );
                        continue;
                    }
                };
            let curve_id =
                CurveId::mint(format!("3dxml:geometry:curve#{label}")).map_err(invalid_id)?;
            let edge_id =
                EdgeId::mint(format!("3dxml:geometry:edge#{label}")).map_err(invalid_id)?;
            let mut vertex = |end: u8, at| -> Result<VertexId, CodecError> {
                let point = PointId::mint(format!("3dxml:geometry:point#{label}_{end}"))
                    .map_err(invalid_id)?;
                let vertex = VertexId::mint(format!("3dxml:geometry:vertex#{label}_{end}"))
                    .map_err(invalid_id)?;
                ctx.charge_entities(2, "3DXML polyline end")?;
                sink.ir
                    .geometry
                    .points
                    .push(Point::new(point.clone(), at, None));
                sink.ir
                    .geometry
                    .vertices
                    .push(Vertex::new(vertex.clone(), point));
                Ok(vertex)
            };
            let start = vertex(0, first)?;
            let end = if first == last && segments >= 2 {
                start.clone()
            } else {
                vertex(1, last)?
            };
            ctx.charge_entities(2, "3DXML polyline")?;
            sink.ir.geometry.curves.push(Curve::new(
                curve_id.clone(),
                CurveGeometry::Solved(SolvedCurveGeometry::Polyline(curve)),
            ));
            let mut edge = Edge::new(edge_id.clone(), EdgeCarrier::Bounded(curve_id, range));
            edge.ends = Some(EdgeEnds::new(start, end));
            sink.ir.geometry.edges.push(edge);
            edges.push(edge_id);
            styles.push(line.style);
        }
        if edges.is_empty() {
            return Ok(None);
        }

        let body_id = BodyId::mint(format!("3dxml:geometry:body#{label}")).map_err(invalid_id)?;
        let ids = WireBodyIds {
            body: body_id.clone(),
            region: RegionId::mint(format!("3dxml:geometry:region#{label}")).map_err(invalid_id)?,
            shell: ShellId::mint(format!("3dxml:geometry:shell#{label}")).map_err(invalid_id)?,
        };
        let uniform = styles.windows(2).all(|pair| pair.first() == pair.last());
        let shared = styles.first().filter(|_| uniform).cloned();
        ctx.charge_entities(3, "3DXML wire body")?;
        if let Some(body) = sink
            .ir
            .geometry
            .push_wire_body(ids, edges.clone(), Vec::new())
        {
            body.name = wire.name;
            body.color = shared
                .as_ref()
                .and_then(|style| style.color)
                .and_then(rgba_to_ir_color)
                .map(|(color, _)| color);
        }
        if let Some(style) = shared {
            if let Some(appearance) = line_appearance(ctx, &style, sink)? {
                bind(
                    ctx,
                    sink,
                    &label,
                    AppearanceTarget::Body(body_id.clone()),
                    appearance,
                )?;
            }
        } else {
            for (ordinal, (edge, style)) in edges.into_iter().zip(styles).enumerate() {
                if let Some(appearance) = line_appearance(ctx, &style, sink)? {
                    bind(
                        ctx,
                        sink,
                        &format!("{label}_{ordinal}"),
                        AppearanceTarget::Edge(edge),
                        appearance,
                    )?;
                }
            }
        }
        Ok(Some(body_id))
    }
}

fn line_appearance(
    ctx: &DecodeContext<'_>,
    style: &LineStyle,
    sink: &mut Sink<'_>,
) -> Result<Option<AppearanceId>, CodecError> {
    sink.appearances.ensure_line_style(
        sink.ir,
        ctx,
        "3DXMLLineAttributes",
        style.color,
        style.width,
    )
}

fn bind(
    ctx: &DecodeContext<'_>,
    sink: &mut Sink<'_>,
    key: &str,
    target: AppearanceTarget,
    appearance: AppearanceId,
) -> Result<(), CodecError> {
    let id = AppearanceBindingId::mint(format!("3dxml:model:appearance_binding#{key}"))
        .map_err(invalid_id)?;
    ctx.charge_entities(1, "3DXML appearance binding")?;
    sink.ir
        .model
        .appearance_bindings
        .push(AppearanceBinding::new(id, target, appearance));
    Ok(())
}

fn same_color(a: RgbaColor, b: RgbaColor) -> bool {
    [(a.r, b.r), (a.g, b.g), (a.b, b.b), (a.a, b.a)]
        .into_iter()
        .all(|(a, b)| (a - b).abs() <= COLOR_TOLERANCE)
}

pub(crate) fn channel_name(channel: u32) -> String {
    format!("UV{channel}")
}

/// The mesh with its texture coordinates and face groups.
///
/// A coordinate of one value lies on the `u` axis. Of three values the first
/// two are the texture coordinate and all three are kept as a channel.
fn build_mesh(
    id: TessellationId,
    mesh: TessellationMesh<FinitePoint3, FiniteVector3>,
    uvs: Vec<UvSet>,
    groups: Vec<TessellationTriangleGroup>,
) -> Result<Tessellation, String> {
    let mut coordinates = Vec::with_capacity(uvs.len());
    let mut channels = Vec::new();
    for set in uvs {
        let name = NonBlankString::new(channel_name(set.channel)).ok_or("unnamed channel")?;
        let values = set
            .values
            .chunks_exact(usize::from(set.dimension.max(1)))
            .map(|tuple| {
                FinitePoint2::new(Point2::new(
                    tuple.first().copied().unwrap_or(0.0),
                    tuple.get(1).copied().unwrap_or(0.0),
                ))
            })
            .collect::<Option<Vec<_>>>()
            .ok_or("a texture coordinate is not finite")?;
        coordinates.push(TextureCoordinates {
            values,
            ..TextureCoordinates::new(name, TextureCoordinateAddressing::Vertex)
        });
        if set.dimension == 3 {
            let channel = TessellationChannel::new(
                ChannelAddressing::Vertex {},
                24,
                cadmpeg_ir::codec_name!("3dxml:texture_coordinates_3d"),
                Some(set.channel),
                set.values
                    .iter()
                    .flat_map(|value| value.to_le_bytes())
                    .collect(),
            )
            .map_err(|error| error.to_string())?;
            channels.push(channel);
        }
    }
    let mut tessellation =
        Tessellation::from_parts(id, mesh, channels).map_err(|error| error.to_string())?;
    if !coordinates.is_empty() {
        tessellation = tessellation
            .with_texture_coordinates(coordinates)
            .map_err(|error| error.to_string())?;
    }
    tessellation
        .with_triangle_groups(groups)
        .map_err(|error| error.to_string())
}
