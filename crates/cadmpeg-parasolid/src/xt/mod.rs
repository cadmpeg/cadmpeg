// SPDX-License-Identifier: Apache-2.0
//! The shared Parasolid XT contract.
//!
//! Hosts keep their containers, stream selection, native object models, and
//! loss vocabularies. This module names the material a host passes in
//! ([`XtStream`]), the result a decode returns ([`XtDecode`]), the facts the
//! shared layer reports ([`issue`]), and the identity scope the host supplies
//! ([`identity::XtIdScope`]). Transmit-header readings live in [`crate::stream`], record
//! boundaries in [`record`], layout value types in the `layout` submodule, the
//! generated fixed-record profile in [`layout_profile`],
//! fixed-record framing in the `framing` submodule, point, analytic, and NURBS
//! carriers in [`carrier`], embedded mesh surfaces in the carrier `mesh`
//! submodule, surface-intersection constructions in [`carrier::intersection`],
//! blend-surface evaluation in [`carrier::blend`], adaptive geometry accounting
//! in [`carrier::geometry_work`], certified local NURBS fits in the carrier
//! `nurbs_fit` submodule, counted-lane extents in the `lane` submodule,
//! attribute and value readings in [`attribute`], the fixed-record topology graph in [`topology`],
//! the per-stream parse cache in [`graph`], neutral IR projection in
//! [`project`], stream and record emission in [`encode`], and the decode
//! driver in [`driver`].
//!
//! A decode reads two profiles. [`identity::XtIdentityProfile`] supplies every
//! minted kind text, the three identity scopes, and the per-stream source
//! name; [`identity::XtAnnotationProfile`] supplies every annotation label.
//! [`identity::ParasolidIdentityProfile`] and
//! [`identity::ParasolidAnnotationProfile`] state the Parasolid defaults, and a
//! host may supply its own. The shared layer mints
//! `<format>:<scope>:<kind>#<key>` and writes labels only through those
//! profiles.

use std::ops::Range;

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::native::unknown::UnknownRecord;

use crate::{Carrier, OwnedSchemaToken};

pub mod attribute;
pub mod carrier;
pub mod driver;
pub mod emitted;
pub mod encode;
pub mod file;
pub(crate) mod flight;
pub(crate) mod framing;
pub mod give_up;
pub mod graph;
pub mod grouping;
pub mod identity;
pub mod issue;
pub(crate) mod lane;
pub(crate) mod layout;
pub mod layout_profile;
pub mod node_kind;
pub mod policy;
pub mod project;
pub mod record;
pub mod topology;
pub mod transfer;
pub(crate) mod vec3_at;

use self::driver::{XtLossFacts, XtStats};
use self::issue::XtProjectIssue;

/// The body form a Parasolid stream declares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum XtKind {
    /// A `(partition)` body snapshot.
    Partition,
    /// A `(deltas)` edit overlay.
    Deltas,
    /// A `TRANSMIT` body without a named subtype.
    Plain,
    /// A retained Parasolid payload without a recognized description.
    Unresolved,
    /// A payload that is not a Parasolid body.
    Preview,
}

impl XtKind {
    /// The stable label this declared form uses in stream names and reports.
    ///
    /// A retained payload whose description is unresolved reports as plain, the
    /// form its bytes contribute to.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Partition => "partition",
            Self::Deltas => "deltas",
            Self::Plain | Self::Unresolved => "plain",
            Self::Preview => "preview",
        }
    }
}

/// Where a host read one stream and how it stored the bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XtOrigin {
    /// Host location carrying the stream.
    pub carrier: Carrier,
    /// Byte offset of the stream in the host file.
    pub offset: usize,
    /// Whether the container stored the stream compressed.
    pub compressed: bool,
}

/// One Parasolid stream offered to the shared XT layer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XtStream<'a> {
    /// Inflated stream bytes.
    pub bytes: &'a [u8],
    /// Where the host read the stream.
    pub origin: XtOrigin,
    /// Declared stream form.
    pub kind: XtKind,
    /// Schema token the transmit header declares.
    pub schema: Option<&'a OwnedSchemaToken>,
    /// The inflated `MESH FILE` sequence that follows the stream and holds the
    /// PSM meshes its MESH records receive.
    pub mesh_file: Option<&'a [u8]>,
}

/// A stream byte range that a bounded read did not consume.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XtRemainder {
    pub(crate) stream: usize,
    pub(crate) range: Range<usize>,
}

/// The neutral result of one shared XT decode.
///
/// The driver returns the neutral IR, its annotations, the retained unknown
/// records, the aggregate and per-record facts it observed, and the census and
/// budget statistics a host report reads.
#[derive(Debug)]
pub struct XtDecode {
    /// Neutral IR built from the streams.
    pub ir: CadIr,
    /// Provenance and exactness annotations of the emitted entities and of
    /// the records the host notes. The host prunes them with
    /// [`project::retain_live_annotations`] after it builds its design layer.
    pub annotations: cadmpeg_ir::Annotations,
    /// Retained unknown records of every stream.
    pub unknowns: Vec<UnknownRecord>,
    /// Stream regions the decode left unconsumed.
    pub remainder: Vec<XtRemainder>,
    /// Topology projection decisions in observation order.
    pub projection_issues: Vec<XtProjectIssue>,
    /// Ordered loss facts the host maps to its loss vocabulary.
    pub losses: XtLossFacts,
    /// Census, budget, and completion statistics.
    pub stats: XtStats,
    /// The carrier records the decode gave up.
    pub given_up: Vec<cadmpeg_ir::unknown::part::GivenUpPart>,
    /// The parts of the streams that the decode gives up once the host
    /// states their loss text, when the decode read streams.
    pub parts: Option<give_up::PendingParts>,
    /// The edges whose tolerance their intersection chart's fit tolerance
    /// raised, with the tolerance each EDGE record states.
    pub chart_edges: std::collections::BTreeMap<
        cadmpeg_ir::ids::EdgeId,
        Option<cadmpeg_ir::scalar::PositiveLength>,
    >,
    /// The curves that copy an intersection chart onto a trim that leaves its
    /// knot domain.
    pub bounded_charts:
        std::collections::BTreeMap<cadmpeg_ir::ids::CurveId, emitted::project::BoundedChart>,
    /// The rail orders in which pcurve completion stated its lanes on
    /// blends, which [`Self::state_rail_orders`] reads.
    pub completed_rail_orders: carrier::blend::CompletedRailOrders,
    /// Boundaries whose curves become available after blend-cache completion.
    pub blend_boundaries: driver::BlendBoundaries,
}

impl XtDecode {
    /// Moves the bodies of a hosted decode into the document of its host, with
    /// their attributes, their unknown records and their annotations, and
    /// returns the ids of the bodies.
    ///
    /// # Errors
    ///
    /// The refusal of [`cadmpeg_ir::Annotations::append`].
    pub fn append_to(
        mut self,
        ir: &mut CadIr,
        unknowns: &mut Vec<UnknownRecord>,
        fidelity: &mut cadmpeg_ir::SourceFidelity,
    ) -> Result<Vec<cadmpeg_ir::ids::BodyId>, cadmpeg_core::CodecError> {
        let bodies = self
            .ir
            .geometry
            .bodies
            .iter()
            .map(|body| body.id.clone())
            .collect();
        ir.geometry.append(self.ir.geometry);
        ir.model.attributes.append(&mut self.ir.model.attributes);
        unknowns.extend(self.unknowns);
        fidelity.annotations.append(self.annotations)?;
        Ok(bodies)
    }

    /// Give up the pending stream parts into `given_up`, and return the loss
    /// of each part. A part that leaves a face partial names only the faces
    /// [`Self::ir`] states.
    ///
    /// # Errors
    ///
    /// Propagates the resource refusal of the give-up.
    pub fn give_up_parts<'b>(
        &mut self,
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        bytes: impl Fn(usize) -> Option<&'b [u8]>,
        note: impl Fn(&issue::XtLoss) -> cadmpeg_ir::report::loss::LossNote,
        given_up: &mut Vec<cadmpeg_ir::unknown::part::GivenUpPart>,
    ) -> Result<Vec<cadmpeg_ir::report::loss::LossNote>, cadmpeg_core::CodecError> {
        let Some(parts) = self.parts.take() else {
            return Ok(Vec::new());
        };
        let stated_faces: std::collections::BTreeSet<&str> = self
            .ir
            .geometry
            .faces
            .iter()
            .map(|face| face.id.as_str())
            .collect();
        parts.give_up(
            ctx,
            bytes,
            note,
            |record| stated_faces.contains(record.as_str()),
            given_up,
        )
    }
}

/// The carrier records that a decode which admits no carrier gave up.
#[derive(Debug)]
pub struct XtRefused {
    /// The given-up carrier records.
    pub given_up: Vec<cadmpeg_ir::unknown::part::GivenUpPart>,
}
