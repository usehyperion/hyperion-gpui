use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::gql::Gql;

const CHANNEL_FIELDS: &str = "id login displayName profileImageURL(width: 70) \
    stream { title viewersCount game { displayName } }";

/// Twitch looks up at most 100 users per request.
const USERS_PER_REQUEST: usize = 100;

/// A Twitch channel as the sidebar shows it.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Channel {
    pub id: String,
    pub login: String,
    pub display_name: String,
    #[serde(rename = "profileImageURL")]
    pub avatar_url: Option<String>,
    /// Set while the channel is live.
    pub stream: Option<Stream>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Stream {
    pub title: Option<String>,
    pub viewers_count: u64,
    pub game: Option<Game>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Game {
    pub display_name: String,
}

/// A channel suggested by Twitch's search.
#[derive(Clone, Debug)]
pub struct SearchResult {
    pub login: String,
    pub display_name: String,
    pub avatar_url: Option<String>,
    pub live: bool,
    pub title: Option<String>,
}

/// The channels the user follows.
pub async fn fetch_following(gql: &Gql, user_id: &str) -> Result<Vec<Channel>> {
    #[derive(Deserialize)]
    struct Data {
        user: Option<User>,
    }

    #[derive(Deserialize)]
    struct User {
        follows: Option<Follows>,
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Follows {
        edges: Vec<Edge>,
        page_info: PageInfo,
    }

    #[derive(Deserialize)]
    struct Edge {
        node: Option<Channel>,
        cursor: Option<String>,
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct PageInfo {
        has_next_page: bool,
    }

    let query = format!(
        "query GetFollows($id: ID!, $after: Cursor) {{ user(id: $id) {{ \
            follows(first: 100, after: $after) {{ \
                edges {{ node {{ {CHANNEL_FIELDS} }} cursor }} pageInfo {{ hasNextPage }} \
            }} }} }}"
    );

    let mut channels = Vec::new();
    let mut after = None;

    loop {
        let data: Data = gql
            .query(&query, json!({ "id": user_id, "after": after }))
            .await?;

        let Some(follows) = data.user.and_then(|user| user.follows) else {
            break;
        };

        after = follows.edges.last().and_then(|edge| edge.cursor.clone());
        channels.extend(follows.edges.into_iter().filter_map(|edge| edge.node));

        if !follows.page_info.has_next_page || after.is_none() {
            break;
        }
    }

    Ok(channels)
}

/// The channels with these logins, leaving out any that don't exist.
pub async fn fetch(gql: &Gql, logins: &[String]) -> Result<Vec<Channel>> {
    #[derive(Deserialize)]
    struct Data {
        users: Option<Vec<Option<Channel>>>,
    }

    let query = format!(
        "query GetUsers($logins: [String!]) {{ users(logins: $logins) {{ {CHANNEL_FIELDS} }} }}"
    );

    let mut channels = Vec::new();

    for logins in logins.chunks(USERS_PER_REQUEST) {
        let data: Data = gql.query(&query, json!({ "logins": logins })).await?;
        channels.extend(data.users.into_iter().flatten().flatten());
    }

    Ok(channels)
}

/// Searches Twitch for channels matching the query.
pub async fn search(gql: &Gql, query: &str) -> Result<Vec<SearchResult>> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Data {
        search_suggestions: Option<Suggestions>,
    }

    #[derive(Deserialize)]
    struct Suggestions {
        edges: Vec<Edge>,
    }

    #[derive(Deserialize)]
    struct Edge {
        node: Node,
    }

    #[derive(Deserialize)]
    struct Node {
        content: Option<Content>,
    }

    #[derive(Deserialize)]
    #[serde(tag = "__typename")]
    enum Content {
        SearchSuggestionChannel(Suggestion),
        #[serde(other)]
        Other,
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Suggestion {
        is_live: bool,
        #[serde(rename = "profileImageURL")]
        avatar_url: Option<String>,
        user: Option<SuggestedUser>,
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct SuggestedUser {
        login: String,
        display_name: String,
        stream: Option<SuggestedStream>,
    }

    #[derive(Deserialize)]
    struct SuggestedStream {
        title: Option<String>,
    }

    const QUERY: &str = "query GetSearchSuggestions($query: String!) { \
        searchSuggestions(queryFragment: $query, withOfflineChannelContent: true) { \
            edges { node { content { __typename ... on SearchSuggestionChannel { \
                isLive profileImageURL(width: 50) \
                user { login displayName stream { title } } \
            } } } } } }";

    let data: Data = gql.query(QUERY, json!({ "query": query })).await?;
    let edges = data.search_suggestions.map(|s| s.edges).unwrap_or_default();

    Ok(edges
        .into_iter()
        .filter_map(|edge| match edge.node.content? {
            Content::SearchSuggestionChannel(suggestion) => {
                let user = suggestion.user?;

                Some(SearchResult {
                    login: user.login,
                    display_name: user.display_name,
                    avatar_url: suggestion.avatar_url,
                    live: suggestion.is_live,
                    title: user.stream.and_then(|stream| stream.title),
                })
            }
            Content::Other => None,
        })
        .collect())
}
