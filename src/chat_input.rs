use std::time::Duration;

use gpui_kit::base::input::{InputEditorStyle, InputEvent, RopeExt as _, Textarea, TextareaState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::chat::Chat;
use crate::command::{self, Target};
use crate::theme::Theme;
use crate::workspace::Workspace;

/// Twitch drops anything longer.
const MAX_LENGTH: usize = 500;

const ERROR_DURATION: Duration = Duration::from_secs(5);

const CONTEXT: &str = "ChatInput";

actions!(chat_input, [PreviousMessage, NextMessage, SendAndKeep]);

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
    ]);
}

pub struct ChatInput {
    chat: Entity<Chat>,
    workspace: WeakEntity<Workspace>,
    input: Entity<TextareaState>,
    /// The message from `Chat::sent` being shown, while going through them.
    recalled: Option<usize>,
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
            InputEvent::PressEnter { secondary, .. } => self.send(*secondary, window, cx),
            InputEvent::Change => {
                let value = input.read(cx).value();

                if value.chars().count() > MAX_LENGTH {
                    let kept: String = value.chars().take(MAX_LENGTH).collect();
                    self.set_text(&kept, window, cx);
                }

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
        let count = self.chat.read(cx).sent.len();

        let index = match self.recalled {
            _ if count == 0 => return,
            None => count - 1,
            Some(index) => index.saturating_sub(1),
        };

        self.recall(index, window, cx);
    }

    fn next_message(&mut self, _: &NextMessage, window: &mut Window, cx: &mut Context<Self>) {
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
            .p_2()
            .flex()
            .flex_col()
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
