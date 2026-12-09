use concerto_color::Color;
use concerto_ecs::resource::Resource;

use crate::{interaction::UIInteractionStyle, text::FontFamily};

/// Semantic colors and metrics for the Concerto editor's Nocturne UI.
#[derive(Resource, Clone)]
pub struct UITheme {
    /// The backdrop behind every panel.
    pub canvas: Color,
    /// The translucent fill of panels.
    pub surface: Color,
    /// The fill of controls and cards that sit on a panel.
    pub surface_raised: Color,
    /// The opaque fill of popups and menus.
    pub surface_overlay: Color,
    /// The fill of a row or control under the pointer.
    pub surface_hovered: Color,
    /// The fill of a disabled solid control.
    pub disabled: Color,
    /// The dim behind a modal dialog.
    pub scrim: Color,
    /// Body text.
    pub text: Color,
    /// Secondary text, hints and inactive marks.
    pub text_muted: Color,
    /// The outlines of controls.
    pub border: Color,
    /// Dividers, tree connector lines and ruler ticks; quieter than `border`.
    pub divider: Color,
    /// The faint outline of a dock card.
    pub border_card: Color,
    /// The mark of what is selected or primary.
    pub accent: Color,
    /// The accent under the pointer.
    pub accent_hovered: Color,
    /// The palette's second accent, for marks that must read as a different kind of thing.
    pub accent_secondary: Color,
    /// Text and glyphs on an `accent` fill.
    pub on_accent: Color,
    /// The mark of what is playing or running now, apart from the accent of what is selected.
    pub active: Color,
    /// The ring around the widget with keyboard focus.
    pub focus: Color,
    /// The mark of an error.
    pub error: Color,
    /// The mark of a warning.
    pub warning: Color,
    /// The fill behind selected text in a text field.
    pub text_selection: Color,
    /// A text field's caret.
    pub caret: Color,
    /// The smallest gap, in logical pixels.
    pub spacing_xs: f32,
    /// A small gap, in logical pixels.
    pub spacing_sm: f32,
    /// The usual gap, in logical pixels.
    pub spacing_md: f32,
    /// A large gap, in logical pixels.
    pub spacing_lg: f32,
    /// The height of a list or tree row, in logical pixels.
    pub row_height: f32,
    /// The height of a button or field, in logical pixels.
    pub control_height: f32,
    /// Gap between dock cards and the splitter's hit size, in logical pixels.
    pub dock_gap: f32,
    /// Horizontal padding inside a picker button, in logical pixels.
    pub picker_padding: f32,
    /// Gap between a picker button's label and its caret, in logical pixels.
    pub picker_gap: f32,
    /// Width of every node box on a graph canvas, in logical pixels.
    pub graph_node_width: f32,
    /// The small corner radius, in logical pixels.
    pub radius_sm: f32,
    /// The medium corner radius, in logical pixels.
    pub radius_md: f32,
    /// The large corner radius, in logical pixels.
    pub radius_lg: f32,
    /// The small font size, for secondary text, in logical pixels.
    pub font_size_sm: f32,
    /// The body font size, in logical pixels.
    pub font_size_md: f32,
    /// The large font size, for headings, in logical pixels.
    pub font_size_lg: f32,
    /// Space before a top-level tree item's caret, in logical pixels.
    pub tree_inset: f32,
    /// How much further right each nesting level starts, in logical pixels.
    pub tree_indent: f32,
    /// Width of the column that holds a tree item's caret, before its row content, in logical pixels.
    pub tree_caret_column: f32,
    /// The caret glyph a tree draws on a collapsed item that has children.
    pub tree_caret_collapsed: char,
    /// The caret glyph a tree draws on an expanded item that has children.
    pub tree_caret_expanded: char,
    /// The font family the tree's caret glyphs are drawn in.
    pub tree_caret_family: FontFamily,
    /// The font size the tree's caret glyphs are drawn at, in logical pixels.
    pub tree_caret_font_size: f32,
}

/// The colour scheme an interactive element follows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonVariant {
    /// A raised control: buttons, menu rows.
    Solid,
    /// No fill until hovered: list rows, icon controls.
    Ghost,
    /// A document tab: sits on the surface, raised when selected.
    Tab,
}

/// A chip's fill, outline and text colour.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChipColors {
    /// The colour behind the chip's text.
    pub fill: Color,
    /// The colour of the chip's border.
    pub border: Color,
    /// The text colour.
    pub text: Color,
}

impl UITheme {
    /// Leading for a given size.
    pub fn line_height(&self, font_size: f32) -> f32 {
        (font_size * 1.4).round()
    }

    /// The wash of accent behind a selected row.
    pub fn selection(&self) -> Color {
        let accent = self.accent.to_srgba();
        Color::srgba(accent.r, accent.g, accent.b, 0.2)
    }

    /// The variant's colours, raised to its selected fill when `selected`.
    ///
    /// It ignores per-element overrides, so use
    /// [`InteractionSpec::resolve`](crate::elements::InteractionSpec::resolve) for
    /// elements built with them.
    pub fn interaction(&self, variant: ButtonVariant, selected: bool) -> UIInteractionStyle {
        match variant {
            ButtonVariant::Solid => UIInteractionStyle {
                normal: if selected {
                    self.surface_hovered
                } else {
                    self.surface_raised
                },
                hovered: self.surface_hovered,
                pressed: self.accent,
                disabled: self.disabled,
            },
            ButtonVariant::Ghost => UIInteractionStyle {
                normal: if selected {
                    self.selection()
                } else {
                    Color::TRANSPARENT
                },
                hovered: self.surface_hovered,
                pressed: self.selection(),
                disabled: Color::TRANSPARENT,
            },
            ButtonVariant::Tab => UIInteractionStyle {
                normal: if selected {
                    self.surface_raised
                } else {
                    self.surface
                },
                hovered: self.surface_hovered,
                pressed: self.accent,
                disabled: self.surface,
            },
        }
    }

    /// A chip's colours, marked with the accent when `selected`.
    pub fn chip_colors(&self, selected: bool) -> ChipColors {
        if selected {
            ChipColors {
                fill: self.selection(),
                border: self.accent,
                text: self.text,
            }
        } else {
            ChipColors {
                fill: Color::TRANSPARENT,
                border: self.border,
                text: self.text_muted,
            }
        }
    }

    /// Nocturne: a quiet, compact dark interface.
    #[allow(clippy::approx_constant)]
    pub fn nocturne() -> Self {
        Self {
            canvas: Color::srgba(0.063, 0.071, 0.125, 1.0),
            surface: Color::srgba(0.078, 0.086, 0.133, 0.72),
            surface_raised: Color::srgba(0.137, 0.145, 0.196, 0.85),
            surface_overlay: Color::srgba(0.090, 0.102, 0.157, 1.0),
            surface_hovered: Color::srgba(0.212, 0.204, 0.318, 0.9),
            disabled: Color::srgba(0.09, 0.075, 0.11, 0.55),
            scrim: Color::srgba(0.0, 0.0, 0.0, 0.55),
            text: Color::srgba(0.914, 0.914, 0.929, 1.0),
            text_muted: Color::srgba(0.612, 0.627, 0.706, 1.0),
            border: Color::srgba(0.392, 0.408, 0.463, 1.0),
            divider: Color::srgba(0.247, 0.259, 0.302, 1.0),
            border_card: Color::srgba(0.247, 0.259, 0.302, 0.55),
            accent: Color::srgba(0.569, 0.518, 0.851, 1.0),
            accent_secondary: Color::srgba(0.588, 0.565, 0.788, 1.0),
            accent_hovered: Color::srgba(0.710, 0.671, 0.988, 1.0),
            on_accent: Color::srgba(0.063, 0.071, 0.125, 1.0),
            active: Color::srgba(0.435, 0.796, 0.682, 1.0),
            focus: Color::srgba(0.710, 0.671, 0.988, 1.0),
            error: Color::srgba(0.851, 0.404, 0.451, 1.0),
            warning: Color::srgba(0.878, 0.694, 0.400, 1.0),
            text_selection: Color::srgba(0.569, 0.518, 0.851, 0.4),
            caret: Color::srgba(0.914, 0.914, 0.929, 1.0),
            spacing_xs: 4.0,
            spacing_sm: 7.0,
            spacing_md: 10.0,
            spacing_lg: 18.0,
            row_height: 26.0,
            control_height: 28.0,
            dock_gap: 8.0,
            picker_padding: 8.0,
            picker_gap: 6.0,
            graph_node_width: 224.0,
            radius_sm: 4.0,
            radius_md: 8.0,
            radius_lg: 14.0,
            font_size_sm: 10.5,
            font_size_md: 12.5,
            font_size_lg: 14.0,
            tree_inset: 4.0,
            tree_indent: 10.0,
            tree_caret_column: 16.0,
            tree_caret_collapsed: '▸',
            tree_caret_expanded: '▾',
            tree_caret_family: FontFamily::SansSerif,
            tree_caret_font_size: 16.0,
        }
    }
}

impl Default for UITheme {
    fn default() -> Self {
        Self::nocturne()
    }
}
