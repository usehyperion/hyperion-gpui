use anyhow::{Result, bail};
use gpui_kit::Global;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::auth::{CLIENT_ID, Credentials};
use crate::http::{self, Http};

const GQL_URL: &str = "https://gql.twitch.tv/gql";

/// Twitch's GraphQL API, queried as the logged in user.
#[derive(Clone)]
pub struct Gql {
    http: Http,
    access_token: String,
}

impl Global for Gql {}

#[derive(Deserialize)]
struct Response<T> {
    data: Option<T>,
    #[serde(default)]
    errors: Vec<ResponseError>,
}

#[derive(Deserialize)]
struct ResponseError {
    message: String,
}

impl Gql {
    pub fn new(http: Http, credentials: &Credentials) -> Self {
        Self {
            http,
            access_token: credentials.access_token.clone(),
        }
    }

    pub async fn query<T>(&self, query: &str, variables: Value) -> Result<T>
    where
        T: DeserializeOwned + Send + 'static,
    {
        let request = self
            .http
            .client()
            .post(GQL_URL)
            .header("Authorization", format!("OAuth {}", self.access_token))
            .header("Client-Id", CLIENT_ID)
            .json(&json!({ "query": query, "variables": variables }));

        let response: Response<T> =
            http::run(async move { Ok(request.send().await?.error_for_status()?.json().await?) })
                .await?;

        match response {
            Response {
                data: Some(data),
                errors,
            } if errors.is_empty() => Ok(data),
            Response { errors, .. } => {
                let messages: Vec<_> = errors.into_iter().map(|error| error.message).collect();
                bail!("GraphQL request failed: {}", messages.join("; "))
            }
        }
    }
}
