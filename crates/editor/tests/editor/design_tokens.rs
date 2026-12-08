//! The published design tokens are generated from the theme and the editor's sizes, and stay equal to them.
use std::path::PathBuf;

use concerto_color::Color;
use concerto_debug_gizmos::component::{BONE_COLOR, BOUNDS_COLOR, CAMERA_COLOR, LIGHT_COLOR};
use concerto_editor::dock::EditorLayout;
use concerto_editor::fonts::{
    BRAND, ICON_COLUMN, ICON_SIZE, INTER, MEDIUM, PHOSPHOR, SEMIBOLD, glyph,
};
use concerto_editor::metrics::EditorMetrics;
use concerto_editor::tools::camera::GRID_LINES;
use concerto_editor::tools::gizmo::{Axis, HIGHLIGHT};
use concerto_ui::text::FontFamily;
use concerto_ui::theme::UITheme;
use serde::Serialize;

const BLESS: &str = "CONCERTO_BLESS_TOKENS";
const REGULAR: u16 = 400;

#[derive(Serialize)]
struct DesignTokens {
    name: &'static str,
    version: u32,
    meta: Meta,
    color: ColorSection,
    #[serde(rename = "type")]
    typography: TypeSection,
    spacing: TokenList,
    radius: TokenList,
    layout: LayoutSection,
}

#[derive(Serialize)]
struct Meta {
    source: &'static str,
    repo: &'static str,
    package: &'static str,
    paths: Paths,
    components: Components,
}

#[derive(Serialize)]
struct Paths {
    tokens: Vec<&'static str>,
    fonts: Vec<&'static str>,
    assets: Vec<&'static str>,
    docs: Vec<&'static str>,
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct Components {
    panel: &'static str,
    button: &'static str,
    play_button: &'static str,
    chip: &'static str,
    checkbox: &'static str,
    slider: &'static str,
    text_field: &'static str,
    tree: &'static str,
    tab: &'static str,
    popup: &'static str,
    splitter: &'static str,
    timeline: &'static str,
    graph_canvas: &'static str,
    color_picker: &'static str,
    asset_picker: &'static str,
    entity_picker: &'static str,
}

#[derive(Serialize)]
struct ColorSection {
    themes: Vec<ThemeName>,
    tokens: Vec<Token>,
}

#[derive(Serialize)]
struct ThemeName {
    id: &'static str,
    name: &'static str,
}

#[derive(Serialize)]
struct Token {
    name: &'static str,
    value: String,
    usage: String,
}

#[derive(Serialize, Default)]
struct TokenList {
    tokens: Vec<Token>,
}

impl TokenList {
    fn add(&mut self, name: &'static str, value: String) -> &mut Self {
        self.tokens.push(Token {
            name,
            value,
            usage: usage(name),
        });
        self
    }

    fn px(&mut self, name: &'static str, value: f32) -> &mut Self {
        self.add(name, px(value))
    }

    fn color(&mut self, name: &'static str, color: Color) -> &mut Self {
        self.add(name, hex(color))
    }

    fn aliased(&mut self, name: &'static str, color: Color, of: &'static str) -> &mut Self {
        let value = hex(color);
        let same = self
            .tokens
            .iter()
            .any(|token| token.name == of && token.value == value);
        self.add(name, if same { format!("{{{of}}}") } else { value })
    }

    fn spacing(theme: &UITheme, metrics: &EditorMetrics) -> Self {
        let mut list = Self::default();
        list.px("space-xs", theme.spacing_xs)
            .px("space-sm", theme.spacing_sm)
            .px("space-md", theme.spacing_md)
            .px("space-lg", theme.spacing_lg)
            .px("dock-gap", theme.dock_gap)
            .px("tab-height", metrics.tab_height)
            .px("pill-height", metrics.pill_height)
            .px("picker-padding", theme.picker_padding)
            .px("picker-gap", theme.picker_gap)
            .px("picker-menu-width", metrics.picker_menu_width)
            .px("graph-node-width", metrics.graph_node_width)
            .px("row-height", theme.row_height)
            .px("control-height", theme.control_height)
            .px("tree-indent", theme.tree_indent)
            .px("tree-caret-column", theme.tree_caret_column)
            .px("icon-column", ICON_COLUMN);
        list
    }

    fn radius(theme: &UITheme) -> Self {
        let mut list = Self::default();
        list.px("radius-sm", theme.radius_sm)
            .px("radius-md", theme.radius_md)
            .px("radius-lg", theme.radius_lg);
        list
    }
}

#[derive(Serialize)]
struct LayoutSection {
    note: &'static str,
    tokens: Vec<Token>,
}

#[derive(Serialize)]
struct TypeSection {
    fonts: Vec<Font>,
    families: Families,
    groups: Vec<StyleGroup>,
}

#[derive(Serialize)]
struct Font {
    family: &'static str,
    file: &'static str,
    weight: String,
    style: &'static str,
}

impl Font {
    fn new(family: &'static str, file: &'static str, weight: u16) -> Self {
        Self {
            family,
            file,
            weight: weight.to_string(),
            style: "normal",
        }
    }
}

#[derive(Serialize)]
struct Families {
    sans: String,
    icon: String,
    mark: String,
    mono: &'static str,
}

#[derive(Serialize)]
struct StyleGroup {
    name: &'static str,
    family: &'static str,
    styles: Vec<Style>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Style {
    name: &'static str,
    font_size: String,
    line_height: String,
    font_weight: u16,
    #[serde(skip_serializing_if = "Option::is_none")]
    family: Option<&'static str>,
    sample: String,
    usage: String,
}

impl Style {
    fn new(
        theme: &UITheme,
        name: &'static str,
        font_size: f32,
        font_weight: u16,
        sample: impl Into<String>,
    ) -> Self {
        Self {
            name,
            font_size: px(font_size),
            line_height: px(theme.line_height(font_size)),
            font_weight,
            family: None,
            sample: sample.into(),
            usage: usage(name),
        }
    }

    fn with_family(mut self, family: &'static str) -> Self {
        self.family = Some(family);
        self
    }
}

fn px(value: f32) -> String {
    format!("{value}px")
}

fn hex(color: Color) -> String {
    let hex = color.to_srgba().to_hex().to_lowercase();
    match hex.strip_suffix("ff") {
        Some(opaque) if hex.len() == 9 => opaque.to_string(),
        _ => hex,
    }
}

fn family_key(family: &FontFamily) -> &'static str {
    match family {
        FontFamily::SansSerif => "sans",
        FontFamily::Monospace => "mono",
        FontFamily::Name(name) if name == PHOSPHOR => "icon",
        FontFamily::Name(name) if name == BRAND => "mark",
        _ => panic!("the tree caret's family has no entry in type.families"),
    }
}

fn usage(name: &str) -> String {
    match name {
        "canvas" => "The opaque backdrop behind every panel; the fill of text fields.".into(),
        "surface" => "Translucent fill of docked panels (cards) and of unselected tabs. Over canvas it reads as #131521.".into(),
        "surface-raised" => "Controls and cards that sit on a panel: buttons, checkboxes, sliders, the selected tab.".into(),
        "surface-overlay" => "Opaque fill of popups, dropdowns and context menus.".into(),
        "surface-hovered" => "Fill of any row, tab or control under the pointer; also a selected Solid button.".into(),
        "text" => "Body text and labels on canvas, surface, surface-raised and surface-hovered (10.16:1 at worst, on surface-hovered).".into(),
        "text-muted" => "Panel titles, hints, inactive marks and tree carets on canvas, surface and surface-raised (6.0:1 at worst). On surface-hovered it reaches 4.75:1.".into(),
        "border" => "Outlines of buttons, fields, chips and popups; 3.35:1 on canvas.".into(),
        "on-accent" => "Text and glyphs on an accent fill: the Play pill's ink, a ticked checkbox's label; 5.8:1 on accent.".into(),
        "divider" => "Dividers, tree connector lines and ruler ticks; quieter than border.".into(),
        "border-card" => "The faint 1px outline of a dock card (divider at 55%) so it reads on the canvas.".into(),
        "accent" => "The mark of what is selected or primary: the Play pill, a ticked checkbox, a slider's fill, a selected chip's outline, a hovered splitter line. Put on-accent on it, not text (text on accent is 2.7:1).".into(),
        "accent-hovered" => "The accent under the pointer.".into(),
        "accent-secondary" => "A second accent for marks that must read as a different kind of thing; the pressed Play pill.".into(),
        "active" => "What is running now, kept apart from the accent of what is selected: the active state's mark on the graph canvas.".into(),
        "focus" => "The ring around the widget with keyboard focus; 9.0:1 on canvas.".into(),
        "error" => "Errors and the Stop state of the Play button: ink and outline, with a 14% wash of itself behind. 5.4:1 on canvas. Pair with the warning glyph, never colour alone.".into(),
        "warning" => "Warnings in Chatter and the inspector; 9.4:1 on canvas. Pair with the warning glyph.".into(),
        "selection" => "The wash of accent (20%) behind a selected list or tree row and a selected chip.".into(),
        "text-selection" => "Fill behind selected text in a text field (accent at 40%).".into(),
        "caret" => "A text field's caret.".into(),
        "disabled" => "Fill of a disabled Solid button.".into(),
        "scrim" => "The black wash (55%) behind a modal dialog: the import dialog, the unsaved-changes guard.".into(),
        "gizmo-x" => "Transform gizmo X axis, in the viewport.".into(),
        "gizmo-y" => "Transform gizmo Y axis, in the viewport.".into(),
        "gizmo-z" => "Transform gizmo Z axis, in the viewport.".into(),
        "gizmo-highlight" => "The gizmo handle under the pointer or being dragged.".into(),
        "gizmo-grid" => "Editor camera grid lines on the ground plane.".into(),
        "gizmo-bounds" => "Component gizmo for bounds: the accent, so a picked object's box reads as selection.".into(),
        "gizmo-light" => "Component gizmo for lights.".into(),
        "gizmo-camera" => "Component gizmo for cameras.".into(),
        "gizmo-bone" => "Component gizmo for skeleton bones.".into(),
        "heading" => "font_size_lg: headings in a panel or dialog, in medium weight.".into(),
        "body" => "font_size_md: every label, field, button and row. The default.".into(),
        "body-medium" => "MEDIUM at body size: the \"Concerto\" name beside the mark in the top bar.".into(),
        "body-semibold" => "SEMIBOLD: the few labels that sit above medium.".into(),
        "small" => "font_size_sm: secondary text, chips, status line, stats.".into(),
        "panel-title" => "A docked panel's title: the panel name in UPPERCASE, small, medium weight, in text-muted, in a 16px-tall row.".into(),
        "icon" => format!("ICON_SIZE: every Phosphor glyph, in a {ICON_COLUMN}px column (ICON_COLUMN)."),
        "tree-caret" => "Tree carets: ▸ collapsed, ▾ expanded, in text-muted.".into(),
        "readout" => "FontFamily::Monospace at body size: the timeline's time readout. The editor registers no monospace face: it is the system's, and DejaVu Sans Mono on the web.".into(),
        "badge" => "Monospace at small size: a graph node's badge (a live weight, \"initial\"), in text-muted.".into(),
        "space-xs" => "spacing_xs: vertical padding of fields and checkboxes; tree inset.".into(),
        "space-sm" => "spacing_sm: the gap in every row and column; horizontal padding of fields, chips, checkboxes.".into(),
        "space-md" => "spacing_md: padding inside a titled panel; horizontal padding of a button.".into(),
        "space-lg" => "spacing_lg: space between sections of a panel or dialog.".into(),
        "dock-gap" => "The gap between dock cards and from the window's left and right edges; also a splitter's hit area.".into(),
        "tab-height" => "Height of a document tab and of the strip that holds them.".into(),
        "pill-height" => "Height of a pill button: a scene tab's Play, Pause and Step.".into(),
        "picker-padding" => "Horizontal padding inside a picker button.".into(),
        "picker-gap" => "Gap between a picker button's label and its caret.".into(),
        "picker-menu-width" => "Width of every picker menu.".into(),
        "graph-node-width" => "Width of every node box on a graph canvas.".into(),
        "row-height" => "Height of a list or tree row.".into(),
        "control-height" => "Height of a button, field, checkbox or slider.".into(),
        "tree-indent" => "How much further right each tree nesting level starts.".into(),
        "tree-caret-column" => "Width of the column holding a tree item's caret.".into(),
        "icon-column" => format!("Width of the column a row's {ICON_SIZE}px icon sits in."),
        "radius-sm" => "Rows, ghost pressables, buttons, chips.".into(),
        "radius-md" => "Cards inside a panel, text fields, popups and menus.".into(),
        "radius-lg" => "Docked panels (dock cards) and the viewport picture.".into(),
        "panel-left" => format!("The Left region (hierarchy) at start; at least {}px.", EditorLayout::LEFT_MIN),
        "panel-right" => format!("The Right region (inspector) at start; at least {}px.", EditorLayout::RIGHT_MIN),
        "panel-bottom" => format!("The Bottom strip (Asset Browser) at start; {}px or more.", EditorLayout::BOTTOM_MIN),
        "panel-browser" => format!("The Asset Browser's width beside a bottom host; at least {}px.", EditorLayout::BROWSER_MIN),
        "centre-min-width" => "The Centre (viewport) is never narrower than this.".into(),
        "centre-min-height" => "The Centre (viewport) is never shorter than this.".into(),
        _ => panic!("token `{name}` has no usage: add a row for it to `usage` in design_tokens.rs"),
    }
}

impl Meta {
    fn new() -> Self {
        Self {
            source: "github",
            repo: "GuilhermeGSousa/concerto",
            package: "crates/ui, crates/editor",
            paths: Paths {
                tokens: vec![
                    "crates/ui/src/theme.rs",
                    "crates/editor/src/fonts.rs",
                    "crates/editor/src/dock.rs",
                    "crates/editor/src/tools/gizmo.rs",
                    "crates/editor/src/tools/camera.rs",
                    "crates/debug-gizmos/src/component.rs",
                    "crates/editor/src/timeline.rs",
                    "crates/editor/src/graph_canvas.rs",
                    "crates/editor/src/metrics.rs",
                ],
                fonts: vec![
                    "crates/editor/fonts/Inter",
                    "crates/editor/fonts/Phosphor",
                    "crates/editor/fonts/Concerto",
                ],
                assets: vec![
                    "crates/editor/fonts/Concerto/ConcertoMark.ttf",
                    "crates/editor/fonts/Phosphor/Phosphor.ttf",
                ],
                docs: vec!["crates/editor/README.md"],
            },
            components: Components {
                panel: "crates/ui/src/elements/surface.rs",
                button: "crates/ui/src/elements/button.rs",
                play_button: "crates/editor/src/tabs.rs",
                chip: "crates/ui/src/elements/chip.rs",
                checkbox: "crates/ui/src/elements/controls.rs",
                slider: "crates/ui/src/elements/controls.rs",
                text_field: "crates/ui/src/elements/field.rs",
                tree: "crates/ui/src/elements/list.rs",
                tab: "crates/ui/src/theme.rs",
                popup: "crates/ui/src/elements/popup.rs",
                splitter: "crates/ui/src/elements/controls.rs",
                timeline: "crates/editor/src/timeline.rs",
                graph_canvas: "crates/editor/src/graph_canvas.rs",
                color_picker: "crates/ui/src/color_picker.rs",
                asset_picker: "crates/editor/src/asset_picker/mod.rs",
                entity_picker: "crates/editor/src/entity_picker.rs",
            },
        }
    }
}

impl ColorSection {
    fn new(theme: &UITheme) -> Self {
        let mut list = TokenList::default();
        list.color("canvas", theme.canvas)
            .color("surface", theme.surface)
            .color("surface-raised", theme.surface_raised)
            .color("surface-overlay", theme.surface_overlay)
            .color("surface-hovered", theme.surface_hovered)
            .color("text", theme.text)
            .color("text-muted", theme.text_muted)
            .color("border", theme.border)
            .color("on-accent", theme.on_accent)
            .color("divider", theme.divider)
            .color("border-card", theme.border_card)
            .color("accent", theme.accent)
            .color("accent-hovered", theme.accent_hovered)
            .color("accent-secondary", theme.accent_secondary)
            .color("active", theme.active)
            .aliased("focus", theme.focus, "accent-hovered")
            .color("error", theme.error)
            .color("warning", theme.warning)
            .color("selection", theme.selection())
            .color("text-selection", theme.text_selection)
            .aliased("caret", theme.caret, "text")
            .color("disabled", theme.disabled)
            .color("scrim", theme.scrim)
            .color("gizmo-x", Axis::X.color())
            .color("gizmo-y", Axis::Y.color())
            .color("gizmo-z", Axis::Z.color())
            .color("gizmo-highlight", HIGHLIGHT)
            .color("gizmo-grid", GRID_LINES)
            .aliased("gizmo-bounds", BOUNDS_COLOR, "accent")
            .color("gizmo-light", LIGHT_COLOR)
            .color("gizmo-camera", CAMERA_COLOR)
            .color("gizmo-bone", BONE_COLOR);
        Self {
            themes: vec![ThemeName {
                id: "nocturne",
                name: "Nocturne",
            }],
            tokens: list.tokens,
        }
    }
}

impl TypeSection {
    fn new(theme: &UITheme) -> Self {
        let sm = theme.font_size_sm;
        let md = theme.font_size_md;
        let lg = theme.font_size_lg;
        let icons: Vec<String> = [
            glyph::CUBE,
            glyph::CAMERA,
            glyph::LIGHTBULB,
            glyph::STACK,
            glyph::PLAY,
        ]
        .iter()
        .map(char::to_string)
        .collect();
        Self {
            fonts: vec![
                Font::new(INTER, "fonts/Inter-Regular.ttf", REGULAR),
                Font::new(INTER, "fonts/Inter-Medium.ttf", MEDIUM),
                Font::new(INTER, "fonts/Inter-SemiBold.ttf", SEMIBOLD),
                Font::new(PHOSPHOR, "fonts/Phosphor.ttf", REGULAR),
                Font::new(BRAND, "fonts/ConcertoMark.ttf", REGULAR),
            ],
            families: Families {
                sans: format!("\"{INTER}\", system-ui, sans-serif"),
                icon: format!("\"{PHOSPHOR}\""),
                mark: format!("\"{BRAND}\""),
                mono: "ui-monospace, \"DejaVu Sans Mono\", monospace",
            },
            groups: vec![
                StyleGroup {
                    name: "Text",
                    family: "sans",
                    styles: vec![
                        Style::new(theme, "heading", lg, MEDIUM, "Animation Graph"),
                        Style::new(theme, "body", md, REGULAR, "Transform · Translation · 0.00"),
                        Style::new(theme, "body-medium", md, MEDIUM, "Concerto"),
                        Style::new(theme, "body-semibold", md, SEMIBOLD, "Play"),
                        Style::new(theme, "small", sm, REGULAR, "3 warnings · 60 fps"),
                        Style::new(theme, "panel-title", sm, MEDIUM, "HIERARCHY"),
                    ],
                },
                StyleGroup {
                    name: "Glyphs",
                    family: "icon",
                    styles: vec![
                        Style::new(theme, "icon", ICON_SIZE, REGULAR, icons.join(" ")),
                        Style::new(
                            theme,
                            "tree-caret",
                            theme.tree_caret_font_size,
                            REGULAR,
                            format!(
                                "{} {}",
                                theme.tree_caret_collapsed, theme.tree_caret_expanded
                            ),
                        )
                        .with_family(family_key(&theme.tree_caret_family)),
                    ],
                },
                StyleGroup {
                    name: "Readouts",
                    family: "mono",
                    styles: vec![
                        Style::new(theme, "readout", md, REGULAR, "1.25 s · f37 / 72"),
                        Style::new(theme, "badge", sm, REGULAR, "0.75"),
                    ],
                },
            ],
        }
    }
}

impl LayoutSection {
    fn new() -> Self {
        let layout = EditorLayout::default();
        let mut list = TokenList::default();
        list.px("panel-left", layout.left)
            .px("panel-right", layout.right)
            .px("panel-bottom", layout.bottom)
            .px("panel-browser", layout.browser)
            .px("centre-min-width", EditorLayout::CENTRE_MIN_WIDTH)
            .px("centre-min-height", EditorLayout::CENTRE_MIN_HEIGHT);
        Self {
            note: "EditorLayout defaults, in logical pixels; ResizePanel and the set_panel_size MCP tool change them.",
            tokens: list.tokens,
        }
    }
}

fn generated() -> String {
    let theme = UITheme::nocturne();
    let tokens = DesignTokens {
        name: "Concerto Editor",
        version: 1,
        meta: Meta::new(),
        color: ColorSection::new(&theme),
        typography: TypeSection::new(&theme),
        spacing: TokenList::spacing(&theme, &EditorMetrics::nocturne()),
        radius: TokenList::radius(&theme),
        layout: LayoutSection::new(),
    };
    let mut json = serde_json::to_string_pretty(&tokens).expect("the tokens serialise");
    json.push('\n');
    json
}

#[test]
fn the_published_design_tokens_equal_the_theme_and_the_editor_sizes() {
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../docs/design-system/tokens.json");
    let json = generated();
    if std::env::var_os(BLESS).is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, json).unwrap();
        return;
    }
    let committed = std::fs::read_to_string(&path).unwrap_or_default();
    if committed == json {
        return;
    }
    let line = json
        .lines()
        .zip(committed.lines().chain(std::iter::repeat("")))
        .position(|(generated, committed)| generated != committed)
        .unwrap_or(json.lines().count());
    panic!(
        "{} differs from the code at line {}:\n  code: {}\n  file: {}\nrun with {BLESS}=1 to write it",
        path.display(),
        line + 1,
        json.lines().nth(line).unwrap_or(""),
        committed.lines().nth(line).unwrap_or(""),
    );
}
