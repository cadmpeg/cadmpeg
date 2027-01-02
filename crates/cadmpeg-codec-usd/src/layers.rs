// SPDX-License-Identifier: Apache-2.0
//! The layers that a root layer names: its sublayers and the layers of its
//! references and payloads, opened through the decode's companion source
//! (spec §8.4).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use cadmpeg_core::text::split_path;
use std::collections::BTreeMap;

use cadmpeg_core::decode::{CompanionLoad, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::GivenUpPart;

use crate::text::syntax::{Layer, MetaValue};
use crate::usdz::Package;

#[derive(Debug)]
pub(crate) enum Resource<'l, 'a> {
    Embedded {
        id: String,
        package: &'l Package<'a>,
        name: String,
    },
    Located(String),
    Unlocated,
}

#[derive(Debug)]
pub(crate) struct Loaded {
    pub(crate) id: Option<String>,
    pub(crate) layer: Layer,
    pub(crate) assets: BTreeMap<String, usize>,
    file: Option<String>,
    path: Option<String>,
    member: Option<(usize, String)>,
}

#[derive(Debug)]
pub(crate) struct Layers<'a> {
    pub(crate) all: Vec<Loaded>,
    packages: Vec<Package<'a>>,
    pub(crate) unavailable: BTreeMap<String, String>,
    pub(crate) losses: Vec<LossNote>,
    pub(crate) given_up: Vec<GivenUpPart>,
}

impl<'a> Layers<'a> {
    pub(crate) fn single(layer: Layer) -> Self {
        Self {
            all: vec![Loaded {
                id: None,
                layer,
                assets: BTreeMap::new(),
                file: None,
                path: None,
                member: None,
            }],
            packages: Vec::new(),
            unavailable: BTreeMap::new(),
            losses: Vec::new(),
            given_up: Vec::new(),
        }
    }

    pub(crate) fn root(&self) -> Option<&Layer> {
        self.all.first().map(|loaded| &loaded.layer)
    }

    pub(crate) fn texture(
        &self,
        ctx: &DecodeContext<'_>,
        from: Option<usize>,
        path: &str,
    ) -> Resource<'_, 'a> {
        let Some(loaded) = from.and_then(|from| self.all.get(from)) else {
            return Resource::Unlocated;
        };
        if let Some((_, package, name)) = member(&self.packages, loaded, path) {
            return Resource::Embedded {
                id: member_id(loaded, &name),
                package,
                name,
            };
        }
        let locate = |anchor, path: &str| ctx.locate_companion(anchor, path).ok();
        match locate(loaded.file.as_deref(), path) {
            Some(id)
                if loaded.file.is_none()
                    || locate(None, &self.path_from_input(from, path)).as_ref() == Some(&id) =>
            {
                Resource::Located(id)
            }
            _ => Resource::Unlocated,
        }
    }

    pub(crate) fn path_from_input(&self, from: Option<usize>, path: &str) -> String {
        let base = from
            .and_then(|from| self.all.get(from))
            .and_then(|loaded| loaded.path.as_deref());
        joined(base, path)
    }

    pub(crate) fn resolve(&self, from: usize, asset: &str) -> Option<usize> {
        self.all.get(from)?.assets.get(asset).copied()
    }

    pub(crate) fn stack(&self, index: usize) -> Vec<usize> {
        let mut out = Vec::new();
        self.collect_stack(index, &mut out);
        out
    }

    pub(crate) fn stack_is_whole(&self, index: usize) -> bool {
        self.stack(index)
            .into_iter()
            .all(|layer| self.is_whole(layer))
    }

    pub(crate) fn stacks_are_whole(&self) -> bool {
        (0..self.all.len()).all(|layer| self.is_whole(layer))
    }

    fn is_whole(&self, layer: usize) -> bool {
        self.all.get(layer).is_some_and(|loaded| {
            !loaded.layer.cut
                && sublayer_assets(&loaded.layer).all(|asset| loaded.assets.contains_key(asset))
        })
    }

    fn collect_stack(&self, index: usize, out: &mut Vec<usize>) {
        if out.contains(&index) {
            return;
        }
        let Some(loaded) = self.all.get(index) else {
            return;
        };
        out.push(index);
        for asset in sublayer_assets(&loaded.layer) {
            if let Some(sublayer) = loaded.assets.get(asset) {
                self.collect_stack(*sublayer, out);
            }
        }
    }
}

fn sublayer_assets(layer: &Layer) -> impl Iterator<Item = &str> {
    layer.metadata.iter().flat_map(|item| match &item.value {
        MetaValue::SubLayers(sublayers) => sublayers
            .iter()
            .map(|sublayer| sublayer.asset.as_str())
            .collect::<Vec<_>>(),
        _ => Vec::new(),
    })
}

/// Visits every external asset path named by `layer`'s `subLayers`,
/// `references`, and `payload` metadata with its arc kind token.
pub(crate) fn visit_asset_paths(layer: &Layer, mut visit: impl FnMut(&'static str, &str)) {
    for asset in sublayer_assets(layer) {
        visit("subLayers", asset);
    }
    for prim in &layer.prims {
        prim.visit_metadata(&mut |metadata| {
            for item in metadata {
                let (arc, items) = match &item.value {
                    MetaValue::References(items) => ("references", items),
                    MetaValue::Payloads(items) => ("payload", items),
                    _ => continue,
                };
                for reference in items {
                    if let Some(asset) = &reference.asset {
                        visit(arc, asset);
                    }
                }
            }
        });
    }
}

pub(crate) fn is_absolute(path: &str) -> bool {
    path.starts_with(['/', '\\'])
        || path
            .split_once(':')
            .is_some_and(|(scheme, _)| !scheme.is_empty() && !scheme.contains(['/', '\\']))
}

fn joined(base: Option<&str>, path: &str) -> String {
    let folder = base.map(|base| split_path(base).0);
    match folder.filter(|folder| !folder.is_empty()) {
        Some(directory) if !is_absolute(path) => {
            format!("{directory}{}", path.strip_prefix("./").unwrap_or(path))
        }
        _ => path.to_owned(),
    }
}

struct Named<'a> {
    id: String,
    file: Option<String>,
    path: Option<String>,
    member: Option<(usize, String)>,
    view: View<'a>,
}

fn member<'p, 'a>(
    packages: &'p [Package<'a>],
    from: &Loaded,
    path: &str,
) -> Option<(usize, &'p Package<'a>, String)> {
    let (index, root) = from.member.as_ref()?;
    let package = packages.get(*index)?;
    let name = crate::usdz::member_name(root, path)?;
    package
        .snapshot
        .entries()
        .iter()
        .any(|entry| entry.name == name)
        .then_some((*index, package, name))
}

fn format_member_id(file: Option<&str>, name: &str) -> String {
    format!("{}[{name}]", file.unwrap_or(""))
}

fn member_id(from: &Loaded, name: &str) -> String {
    format_member_id(from.file.as_deref(), name)
}

fn identity(
    ctx: &DecodeContext<'_>,
    packages: &[Package<'_>],
    from: &Loaded,
    asset: &str,
) -> Option<String> {
    match member(packages, from, asset) {
        Some((_, _, name)) => Some(member_id(from, &name)),
        None => ctx.locate_companion(from.file.as_deref(), asset).ok(),
    }
}

fn open<'a>(
    ctx: &DecodeContext<'a>,
    packages: &[Package<'a>],
    from: &Loaded,
    asset: &str,
) -> Result<Result<Named<'a>, String>, CodecError> {
    if let Some((index, package, name)) = member(packages, from, asset) {
        let view = match ctx.run_part(|| package.snapshot.open(ctx, &name))? {
            Ok(view) => view,
            Err(error) => return Ok(Err(error.to_string())),
        };
        return Ok(Ok(Named {
            id: member_id(from, &name),
            file: from.file.clone(),
            path: from.path.clone(),
            member: Some((index, name)),
            view,
        }));
    }
    Ok(match ctx.open_companion(from.file.as_deref(), asset)? {
        CompanionLoad::Loaded { id, view } => Ok(Named {
            file: Some(id.clone()),
            path: Some(joined(from.path.as_deref(), asset)),
            id,
            member: None,
            view,
        }),
        CompanionLoad::Unavailable(error) => Err(error.to_string()),
    })
}

pub(crate) fn load<'a>(
    ctx: &DecodeContext<'a>,
    root: Layer,
    package: Option<Package<'a>>,
) -> Result<Layers<'a>, CodecError> {
    let mut layers = Layers::single(root);
    let mut packages: Vec<Package<'a>> = Vec::new();
    let mut by_id: BTreeMap<String, usize> = BTreeMap::new();
    if let Some(root_id) = ctx.root_companion_id() {
        if let Some(first) = layers.all.first_mut() {
            first.id = Some(root_id.clone());
        }
        by_id.insert(root_id, 0);
    }
    if let Some(package) = package {
        let root_id = if let Some(first) = layers.all.first_mut() {
            first.member = Some((0, package.root_name.clone()));
            let id = member_id(first, &package.root_name);
            first.id.get_or_insert_with(|| id.clone());
            Some(id)
        } else {
            None
        };
        if let Some(root_id) = root_id {
            by_id.insert(root_id, 0);
        }
        packages.push(package);
    }
    let mut assets = Vec::new();
    let mut next = 0;
    while let Some(loaded) = layers.all.get(next) {
        assets.clear();
        visit_asset_paths(&loaded.layer, |_, asset| assets.push(asset.to_owned()));
        let mut resolved = BTreeMap::new();
        for asset in assets.drain(..) {
            if resolved.contains_key(&asset) {
                continue;
            }
            if asset.contains('[') {
                layers.unavailable.insert(
                    asset,
                    "package-relative asset paths are not supported".to_owned(),
                );
                continue;
            }
            let Some(loaded) = layers.all.get(next) else {
                break;
            };
            if let Some(index) =
                identity(ctx, &packages, loaded, &asset).and_then(|id| by_id.get(&id).copied())
            {
                resolved.insert(asset, index);
                continue;
            }
            let named = match open(ctx, &packages, loaded, &asset)? {
                Ok(named) => named,
                Err(reason) => {
                    layers.unavailable.insert(asset, reason);
                    continue;
                }
            };
            if let Some(index) = by_id.get(&named.id) {
                resolved.insert(asset, *index);
                continue;
            }
            let mut source = match ctx
                .run_part(|| crate::usdz::source::source(ctx, named.view, Some(&asset)))?
            {
                Ok(source) => source,
                Err(error) => {
                    layers.unavailable.insert(asset, error.to_string());
                    continue;
                }
            };
            let stream = match (&named.path, &named.member) {
                (Some(path), Some((_, name))) => format!("{path}[{name}]"),
                (Some(path), None) => path.clone(),
                (None, Some((_, name))) => name.clone(),
                (None, None) => asset.clone(),
            };
            let layer = match ctx
                .run_part(|| crate::usdz::source::parse(ctx, &mut source, Some(stream)))?
            {
                Ok(layer) => layer,
                Err(error) => {
                    layers.unavailable.insert(asset, error.to_string());
                    continue;
                }
            };
            ctx.charge_entities(1, "usd_companion_layer")?;
            let index = layers.all.len();
            let member = match source.package {
                Some(package) => {
                    let name = package.root_name.clone();
                    by_id.insert(format_member_id(named.file.as_deref(), &name), index);
                    let package_index = packages.len();
                    packages.push(package);
                    Some((package_index, name))
                }
                None => named.member,
            };
            layers.losses.extend(source.losses);
            layers.given_up.extend(source.given_up);
            by_id.insert(named.id.clone(), index);
            resolved.insert(asset, index);
            layers.all.push(Loaded {
                id: Some(named.id),
                layer,
                assets: BTreeMap::new(),
                file: named.file,
                path: named.path,
                member,
            });
        }
        if let Some(loaded) = layers.all.get_mut(next) {
            loaded.assets = resolved;
        }
        next = next
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("layer index overflows"))?;
    }
    layers.packages = packages;
    Ok(layers)
}

#[cfg(test)]
mod tests;
