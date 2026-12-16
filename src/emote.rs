use std::sync::Arc;

use anyhow::{Context as _, Result};
use gpui_kit::{App, Global, Task};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::cache::Cache;
use crate::gql::Gql;

/// An emote from a provider, attributed to it.
#[derive(Debug, Clone, PartialEq)]
pub struct Emote {
    /// The name of the provider that supplied the emote, e.g. `Twitch`.
    pub provider: String,
    pub id: String,
    /// The name the provider gives the emote.
    pub name: String,
    /// The name users see and type, which is the channel's alias for the emote
    /// if it renamed it.
    pub display_name: String,
    /// The size of the source image in pixels.
    pub width: u32,
    pub height: u32,
    /// The size the emote takes up in a message, which can differ from the
    /// image's.
    pub display_width: u32,
    pub display_height: u32,
    pub sources: Vec<EmoteSource>,
    /// Drawn on top of the emote before it instead of taking up space.
    pub zero_width: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct EmoteSource {
    pub url: String,
    pub density: f32,
}

impl Emote {
    pub fn twitch(id: &str, name: &str) -> Self {
        Self {
            provider: "Twitch".to_owned(),
            id: id.to_owned(),
            name: name.to_owned(),
            display_name: name.to_owned(),
            width: 56,
            height: 56,
            // Twitch serves emotes at 28px for 1.0
            display_width: 28,
            display_height: 28,
            sources: [1, 2, 3]
                .map(|density| EmoteSource {
                    url: format!(
                        "https://static-cdn.jtvnw.net/emoticons/v2/{id}/default/dark/{density}.0"
                    ),
                    density: density as f32,
                })
                .into(),
            zero_width: false,
        }
    }
}

/// The Twitch emotes the logged in user can use in any channel, such as their
/// subscriptions'.
#[derive(Default)]
pub struct OwnEmotes(pub Vec<Arc<Emote>>);

impl Global for OwnEmotes {}

#[derive(Serialize, Deserialize)]
struct OwnEmote {
    id: String,
    text: String,
}

/// Loads the user's own emotes, from the cache while they're fresh.
pub fn load_own(user_id: String, cx: &mut App) -> Task<Result<()>> {
    let gql = cx.global::<Gql>().clone();
    let cache = cx.global::<Cache>().clone();

    cx.spawn(async move |cx| {
        let key = format!("emotes:own:{user_id}");

        cache
            .revalidate(
                &key,
                || fetch_own(&gql, &user_id),
                |emotes: Vec<OwnEmote>| {
                    let emotes = emotes
                        .iter()
                        .map(|emote| Arc::new(Emote::twitch(&emote.id, &emote.text)))
                        .collect();

                    cx.update(|cx| cx.set_global(OwnEmotes(emotes)));
                },
            )
            .await
            .context("Failed to load your emotes")
    })
}

async fn fetch_own(gql: &Gql, user_id: &str) -> Result<Vec<OwnEmote>> {
    #[derive(Deserialize)]
    struct Set {
        emotes: Option<Vec<Option<OwnEmote>>>,
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct User {
        emote_sets: Option<Vec<Option<Set>>>,
    }

    #[derive(Deserialize)]
    struct Data {
        user: Option<User>,
    }

    const QUERY: &str =
        "query GetEmoteSets($id: ID!) { user(id: $id) { emoteSets { emotes { id text } } } }";

    let data: Data = gql.query(QUERY, json!({ "id": user_id })).await?;

    Ok(data
        .user
        .and_then(|user| user.emote_sets)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|set| set.emotes)
        .flatten()
        .flatten()
        .collect())
}
