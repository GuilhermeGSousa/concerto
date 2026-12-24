use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use concerto_asset_import::{ImportContext, ImportError, Importer, NoSettings};
use serde::Deserialize;

use crate::LoreAudience;
use crate::database::{
    LoreDatabase, LoreEnum, LoreIndex, LoreTrait, StoredField, StoredNote, StoredValue,
};

const FORMAT: &str = "lorewright-lore";
const VERSION: u32 = 1;

/// Imports the `.lore` file of `lorewright export lore` as one [`LoreDatabase`] named `lore`.
#[derive(Default)]
pub struct LoreImporter;

#[derive(Deserialize)]
struct Heading {
    #[serde(default)]
    format: String,
    #[serde(default)]
    version: u32,
}

#[derive(Deserialize)]
struct LoreFile {
    audience: String,
    schema: FileSchema,
    notes: Vec<FileNote>,
}

#[derive(Deserialize)]
struct FileSchema {
    traits: BTreeMap<String, BTreeMap<String, FileField>>,
}

#[derive(Deserialize)]
struct FileField {
    #[serde(default)]
    values: Vec<String>,
}

#[derive(Deserialize)]
struct FileNote {
    name: String,
    path: String,
    traits: Vec<String>,
    tags: Vec<String>,
    fields: BTreeMap<String, Vec<FileValue>>,
    text_links: Vec<String>,
    text: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum FileValue {
    Text(String),
    Link(String),
}

struct NotePaths(HashMap<String, u32>);

impl Importer for LoreImporter {
    type Settings = NoSettings;
    type AssetSettings = NoSettings;

    fn name(&self) -> &'static str {
        "lorewright"
    }

    fn supported_extensions(&self) -> &'static [&'static str] {
        &["lore"]
    }

    fn import(
        &self,
        source_path: &Path,
        _settings: &NoSettings,
        _asset_settings: Option<&NoSettings>,
        ctx: &mut ImportContext,
    ) -> Result<(), ImportError> {
        let text =
            std::fs::read_to_string(source_path).map_err(|err| ImportError::SourceUnreadable {
                source_path: source_path.to_path_buf(),
                message: err.to_string(),
            })?;
        let lore = LoreFile::read(&text)
            .and_then(LoreFile::into_database)
            .map_err(|message| ImportError::MalformedSource {
                source_path: source_path.to_path_buf(),
                message,
            })?;
        ctx.emit("lore", &lore)
    }
}

impl LoreFile {
    fn read(text: &str) -> Result<Self, String> {
        let heading: Heading = serde_json::from_str(text).map_err(|err| err.to_string())?;
        if heading.format != FORMAT {
            return Err(format!(
                "its format is '{}', not '{FORMAT}': write it with `lorewright export lore`",
                heading.format
            ));
        }
        if heading.version != VERSION {
            return Err(format!(
                "it is version {} of the format and this engine reads version {VERSION}: update the \
                 older of the two, Lorewright's lore-file plugin or the engine, and export again",
                heading.version
            ));
        }
        serde_json::from_str(text).map_err(|err| err.to_string())
    }

    fn into_database(mut self) -> Result<LoreDatabase, String> {
        self.notes.sort_by(|a, b| a.path.cmp(&b.path));
        let paths = NotePaths::of(&self.notes)?;
        Ok(LoreDatabase {
            audience: match self.audience.as_str() {
                "public" => LoreAudience::Public,
                "players" => LoreAudience::Players,
                "gm" => LoreAudience::Gm,
                other => return Err(format!("no audience is called '{other}'")),
            },
            traits: self.schema.into_traits(),
            notes: self
                .notes
                .into_iter()
                .map(|note| note.into_stored(&paths))
                .collect::<Result<_, _>>()?,
            index: LoreIndex::default(),
        })
    }
}

impl FileSchema {
    fn into_traits(self) -> Vec<LoreTrait> {
        self.traits
            .into_iter()
            .map(|(name, fields)| LoreTrait {
                name,
                enums: fields
                    .into_iter()
                    .filter(|(_, field)| !field.values.is_empty())
                    .map(|(name, field)| LoreEnum {
                        field: name,
                        values: field.values,
                    })
                    .collect(),
            })
            .collect()
    }
}

impl NotePaths {
    fn of(notes: &[FileNote]) -> Result<Self, String> {
        let mut paths = HashMap::new();
        for (index, note) in (0..).zip(notes) {
            if paths.insert(note.path.clone(), index).is_some() {
                return Err(format!("two notes have the path '{}'", note.path));
            }
        }
        Ok(Self(paths))
    }

    fn find(&self, from: &str, to: &str) -> Result<u32, String> {
        self.0
            .get(to)
            .copied()
            .ok_or_else(|| format!("'{from}' links to '{to}', which is not in the file"))
    }
}

impl FileNote {
    fn into_stored(self, paths: &NotePaths) -> Result<StoredNote, String> {
        let from = &self.path;
        let fields = self
            .fields
            .into_iter()
            .map(|(name, values)| {
                let values = values
                    .into_iter()
                    .map(|value| match value {
                        FileValue::Text(text) => Ok(StoredValue::Text(text)),
                        FileValue::Link(to) => paths.find(from, &to).map(StoredValue::Link),
                    })
                    .collect::<Result<_, String>>()?;
                Ok(StoredField { name, values })
            })
            .collect::<Result<_, String>>()?;
        let text_links = self
            .text_links
            .iter()
            .map(|to| paths.find(from, to))
            .collect::<Result<_, _>>()?;
        Ok(StoredNote {
            name: self.name,
            path: self.path,
            traits: self.traits,
            tags: self.tags,
            fields,
            text_links,
            text: self.text,
        })
    }
}
