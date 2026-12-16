use std::sync::Arc;

use gpui_kit::component::message_scroller::MessageScroller;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::badge::{Badge, GlobalBadges};
use crate::chat::{Chat, ChatMessage};
use crate::chat_input::ChatInput;
use crate::color;
use crate::emote::Emote;
use crate::message::parse::{Node, NodeKind};
use crate::theme::Theme;
use crate::ui::tooltip;
use crate::workspace::Workspace;

const TEXT_SIZE: Pixels = px(14.);
const LINE_HEIGHT: Pixels = px(20.);
const BADGE_SIZE: Pixels = px(18.);

pub struct ChatView {
    chat: Entity<Chat>,
    input: Entity<ChatInput>,
    _subscriptions: Vec<Subscription>,
}

impl ChatView {
    pub fn new(
        chat: Entity<Chat>,
        workspace: WeakEntity<Workspace>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| ChatInput::new(chat.clone(), workspace, window, cx));

        Self {
            _subscriptions: vec![
                cx.observe(&chat, |_, _, cx| cx.notify()),
                cx.observe_window_appearance(window, |_, _, cx| cx.notify()),
            ],
            chat,
            input,
        }
    }
}

impl Focusable for ChatView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.focus_handle(cx)
    }
}

impl Render for ChatView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::for_appearance(window.appearance());
        let scroller = self.chat.read(cx).scroller().clone();
        let chat = self.chat.clone();

        let messages = MessageScroller::new("chat", scroller, move |index, window, cx| {
            let chat = chat.read(cx);

            let Some(message) = chat.messages().get(index) else {
                return Empty.into_any_element();
            };

            let global = cx.try_global::<GlobalBadges>();
            let badges = message.badges.iter().filter_map(|badge| {
                chat.badges()
                    .get(&badge.name, &badge.version)
                    .or_else(|| global?.0.get(&badge.name, &badge.version))
            });

            render_message(message, badges, &theme, window).into_any_element()
        })
        .size_full()
        .bg(theme.surface)
        .with_bottom_fade(theme.surface)
        // Rows pad themselves, by the message spacing
        .with_row_style(StyleRefinement::default().p_0());

        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.surface)
            .child(div().flex_1().min_h_0().child(messages))
            .child(self.input.clone())
    }
}

fn render_message<'a>(
    message: &ChatMessage,
    badges: impl Iterator<Item = &'a Badge>,
    theme: &Theme,
    window: &Window,
) -> impl IntoElement {
    let color = message
        .color
        .map_or(theme.fg, |color| color::readable(color, theme.surface));

    let author = div()
        .font_weight(FontWeight::BOLD)
        .text_color(color)
        .child(message.author.clone());

    let mut row = div()
        .w_full()
        .px_3()
        .py_1()
        .flex()
        .flex_wrap()
        .items_start()
        .text_size(TEXT_SIZE)
        .line_height(LINE_HEIGHT)
        .text_color(if message.notice {
            theme.fg_muted
        } else if message.action {
            color
        } else {
            theme.fg
        })
        .when(message.action, |row| row.italic())
        .child(
            div()
                .mr_1p5()
                .text_xs()
                .text_color(theme.fg_muted)
                .child(message.time.clone()),
        )
        .children(
            badges
                .enumerate()
                .map(|(index, badge)| render_badge(message, index, badge)),
        )
        .when(!message.notice, |row| {
            row.child(author)
                .when(!message.action, |row| row.child(div().mr_1().child(":")))
                .when(message.action, |row| row.child(div().mr_1()))
        });

    for (index, node) in message.nodes.iter().enumerate() {
        row = row.children(render_node(message, index, node, theme, window));
    }

    row
}

fn render_badge(message: &ChatMessage, index: usize, badge: &Badge) -> impl IntoElement {
    div()
        .id(ElementId::NamedInteger(
            format!("{}:badge", message.id).into(),
            index as u64,
        ))
        .h(LINE_HEIGHT)
        .mr_1()
        .flex()
        .items_center()
        .tooltip(tooltip::text(badge.title.clone()))
        .child(img(badge.image_url.clone()).size(BADGE_SIZE))
}

/// Splits text into words, each keeping the whitespace after it, so a row of
/// them wraps like a paragraph.
fn words(text: &str) -> impl Iterator<Item = SharedString> {
    text.split_inclusive(char::is_whitespace)
        .map(|word| SharedString::from(word.to_owned()))
}

fn render_node(
    message: &ChatMessage,
    index: usize,
    node: &Node,
    theme: &Theme,
    window: &Window,
) -> Vec<AnyElement> {
    let marked = |element: Div| {
        element.when(node.marked, |element| {
            element.bg(theme.danger.opacity(0.4)).text_color(theme.fg)
        })
    };

    match &node.kind {
        NodeKind::Text | NodeKind::Cheer { .. } => words(&node.value)
            .map(|word| {
                marked(div().whitespace_nowrap())
                    .child(word)
                    .into_any_element()
            })
            .collect(),
        NodeKind::Mention { .. } => vec![
            marked(div().font_weight(FontWeight::SEMIBOLD))
                .child(node.value.clone())
                .into_any_element(),
        ],
        NodeKind::Link(url) => {
            let url = url.to_string();

            vec![
                marked(div().text_color(theme.focus).underline())
                    .id(ElementId::NamedInteger(
                        message.id.clone().into(),
                        index as u64,
                    ))
                    .cursor_pointer()
                    .on_click(move |_, _, cx| cx.open_url(&url))
                    .child(node.value.clone())
                    .into_any_element(),
            ]
        }
        NodeKind::Emote { emote, layers } => {
            vec![render_emote(emote, layers, window.scale_factor()).into_any_element()]
        }
    }
}

/// An emote, centered on the line it sits in so it doesn't make the line taller,
/// with its zero-width layers drawn on top.
fn render_emote(emote: &Emote, layers: &[Arc<Emote>], scale: f32) -> impl IntoElement {
    let image = |emote: &Emote| {
        img(emote_url(emote, scale))
            .w(px(emote.display_width as f32))
            .h(px(emote.display_height as f32))
    };

    div().h(LINE_HEIGHT).px_0p5().flex().items_center().child(
        div()
            .relative()
            .flex()
            .items_center()
            .justify_center()
            .child(image(emote))
            .children(layers.iter().map(|layer| {
                div()
                    .absolute()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(image(layer))
            })),
    )
}

/// The smallest source dense enough for the display, or the densest one.
pub fn emote_url(emote: &Emote, scale: f32) -> SharedString {
    emote
        .sources
        .iter()
        .find(|source| source.density >= scale)
        .or(emote.sources.last())
        .map(|source| SharedString::from(source.url.clone()))
        .unwrap_or_default()
}
