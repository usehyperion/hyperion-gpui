use std::ops::Range;
use std::time::Duration;

use gpui_kit::base::input::{InputEditorStyle, InputEvent, RopeExt as _, Textarea, TextareaState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::chat::Chat;
use crate::chat_view::emote_url;
use crate::command::{self, COMMANDS, Target};
use crate::completer::{Completer, Edit, Menu, Sources, Suggestion};
use crate::emote::OwnEmotes;
use crate::theme::Theme;
use crate::workspace::Workspace;

/// How many of the menu's suggestions show at once.
const MENU_ROWS: usize = 8;

/// Twitch drops anything longer.
const MAX_LENGTH: usize = 500;

const ERROR_DURATION: Duration = Duration::from_secs(5);

const CONTEXT: &str = "ChatInput";

actions!(
    chat_input,
    [
        PreviousMessage,
        NextMessage,
        SendAndKeep,
        Complete,
        CompleteBack,
        Dismiss
    ]
);

pub fn init(cx: &mut App) {
    // More specific than the input's own bindings for these keys
    let context = Some("ChatInput > Input");

    cx.bind_keys([
        KeyBinding::new("up", PreviousMessage, context),
        KeyBinding::new("down", NextMessage, context),
        // Sends without clearing, so the same message can be repeated
        KeyBinding::new("ctrl-enter", SendAndKeep, context),
        // Chat messages are a single line
        KeyBinding::new("shift-enter", NoAction, context),
        KeyBinding::new("tab", Complete, context),
        KeyBinding::new("shift-tab", CompleteBack, context),
        KeyBinding::new("escape", Dismiss, context),
    ]);
}

pub struct ChatInput {
    chat: Entity<Chat>,
    workspace: WeakEntity<Workspace>,
    input: Entity<TextareaState>,
    /// The message from `Chat::sent` being shown, while going through them.
    recalled: Option<usize>,
    completer: Completer,
    /// Suggestions for the `@`, `:`, or `/` word being typed, and the
    /// highlighted one.
    menu: Option<(Menu, usize)>,
    /// Set while applying a completion, so the change it makes doesn't reset
    /// the completer.
    completing: bool,
    error: Option<SharedString>,
    _send: Option<Task<()>>,
    _clear_error: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl ChatInput {
    pub fn new(
        chat: Entity<Chat>,
        workspace: WeakEntity<Workspace>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let placeholder = format!("Message {}", chat.read(cx).login());

        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, 5)
                .submit_on_enter(true)
                .placeholder(placeholder)
        });

        Self {
            _subscriptions: vec![cx.subscribe_in(&input, window, Self::on_input_event)],
            chat,
            workspace,
            input,
            recalled: None,
            completer: Completer::default(),
            menu: None,
            completing: false,
            error: None,
            _send: None,
            _clear_error: None,
        }
    }

    fn on_input_event(
        &mut self,
        input: &Entity<TextareaState>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::PressEnter { .. } if self.menu.is_some() => {
                let index = self.menu.as_ref().map_or(0, |(_, index)| *index);
                self.accept(index, window, cx);
            }
            InputEvent::PressEnter { secondary, .. } => self.send(*secondary, window, cx),
            InputEvent::Change => {
                let value = input.read(cx).value();

                if value.chars().count() > MAX_LENGTH {
                    let kept: String = value.chars().take(MAX_LENGTH).collect();
                    self.set_text(&kept, window, cx);
                }

                if !self.completing {
                    self.completer.reset();
                    self.update_menu(cx);
                }

                cx.notify();
            }
            InputEvent::Blur => {
                self.menu = None;
                cx.notify();
            }
            _ => {}
        }
    }

    fn send(&mut self, keep: bool, window: &mut Window, cx: &mut Context<Self>) {
        let text = self
            .input
            .read(cx)
            .value()
            .replace('\n', " ")
            .trim()
            .to_owned();

        if text.is_empty() {
            return;
        }

        if !keep {
            self.set_text("", window, cx);
        }

        self.recalled = None;
        self.chat.update(cx, |chat, _| chat.sent.push(text.clone()));

        let sent = match text.strip_prefix('/') {
            Some(line) => {
                let target = Target {
                    chat: self.chat.clone(),
                    workspace: self.workspace.clone(),
                };

                command::execute(line, &target, window, cx)
            }
            None => self.chat.update(cx, |chat, cx| chat.send(text, cx)),
        };

        self._send = Some(cx.spawn(async move |this, cx| {
            if let Err(err) = sent.await {
                this.update(cx, |this, cx| this.show_error(err.to_string(), cx))
                    .ok();
            }
        }));
    }

    fn previous_message(
        &mut self,
        _: &PreviousMessage,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.move_highlight(false, cx) {
            return;
        }

        let count = self.chat.read(cx).sent.len();

        let index = match self.recalled {
            _ if count == 0 => return,
            None => count - 1,
            Some(index) => index.saturating_sub(1),
        };

        self.recall(index, window, cx);
    }

    fn next_message(&mut self, _: &NextMessage, window: &mut Window, cx: &mut Context<Self>) {
        if self.move_highlight(true, cx) {
            return;
        }

        let Some(index) = self.recalled else {
            return;
        };

        if index + 1 < self.chat.read(cx).sent.len() {
            self.recall(index + 1, window, cx);
        } else {
            self.recalled = None;
            self.set_text("", window, cx);
        }
    }

    fn send_and_keep(&mut self, _: &SendAndKeep, window: &mut Window, cx: &mut Context<Self>) {
        self.send(true, window, cx);
    }

    fn complete(&mut self, _: &Complete, window: &mut Window, cx: &mut Context<Self>) {
        self.tab(false, window, cx);
    }

    fn complete_back(&mut self, _: &CompleteBack, window: &mut Window, cx: &mut Context<Self>) {
        self.tab(true, window, cx);
    }

    fn dismiss(&mut self, _: &Dismiss, _: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        cx.notify();
    }

    fn tab(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        // Tab goes through the menu's suggestions like the arrow keys
        if self.move_highlight(!back, cx) {
            return;
        }

        let input = self.input.read(cx);
        let (text, caret) = (input.value(), input.cursor());
        let sources = self.sources(cx);

        if let Some(edit) = self.completer.tab(&text, caret, back, &sources) {
            self.apply(edit, window, cx);
        }
    }

    /// Moves the menu's highlight, if it's open.
    fn move_highlight(&mut self, down: bool, cx: &mut Context<Self>) -> bool {
        let Some((menu, index)) = &mut self.menu else {
            return false;
        };

        let count = menu.suggestions.len();
        *index = if down {
            (*index + 1) % count
        } else {
            (*index + count - 1) % count
        };

        cx.notify();
        true
    }

    fn accept(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some((menu, _)) = self.menu.take() else {
            return;
        };

        self.apply(menu.accept(index), window, cx);
        cx.notify();
    }

    fn update_menu(&mut self, cx: &mut Context<Self>) {
        let input = self.input.read(cx);
        let (text, caret) = (input.value(), input.cursor());

        self.menu = crate::completer::menu(&text, caret, &self.sources(cx)).map(|menu| (menu, 0));
    }

    fn apply(&mut self, edit: Edit, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.input.read(cx).value();
        let range = utf16_range(&text, edit.range);

        self.completing = true;
        self.input.update(cx, |input, cx| {
            input.replace_text_in_range(Some(range), &edit.text, window, cx);
        });
        self.completing = false;
    }

    fn sources(&self, cx: &App) -> Sources {
        let chat = self.chat.read(cx);
        let own = cx.try_global::<OwnEmotes>().map(|own| own.0.as_slice());

        Sources {
            commands: COMMANDS.iter().map(Suggestion::Command).collect(),
            emotes: own
                .unwrap_or_default()
                .iter()
                .chain(chat.emotes())
                .map(|emote| Suggestion::Emote(emote.clone()))
                .collect(),
            users: chat
                .chatters
                .iter()
                .map(|(login, name)| Suggestion::User {
                    login: login.clone(),
                    name: name.clone(),
                })
                .collect(),
        }
    }

    fn recall(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.chat.read(cx).sent[index].clone();

        self.recalled = Some(index);
        self.set_text(&text, window, cx);
    }

    /// Replaces the text, leaving the caret at its end.
    fn set_text(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |input, cx| {
            input.set_value(text.to_owned(), window, cx);

            let end = input.text().offset_to_position(input.text().len());
            input.set_cursor_position(end, window, cx);
        });
    }

    fn show_error(&mut self, error: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.error = Some(error.into());

        self._clear_error = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(ERROR_DURATION).await;
            this.update(cx, |this, cx| {
                this.error = None;
                cx.notify();
            })
            .ok();
        }));

        cx.notify();
    }
}

fn utf16_range(text: &str, range: Range<usize>) -> Range<usize> {
    let utf16 = |end: usize| text[..end].encode_utf16().count();
    utf16(range.start)..utf16(range.end)
}

impl ChatInput {
    fn render_menu(&self, theme: &Theme, window: &Window, cx: &mut Context<Self>) -> Option<Div> {
        let (menu, highlighted) = self.menu.as_ref()?;
        let highlighted = *highlighted;

        // A window of rows that follows the highlight
        let first = highlighted.saturating_sub(MENU_ROWS - 1);
        let rows = menu
            .suggestions
            .iter()
            .enumerate()
            .skip(first)
            .take(MENU_ROWS)
            .map(|(index, suggestion)| {
                div()
                    .id(("suggestion", index))
                    .h_8()
                    .px_2()
                    .flex()
                    .items_center()
                    .gap_2()
                    .rounded_md()
                    .when(index == highlighted, |row| row.bg(theme.surface_3))
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.accept(index, window, cx)),
                    )
                    .children(render_suggestion(suggestion, theme, window))
            });

        Some(
            div()
                .absolute()
                .bottom_full()
                .left_2()
                .right_2()
                .p_1()
                .rounded_lg()
                .border_1()
                .border_color(theme.line_strong)
                .bg(theme.surface_2)
                .shadow_md()
                .text_sm()
                .children(rows),
        )
    }
}

fn render_suggestion(suggestion: &Suggestion, theme: &Theme, window: &Window) -> Vec<AnyElement> {
    match suggestion {
        Suggestion::Emote(emote) => vec![
            img(emote_url(emote, window.scale_factor()))
                .size_6()
                .into_any_element(),
            div().child(emote.display_name.clone()).into_any_element(),
        ],
        Suggestion::User { name, .. } => vec![
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .child(name.clone())
                .into_any_element(),
        ],
        Suggestion::Command(command) => {
            let args = command.args.iter().map(|arg| {
                div()
                    .px_1()
                    .rounded_sm()
                    .border_1()
                    .border_color(theme.line)
                    .text_xs()
                    .text_color(theme.fg_muted)
                    .child(arg.name)
            });

            vec![
                div()
                    .font_weight(FontWeight::MEDIUM)
                    .child(format!("/{}", command.name))
                    .into_any_element(),
                div().flex().gap_1().children(args).into_any_element(),
                div()
                    .min_w_0()
                    .truncate()
                    .text_color(theme.fg_muted)
                    .child(command.description)
                    .into_any_element(),
            ]
        }
    }
}

impl Focusable for ChatInput {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.focus_handle(cx)
    }
}

impl Render for ChatInput {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::for_appearance(window.appearance());
        let length = self.input.read(cx).value().chars().count();
        let focused = self.input.focus_handle(cx).is_focused(window);

        self.input.update(cx, |input, _| {
            input.set_editor_style(InputEditorStyle {
                foreground: theme.fg,
                muted_foreground: theme.fg_muted,
                selection: theme.fg.opacity(0.2),
                caret: theme.fg,
                ..Default::default()
            });
        });

        div()
            .key_context(CONTEXT)
            .on_action(cx.listener(Self::previous_message))
            .on_action(cx.listener(Self::next_message))
            .on_action(cx.listener(Self::send_and_keep))
            .on_action(cx.listener(Self::complete))
            .on_action(cx.listener(Self::complete_back))
            .on_action(cx.listener(Self::dismiss))
            .relative()
            .p_2()
            .flex()
            .flex_col()
            .children(self.render_menu(&theme, window, cx))
            .when_some(self.error.clone(), |this, error| {
                this.child(
                    div()
                        .px_3()
                        .py_1p5()
                        .text_sm()
                        .text_color(theme.danger)
                        .child(error),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .rounded_lg()
                    .border_1()
                    .border_color(if focused { theme.focus } else { theme.line })
                    .bg(theme.surface_2)
                    .text_size(px(14.))
                    .line_height(px(20.))
                    .text_color(theme.fg)
                    .child(div().px_3().py_2p5().child(Textarea::new(&self.input)))
                    .when(length > 0, |this| {
                        this.child(
                            div()
                                .px_3()
                                .pb_1()
                                .flex()
                                .justify_end()
                                .text_xs()
                                .text_color(if length == MAX_LENGTH {
                                    theme.danger
                                } else {
                                    theme.fg_muted
                                })
                                .child(format!("{length} / {MAX_LENGTH}")),
                        )
                    }),
            )
    }
}
