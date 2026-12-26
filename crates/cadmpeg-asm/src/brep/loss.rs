// SPDX-License-Identifier: Apache-2.0
//! What a kernel decode left out or assumed, and the retention of the source
//! records that hold it.

use super::attributes::UNNAMED_RECORD;
use super::stats::{self, Stats};
use super::transfer::AsmTransferRemainder;
use super::{
    ApproximatedProceduralCurveEdge, AsmBrep, UnboundedFace, UndecodedProceduralCurveEdge,
};
use cadmpeg_core::decode::{ArenaClass, DecodeContext};
use cadmpeg_core::text::write_separated;
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::ProceduralCurve;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::UnknownRecord;
use cadmpeg_ir::SourceFidelity;
use std::collections::BTreeMap;
use std::fmt;

/// Format the diagnostic message for a procedural curve support side that
/// retains its native parameter curve without a neutral surface chart.
#[must_use]
pub fn unmapped_support_chart_message(curve_id: &str, side: usize) -> String {
    format!(
        "Curve {curve_id} support side {side} retains its native pcurve without a neutral surface chart"
    )
}

/// The message of each support side of `curves` that keeps a native parameter
/// curve without a neutral surface.
pub fn unmapped_support_charts(curves: &[ProceduralCurve]) -> impl Iterator<Item = String> + '_ {
    curves.iter().flat_map(|curve| {
        curve
            .unmapped_support_sides()
            .map(|side| unmapped_support_chart_message(curve.id.as_str(), side))
    })
}

type Kinds = BTreeMap<String, usize>;

/// Why the decode kept a source record beside the document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetainedKind {
    /// A tolerant vertex whose tolerance is not positive and finite.
    Vertex,
    /// A tolerant edge whose tolerance is not positive and finite.
    Edge,
    /// A shell without admissible members or owner.
    Shell,
    /// A record whose name has no leading component.
    Unnamed,
    /// A carrier record that the decode did not type.
    Carrier,
}

impl RetainedKind {
    /// Reads the kind from the identity that the decode gives a retained
    /// record.
    #[must_use]
    pub fn of(record: &UnknownRecord) -> Self {
        let id = record.id().as_str();
        let scope = id.split_once('#').map_or(id, |(scope, _)| scope);
        match scope.rsplit(':').next() {
            Some("tvertex") => Self::Vertex,
            Some("tedge") => Self::Edge,
            Some("shell") => Self::Shell,
            Some(UNNAMED_RECORD) => Self::Unnamed,
            _ => Self::Carrier,
        }
    }

    /// Whether the record holds content that no typed arena states. A
    /// tolerant vertex or edge is in the topology without its tolerance.
    #[must_use]
    pub fn is_untyped(self) -> bool {
        !matches!(self, Self::Vertex | Self::Edge)
    }
}

/// One thing that a kernel decode left out or assumed. The text names what is
/// lost and what remains; each format gives the loss its own code.
#[derive(Debug, Clone, Copy)]
pub enum AsmLoss<'a> {
    /// The document keeps a source record beside the typed model.
    RecordRetained(RetainedKind),
    /// A face record states no loop on a surface that no face covers whole.
    FaceBoundaryUnstated(&'a UnboundedFace),
    /// Face records state no surface record, so the document holds no face for
    /// them.
    FacesWithoutSurface {
        /// The faces, by the form of the surface reference.
        faces: &'a Kinds,
    },
    /// Faces rest on surface records without a decoded carrier.
    SurfaceUndecoded {
        /// The faces, by native construction kind.
        faces: &'a Kinds,
    },
    /// Faces rest on `mesh_surface` records, which state no exact surface.
    SurfaceDelegatedToMesh {
        /// The number of faces.
        faces: usize,
    },
    /// Surface constructions are not typed; their solved caches are read.
    SurfaceCacheUntyped {
        /// The number of constructions.
        surfaces: usize,
    },
    /// Blend constructions are read without their native fields.
    SurfaceFieldsUnprojected {
        /// The number of constructions.
        surfaces: usize,
    },
    /// Edges rest on curve records without a decoded carrier.
    CurveUndecoded {
        /// The curve references, by native record name.
        kinds: &'a Kinds,
        /// The edges.
        edges: &'a [UndecodedProceduralCurveEdge],
    },
    /// Edges carry a curve fitted to the intersection of their surfaces.
    CurveApproximated(&'a [ApproximatedProceduralCurveEdge]),
    /// Coedges name parameter curve records without a decoded carrier.
    PcurveUndecoded {
        /// The coedges, by native record name.
        coedges: &'a Kinds,
    },
    /// Tolerant coedges state a use curve whose interval decreases.
    UseCurveIntervalInvalid {
        /// The number of coedges.
        coedges: usize,
    },
    /// Rolling-ball blends resolve one of two supports.
    BlendSupportPartial {
        /// The number of blends.
        blends: usize,
    },
    /// Helix records store the zero vector as the axis.
    HelixAxisAssumed {
        /// The number of curves.
        curves: usize,
    },
    /// Tolerant coedges of a save format whose extension layout is unsettled.
    TolerantCoedgeExtensionUnsettled {
        /// The number of coedges.
        coedges: usize,
    },
    /// Tolerant coedges whose extension fields fit no settled layout.
    TolerantCoedgeExtensionTailUnread {
        /// The number of coedges.
        coedges: usize,
    },
    /// Records of kinds that the decode does not read are not in the document.
    RecordsUnread {
        /// The number of records.
        records: usize,
    },
}

/// Every reportable post-decode kernel loss: every [`AsmLoss`] except
/// [`RetainedKind::Carrier`] (which is accounted for by the retained unknown
/// record or its carrier loss) plus every unmapped procedural-curve support
/// chart from [`unmapped_support_charts`].
#[derive(Debug, Clone, Copy)]
pub enum SettledLoss<'a> {
    /// A tolerant vertex whose tolerance is not positive and finite.
    VertexToleranceUnresolved,
    /// A tolerant edge whose tolerance is not positive and finite.
    EdgeToleranceUnresolved,
    /// A shell without admissible members or owner.
    ShellUnprojected,
    /// A record whose name has no leading component.
    RecordNameUnresolved,
    /// A face record states no loop on a surface that no face covers whole.
    FaceBoundaryUnstated(&'a UnboundedFace),
    /// Face records state no surface record, so the document holds no face for
    /// them.
    FacesWithoutSurface {
        /// The faces, by the form of the surface reference.
        faces: &'a Kinds,
    },
    /// Faces rest on surface records without a decoded carrier.
    SurfaceUndecoded {
        /// The faces, by native construction kind.
        faces: &'a Kinds,
    },
    /// Faces rest on `mesh_surface` records, which state no exact surface.
    SurfaceDelegatedToMesh {
        /// The number of faces.
        faces: usize,
    },
    /// Surface constructions are not typed; their solved caches are read.
    SurfaceCacheUntyped {
        /// The number of constructions.
        surfaces: usize,
    },
    /// Blend constructions are read without their native fields.
    SurfaceFieldsUnprojected {
        /// The number of constructions.
        surfaces: usize,
    },
    /// Edges rest on curve records without a decoded carrier.
    CurveUndecoded {
        /// The curve references, by native record name.
        kinds: &'a Kinds,
        /// The edges.
        edges: &'a [UndecodedProceduralCurveEdge],
    },
    /// Edges carry a curve fitted to the intersection of their surfaces.
    CurveApproximated(&'a [ApproximatedProceduralCurveEdge]),
    /// Coedges name parameter curve records without a decoded carrier.
    PcurveUndecoded {
        /// The coedges, by native record name.
        coedges: &'a Kinds,
    },
    /// Tolerant coedges state a use curve whose interval decreases.
    UseCurveIntervalInvalid {
        /// The number of coedges.
        coedges: usize,
    },
    /// Rolling-ball blends resolve one of two supports.
    BlendSupportPartial {
        /// The number of blends.
        blends: usize,
    },
    /// Helix records store the zero vector as the axis.
    HelixAxisAssumed {
        /// The number of curves.
        curves: usize,
    },
    /// Tolerant coedges of a save format whose extension layout is unsettled.
    TolerantCoedgeExtensionUnsettled {
        /// The number of coedges.
        coedges: usize,
    },
    /// Tolerant coedges whose extension fields fit no settled layout.
    TolerantCoedgeExtensionTailUnread {
        /// The number of coedges.
        coedges: usize,
    },
    /// Records of kinds that the decode does not read are not in the document.
    RecordsUnread {
        /// The number of records.
        records: usize,
    },
    /// A procedural curve support side retaining its native pcurve without a
    /// neutral surface chart.
    UnmappedSupportChart {
        /// The procedural curve identity.
        curve: &'a str,
        /// The zero-based support side index.
        side: usize,
    },
}

impl<'a> SettledLoss<'a> {
    fn from_asm(loss: AsmLoss<'a>) -> Option<Self> {
        Some(match loss {
            AsmLoss::RecordRetained(RetainedKind::Vertex) => Self::VertexToleranceUnresolved,
            AsmLoss::RecordRetained(RetainedKind::Edge) => Self::EdgeToleranceUnresolved,
            AsmLoss::RecordRetained(RetainedKind::Shell) => Self::ShellUnprojected,
            AsmLoss::RecordRetained(RetainedKind::Unnamed) => Self::RecordNameUnresolved,
            AsmLoss::RecordRetained(RetainedKind::Carrier) => return None,
            AsmLoss::FaceBoundaryUnstated(face) => Self::FaceBoundaryUnstated(face),
            AsmLoss::FacesWithoutSurface { faces } => Self::FacesWithoutSurface { faces },
            AsmLoss::SurfaceUndecoded { faces } => Self::SurfaceUndecoded { faces },
            AsmLoss::SurfaceDelegatedToMesh { faces } => Self::SurfaceDelegatedToMesh { faces },
            AsmLoss::SurfaceCacheUntyped { surfaces } => Self::SurfaceCacheUntyped { surfaces },
            AsmLoss::SurfaceFieldsUnprojected { surfaces } => {
                Self::SurfaceFieldsUnprojected { surfaces }
            }
            AsmLoss::CurveUndecoded { kinds, edges } => Self::CurveUndecoded { kinds, edges },
            AsmLoss::CurveApproximated(edges) => Self::CurveApproximated(edges),
            AsmLoss::PcurveUndecoded { coedges } => Self::PcurveUndecoded { coedges },
            AsmLoss::UseCurveIntervalInvalid { coedges } => {
                Self::UseCurveIntervalInvalid { coedges }
            }
            AsmLoss::BlendSupportPartial { blends } => Self::BlendSupportPartial { blends },
            AsmLoss::HelixAxisAssumed { curves } => Self::HelixAxisAssumed { curves },
            AsmLoss::TolerantCoedgeExtensionUnsettled { coedges } => {
                Self::TolerantCoedgeExtensionUnsettled { coedges }
            }
            AsmLoss::TolerantCoedgeExtensionTailUnread { coedges } => {
                Self::TolerantCoedgeExtensionTailUnread { coedges }
            }
            AsmLoss::RecordsUnread { records } => Self::RecordsUnread { records },
        })
    }

    fn as_asm(&self) -> Option<AsmLoss<'a>> {
        Some(match *self {
            Self::VertexToleranceUnresolved => AsmLoss::RecordRetained(RetainedKind::Vertex),
            Self::EdgeToleranceUnresolved => AsmLoss::RecordRetained(RetainedKind::Edge),
            Self::ShellUnprojected => AsmLoss::RecordRetained(RetainedKind::Shell),
            Self::RecordNameUnresolved => AsmLoss::RecordRetained(RetainedKind::Unnamed),
            Self::FaceBoundaryUnstated(face) => AsmLoss::FaceBoundaryUnstated(face),
            Self::FacesWithoutSurface { faces } => AsmLoss::FacesWithoutSurface { faces },
            Self::SurfaceUndecoded { faces } => AsmLoss::SurfaceUndecoded { faces },
            Self::SurfaceDelegatedToMesh { faces } => AsmLoss::SurfaceDelegatedToMesh { faces },
            Self::SurfaceCacheUntyped { surfaces } => AsmLoss::SurfaceCacheUntyped { surfaces },
            Self::SurfaceFieldsUnprojected { surfaces } => {
                AsmLoss::SurfaceFieldsUnprojected { surfaces }
            }
            Self::CurveUndecoded { kinds, edges } => AsmLoss::CurveUndecoded { kinds, edges },
            Self::CurveApproximated(edges) => AsmLoss::CurveApproximated(edges),
            Self::PcurveUndecoded { coedges } => AsmLoss::PcurveUndecoded { coedges },
            Self::UseCurveIntervalInvalid { coedges } => {
                AsmLoss::UseCurveIntervalInvalid { coedges }
            }
            Self::BlendSupportPartial { blends } => AsmLoss::BlendSupportPartial { blends },
            Self::HelixAxisAssumed { curves } => AsmLoss::HelixAxisAssumed { curves },
            Self::TolerantCoedgeExtensionUnsettled { coedges } => {
                AsmLoss::TolerantCoedgeExtensionUnsettled { coedges }
            }
            Self::TolerantCoedgeExtensionTailUnread { coedges } => {
                AsmLoss::TolerantCoedgeExtensionTailUnread { coedges }
            }
            Self::RecordsUnread { records } => AsmLoss::RecordsUnread { records },
            Self::UnmappedSupportChart { .. } => return None,
        })
    }
}

impl fmt::Display for SettledLoss<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(loss) = self.as_asm() {
            return loss.fmt(formatter);
        }
        if let Self::UnmappedSupportChart { curve, side } = *self {
            return formatter.write_str(&unmapped_support_chart_message(curve, side));
        }
        Ok(())
    }
}

/// Settle every reportable [`AsmLoss`] and every unmapped support chart on
/// `procedural_curves` into typed host [`LossNote`]s.
///
/// [`RetainedKind::Carrier`] records are excluded because their carrier loss or
/// retained unknown record accounts for them; every other variant must be
/// mapped by `map` so hosts cannot silently drop kernel losses.
pub fn settle_losses<'a>(
    asm_losses: impl IntoIterator<Item = AsmLoss<'a>>,
    procedural_curves: &'a [ProceduralCurve],
    mut map: impl FnMut(SettledLoss<'a>) -> LossNote,
) -> Vec<LossNote> {
    let mut notes = Vec::new();
    for loss in asm_losses {
        if let Some(settled) = SettledLoss::from_asm(loss) {
            notes.push(map(settled));
        }
    }
    for curve in procedural_curves {
        for side in curve.unmapped_support_sides() {
            notes.push(map(SettledLoss::UnmappedSupportChart {
                curve: curve.id.as_str(),
                side,
            }));
        }
    }
    notes
}

/// Counts by kind, as `kind=count` separated by commas.
pub struct KindCounts<'a>(pub &'a Kinds);

impl fmt::Display for KindCounts<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write_separated(formatter, self.0, ", ", |formatter, (name, count)| {
            write!(formatter, "{name}={count}")
        })
    }
}

fn edge_ids<'a>(edges: impl Iterator<Item = &'a cadmpeg_ir::ids::EdgeId>) -> Vec<&'a str> {
    let mut ids = edges
        .map(cadmpeg_ir::ids::EdgeId::as_str)
        .collect::<Vec<_>>();
    ids.sort_unstable();
    ids.dedup();
    ids
}

impl fmt::Display for AsmLoss<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::RecordRetained(kind) => formatter.write_str(match kind {
                RetainedKind::Vertex => "evaluated vertex tolerance is not positive and finite; tolerance left unset; source record retained",
                RetainedKind::Edge => "edge tolerance is not positive and finite; tolerance left unset; source record retained",
                RetainedKind::Shell => "shell has no admissible members or owner; shell omitted from region references; source record retained",
                RetainedKind::Unnamed => "record name has no leading component; identity uses its record-table index; source record retained",
                RetainedKind::Carrier => "carrier record is not typed; source record retained",
            }),
            Self::FaceBoundaryUnstated(face) => write!(
                formatter,
                "face record {} states no loop on a {}, which no face covers whole: face {} is stated partial",
                face.record_index,
                face.surface_kind,
                face.face.as_str()
            ),
            Self::FacesWithoutSurface { faces } => write!(
                formatter,
                "{} face record(s) state no surface record; the document holds no face for them. References: {}",
                faces.values().sum::<usize>(),
                KindCounts(faces)
            ),
            Self::SurfaceUndecoded { faces } => write!(
                formatter,
                "{} face(s) rest on procedural surface constructions without a decoded carrier",
                faces.values().sum::<usize>()
            ),
            Self::SurfaceDelegatedToMesh { faces } => write!(
                formatter,
                "{faces} face(s) use zero-payload mesh_surface sentinels. Their exact surfaces are absent by definition; the emitted unknown surface preserves that distinction from tessellation attributes"
            ),
            Self::SurfaceCacheUntyped { surfaces } => write!(
                formatter,
                "{surfaces} surface construction(s) are untyped; solved caches and source records retained"
            ),
            Self::SurfaceFieldsUnprojected { surfaces } => write!(
                formatter,
                "{surfaces} blend construction(s) decode without their native fields: the revision-0 integer and double, calibrated enum, side support kinds, locations and bounds, subtype bounds, fit tolerances, discontinuity arrays, and trailing curve slot and Booleans"
            ),
            Self::CurveUndecoded { kinds, edges } => {
                write!(
                    formatter,
                    "{} edge(s) reference a procedural intcurve/spline 3D curve with no decodable inline B-spline cache; the edge was emitted with its vertices and parameter range but no attributed curve carrier. Native kinds: {}",
                    kinds.values().sum::<usize>(),
                    KindCounts(kinds)
                )?;
                if edges.is_empty() {
                    return Ok(());
                }
                formatter.write_str(". Edges: ")?;
                write_separated(
                    formatter,
                    edge_ids(edges.iter().map(|edge| &edge.edge)),
                    ", ",
                    |formatter, id| write!(formatter, "{id}"),
                )
            }
            Self::CurveApproximated(edges) => {
                write!(
                    formatter,
                    "{} cacheless procedural intcurve edge(s) recovered with a fitted cubic B-spline approximation along adjacent surfaces (max residual {:.3e} mm): ",
                    edges.len(),
                    edges.iter().map(|edge| edge.max_residual).fold(0.0_f64, f64::max)
                )?;
                write_separated(
                    formatter,
                    edge_ids(edges.iter().map(|edge| &edge.edge)),
                    ", ",
                    |formatter, id| write!(formatter, "{id}"),
                )
            }
            Self::PcurveUndecoded { coedges } => write!(
                formatter,
                "{} coedge(s) name a pcurve record with no decodable 2D carrier; those coedges carry no pcurve. Source kinds: {}",
                coedges.values().sum::<usize>(),
                KindCounts(coedges)
            ),
            Self::UseCurveIntervalInvalid { coedges } => write!(
                formatter,
                "{coedges} tolerant-coedge use curve(s) have decreasing carrier endpoints; use curves omitted; coedges and native intervals retained"
            ),
            Self::BlendSupportPartial { blends } => write!(
                formatter,
                "{blends} rolling-ball blend definition(s) retain their signed radius and solved cache, but only one of two native supports resolved"
            ),
            Self::HelixAxisAssumed { curves } => write!(
                formatter,
                "{curves} helix curve record(s) store the zero vector as the axis; stored center, major, minor and pitch vectors, apex factor and interval retained; axis stated as the unit vector of the stored major x minor"
            ),
            Self::TolerantCoedgeExtensionUnsettled { coedges } => write!(
                formatter,
                "{coedges} tolerant coedge record(s) of save format 213 or 215 keep their parameter interval; their extension fields are not read because the layout of that save format is unsettled"
            ),
            Self::TolerantCoedgeExtensionTailUnread { coedges } => write!(
                formatter,
                "{coedges} tolerant coedge record(s) keep their parameter interval; their extension fields are not read because the save format states no settled layout or the stored fields do not match it"
            ),
            Self::RecordsUnread { records } => write!(
                formatter,
                "{records} record(s) of kinds that the decoder does not read are not in the document"
            ),
        }
    }
}

impl AsmBrep {
    /// What the decode of this graph left out or assumed.
    #[must_use]
    pub fn losses(&self) -> Vec<AsmLoss<'_>> {
        losses(
            &self.unknowns,
            &self.unbounded_faces,
            &self.stats,
            &self.undecoded_procedural_curve_edges,
            &self.approximated_procedural_curve_edges,
        )
    }
}

impl AsmTransferRemainder {
    /// What the decode of the transferred graph left out or assumed. The
    /// withheld records are not part of it: each is given up as a part.
    #[must_use]
    pub fn losses(&self) -> Vec<AsmLoss<'_>> {
        losses(
            &self.unknowns,
            &self.unbounded_faces,
            &self.stats,
            &self.undecoded_procedural_curve_edges,
            &self.approximated_procedural_curve_edges,
        )
    }
}

fn losses<'a>(
    unknowns: &'a [UnknownRecord],
    unbounded_faces: &'a [UnboundedFace],
    stats: &'a Stats,
    undecoded_edges: &'a [UndecodedProceduralCurveEdge],
    approximated_edges: &'a [ApproximatedProceduralCurveEdge],
) -> Vec<AsmLoss<'a>> {
    let Stats {
        missing_face_surface_kinds,
        unknown_surface_kinds,
        mesh_surface_faces,
        nurbs_surfaces: _,
        nurbs_curves: _,
        procedural_curve_kinds,
        undecoded_pcurve_kinds,
        partial_procedural_supports,
        other_record_kinds,
        helix_axes_assumed,
    } = stats;
    let mut cached_surfaces = 0;
    let mut unprojected_surfaces = 0;
    let mut invalid_use_curves = 0;
    let mut unsettled_extensions = 0;
    let mut unread_extension_tails = 0;
    let mut unread_records = 0;
    for (kind, &count) in other_record_kinds {
        match kind.as_str() {
            stats::CACHED_SURFACE_UNTYPED => cached_surfaces = count,
            stats::SURFACE_FIELDS_UNPROJECTED => unprojected_surfaces = count,
            stats::INVALID_USE_CURVE_INTERVAL => invalid_use_curves = count,
            stats::TCOEDGE_EXTENSION_UNSETTLED => unsettled_extensions = count,
            stats::TCOEDGE_EXTENSION_TAIL_UNREAD => unread_extension_tails = count,
            stats::TEDGE_TOLERANCE_UNRESOLVED => {}
            _ => unread_records += count,
        }
    }

    let mut losses = Vec::with_capacity(unknowns.len() + unbounded_faces.len());
    losses.extend(
        unknowns
            .iter()
            .map(|record| AsmLoss::RecordRetained(RetainedKind::of(record))),
    );
    losses.extend(unbounded_faces.iter().map(AsmLoss::FaceBoundaryUnstated));
    if !missing_face_surface_kinds.is_empty() {
        losses.push(AsmLoss::FacesWithoutSurface {
            faces: missing_face_surface_kinds,
        });
    }
    if !unknown_surface_kinds.is_empty() {
        losses.push(AsmLoss::SurfaceUndecoded {
            faces: unknown_surface_kinds,
        });
    }
    if *mesh_surface_faces > 0 {
        losses.push(AsmLoss::SurfaceDelegatedToMesh {
            faces: *mesh_surface_faces,
        });
    }
    if cached_surfaces > 0 {
        losses.push(AsmLoss::SurfaceCacheUntyped {
            surfaces: cached_surfaces,
        });
    }
    if unprojected_surfaces > 0 {
        losses.push(AsmLoss::SurfaceFieldsUnprojected {
            surfaces: unprojected_surfaces,
        });
    }
    if !procedural_curve_kinds.is_empty() {
        losses.push(AsmLoss::CurveUndecoded {
            kinds: procedural_curve_kinds,
            edges: undecoded_edges,
        });
    }
    if !approximated_edges.is_empty() {
        losses.push(AsmLoss::CurveApproximated(approximated_edges));
    }
    if !undecoded_pcurve_kinds.is_empty() {
        losses.push(AsmLoss::PcurveUndecoded {
            coedges: undecoded_pcurve_kinds,
        });
    }
    if invalid_use_curves > 0 {
        losses.push(AsmLoss::UseCurveIntervalInvalid {
            coedges: invalid_use_curves,
        });
    }
    if *partial_procedural_supports > 0 {
        losses.push(AsmLoss::BlendSupportPartial {
            blends: *partial_procedural_supports,
        });
    }
    if *helix_axes_assumed > 0 {
        losses.push(AsmLoss::HelixAxisAssumed {
            curves: *helix_axes_assumed,
        });
    }
    if unsettled_extensions > 0 {
        losses.push(AsmLoss::TolerantCoedgeExtensionUnsettled {
            coedges: unsettled_extensions,
        });
    }
    if unread_extension_tails > 0 {
        losses.push(AsmLoss::TolerantCoedgeExtensionTailUnread {
            coedges: unread_extension_tails,
        });
    }
    if unread_records > 0 {
        losses.push(AsmLoss::RecordsUnread {
            records: unread_records,
        });
    }
    losses
}

/// Keeps the source `records` that a kernel decode of a `format` document did
/// not type. A record that states no class of its content yet, and whose content
/// no typed arena states, is marked to hold model content.
///
/// # Errors
///
/// The refusal of the document's unknown arena, for example of a record whose
/// identity it already holds.
pub fn retain_records(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    fidelity: &mut SourceFidelity,
    format: &str,
    records: Vec<UnknownRecord>,
) -> Result<(), CodecError> {
    let records = records
        .into_iter()
        .map(|record| {
            if record.untyped().is_empty() && RetainedKind::of(&record).is_untyped() {
                record.with_untyped([ArenaClass::Model])
            } else {
                record
            }
        })
        .collect();
    fidelity.attach_native_unknown_records(ir, format, records, ctx)
}

#[cfg(test)]
mod tests;
