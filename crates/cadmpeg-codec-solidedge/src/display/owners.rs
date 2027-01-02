// SPDX-License-Identifier: Apache-2.0
//! Owners of the display meshes that no decoded body holds
//! (`docs/formats/solidedge.md` §16.3).

use std::collections::BTreeMap;

use cadmpeg_core::decode::{ArenaClass, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
use cadmpeg_ir::ids::AttributeId;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::{Cause, GivenUpPart, Part};
use cadmpeg_ir::CadIr;
use cadmpeg_parasolid::records::PrimaryRecords;

use super::UnownedMesh;
use crate::brep;
use crate::container::DocStreams;
use crate::loss::SolidEdgeLossCode;
use crate::partition;

/// States the body and the partition that own each mesh of `meshes`, where
/// exactly one body of `partitions` has the owner identifier of the mesh.
pub(crate) fn state(
    ctx: &DecodeContext<'_>,
    member: &DocStreams<'_, '_>,
    partitions: &[&str],
    meshes: Vec<UnownedMesh>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
    given_up: &mut Vec<GivenUpPart>,
) -> Result<(), CodecError> {
    let owners = if meshes.iter().any(|mesh| mesh.owner.is_some()) {
        partition_bodies(ctx, member, partitions, given_up)?
    } else {
        BTreeMap::new()
    };
    for mesh in meshes {
        let stated = mesh
            .owner
            .and_then(|owner| Some((owner, owners.get(&owner).copied().flatten()?)));
        let Some((owner, path)) = stated else {
            losses.push(SolidEdgeLossCode::DisplayMeshFaceUnbound.note(format!(
                "display cache level {} could not be bound to a decoded B-rep body; emitted as \
                 a display mesh",
                mesh.level
            )));
            continue;
        };
        ctx.charge_entities(2, "state the owner of a Solid Edge display mesh")?;
        for (name, value) in [
            ("owner-partition", AttributeValue::String(path.to_owned())),
            ("owner-body-key", AttributeValue::Integer(owner.into())),
        ] {
            ir.model.attributes.push(SourceAttribute {
                values: vec![Some(value)],
                ..SourceAttribute::new(
                    AttributeId::compose(
                        &cadmpeg_ir::identity_namespace!("solidedge", "display", "mesh-owner"),
                        cadmpeg_ir::ids::IdentityKey::encode_key_text(&format!(
                            "{}:{name}",
                            mesh.tessellation.as_str()
                        )),
                    ),
                    AttributeTarget::Tessellation(mesh.tessellation.clone()).into(),
                    name.to_owned(),
                )
            });
        }
    }
    Ok(())
}

/// The partition of each body identifier that `partitions` state, or `None`
/// for an identifier that several bodies state.
fn partition_bodies<'s>(
    ctx: &DecodeContext<'_>,
    member: &DocStreams<'_, '_>,
    partitions: &[&'s str],
    given_up: &mut Vec<GivenUpPart>,
) -> Result<BTreeMap<u32, Option<&'s str>>, CodecError> {
    let mut found = BTreeMap::new();
    for &path in partitions {
        let Some(entry) = member.stream(path) else {
            continue;
        };
        let stream_name = cadmpeg_ir::stream_name!("solidedge:").with_suffix(path);
        let view = match member.open_part(ctx, entry)? {
            Ok(view) => view,
            Err(error) => {
                let part = Part::at("solidedge", "partition-owners", 0, &[], [ArenaClass::Model])
                    .in_stream(stream_name)
                    .digest_only();
                given_up.push(cadmpeg_ir::unknown::part::DecodeParts::give_up_part(
                    ctx,
                    part,
                    Cause::Unreadable.of(&error),
                    error,
                )?);
                continue;
            }
        };
        let identifiers = match ctx.run_part(|| {
            let payload = partition::payload(view)?;
            let Some(records) = PrimaryRecords::read(payload.window())? else {
                return Ok(Vec::new());
            };
            Ok(brep::body_identifiers(&brep::index_nodes(&records)?))
        })? {
            Ok(identifiers) => identifiers,
            Err(error) => {
                let part = Part::at(
                    "solidedge",
                    "partition-owners",
                    0,
                    view.window(),
                    [ArenaClass::Model],
                )
                .in_stream(stream_name)
                .digest_only();
                given_up.push(cadmpeg_ir::unknown::part::DecodeParts::give_up_part(
                    ctx,
                    part,
                    Cause::Unreadable.of(&error),
                    error,
                )?);
                continue;
            }
        };
        for identifier in identifiers {
            cadmpeg_core::decode::insert_unique(&mut found, identifier, path);
        }
    }
    Ok(found)
}
