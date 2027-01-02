// SPDX-License-Identifier: Apache-2.0
//! XT stream and record emission.
//!
//! The host supplies an [`EmitterProfile`] that names its length scale,
//! refused body kinds, colour attribute family, and product label.
//! [`write_transmit_stream`] writes the neutral-binary transmit form: a `PS`
//! header, the direct base-13006 schema token, and one terminated base-field
//! node sequence. [`write_transmit_stream_with`] optionally adds the
//! ASSEMBLY, INSTANCE, and TRANSFORM records of the [`PartStructure`] that
//! [`part_structure`] states for the model's occurrences and overrides the
//! transmit description. [`mesh_bodies`]
//! states each region-free body that a tessellation names as a body of mesh
//! faces, and [`stated_tessellations`] names the tessellations whose shape a
//! MESH record states. [`writable_model`] states placed carriers and cached
//! procedural carriers in the written families, and omits unreferenced
//! carriers with no written family and polar parameter-space curve uses on
//! edges with a 3D curve, before either writer runs. A write that cannot state
//! records returns [`Refused`], which names them. The
//! compact carrier writers ([`surface_values`],
//! [`curve_values`]) are public because a host patch path
//! reuses them to overwrite retained records in place. [`metres`],
//! [`weighted`], and [`weighted_metres`] state each written length and homogeneous
//! coordinate as the double that the reader maps back to the source value.

mod angle;
mod carrier;
mod construction;
mod describe;
pub(crate) mod length;
mod mesh_body;
mod parts;
mod profile;
mod refusal;
mod transmit;
mod writable;

#[cfg(test)]
mod tests;

pub use carrier::{curve_values, surface_reference, surface_values};
pub use construction::{CarrierId, NamedCarriers, NoConeRecord};
pub use describe::pcurve_kind;
pub use length::{metres, weighted, weighted_metres};
pub use mesh_body::{mesh_bodies, MeshBodies, RestatedBodyKind};
pub use parts::{
    part_structure, AssumedOccurrence, OccurrenceAssumption, OccurrenceOmission, OmittedOccurrence,
    PartStructure,
};
pub use profile::EmitterProfile;
pub use refusal::{RecordRefusal, Refused};
pub use transmit::{
    stated_tessellations, write_transmit_header, write_transmit_stream, write_transmit_stream_with,
};
pub use writable::{
    exact_edge_pcurve_uses, writable_model, CarrierFamily, OmissionReason, OmittedCarrier,
    OmittedFace, OpaqueOmission, PcurveUseRecord, ReducedProcedural, WritableModel,
};
