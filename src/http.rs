use std::sync::LazyLock;
use std::time::Duration;

use anyhow::{Result, bail};
use futures::FutureExt as _;
use futures::future::BoxFuture;
use gpui_kit::Global;
use http_client::http::HeaderValue;
use http_client::{AsyncBody, HttpClient, Inner, Method, Request, Response, Url};
use serde::de::DeserializeOwned;

use crate::cache::{self, Cache};

/// reqwest needs a tokio runtime, which gets a thread of its own so the rest
/// of the app can stay on smol.
static RUNTIME: LazyLock<tokio::runtime::Runtime> = LazyLock::new(|| {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .thread_name("http")
        .enable_all()
        .build()
        .expect("Failed to start the HTTP runtime")
});

const TIMEOUT: Duration = Duration::from_secs(15);

/// The app's HTTP client, which GPUI also loads remote images with.
#[derive(Clone)]
pub struct Http {
    client: reqwest::Client,
    cache: Cache,
}

impl Global for Http {}

impl Http {
    /// GET responses for GPUI, which are emote and badge images, are kept in
    /// `cache`. Their URLs point at fixed images, so they're never refetched.
    pub fn new(cache: Cache) -> Result<Self> {
        Ok(Self {
            client: reqwest::Client::builder().timeout(TIMEOUT).build()?,
            cache,
        })
    }

    /// For building requests, which have to be sent with [`run`].
    pub fn client(&self) -> &reqwest::Client {
        &self.client
    }

    pub async fn get_json<T>(&self, url: String) -> Result<T>
    where
        T: DeserializeOwned + Send + 'static,
    {
        let request = self.client.get(url);

        run(async move {
            let response = request.send().await?.error_for_status()?;
            Ok(response.json().await?)
        })
        .await
    }
}

impl HttpClient for Http {
    fn user_agent(&self) -> Option<&HeaderValue> {
        None
    }

    fn proxy(&self) -> Option<&Url> {
        None
    }

    fn send(&self, request: Request<AsyncBody>) -> BoxFuture<'static, Result<Response<AsyncBody>>> {
        let client = self.client.clone();
        let cache = self.cache.clone();

        async move {
            let (parts, body) = request.into_parts();
            let key = (parts.method == Method::GET).then(|| format!("http:{}", parts.uri));

            if let Some(key) = &key
                && let Some(bytes) = cache.get(key.clone()).await
            {
                return Ok(Response::new(AsyncBody::from_bytes(bytes.into())));
            }

            let body = match body.0 {
                Inner::Empty => None,
                Inner::Bytes(cursor) => Some(cursor.into_inner()),
                Inner::AsyncReader(_) => bail!("Streamed request bodies aren't supported"),
            };

            let (status, headers, bytes) = run(async move {
                let mut request = client
                    .request(parts.method, parts.uri.to_string())
                    .headers(parts.headers);

                if let Some(body) = body {
                    request = request.body(body);
                }

                let response = request.send().await?;
                let status = response.status();
                let headers = response.headers().clone();

                anyhow::Ok((status, headers, response.bytes().await?))
            })
            .await?;

            if let Some(key) = key
                && status.is_success()
            {
                cache.set(key, bytes.to_vec(), cache::TTL).await;
            }

            let mut response = Response::new(AsyncBody::from_bytes(bytes));
            *response.status_mut() = status;
            *response.headers_mut() = headers;

            Ok(response)
        }
        .boxed()
    }
}

/// Runs `future` on the HTTP runtime, which every reqwest future needs.
pub async fn run<T>(future: impl Future<Output = Result<T>> + Send + 'static) -> Result<T>
where
    T: Send + 'static,
{
    RUNTIME.spawn(future).await?
}
