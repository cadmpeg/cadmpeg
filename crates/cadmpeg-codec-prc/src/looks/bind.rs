// SPDX-License-Identifier: Apache-2.0
//! Style precedence below representation items and appearance bindings.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::{AppearanceBinding, AppearanceTarget};
use cadmpeg_ir::design::configuration::AppearancePrecedence;
use cadmpeg_ir::ids::{AppearanceId, FaceId, TessellationId};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::CadIr;

use crate::ids;
use crate::loss::PrcLossCode;
use crate::model::common::{prc_type, GraphicsContent};
use crate::model::geom::FileStructureExtraGeometry;
use crate::model::tess::{Tess3dCompressed, TessItem};
use crate::model::PrcStreamModel;
use crate::prc::{SectionKind, SectionSpan};
use crate::product::Channels;

use super::resolve::{resolve_globals, AppearancePool, GlobalsInput, GlobalsLook};

/// The styles one tessellated face states.
#[derive(Debug, Default, Clone, PartialEq)]
struct FaceStyle {
    /// One-based style indices; more than one gives a style per primitive.
    styles: Vec<u32>,
    behaviour: u32,
}

/// The styles of the faces of a mesh, each with its face number.
fn face_styles(entry: &TessItem) -> Vec<(usize, FaceStyle)> {
    match entry {
        TessItem::Solid(tess) => tess
            .faces
            .iter()
            .map(|face| FaceStyle {
                styles: face.line_attributes.clone(),
                behaviour: face.behavior.unwrap_or(0),
            })
            .enumerate()
            .collect(),
        TessItem::SolidCompressed(tess) => compressed_face_styles(tess),
        TessItem::Wire(_) | TessItem::Markup(_) => Vec::new(),
    }
}

/// A compressed mesh lists its styles in the order in which its triangles first
/// use the faces: one per face, or one per triangle for a face that says so. Its
/// multi-style flags and behaviour words follow the face numbers. A mesh that
/// states no faces has one entry for all of them.
fn compressed_face_styles(tess: &Tess3dCompressed) -> Vec<(usize, FaceStyle)> {
    // Each used face with its triangle count, in the order of first use. A face
    // number may exceed the triangle count, since a face may have no triangle.
    let mut used = Vec::<(usize, usize)>::new();
    let mut seen = HashMap::<usize, usize>::new();
    for &face in &tess.triangle_faces {
        let Ok(face) = usize::try_from(face) else {
            continue;
        };
        let at = *seen.entry(face).or_insert(used.len());
        if at == used.len() {
            used.push((face, 0));
        }
        if let Some((_, count)) = used.get_mut(at) {
            if let Some(next) = count.checked_add(1) {
                *count = next;
            }
        }
    }
    let multi = tess.multi_line_attr_on_face.as_deref().unwrap_or(&[]);
    let mut attributes = tess.line_attributes.iter().map(|&a| u32::from(a));
    let behaviour = |face: usize| {
        tess.behaviors
            .as_ref()
            .and_then(|b| b.get(face))
            .map_or(0, |&b| u32::from(b))
    };
    if !tess.has_faces {
        let first = attributes.next();
        // One differing entry is enough to report the styles per primitive.
        let other = attributes.find(|&style| Some(style) != first);
        let whole = FaceStyle {
            styles: first.into_iter().chain(other).collect(),
            behaviour: behaviour(0),
        };
        return used
            .into_iter()
            .map(|(face, _)| (face, whole.clone()))
            .collect();
    }
    used.into_iter()
        .map(|(face, triangles)| {
            let count = if multi.get(face) == Some(&true) {
                triangles
            } else {
                1
            };
            let style = FaceStyle {
                styles: attributes.by_ref().take(count).collect(),
                behaviour: behaviour(face),
            };
            (face, style)
        })
        .collect()
}

/// The stream whose graphics tables are read.
#[derive(Clone, Copy)]
pub(crate) struct StreamSource<'a> {
    pub(crate) stream: usize,
    pub(crate) view: View<'a>,
    pub(crate) spans: &'a [Vec<SectionSpan>],
    pub(crate) model: &'a PrcStreamModel,
}

/// One tessellation and the file-structure entry that it comes from.
pub(crate) struct MeshEntry<'a> {
    pub(crate) file_structure: usize,
    pub(crate) tessellation: &'a TessellationId,
    pub(crate) entry: &'a TessItem,
}

/// The appearances of one PRC stream.
pub(crate) struct Looks {
    stream: usize,
    tables: Vec<GlobalsLook>,
    pool: AppearancePool,
    bound: HashSet<String>,
    groups: Option<HashMap<TessellationId, HashSet<String>>>,
    faces: Option<HashSet<FaceId>>,
}

impl Looks {
    /// Reads every file structure's graphics tables and adds the pictures that
    /// check out to the document's assets.
    pub(crate) fn resolve(
        ctx: &DecodeContext<'_>,
        source: &StreamSource<'_>,
        picture_bytes: &mut usize,
        ir: &mut CadIr,
        losses: &mut Vec<LossNote>,
    ) -> Result<Self, CodecError> {
        let &StreamSource {
            stream,
            view,
            spans,
            model,
        } = source;
        let mut tables = Vec::with_capacity(model.file_structures.len());
        let scenes: usize = model
            .file_structures
            .iter()
            .filter_map(|structure| structure.tree.as_ref())
            .flat_map(|tree| &tree.products)
            .map(|occurrence| occurrence.scene_display_parameters.len())
            .sum();
        for (fs, structure) in model.file_structures.iter().enumerate() {
            let Some(globals) = &structure.globals else {
                tables.push(GlobalsLook::default());
                continue;
            };
            // Uncompressed files are placed relative to their structure header.
            let header = spans
                .get(fs)
                .and_then(|spans| spans.iter().find(|s| s.kind == SectionKind::Header))
                .map_or(0, |span| span.start);
            let input = GlobalsInput {
                view,
                header,
                uncompressed_files: &structure.uncompressed_files,
                stream,
                fs,
                globals,
            };
            tables.push(resolve_globals(ctx, &input, picture_bytes, ir, losses)?);
        }
        if scenes != 0 {
            losses.push(PrcLossCode::SceneDisplayNotTransferred.note(format!(
                "PRC stream[{stream}]: lights, background and default styles of {scenes} scene display record(s) have no neutral carrier"
            )));
        }
        Ok(Self {
            stream,
            tables,
            pool: AppearancePool::new(stream),
            bound: HashSet::new(),
            groups: None,
            faces: None,
        })
    }

    /// Binds the appearance of `channels` to `target`. The first binding of a
    /// target stands. Returns the appearance, or `None` where the channels
    /// state none.
    pub(crate) fn bind(
        &mut self,
        ctx: &DecodeContext<'_>,
        ir: &mut CadIr,
        target: AppearanceTarget,
        channels: &Channels,
        losses: &mut Vec<LossNote>,
    ) -> Result<Option<AppearanceId>, CodecError> {
        let appearance = self
            .pool
            .intern_channels(ctx, &self.tables, channels, losses)?;
        if let Some(appearance) = &appearance {
            self.push(ctx, ir, target, appearance.clone(), channels)?;
        }
        Ok(appearance)
    }

    fn push(
        &mut self,
        ctx: &DecodeContext<'_>,
        ir: &mut CadIr,
        target: AppearanceTarget,
        appearance: AppearanceId,
        channels: &Channels,
    ) -> Result<(), CodecError> {
        if !self.bound.insert(format!("{target:?}")) {
            return Ok(());
        }
        // An occurrence's colour yields to what its prototype states nearer
        // the geometry, unless the occurrence forces it.
        let precedence = matches!(target, AppearanceTarget::Occurrence(_)).then_some(
            if channels.color_forced() {
                AppearancePrecedence::Outer
            } else {
                AppearancePrecedence::Nearest
            },
        );
        let fs = channels.color.map_or(0, |style| style.fs);
        let id = ids::appearance_binding_id(self.stream, fs, &format!("b{}", self.bound.len()))?;
        ctx.charge_entities(1, "PRC appearance binding")?;
        ir.model.appearance_bindings.push(AppearanceBinding {
            precedence,
            ..AppearanceBinding::new(id, target, appearance)
        });
        Ok(())
    }

    /// Binds a tessellation to its item's appearance and each face group that
    /// differs from it to its own. The face styles of `entry` index the style
    /// table of `fs`, the file structure that holds the entry.
    pub(crate) fn bind_mesh(
        &mut self,
        ctx: &DecodeContext<'_>,
        ir: &mut CadIr,
        mesh: &MeshEntry<'_>,
        channels: &Channels,
        losses: &mut Vec<LossNote>,
    ) -> Result<(), CodecError> {
        let &MeshEntry {
            file_structure: fs,
            tessellation,
            entry,
        } = mesh;
        let own = self.bind(
            ctx,
            ir,
            AppearanceTarget::Tessellation(tessellation.clone()),
            channels,
            losses,
        )?;
        let faces = face_styles(entry);
        let mixed = faces
            .iter()
            .filter(|(_, face)| face.styles.windows(2).any(|pair| pair[0] != pair[1]))
            .count();
        for (index, face) in &faces {
            let Some(&first) = face.styles.first() else {
                continue;
            };
            let mut son = *channels;
            son.apply(fs, first, face.behaviour);
            let appearance = self.pool.intern_channels(ctx, &self.tables, &son, losses)?;
            let Some(appearance) = appearance.filter(|a| own.as_ref() != Some(a)) else {
                continue;
            };
            let group = format!("face:{index}");
            let groups = self.groups.get_or_insert_with(|| {
                ir.model
                    .tessellations
                    .iter()
                    .map(|t| {
                        let names = t
                            .triangle_groups()
                            .iter()
                            .filter_map(|g| g.source_id.clone())
                            .collect();
                        (t.id.clone(), names)
                    })
                    .collect()
            });
            if !groups.get(tessellation).is_some_and(|g| g.contains(&group)) {
                continue;
            }
            let target = AppearanceTarget::TriangleGroup {
                tessellation: tessellation.clone(),
                group,
            };
            self.push(ctx, ir, target, appearance, &son)?;
        }
        if mixed != 0 {
            losses.push(PrcLossCode::PrimitiveStyleNotTransferred.note(format!(
                "PRC tessellation {}: {mixed} face(s) state a style per primitive; the first holds for the face",
                tessellation.as_str()
            )));
        }
        Ok(())
    }

    /// Binds the face styles that the extra-geometry section states for one
    /// topological context. Its entries list the faces of all bodies of the
    /// context in order; `bodies` gives each body's face count and channels.
    pub(crate) fn bind_exact_faces(
        &mut self,
        ctx: &DecodeContext<'_>,
        ir: &mut CadIr,
        (fs, context): (usize, usize),
        bodies: &[(usize, Channels)],
        extra: &FileStructureExtraGeometry,
        losses: &mut Vec<LossNote>,
    ) -> Result<(), CodecError> {
        let Some(graphics) = extra.entries.get(context).and_then(|entry| {
            entry
                .context_graphics
                .iter()
                .find(|g| g.element_type == prc_type::TOPO_FACE)
        }) else {
            return Ok(());
        };
        let faces = bodies
            .iter()
            .try_fold(0usize, |sum, (count, _)| sum.checked_add(*count));
        if faces != Some(graphics.elements.len()) {
            losses.push(PrcLossCode::StyleIndexUnresolved.note(format!(
                "PRC stream[{}] fs[{fs}] context {context}: {} face style(s) do not match the face count",
                self.stream,
                graphics.elements.len()
            )));
            return Ok(());
        }
        let mut elements = graphics.elements.iter();
        for (body, (count, channels)) in bodies.iter().enumerate() {
            for face in 0..*count {
                let Some(Some(GraphicsContent {
                    biased_index_of_line_style: style,
                    behavior_bit_field: behaviour,
                    ..
                })) = elements.next().copied()
                else {
                    continue;
                };
                if style == 0 {
                    continue;
                }
                let id = ids::face_id(self.stream, fs, context, body, face)?;
                let faces = self.faces.get_or_insert_with(|| {
                    ir.geometry.faces.iter().map(|f| f.id.clone()).collect()
                });
                if !faces.contains(&id) {
                    continue;
                }
                let mut son = *channels;
                son.apply(fs, style, u32::from(behaviour));
                self.bind(ctx, ir, AppearanceTarget::Face(id), &son, losses)?;
            }
        }
        Ok(())
    }

    /// Adds the appearances that bindings use to the document.
    pub(crate) fn finish(self, ir: &mut CadIr) {
        ir.model.appearances.extend(self.pool.into_appearances());
    }
}
