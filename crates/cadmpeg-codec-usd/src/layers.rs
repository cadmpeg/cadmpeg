// SPDX-License-Identifier: Apache-2.0
//! The layers that a root layer names: its sublayers and the layers of its
//! references and payloads, opened through the decode's companion source
//! (spec §8.4).

use std::collections::BTreeMap;

use cadmpeg_core::decode::{CompanionLoad, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;

use crate::text::syntax::{Layer, MetaItem, MetaValue};
use crate::usdz::Package;

/// Where a resource that a layer names is.
#[derive(Debug)]
pub(crate) enum Resource<'l, 'a> {
    /// A package member: its identity, and the package and member name that
    /// hold it.
    Embedded {
        id: String,
        package: &'l Package<'a>,
        name: String,
    },
    /// A companion file, by identity. The identity can hold a path of this
    /// machine, so no document states it.
    Located(String),
    /// Neither.
    Unlocated,
}

/// One layer of the decode.
#[derive(Debug)]
pub(crate) struct Loaded {
    /// The identity of the layer, or `None` for the root layer.
    pub(crate) id: Option<String>,
    pub(crate) layer: Layer,
    /// The layer index of each asset path that the layer names.
    pub(crate) assets: BTreeMap<String, usize>,
    /// The companion identity of the file that holds the layer, or `None`
    /// for the input.
    file: Option<String>,
    /// The path of `file` from the input, as the layers state it.
    path: Option<String>,
    /// The package and member name of a layer inside a package.
    member: Option<(usize, String)>,
}

/// The layers of a decode; index 0 is the root layer.
#[derive(Debug)]
pub(crate) struct Layers<'a> {
    pub(crate) all: Vec<Loaded>,
    /// The packages that hold layers.
    packages: Vec<Package<'a>>,
    /// The asset paths that did not open, with the reason.
    pub(crate) unavailable: BTreeMap<String, String>,
    /// The losses of reading the layers after the root layer.
    pub(crate) losses: Vec<LossNote>,
}

impl<'a> Layers<'a> {
    /// The root layer alone.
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
        }
    }

    pub(crate) fn root(&self) -> &Layer {
        &self.all[0].layer
    }

    /// Where the image that `path` names from layer `from` is: a member of
    /// the package that holds the layer, or a companion file that
    /// [`Self::path_from_input`] also names. The two can differ where a link
    /// leads to the file of the layer.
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

    /// The path from the input of the file that `path` names from layer
    /// `from`, as the layers state it.
    pub(crate) fn path_from_input(&self, from: Option<usize>, path: &str) -> String {
        let base = from
            .and_then(|from| self.all.get(from))
            .and_then(|loaded| loaded.path.as_deref());
        joined(base, path)
    }

    /// The layer that `asset` names from layer `from`.
    pub(crate) fn resolve(&self, from: usize, asset: &str) -> Option<usize> {
        self.all.get(from)?.assets.get(asset).copied()
    }

    /// The layer stack of layer `index`: the layer, then the stacks of its
    /// sublayers in order, each layer once.
    pub(crate) fn stack(&self, index: usize) -> Vec<usize> {
        let mut out = Vec::new();
        self.collect_stack(index, &mut out);
        out
    }

    /// Whether every sublayer of the layer stack of layer `index` opened.
    pub(crate) fn stack_is_whole(&self, index: usize) -> bool {
        self.stack(index)
            .into_iter()
            .all(|layer| self.sublayers_open(layer))
    }

    /// Whether every sublayer of every layer opened.
    pub(crate) fn stacks_are_whole(&self) -> bool {
        (0..self.all.len()).all(|layer| self.sublayers_open(layer))
    }

    fn sublayers_open(&self, layer: usize) -> bool {
        self.all.get(layer).is_some_and(|loaded| {
            sublayer_assets(&loaded.layer).all(|asset| loaded.assets.contains_key(asset))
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

/// The asset paths that a layer names: its sublayers, then the assets of
/// its references and payloads.
fn asset_paths(layer: &Layer) -> Vec<String> {
    let mut out: Vec<String> = sublayer_assets(layer).map(str::to_owned).collect();
    for prim in &layer.prims {
        prim.visit_metadata(&mut |metadata| metadata_assets(metadata, &mut out));
    }
    out
}

fn metadata_assets(metadata: &[MetaItem], out: &mut Vec<String>) {
    for item in metadata {
        if let MetaValue::References(items) | MetaValue::Payloads(items) = &item.value {
            out.extend(items.iter().filter_map(|item| item.asset.clone()));
        }
    }
}

/// Whether `path` names a file without the layer that authors it: a rooted
/// path, a path with a drive letter, or a URL.
pub(crate) fn is_absolute(path: &str) -> bool {
    path.starts_with(['/', '\\'])
        || path
            .split_once(':')
            .is_some_and(|(scheme, _)| !scheme.is_empty() && !scheme.contains(['/', '\\']))
}

/// `path` as the file `base` names it, read where `base` is read.
fn joined(base: Option<&str>, path: &str) -> String {
    match base.and_then(|base| base.rfind(['/', '\\']).and_then(|end| base.get(..=end))) {
        Some(directory) if !is_absolute(path) => {
            format!("{directory}{}", path.strip_prefix("./").unwrap_or(path))
        }
        _ => path.to_owned(),
    }
}

/// A layer that an asset path names: its identity, the file and package
/// member that hold it, and its bytes.
struct Named<'a> {
    id: String,
    file: Option<String>,
    path: Option<String>,
    member: Option<(usize, String)>,
    view: View<'a>,
}

/// The member of the package that holds `from` that `path` names: the
/// index of the package, the package, and the member name.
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

/// The identity of member `name` of the package that holds `from`.
fn member_id(from: &Loaded, name: &str) -> String {
    format!("{}[{name}]", from.file.as_deref().unwrap_or(""))
}

/// The identity that [`open`] gives the layer that `asset` names from
/// `from`, without reading the layer, or `None` when the companion source
/// does not locate the file.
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

/// Opens the layer that `asset` names from `from`: a member of the package
/// that holds `from`, or a companion file.
fn open<'a>(
    ctx: &DecodeContext<'a>,
    packages: &[Package<'a>],
    from: &Loaded,
    asset: &str,
) -> Result<Result<Named<'a>, String>, CodecError> {
    if let Some((index, package, name)) = member(packages, from, asset) {
        let view = package.snapshot.open(ctx, &name)?;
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

/// Opens every layer that `root` names, directly or through the layers it
/// opens. `package` is the package that holds `root`.
pub(crate) fn load<'a>(
    ctx: &DecodeContext<'a>,
    root: Layer,
    package: Option<Package<'a>>,
) -> Result<Layers<'a>, CodecError> {
    let mut layers = Layers::single(root);
    let mut packages: Vec<Package<'a>> = Vec::new();
    if let Some(package) = package {
        layers.all[0].member = Some((0, package.root_name.clone()));
        packages.push(package);
    }
    let mut by_id: BTreeMap<String, usize> = BTreeMap::new();
    let mut next = 0;
    while let Some(loaded) = layers.all.get(next) {
        let assets = asset_paths(&loaded.layer);
        let mut resolved = BTreeMap::new();
        for asset in assets {
            if resolved.contains_key(&asset) || asset.contains('[') {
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
            let mut source = match crate::usdz::source::source(ctx, named.view, Some(&asset)) {
                Ok(source) => source,
                Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
                Err(error) => {
                    layers.unavailable.insert(asset, error.to_string());
                    continue;
                }
            };
            let layer = match crate::usdz::source::parse(ctx, &mut source) {
                Ok(layer) => layer,
                Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
                Err(error) => {
                    layers.unavailable.insert(asset, error.to_string());
                    continue;
                }
            };
            ctx.charge_entities(1, "usd_companion_layer")?;
            let member = match source.package {
                Some(package) => {
                    let name = package.root_name.clone();
                    packages.push(package);
                    Some((packages.len() - 1, name))
                }
                None => named.member,
            };
            layers.losses.extend(source.losses);
            let index = layers.all.len();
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
        next += 1;
    }
    layers.packages = packages;
    Ok(layers)
}

#[cfg(test)]
mod tests;
