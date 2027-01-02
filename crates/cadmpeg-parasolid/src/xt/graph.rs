// SPDX-License-Identifier: Apache-2.0
//! The per-stream XT parse cache.
//!
//! [`ParsedStreams`] parses every expensive per-stream family once and indexes
//! it by stream ordinal: the fixed-record topology [`Graph`], the offset, blend,
//! swept, spun, trimmed-curve, and surface-curve records, and the
//! surface-intersection scan. The node graph itself belongs to
//! [`crate::xt::topology`]; this module caches the parses built from it.
//!
//! A Deltas stream keeps its sequential record owner and an empty semantic
//! view, so its physical events stay separable from partition semantics.
#![cfg_attr(not(test), deny(clippy::disallowed_methods, clippy::indexing_slicing))]

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use cadmpeg_core::CodecError;

use crate::records::{DeltasRecords, PrimaryRecords};
use crate::xt::carrier::intersection::{self, AbsentLimit, ChartPointLayout, CurveScan};
use crate::xt::carrier::nurbs;
use crate::xt::issue::XtLoss;
use crate::xt::node_kind::NodeKind;
use crate::xt::record::FixedLayout;
use crate::xt::topology::{
    BlendSurface, Graph, OffsetSurface, SpunSurface, SurfaceCurve, SweptSurface, TrimmedCurve,
};
use crate::xt::{XtKind, XtStream};

/// The serialized chart point layout one stream form declares.
#[must_use]
pub fn chart_point_layout(kind: XtKind) -> Option<ChartPointLayout> {
    match kind {
        XtKind::Partition | XtKind::Plain => Some(ChartPointLayout::Xyz3),
        XtKind::Deltas => Some(ChartPointLayout::Ext11),
        XtKind::Unresolved | XtKind::Preview => None,
    }
}

/// One stream's semantic source bytes and retained Deltas record owner.
pub struct TopologyStream<'a> {
    /// Semantic stream bytes; empty for a Deltas stream.
    pub source: &'a [u8],
    pub(crate) deltas: Option<DeltasRecords<'a>>,
}

/// Split every offered stream into its semantic bytes and Deltas owner.
///
/// A Deltas stream contributes no semantic bytes: its partition retains its own
/// input, and the sequential record owner stays separate.
///
/// # Errors
///
/// Returns the host resource refusal when the Deltas framing read fails.
pub fn prepare_topology_streams<'a>(
    streams: &[XtStream<'a>],
) -> Result<Vec<TopologyStream<'a>>, CodecError> {
    let mut semantic = Vec::new();
    for stream in streams {
        let (source, deltas): (&[u8], _) = if stream.kind == XtKind::Deltas {
            (&[], Some(DeltasRecords::read(stream.bytes)?))
        } else {
            (stream.bytes, None)
        };
        semantic.push(TopologyStream { source, deltas });
    }
    Ok(semantic)
}

/// Pair each eligible delta stream with the nearest preceding partition stream
/// of the same schema. `eligible_deltas`, when `Some`, restricts pairing to
/// those delta ordinals; when `None`, every delta stream is eligible.
#[must_use]
pub fn pair_stream_indices(
    streams: &[XtStream<'_>],
    eligible_deltas: Option<&BTreeSet<usize>>,
) -> BTreeMap<usize, Vec<usize>> {
    let mut pairs = BTreeMap::<usize, Vec<usize>>::new();
    let mut latest_partition = BTreeMap::new();
    for (ordinal, stream) in streams.iter().enumerate() {
        if stream.kind == XtKind::Partition {
            latest_partition.insert(stream.schema, ordinal);
            continue;
        }
        if stream.kind != XtKind::Deltas
            || eligible_deltas.is_some_and(|eligible| !eligible.contains(&ordinal))
        {
            continue;
        }
        if let Some(&partition) = latest_partition.get(&stream.schema) {
            pairs.entry(partition).or_default().push(ordinal);
        }
    }
    pairs
}

/// Cached primary topology and geometry. Deltas streams retain an empty view.
pub struct StreamView<'a> {
    /// Original stream bytes; empty for Deltas streams.
    pub source: &'a [u8],
    pub(crate) primary: Option<PrimaryRecords<'a>>,
    /// Topology record graph.
    pub graph: Rc<Graph>,
    /// Type-60 offset surfaces.
    pub offset_surfaces: Vec<OffsetSurface>,
    /// Type-56 rolling-ball blend surfaces.
    pub blend_surfaces: Vec<BlendSurface>,
    pub(crate) swept_surfaces: Vec<SweptSurface>,
    pub(crate) spun_surfaces: Vec<SpunSurface>,
    /// Type-133 trimmed curves.
    pub trimmed_curves: Vec<TrimmedCurve>,
    /// Type-137 surface curves.
    pub surface_curves: Vec<SurfaceCurve>,
    /// Intersection-construction scan.
    pub intersections: CurveScan,
}

impl<'a> StreamView<'a> {
    fn without_geometry(source: &'a [u8], graph: Graph) -> Self {
        StreamView {
            source,
            primary: None,
            graph: Rc::new(graph),
            offset_surfaces: Vec::new(),
            blend_surfaces: Vec::new(),
            swept_surfaces: Vec::new(),
            spun_surfaces: Vec::new(),
            trimmed_curves: Vec::new(),
            surface_curves: Vec::new(),
            intersections: CurveScan::default(),
        }
    }

    fn parse_uniform(
        bytes: &'a [u8],
        kind: XtKind,
        layout: &dyn FixedLayout,
        absent_limit: AbsentLimit,
    ) -> Result<Self, CodecError> {
        let (graph, primary) = Graph::parse_with_primary(bytes, layout)?;
        Self::from_graph(bytes, kind, layout, absent_limit, graph, primary)
    }

    fn from_graph(
        bytes: &'a [u8],
        kind: XtKind,
        layout: &dyn FixedLayout,
        absent_limit: AbsentLimit,
        graph: Graph,
        primary: Option<PrimaryRecords<'a>>,
    ) -> Result<Self, CodecError> {
        let graph = Rc::new(graph);
        Ok(StreamView {
            source: bytes,
            primary,
            offset_surfaces: graph.offset_surfaces(),
            blend_surfaces: graph.blend_surfaces(),
            swept_surfaces: graph.swept_surfaces(),
            spun_surfaces: graph.spun_surfaces(),
            trimmed_curves: graph.trimmed_curves(),
            surface_curves: graph.surface_curves(),
            intersections: match chart_point_layout(kind) {
                Some(point_layout) => intersection::scan_with_graph(
                    layout,
                    bytes,
                    &graph,
                    kind,
                    point_layout,
                    absent_limit,
                )?,
                None => CurveScan::default(),
            },
            graph,
        })
    }
}

struct StreamParse<'a> {
    view: StreamView<'a>,
    deltas: Option<DeltasRecords<'a>>,
}

/// Every expensive per-stream Parasolid parse, once per stream, indexed by
/// stream ordinal. NURBS parsing remains deferred until requested.
pub struct ParsedStreams<'a> {
    streams: Vec<StreamParse<'a>>,
}

impl<'a> ParsedStreams<'a> {
    pub(crate) fn partition(
        primary: PrimaryRecords<'a>,
        layout: &dyn FixedLayout,
        absent_limit: AbsentLimit,
    ) -> Result<Self, CodecError> {
        let graph = Graph::from_primary(&primary, layout)?;
        let view = StreamView::from_graph(
            primary.source(),
            XtKind::Partition,
            layout,
            absent_limit,
            graph,
            Some(primary),
        )?;
        Ok(Self {
            streams: vec![StreamParse { view, deltas: None }],
        })
    }

    /// Parse primary geometry once and retain the Deltas owner for native consumers.
    ///
    /// `layout` is the fixed-record profile the topology graph reads. An
    /// intersection end whose LIMIT is absent is read as
    /// [`AbsentLimit::Refused`].
    ///
    /// # Errors
    ///
    /// Returns the host resource refusal when a bounded stream read fails.
    pub fn parse(streams: &[XtStream<'a>], layout: &dyn FixedLayout) -> Result<Self, CodecError> {
        Self::parse_reading(streams, layout, AbsentLimit::Refused)
    }

    /// Parse as [`Self::parse`] does, with `absent_limit` as the host reading
    /// of an intersection end whose LIMIT is absent.
    ///
    /// # Errors
    ///
    /// Returns the host resource refusal when a bounded stream read fails.
    pub fn parse_reading(
        streams: &[XtStream<'a>],
        layout: &dyn FixedLayout,
        absent_limit: AbsentLimit,
    ) -> Result<Self, CodecError> {
        Self::parse_reading_with_deltas(streams, layout, absent_limit, true)
    }

    pub(crate) fn parse_reading_with_deltas(
        streams: &[XtStream<'a>],
        layout: &dyn FixedLayout,
        absent_limit: AbsentLimit,
        read_deltas: bool,
    ) -> Result<Self, CodecError> {
        let mut topology = if read_deltas {
            Some(prepare_topology_streams(streams)?)
        } else {
            None
        };
        let mut parsed = Vec::new();
        parsed
            .try_reserve_exact(streams.len())
            .map_err(|_| CodecError::Malformed("Parasolid stream list allocation failed".into()))?;
        for (ordinal, stream) in streams.iter().enumerate() {
            let (source, deltas) = match &mut topology {
                Some(topology) => {
                    let entry = topology.get_mut(ordinal).ok_or_else(|| {
                        CodecError::Malformed(
                            "Parasolid topology stream index out of bounds".into(),
                        )
                    })?;
                    (entry.source, entry.deltas.take())
                }
                None if stream.kind == XtKind::Deltas => (&[][..], None),
                None => (stream.bytes, None),
            };
            let view = match stream.kind {
                XtKind::Deltas => {
                    let unestablished = match &deltas {
                        Some(records) => records.unestablished_base(),
                        None => DeltasRecords::header_unestablished_base(stream.bytes),
                    };
                    let graph = unestablished.map_or_else(Graph::default, |unestablished| {
                        Graph::default().with_unestablished_base(unestablished)
                    });
                    StreamView::without_geometry(source, graph)
                }
                XtKind::Preview => StreamView::without_geometry(source, Graph::default()),
                XtKind::Partition | XtKind::Plain | XtKind::Unresolved => {
                    StreamView::parse_uniform(stream.bytes, stream.kind, layout, absent_limit)?
                }
            };
            parsed.push(StreamParse { view, deltas });
        }
        Ok(Self { streams: parsed })
    }

    /// The facts of every primary record the graph left untyped, in stream order.
    #[must_use]
    pub fn primary_facts(&self) -> Vec<XtLoss> {
        self.streams
            .iter()
            .enumerate()
            .flat_map(|(ordinal, stream)| {
                let graph = &stream.view.graph;
                let unread = stream
                    .view
                    .primary
                    .as_ref()
                    .map(PrimaryRecords::unread_losses);
                graph
                    .unestablished_base()
                    .filter(|unestablished| !unestablished.embedded)
                    .map(move |unestablished| XtLoss::SchemaBaseUnestablished {
                        stream: ordinal,
                        base: unestablished.base,
                        offset: unestablished.offset,
                    })
                    .into_iter()
                    .chain(graph.assumed_schema().map(move |assumed| {
                        XtLoss::SchemaFieldListsAssumed {
                            stream: ordinal,
                            schema: assumed.schema,
                            lists: assumed.lists,
                        }
                    }))
                    .chain(
                        unread
                            .and_then(|u| u.nonzero_user_fields)
                            .map(move |words| XtLoss::PrimaryUserFieldsUnread {
                                stream: ordinal,
                                words,
                            }),
                    )
                    .chain(
                        unread
                            .and_then(|u| u.stop_offset)
                            .filter(|&offset| offset >= stream.view.source.len())
                            .map(move |offset| XtLoss::PrimaryFramingStopped {
                                stream: ordinal,
                                offset,
                            }),
                    )
                    .chain(
                        graph
                            .primary_family_counts()
                            .iter()
                            .map(move |(kind, count)| XtLoss::PrimaryFamilyUnread {
                                stream: ordinal,
                                kind: *kind,
                                count: *count,
                            }),
                    )
            })
            .collect()
    }

    /// The framed primary records of the stream at `ordinal`, read once.
    #[must_use]
    pub fn primary(&self, ordinal: usize) -> Option<&crate::records::PrimaryRecords<'a>> {
        self.streams.get(ordinal)?.view.primary.as_ref()
    }

    /// The retained Deltas record owner of the stream at `ordinal`.
    #[must_use]
    pub fn deltas(&self, ordinal: usize) -> Option<&DeltasRecords<'a>> {
        self.streams.get(ordinal)?.deltas.as_ref()
    }

    /// Take every retained Deltas record owner.
    pub fn take_deltas(&mut self) -> Vec<Option<DeltasRecords<'a>>> {
        self.streams
            .iter_mut()
            .map(|stream| stream.deltas.take())
            .collect()
    }

    /// The cached parses of the stream at `ordinal`.
    #[must_use]
    pub fn stream(&self, ordinal: usize) -> &StreamView<'a> {
        &self.streams[ordinal].view
    }

    /// Iterate `(ordinal, parses)` over every stream.
    pub fn iter(&self) -> impl Iterator<Item = (usize, &StreamView<'a>)> {
        self.streams
            .iter()
            .enumerate()
            .map(|(ordinal, stream)| (ordinal, &stream.view))
    }

    /// Parse NURBS geometry for the selected primary stream when requested.
    ///
    /// `layout` is the fixed-record profile the NURBS descriptors read.
    #[must_use]
    pub fn parse_nurbs(&self, ordinal: usize, layout: &dyn FixedLayout) -> nurbs::Parsed {
        let view = self.stream(ordinal);
        if view.graph.of_kind(NodeKind::BSurface).next().is_none()
            && view.graph.of_kind(NodeKind::BCurve).next().is_none()
        {
            return nurbs::Parsed::default();
        }
        let primary = view.primary.as_ref().map(PrimaryRecords::nurbs_records);
        nurbs::parse_records(layout, view.source, &view.graph, primary.as_ref())
    }
}

#[cfg(test)]
mod tests;
