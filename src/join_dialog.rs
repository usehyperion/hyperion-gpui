use std::time::Duration;

use gpui_kit::base::input::{InputEditorStyle, InputEvent, InputState};
use gpui_kit::base::{Avatar, AvatarFallback, AvatarImage, Input};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::channel::{self, SearchResult};
use crate::gql::Gql;
use crate::theme::Theme;
use crate::ui::button::{Button, ButtonSize, ButtonVariant};

/// How long typing has to pause before searching.
const SEARCH_DELAY: Duration = Duration::from_millis(300);

const CONTEXT: &str = "JoinDialog";

actions!(join_dialog, [SelectPrevious, SelectNext, Confirm, Close]);

pub fn init(cx: &mut App) {
    // More specific than the input's own bindings for these keys
    let context = Some("JoinDialog > Input");

    cx.bind_keys([
        KeyBinding::new("up", SelectPrevious, context),
        KeyBinding::new("down", SelectNext, context),
        KeyBinding::new("enter", Confirm, context),
        KeyBinding::new("escape", Close, context),
    ]);
}

pub enum JoinEvent {
    Join(String),
    Close,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Filter {
    All,
    Live,
}

/// Searches Twitch for a channel to join.
pub struct JoinDialog {
    input: Entity<InputState>,
    filter: Filter,
    results: Vec<SearchResult>,
    /// The highlighted row.
    active: usize,
    searching: bool,
    /// Set while checking that a typed channel exists.
    joining: bool,
    error: Option<SharedString>,
    _search: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<JoinEvent> for JoinDialog {}

impl JoinDialog {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Search..."));
        input.focus_handle(cx).focus(window, cx);

        Self {
            _subscriptions: vec![cx.subscribe_in(&input, window, Self::on_input_event)],
            input,
            filter: Filter::All,
            results: Vec::new(),
            active: 0,
            searching: false,
            joining: false,
            error: None,
            _search: None,
        }
    }

    fn rows(&self) -> Vec<&SearchResult> {
        self.results
            .iter()
            .filter(|result| self.filter == Filter::All || result.live)
            .collect()
    }

    fn on_input_event(
        &mut self,
        input: &Entity<InputState>,
        event: &InputEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let InputEvent::Change = event {
            let query = input.read(cx).value().trim().to_owned();
            self.search(query, cx);
        }
    }

    fn search(&mut self, query: String, cx: &mut Context<Self>) {
        self.error = None;

        if query.is_empty() {
            self.results.clear();
            self.searching = false;
            self._search = None;
            cx.notify();
            return;
        }

        self.searching = true;
        let gql = cx.global::<Gql>().clone();

        // Replacing the task cancels the search for what was typed before.
        self._search = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SEARCH_DELAY).await;
            let result = channel::search(&gql, &query).await;

            this.update(cx, |this, cx| {
                this.searching = false;
                this.active = 0;

                match result {
                    Ok(results) => this.results = results,
                    Err(err) => this.error = Some(format!("{err:#}").into()),
                }

                cx.notify();
            })
            .ok();
        }));

        cx.notify();
    }

    /// Joins the highlighted channel, or the typed one if nothing was found.
    fn confirm(&mut self, _: &Confirm, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(row) = self.rows().get(self.active) {
            let login = row.login.clone();
            cx.emit(JoinEvent::Join(login));
            return;
        }

        let login = self.input.read(cx).value().trim().to_lowercase();

        if login.is_empty() || self.joining {
            return;
        }

        self.joining = true;
        let gql = cx.global::<Gql>().clone();

        cx.spawn(async move |this, cx| {
            let found = channel::fetch(&gql, std::slice::from_ref(&login)).await;

            this.update(cx, |this, cx| {
                this.joining = false;

                match found {
                    Ok(channels) if !channels.is_empty() => cx.emit(JoinEvent::Join(login)),
                    Ok(_) => {
                        this.error = Some(format!("No channel named {login} was found.").into())
                    }
                    Err(err) => this.error = Some(format!("{err:#}").into()),
                }

                cx.notify();
            })
            .ok();
        })
        .detach();

        cx.notify();
    }

    fn select_previous(&mut self, _: &SelectPrevious, _: &mut Window, cx: &mut Context<Self>) {
        let count = self.rows().len();

        if count > 0 {
            self.active = (self.active + count - 1) % count;
            cx.notify();
        }
    }

    fn select_next(&mut self, _: &SelectNext, _: &mut Window, cx: &mut Context<Self>) {
        let count = self.rows().len();

        if count > 0 {
            self.active = (self.active + 1) % count;
            cx.notify();
        }
    }

    fn close(&mut self, _: &Close, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(JoinEvent::Close);
    }

    fn set_filter(&mut self, filter: Filter, cx: &mut Context<Self>) {
        self.filter = filter;
        self.active = 0;
        cx.notify();
    }

    fn render_filter(
        &self,
        filter: Filter,
        label: &'static str,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let selected = self.filter == filter;

        div()
            .id(label)
            .py_2()
            .border_b_1()
            .border_color(if selected {
                theme.fg
            } else {
                transparent_black()
            })
            .text_color(if selected { theme.fg } else { theme.fg_muted })
            .font_weight(FontWeight::MEDIUM)
            .cursor_pointer()
            .hover(|style| style.text_color(theme.fg))
            .on_click(cx.listener(move |this, _, _, cx| this.set_filter(filter, cx)))
            .child(label)
    }

    fn render_row(
        &self,
        index: usize,
        row: &SearchResult,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let login = row.login.clone();
        let initial = row
            .display_name
            .chars()
            .next()
            .unwrap_or_default()
            .to_uppercase()
            .to_string();

        div()
            .id(("join-result", index))
            .flex()
            .items_center()
            .gap_2()
            .px_2()
            .py_1p5()
            .rounded_md()
            .cursor_pointer()
            .when(index == self.active, |this| this.bg(theme.surface_3))
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                if *hovered && this.active != index {
                    this.active = index;
                    cx.notify();
                }
            }))
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(JoinEvent::Join(login.clone()))))
            .child(
                Avatar::new()
                    .size_7()
                    .flex_none()
                    .rounded_full()
                    .overflow_hidden()
                    .when_some(row.avatar_url.clone(), |this, url| {
                        this.image(
                            AvatarImage::new(SharedString::from(url))
                                .size_7()
                                .rounded_full(),
                        )
                    })
                    .fallback(
                        AvatarFallback::new()
                            .size_7()
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(theme.surface_3)
                            .text_xs()
                            .child(initial),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(row.display_name.clone()),
                    )
                    .when_some(row.title.clone(), |this, title| {
                        this.child(
                            div()
                                .truncate()
                                .text_xs()
                                .text_color(theme.fg_muted)
                                .child(title),
                        )
                    }),
            )
            .when(row.live, |this| {
                this.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.danger)
                        .child(div().size_1p5().rounded_full().bg(theme.danger))
                        .child("Live"),
                )
            })
            .child(
                svg()
                    .path("icons/log-in.svg")
                    .flex_none()
                    .size_3p5()
                    .text_color(theme.fg_muted),
            )
    }

    fn render_body(&self, theme: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = self.rows();
        let typed = !self.input.read(cx).value().trim().is_empty();

        let message = |text: &'static str| {
            div()
                .px_2()
                .py_8()
                .text_center()
                .text_xs()
                .text_color(theme.fg_muted)
                .child(text)
        };

        div()
            .id("join-results")
            .max_h(px(384.))
            .min_h(px(128.))
            .overflow_y_scroll()
            .p_1p5()
            .when_some(self.error.clone(), |this, error| {
                this.child(
                    div()
                        .px_2()
                        .py_1p5()
                        .text_xs()
                        .text_color(theme.danger)
                        .child(error),
                )
            })
            .map(|this| {
                if !rows.is_empty() {
                    this.child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .px_2()
                            .pt_1()
                            .pb_1p5()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.fg_muted)
                            .child(
                                svg()
                                    .path("icons/users.svg")
                                    .size_4()
                                    .text_color(theme.fg_muted),
                            )
                            .child("Channels"),
                    )
                    .children(
                        rows.iter()
                            .enumerate()
                            .map(|(index, row)| self.render_row(index, row, theme, cx)),
                    )
                } else if self.searching {
                    this.child(message("Searching…"))
                } else if typed {
                    this.child(message("No channels found."))
                } else {
                    this.child(message("Search for a channel to join."))
                }
            })
    }
}

impl Focusable for JoinDialog {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.focus_handle(cx)
    }
}

impl Render for JoinDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::for_appearance(window.appearance());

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
            .on_action(cx.listener(Self::select_previous))
            .on_action(cx.listener(Self::select_next))
            .on_action(cx.listener(Self::confirm))
            .on_action(cx.listener(Self::close))
            .w(px(576.))
            .flex()
            .flex_col()
            .rounded_xl()
            .border_1()
            .border_color(theme.line_strong)
            .bg(theme.surface_2)
            .shadow_lg()
            .overflow_hidden()
            .text_sm()
            .text_color(theme.fg)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .border_b_1()
                    .border_color(theme.line)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(14.))
                            .child(Input::new(&self.input)),
                    )
                    .when(self.searching || self.joining, |this| {
                        this.child(
                            svg()
                                .path("icons/loader-circle.svg")
                                .flex_none()
                                .size_4()
                                .text_color(theme.fg_muted)
                                .with_animation(
                                    "spinner",
                                    Animation::new(Duration::from_secs(1)).repeat(),
                                    |svg, delta| {
                                        svg.with_transformation(Transformation::rotate(percentage(
                                            delta,
                                        )))
                                    },
                                ),
                        )
                    })
                    .child(
                        Button::new("close-join-dialog")
                            .variant(ButtonVariant::Ghost)
                            .size(ButtonSize::Icon)
                            .icon("icons/close.svg")
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(JoinEvent::Close))),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_4()
                    .px_3()
                    .border_b_1()
                    .border_color(theme.line)
                    .text_xs()
                    .child(self.render_filter(Filter::All, "All", &theme, cx))
                    .child(self.render_filter(Filter::Live, "Live", &theme, cx)),
            )
            .child(self.render_body(&theme, cx))
    }
}
