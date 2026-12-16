use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::theme::Theme;

/// Lets the icon follow the button's hover color, since an SVG doesn't inherit
/// its parent's text color.
const GROUP: &str = "ui-button";

const ICON_SIZE: Pixels = px(14.);

type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum ButtonVariant {
    #[default]
    Default,
    Destructive,
    Secondary,
    Outline,
    Ghost,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum ButtonSize {
    #[default]
    Default,
    Sm,
    Lg,
    Icon,
    IconSm,
    IconLg,
}

#[derive(Clone, Copy)]
struct Look {
    bg: Hsla,
    fg: Hsla,
    border: Option<Hsla>,
}

impl ButtonVariant {
    fn looks(self, theme: &Theme) -> (Look, Look) {
        let look = |bg, fg, border| Look { bg, fg, border };
        let clear = transparent_black();

        match self {
            Self::Default => (
                look(theme.fg, theme.fg_inverse, None),
                look(theme.fg.opacity(0.88), theme.fg_inverse, None),
            ),
            Self::Destructive => (
                look(
                    theme.danger.opacity(0.12),
                    theme.danger,
                    Some(theme.danger.opacity(0.35)),
                ),
                look(
                    theme.danger.opacity(0.2),
                    theme.danger,
                    Some(theme.danger.opacity(0.55)),
                ),
            ),
            Self::Secondary => (
                look(theme.surface_2, theme.fg, Some(theme.line_strong)),
                look(theme.surface_3, theme.fg, Some(theme.line_strong)),
            ),
            Self::Outline => (
                look(clear, theme.fg_muted, Some(theme.line)),
                look(theme.surface_2, theme.fg, Some(theme.line_strong)),
            ),
            Self::Ghost => (
                look(clear, theme.fg_muted, None),
                look(theme.surface_3, theme.fg, None),
            ),
        }
    }
}

impl ButtonSize {
    fn metrics(self) -> (Pixels, Option<Pixels>, Pixels, Pixels) {
        match self {
            Self::Default => (px(28.), Some(px(10.)), px(6.), px(6.)),
            Self::Sm => (px(24.), Some(px(8.)), px(4.), px(5.)),
            Self::Lg => (px(32.), Some(px(12.)), px(6.), px(6.)),
            Self::Icon => (px(28.), None, px(0.), px(6.)),
            Self::IconSm => (px(24.), None, px(0.), px(5.)),
            Self::IconLg => (px(32.), None, px(0.), px(6.)),
        }
    }
}

#[derive(IntoElement)]
pub struct Button {
    id: ElementId,
    variant: ButtonVariant,
    size: ButtonSize,
    icon: Option<SharedString>,
    label: Option<SharedString>,
    disabled: bool,
    on_click: Option<ClickHandler>,
}

impl Button {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            variant: ButtonVariant::default(),
            size: ButtonSize::default(),
            icon: None,
            label: None,
            disabled: false,
            on_click: None,
        }
    }

    pub fn variant(mut self, variant: ButtonVariant) -> Self {
        self.variant = variant;
        self
    }

    pub fn size(mut self, size: ButtonSize) -> Self {
        self.size = size;
        self
    }

    pub fn icon(mut self, path: impl Into<SharedString>) -> Self {
        self.icon = Some(path.into());
        self
    }

    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Box::new(handler));
        self
    }
}

impl RenderOnce for Button {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self {
            id,
            variant,
            size,
            icon,
            label,
            disabled,
            on_click,
        } = self;

        let theme = Theme::for_appearance(window.appearance());
        let (rest, hover) = variant.looks(&theme);
        let (height, padding_x, gap, radius) = size.metrics();

        let (text_size, line_height) = match size {
            ButtonSize::Sm => (px(11.), px(16.)),
            _ => (px(14.), px(20.)),
        };

        let raised = match variant {
            ButtonVariant::Secondary => raised_shadow(&theme),
            _ => Vec::new(),
        };

        let focused = [raised.clone(), focus_ring(&theme)].concat();

        let focus_handle = window
            .use_keyed_state(id.clone(), cx, |_, cx| cx.focus_handle())
            .read(cx)
            .clone();

        div()
            .id(id)
            .group(GROUP)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .gap(gap)
            .h(height)
            .map(|this| match padding_x {
                Some(padding_x) => this.px(padding_x),
                None => this.w(height),
            })
            .rounded(radius)
            .when_some(rest.border, |this, color| {
                this.border_1().border_color(color)
            })
            .bg(rest.bg)
            .shadow(raised)
            .text_color(rest.fg)
            .text_size(text_size)
            .line_height(line_height)
            .font_weight(FontWeight::MEDIUM)
            .whitespace_nowrap()
            .map(|this| {
                if disabled {
                    return this.opacity(0.5).cursor_not_allowed();
                }

                this.cursor_pointer()
                    .track_focus(&focus_handle)
                    .tab_index(0)
                    .focus_visible(|style| style.shadow(focused))
                    .hover(move |style| {
                        let style = style.bg(hover.bg).text_color(hover.fg);

                        match hover.border {
                            Some(color) => style.border_color(color),
                            None => style,
                        }
                    })
                    .when_some(on_click, |this, on_click| {
                        this.on_click(move |event, window, cx| on_click(event, window, cx))
                    })
            })
            .when_some(icon, |this, path| {
                this.child(
                    svg()
                        .path(path)
                        .flex_none()
                        .size(ICON_SIZE)
                        .text_color(rest.fg)
                        .when(!disabled, |svg| {
                            svg.group_hover(GROUP, move |style| style.text_color(hover.fg))
                        }),
                )
            })
            .when_some(label, |this, label| this.child(label))
    }
}

fn raised_shadow(theme: &Theme) -> Vec<BoxShadow> {
    vec![
        BoxShadow {
            color: theme.raised_highlight,
            offset: point(px(0.), px(1.)),
            blur_radius: px(0.),
            spread_radius: px(0.),
            inset: true,
        },
        BoxShadow {
            color: theme.raised_shadow,
            offset: point(px(0.), px(1.)),
            blur_radius: px(2.),
            spread_radius: px(0.),
            inset: false,
        },
    ]
}

fn focus_ring(theme: &Theme) -> Vec<BoxShadow> {
    let ring = |color, spread| BoxShadow {
        color,
        offset: point(px(0.), px(0.)),
        blur_radius: px(0.),
        spread_radius: px(spread),
        inset: false,
    };

    vec![ring(theme.focus, 2.5), ring(theme.surface, 1.)]
}
