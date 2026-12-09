# Design system

`tokens.json` holds the editor's design tokens: the Nocturne theme's colours,
spacing, radii and type, the editor's own sizes, the gizmo colours and the
dock's layout. It is the `tokens.json` of the Concerto Editor design system
artifact, in that file's shape.

The file is generated. The golden test
`crates/editor/tests/editor/design_tokens.rs` builds it from the code
(`UITheme::nocturne()`, `EditorMetrics`, `EditorLayout`, `fonts`, the gizmo
colours) and fails when the committed file differs, naming the first differing
line. Each token's `usage` sentence sits in one table in that test, and a token
without one fails it. Do not edit the file by hand. After a change to any of
those values, regenerate it and commit it with the change:

```sh
CONCERTO_BLESS_TOKENS=1 cargo test -p concerto-editor --test editor design_tokens
```

Publishing is by hand; CI never publishes. Read the artifact's live
`tokens.json` and `design-system.json` first, so edits made on the page are not
lost. Then publish `tokens.json`, and after it `design-system.json` with
`lastChange.via` naming the commit (`GitHub · GuilhermeGSousa/concerto@<sha>`).
