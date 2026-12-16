use std::cmp::Ordering;
use std::collections::HashSet;

use gpui_kit::base::{Avatar, AvatarFallback, AvatarImage};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::Workspace;
use crate::channel::{Channel, Stream};
use crate::format::thousands;
use crate::theme::Theme;
use crate::ui::button::{Button, ButtonSize, ButtonVariant};
use crate::ui::tooltip;

const WIDTH: Pixels = px(56.);

/// Lets an item's indicator grow while the item is hovered.
const ITEM_GROUP: &str = "sidebar-item";

/// A channel listed in the sidebar.
#[derive(Clone, Copy)]
struct Item<'a> {
    login: &'a str,
    /// Missing until the channel has been looked up.
    channel: Option<&'a Channel>,
    /// Joined without being followed.
    ephemeral: bool,
}

impl Item<'_> {
    fn stream(&self) -> Option<&Stream> {
        self.channel?.stream.as_ref()
    }
}

/// Live channels first, the most watched first, then the rest by login.
fn order(a: &Item, b: &Item) -> Ordering {
    let viewers = |item: &Item| item.stream().map(|stream| stream.viewers_count);

    match (viewers(a), viewers(b)) {
        (Some(a), Some(b)) => b.cmp(&a),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
    .then_with(|| a.login.cmp(b.login))
}

/// Splits the channels into the sidebar's groups, leaving out empty ones: the
/// user's own channel, channels joined without following, then live and
/// offline ones.
fn group<'a>(own: &str, mut items: Vec<Item<'a>>) -> Vec<Vec<Item<'a>>> {
    items.sort_by(order);

    let mut groups: [Vec<Item>; 4] = Default::default();

    for item in items {
        let index = if item.login == own {
            0
        } else if item.ephemeral {
            1
        } else if item.stream().is_some() {
            2
        } else {
            3
        };

        groups[index].push(item);
    }

    groups
        .into_iter()
        .filter(|group| !group.is_empty())
        .collect()
}

impl Workspace {
    fn sidebar_items(&self) -> Vec<Item<'_>> {
        let mut logins: HashSet<&str> = self
            .followed
            .iter()
            .chain(self.chats.keys())
            .map(String::as_str)
            .collect();

        logins.insert(&self.login);

        logins
            .into_iter()
            .map(|login| Item {
                login,
                channel: self.channels.get(login),
                ephemeral: self.chats.contains_key(login) && !self.followed.contains(login),
            })
            .collect()
    }

    pub(super) fn render_sidebar(&self, theme: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let groups = group(&self.login, self.sidebar_items());

        let mut list = div().id("sidebar-channels").flex_1().overflow_y_scroll();

        for (index, group) in groups.into_iter().enumerate() {
            if index > 0 {
                list = list.child(div().mx_3().h_px().bg(theme.line));
            }

            list = list.child(
                div().py_1().children(
                    group
                        .into_iter()
                        .map(|item| self.render_item(item, theme, cx)),
                ),
            );
        }

        div()
            .flex_none()
            .w(WIDTH)
            .h_full()
            .flex()
            .flex_col()
            .border_r_1()
            .border_color(theme.line)
            .child(
                div().flex().justify_center().py_2().child(
                    div()
                        .id("search-channels")
                        .tooltip(tooltip::text("Search channels"))
                        .child(
                            Button::new("search-channels-button")
                                .variant(ButtonVariant::Ghost)
                                .size(ButtonSize::Icon)
                                .icon("icons/search.svg")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.open_join_dialog(window, cx);
                                })),
                        ),
                ),
            )
            .child(list)
    }

    fn render_item(
        &self,
        item: Item,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let focused = self
            .active
            .as_ref()
            .is_some_and(|(login, _)| login == item.login);

        let joined = self.chats.contains_key(item.login);

        // The indicator's height and color at rest and while hovered
        let ((height, color), (hover_height, hover_color)) = if focused {
            ((20., theme.fg), (20., theme.fg))
        } else if joined {
            ((8., theme.fg_muted), (14., theme.fg))
        } else {
            ((0., theme.fg), (8., theme.fg))
        };

        let name: SharedString = item
            .channel
            .map_or(item.login, |channel| &channel.display_name)
            .to_owned()
            .into();

        let login = item.login.to_owned();

        div()
            .id(SharedString::from(format!("sidebar-{login}")))
            .group(ITEM_GROUP)
            .relative()
            .flex()
            .justify_center()
            .py_1p5()
            .cursor_pointer()
            .tooltip(channel_tooltip(name.clone(), item.stream().cloned()))
            .on_click(cx.listener(move |this, _, window, cx| this.open(&login, window, cx)))
            .child(
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .bottom_0()
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .w_1()
                            .h(px(height))
                            .rounded_r_full()
                            .bg(color)
                            .group_hover(ITEM_GROUP, move |style| {
                                style.h(px(hover_height)).bg(hover_color)
                            }),
                    ),
            )
            .child(avatar(item, &name, theme))
    }
}

fn avatar(item: Item, name: &str, theme: &Theme) -> impl IntoElement + use<> {
    let url = item.channel.and_then(|channel| channel.avatar_url.clone());
    let initial = name
        .chars()
        .next()
        .unwrap_or_default()
        .to_uppercase()
        .to_string();

    Avatar::new()
        .size_8()
        .rounded_full()
        .overflow_hidden()
        .when_some(url, |this, url| {
            this.image(
                AvatarImage::new(SharedString::from(url))
                    .size_8()
                    .rounded_full()
                    .grayscale(item.stream().is_none()),
            )
        })
        .fallback(
            AvatarFallback::new()
                .size_8()
                .flex()
                .items_center()
                .justify_center()
                .bg(theme.surface_3)
                .text_sm()
                .font_weight(FontWeight::MEDIUM)
                .child(initial),
        )
}

/// The channel's name, and what it's streaming while live.
fn channel_tooltip(
    name: SharedString,
    stream: Option<Stream>,
) -> impl Fn(&mut Window, &mut App) -> AnyView {
    tooltip::custom(move |theme| {
        let Some(stream) = &stream else {
            return name.clone().into_any_element();
        };

        let heading = match &stream.game {
            Some(game) => format!("{name} • {}", game.display_name),
            None => name.to_string(),
        };

        div()
            .max_w(px(256.))
            .flex()
            .flex_col()
            .gap_0p5()
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .truncate()
                    .child(heading),
            )
            .children(
                stream
                    .title
                    .clone()
                    .map(|title| div().line_clamp(2).child(title)),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(theme.danger)
                    .child(format!("{} viewers", thousands(stream.viewers_count))),
            )
            .into_any_element()
    })
}

#[cfg(test)]
mod tests {
    use super::{Channel, Item, Stream, group};

    fn channel(login: &str, viewers: Option<u64>) -> Channel {
        Channel {
            id: login.to_owned(),
            login: login.to_owned(),
            display_name: login.to_owned(),
            avatar_url: None,
            stream: viewers.map(|viewers_count| Stream {
                title: None,
                viewers_count,
                game: None,
            }),
        }
    }

    fn logins(groups: Vec<Vec<Item>>) -> Vec<Vec<&str>> {
        groups
            .into_iter()
            .map(|group| group.into_iter().map(|item| item.login).collect())
            .collect()
    }

    #[test]
    fn groups_own_ephemeral_live_and_offline_channels() {
        let channels = [
            channel("me", None),
            channel("zoe", None),
            channel("adam", None),
            channel("small", Some(10)),
            channel("big", Some(5_000)),
            channel("visiting", Some(1)),
        ];

        let items = channels
            .iter()
            .map(|channel| Item {
                login: &channel.login,
                channel: Some(channel),
                ephemeral: channel.login == "visiting",
            })
            .collect();

        assert_eq!(
            logins(group("me", items)),
            [
                vec!["me"],
                vec!["visiting"],
                vec!["big", "small"],
                vec!["adam", "zoe"],
            ]
        );
    }

    #[test]
    fn lists_channels_not_looked_up_yet_as_offline_and_leaves_out_empty_groups() {
        let items = vec![
            Item {
                login: "me",
                channel: None,
                ephemeral: false,
            },
            Item {
                login: "new",
                channel: None,
                ephemeral: false,
            },
        ];

        assert_eq!(logins(group("me", items)), [vec!["me"], vec!["new"]]);
    }
}
