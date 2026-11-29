// SPDX-License-Identifier: Apache-2.0
//! Borrow mesh lanes, addressing tables and channel payloads during serialization.

use super::{
    ChannelAddressing, MeshColors, Meshed, Tessellation, TessellationChannel, TessellationId,
    TessellationMesh, TessellationTextureAssignment, TessellationTriangleGroup, TextureCoordinates,
};
use crate::design::refs::StateRef;
use crate::features::geometry::{FinitePoint3, FiniteVector3};
use crate::provenance::SourceObjectAssociation;
use crate::scalar::NonNegativeReal;
use serde::{Serialize, Serializer};

impl Serialize for Tessellation {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Wire<'a> {
            id: &'a TessellationId,
            of: &'a Meshed,
            #[serde(skip_serializing_if = "Option::is_none")]
            state: Option<&'a StateRef>,
            #[serde(skip_serializing_if = "Option::is_none")]
            chordal_deflection: Option<f64>,
            #[serde(skip_serializing_if = "Option::is_none")]
            source_object: Option<&'a SourceObjectAssociation>,
            mesh: &'a TessellationMesh<FinitePoint3, FiniteVector3>,
            feature_edges: &'a Vec<[u32; 2]>,
            triangle_groups: &'a Vec<TessellationTriangleGroup>,
            texture_assignments: &'a Vec<TessellationTextureAssignment>,
            texture_coordinates: &'a Vec<TextureCoordinates>,
            #[serde(skip_serializing_if = "Option::is_none")]
            colors: Option<&'a MeshColors>,
            channels: &'a [TessellationChannel],
            #[serde(skip_serializing_if = "Option::is_none")]
            native_ref: Option<&'a String>,
        }
        Wire {
            id: &self.id,
            of: &self.of,
            state: self.state.as_ref(),
            chordal_deflection: self.chordal_deflection.map(NonNegativeReal::get),
            source_object: self.source_object.as_ref(),
            mesh: &self.mesh,
            feature_edges: &self.feature_edges,
            triangle_groups: &self.triangle_groups,
            texture_assignments: &self.texture_assignments,
            texture_coordinates: &self.texture_coordinates,
            colors: self.colors.as_ref(),
            channels: &self.channels,
            native_ref: self.native_ref.as_ref(),
        }
        .serialize(serializer)
    }
}

impl Serialize for TessellationChannel {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Wire<'a> {
            addressing: &'a ChannelAddressing,
            item_size: u32,
            kind: &'a crate::design::names::CodecName,
            #[serde(skip_serializing_if = "Option::is_none")]
            flags: Option<u32>,
            #[serde(with = "crate::bytes")]
            data: &'a [u8],
        }
        Wire {
            addressing: &self.addressing,
            item_size: self.item_size,
            kind: &self.kind,
            flags: self.flags,
            data: &self.data,
        }
        .serialize(serializer)
    }
}
