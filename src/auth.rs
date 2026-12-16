use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context as _, Result, anyhow, bail};
use gpui_kit::*;
use gpui_webview::WebView;
use serde::{Deserialize, Serialize};
use smol::channel::{self, Receiver, Sender};
use wry::{PageLoadEvent, WebViewBuilder};

const APP_ID: &str = "com.hyperion.gpui";

/// The public client id Twitch uses.
const CLIENT_ID: &str = "kimne78kx3ncx6brgo4mv6wki5h1ko";
const LOGIN_URL: &str = "https://www.twitch.tv/login";

/// Without www, since the auth-token cookie is set for .twitch.tv
const COOKIE_URL: &str = "https://twitch.tv";

/// The integrity request has to be made from a Twitch page, which adds the
/// headers Twitch checks for.
const INTEGRITY_PAGE_URL: &str = "https://www.twitch.tv/directory/following";

const VALIDATE_URL: &str = "https://id.twitch.tv/oauth2/validate";

const HTTP_TIMEOUT: Duration = Duration::from_secs(15);

/// How long to wait for the integrity webview's page to load.
const INTEGRITY_PAGE_LOAD_TIMEOUT: Duration = Duration::from_secs(15);

/// How often to check whether the in-page integrity request has finished.
const INTEGRITY_POLL_INTERVAL: Duration = Duration::from_millis(150);

/// How long to wait for the in-page integrity request to finish.
const INTEGRITY_REQUEST_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Debug, Deserialize)]
struct ValidatedToken {
    user_id: String,
    login: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct IntegrityResult {
    device_id: String,
    #[serde(default)]
    token: Option<String>,
    // WebView2 serializes JS numbers as doubles
    #[serde(default)]
    expiration: Option<f64>,
    #[serde(default)]
    error: Option<String>,
}

/// What happens to the login window that could end the login.
enum LoginEvent {
    /// The page changed, possibly because the user just logged in.
    Navigated,
    Closed,
}

struct LoginWindow {
    webview: Option<Entity<WebView>>,
}

impl LoginWindow {
    fn new(events: Sender<LoginEvent>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        // The handlers only fail to send once the login is over and nothing is
        // listening anymore
        let loaded = events.clone();
        let retitled = events.clone();

        let builder = WebViewBuilder::new()
            .with_url(LOGIN_URL)
            .with_on_page_load_handler(move |event, _| {
                if let PageLoadEvent::Finished = event {
                    loaded.try_send(LoginEvent::Navigated).ok();
                }
            })
            // Catches the page changing without a full load
            .with_document_title_changed_handler(move |_| {
                retitled.try_send(LoginEvent::Navigated).ok();
            });

        window.on_window_should_close(cx, move |_, _| {
            events.try_send(LoginEvent::Closed).ok();
            true
        });

        let webview = WebView::build(builder, window, cx)
            .inspect_err(|err| tracing::error!(%err, "Failed to build the login webview"))
            .ok()
            .map(|webview| cx.new(|_| webview));

        Self { webview }
    }
}

impl Render for LoginWindow {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().children(self.webview.clone())
    }
}

/// The credentials kept on disk, in the shape Hyperion keeps them in the
/// keyring.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct TwitchAuth {
    access_token: String,
    integrity: Option<Integrity>,
}

#[derive(Clone, Copy)]
struct OpenLoginWindow(AnyWindowHandle);

impl Global for OpenLoginWindow {}

pub async fn log_in(host: AnyWindowHandle, cx: &mut AsyncApp) -> Result<()> {
    let Some(access_token) = wait_for_auth_token(cx).await? else {
        tracing::info!("Login window closed without logging in");
        return Ok(());
    };

    let validated = {
        let access_token = access_token.clone();
        cx.background_spawn(async move { validate(&access_token) })
            .await?
    };

    let mut auth = TwitchAuth {
        access_token,
        integrity: None,
    };

    let path = store_credentials(auth.clone(), cx).await?;

    tracing::info!(
        login = %validated.login,
        user_id = %validated.user_id,
        path = %path.display(),
        "Stored credentials"
    );

    match fetch_integrity(host, &auth.access_token, cx).await {
        Ok(integrity) => {
            auth.integrity = Some(integrity);

            match store_credentials(auth, cx).await {
                Ok(_) => tracing::info!("Stored integrity token"),
                Err(err) => tracing::error!("Failed to store the integrity token: {err:#}"),
            }
        }
        Err(err) => tracing::warn!("Failed to fetch the integrity token: {err:#}"),
    }

    Ok(())
}

pub fn focus_login_window(cx: &mut App) {
    if let Some(OpenLoginWindow(window)) = cx.try_global::<OpenLoginWindow>().copied() {
        window
            .update(cx, |_, window, _| window.activate_window())
            .ok();
    }
}

async fn wait_for_auth_token(cx: &mut AsyncApp) -> Result<Option<String>> {
    let (events_tx, events) = channel::unbounded();

    let (window, view) = cx
        .update(|cx| {
            gpui_kit::open_window(login_window_options(cx), cx, move |window, cx| {
                cx.new(|cx| LoginWindow::new(events_tx, window, cx))
            })
        })
        .await?;

    // Only a weak handle, so closing the window drops the webview
    let webview = view.read_with(cx, |view, _| view.webview.as_ref().map(Entity::downgrade));
    drop(view);

    let Some(webview) = webview else {
        close_window(window, cx);
        bail!("Failed to open the login window");
    };

    cx.update(|cx| cx.set_global(OpenLoginWindow(window)));
    let token = read_auth_cookie(&webview, &events, cx).await;
    cx.update(|cx| cx.remove_global::<OpenLoginWindow>());

    close_window(window, cx);

    token
}

async fn read_auth_cookie(
    webview: &WeakEntity<WebView>,
    events: &Receiver<LoginEvent>,
    cx: &mut AsyncApp,
) -> Result<Option<String>> {
    while let Ok(LoginEvent::Navigated) = events.recv().await {
        // Read here rather than in the page load handler, since reading
        // cookies from an event handler deadlocks on Windows
        let cookies =
            match webview.read_with(cx, |webview, _| webview.cookies_for_url(COOKIE_URL))? {
                Ok(cookies) => cookies,
                Err(err) => {
                    tracing::error!(%err, "Failed to read the login window's cookies");
                    continue;
                }
            };

        if let Some(cookie) = cookies.into_iter().find(|c| c.name() == "auth-token") {
            return Ok(Some(cookie.value().to_owned()));
        }
    }

    Ok(None)
}

fn login_window_options(cx: &App) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(500.), px(500.)),
            cx,
        ))),
        titlebar: Some(TitlebarOptions {
            title: Some("Twitch Login".into()),
            ..Default::default()
        }),
        is_resizable: false,
        ..Default::default()
    }
}

fn close_window(window: AnyWindowHandle, cx: &mut AsyncApp) {
    // Only fails if the user already closed it
    window
        .update(cx, |_, window, _| window.remove_window())
        .ok();
}

async fn store_credentials(auth: TwitchAuth, cx: &AsyncApp) -> Result<PathBuf> {
    cx.background_spawn(async move { write_credentials(&auth) })
        .await
        .context("Failed to store the credentials")
}

fn write_credentials(auth: &TwitchAuth) -> Result<PathBuf> {
    let dir = dirs::data_dir()
        .context("No data directory on this platform")?
        .join(APP_ID);

    fs::create_dir_all(&dir)?;

    let path = dir.join("auth.json");
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(true);

    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);

    options
        .open(&path)?
        .write_all(&serde_json::to_vec_pretty(auth)?)?;

    Ok(path)
}

fn validate(access_token: &str) -> Result<ValidatedToken> {
    let response = reqwest::blocking::Client::builder()
        .timeout(HTTP_TIMEOUT)
        .build()?
        .get(VALIDATE_URL)
        .header("Authorization", format!("OAuth {access_token}"))
        .send()
        .context("Couldn't reach Twitch to validate the access token")?;

    if response.status() == reqwest::StatusCode::UNAUTHORIZED {
        bail!("Twitch rejected the access token");
    }

    Ok(response.error_for_status()?.json()?)
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Integrity {
    token: String,
    device_id: String,
    expiration: i64,
}

async fn fetch_integrity(
    host: AnyWindowHandle,
    access_token: &str,
    cx: &mut AsyncApp,
) -> Result<Integrity> {
    let (loaded_tx, loaded) = channel::unbounded();

    let builder = WebViewBuilder::new()
        .with_url(INTEGRITY_PAGE_URL)
        .with_visible(false)
        .with_on_page_load_handler(move |event, _| {
            if let PageLoadEvent::Finished = event {
                loaded_tx.try_send(()).ok();
            }
        });

    let webview = host.update(cx, |_, window, cx| {
        WebView::build(builder, window, cx).map(|webview| cx.new(|_| webview))
    })??;

    timeout(cx, INTEGRITY_PAGE_LOAD_TIMEOUT, loaded.recv())
        .await
        .context("Timed out waiting for the integrity page to load")??;

    eval(&webview, &integrity_script(access_token)?, cx).await?;

    let poll = async {
        loop {
            cx.background_executor()
                .timer(INTEGRITY_POLL_INTERVAL)
                .await;

            let value = eval(&webview, "window.__hyperionIntegrity", cx).await?;

            if !value.is_empty() && value != "null" {
                return anyhow::Ok(serde_json::from_str::<IntegrityResult>(&value)?);
            }
        }
    };

    let result = timeout(cx, INTEGRITY_REQUEST_TIMEOUT, poll)
        .await
        .context("Timed out waiting for the integrity token")??;

    if let Some(error) = result.error {
        bail!("Integrity request failed: {error}");
    }

    Ok(Integrity {
        token: result.token.context("No integrity token in the response")?,
        device_id: result.device_id,
        expiration: result.expiration.context("No expiration in the response")? as i64,
    })
}

async fn eval(webview: &Entity<WebView>, js: &str, cx: &AsyncApp) -> Result<String> {
    let (tx, rx) = channel::bounded(1);

    webview.read_with(cx, |webview, _| {
        webview.evaluate_script_with_callback(js, move |value| {
            tx.try_send(value).ok();
        })
    })?;

    rx.recv()
        .await
        .map_err(|_| anyhow!("The webview dropped the script result"))
}

async fn timeout<T>(
    cx: &AsyncApp,
    duration: Duration,
    future: impl Future<Output = T>,
) -> Option<T> {
    let timer = cx.background_executor().timer(duration);

    smol::future::or(async { Some(future.await) }, async {
        timer.await;
        None
    })
    .await
}

fn integrity_script(access_token: &str) -> Result<String> {
    let client_id_header = serde_json::to_string(CLIENT_ID)?;
    let auth_header = serde_json::to_string(&format!("OAuth {access_token}"))?;

    Ok(format!(
        r#"(() => {{
                window.__hyperionIntegrity = null;

                (async () => {{
                    const bytes = new Uint8Array(16);
                    crypto.getRandomValues(bytes);

                    const deviceId = Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("");

                    try {{
                        const res = await fetch("https://gql.twitch.tv/integrity", {{
                            method: "POST",
                            headers: {{
                                "Client-Id": {client_id_header},
                                "X-Device-Id": deviceId,
                                "Authorization": {auth_header},
                            }}
                        }});

                        if (!res.ok) {{
                            throw new Error(`integrity request failed with status ${{res.status}}`);
                        }}

                        const data = await res.json();

                        window.__hyperionIntegrity = {{
                            deviceId,
                            token: data.token,
                            expiration: data.expiration
                        }};
                    }} catch (err) {{
                        window.__hyperionIntegrity = {{ deviceId, error: String(err) }};
                    }}
                }})();
            }})();"#
    ))
}
