// SPDX-License-Identifier: Apache-2.0
//! Holder checks for null-refusing newtype structs across the three wire crates.

use std::collections::BTreeSet;
use std::path::Path;

use syn::spanned::Spanned;

use super::uses::initializer_items;
use super::{
    associated_type, bare_parameter, module_scope, parameter_bounds, parameter_slot, path_text,
    positional_arguments, relative_path, Declaration, Declarations, Site, MAX_TYPE_DEPTH,
    TRAITS_WITHOUT_ASSOCIATED_TYPES, WIRE_ROOTS,
};
use crate::{
    collect_rust_sources, container_conversion, derive_list_names_deserialize,
    derive_list_names_serialize, derive_list_names_tagged_reader, field_states, is_test_module,
    is_test_path, parse_source, states_default, states_skip,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum HolderMention {
    None,
    Direct,
    Wrapped,
}

fn wrap_mention(mention: HolderMention) -> HolderMention {
    match mention {
        HolderMention::None => HolderMention::None,
        HolderMention::Direct | HolderMention::Wrapped => HolderMention::Wrapped,
    }
}

fn combine_mentions(first: HolderMention, second: HolderMention) -> HolderMention {
    match (first, second) {
        (HolderMention::Wrapped, _) | (_, HolderMention::Wrapped) => HolderMention::Wrapped,
        (HolderMention::Direct, _) | (_, HolderMention::Direct) => HolderMention::Direct,
        (HolderMention::None, HolderMention::None) => HolderMention::None,
    }
}

/// Checks every field of the three wire crates whose type names any of
/// `holders`: each must be a direct named field with `default` (when read)
/// and `skip_serializing_if` (when written); any other mention is an offender.
pub(crate) fn check_newtype_holders(
    root: &Path,
    declarations: &Declarations,
    holders: &BTreeSet<Declaration>,
    offenders: &mut Vec<String>,
) {
    if holders.is_empty() {
        return;
    }
    let index = declarations.trait_index();
    let holder_list: Vec<(&Declaration, Vec<String>)> = holders
        .iter()
        .map(|holder| (holder, index.renamed(&holder.name)))
        .collect();
    for source in WIRE_ROOTS {
        let mut files = Vec::new();
        collect_rust_sources(&root.join(source), &mut files)
            .unwrap_or_else(|error| panic!("cannot collect {source}: {error}"));
        files.sort();
        for file in files {
            let relative = relative_path(root, &file);
            if is_test_path(&relative) {
                continue;
            }
            let parsed_file = parse_source(&file, &relative);
            walk_items(
                &parsed_file.1.items,
                &relative,
                &module_scope(&relative),
                declarations,
                &holder_list,
                offenders,
            );
        }
    }
}

fn walk_items(
    items: &[syn::Item],
    relative: &str,
    scope: &[String],
    declarations: &Declarations,
    holders: &[(&Declaration, Vec<String>)],
    offenders: &mut Vec<String>,
) {
    for item in items {
        match item {
            syn::Item::Struct(declaration) => {
                let owner = Declaration {
                    path: relative.to_owned(),
                    scope: scope.to_owned(),
                    name: declaration.ident.to_string(),
                };
                check_container_fields(
                    &owner,
                    &declaration.attrs,
                    &declaration.generics,
                    std::iter::once((true, true, &declaration.fields)),
                    declarations,
                    holders,
                    offenders,
                );
            }
            syn::Item::Enum(declaration) => {
                let owner = Declaration {
                    path: relative.to_owned(),
                    scope: scope.to_owned(),
                    name: declaration.ident.to_string(),
                };
                let groups = declaration.variants.iter().map(|variant| {
                    let skipped = field_attrs_state(&variant.attrs, "skip");
                    let variant_writes =
                        !skipped && !field_attrs_state(&variant.attrs, "skip_serializing");
                    let variant_reads =
                        !skipped && !field_attrs_state(&variant.attrs, "skip_deserializing");
                    (variant_writes, variant_reads, &variant.fields)
                });
                check_container_fields(
                    &owner,
                    &declaration.attrs,
                    &declaration.generics,
                    groups,
                    declarations,
                    holders,
                    offenders,
                );
            }
            syn::Item::Mod(module) => {
                if is_test_module(module) {
                    continue;
                }
                if let Some((_, nested)) = &module.content {
                    let mut nested_scope = scope.to_owned();
                    nested_scope.push(module.ident.to_string());
                    walk_items(
                        nested,
                        relative,
                        &nested_scope,
                        declarations,
                        holders,
                        offenders,
                    );
                }
            }
            syn::Item::Const(syn::ItemConst { expr, .. })
            | syn::Item::Static(syn::ItemStatic { expr, .. }) => walk_items(
                &initializer_items(expr),
                relative,
                scope,
                declarations,
                holders,
                offenders,
            ),
            _ => {}
        }
    }
}

fn field_attrs_state(attrs: &[syn::Attribute], name: &str) -> bool {
    let mut stated = false;
    for attribute in attrs {
        if !attribute.path().is_ident("serde") {
            continue;
        }
        attribute
            .parse_nested_meta(|meta| {
                if meta.path.is_ident(name) {
                    stated = true;
                }
                crate::skip_meta_value(&meta)?;
                Ok(())
            })
            .expect("every serde attribute in the wire crates parses as a nested meta list");
    }
    stated
}

fn check_container_fields<'a>(
    owner: &Declaration,
    attrs: &[syn::Attribute],
    generics: &syn::Generics,
    groups: impl Iterator<Item = (bool, bool, &'a syn::Fields)>,
    declarations: &Declarations,
    holders: &[(&Declaration, Vec<String>)],
    offenders: &mut Vec<String>,
) {
    let writes = attrs.iter().any(derive_list_names_serialize)
        && container_conversion(attrs, "into").is_none()
        && container_conversion(attrs, "remote").is_none();
    let reads = (attrs.iter().any(derive_list_names_deserialize)
        || attrs.iter().any(derive_list_names_tagged_reader))
        && container_conversion(attrs, "from").is_none()
        && container_conversion(attrs, "try_from").is_none()
        && container_conversion(attrs, "remote").is_none();
    if !writes && !reads {
        return;
    }
    let site = Site {
        file: &owner.path,
        scope: &owner.scope,
        generics,
        impl_parameters: None,
        owner: Some(owner),
    };
    for (group_writes, group_reads, fields) in groups {
        for field in fields {
            if field_states(field, "skip") {
                continue;
            }
            let field_writes = writes && group_writes && !field_states(field, "skip_serializing");
            let field_reads = reads && group_reads && !field_states(field, "skip_deserializing");
            if !field_writes && !field_reads {
                continue;
            }
            let span = field
                .ident
                .as_ref()
                .map_or_else(|| field.ty.span(), syn::Ident::span);
            let name = field
                .ident
                .as_ref()
                .map_or_else(|| "<tuple field>".to_owned(), syn::Ident::to_string);
            let at = format!("{}:{} {}.{name}", owner.path, span.start().line, owner.name);
            for (holder, holder_names) in holders {
                let mut seen_params = BTreeSet::new();
                match declarations.type_mentions_holder(
                    &site,
                    &field.ty,
                    holder,
                    holder_names,
                    &mut seen_params,
                    0,
                ) {
                    Ok(HolderMention::None) => {}
                    Err(reason) => offenders.push(format!("{at} {reason}")),
                    Ok(HolderMention::Wrapped) => offenders.push(format!(
                        "{at} holds {holder} outside a direct named field, so None writes null and {holder} refuses it"
                    )),
                    Ok(HolderMention::Direct) => {
                        if field.ident.is_none() {
                            offenders.push(format!(
                                "{at} holds {holder} in a tuple field, so None writes null and {holder} refuses it"
                            ));
                        } else if field_states(field, "flatten") {
                            offenders.push(format!(
                                "{at} flattens {holder}, so None cannot be omitted by key"
                            ));
                        } else {
                            if field_reads && !states_default(field) {
                                offenders.push(format!(
                                    "{at} holds {holder} and reads it without #[serde(default)]"
                                ));
                            }
                            if field_writes && !states_skip(field) {
                                offenders.push(format!(
                                    "{at} holds {holder} and writes it without #[serde(skip_serializing_if)]"
                                ));
                            }
                        }
                    }
                }
            }
        }
    }
}

impl Declarations {
    fn type_mentions_holder(
        &self,
        site: &Site<'_>,
        ty: &syn::Type,
        holder: &Declaration,
        holder_names: &[String],
        seen_params: &mut BTreeSet<(Declaration, usize)>,
        depth: usize,
    ) -> Result<HolderMention, String> {
        if depth > MAX_TYPE_DEPTH {
            return Err(format!(
                "the aliases and impls reached from {} name each other past {MAX_TYPE_DEPTH} steps",
                site.file
            ));
        }
        let typed = match ty {
            syn::Type::Reference(borrowed) => {
                return self.type_mentions_holder(
                    site,
                    &borrowed.elem,
                    holder,
                    holder_names,
                    seen_params,
                    depth,
                );
            }
            syn::Type::Paren(inner) => {
                return self.type_mentions_holder(
                    site,
                    &inner.elem,
                    holder,
                    holder_names,
                    seen_params,
                    depth,
                );
            }
            syn::Type::Group(inner) => {
                return self.type_mentions_holder(
                    site,
                    &inner.elem,
                    holder,
                    holder_names,
                    seen_params,
                    depth,
                );
            }
            syn::Type::Array(inner) => {
                return self
                    .type_mentions_holder(
                        site,
                        &inner.elem,
                        holder,
                        holder_names,
                        seen_params,
                        depth + 1,
                    )
                    .map(wrap_mention);
            }
            syn::Type::Slice(inner) => {
                return self
                    .type_mentions_holder(
                        site,
                        &inner.elem,
                        holder,
                        holder_names,
                        seen_params,
                        depth + 1,
                    )
                    .map(wrap_mention);
            }
            syn::Type::Ptr(inner) => {
                return self
                    .type_mentions_holder(
                        site,
                        &inner.elem,
                        holder,
                        holder_names,
                        seen_params,
                        depth + 1,
                    )
                    .map(wrap_mention);
            }
            syn::Type::Tuple(tuple) => {
                let mut combined = HolderMention::None;
                for elem in &tuple.elems {
                    let mention = self.type_mentions_holder(
                        site,
                        elem,
                        holder,
                        holder_names,
                        seen_params,
                        depth + 1,
                    )?;
                    combined = combine_mentions(combined, wrap_mention(mention));
                }
                return Ok(combined);
            }
            syn::Type::FnPtr(function) => {
                let mut combined = HolderMention::None;
                for input in &function.inputs {
                    let mention = self.type_mentions_holder(
                        site,
                        &input.ty,
                        holder,
                        holder_names,
                        seen_params,
                        depth + 1,
                    )?;
                    combined = combine_mentions(combined, wrap_mention(mention));
                }
                if let syn::ReturnType::Type(_, output) = &function.output {
                    let mention = self.type_mentions_holder(
                        site,
                        output,
                        holder,
                        holder_names,
                        seen_params,
                        depth + 1,
                    )?;
                    combined = combine_mentions(combined, wrap_mention(mention));
                }
                return Ok(combined);
            }
            syn::Type::ImplTrait(bounded) => {
                return self.bounds_mention_holder(
                    site,
                    &bounded.bounds,
                    holder,
                    holder_names,
                    seen_params,
                    depth + 1,
                );
            }
            syn::Type::TraitObject(object) => {
                return self.bounds_mention_holder(
                    site,
                    &object.bounds,
                    holder,
                    holder_names,
                    seen_params,
                    depth + 1,
                );
            }
            syn::Type::Macro(called) => {
                let mut flat = Vec::new();
                crate::flatten_tokens(&called.mac.tokens, &mut flat);
                if flat.iter().any(|token| holder_names.contains(token)) {
                    return Err(format!(
                        "the type {}!(..) names {holder} in a macro call, which the census does not expand",
                        path_text(&called.mac.path)
                    ));
                }
                return Ok(HolderMention::None);
            }
            syn::Type::Verbatim(_) => {
                return Err("the census does not read the syntax of this type".to_owned());
            }
            syn::Type::Path(typed) => typed,
            _ => return Ok(HolderMention::None),
        };
        if let Some(parameters) = site.impl_parameters {
            let first = typed
                .path
                .segments
                .first()
                .map(|segment| segment.ident.to_string())
                .unwrap_or_default();
            if typed.qself.is_some()
                || (first == "Self" && typed.path.segments.len() > 1)
                || parameters.contains(&first)
            {
                return Err(format!(
                    "the type {} depends on what fills the impl, which the census does not read",
                    path_text(&typed.path)
                ));
            }
        }
        if let Some(parameter) = bare_parameter(ty, site.generics) {
            return self.parameter_mentions_holder(
                site,
                parameter,
                holder,
                holder_names,
                seen_params,
                depth,
            );
        }
        if let Some((parameter, named_trait, name)) = associated_type(ty, site.generics) {
            return self.associated_mentions_holder(
                site,
                &parameter,
                named_trait,
                &name,
                holder,
                holder_names,
                seen_params,
                depth,
            );
        }
        if let Some(qself) = &typed.qself {
            let qself_mention = self.type_mentions_holder(
                site,
                &qself.ty,
                holder,
                holder_names,
                seen_params,
                depth + 1,
            )?;
            let arg_mention = self.path_arguments_mention_holder(
                site,
                &typed.path,
                holder,
                holder_names,
                seen_params,
                depth + 1,
            )?;
            return Ok(wrap_mention(combine_mentions(qself_mention, arg_mention)));
        }
        self.path_mentions_holder(site, typed, holder, holder_names, seen_params, depth)
    }

    fn bounds_mention_holder<'a>(
        &self,
        site: &Site<'_>,
        bounds: impl IntoIterator<Item = &'a syn::TypeParamBound>,
        holder: &Declaration,
        holder_names: &[String],
        seen_params: &mut BTreeSet<(Declaration, usize)>,
        depth: usize,
    ) -> Result<HolderMention, String> {
        let mut combined = HolderMention::None;
        for bound in bounds {
            if let syn::TypeParamBound::Trait(traited) = bound {
                let mention = self.path_arguments_mention_holder(
                    site,
                    &traited.path,
                    holder,
                    holder_names,
                    seen_params,
                    depth,
                )?;
                combined = combine_mentions(combined, wrap_mention(mention));
            }
        }
        Ok(combined)
    }

    fn path_arguments_mention_holder(
        &self,
        site: &Site<'_>,
        path: &syn::Path,
        holder: &Declaration,
        holder_names: &[String],
        seen_params: &mut BTreeSet<(Declaration, usize)>,
        depth: usize,
    ) -> Result<HolderMention, String> {
        let mut combined = HolderMention::None;
        for segment in &path.segments {
            match &segment.arguments {
                syn::PathArguments::AngleBracketed(arguments) => {
                    for argument in &arguments.args {
                        match argument {
                            syn::GenericArgument::Type(inner) => {
                                let mention = self.type_mentions_holder(
                                    site,
                                    inner,
                                    holder,
                                    holder_names,
                                    seen_params,
                                    depth,
                                )?;
                                combined = combine_mentions(combined, wrap_mention(mention));
                            }
                            syn::GenericArgument::AssocType(bound) => {
                                let mention = self.type_mentions_holder(
                                    site,
                                    &bound.ty,
                                    holder,
                                    holder_names,
                                    seen_params,
                                    depth,
                                )?;
                                combined = combine_mentions(combined, wrap_mention(mention));
                            }
                            syn::GenericArgument::Constraint(constraint) => {
                                let mention = self.bounds_mention_holder(
                                    site,
                                    &constraint.bounds,
                                    holder,
                                    holder_names,
                                    seen_params,
                                    depth,
                                )?;
                                combined = combine_mentions(combined, wrap_mention(mention));
                            }
                            _ => {}
                        }
                    }
                }
                syn::PathArguments::Parenthesized(arguments) => {
                    for input in &arguments.inputs {
                        let mention = self.type_mentions_holder(
                            site,
                            &input.ty,
                            holder,
                            holder_names,
                            seen_params,
                            depth,
                        )?;
                        combined = combine_mentions(combined, wrap_mention(mention));
                    }
                    if let syn::ReturnType::Type(_, output) = &arguments.output {
                        let mention = self.type_mentions_holder(
                            site,
                            output,
                            holder,
                            holder_names,
                            seen_params,
                            depth,
                        )?;
                        combined = combine_mentions(combined, wrap_mention(mention));
                    }
                }
                syn::PathArguments::None => {}
            }
        }
        Ok(combined)
    }

    fn path_mentions_holder(
        &self,
        site: &Site<'_>,
        typed: &syn::TypePath,
        holder: &Declaration,
        holder_names: &[String],
        seen_params: &mut BTreeSet<(Declaration, usize)>,
        depth: usize,
    ) -> Result<HolderMention, String> {
        let Some(last) = typed.path.segments.last() else {
            return Ok(HolderMention::None);
        };
        let mut bare = typed.path.clone();
        if let Some(segment) = bare.segments.last_mut() {
            segment.arguments = syn::PathArguments::None;
        }
        let Some((path, scope, name)) = self
            .resolver()
            .resolve_across_crates(site.file, site.scope, &bare)
        else {
            let arg_mention = self.path_arguments_mention_holder(
                site,
                &typed.path,
                holder,
                holder_names,
                seen_params,
                depth + 1,
            )?;
            let external = self.resolver().is_external(site.file, site.scope, &bare);
            if !external
                && holder_names.contains(&last.ident.to_string())
                && !self.has_non_module_prefix(site.file, site.scope, &bare)
            {
                return Err(format!(
                    "the type {} can name {holder}, and resolves to no one declaration",
                    path_text(&typed.path)
                ));
            }
            return Ok(arg_mention);
        };
        let declaration = Declaration { path, scope, name };
        if declaration == *holder {
            let arg_mention = self.path_arguments_mention_holder(
                site,
                &typed.path,
                holder,
                holder_names,
                seen_params,
                depth + 1,
            )?;
            return Ok(combine_mentions(HolderMention::Direct, arg_mention));
        }
        let index = self.trait_index();
        let Some(alias) = index.aliases.get(&declaration) else {
            return self.path_arguments_mention_holder(
                site,
                &typed.path,
                holder,
                holder_names,
                seen_params,
                depth + 1,
            );
        };
        let alias_site = Site {
            file: &declaration.path,
            scope: &declaration.scope,
            generics: &alias.generics,
            impl_parameters: None,
            owner: Some(&declaration),
        };
        let parameters: Vec<&syn::TypeParam> = alias.generics.type_params().collect();
        let names: Vec<&syn::Ident> = parameters.iter().map(|declared| &declared.ident).collect();
        let mut body = &alias.ty;
        while let syn::Type::Reference(borrowed) = body {
            body = &borrowed.elem;
        }
        let named = match body {
            syn::Type::Path(named) if named.qself.is_none() => named.path.get_ident(),
            _ => None,
        };
        if let Some(position) = named.and_then(|ident| names.iter().position(|name| *name == ident))
        {
            let parameter = parameters[position];
            let arguments = positional_arguments(&last.arguments);
            let slot = parameter_slot(&alias.generics, &parameter.ident);
            return match (
                slot.and_then(|slot| arguments.get(slot)),
                &parameter.default,
            ) {
                (Some(Some(argument)), _) => self.type_mentions_holder(
                    site,
                    argument,
                    holder,
                    holder_names,
                    seen_params,
                    depth + 1,
                ),
                (Some(None), _) => Ok(HolderMention::None),
                (None, Some((_, default))) => self.type_mentions_holder(
                    &alias_site,
                    default,
                    holder,
                    holder_names,
                    seen_params,
                    depth + 1,
                ),
                (None, None) => Ok(HolderMention::None),
            };
        }
        let body_mention = self.type_mentions_holder(
            &alias_site,
            &alias.ty,
            holder,
            holder_names,
            seen_params,
            depth + 1,
        )?;
        let arg_mention = self.path_arguments_mention_holder(
            site,
            &typed.path,
            holder,
            holder_names,
            seen_params,
            depth + 1,
        )?;
        Ok(combine_mentions(body_mention, arg_mention))
    }

    fn parameter_mentions_holder(
        &self,
        site: &Site<'_>,
        parameter: &syn::Ident,
        holder: &Declaration,
        holder_names: &[String],
        seen_params: &mut BTreeSet<(Declaration, usize)>,
        depth: usize,
    ) -> Result<HolderMention, String> {
        let Some(owner) = site.owner else {
            return Ok(HolderMention::None);
        };
        let parameters: Vec<&syn::TypeParam> = site.generics.type_params().collect();
        let Some(position) = parameters
            .iter()
            .position(|declared| declared.ident == *parameter)
        else {
            return Ok(HolderMention::None);
        };
        // A walk that is already inside a parameter leaves that parameter out,
        // so only a walk that starts here has the whole answer.
        let memo = (seen_params.is_empty() && site.impl_parameters.is_none())
            .then(|| (owner.clone(), position, holder.clone()));
        if let Some(mention) = memo
            .as_ref()
            .and_then(|memo| self.parameter_holders.borrow().get(memo).copied())
        {
            return Ok(mention);
        }
        let key = (owner.clone(), position);
        if !seen_params.insert(key.clone()) {
            return Ok(HolderMention::None);
        }
        let index = self.trait_index();
        let names = index.renamed(&owner.name);
        let Some(slot) = parameter_slot(site.generics, parameter) else {
            seen_params.remove(&key);
            return Ok(HolderMention::None);
        };
        let mut mention = HolderMention::None;
        if let Some((_, default)) = &parameters[position].default {
            mention = combine_mentions(
                mention,
                self.type_mentions_holder(
                    site,
                    default,
                    holder,
                    holder_names,
                    seen_params,
                    depth + 1,
                )?,
            );
        }
        let mut use_indices = BTreeSet::new();
        for name in &names {
            if let Some(hits) = index.uses_by_name.get(name) {
                use_indices.extend(hits.iter().copied());
            }
        }
        for usage in use_indices.into_iter().map(|idx| &index.uses[idx]) {
            let written = &index.sites[usage.site];
            let Some(resolved) = self
                .resolver()
                .resolve_across_crates(&written.path, &written.scope, &usage.path)
                .map(|(path, scope, name)| Declaration { path, scope, name })
            else {
                continue;
            };
            if resolved != *owner {
                continue;
            }
            let Some(Some(argument)) = usage.arguments.get(slot) else {
                continue;
            };
            let read = written.read
                || written
                    .owner
                    .as_ref()
                    .is_some_and(|declared| index.hand_read.contains(&declared.name));
            if bare_parameter(argument, &written.generics).is_some() && !read {
                continue;
            }
            let use_site = Site {
                file: &written.path,
                scope: &written.scope,
                generics: &written.generics,
                impl_parameters: written.impl_parameters.as_deref(),
                owner: written.owner.as_ref(),
            };
            mention = combine_mentions(
                mention,
                self.type_mentions_holder(
                    &use_site,
                    argument,
                    holder,
                    holder_names,
                    seen_params,
                    depth + 1,
                )?,
            );
        }
        seen_params.remove(&key);
        if let Some(memo) = memo {
            self.parameter_holders.borrow_mut().insert(memo, mention);
        }
        Ok(mention)
    }

    #[expect(clippy::too_many_arguments)]
    fn associated_mentions_holder(
        &self,
        site: &Site<'_>,
        parameter: &str,
        named_trait: Option<syn::Path>,
        name: &str,
        holder: &Declaration,
        holder_names: &[String],
        seen_params: &mut BTreeSet<(Declaration, usize)>,
        depth: usize,
    ) -> Result<HolderMention, String> {
        let index = self.trait_index();
        let bounds = match named_trait {
            Some(path) => vec![path],
            None => parameter_bounds(site.generics, parameter),
        };
        let mut declaring = Vec::new();
        for bound in &bounds {
            let Some(declaration) = self.resolve(site.file, site.scope, bound) else {
                let base = bound
                    .segments
                    .last()
                    .map(|segment| segment.ident.to_string())
                    .unwrap_or_default();
                if TRAITS_WITHOUT_ASSOCIATED_TYPES.contains(&base.as_str())
                    && !index.traits.keys().any(|declared| declared.name == base)
                {
                    continue;
                }
                return Ok(HolderMention::None);
            };
            if let Some(types) = index.traits.get(&declaration) {
                if matches!(
                    types.get(name),
                    Some(super::AssociatedDeclaration::Required)
                ) {
                    declaring.push(declaration);
                }
            }
        }
        let [trait_declaration] = declaring.as_slice() else {
            return Ok(HolderMention::None);
        };
        // As for a parameter, a walk inside one does not have the whole answer.
        let memo = seen_params
            .is_empty()
            .then(|| (trait_declaration.clone(), name.to_owned(), holder.clone()));
        if let Some(mention) = memo
            .as_ref()
            .and_then(|memo| self.associated_holders.borrow().get(memo).copied())
        {
            return Ok(mention);
        }
        let names = index.renamed(&trait_declaration.name);
        let no_generics = syn::Generics::default();
        let mut combined = HolderMention::None;
        for implementation in &index.impls {
            if implementation
                .trait_path
                .segments
                .last()
                .is_none_or(|segment| !names.contains(&segment.ident.to_string()))
            {
                continue;
            }
            let Some(resolved) = self.resolve(
                &implementation.path,
                &implementation.scope,
                &implementation.trait_path,
            ) else {
                continue;
            };
            if resolved != *trait_declaration {
                continue;
            }
            let Some(stated) = implementation.types.get(name) else {
                continue;
            };
            let impl_site = Site {
                file: &implementation.path,
                scope: &implementation.scope,
                generics: &no_generics,
                impl_parameters: Some(&implementation.parameters),
                owner: None,
            };
            for value in stated.iter().flatten() {
                let mention = self.type_mentions_holder(
                    &impl_site,
                    value,
                    holder,
                    holder_names,
                    seen_params,
                    depth + 1,
                )?;
                combined = combine_mentions(combined, mention);
            }
        }
        if let Some(memo) = memo {
            self.associated_holders.borrow_mut().insert(memo, combined);
        }
        Ok(combined)
    }
}
