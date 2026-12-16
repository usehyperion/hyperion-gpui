use std::collections::HashMap;

use anyhow::{Context as _, Result};
use gpui_kit::{App, Global, Task};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::cache::Cache;
use crate::gql::Gql;

const BADGE_FIELDS: &str = "setID version title description imageURL(size: QUADRUPLE)";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Badge {
    #[serde(rename = "setID")]
    pub set_id: String,
    pub version: String,
    /// Shown when hovering over the badge.
    pub title: String,
    #[serde(rename = "imageURL")]
    pub image_url: String,
}

/// Badges by set, then by version.
#[derive(Default)]
pub struct Badges(HashMap<String, HashMap<String, Badge>>);

impl Badges {
    pub fn get(&self, set_id: &str, version: &str) -> Option<&Badge> {
        self.0.get(set_id)?.get(version)
    }
}

impl FromIterator<Badge> for Badges {
    fn from_iter<I: IntoIterator<Item = Badge>>(badges: I) -> Self {
        let mut sets: HashMap<String, HashMap<String, Badge>> = HashMap::new();

        for badge in badges {
            sets.entry(badge.set_id.clone())
                .or_default()
                .insert(badge.version.clone(), badge);
        }

        Self(sets)
    }
}

/// The badges every channel shares, such as moderator and VIP.
#[derive(Default)]
pub struct GlobalBadges(pub Badges);

impl Global for GlobalBadges {}

/// Loads the global badges, from the cache unless `force`d.
pub fn load_global(force: bool, cx: &mut App) -> Task<Result<()>> {
    let gql = cx.global::<Gql>().clone();
    let cache = cx.global::<Cache>().clone();

    cx.spawn(async move |cx| {
        const KEY: &str = "badges:global";

        if force {
            cache.remove(KEY.to_owned()).await;
        }

        cache
            .revalidate(
                KEY,
                || fetch_global(&gql),
                |badges: Vec<Badge>| {
                    cx.update(|cx| cx.set_global(GlobalBadges(badges.into_iter().collect())));
                },
            )
            .await
            .context("Failed to load the global badges")
    })
}

async fn fetch_global(gql: &Gql) -> Result<Vec<Badge>> {
    #[derive(Deserialize)]
    struct Data {
        badges: Option<Vec<Option<Badge>>>,
    }

    let query = format!("query GetGlobalBadges {{ badges {{ {BADGE_FIELDS} }} }}");
    let data: Data = gql.query(&query, json!({})).await?;

    Ok(data.badges.into_iter().flatten().flatten().collect())
}

/// The badges a channel gives its subscribers and cheerers.
pub async fn fetch_channel(gql: &Gql, channel_id: &str) -> Result<Vec<Badge>> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct User {
        broadcast_badges: Option<Vec<Option<Badge>>>,
    }

    #[derive(Deserialize)]
    struct Data {
        user: Option<User>,
    }

    let query = format!(
        "query GetChannelBadges($id: ID!) {{ user(id: $id) {{ broadcastBadges {{ {BADGE_FIELDS} }} }} }}"
    );
    let data: Data = gql.query(&query, json!({ "id": channel_id })).await?;

    Ok(data
        .user
        .and_then(|user| user.broadcast_badges)
        .into_iter()
        .flatten()
        .flatten()
        .collect())
}

#[cfg(test)]
mod tests {
    use super::{Badge, Badges};

    fn badge(set_id: &str, version: &str) -> Badge {
        Badge {
            set_id: set_id.into(),
            version: version.into(),
            title: format!("{set_id} {version}"),
            image_url: String::new(),
        }
    }

    #[test]
    fn finds_badges_by_set_and_version() {
        let badges: Badges = [
            badge("subscriber", "0"),
            badge("subscriber", "12"),
            badge("vip", "1"),
        ]
        .into_iter()
        .collect();

        assert_eq!(
            badges.get("subscriber", "12").unwrap().title,
            "subscriber 12"
        );
        assert_eq!(badges.get("vip", "1").unwrap().title, "vip 1");
        assert!(badges.get("subscriber", "3").is_none());
        assert!(badges.get("moderator", "1").is_none());
    }
}
