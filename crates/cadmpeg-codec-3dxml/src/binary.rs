// SPDX-License-Identifier: Apache-2.0
//! Binary visualization representations.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use cadmpeg_cgr::lower::{self, Gap, Lowered, Target};
use cadmpeg_cgr::scene::{self, Scene, Summary};
use cadmpeg_core::decode::{u64_from_index, DecodeContext, WorkBudget};
use cadmpeg_core::CodecError;

use crate::container;
use crate::loss::ThreeDxmlLossCode;
use crate::package::{ArchiveMemberCounts, Meshes, Package, Sink};
use crate::xml::{self, RepRefRecord};
use crate::xml_util::{increment_u64, RgbaColor};

// resource-cap: MAX_BINARY_REP_WORK_PER_BYTE = 2
const MAX_BINARY_REP_WORK_PER_BYTE: usize = 16;

/// Outcome of reading a single binary representation member.
enum MemberRead {
    NotBinary,
    Failed,
    Read(Rc<Scene>),
}

/// What the binary representations of one package produced.
#[derive(Default)]
struct Decoded {
    members: BTreeSet<String>,
    representations: BTreeSet<String>,
    binary_declarations: u64,
    summary: Summary,
    lowered: Lowered,
}

/// Lowers the binary representations that the product structure instances and
/// reports what they hold that does not reach the model.
pub(crate) fn lower(
    ctx: &DecodeContext<'_>,
    package: &Package<'_, '_>,
    sink: &mut Sink<'_>,
    meshes: &mut Meshes,
) -> Result<(), CodecError> {
    let decoded = lower_members(
        ctx,
        package,
        &meshes.representations.decoded_rep_members,
        sink,
    )?;
    for (gap, message) in lower::gaps(&decoded.summary, &decoded.lowered) {
        let code = match gap {
            Gap::Color => ThreeDxmlLossCode::MaterialDecodePending,
            Gap::ExactGeometry => ThreeDxmlLossCode::AuthoredBrepOpaque,
            Gap::Mesh | Gap::Scene | Gap::Normals | Gap::Edges | Gap::PointValues => {
                ThreeDxmlLossCode::AuthoredTessellationOpaque
            }
        };
        sink.losses
            .push(code.note(format!("binary representations: {message}")));
    }

    let mut members = 0_u64;
    if let Some(left) = package
        .counts
        .map_or(0, ArchiveMemberCounts::opaque_tessellation_count)
        .checked_sub(u64_from_index(decoded.members.len()))
    {
        members = left;
    }
    let mut declarations = 0_u64;
    if let Some(left) = package
        .inventory
        .rep_formats
        .iter()
        .filter(|(format, _)| xml::is_binary_tessellation_format(format))
        .map(|(_, count)| *count)
        .fold(0_u64, |acc, count| acc.checked_add(count).unwrap_or(acc))
        .checked_sub(decoded.binary_declarations)
    {
        declarations = left;
    }
    if members > 0 || declarations > 0 {
        sink.losses.push(ThreeDxmlLossCode::AuthoredTessellationOpaque.note(format!(
            "binary visualization streams ({declarations} UVR/CGR declaration(s), {members} binary .3DRep/.cgr member(s)) are not decoded into neutral meshes"
        )));
    }
    meshes.note_decoded(
        decoded.members,
        u64_from_index(decoded.representations.len()),
    );
    Ok(())
}

fn lower_members(
    ctx: &DecodeContext<'_>,
    package: &Package<'_, '_>,
    decoded_xml: &BTreeSet<String>,
    sink: &mut Sink<'_>,
) -> Result<Decoded, CodecError> {
    let mut decoded = Decoded::default();
    let Some(snapshot) = package.snapshot else {
        return Ok(decoded);
    };
    let representations: BTreeMap<&str, &RepRefRecord> = package
        .inventory
        .rep_refs
        .iter()
        .map(|rep| (rep.id.as_str(), rep))
        .collect();
    // A member is read once however many representations refer to it.
    let mut scenes: BTreeMap<String, MemberRead> = BTreeMap::new();
    let mut placed: BTreeSet<(usize, &str)> = BTreeSet::new();
    for (index, instance) in package.inventory.rep_instances.iter().enumerate() {
        let (Some(owner), Some(rep)) = (
            instance.aggregated_by.as_deref(),
            instance.instance_of.as_deref(),
        ) else {
            continue;
        };
        let (Some(&definition), Some(&rep)) = (
            package.graph.def_index_by_xml_id.get(owner),
            representations.get(rep),
        ) else {
            continue;
        };
        if !placed.insert((definition, rep.id.as_str())) {
            continue;
        }
        let Some(entry) = rep.associated_file.as_deref().and_then(|target| {
            container::resolve_member_name_indexed(snapshot, package.member_index, target)
        }) else {
            continue;
        };
        let key = entry.name.clone();
        if decoded_xml.contains(&key) {
            continue;
        }
        if !scenes.contains_key(&key) {
            let outcome = read_member(ctx, package, &key, sink)?;
            if let MemberRead::Read(scene) = &outcome {
                decoded.summary.add(&scene.summary);
            }
            scenes.insert(key.clone(), outcome);
        }
        let note_accounted = |decoded: &mut Decoded| {
            if decoded.representations.insert(rep.id.clone())
                && rep
                    .format
                    .as_deref()
                    .is_some_and(xml::is_binary_tessellation_format)
            {
                increment_u64(&mut decoded.binary_declarations);
            }
            decoded.members.insert(key.clone());
        };
        let scene = match scenes.get(&key) {
            Some(MemberRead::Read(scene)) => Rc::clone(scene),
            Some(MemberRead::Failed) => {
                note_accounted(&mut decoded);
                continue;
            }
            Some(MemberRead::NotBinary) | None => continue,
        };
        if scene.meshes.is_empty() {
            let accounted = scene.summary.trees > 0
                || scene.summary.stopped > 0
                || scene.summary.capped
                || !scene.summary.unread.is_empty()
                || !scene.summary.other_spans.is_empty()
                || scene.summary.exact.count > 0;
            if accounted {
                note_accounted(&mut decoded);
            }
            continue;
        }
        let Some(owner) = sink
            .ir
            .model
            .product_definitions
            .get(definition)
            .map(|definition| definition.id.clone())
        else {
            continue;
        };
        let member_key = format!("b{index}");
        let target = Target {
            namespace: "3dxml:model",
            key: &member_key,
            definition: &owner,
        };
        let appearances = &mut *sink.appearances;
        let lowered = lower::lower(ctx, sink.ir, &scene, &target, &mut |ir, rgba| {
            let [r, g, b, a] = rgba.map(|channel| f64::from(channel) / 255.0);
            appearances.ensure_color(
                ir,
                ctx,
                "3DXMLRGBAColorType",
                RgbaColor { r, g, b, a },
                None,
            )
        })?;
        decoded.lowered.add(&lowered);
        note_accounted(&mut decoded);
    }
    Ok(decoded)
}

/// The scene of a member that holds a binary representation.
fn read_member(
    ctx: &DecodeContext<'_>,
    package: &Package<'_, '_>,
    name: &str,
    sink: &mut Sink<'_>,
) -> Result<MemberRead, CodecError> {
    let Some(snapshot) = package.snapshot else {
        return Ok(MemberRead::NotBinary);
    };
    let view = match ctx.run_part(|| snapshot.open(ctx, name))? {
        Ok(view) => view,
        Err(error) => {
            sink.losses.push(
                ThreeDxmlLossCode::DocumentMemberUnreadable
                    .note(format!("`{name}` could not be expanded: {error}")),
            );
            return Ok(MemberRead::Failed);
        }
    };
    let bytes = view.window();
    if !bytes.starts_with(scene::CFV2_MAGIC) && !bytes.starts_with(scene::CFV3_MAGIC) {
        return Ok(MemberRead::NotBinary);
    }
    let outcome = ctx.run_part(|| {
        let work = WorkBudget::new(
            bytes
                .len()
                .checked_mul(MAX_BINARY_REP_WORK_PER_BYTE)
                .ok_or_else(|| CodecError::malformed("member size overflows the work allowance"))?,
        );
        scene::read(ctx, bytes, &work)
    })?;
    match outcome {
        Ok(scene) => Ok(MemberRead::Read(Rc::new(scene))),
        Err(error) => {
            sink.losses.push(
                ThreeDxmlLossCode::DocumentMemberUnreadable
                    .note(format!("`{name}` could not be decoded: {error}")),
            );
            Ok(MemberRead::Failed)
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use cadmpeg_cgr::test_support::{packed_container, packed_span, tree};
    use cadmpeg_ir::codec::{Codec, DecodeOptions, DecodeResult};
    use cadmpeg_test_support::zip_fixture::stored_archive;

    use crate::loss::ThreeDxmlLossCode;
    use crate::ThreeDxmlCodec;

    const MANIFEST: &[u8] = b"<Manifest><Root>M.3dxml</Root></Manifest>";

    fn decode(bytes: &[u8]) -> DecodeResult {
        ThreeDxmlCodec
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
            .expect("decode")
    }

    fn count_loss(result: &DecodeResult, code: ThreeDxmlLossCode) -> usize {
        result
            .report()
            .losses
            .iter()
            .filter(|note| code.matches(note))
            .count()
    }

    fn cfv3_with_entries(entries: &[(&str, Vec<u8>)]) -> Vec<u8> {
        let mut out = b"V5_CFV3\0".to_vec();
        out.resize(64, 0);
        let mut dir = Vec::new();
        for (idx, (name, body)) in entries.iter().enumerate() {
            let p0 = u32::try_from(out.len()).expect("off");
            let len = u32::try_from(body.len()).expect("len");
            out.extend_from_slice(body);
            dir.extend_from_slice(&[0x00, 0x02, 0x00, 0x00, 0x00, 0x02]);
            dir.extend_from_slice(&len.to_be_bytes());
            dir.extend_from_slice(&0_u32.to_be_bytes());
            dir.extend_from_slice(&0_u64.to_be_bytes());
            let mut utf16 = Vec::new();
            for b in name.bytes() {
                utf16.extend_from_slice(&[0, b]);
            }
            utf16.extend_from_slice(&[0, 0]);
            dir.extend_from_slice(&u32::try_from(utf16.len()).expect("len").to_be_bytes());
            dir.extend_from_slice(&utf16);
            dir.extend_from_slice(&54_u32.to_be_bytes());
            dir.extend_from_slice(&u32::try_from(idx + 1).expect("id").to_be_bytes());
            dir.extend_from_slice(&[0x00, 0x02, 0x00, 0x00, 0x00, 0x02]);
            dir.extend_from_slice(&len.to_be_bytes());
            dir.extend_from_slice(&0_u32.to_be_bytes());
            dir.extend_from_slice(&0_u64.to_be_bytes());
            dir.extend_from_slice(&1_u32.to_be_bytes());
            dir.extend_from_slice(&p0.to_be_bytes());
            dir.extend_from_slice(&len.to_be_bytes());
            dir.extend_from_slice(&len.to_be_bytes());
            dir.extend_from_slice(&0_u32.to_be_bytes());
            dir.extend_from_slice(&0_u32.to_be_bytes());
            dir.extend_from_slice(&0_u32.to_be_bytes());
        }
        dir.extend_from_slice(b"CB__END\0");
        let dir_off = u32::try_from(out.len()).expect("dir_off");
        let dir_len = u32::try_from(dir.len()).expect("dir_len");
        out.extend_from_slice(&dir);
        out[8..12].copy_from_slice(&dir_off.to_be_bytes());
        out[12..16].copy_from_slice(&dir_len.to_be_bytes());
        out
    }

    #[test]
    fn empty_cfv3_skeleton_emits_no_false_opaque_loss() {
        let empty = cfv3_with_entries(&[("Skeleton", tree(true, &[]))]);
        let model = br#"<Model_3dxml xmlns="http://www.3ds.com/xsd/3DXML"><ProductStructure root="1"><Reference3D id="1"/><ReferenceRep id="2" format="UVR" associatedFile="urn:3DXML:Empty.3DRep"/><InstanceRep id="3"><IsAggregatedBy>1</IsAggregatedBy><IsInstanceOf>2</IsInstanceOf></InstanceRep></ProductStructure></Model_3dxml>"#;
        let bytes = stored_archive(&[
            ("Manifest.xml", MANIFEST),
            ("M.3dxml", model),
            ("Empty.3DRep", &empty),
        ]);
        let result = decode(&bytes);
        assert!(result.ir().model.tessellations.is_empty());
        assert_eq!(
            count_loss(&result, ThreeDxmlLossCode::AuthoredTessellationOpaque),
            0
        );
    }

    #[test]
    fn two_equal_skeletons_report_one_stopped_loss_only() {
        let skel = tree(true, &[]);
        let dup = cfv3_with_entries(&[("Skeleton", skel.clone()), ("Skeleton", skel)]);
        let model = br#"<Model_3dxml xmlns="http://www.3ds.com/xsd/3DXML"><ProductStructure root="1"><Reference3D id="1"/><ReferenceRep id="2" format="UVR" associatedFile="urn:3DXML:Dup.3DRep"/><InstanceRep id="3"><IsAggregatedBy>1</IsAggregatedBy><IsInstanceOf>2</IsInstanceOf></InstanceRep></ProductStructure></Model_3dxml>"#;
        let bytes = stored_archive(&[
            ("Manifest.xml", MANIFEST),
            ("M.3dxml", model),
            ("Dup.3DRep", &dup),
        ]);
        let result = decode(&bytes);
        assert!(result.ir().model.tessellations.is_empty());
        assert_eq!(
            count_loss(&result, ThreeDxmlLossCode::AuthoredTessellationOpaque),
            1
        );
    }

    #[test]
    fn case_sensitive_binary_members_are_cached_independently() {
        let one = packed_container(&tree(true, &[packed_span()]));
        let empty = packed_container(&tree(true, &[]));
        let model = br#"<Model_3dxml xmlns="http://www.3ds.com/xsd/3DXML"><ProductStructure root="1"><Reference3D id="1"/><ReferenceRep id="2" format="UVR" associatedFile="urn:3DXML:Part.3DRep"/><ReferenceRep id="3" format="UVR" associatedFile="urn:3DXML:part.3DRep"/><InstanceRep id="4"><IsAggregatedBy>1</IsAggregatedBy><IsInstanceOf>2</IsInstanceOf></InstanceRep><InstanceRep id="5"><IsAggregatedBy>1</IsAggregatedBy><IsInstanceOf>3</IsInstanceOf></InstanceRep></ProductStructure></Model_3dxml>"#;
        let bytes = stored_archive(&[
            ("Manifest.xml", MANIFEST),
            ("M.3dxml", model),
            ("Part.3DRep", &one),
            ("part.3DRep", &empty),
        ]);
        let result = decode(&bytes);
        assert_eq!(result.ir().model.tessellations.len(), 1);
    }
}
