# Worlds from Lorewright

[Lorewright](https://github.com/ABostrom/lorewright) is a desktop app for
writing a fictional world as linked Markdown notes: people, places, events,
each with typed fields. Its world can be exported to one file, imported as one
asset, and queried by the game.

```
the writer's vault  ──(lorewright export lore)──▶  assets/saltreach.lore
assets/saltreach.lore  ──(import)──▶  content/saltreach/lore.gasset
```

## Exporting

The format comes from `lore-file`, one of Lorewright's optional plugins. It
needs Lorewright 2.0.48 or newer. Get it once, then export from the vault's
folder:

```sh
lorewright package get lore-file
lorewright export lore --out ../my-game/assets --opt name=saltreach
```

`name` is the file's name, `world` without it. `--where '<query>'` and
`--view <name>` export only some of the notes.

**Mind the secrets.** The default, `--audience public`, leaves out what the
writer hides from readers: notes under `Story/` or with `publish: false`, and
secrets inside the others. `--audience gm` keeps it all, and it then ships in
the game's files, where a player can dig it out. `LoreDatabase::audience` says
which one a game has.

## Importing

The importer is an editor extension, so an editor has it only when its game asks
for it. Add it to the game's `Cargo.toml`, then run `cargo concerto editor <dir>
--update`:

```toml
[package.metadata.concerto.editor]
plugins = [{ package = "concerto-lorewright-editor", install = "concerto_lorewright_editor::install" }]
```

Import the `.lore` file with the editor's Import… or the MCP tool
`import_source`, as any source (see [asset-importing.md](asset-importing.md)).
After the world changes, export over the same file and import it again; the
asset keeps its id.

## Reading notes

`DefaultPlugins` registers `LorewrightPlugin`, so the asset loads like any
other:

```rust
use concerto::lorewright::{LoreDatabase, LoreQuery};

let lore = server.load::<LoreDatabase>(asset_id!("content/saltreach/lore.gasset"));
```

Once it has loaded, `AssetStore<LoreDatabase>` gives the `LoreDatabase`:

```rust
let city = lore.note("Harrowmouth")?;
city.value("size");                  // Some("city")
city.link("province")?.name();       // "Greyfen"
city.linked_from();                  // every note that links to the city
city.text();                         // its Markdown
```

| On a `LoreNote` | Gives |
|---|---|
| `name`, `path`, `text`, `traits`, `tags`, `has_trait` | the note itself |
| `value`, `values`, `number` | a field's first value, all of them, or the first as a number; a link gives its note's name |
| `link`, `links` | the notes a field links to |
| `text_links` | the notes its text links to |
| `linked_from` | the other notes that link to it |

Names, traits and fields ignore case. Two notes may share a name; tell them
apart by the end of their path, `lore.note("Old/Vel")`. Lorewright's notes have
no permanent id, so a note the writer renames is no longer found by its old
name, and `note` returns `None`.

## Queries

`lore.query(&query)` gives the notes a `LoreQuery` finds, by path. Build one in
Rust, or parse Lorewright's own query text, so that a query tried in its search
box or with `lorewright query` can be pasted in:

```rust
let towns = LoreQuery::has_trait("settlement").and(LoreQuery::at_least("size", "town"));
let same: LoreQuery = "Settlement && size >= town".parse()?;
```

A query looks at every note, or at those of a trait when one is among its
`&&` tests, so ask when something changes and not in every frame, and parse a
text once.

| Text | Built | Finds |
|---|---|---|
| `Settlement` | `has_trait` | notes with the trait |
| `settlement` | | notes with the trait, or with a value in a field of that name |
| `location.size` | `has_field` | notes where the field has a value |
| `province == Greyfen` | `equals` | notes where any value of the field is that |
| `province != Greyfen` | `not_equals` | notes where none is, those without the field included |
| `house == ""` | `equals` | notes without a value |
| `size < town`, `<=`, `>`, `>=` | `less_than`, `at_most`, `more_than`, `at_least` | values in the order the writer listed them for a trait's field, numbers as numbers, others by the alphabet |
| `name contains marrin` | `contains` | notes where a value has that in it |
| `status in [stub, draft]` | `one_of` | notes where a value is one of them |
| `&&`, `\|\|`, `!`, `and`, `or`, `not`, brackets | `and`, `or`, `negate` | combinations |

- `Settlement.size` asks for the trait and the field. `location.province` asks
  the note that `location` links to. A capital makes the first word a trait
  where it could be either.
- Every note also has `name`, `path`, `traits`, `tags`, `body`, `links` (in its
  text), `links_to` (in its text and fields), `links_in` (how many notes link to
  it) and `linked_from` (`linked_from == [[Harrowmouth]]` finds what Harrowmouth
  links to).
- `[[Old/Vel]]` as a value means that one note, and not another called Vel.
- `tags == place` also finds the tags inside it, such as `place/ruin`.
- A field every note may have, such as `status`, has no order but the alphabet,
  even when the writer listed its values. Lorewright does the same.

A text that makes no sense gives a `LoreQueryError` with the byte where the
trouble is. A misspelt trait or field is not an error; Lorewright points those
out when the query is tried there.

### Where the answers differ from Lorewright's

- Links to notes that are not in the export are plain names, and those in a
  note's text are gone, so `links`, `links_to`, `links_in` and `linked_from` can
  find less.
- `body` is the exported text, without comments and embedded notes.
- `address.city` finds nothing when `address` holds fields of its own and not a
  link.
- `Settlement.links_in > 3` keeps to settlements, and so do the other built-in
  link fields and `[[folder/links]]` after a trait. Lorewright forgets the
  trait there.
- `rivals.house != Marrin`, where no note in the world has a `house`, finds the
  notes with rivals, as any `!=` does. Lorewright finds none.
- `tags == ""` finds notes without tags. In Lorewright it finds none.
- A date in the world's own calendar, `212 Stormgate 15`, compares as text in
  both; the calendar itself is not exported.
