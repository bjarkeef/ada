//! Signing in with Google and calling the Gmail API. Tokens stay on this side and never reach the window.

use crate::{
    error::{Error, Result},
    mail::{Body, GmailMessage, GmailThread},
    secrets::Secrets,
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use rand::RngCore;
use reqwest::{RequestBuilder, StatusCode};
use serde::{Deserialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::atomic::{AtomicUsize, Ordering},
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::Mutex,
    time::{sleep, timeout},
};
use url::Url;

/// Read mail and change labels. Google has no narrower scope that allows archiving.
const SCOPE: &str = "https://www.googleapis.com/auth/gmail.modify";
/// A hidden folder in the person's Drive that only Ada sees. Nothing else in Drive opens up with it.
const DRIVE: &str = "https://www.googleapis.com/auth/drive.appdata";
const SHARED: &str = "ada.json";
/// Google allows each person 6,000 units a minute, and what it refuses counts too. Staying just under it means
/// waiting a moment now and then instead of being refused over and over.
const LIMIT: u32 = 5_300;
/// A mail someone just opened may use the last bit too, so it never queues behind lists and searches.
const URGENT: u32 = 5_900;
/// Work nobody is waiting for ends here, which leaves the rest for what the person does.
const BACKGROUND: u32 = 4_000;
const MINUTE: Duration = Duration::from_secs(60);
/// A large file on a slow connection.
const FILE_LIMIT: Duration = Duration::from_secs(900);
const SIGN_IN_LIMIT: Duration = Duration::from_secs(300);

pub struct Endpoints {
    pub auth: String,
    pub token: String,
    pub revoke: String,
    pub api: String,
    pub drive: String,
}

impl Default for Endpoints {
    fn default() -> Self {
        Self {
            auth: "https://accounts.google.com/o/oauth2/v2/auth".into(),
            token: "https://oauth2.googleapis.com/token".into(),
            revoke: "https://oauth2.googleapis.com/revoke".into(),
            api: "https://gmail.googleapis.com/gmail/v1/users/me".into(),
            drive: "https://www.googleapis.com".into(),
        }
    }
}

impl Endpoints {
    /// Everything on one local address, for tests and for running the app without Google.
    #[cfg(any(test, debug_assertions))]
    pub fn local(base: &str) -> Self {
        Self {
            auth: format!("{base}/auth"),
            token: format!("{base}/token"),
            revoke: format!("{base}/revoke"),
            api: format!("{base}/gmail"),
            drive: base.into(),
        }
    }
}

pub struct Client {
    pub id: String,
    pub secret: String,
}

struct Access {
    token: String,
    until: Instant,
}

#[derive(Deserialize)]
struct TokenReply {
    access_token: String,
    expires_in: u64,
    refresh_token: Option<String>,
    #[serde(default)]
    scope: String,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct TokenError {
    error: String,
    error_description: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Profile {
    pub email_address: String,
    pub history_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ThreadList {
    #[serde(default)]
    threads: Vec<ThreadId>,
    next_page_token: Option<String>,
}

/// The headers Ada needs when it does not ask for whole messages.
const HEADERS: &[(&str, &str)] = &[
    ("metadataHeaders", "From"),
    ("metadataHeaders", "To"),
    ("metadataHeaders", "Cc"),
    ("metadataHeaders", "Subject"),
];

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MessageList {
    #[serde(default)]
    messages: Vec<InInbox>,
    next_page_token: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InInbox {
    pub id: String,
    pub thread_id: String,
}

#[derive(Deserialize)]
struct ThreadId {
    id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct HistoryPage {
    #[serde(default)]
    history: Vec<HistoryItem>,
    next_page_token: Option<String>,
    history_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", default)]
#[derive(Default)]
struct HistoryItem {
    messages: Vec<HistoryMessage>,
    messages_added: Vec<HistoryChange>,
    labels_added: Vec<HistoryChange>,
}

#[derive(Deserialize)]
struct HistoryChange {
    message: HistoryMessage,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct HistoryMessage {
    thread_id: String,
    #[serde(default)]
    label_ids: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GmailLabel {
    pub id: String,
    pub name: String,
    #[serde(default, rename = "type")]
    pub kind: String,
}

#[derive(Deserialize)]
struct LabelList {
    #[serde(default)]
    labels: Vec<GmailLabel>,
}

/// A file in the hidden folder. `md5_checksum` changes with its contents.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SharedFile {
    pub id: String,
    #[serde(default)]
    pub md5_checksum: String,
}

#[derive(Deserialize)]
struct SharedFiles {
    files: Vec<SharedFile>,
}

pub struct Changes {
    /// Thread id, and whether it now has something in the inbox.
    pub threads: HashMap<String, bool>,
    pub history_id: String,
}

pub struct Google {
    http: reqwest::Client,
    pub at: Endpoints,
    access: Mutex<Option<Access>>,
    /// What was used in the last minute, oldest first.
    used: std::sync::Mutex<VecDeque<(Instant, u32)>>,
    /// How many calls are waiting for Google's limit right now.
    waiting: AtomicUsize,
}

fn random() -> String {
    let mut bytes = [0u8; 32];
    rand::rng().fill_bytes(&mut bytes);
    URL_SAFE_NO_PAD.encode(bytes)
}

impl Google {
    pub fn new(at: Endpoints) -> Self {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(60))
            .connect_timeout(Duration::from_secs(10))
            .build()
            .expect("the HTTP client has fixed settings");
        Self {
            http,
            at,
            access: Mutex::new(None),
            used: Default::default(),
            waiting: Default::default(),
        }
    }

    /// Notes `cost` as used, or says how long until there is room for it.
    fn spend(&self, cost: u32, limit: u32, now: Instant) -> std::result::Result<(), Duration> {
        let mut used = self.used.lock().unwrap();
        while used.front().is_some_and(|(at, _)| now.duration_since(*at) >= MINUTE) {
            used.pop_front();
        }
        let mut left: u32 = used.iter().map(|(_, c)| c).sum();
        if left + cost <= limit {
            used.push_back((now, cost));
            return Ok(());
        }
        for (at, c) in used.iter() {
            left -= c;
            if left + cost <= limit {
                return Err((*at + MINUTE).duration_since(now));
            }
        }
        Err(MINUTE)
    }

    /// Whether something waits because of Google's limit.
    pub fn is_held_up(&self) -> bool {
        self.waiting.load(Ordering::Relaxed) > 0
    }

    async fn hold(&self, wait: Duration) {
        // Also counts down when the call is dropped, such as a search that a newer one replaced.
        struct Held<'a>(&'a AtomicUsize);
        impl Drop for Held<'_> {
            fn drop(&mut self) {
                self.0.fetch_sub(1, Ordering::Relaxed);
            }
        }
        self.waiting.fetch_add(1, Ordering::Relaxed);
        let _held = Held(&self.waiting);
        sleep(wait).await;
    }

    /// Runs the whole sign-in and returns the refresh token, and whether the hidden folder may be used. `open` shows a page in the browser.
    pub async fn sign_in(&self, client: &Client, open: impl FnOnce(&str) -> Result<()>) -> Result<(String, bool)> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let redirect = format!("http://127.0.0.1:{}", listener.local_addr()?.port());
        let (state, verifier) = (random(), random());
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));

        let mut page = Url::parse(&self.at.auth).map_err(|e| Error::Internal(e.to_string()))?;
        page.query_pairs_mut()
            .append_pair("client_id", &client.id)
            .append_pair("redirect_uri", &redirect)
            .append_pair("response_type", "code")
            .append_pair("scope", &format!("{SCOPE} {DRIVE}"))
            .append_pair("code_challenge", &challenge)
            .append_pair("code_challenge_method", "S256")
            .append_pair("state", &state)
            .append_pair("access_type", "offline")
            .append_pair("prompt", "consent");
        open(page.as_str())?;

        let code = timeout(SIGN_IN_LIMIT, wait_for_code(&listener, &state))
            .await
            .map_err(|_| Error::Google("Sign-in took too long. Try again.".into()))??;

        let reply = self
            .token(&[
                ("client_id", &client.id),
                ("client_secret", &client.secret),
                ("code", &code),
                ("code_verifier", &verifier),
                ("grant_type", "authorization_code"),
                ("redirect_uri", &redirect),
            ])
            .await?;
        // Google lets people untick single permissions.
        let granted = |scope| reply.scope.split(' ').any(|s| s == scope);
        if !granted(SCOPE) {
            return Err(Error::Google(
                "Ada needs permission to read and archive your mail. Sign in again and leave the box ticked.".into(),
            ));
        }
        let refresh = reply
            .refresh_token
            .clone()
            .ok_or_else(|| Error::Google("Google did not return a lasting sign-in. Try again.".into()))?;
        self.remember(&reply).await;
        Ok((refresh, granted(DRIVE)))
    }

    async fn remember(&self, reply: &TokenReply) -> String {
        *self.access.lock().await = Some(Access {
            token: reply.access_token.clone(),
            until: Instant::now() + Duration::from_secs(reply.expires_in.saturating_sub(60)),
        });
        reply.access_token.clone()
    }

    pub async fn forget(&self) {
        *self.access.lock().await = None;
    }

    async fn token(&self, form: &[(&str, &str)]) -> Result<TokenReply> {
        let r = self.http.post(&self.at.token).form(form).send().await?;
        if r.status().is_success() {
            return Ok(r.json().await?);
        }
        if r.status().is_server_error() {
            return Err(Error::Offline);
        }
        let e: TokenError = r.json().await.unwrap_or_default();
        Err(match e.error.as_str() {
            "invalid_grant" => Error::SignedOut,
            "invalid_client" => Error::Google("Google does not recognise this key. Check the file you chose.".into()),
            _ => Error::Google(format!(
                "Google refused the sign-in: {} {}",
                e.error, e.error_description
            )),
        })
    }

    async fn access(&self, client: &Client, secrets: &Secrets) -> Result<String> {
        if let Some(a) = &*self.access.lock().await
            && a.until > Instant::now()
        {
            return Ok(a.token.clone());
        }
        let refresh = secrets.get("refresh-token").await?.ok_or(Error::SignedOut)?;
        let reply = self
            .token(&[
                ("client_id", &client.id),
                ("client_secret", &client.secret),
                ("refresh_token", &refresh),
                ("grant_type", "refresh_token"),
            ])
            .await?;
        Ok(self.remember(&reply).await)
    }

    pub async fn revoke(&self, refresh: &str) {
        // Best effort: signing out must work offline too.
        let _ = self
            .http
            .post(&self.at.revoke)
            .timeout(Duration::from_secs(5))
            .form(&[("token", refresh)])
            .send()
            .await;
    }

    pub fn session<'a>(&'a self, client: &'a Client, secrets: &'a Secrets) -> Session<'a> {
        Session {
            google: self,
            client,
            secrets,
            limit: LIMIT,
            waits: true,
        }
    }
}

/// Gmail calls on behalf of the signed-in account.
pub struct Session<'a> {
    google: &'a Google,
    client: &'a Client,
    secrets: &'a Secrets,
    limit: u32,
    waits: bool,
}

impl Session<'_> {
    /// For what someone is looking at right now.
    pub fn urgent(mut self) -> Self {
        self.limit = URGENT;
        self
    }

    /// For work nobody is waiting for. Where others wait, this gives up with `Error::Busy`.
    pub fn background(mut self) -> Self {
        self.limit = BACKGROUND;
        self.waits = false;
        self
    }

    /// `cost` is what Google's quota page lists for the call.
    async fn call<T: DeserializeOwned>(
        &self,
        cost: u32,
        build: impl Fn(&reqwest::Client, &str) -> RequestBuilder,
    ) -> Result<T> {
        let build = |http: &reqwest::Client| build(http, &self.google.at.api);
        Ok(self.ask("Gmail", cost, build).await?.json().await?)
    }

    /// Drive has a limit of its own, which Ada never comes near.
    async fn drive(&self, build: impl Fn(&reqwest::Client, &str) -> RequestBuilder) -> Result<reqwest::Response> {
        let build = |http: &reqwest::Client| build(http, &self.google.at.drive);
        self.ask("Google Drive", 0, build).await
    }

    async fn ask(
        &self,
        name: &str,
        cost: u32,
        build: impl Fn(&reqwest::Client) -> RequestBuilder,
    ) -> Result<reqwest::Response> {
        let mut renewed = false;
        let mut wait = Duration::from_millis(if cfg!(test) { 1 } else { 1000 });
        for attempt in 0.. {
            while cost > 0
                && let Err(wait) = self.google.spend(cost, self.limit, Instant::now())
            {
                if !self.waits {
                    return Err(Error::Busy);
                }
                self.google.hold(wait).await;
            }
            let token = self.google.access(self.client, self.secrets).await?;
            let r = build(&self.google.http).bearer_auth(token).send().await?;
            let status = r.status();
            if status.is_success() {
                return Ok(r);
            }
            if status == StatusCode::UNAUTHORIZED {
                if renewed {
                    return Err(Error::SignedOut);
                }
                renewed = true;
                self.google.forget().await;
                continue;
            }
            let body = r.text().await.unwrap_or_default();
            if status == StatusCode::FORBIDDEN
                && (body.contains("accessNotConfigured") || body.contains("SERVICE_DISABLED"))
            {
                return Err(Error::Google(format!(
                    "The {name} API is not turned on for your Google key yet. Turn it on, wait a minute and try again."
                )));
            }
            // Google also reports its speed limit as 403. Another computer can have used it up. All tries together last
            // longer than the minute it covers.
            let limited = status == StatusCode::TOO_MANY_REQUESTS
                || (status == StatusCode::FORBIDDEN && body.to_lowercase().contains("ratelimit"));
            if limited && !self.waits {
                return Err(Error::Busy);
            }
            let busy = limited || status.is_server_error();
            if !busy || !self.waits || attempt >= 11 {
                return Err(Error::Status(status.as_u16()));
            }
            self.google.hold(wait).await;
            wait = (wait * 2).min(Duration::from_secs(8));
        }
        unreachable!("the loop only ends by returning")
    }

    pub async fn profile(&self) -> Result<Profile> {
        self.call(1, |http, api| http.get(format!("{api}/profile"))).await
    }

    /// Conversations that match, newest first, and whether there are more. This is Gmail's own search, so everything
    /// that works in its search box works here.
    pub async fn search(&self, words: &str, count: u32) -> Result<(Vec<String>, bool)> {
        let count = count.to_string();
        let list: ThreadList = self
            .call(10, |http, api| {
                http.get(format!("{api}/threads"))
                    .query(&[("maxResults", count.as_str()), ("q", words)])
            })
            .await?;
        let ids = list.threads.into_iter().map(|t| t.id).collect();
        Ok((ids, list.next_page_token.is_some()))
    }

    /// The first `count` inbox conversations that are not in `skip`, newest first, each with its newest inbox
    /// message, and whether there are more. Listing is cheap, and starting from the top each time stays right when
    /// mail came or went in between.
    pub async fn inbox(&self, skip: &HashSet<String>, count: usize) -> Result<(Vec<InInbox>, bool)> {
        let mut seen = HashSet::new();
        let mut found = vec![];
        let mut page: Option<String> = None;
        loop {
            let list: MessageList = self
                .call(5, |http, api| {
                    let mut query = vec![("labelIds", "INBOX"), ("maxResults", "500")];
                    query.extend(page.as_deref().map(|p| ("pageToken", p)));
                    http.get(format!("{api}/messages")).query(&query)
                })
                .await?;
            for m in list.messages {
                if !skip.contains(&m.thread_id) && seen.insert(m.thread_id.clone()) {
                    found.push(m);
                }
            }
            page = list.next_page_token;
            if page.is_none() || found.len() > count {
                let more = page.is_some() || found.len() > count;
                found.truncate(count);
                return Ok((found, more));
            }
        }
    }

    /// The headers and first words of one message, the cheapest way to get a line for the list.
    pub async fn first_words(&self, message: &str) -> Result<GmailMessage> {
        self.call(20, |http, api| {
            http.get(format!("{api}/messages/{message}"))
                .query(&[("format", "metadata")])
                .query(HEADERS)
        })
        .await
    }

    /// Without `whole` only the headers and first words come along, at a third of the cost against Google's limit.
    pub async fn thread(&self, id: &str, whole: bool) -> Result<GmailThread> {
        self.call(if whole { 120 } else { 40 }, |http, api| {
            let ask = http.get(format!("{api}/threads/{id}"));
            if whole {
                ask.query(&[("format", "full")])
            } else {
                ask.query(&[("format", "metadata")]).query(HEADERS)
            }
        })
        .await
    }

    pub async fn message(&self, id: &str) -> Result<GmailMessage> {
        self.call(60, |http, api| {
            http.get(format!("{api}/messages/{id}")).query(&[("format", "full")])
        })
        .await
    }

    pub async fn attachment(&self, message: &str, id: &str) -> Result<Body> {
        self.call(20, |http, api| {
            http.get(format!("{api}/messages/{message}/attachments/{id}"))
                .timeout(FILE_LIMIT)
        })
        .await
    }

    pub async fn set_label(&self, thread: &str, label: &str, on: bool) -> Result<()> {
        let change = if on { "addLabelIds" } else { "removeLabelIds" };
        let body = serde_json::json!({ change: [label] });
        let _: serde_json::Value = self
            .call(10, |http, api| {
                http.post(format!("{api}/threads/{thread}/modify")).json(&body)
            })
            .await?;
        Ok(())
    }

    /// Stars one message, the way Gmail's own star does. A whole conversation would get a star on every message.
    pub async fn star(&self, message: &str) -> Result<()> {
        let body = serde_json::json!({"addLabelIds": ["STARRED"]});
        let _: serde_json::Value = self
            .call(5, |http, api| {
                http.post(format!("{api}/messages/{message}/modify")).json(&body)
            })
            .await?;
        Ok(())
    }

    /// The labels the person made.
    pub async fn labels(&self) -> Result<Vec<GmailLabel>> {
        let list: LabelList = self.call(1, |http, api| http.get(format!("{api}/labels"))).await?;
        Ok(list.labels.into_iter().filter(|l| l.kind == "user").collect())
    }

    pub async fn make_label(&self, name: &str) -> Result<GmailLabel> {
        let body = serde_json::json!({ "name": name });
        self.call(5, |http, api| http.post(format!("{api}/labels")).json(&body))
            .await
    }

    /// What Ada keeps in the hidden folder. There can be two files when two computers started at the same moment.
    pub async fn shared_files(&self) -> Result<Vec<SharedFile>> {
        let list = self
            .drive(|http, drive| {
                http.get(format!("{drive}/drive/v3/files")).query(&[
                    ("spaces", "appDataFolder"),
                    ("q", &format!("name = '{SHARED}'")),
                    ("orderBy", "createdTime"),
                    ("fields", "files(id,md5Checksum)"),
                ])
            })
            .await?;
        Ok(list.json::<SharedFiles>().await?.files)
    }

    pub async fn read_shared(&self, id: &str) -> Result<String> {
        let file = self
            .drive(|http, drive| {
                http.get(format!("{drive}/drive/v3/files/{id}"))
                    .query(&[("alt", "media")])
            })
            .await?;
        Ok(file.text().await?)
    }

    pub async fn make_shared(&self) -> Result<SharedFile> {
        let body = serde_json::json!({"name": SHARED, "parents": ["appDataFolder"], "mimeType": "application/json"});
        let made = self
            .drive(|http, drive| http.post(format!("{drive}/drive/v3/files")).json(&body))
            .await?;
        Ok(made.json().await?)
    }

    pub async fn write_shared(&self, id: &str, text: &str) -> Result<SharedFile> {
        let written = self
            .drive(|http, drive| {
                http.patch(format!("{drive}/upload/drive/v3/files/{id}"))
                    .query(&[("uploadType", "media"), ("fields", "id,md5Checksum")])
                    .header("content-type", "application/json")
                    .body(text.to_string())
            })
            .await?;
        Ok(written.json().await?)
    }

    /// What changed since `from`. `Error::Status(404)` means Gmail no longer remembers that far back.
    pub async fn changes(&self, from: &str) -> Result<Changes> {
        let mut threads = HashMap::new();
        let mut page: Option<String> = None;
        loop {
            let reply: HistoryPage = self
                .call(2, |http, api| {
                    let mut query = vec![("startHistoryId", from), ("maxResults", "500")];
                    if let Some(p) = &page {
                        query.push(("pageToken", p));
                    }
                    http.get(format!("{api}/history")).query(&query)
                })
                .await?;
            for item in reply.history {
                for m in item.messages {
                    threads.entry(m.thread_id).or_insert(false);
                }
                for c in item.messages_added.into_iter().chain(item.labels_added) {
                    let inbox = c.message.label_ids.iter().any(|l| l == "INBOX");
                    *threads.entry(c.message.thread_id).or_insert(false) |= inbox;
                }
            }
            page = reply.next_page_token;
            if page.is_none() {
                return Ok(Changes {
                    threads,
                    history_id: reply.history_id,
                });
            }
        }
    }
}

/// Answers the browser until Google's redirect arrives. Browsers also open spare connections and ask for icons.
async fn wait_for_code(listener: &TcpListener, state: &str) -> Result<String> {
    loop {
        let (mut stream, _) = listener.accept().await?;
        let Ok(Some(path)) = timeout(Duration::from_secs(2), request_path(&mut stream)).await else {
            continue;
        };
        let Ok(url) = Url::parse(&format!("http://127.0.0.1{path}")) else {
            continue;
        };
        let query: HashMap<_, _> = url.query_pairs().into_owned().collect();
        if query.get("state").map(String::as_str) != Some(state) {
            answer(&mut stream, "404 Not Found", "Nothing here", "").await;
            continue;
        }
        if let Some(code) = query.get("code") {
            answer(
                &mut stream,
                "200 OK",
                "You are signed in",
                "Close this tab and go back to Ada.",
            )
            .await;
            return Ok(code.clone());
        }
        answer(
            &mut stream,
            "200 OK",
            "Sign-in stopped",
            "Close this tab and go back to Ada.",
        )
        .await;
        return Err(match query.get("error").map(String::as_str) {
            Some("access_denied") | None => Error::Cancelled,
            Some(e) => Error::Google(format!("Google refused the sign-in: {e}")),
        });
    }
}

async fn request_path(stream: &mut TcpStream) -> Option<String> {
    let mut data = Vec::new();
    let mut chunk = [0u8; 2048];
    while !data.windows(4).any(|w| w == b"\r\n\r\n") {
        let n = stream.read(&mut chunk).await.ok()?;
        if n == 0 || data.len() > 32 * 1024 {
            return None;
        }
        data.extend_from_slice(&chunk[..n]);
    }
    let line = data.split(|b| *b == b'\r').next()?;
    let mut words = std::str::from_utf8(line).ok()?.split(' ');
    (words.next()? == "GET").then(|| words.next().map(String::from))?
}

async fn answer(stream: &mut TcpStream, status: &str, title: &str, text: &str) {
    let page = format!(
        "<!doctype html><html lang=en><meta charset=utf-8><title>Ada</title><style>\
         :root{{color-scheme:light dark}}body{{margin:0;min-height:100vh;display:grid;place-content:center;text-align:center;\
         font:16px/26px system-ui;background:light-dark(#f3f4f5,#08090a);color:light-dark(#121517,#f2f4f5)}}\
         h1{{margin:0;font-size:30px;line-height:36px;font-weight:600}}p{{margin:8px 0 0;opacity:.75}}</style>\
         <h1>{title}</h1><p>{text}</p></html>"
    );
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\n\
         Referrer-Policy: no-referrer\r\nConnection: close\r\n\r\n",
        page.len()
    );
    let _ = stream.write_all((head + &page).as_bytes()).await;
    let _ = stream.shutdown().await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stays_under_the_limit_and_leaves_room() {
        let google = Google::new(Endpoints::default());
        let start = Instant::now();
        for _ in 0..33 {
            google.spend(120, LIMIT, start).unwrap();
        }
        google.spend(120, LIMIT, start + Duration::from_secs(10)).unwrap();
        assert!(google.spend(20, BACKGROUND, start + Duration::from_secs(10)).is_err());
        google.spend(1_200, LIMIT, start + Duration::from_secs(10)).unwrap();
        // 5,280 are used. The first ones come free a minute after the start.
        let now = start + Duration::from_secs(20);
        assert_eq!(google.spend(40, LIMIT, now), Err(Duration::from_secs(40)));
        assert_eq!(google.spend(120, URGENT, now), Ok(()));
        assert_eq!(google.spend(120, LIMIT, start + MINUTE), Ok(()));
    }
}
