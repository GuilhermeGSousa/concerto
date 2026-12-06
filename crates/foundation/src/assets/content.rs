//! Framing for game-ready content assets.
//!
//! A file is `magic | u32 header_len | bincode(u32 format version,
//! ContentAssetHeader) | payload (verbatim) | derived blob | uncooked section`,
//! the blob and the section present only when the header describes them. The
//! header is read without touching the payload, so an asset registry can index
//! a whole content tree by scanning headers alone.
use std::path::Path;

use anyhow::Context;

use super::registry::{AssetEntry, AssetRegistry};
use super::{Asset, AssetId, UncookedData};

pub use concerto_asset_format::{
    asset_record, read_content_without_uncooked, sub_asset_file_stem, without_uncooked,
    AssetRecord, ContentAssetHeader, ContentAssetParts, ContentFile, CookedSection, DerivedSection,
    EmbeddedAsset, EmbeddedPayload, ImportProvenance, UncookedBytes, UncookedSection,
    UncookedSlice, CONTENT_ASSET_MAGIC, CONTENT_FORMAT_VERSION,
};

/// Decodes a content asset as `A`, checking its kind and version and fixing up an older version.
///
/// # Errors
///
/// Returns an error when `bytes` is not a well-formed content asset, holds
/// another kind, was written by a newer version of `A` or one older than it
/// reads, or does not decode or fix up.
pub fn decode_content_asset<A: Asset>(bytes: &[u8]) -> anyhow::Result<(ContentAssetHeader, A)> {
    let (header, payload) = ContentAssetHeader::read(bytes)?;
    let value = decode_content_payload::<A>(&header.kind, header.kind_version, payload)?;
    Ok((header, value))
}

struct StoredVersion {
    what: String,
    stored: u32,
    oldest: u32,
    current: u32,
}

impl StoredVersion {
    fn check(&self) -> anyhow::Result<()> {
        let Self {
            what,
            stored,
            oldest,
            current,
        } = self;
        if stored > current {
            anyhow::bail!("{what} is version {stored}, newer than this build's version {current}");
        }
        if stored < oldest {
            anyhow::bail!(
                "{what} is version {stored}, older than version {oldest}, the oldest this build reads; re-import its source, or re-create it if it was authored in the editor"
            );
        }
        Ok(())
    }
}

pub(crate) fn decode_content_payload<A: Asset>(
    kind: &str,
    version: u32,
    payload: &[u8],
) -> anyhow::Result<A> {
    if kind != A::name() {
        anyhow::bail!(
            "content asset holds a {kind} but a {} was requested",
            A::name()
        );
    }
    StoredVersion {
        what: format!("{} payload", A::name()),
        stored: version,
        oldest: A::OLDEST_VERSION,
        current: A::VERSION,
    }
    .check()?;
    let mut value: A = bincode::deserialize(payload)
        .with_context(|| format!("failed to deserialize {} payload", A::name()))?;
    if version < A::VERSION {
        value.fix_up(version).with_context(|| {
            format!(
                "failed to bring a version-{version} {} up to version {}",
                A::name(),
                A::VERSION
            )
        })?;
    }
    Ok(value)
}

/// Decodes an uncooked section of a record of type `kind` as `E`, checking the kind and the section's version and fixing up an older version.
///
/// # Errors
///
/// Returns an error when `kind` is not the kind of `E`'s asset, the section
/// was written by a newer version of `E` or one older than it reads, or it
/// does not decode or fix up.
pub fn decode_uncooked<E: UncookedData>(
    kind: &str,
    version: u32,
    bytes: &[u8],
) -> anyhow::Result<E> {
    let name = E::Asset::name();
    if kind != name {
        anyhow::bail!(
            "content asset holds the uncooked data of a {kind} but a {name}'s was requested"
        );
    }
    StoredVersion {
        what: format!("{name} uncooked data"),
        stored: version,
        oldest: E::OLDEST_VERSION,
        current: E::VERSION,
    }
    .check()?;
    let mut value: E = bincode::deserialize(bytes)
        .with_context(|| format!("failed to deserialize the uncooked data of a {name}"))?;
    if version < E::VERSION {
        value.fix_up(version).with_context(|| {
            format!(
                "failed to bring the version-{version} uncooked data of a {name} up to version {}",
                E::VERSION
            )
        })?;
    }
    Ok(value)
}

impl AssetEntry {
    /// The standalone record of this entry, read from `<project_root>/<address>`.
    ///
    /// # Errors
    ///
    /// Returns an error when the file cannot be read or is malformed, or does not
    /// hold the embedded asset this entry names.
    pub fn read_record(&self, project_root: &Path) -> anyhow::Result<Vec<u8>> {
        let path = project_root.join(&self.address);
        let file = std::fs::read(&path)
            .with_context(|| format!("failed to read content asset '{}'", path.display()))?;
        let name = self.embedded_in.as_ref().map(|held| held.name.as_str());
        asset_record(&file, name)
            .with_context(|| format!("malformed content asset '{}'", self.location()))
    }

    /// The standalone record of this entry without its uncooked section, which is not read from disk.
    ///
    /// # Errors
    ///
    /// Returns an error when the file cannot be read or is malformed, or does not
    /// hold the embedded asset this entry names.
    pub fn read_record_without_uncooked(&self, project_root: &Path) -> anyhow::Result<Vec<u8>> {
        let path = project_root.join(&self.address);
        let file = read_content_without_uncooked(&path)
            .with_context(|| format!("failed to read content asset '{}'", path.display()))?;
        let name = self.embedded_in.as_ref().map(|held| held.name.as_str());
        asset_record(&file, name)
            .with_context(|| format!("malformed content asset '{}'", self.location()))
    }

    /// The uncooked data of this entry, read alone from `<project_root>/<address>`.
    ///
    /// `None` when its record has none.
    ///
    /// # Errors
    ///
    /// Returns an error when the file cannot be read or is malformed, or the
    /// section does not decode as `E`.
    pub fn read_uncooked<E: UncookedData>(&self, project_root: &Path) -> anyhow::Result<Option<E>> {
        let path = project_root.join(&self.address);
        let name = self.embedded_in.as_ref().map(|held| held.name.as_str());
        let Some(section) = UncookedBytes::read(&path, name)? else {
            return Ok(None);
        };
        decode_uncooked::<E>(&section.kind, section.version, &section.bytes)
            .with_context(|| format!("malformed content asset '{}'", self.location()))
            .map(Some)
    }
}

struct SectionToWrite {
    version: u32,
    bytes: Vec<u8>,
}

impl SectionToWrite {
    fn of<E: UncookedData>(value: &E) -> anyhow::Result<Self> {
        Ok(Self {
            version: E::VERSION,
            bytes: bincode::serialize(value).context("failed to serialize uncooked data")?,
        })
    }

    fn kept(
        path: &Path,
        existing: Option<&ContentAssetHeader>,
        kind: &str,
    ) -> anyhow::Result<Option<Self>> {
        let holds = existing.is_some_and(|header| header.kind == kind && header.uncooked.is_some());
        if !holds {
            return Ok(None);
        }
        Ok(UncookedBytes::read(path, None)?.map(|section| Self {
            version: section.version,
            bytes: section.bytes,
        }))
    }
}

fn written(
    header: &ContentAssetHeader,
    payload: &[u8],
    section: Option<&SectionToWrite>,
) -> anyhow::Result<Vec<u8>> {
    match section {
        Some(section) => header.write_with_uncooked(payload, section.version, &section.bytes),
        None => header.write(payload),
    }
}

/// Writes `value` as a content asset at `project_root/address`, records it in `registry`, and returns its id.
///
/// When a file is already there, its id is reused and, if it holds the same
/// kind, its uncooked section is kept.
///
/// # Errors
///
/// Returns an error when the existing file cannot be read, belongs to an
/// import that embeds other assets, or the new file cannot be serialized or
/// written.
pub fn save_content_asset_into<A: Asset>(
    value: &A,
    project_root: &Path,
    address: &str,
    registry: &mut AssetRegistry,
) -> anyhow::Result<AssetId> {
    save_into(value, None, project_root, address, registry)
}

/// Writes `value` as [`save_content_asset_into`] does, with `uncooked` as the file's uncooked section.
///
/// # Errors
///
/// Fails as [`save_content_asset_into`] does, and when `uncooked` does not
/// serialize.
pub fn save_content_asset_with_uncooked<E: UncookedData>(
    value: &E::Asset,
    uncooked: &E,
    project_root: &Path,
    address: &str,
    registry: &mut AssetRegistry,
) -> anyhow::Result<AssetId> {
    let section = SectionToWrite::of(uncooked)?;
    save_into(value, Some(section), project_root, address, registry)
}

fn save_into<A: Asset>(
    value: &A,
    section: Option<SectionToWrite>,
    project_root: &Path,
    address: &str,
    registry: &mut AssetRegistry,
) -> anyhow::Result<AssetId> {
    let path = project_root.join(address);
    let existing = match path.exists() {
        true => {
            let existing = ContentAssetHeader::read_file(&path)?;
            refuse_a_host(&existing, address)?;
            Some(existing)
        }
        false => None,
    };
    let asset_id = existing
        .as_ref()
        .map_or_else(AssetId::new, |existing| existing.asset_id);
    let section = match section {
        Some(section) => Some(section),
        None => SectionToWrite::kept(&path, existing.as_ref(), A::name())?,
    };
    let header = ContentAssetHeader {
        asset_id,
        references: value.referenced_sub_assets(),
        kind: A::name().to_string(),
        kind_version: A::VERSION,
        provenance: None,
        uncooked: None,
        derived: None,
        embedded: Vec::new(),
    };
    let kind = header.kind.clone();
    let payload = bincode::serialize(value).context("failed to serialize content asset payload")?;
    let bytes = written(&header, &payload, section.as_ref())?;

    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("failed to create '{}'", parent.display()))?;
    }
    std::fs::write(&path, bytes)
        .with_context(|| format!("failed to write content asset '{}'", path.display()))?;

    registry.insert(AssetEntry {
        embedded_in: None,
        id: asset_id,
        address: address.to_owned(),
        kind,
        provenance: None,
    });
    Ok(asset_id)
}

/// Writes `value` over the content asset at `address` and upserts its registry entry.
///
/// The file keeps its id, its import provenance and its uncooked section.
///
/// # Errors
///
/// Returns an error when no content asset is at `address`, it holds another
/// kind, it belongs to an import that embeds other assets, or the new file
/// cannot be serialized or written.
pub fn resave_content_asset<A: Asset>(
    value: &A,
    project_root: &Path,
    address: &str,
    registry: &mut AssetRegistry,
) -> anyhow::Result<AssetId> {
    let path = project_root.join(address);
    let existing = ContentAssetHeader::read_file(&path)
        .with_context(|| format!("no content asset to resave at '{address}'"))?;
    refuse_a_host(&existing, address)?;
    if existing.kind != A::name() {
        anyhow::bail!(
            "'{address}' holds a {} but a {} was resaved",
            existing.kind,
            A::name()
        );
    }
    let section = SectionToWrite::kept(&path, Some(&existing), A::name())?;
    let header = ContentAssetHeader {
        asset_id: existing.asset_id,
        references: value.referenced_sub_assets(),
        kind: A::name().to_string(),
        kind_version: A::VERSION,
        provenance: existing.provenance,
        uncooked: None,
        derived: None,
        embedded: Vec::new(),
    };
    let payload = bincode::serialize(value).context("failed to serialize content asset payload")?;
    let bytes = written(&header, &payload, section.as_ref())?;
    std::fs::write(&path, bytes)
        .with_context(|| format!("failed to write content asset '{}'", path.display()))?;

    registry.insert(AssetEntry {
        embedded_in: None,
        id: header.asset_id,
        address: address.to_owned(),
        kind: header.kind,
        provenance: header.provenance,
    });
    Ok(header.asset_id)
}

fn refuse_a_host(existing: &ContentAssetHeader, address: &str) -> anyhow::Result<()> {
    if existing.embedded.is_empty() {
        return Ok(());
    }
    anyhow::bail!(
        "'{address}' belongs to an import: its file holds {} embedded assets, is written whole by the import and is read-only; set `file = true` for an output in the source's `.import.toml` and import again to make that output a file of its own",
        existing.embedded.len()
    )
}
