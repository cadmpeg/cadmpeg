// SPDX-License-Identifier: Apache-2.0

mod document_links;
mod flexible;
mod joints;
mod mates;
mod occurrences;
mod part_model;
mod placements;
mod structure;
mod virtual_components;

use crate::container::{Block, BlockName, CompoundStream, ContainerScan, PayloadFamily};
use cadmpeg_ir::products::{ProductDefinition, Storage};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::StreamName;

/// Rotation of +90 degrees about z, written for row vectors as `SolidWorks`
/// stores it, with a translation of 20 mm along y.
const ROTATED: &str = "0 1 0 0 -1 0 0 0 0 0 1 0 0 0.02 0 1";
const SHIFTED_X: &str = "1 0 0 0 0 1 0 0 0 0 1 0 0.003 0 0 1";
const SHIFTED_X_10: &str = "1 0 0 0 0 1 0 0 0 0 1 0 0.01 0 0 1";
const IDENTITY: &str = "1 0 0 0 0 1 0 0 0 0 1 0 0 0 0 1";

/// The projection of the tree of [`tree_with`].
#[track_caller]
fn project_of(references: &str, models: &str) -> super::AssemblyProjection {
    super::project(&ctx(), &tree_with(references, models)).expect("project")
}

/// A top assembly (model 2) that places sub-assembly model 5 twice, a
/// suppressed part, and a hidden virtual part. Model 5 places part model 8 in
/// its `Long` configuration. Model 15 is an inactive flexible configuration of
/// the top assembly and is not walked.
fn tree() -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<swSolidWorks xmlns="http://www.solidworks.com/sw2003/schema" swVersion="17000">
 <swHeader>
  <swFile id="3" swDocType="ASSEMBLY" swPath="C:\work\Top.SLDASM"/>
  <swFile id="6" swDocType="ASSEMBLY" swPath="C:\work\Sub.SLDASM"/>
  <swFile id="9" swDocType="PART" swPath="C:\work\Pin.SLDPRT"/>
  <swFile id="12" swDocType="PART" swPath="Box^Top.sldprt"/>
 </swHeader>
 <swModelList>
  <swModel id="8" swName="Pin" swConfigurationName="Long" swFileRef="9"/>
  <swModel id="13" swName="Box" swConfigurationName="Default" swFileRef="12"/>
  <swModel id="5" swName="Top" swConfigurationName="Default" swFileRef="6">
   <swReference id="14" swName="Pin" swReferenceNumber="1" swModelRef="8" swSuppressed="NO" swHidden="NO" swIsVirtualComponent="NO" swTransform="{SHIFTED_X}"/>
  </swModel>
  <swModel id="2" swName="Top" swConfigurationName="Default" swFileRef="3">
   <swReference id="4" swName="Sub" swReferenceNumber="1" swModelRef="5" swSuppressed="NO" swHidden="NO" swIsVirtualComponent="NO" swTransform="{SHIFTED_X_10}"/>
   <swReference id="7" swName="Sub" swReferenceNumber="2" swModelRef="5" swSuppressed="NO" swHidden="NO" swIsVirtualComponent="NO" swTransform="{ROTATED}"/>
   <swReference id="10" swName="Pin" swReferenceNumber="2" swModelRef="8" swSuppressed="YES" swHidden="NO" swIsVirtualComponent="NO" swTransform="{IDENTITY}"/>
   <swReference id="11" swName="Box" swReferenceNumber="1" swModelRef="13" swSuppressed="NO" swHidden="YES" swIsVirtualComponent="YES" swTransform="{IDENTITY}"/>
  </swModel>
  <swModel id="15" swName="Top" swConfigurationName="Default-_flexible1" swFileRef="3">
   <swReference id="16" swName="Pin" swReferenceNumber="3" swModelRef="8" swSuppressed="NO" swHidden="NO" swIsVirtualComponent="NO" swTransform="{IDENTITY}"/>
  </swModel>
 </swModelList>
 <swConfigurationList>
  <swConfiguration id="1" swName="Default" swMostRecentConfiguration="YES" swModelRef="2"/>
  <swConfiguration id="17" swName="Default-_flexible1" swMostRecentConfiguration="NO" swModelRef="15"/>
 </swConfigurationList>
</swSolidWorks>"#
    )
}
fn ctx() -> cadmpeg_core::decode::DecodeContext<'static> {
    cadmpeg_core::decode::test_support::service_decode_context()
}
fn named_block(section: &str, payload: Vec<u8>) -> Block {
    Block {
        offset: 0,
        type_id: 0x43,
        comp_sz: 0,
        section: BlockName::Named(StreamName::try_from(section.to_owned()).expect("a stream name")),
        family: PayloadFamily::Unknown,
        payload,
        ps_streams: Vec::new(),
        ps_probe_capped: false,
    }
}
fn synthetic_scan(
    blocks: Vec<Block>,
    compound_streams: Vec<CompoundStream>,
) -> ContainerScan<'static> {
    ContainerScan {
        source_image: &[],
        version: None,
        blocks,
        directory: Vec::new(),
        cache_cells: Vec::new(),
        compound_streams,
        solidworks: crate::container::SolidWorksEnvelopeScan::default(),
        given_up: Vec::new(),
        noncanonical: Vec::new(),
        configuration_bodies: false,
    }
}
/// The projection of the assembly document in `scan`.
#[track_caller]
fn projection_of(scan: &ContainerScan<'_>) -> super::AssemblyProjection {
    crate::assembly::read(&ctx(), scan)
        .expect("read")
        .expect("an assembly document")
}
/// One part for each component tree stream of `streams` that gives the
/// stream up as `cause` and states `message`, and no other loss: the
/// give-ups are the one loss of the structure.
fn assert_structure_given_up(
    projection: &super::AssemblyProjection,
    message: &str,
    streams: &[&str],
    cause: cadmpeg_ir::unknown::part::Cause,
) {
    assert!(projection.losses().is_empty(), "{:?}", projection.losses());
    assert_eq!(projection.given_up().len(), streams.len());
    for (part, stream) in projection.given_up().iter().zip(streams) {
        let given_up = part.loss();
        assert_eq!(given_up.code, cause.kind());
        assert!(given_up.message.starts_with(&format!(
            "part component-tree {stream:?} stream={stream:?} offset=0 "
        )));
        assert!(given_up
            .message
            .contains(&format!(" record={}: ", part.id())));
        assert!(given_up.message.contains(message));
        assert!(!given_up.message.contains("sldprt:file:"));
    }
}
fn occurrence<'p>(
    projection: &'p super::AssemblyProjection,
    id: &str,
) -> &'p cadmpeg_ir::products::Occurrence {
    projection
        .occurrences()
        .iter()
        .find(|occurrence| occurrence.id.as_str() == id)
        .unwrap_or_else(|| panic!("occurrence {id}"))
}
fn definition<'p>(projection: &'p super::AssemblyProjection, id: &str) -> &'p ProductDefinition {
    projection
        .definitions()
        .iter()
        .find(|definition| definition.id.as_str() == id)
        .unwrap_or_else(|| panic!("definition {id}"))
}
/// The definition the occurrence `id` places.
fn prototype<'p>(projection: &'p super::AssemblyProjection, id: &str) -> &'p ProductDefinition {
    definition(projection, occurrence(projection, id).prototype.as_str())
}
/// The identities of the occurrences the definition `id` owns, in order.
fn owned<'p>(projection: &'p super::AssemblyProjection, id: &str) -> Vec<&'p str> {
    definition(projection, id)
        .occurrences
        .iter()
        .map(cadmpeg_ir::ids::OccurrenceId::as_str)
        .collect()
}
fn is_local(definition: &ProductDefinition) -> bool {
    !matches!(definition.storage, Storage::External(_))
}
fn unresolved() -> Storage {
    Storage::Embedded
}
fn codes(projection: &super::AssemblyProjection) -> Vec<String> {
    projection
        .losses()
        .iter()
        .cloned()
        .chain(
            projection
                .given_up()
                .iter()
                .map(cadmpeg_ir::unknown::part::GivenUpPart::loss),
        )
        .map(|loss| loss.code.local_code().to_string())
        .collect()
}
fn affine(rows: [[f64; 4]; 3]) -> Transform {
    Transform::affine(rows).expect("finite affine rows")
}
/// A component tree whose root model 2 places the given `swReference`
/// elements, with part model 8 and the extra models given.
fn tree_with(references: &str, models: &str) -> String {
    format!(
        r#"<swSolidWorks>
 <swHeader>
  <swFile id="3" swDocType="ASSEMBLY" swPath="C:\work\Top.SLDASM"/>
  <swFile id="6" swDocType="ASSEMBLY" swPath="C:\work\Sub.SLDASM"/>
  <swFile id="9" swDocType="PART" swPath="C:\work\Pin.SLDPRT"/>
 </swHeader>
 <swModelList>
  <swModel id="8" swFileRef="9"/>
  {models}
  <swModel id="2" swFileRef="3">{references}</swModel>
 </swModelList>
 <swConfigurationList>
  <swConfiguration id="1" swName="Default" swMostRecentConfiguration="YES" swModelRef="2"/>
 </swConfigurationList>
</swSolidWorks>"#
    )
}
/// One `swReference` to `model` with the identity `id`.
fn reference(id: &str, model: &str, transform: &str) -> String {
    format!(
        r#"<swReference id="{id}" swName="Pin" swReferenceNumber="{id}" swModelRef="{model}" swTransform="{transform}"/>"#
    )
}
/// The give-ups of the projection that name `id` given up.
fn charges<'p>(projection: &'p super::AssemblyProjection, id: &str) -> Vec<&'p str> {
    let head = format!("record {id} ");
    projection
        .losses()
        .iter()
        .filter(|loss| cadmpeg_ir::unknown::part::gives_up(&loss.code))
        .filter(|loss| loss.message.starts_with(&head))
        .map(|loss| loss.message.as_str())
        .collect()
}
fn placed(projection: &super::AssemblyProjection, id: &str) -> bool {
    projection
        .occurrences()
        .iter()
        .any(|occurrence| occurrence.id.as_str() == id)
}
/// Column-vector rows of a rotation of +90 degrees about z.
pub(super) const TURN_Z: [[f64; 3]; 3] = [[0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]];
/// Column-vector rows of a rotation of +90 degrees about x.
const TURN_X: [[f64; 3]; 3] = [[1.0, 0.0, 0.0], [0.0, 0.0, -1.0], [0.0, 1.0, 0.0]];
/// `TURN_Z` times `TURN_X`.
const TURN_ZX: [[f64; 3]; 3] = [[0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
/// One display data instance record as `sldprt.md` §11.6 states it, after a
/// class reference tag. The translation is in metres.
pub(super) fn display_record(
    path: &str,
    rotation: Option<[[f64; 3]; 3]>,
    translation: [f64; 3],
) -> Vec<u8> {
    let units = path.encode_utf16().collect::<Vec<_>>();
    let mut bytes = vec![0x39, 0x80, 0xff, 0xfe, 0xff];
    bytes.push(u8::try_from(units.len()).expect("a short path"));
    bytes.extend(units.iter().flat_map(|unit| unit.to_le_bytes()));
    bytes.push(u8::from(rotation.is_some()));
    let columns = rotation
        .iter()
        .flat_map(|rows| (0..3).flat_map(move |column| rows.map(|row| row[column])));
    for value in columns.chain(translation).chain([1.0]) {
        bytes.extend(value.to_le_bytes());
    }
    bytes
}

fn decoded_without_a_model() -> cadmpeg_ir::codec::Decoded {
    let mut body =
        cadmpeg_ir::codec::DecodeBody::new(cadmpeg_ir::report::decode::DecodeTransfer::Geometry {
            geometry_transferred: false,
        });
    for code in super::PART_MODEL_ABSENT {
        body.losses.push(code.note("no model"));
    }
    cadmpeg_ir::codec::Decoded {
        ir: cadmpeg_ir::document::CadIr::empty(),
        body,
        source_fidelity: cadmpeg_ir::SourceFidelity::new(
            cadmpeg_ir::hash::digest::Sha256Digest::digest(b""),
        ),
    }
}
