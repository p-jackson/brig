use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use anyhow::Result;
use syn::ext::IdentExt;
use syn::{
    Attribute, Expr, Field, Ident, ImplItem, Item, ItemMod, Lit, Meta, TraitItem, Type, UseTree,
    Visibility,
};

use crate::comments::{Position, Source, Sources};

type ItemPath = Vec<String>;

pub fn allowed_documentation(root_file: &Path, sources: &Sources) -> Result<BTreeSet<Position>> {
    let Some(source) = sources.get(root_file) else {
        return Ok(BTreeSet::new());
    };
    let parsed = source.parse(root_file)?;
    let mut allowed = first_paragraph(root_file, source, &parsed.attrs);
    let directory = root_file.parent().unwrap_or(Path::new(""));
    let mut library = Library {
        sources,
        modules: BTreeMap::new(),
    };
    library.load(vec![], root_file, directory, parsed.items)?;
    let exports = Exports::of(&library);
    for (path, module) in &library.modules {
        for attribute in exports.documentable(path, module) {
            let start = attribute.pound_token.span.byte_range().start;
            let is_line_documentation = sources
                .get(&module.file)
                .and_then(|source| source.text.get(start..))
                .is_some_and(|text| text.starts_with("///"));
            if is_line_documentation {
                allowed.insert((module.file.clone(), start));
            }
        }
    }
    Ok(allowed)
}

fn first_paragraph(file: &Path, source: &Source, attributes: &[Attribute]) -> BTreeSet<Position> {
    let mut paragraph = BTreeSet::new();
    let mut previous_line = None;
    for attribute in attributes {
        let span = attribute.pound_token.span;
        let Some(text) = source
            .text
            .get(span.byte_range())
            .and_then(|text| text.strip_prefix("//!"))
        else {
            continue;
        };
        let line = span.start().line;
        let continues = previous_line.is_none_or(|previous| previous + 1 == line);
        if text.trim().is_empty() || !continues {
            break;
        }
        paragraph.insert((file.to_owned(), span.byte_range().start));
        previous_line = Some(line);
    }
    paragraph
}

struct Library<'a> {
    sources: &'a Sources,
    modules: BTreeMap<ItemPath, Module>,
}

struct Module {
    file: PathBuf,
    items: Vec<Item>,
    imports: Vec<Import>,
}

struct Import {
    path: ItemPath,
    name: Option<String>,
    public: bool,
}

impl Library<'_> {
    fn load(
        &mut self,
        path: ItemPath,
        file: &Path,
        directory: &Path,
        mut items: Vec<Item>,
    ) -> Result<()> {
        items.retain(|item| !is_test_only(item));
        for item in &mut items {
            let Item::Mod(declaration) = item else {
                continue;
            };
            let name = name_of(&declaration.ident);
            let child = join(&path, &name);
            if let Some((_, items)) = declaration.content.take() {
                self.load(child, file, &directory.join(&name), items)?;
            } else if let Some((file, directory)) = self.locate(declaration, file, directory)
                && let Some(source) = self.sources.get(&file)
            {
                self.load(child, &file, &directory, source.parse(&file)?.items)?;
            }
        }
        let mut imports = Vec::new();
        for item in &items {
            if let Item::Use(item) = item
                && item.leading_colon.is_none()
            {
                collect_imports(&item.tree, &[], is_public(&item.vis), &mut imports);
            }
        }
        self.modules.insert(
            path,
            Module {
                file: file.to_owned(),
                items,
                imports,
            },
        );
        Ok(())
    }

    fn locate(
        &self,
        declaration: &ItemMod,
        file: &Path,
        directory: &Path,
    ) -> Option<(PathBuf, PathBuf)> {
        let beside = file.parent()?;
        if let Some(given) = declaration.attrs.iter().find_map(path_attribute) {
            let file = beside.join(given);
            let directory = file.parent()?.to_owned();
            return Some((file, directory));
        }
        let nested = directory.join(name_of(&declaration.ident));
        [nested.with_extension("rs"), nested.join("mod.rs")]
            .into_iter()
            .find(|file| self.sources.contains_key(file))
            .map(|file| (file, nested))
    }

    fn resolve(
        &self,
        from: &[String],
        path: &[String],
        active: &mut Vec<ItemPath>,
    ) -> Vec<ItemPath> {
        let mut places = vec![from.to_vec()];
        for segment in path {
            places = places
                .into_iter()
                .flat_map(|mut place| match segment.as_str() {
                    "crate" => vec![vec![]],
                    "self" => vec![place],
                    "super" => {
                        place.pop();
                        vec![place]
                    }
                    name => self.look_up(&place, name, active),
                })
                .collect();
        }
        places
    }

    fn look_up(&self, path: &[String], name: &str, active: &mut Vec<ItemPath>) -> Vec<ItemPath> {
        let Some(module) = self.modules.get(path) else {
            return vec![];
        };
        let wanted = join(path, name);
        if module.visibilities(name).next().is_some() {
            return vec![wanted];
        }
        if active.contains(&wanted) {
            return vec![];
        }
        active.push(wanted.clone());
        let mut found = Vec::new();
        for import in &module.imports {
            if import.name.as_deref() == Some(name) {
                found.extend(self.resolve(path, &import.path, active));
            }
        }
        if found.is_empty() {
            for import in module.imports.iter().filter(|import| import.name.is_none()) {
                for target in self.resolve(path, &import.path, active) {
                    found.extend(self.look_up(&target, name, active));
                }
            }
        }
        active.pop();
        if found.is_empty() && module.has_generated_items() {
            found.push(wanted);
        }
        found
    }
}

impl Module {
    fn visibilities(&self, name: &str) -> impl Iterator<Item = &Visibility> {
        self.items
            .iter()
            .filter_map(declaration)
            .filter(move |(ident, ..)| name_of(ident) == name)
            .map(|(_, visibility, _)| visibility)
    }

    fn has_generated_items(&self) -> bool {
        self.items
            .iter()
            .any(|item| matches!(item, Item::Macro(item) if item.ident.is_none()))
    }
}

struct Exports<'a> {
    library: &'a Library<'a>,
    open_modules: BTreeSet<ItemPath>,
    named: BTreeSet<ItemPath>,
}

impl<'a> Exports<'a> {
    fn of(library: &'a Library<'a>) -> Self {
        let mut open_modules = BTreeSet::new();
        let mut named = BTreeSet::new();
        let mut pending = vec![vec![]];
        while let Some(path) = pending.pop() {
            let Some(module) = library.modules.get(&path) else {
                continue;
            };
            if !open_modules.insert(path.clone()) {
                continue;
            }
            for item in &module.items {
                if let Item::Mod(item) = item
                    && is_public(&item.vis)
                {
                    pending.push(join(&path, &name_of(&item.ident)));
                }
            }
            for import in module.imports.iter().filter(|import| import.public) {
                for target in library.resolve(&path, &import.path, &mut vec![]) {
                    if import.name.is_some() {
                        named.insert(target.clone());
                    }
                    pending.push(target);
                }
            }
        }
        Self {
            library,
            open_modules,
            named,
        }
    }

    fn contains(&self, path: &[String]) -> bool {
        let Some((name, parent)) = path.split_last() else {
            return false;
        };
        let Some(module) = self.library.modules.get(parent) else {
            return false;
        };
        let mut visibilities = module.visibilities(name).peekable();
        let is_public = visibilities.peek().is_none() || visibilities.any(is_public);
        is_public && (self.open_modules.contains(parent) || self.named.contains(path))
    }

    fn documentable(&self, path: &[String], module: &'a Module) -> Vec<&'a Attribute> {
        let mut attributes = Vec::new();
        for item in &module.items {
            match item {
                Item::Use(item) => {
                    if is_public(&item.vis) && self.open_modules.contains(path) {
                        attributes.extend(&item.attrs);
                    }
                }
                Item::Macro(item) => {
                    if item
                        .attrs
                        .iter()
                        .any(|attribute| attribute.path().is_ident("macro_export"))
                    {
                        attributes.extend(&item.attrs);
                    }
                }
                Item::Impl(item) => {
                    if item.trait_.is_none() && self.contains_type(path, &item.self_ty) {
                        attributes.extend(item.items.iter().flat_map(public_member));
                    }
                }
                _ => {
                    if let Some((ident, visibility, own)) = declaration(item)
                        && is_public(visibility)
                        && self.contains(&join(path, &name_of(ident)))
                    {
                        attributes.extend(own);
                        attributes.extend(exported_parts(item));
                    }
                }
            }
        }
        attributes
    }

    fn contains_type(&self, from: &[String], implemented: &Type) -> bool {
        let Type::Path(implemented) = implemented else {
            return false;
        };
        let path: ItemPath = implemented
            .path
            .segments
            .iter()
            .map(|segment| name_of(&segment.ident))
            .collect();
        self.library
            .resolve(from, &path, &mut vec![])
            .iter()
            .any(|target| self.contains(target))
    }
}

fn declaration(item: &Item) -> Option<(&Ident, &Visibility, &[Attribute])> {
    match item {
        Item::Const(item) => Some((&item.ident, &item.vis, &item.attrs)),
        Item::Enum(item) => Some((&item.ident, &item.vis, &item.attrs)),
        Item::Fn(item) => Some((&item.sig.ident, &item.vis, &item.attrs)),
        Item::Mod(item) => Some((&item.ident, &item.vis, &item.attrs)),
        Item::Static(item) => Some((&item.ident, &item.vis, &item.attrs)),
        Item::Struct(item) => Some((&item.ident, &item.vis, &item.attrs)),
        Item::Trait(item) => Some((&item.ident, &item.vis, &item.attrs)),
        Item::Type(item) => Some((&item.ident, &item.vis, &item.attrs)),
        Item::Union(item) => Some((&item.ident, &item.vis, &item.attrs)),
        _ => None,
    }
}

fn exported_parts(item: &Item) -> Vec<&Attribute> {
    match item {
        Item::Struct(item) => public_fields(&item.fields),
        Item::Union(item) => public_fields(&item.fields.named),
        Item::Enum(item) => item
            .variants
            .iter()
            .flat_map(|variant| {
                let fields = variant.fields.iter().flat_map(|field| &field.attrs);
                variant.attrs.iter().chain(fields)
            })
            .collect(),
        Item::Trait(item) => item.items.iter().flat_map(trait_member).collect(),
        _ => vec![],
    }
}

fn public_fields<'a>(fields: impl IntoIterator<Item = &'a Field>) -> Vec<&'a Attribute> {
    fields
        .into_iter()
        .filter(|field| is_public(&field.vis))
        .flat_map(|field| &field.attrs)
        .collect()
}

fn trait_member(member: &TraitItem) -> &[Attribute] {
    match member {
        TraitItem::Const(member) => &member.attrs,
        TraitItem::Fn(member) => &member.attrs,
        TraitItem::Type(member) => &member.attrs,
        _ => &[],
    }
}

fn public_member(member: &ImplItem) -> &[Attribute] {
    let (visibility, attributes) = match member {
        ImplItem::Const(member) => (&member.vis, &member.attrs),
        ImplItem::Fn(member) => (&member.vis, &member.attrs),
        ImplItem::Type(member) => (&member.vis, &member.attrs),
        _ => return &[],
    };
    if is_public(visibility) {
        attributes
    } else {
        &[]
    }
}

fn collect_imports(tree: &UseTree, prefix: &[String], public: bool, imports: &mut Vec<Import>) {
    let mut add = |path: ItemPath, name: Option<String>| {
        imports.push(Import { path, name, public });
    };
    match tree {
        UseTree::Path(tree) => {
            let prefix = join(prefix, &name_of(&tree.ident));
            collect_imports(&tree.tree, &prefix, public, imports);
        }
        UseTree::Name(tree) => {
            let path = join(prefix, &name_of(&tree.ident));
            let name = path.iter().rfind(|segment| *segment != "self").cloned();
            add(path, name);
        }
        UseTree::Rename(tree) => {
            add(
                join(prefix, &name_of(&tree.ident)),
                Some(name_of(&tree.rename)),
            );
        }
        UseTree::Glob(_) => add(prefix.to_vec(), None),
        UseTree::Group(tree) => {
            for tree in &tree.items {
                collect_imports(tree, prefix, public, imports);
            }
        }
    }
}

fn path_attribute(attribute: &Attribute) -> Option<String> {
    let Meta::NameValue(meta) = &attribute.meta else {
        return None;
    };
    let Expr::Lit(value) = &meta.value else {
        return None;
    };
    match &value.lit {
        Lit::Str(path) if meta.path.is_ident("path") => Some(path.value()),
        _ => None,
    }
}

fn is_test_only(item: &Item) -> bool {
    let attributes = match item {
        Item::Impl(item) => &item.attrs,
        Item::Macro(item) => &item.attrs,
        Item::Use(item) => &item.attrs,
        _ => declaration(item).map_or(&[][..], |(_, _, attributes)| attributes),
    };
    attributes.iter().any(|attribute| {
        attribute.path().is_ident("cfg")
            && attribute
                .parse_args::<Ident>()
                .is_ok_and(|condition| condition == "test")
    })
}

fn is_public(visibility: &Visibility) -> bool {
    matches!(visibility, Visibility::Public(_))
}

fn name_of(ident: &Ident) -> String {
    ident.unraw().to_string()
}

fn join(path: &[String], name: &str) -> ItemPath {
    let mut joined = path.to_vec();
    joined.push(name.to_owned());
    joined
}
