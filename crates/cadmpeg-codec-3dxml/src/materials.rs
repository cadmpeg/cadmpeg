// SPDX-License-Identifier: Apache-2.0
//! The materials of a package: references, their rendering domains with the
//! feature files, and the pictures of their textures.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_container::{ArchiveSnapshot, ZipCompression};
use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::{TextureAssetId, TextureMap2d, TextureRef};
use cadmpeg_ir::assets::{image_media_type_from_bytes, Asset, AssetId};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::CadIr;

use crate::container::{self, MemberIndex};
use crate::loss::ThreeDxmlLossCode;
use crate::material_xml::{
    MaterialDomainInstanceRecord, MaterialDomainRecord, MaterialRefRecord, RepImageRecord,
};
use crate::osm::{self, AttrValue, Rendering};
use crate::xml_util::{MaterialTargetRef, RgbaColor};

// resource-cap: MAX_IMAGE_ASSET_BYTES = 2
const MAX_IMAGE_ASSET_BYTES: u64 = 16 * 1024 * 1024;

// resource-cap: MAX_TOTAL_IMAGE_BYTES = 2
const MAX_TOTAL_IMAGE_BYTES: u64 = 64 * 1024 * 1024;

// resource-cap: MAX_IMAGE_ASSETS = 4
const MAX_IMAGE_ASSETS: usize = 256;

// resource-cap: MAX_TECHREP_XML_BYTES = 2
const MAX_TECHREP_XML_BYTES: u64 = 4 * 1024 * 1024;

// resource-cap: MAX_TECHREP_DOCS = 4
const MAX_TECHREP_DOCS: usize = 256;

const DEFAULT_TEXTURE_SCHEMA: &str = "UnifiedBitmapSchema";
const DIFFUSE_SLOT: &str = "generic_diffuse";

#[derive(Debug, Default)]
pub(crate) struct MaterialStats {
    pub(crate) has_opaque_material_payload: bool,
    pub(crate) resolved_image_members: BTreeSet<String>,
    /// Stated rendering values that no appearance field holds.
    pub(crate) unread: BTreeSet<String>,
}

#[derive(Debug, Default)]
pub(crate) struct MaterialCatalog {
    pub(crate) refs_by_doc_and_id: BTreeMap<(String, String), MaterialRefRecord>,
    pub(crate) refs_by_id: BTreeMap<String, MaterialRefRecord>,
    pub(crate) domains_by_doc_and_id: BTreeMap<(String, String), MaterialDomainRecord>,
    pub(crate) domains_by_id: BTreeMap<String, MaterialDomainRecord>,
    pub(crate) domain_links: BTreeMap<(String, String), Vec<String>>,
    pub(crate) domain_links_by_id: BTreeMap<String, Vec<String>>,
    pub(crate) images_by_doc_and_id: BTreeMap<(String, String), RepImageRecord>,
    pub(crate) images_by_id: BTreeMap<String, RepImageRecord>,
    pub(crate) images_by_file: BTreeMap<String, RepImageRecord>,
    pub(crate) asset_by_member: BTreeMap<String, (AssetId, String)>,
    pub(crate) extracted_images: usize,
    pub(crate) failed_images: BTreeSet<String>,
    pub(crate) total_image_bytes: u64,
    pub(crate) techrep_docs_loaded: usize,
    pub(crate) opaque_domain_ids: BTreeSet<(String, String)>,
}

#[derive(Debug, Default, Clone)]
pub(crate) struct ResolvedMaterialSpec {
    pub(crate) color: Option<RgbaColor>,
    pub(crate) properties: BTreeMap<cadmpeg_core::text::NonBlankString, FiniteReal>,
    pub(crate) textures: Vec<TextureRef>,
}

/// Archive handle and pre-built member index passed to catalog ingestion.
#[derive(Clone, Copy)]
pub(crate) struct CatalogArchive<'a> {
    pub(crate) snapshot: &'a ArchiveSnapshot<'a>,
    pub(crate) member_index: Option<&'a MemberIndex>,
}

/// Material and image records parsed from one model document.
#[derive(Clone, Copy)]
pub(crate) struct MaterialSections<'a> {
    pub(crate) material_refs: &'a [MaterialRefRecord],
    pub(crate) material_domains: &'a [MaterialDomainRecord],
    pub(crate) material_domain_instances: &'a [MaterialDomainInstanceRecord],
    pub(crate) rep_images: &'a [RepImageRecord],
    pub(crate) rep_image_count: u64,
}

impl MaterialCatalog {
    pub(crate) fn ingest_sections(
        &mut self,
        ctx: &DecodeContext<'_>,
        archive: Option<CatalogArchive<'_>>,
        doc_key: &str,
        sections: MaterialSections<'_>,
        mat_stats: &mut MaterialStats,
        losses: &mut Vec<LossNote>,
    ) -> Result<(), CodecError> {
        for mat in sections.material_refs {
            if !doc_key.is_empty() {
                self.refs_by_doc_and_id
                    .insert((doc_key.to_owned(), mat.id.clone()), mat.clone());
            }
            self.refs_by_id
                .entry(mat.id.clone())
                .or_insert_with(|| mat.clone());
        }

        for img in sections.rep_images {
            self.images_by_doc_and_id
                .insert((doc_key.to_owned(), img.id.clone()), img.clone());
            self.images_by_id
                .entry(img.id.clone())
                .or_insert_with(|| img.clone());
            if let Some(file) = img
                .associated_file
                .as_deref()
                .or(img.primary_file_name.as_deref())
            {
                self.images_by_file
                    .entry(file.to_ascii_lowercase())
                    .or_insert_with(|| img.clone());
            }
        }

        for dom in sections.material_domains {
            let mut domain = dom.clone();
            let dom_key = (doc_key.to_owned(), domain.id.clone());
            if let (Some(archive), Some(target)) = (archive, domain.associated_file.as_deref()) {
                domain.rendering = self.load_rendering(ctx, archive, target)?;
            }
            // A domain without a feature file can still name its picture.
            let unreadable = domain.rendering.is_none()
                && (domain.associated_file.is_some() || domain.texture_links.is_empty());
            if unreadable {
                self.opaque_domain_ids.insert(dom_key);
                mat_stats.has_opaque_material_payload = true;
            }

            if !doc_key.is_empty() {
                self.domains_by_doc_and_id
                    .insert((doc_key.to_owned(), domain.id.clone()), domain.clone());
            }
            self.domains_by_id
                .entry(domain.id.clone())
                .or_insert(domain);
        }

        for link in sections.material_domain_instances {
            if let (Some(owner), Some(target)) =
                (link.aggregated_by.as_deref(), link.instance_of.as_deref())
            {
                if !doc_key.is_empty() {
                    self.domain_links
                        .entry((doc_key.to_owned(), owner.to_owned()))
                        .or_default()
                        .push(target.to_owned());
                }
                self.domain_links_by_id
                    .entry(owner.to_owned())
                    .or_default()
                    .push(target.to_owned());
            }
        }

        if sections.rep_image_count > 0 && archive.is_none() {
            mat_stats.has_opaque_material_payload = true;
            losses.push(ThreeDxmlLossCode::MaterialDecodePending.note(
                "standalone document declares `<CATRepImage>` without an archive to extract image bytes from",
            ));
        }

        Ok(())
    }

    /// Reads the feature file of a rendering domain; `None` when it is missing,
    /// over the limits or of another form.
    fn load_rendering(
        &mut self,
        ctx: &DecodeContext<'_>,
        archive: CatalogArchive<'_>,
        target: &str,
    ) -> Result<Option<Rendering>, CodecError> {
        if self.techrep_docs_loaded >= MAX_TECHREP_DOCS {
            return Ok(None);
        }
        let Some(entry) =
            container::resolve_member_name_indexed(archive.snapshot, archive.member_index, target)
        else {
            return Ok(None);
        };
        if entry.encrypted
            || entry.uncompressed_size > MAX_TECHREP_XML_BYTES
            || !matches!(
                entry.compression,
                ZipCompression::Stored | ZipCompression::Deflate | ZipCompression::Zstd
            )
        {
            return Ok(None);
        }
        let entry_name = entry.name.clone();
        let Ok(view) = ctx.run_part(|| archive.snapshot.open(ctx, &entry_name))? else {
            return Ok(None);
        };
        if u64_from_index(view.window().len()) > MAX_TECHREP_XML_BYTES {
            return Ok(None);
        }
        if let Some(next) = self.techrep_docs_loaded.checked_add(1) {
            self.techrep_docs_loaded = next;
        }
        osm::parse(ctx, view.window())
    }

    pub(crate) fn extract_all_rep_images(
        &mut self,
        ctx: &DecodeContext<'_>,
        archive: Option<CatalogArchive<'_>>,
        ir: &mut CadIr,
        mat_stats: &mut MaterialStats,
        losses: &mut Vec<LossNote>,
    ) -> Result<(), CodecError> {
        let Some(archive) = archive else {
            return Ok(());
        };
        let records: Vec<RepImageRecord> = self.images_by_doc_and_id.values().cloned().collect();
        for img in records {
            if self
                .extract_single_image(ctx, archive, &img, ir, mat_stats, losses)?
                .is_none()
            {
                mat_stats.has_opaque_material_payload = true;
            }
        }
        Ok(())
    }

    fn extract_single_image(
        &mut self,
        ctx: &DecodeContext<'_>,
        archive: CatalogArchive<'_>,
        img: &RepImageRecord,
        ir: &mut CadIr,
        mat_stats: &mut MaterialStats,
        losses: &mut Vec<LossNote>,
    ) -> Result<Option<(AssetId, String)>, CodecError> {
        let snapshot = archive.snapshot;
        let member_index = archive.member_index;
        let target = img
            .associated_file
            .as_deref()
            .or(img.primary_file_name.as_deref());
        let Some(target) = target else {
            if self.failed_images.insert(img.id.clone()) {
                losses.push(ThreeDxmlLossCode::MaterialDecodePending.note(format!(
                    "`<CATRepresentationImage id=\"{}\">` omits `associatedFile` and `<V_PrimaryFileName>`",
                    img.id
                )));
            }
            return Ok(None);
        };

        let target_key = target.to_ascii_lowercase();
        if let Some(existing) = self.asset_by_member.get(&target_key) {
            return Ok(Some(existing.clone()));
        }

        let Some(entry) = container::resolve_member_name_indexed(snapshot, member_index, target)
        else {
            if self.failed_images.insert(target_key) {
                losses.push(ThreeDxmlLossCode::MaterialDecodePending.note(format!(
                    "referenced `<CATRepImage>` archive member `{target}` is missing"
                )));
            }
            return Ok(None);
        };

        let member_name = entry.name.clone();
        let member_key = member_name.to_ascii_lowercase();
        if let Some(existing) = self.asset_by_member.get(&member_key).cloned() {
            self.asset_by_member.insert(target_key, existing.clone());
            return Ok(Some(existing));
        }

        if self.extracted_images >= MAX_IMAGE_ASSETS
            || entry.encrypted
            || entry.uncompressed_size > MAX_IMAGE_ASSET_BYTES
            || !matches!(
                entry.compression,
                ZipCompression::Stored | ZipCompression::Deflate | ZipCompression::Zstd
            )
        {
            if self.failed_images.insert(member_key) {
                losses.push(ThreeDxmlLossCode::MaterialDecodePending.note(format!(
                    "`<CATRepImage>` member `{member_name}` exceeds admission bounds or uses an unsupported method"
                )));
            }
            return Ok(None);
        }

        let view = match ctx.run_part(|| snapshot.open(ctx, &member_name))? {
            Ok(view) => view,
            Err(error) => {
                if self.failed_images.insert(member_key) {
                    losses.push(ThreeDxmlLossCode::MaterialDecodePending.note(format!(
                        "`<CATRepImage>` member `{member_name}` could not be expanded: {error}"
                    )));
                }
                return Ok(None);
            }
        };

        let bytes = view.window();
        let actual_len = u64_from_index(bytes.len());
        if actual_len > MAX_IMAGE_ASSET_BYTES {
            if self.failed_images.insert(member_key) {
                losses.push(ThreeDxmlLossCode::MaterialDecodePending.note(format!(
                    "`<CATRepImage>` member `{member_name}` exceeds admission bounds"
                )));
            }
            return Ok(None);
        }
        let Some(next_total) = self.total_image_bytes.checked_add(actual_len) else {
            return Ok(None);
        };
        if next_total > MAX_TOTAL_IMAGE_BYTES {
            if self.failed_images.insert(member_key) {
                losses.push(ThreeDxmlLossCode::MaterialDecodePending.note(format!(
                    "`<CATRepImage>` member `{member_name}` exceeds total embedded image byte cap"
                )));
            }
            return Ok(None);
        }

        let media_type = image_media_type_from_bytes(bytes).or_else(|| {
            // The targa form has no leading signature.
            container::has_extension(&member_name, "tga").then_some("image/x-tga")
        });
        if media_type.is_none() {
            losses.push(ThreeDxmlLossCode::MaterialDecodePending.note(format!(
                "`<CATRepImage>` member `{member_name}` is not a recognised picture; its bytes are kept without a media type"
            )));
        }

        let asset_ord = ir.model.assets.len();
        let asset_id = AssetId::mint(format!("3dxml:model:asset#img{asset_ord}"))
            .map_err(|err| CodecError::malformed(format!("invalid asset id: {err}")))?;
        let display_name = img.name.as_deref().unwrap_or(&member_name);
        let Some(asset) = Asset::embed(
            ctx,
            "retain 3DXML texture image",
            asset_id.clone(),
            Some(display_name),
            media_type,
            bytes,
        )?
        else {
            if self.failed_images.insert(member_key) {
                losses.push(
                    ThreeDxmlLossCode::MaterialDecodePending
                        .note(format!("`<CATRepImage>` member `{member_name}` is empty")),
                );
            }
            return Ok(None);
        };

        ctx.charge_entities(1, "3DXML texture image asset")?;
        ir.model.assets.push(asset);
        self.total_image_bytes = next_total;
        if let Some(next) = self.extracted_images.checked_add(1) {
            self.extracted_images = next;
        }
        mat_stats.resolved_image_members.insert(member_key.clone());
        let pair = (asset_id, member_name);
        self.asset_by_member.insert(member_key, pair.clone());
        self.asset_by_member.insert(target_key, pair.clone());
        Ok(Some(pair))
    }

    pub(crate) fn resolve_material(
        &self,
        doc_key: &str,
        fragment: &str,
        mat_stats: &mut MaterialStats,
    ) -> (Option<String>, ResolvedMaterialSpec) {
        let mut spec = ResolvedMaterialSpec::default();
        let resolved_ref = if doc_key.is_empty() {
            None
        } else {
            self.refs_by_doc_and_id
                .get(&(doc_key.to_owned(), fragment.to_owned()))
        }
        .or_else(|| self.refs_by_id.get(fragment));

        let Some(mref) = resolved_ref else {
            mat_stats.has_opaque_material_payload = true;
            return (None, spec);
        };

        let linked_domains = if doc_key.is_empty() {
            None
        } else {
            self.domain_links
                .get(&(doc_key.to_owned(), mref.id.clone()))
        }
        .or_else(|| self.domain_links_by_id.get(&mref.id));

        if let Some(domains) = linked_domains {
            for dom_id in domains {
                let dom = if doc_key.is_empty() {
                    None
                } else {
                    self.domains_by_doc_and_id
                        .get(&(doc_key.to_owned(), dom_id.clone()))
                }
                .or_else(|| self.domains_by_id.get(dom_id));
                let Some(domain) = dom else {
                    mat_stats.has_opaque_material_payload = true;
                    continue;
                };
                self.apply_domain(domain, &mut spec, mat_stats);
            }
        }

        (mref.name.clone(), spec)
    }

    /// Adds what one rendering domain states to `spec`. Earlier domains win.
    fn apply_domain(
        &self,
        domain: &MaterialDomainRecord,
        spec: &mut ResolvedMaterialSpec,
        mat_stats: &mut MaterialStats,
    ) {
        let default = Rendering::default();
        let rendering = domain.rendering.as_ref().unwrap_or(&default);
        if spec.color.is_none() {
            if let Some(AttrValue::Vector([r, g, b])) = rendering.get("DiffuseColor") {
                let transparency = rendering.number("Transparency").unwrap_or(0.0);
                spec.color = Some(RgbaColor {
                    r: *r,
                    g: *g,
                    b: *b,
                    a: 1.0 - transparency,
                });
            }
        }
        for name in &rendering.unread {
            mat_stats
                .unread
                .insert(format!("the rendering attribute `{name}`"));
        }
        let mut target = None;
        for (name, value) in &rendering.attrs {
            let key = property_name(name);
            match value {
                AttrValue::Number(number) => insert_real(&mut spec.properties, &key, *number),
                AttrValue::Flag(flag) => {
                    insert_real(&mut spec.properties, &key, f64::from(u8::from(*flag)));
                }
                AttrValue::Vector(vector) => {
                    for (channel, number) in ["r", "g", "b"].into_iter().zip(vector) {
                        insert_real(&mut spec.properties, &format!("{key}_{channel}"), *number);
                    }
                }
                AttrValue::Target(link) if name == "TextureImage" => target = Some(link),
                AttrValue::Target(_) => {
                    mat_stats
                        .unread
                        .insert(format!("the rendering reference `{name}`"));
                }
            }
        }
        // The feature file names the picture of the domain; the relation of the
        // domain repeats it.
        let targets: Vec<&MaterialTargetRef> = match target {
            Some(target) => vec![target],
            None => domain.texture_links.iter().collect(),
        };
        for target in targets {
            match self.texture(target, rendering, mat_stats) {
                Some(texture) => {
                    if spec.textures.iter().all(|other| {
                        other.asset_guid != texture.asset_guid || other.slot != texture.slot
                    }) {
                        spec.textures.push(texture);
                    }
                }
                None => mat_stats.has_opaque_material_payload = true,
            }
        }
    }

    fn texture(
        &self,
        target: &MaterialTargetRef,
        rendering: &Rendering,
        mat_stats: &mut MaterialStats,
    ) -> Option<TextureRef> {
        let asset_pair = match self.find_rep_image(target) {
            Some(record) => {
                let key = record
                    .associated_file
                    .as_deref()
                    .or(record.primary_file_name.as_deref())?
                    .to_ascii_lowercase();
                self.asset_by_member.get(&key)
            }
            None => self
                .asset_by_member
                .get(&target.fragment.to_ascii_lowercase()),
        };
        let (asset_id, member_name) = asset_pair?;

        for flip in ["FlipU", "FlipV"] {
            if rendering.get(flip) == Some(&AttrValue::Flag(true)) {
                mat_stats
                    .unread
                    .insert(format!("a texture with `{flip}` set"));
            }
        }
        // Zero is the only value whose meaning is evident for these.
        for name in ["Rotation", "WrappingModeU", "WrappingModeV"] {
            if rendering.number(name).is_some_and(|value| value != 0.0) {
                mat_stats
                    .unread
                    .insert(format!("a texture with a nonzero `{name}`"));
            }
        }
        let real = |name: &str| rendering.number(name).and_then(FiniteReal::new);
        let mapping = TextureMap2d {
            uvw_source: rendering
                .number("MappingType")
                .and_then(|value| format!("{value}").parse().ok()),
            u_scale: real("ScaleU"),
            v_scale: real("ScaleV"),
            u_offset: real("TranslationU"),
            v_offset: real("TranslationV"),
            ..TextureMap2d::new()
        };
        Some(TextureRef {
            paths: vec![member_name.clone()],
            ..TextureRef::new(
                TextureAssetId::Asset(asset_id.clone()),
                DIFFUSE_SLOT.to_owned(),
                DEFAULT_TEXTURE_SCHEMA.to_owned(),
                mapping,
            )
        })
    }

    fn find_rep_image(&self, target: &MaterialTargetRef) -> Option<&RepImageRecord> {
        if let Some(doc) = target.document.as_deref() {
            let doc_key = doc.to_ascii_lowercase();
            if let Some(img) = self
                .images_by_doc_and_id
                .get(&(doc_key.clone(), target.fragment.clone()))
            {
                return Some(img);
            }
            if let Some(img) = self.images_by_file.get(&doc_key) {
                return Some(img);
            }
        }
        self.images_by_id.get(&target.fragment).or_else(|| {
            self.images_by_file
                .get(&target.fragment.to_ascii_lowercase())
        })
    }
}

/// `DiffuseColor` as `diffuse_color`, `WrappingModeU` as `wrapping_mode_u`.
fn property_name(attr: &str) -> String {
    let mut name = String::with_capacity(attr.len().checked_add(4).unwrap_or(attr.len()));
    for character in attr.chars() {
        if character.is_ascii_uppercase() && !name.is_empty() {
            name.push('_');
        }
        name.push(character.to_ascii_lowercase());
    }
    name
}

fn insert_real(
    out: &mut BTreeMap<cadmpeg_core::text::NonBlankString, FiniteReal>,
    key: &str,
    value: f64,
) {
    if let (Some(key), Some(real)) = (
        cadmpeg_core::text::NonBlankString::new(key.to_owned()),
        FiniteReal::new(value),
    ) {
        out.entry(key).or_insert(real);
    }
}
