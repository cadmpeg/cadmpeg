// SPDX-License-Identifier: Apache-2.0
//! Embedded PNG/JPEG texture extraction and `CADIR` material catalog builder
//! for `3DXML` `CATMaterialRef.3dxml`, `CATRepImage.3dxml`, and `TECHREP`
//! `.3DRep` material payloads (`DX-04`).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_container::{ArchiveSnapshot, ZipCompression};
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::{TextureAssetId, TextureMap2d, TextureRef};
use cadmpeg_ir::assets::{image_media_type_from_bytes, Asset, AssetId, JPEG_MAGIC, PNG_MAGIC};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Angle, FiniteReal};
use cadmpeg_ir::unknown::part::{Cause, DecodeParts, GivenUpPart};
use cadmpeg_ir::CadIr;

use crate::container;
use crate::loss::ThreeDxmlLossCode;
use crate::material_xml::{
    self, merge_transform, push_texture_link, MaterialDomainRecord, MaterialParams,
    MaterialRefRecord, RepImageRecord, TextureLinkRecord, TextureTransform, DEFAULT_TEXTURE_SLOT,
};
use crate::xml::ModelInventory;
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

#[derive(Debug, Default)]
pub(crate) struct MaterialStats {
    pub(crate) has_opaque_material_payload: bool,
    pub(crate) resolved_image_members: BTreeSet<String>,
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
    pub(crate) failed_images: BTreeSet<String>,
    pub(crate) total_image_bytes: u64,
    pub(crate) techrep_docs_loaded: usize,
    pub(crate) resolved_domain_ids: BTreeSet<(String, String)>,
    pub(crate) opaque_domain_ids: BTreeSet<(String, String)>,
}

#[derive(Debug, Default, Clone)]
pub(crate) struct ResolvedMaterialSpec {
    pub(crate) color: Option<RgbaColor>,
    pub(crate) properties: BTreeMap<cadmpeg_core::text::NonBlankString, FiniteReal>,
    pub(crate) textures: Vec<TextureRef>,
}

pub(crate) struct MaterialSink<'a> {
    pub(crate) stats: &'a mut MaterialStats,
    pub(crate) losses: &'a mut Vec<LossNote>,
    pub(crate) given_up: &'a mut Vec<GivenUpPart>,
}

impl MaterialCatalog {
    pub(crate) fn ingest_inventory(
        &mut self,
        ctx: &DecodeContext<'_>,
        root: View<'_>,
        snapshot: Option<&ArchiveSnapshot<'_>>,
        doc_key: &str,
        inventory: &ModelInventory,
        sink: &mut MaterialSink<'_>,
    ) -> Result<(), CodecError> {
        for mat in &inventory.material_refs {
            if !doc_key.is_empty() {
                self.refs_by_doc_and_id
                    .insert((doc_key.to_owned(), mat.id.clone()), mat.clone());
            }
            self.refs_by_id
                .entry(mat.id.clone())
                .or_insert_with(|| mat.clone());
        }

        for img in &inventory.rep_images {
            if !doc_key.is_empty() {
                self.images_by_doc_and_id
                    .insert((doc_key.to_owned(), img.id.clone()), img.clone());
            }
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

        for dom in &inventory.material_domains {
            let mut domain = dom.clone();
            let is_techrep = domain
                .format
                .as_deref()
                .is_some_and(|fmt| fmt.eq_ignore_ascii_case("TECHREP"));
            let dom_key = (doc_key.to_owned(), domain.id.clone());

            let mut techrep_ok = !is_techrep;
            if is_techrep {
                if let (Some(snap), Some(target)) = (snapshot, domain.associated_file.as_deref()) {
                    match load_techrep_member(ctx, root, snap, target, self, sink.given_up) {
                        Ok(Ok(parsed)) => {
                            merge_material_params(&mut domain, parsed);
                            techrep_ok = true;
                        }
                        Ok(Err(bad)) => {
                            if !bad.is_empty() {
                                let label = domain.name.as_deref().unwrap_or("");
                                sink.losses.push(ThreeDxmlLossCode::MaterialDecodePending.note(format!(
                                    "material `{label}` ({}) states unreadable TECHREP field(s): {}",
                                    domain.id,
                                    bad.join(", ")
                                )));
                            }
                            techrep_ok = false;
                        }
                        Err(err) => return Err(err),
                    }
                } else if domain.associated_file.is_none()
                    && (domain.color.is_some() || domain.params.decoded_any)
                {
                    // Inline-only TECHREP declaration with no external binary stream.
                    techrep_ok = true;
                }
            }

            if !techrep_ok {
                self.opaque_domain_ids.insert(dom_key);
                sink.stats.has_opaque_material_payload = true;
            } else if domain.color.is_some()
                || domain.params.decoded_any
                || !domain.texture_links.is_empty()
            {
                self.resolved_domain_ids.insert(dom_key);
            } else {
                self.opaque_domain_ids.insert(dom_key);
                sink.stats.has_opaque_material_payload = true;
            }

            if !doc_key.is_empty() {
                self.domains_by_doc_and_id
                    .insert((doc_key.to_owned(), domain.id.clone()), domain.clone());
            }
            self.domains_by_id
                .entry(domain.id.clone())
                .or_insert(domain);
        }

        for link in &inventory.material_domain_instances {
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

        if inventory.rep_image_count > 0 && snapshot.is_none() {
            sink.stats.has_opaque_material_payload = true;
            sink.losses.push(ThreeDxmlLossCode::MaterialDecodePending.note(
                "standalone document declares `<CATRepImage>` without an archive to extract image bytes from",
            ));
        }

        Ok(())
    }

    pub(crate) fn extract_all_rep_images(
        &mut self,
        ctx: &DecodeContext<'_>,
        root: View<'_>,
        snapshot: Option<&ArchiveSnapshot<'_>>,
        ir: &mut CadIr,
        sink: &mut MaterialSink<'_>,
    ) -> Result<(), CodecError> {
        let Some(snap) = snapshot else {
            return Ok(());
        };
        let records: Vec<RepImageRecord> = self.images_by_id.values().cloned().collect();
        for img in records {
            if self
                .extract_single_image(ctx, root, snap, &img, ir, sink)?
                .is_none()
            {
                sink.stats.has_opaque_material_payload = true;
            }
        }
        Ok(())
    }

    fn extract_single_image(
        &mut self,
        ctx: &DecodeContext<'_>,
        root: View<'_>,
        snapshot: &ArchiveSnapshot<'_>,
        img: &RepImageRecord,
        ir: &mut CadIr,
        sink: &mut MaterialSink<'_>,
    ) -> Result<Option<(AssetId, String)>, CodecError> {
        let target = img
            .associated_file
            .as_deref()
            .or(img.primary_file_name.as_deref());
        let Some(target) = target else {
            if self.failed_images.insert(img.id.clone()) {
                sink.losses.push(ThreeDxmlLossCode::MaterialDecodePending.note(format!(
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

        let Some(entry) = container::resolve_member_name(snapshot, target) else {
            if self.failed_images.insert(target_key) {
                sink.losses
                    .push(ThreeDxmlLossCode::MaterialDecodePending.note(format!(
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

        if let Some(declared_fmt) = img.format.as_deref() {
            if !is_supported_image_format(declared_fmt) {
                if self.failed_images.insert(member_key) {
                    sink.losses.push(ThreeDxmlLossCode::MaterialDecodePending.note(format!(
                        "`<CATRepImage>` member `{member_name}` declares unsupported image format `{declared_fmt}`"
                    )));
                }
                return Ok(None);
            }
        }
        if let Some(declared_mime) = img.mime_type.as_deref() {
            if !is_supported_image_mime(declared_mime) {
                if self.failed_images.insert(member_key) {
                    sink.losses.push(ThreeDxmlLossCode::MaterialDecodePending.note(format!(
                        "`<CATRepImage>` member `{member_name}` declares unsupported MIME type `{declared_mime}`"
                    )));
                }
                return Ok(None);
            }
        }
        if !is_supported_image_extension(&member_name) {
            if self.failed_images.insert(member_key) {
                sink.losses
                    .push(ThreeDxmlLossCode::MaterialDecodePending.note(format!(
                    "`<CATRepImage>` member `{member_name}` uses an unsupported image extension"
                )));
            }
            return Ok(None);
        }

        if self.asset_by_member.len() >= MAX_IMAGE_ASSETS
            || entry.encrypted
            || entry.uncompressed_size > MAX_IMAGE_ASSET_BYTES
            || !matches!(
                entry.compression,
                ZipCompression::Stored | ZipCompression::Deflate | ZipCompression::Zstd
            )
        {
            if self.failed_images.insert(member_key) {
                sink.losses.push(ThreeDxmlLossCode::MaterialDecodePending.note(format!(
                    "`<CATRepImage>` member `{member_name}` exceeds admission bounds or uses an unsupported method"
                )));
            }
            return Ok(None);
        }

        let Some(next_total) = self.total_image_bytes.checked_add(entry.uncompressed_size) else {
            return Ok(None);
        };
        if next_total > MAX_TOTAL_IMAGE_BYTES {
            if self.failed_images.insert(member_key) {
                sink.losses
                    .push(ThreeDxmlLossCode::MaterialDecodePending.note(format!(
                    "`<CATRepImage>` member `{member_name}` exceeds total embedded image byte cap"
                )));
            }
            return Ok(None);
        }

        let view = match ctx.run_part(|| snapshot.open(ctx, &member_name))? {
            Ok(view) => view,
            Err(error) => {
                if self.failed_images.insert(member_key) {
                    sink.losses
                        .push(ThreeDxmlLossCode::MaterialDecodePending.note(format!(
                            "`<CATRepImage>` member `{member_name}` could not be expanded: {error}"
                        )));
                }
                let part = container::entry_part(root, snapshot, &member_name);
                sink.given_up
                    .push(ctx.give_up_part(part, Cause::Unreadable, error)?);
                return Ok(None);
            }
        };

        let bytes = view.window();
        let Some(detected_mime) = validate_png_or_jpeg(bytes, img.format.as_deref()) else {
            if self.failed_images.insert(member_key) {
                sink.losses
                    .push(ThreeDxmlLossCode::MaterialDecodePending.note(format!(
                    "`<CATRepImage>` member `{member_name}` failed PNG/JPEG magic header validation"
                )));
            }
            return Ok(None);
        };

        let asset_ord = ir.model.assets.len();
        let asset_id = AssetId::mint(format!("3dxml:model:asset#img{asset_ord}"))
            .map_err(|err| CodecError::malformed(format!("invalid asset id: {err}")))?;
        let display_name = img.name.as_deref().unwrap_or(&member_name);
        let Some(asset) = Asset::embed(
            ctx,
            "retain 3DXML texture image",
            asset_id.clone(),
            Some(display_name),
            Some(detected_mime),
            bytes,
        )?
        else {
            if self.failed_images.insert(member_key) {
                sink.losses.push(
                    ThreeDxmlLossCode::MaterialDecodePending
                        .note(format!("`<CATRepImage>` member `{member_name}` is empty")),
                );
            }
            return Ok(None);
        };

        ctx.charge_entities(1, "3DXML texture image asset")?;
        ir.model.assets.push(asset);
        self.total_image_bytes = next_total;
        sink.stats.resolved_image_members.insert(member_key.clone());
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
                let Some(d) = dom else {
                    mat_stats.has_opaque_material_payload = true;
                    continue;
                };
                if spec.color.is_none() {
                    spec.color = d.color.or(d.params.diffuse);
                }
                apply_params_to_properties(&d.params, &mut spec.properties);
                for link in &d.texture_links {
                    if let Some(tex_ref) =
                        self.resolve_texture_link(link, &d.params.uv_transform, mat_stats)
                    {
                        let dup = spec.textures.iter().any(|existing| {
                            existing.asset_guid == tex_ref.asset_guid
                                && existing.slot == tex_ref.slot
                        });
                        if !dup {
                            spec.textures.push(tex_ref);
                        }
                    } else {
                        mat_stats.has_opaque_material_payload = true;
                    }
                }
            }
        }

        (mref.name.clone(), spec)
    }

    fn resolve_texture_link(
        &self,
        link: &TextureLinkRecord,
        fallback_tf: &TextureTransform,
        mat_stats: &mut MaterialStats,
    ) -> Option<TextureRef> {
        let img = self.find_rep_image(&link.target);
        let asset_pair = match img {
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
                .get(&link.target.fragment.to_ascii_lowercase())
                .or_else(|| {
                    link.target
                        .document
                        .as_deref()
                        .and_then(|d| self.asset_by_member.get(&d.to_ascii_lowercase()))
                }),
        };

        let Some((asset_id, member_name)) = asset_pair else {
            mat_stats.has_opaque_material_payload = true;
            return None;
        };

        let mut tf = link.transform.clone();
        merge_transform(&mut tf, fallback_tf);
        let mapping = TextureMap2d {
            coordinates: Some(cadmpeg_core::nonblank_const!("UV0")),
            u_scale: tf.u_scale.and_then(FiniteReal::new),
            v_scale: tf.v_scale.and_then(FiniteReal::new),
            u_offset: tf.u_offset.and_then(FiniteReal::new),
            v_offset: tf.v_offset.and_then(FiniteReal::new),
            rotation: tf.rotation_rad.and_then(Angle::new),
            repeat_u: tf.repeat_u,
            repeat_v: tf.repeat_v,
            ..TextureMap2d::new()
        };

        let slot = normalize_texture_slot(link.slot.as_deref());
        Some(TextureRef {
            paths: vec![member_name.clone()],
            ..TextureRef::new(
                TextureAssetId::Asset(asset_id.clone()),
                slot.to_owned(),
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

fn load_techrep_member(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
    snapshot: &ArchiveSnapshot<'_>,
    target: &str,
    catalog: &mut MaterialCatalog,
    given_up: &mut Vec<GivenUpPart>,
) -> Result<Result<MaterialParams, Vec<String>>, CodecError> {
    if catalog.techrep_docs_loaded >= MAX_TECHREP_DOCS {
        return Ok(Err(Vec::new()));
    }
    let Some(entry) = container::resolve_member_name(snapshot, target) else {
        return Ok(Err(Vec::new()));
    };
    if entry.encrypted
        || entry.uncompressed_size > MAX_TECHREP_XML_BYTES
        || !matches!(
            entry.compression,
            ZipCompression::Stored | ZipCompression::Deflate | ZipCompression::Zstd
        )
    {
        return Ok(Err(Vec::new()));
    }
    let entry_name = entry.name.clone();
    let outcome = ctx.run_part(|| {
        let view = snapshot.open(ctx, &entry_name)?;
        material_xml::parse_techrep_xml(ctx, view.window())
    })?;
    match outcome {
        Ok(parsed) => {
            if let Some(next) = catalog.techrep_docs_loaded.checked_add(1) {
                catalog.techrep_docs_loaded = next;
            }
            Ok(parsed)
        }
        Err(error) => {
            let part = container::entry_part(root, snapshot, &entry_name);
            given_up.push(ctx.give_up_part(part, Cause::Unreadable, error)?);
            Ok(Err(Vec::new()))
        }
    }
}

fn merge_material_params(domain: &mut MaterialDomainRecord, parsed: MaterialParams) {
    if domain.color.is_none() {
        domain.color = parsed.diffuse;
    }
    if domain.params.diffuse.is_none() {
        domain.params.diffuse = parsed.diffuse;
    }
    if domain.params.ambient.is_none() {
        domain.params.ambient = parsed.ambient;
    }
    if domain.params.specular.is_none() {
        domain.params.specular = parsed.specular;
    }
    if domain.params.emissive.is_none() {
        domain.params.emissive = parsed.emissive;
    }
    if domain.params.opacity.is_none() {
        domain.params.opacity = parsed.opacity;
    }
    if domain.params.roughness.is_none() {
        domain.params.roughness = parsed.roughness;
    }
    if domain.params.shininess.is_none() {
        domain.params.shininess = parsed.shininess;
    }
    if domain.params.metallic.is_none() {
        domain.params.metallic = parsed.metallic;
    }
    merge_transform(&mut domain.params.uv_transform, &parsed.uv_transform);
    for link in parsed.texture_links {
        push_texture_link(&mut domain.texture_links, link);
    }
    domain.params.decoded_any |= parsed.decoded_any;
}

fn apply_params_to_properties(
    params: &MaterialParams,
    out: &mut BTreeMap<cadmpeg_core::text::NonBlankString, FiniteReal>,
) {
    if let Some(c) = params.ambient {
        insert_real(out, cadmpeg_core::nonblank_const!("ambient_r"), c.r);
        insert_real(out, cadmpeg_core::nonblank_const!("ambient_g"), c.g);
        insert_real(out, cadmpeg_core::nonblank_const!("ambient_b"), c.b);
    }
    if let Some(c) = params.specular {
        insert_real(out, cadmpeg_core::nonblank_const!("specular_r"), c.r);
        insert_real(out, cadmpeg_core::nonblank_const!("specular_g"), c.g);
        insert_real(out, cadmpeg_core::nonblank_const!("specular_b"), c.b);
    }
    if let Some(c) = params.emissive {
        insert_real(out, cadmpeg_core::nonblank_const!("emissive_r"), c.r);
        insert_real(out, cadmpeg_core::nonblank_const!("emissive_g"), c.g);
        insert_real(out, cadmpeg_core::nonblank_const!("emissive_b"), c.b);
    }
    if let Some(v) = params.opacity {
        insert_real(out, cadmpeg_core::nonblank_const!("opacity"), v);
    }
    if let Some(v) = params.roughness {
        insert_real(out, cadmpeg_core::nonblank_const!("roughness"), v);
    }
    if let Some(v) = params.shininess {
        insert_real(out, cadmpeg_core::nonblank_const!("shininess"), v);
    }
    if let Some(v) = params.metallic {
        insert_real(out, cadmpeg_core::nonblank_const!("metallic"), v);
    }
}

fn insert_real(
    out: &mut BTreeMap<cadmpeg_core::text::NonBlankString, FiniteReal>,
    key: cadmpeg_core::text::NonBlankString,
    value: f64,
) {
    if let Some(real) = FiniteReal::new(value) {
        out.entry(key).or_insert(real);
    }
}

fn normalize_texture_slot(raw: Option<&str>) -> &'static str {
    let Some(raw) = raw else {
        return DEFAULT_TEXTURE_SLOT;
    };
    let lower = raw.trim().to_ascii_lowercase();
    if lower.contains("bump") || lower.contains("normal") {
        "generic_bump"
    } else if lower.contains("rough") {
        "generic_roughness"
    } else if lower.contains("spec") || lower.contains("gloss") {
        "generic_reflectivity_at_0deg"
    } else {
        DEFAULT_TEXTURE_SLOT
    }
}

fn is_supported_image_format(fmt: &str) -> bool {
    let lower = fmt.trim().to_ascii_lowercase();
    matches!(lower.as_str(), "png" | "jpg" | "jpeg")
}

fn is_supported_image_mime(mime: &str) -> bool {
    let lower = mime.trim().to_ascii_lowercase();
    matches!(lower.as_str(), "image/png" | "image/jpeg" | "image/jpg")
}

fn is_supported_image_extension(name: &str) -> bool {
    container::has_extension(name, "png")
        || container::has_extension(name, "jpg")
        || container::has_extension(name, "jpeg")
}

fn validate_png_or_jpeg(bytes: &[u8], declared_format: Option<&str>) -> Option<&'static str> {
    let mime = image_media_type_from_bytes(bytes)?;
    let valid_magic = match mime {
        "image/png" => bytes.starts_with(&PNG_MAGIC),
        "image/jpeg" => bytes.starts_with(&JPEG_MAGIC),
        _ => false,
    };
    if !valid_magic {
        return None;
    }
    if let Some(fmt) = declared_format {
        let lower = fmt.trim().to_ascii_lowercase();
        if lower == "png" && mime != "image/png" {
            return None;
        }
        if matches!(lower.as_str(), "jpg" | "jpeg") && mime != "image/jpeg" {
            return None;
        }
    }
    Some(mime)
}
