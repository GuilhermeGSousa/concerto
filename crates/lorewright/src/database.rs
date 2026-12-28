use std::collections::{HashMap, HashSet};
use std::fmt;

use anyhow::Context;
use concerto_asset_format::Tagged;
use concerto_foundation::assets::{Asset, LoadableAsset, asset_server::AssetLoadContext};
use unicode_normalization::UnicodeNormalization;

use crate::LoreQuery;

/// Who a world was exported for, which decides what its notes hold.
#[derive(Tagged, Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoreAudience {
    /// Anyone: the writer's secrets and unpublished notes were left out.
    Public,
    /// The players of a tabletop game: what the writer hides from readers was left out.
    Players,
    /// The writer: every secret is in the file, and so in a game that ships it.
    Gm,
}

/// A world written in Lorewright: its notes, their fields, and the links between them.
///
/// Import a `.lore` file to make one, load it as any asset, then look a note up with
/// [`note`](Self::note) or find several with [`query`](Self::query). Names, traits and fields are
/// matched without regard to case.
///
/// # Examples
///
/// ```
/// use concerto_lorewright::{LoreDatabase, LoreQuery};
///
/// fn towns_of(lore: &LoreDatabase, region: &str) -> Vec<String> {
///     let query = LoreQuery::has_trait("settlement")
///         .and(LoreQuery::at_least("size", "town"))
///         .and(LoreQuery::equals("province", region));
///     lore.query(&query).map(|town| town.name().to_string()).collect()
/// }
/// ```
#[derive(Tagged)]
pub struct LoreDatabase {
    pub(crate) audience: LoreAudience,
    pub(crate) traits: Vec<LoreTrait>,
    pub(crate) notes: Vec<StoredNote>,
    #[tagged(skip)]
    pub(crate) index: LoreIndex,
}

#[derive(Tagged)]
pub(crate) struct LoreTrait {
    pub(crate) name: String,
    pub(crate) enums: Vec<LoreEnum>,
}

#[derive(Tagged)]
pub(crate) struct LoreEnum {
    pub(crate) field: String,
    pub(crate) values: Vec<String>,
}

#[derive(Tagged)]
pub(crate) struct StoredNote {
    pub(crate) name: String,
    pub(crate) path: String,
    pub(crate) traits: Vec<String>,
    pub(crate) tags: Vec<String>,
    pub(crate) fields: Vec<StoredField>,
    pub(crate) text_links: Vec<u32>,
    pub(crate) text: String,
}

#[derive(Tagged)]
pub(crate) struct StoredField {
    pub(crate) name: String,
    pub(crate) values: Vec<StoredValue>,
}

#[derive(Tagged)]
pub(crate) enum StoredValue {
    Text(String),
    Link(u32),
}

#[derive(Default)]
pub(crate) struct LoreIndex {
    pub(crate) names: HashMap<String, Vec<usize>>,
    pub(crate) traits: HashMap<String, Vec<usize>>,
    pub(crate) fields: HashSet<String>,
    pub(crate) linked_from: Vec<Vec<usize>>,
}

pub(crate) fn folded(text: &str) -> String {
    match text.is_ascii() {
        true => text.to_ascii_lowercase(),
        false => text.nfc().collect::<String>().to_lowercase(),
    }
}

impl Asset for LoreDatabase {
    fn name() -> &'static str {
        "LoreDatabase"
    }
}

impl LoadableAsset for LoreDatabase {
    fn on_load(&mut self, _context: &AssetLoadContext) -> anyhow::Result<()> {
        self.index = LoreIndex::new(self)?;
        Ok(())
    }
}

impl LoreIndex {
    fn new(lore: &LoreDatabase) -> anyhow::Result<Self> {
        let mut index = Self {
            linked_from: vec![Vec::new(); lore.notes.len()],
            ..Self::default()
        };
        for kind in &lore.traits {
            index.traits.entry(folded(&kind.name)).or_default();
        }
        for (i, note) in lore.notes.iter().enumerate() {
            index.names.entry(folded(&note.name)).or_default().push(i);
            for name in &note.traits {
                let having = index.traits.entry(folded(name)).or_default();
                if having.last() != Some(&i) {
                    having.push(i);
                }
            }
            index
                .fields
                .extend(note.fields.iter().map(|field| folded(&field.name)));
            for to in note.links_out() {
                let from = index
                    .linked_from
                    .get_mut(to)
                    .with_context(|| format!("{} links to a note that is not there", note.path))?;
                if to != i && from.last() != Some(&i) {
                    from.push(i);
                }
            }
        }
        for same in index.names.values_mut() {
            same.sort_by_key(|&i| {
                let path = &lore.notes[i].path;
                PathOrder {
                    nested: path.contains('/'),
                    parts: path.split('/').collect(),
                }
            });
        }
        Ok(index)
    }
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct PathOrder<'a> {
    nested: bool,
    parts: Vec<&'a str>,
}

impl LoreEnum {
    pub(crate) fn rank(&self, value: &str) -> Option<usize> {
        self.values.iter().position(|own| folded(own) == value)
    }
}

impl StoredNote {
    pub(crate) fn links_out(&self) -> impl Iterator<Item = usize> {
        self.fields
            .iter()
            .flat_map(|field| &field.values)
            .filter_map(StoredValue::target)
            .chain(self.text_links.iter().map(|&to| to as usize))
    }

    pub(crate) fn field(&self, name: &str) -> &[StoredValue] {
        self.fields
            .iter()
            .find(|field| folded(&field.name) == folded(name))
            .map_or(&[], |field| &field.values)
    }
}

impl StoredValue {
    fn target(&self) -> Option<usize> {
        match self {
            Self::Text(_) => None,
            Self::Link(to) => Some(*to as usize),
        }
    }
}

impl LoreDatabase {
    /// Who the world was exported for. One for [`LoreAudience::Gm`] holds the writer's secrets.
    pub fn audience(&self) -> LoreAudience {
        self.audience
    }

    /// Every note, by path.
    pub fn notes(&self) -> impl Iterator<Item = LoreNote<'_>> {
        (0..self.notes.len()).map(|index| LoreNote { lore: self, index })
    }

    /// The note called `name`, or `None` when there is none.
    ///
    /// Where notes share a name, give enough of the path to tell them apart, such as `Old/Vel`. The
    /// name alone gives the one in no folder, or else the first by path. A note renamed in
    /// Lorewright is no longer found by its old name.
    pub fn note(&self, name: &str) -> Option<LoreNote<'_>> {
        self.resolve(name)
            .map(|index| LoreNote { lore: self, index })
    }

    /// The notes `query` finds, by path.
    pub fn query<'a>(&'a self, query: &LoreQuery) -> impl Iterator<Item = LoreNote<'a>> + use<'a> {
        self.select(query)
            .into_iter()
            .map(|index| LoreNote { lore: self, index })
    }

    pub(crate) fn resolve(&self, name: &str) -> Option<usize> {
        let wanted = folded(name);
        let base = wanted.rsplit('/').next().unwrap_or(&wanted);
        let short = base.strip_suffix(".md");
        let same = self
            .index
            .names
            .get(base)
            .or_else(|| self.index.names.get(short?))?;
        if !wanted.contains('/') {
            return same.first().copied();
        }
        let wanted = wanted.strip_suffix(".md").unwrap_or(&wanted);
        same.iter().copied().find(|&i| {
            let path = folded(&self.notes[i].path);
            path.strip_suffix(".md")
                .unwrap_or(&path)
                .strip_suffix(wanted)
                .is_some_and(|folder| folder.is_empty() || folder.ends_with('/'))
        })
    }
}

/// A note of a [`LoreDatabase`]: a person, a place, an event, or anything else the writer wrote of.
#[derive(Clone, Copy)]
pub struct LoreNote<'a> {
    pub(crate) lore: &'a LoreDatabase,
    pub(crate) index: usize,
}

impl fmt::Debug for LoreNote<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("LoreNote").field(&self.path()).finish()
    }
}

impl PartialEq for LoreNote<'_> {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self.lore, other.lore) && self.index == other.index
    }
}

impl<'a> LoreNote<'a> {
    pub(crate) fn stored(&self) -> &'a StoredNote {
        &self.lore.notes[self.index]
    }

    fn at(&self, index: usize) -> LoreNote<'a> {
        LoreNote {
            lore: self.lore,
            index,
        }
    }

    /// The note's name, which another note may share.
    pub fn name(&self) -> &'a str {
        &self.stored().name
    }

    /// Where the note is in the writer's folder, such as `Places/Harrowmouth.md`; no two notes share one.
    pub fn path(&self) -> &'a str {
        &self.stored().path
    }

    /// The note's text as Markdown, with `[[links]]` to other notes of the world.
    pub fn text(&self) -> &'a str {
        &self.stored().text
    }

    /// What kinds of thing the note is, such as `settlement`.
    pub fn traits(&self) -> impl Iterator<Item = &'a str> + use<'a> {
        self.stored().traits.iter().map(String::as_str)
    }

    /// The note's tags, without their `#`.
    pub fn tags(&self) -> impl Iterator<Item = &'a str> + use<'a> {
        self.stored().tags.iter().map(String::as_str)
    }

    /// Whether the note has the trait `name`.
    pub fn has_trait(&self, name: &str) -> bool {
        self.traits().any(|own| folded(own) == folded(name))
    }

    /// The first value of `field`, a link as the name of its note, or `None` when it has none.
    pub fn value(&self, field: &str) -> Option<&'a str> {
        self.values(field).next()
    }

    /// The values of `field`, a link as the name of its note; none when the note lacks the field.
    pub fn values(&self, field: &str) -> impl Iterator<Item = &'a str> + use<'a> {
        let lore = self.lore;
        self.stored().field(field).iter().map(|value| match value {
            StoredValue::Text(text) => text.as_str(),
            StoredValue::Link(to) => lore.notes[*to as usize].name.as_str(),
        })
    }

    /// The first value of `field` as a number, or `None` when it is not one.
    pub fn number(&self, field: &str) -> Option<f64> {
        self.value(field)?.trim().parse().ok()
    }

    /// The first note `field` links to, or `None` when it links to none.
    pub fn link(&self, field: &str) -> Option<LoreNote<'a>> {
        self.links(field).next()
    }

    /// The notes `field` links to, as the writer listed them.
    pub fn links(&self, field: &str) -> impl Iterator<Item = LoreNote<'a>> + use<'a> {
        let note = *self;
        self.stored()
            .field(field)
            .iter()
            .filter_map(StoredValue::target)
            .map(move |to| note.at(to))
    }

    /// The notes the note's text links to, each once.
    pub fn text_links(&self) -> impl Iterator<Item = LoreNote<'a>> + use<'a> {
        let note = *self;
        self.stored()
            .text_links
            .iter()
            .map(move |&to| note.at(to as usize))
    }

    /// The other notes that link to this one, in a field or in their text, by path.
    pub fn linked_from(&self) -> impl Iterator<Item = LoreNote<'a>> + use<'a> {
        let note = *self;
        self.lore.index.linked_from[self.index]
            .iter()
            .map(move |&from| note.at(from))
    }
}
