//! One signed-in Gmail account: its local copy, its sign-in and the sync between the two.

use crate::{
    error::{Error, Result},
    files,
    google::{Client, Google, InInbox, Session},
    mail::{self, GmailThread, Thread},
    secrets::Secrets,
    store::{Conversation, Row, Rows, Store},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use futures::{Stream, StreamExt, TryStreamExt, stream};
use serde::Serialize;
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use tokio::{
    sync::{Mutex, oneshot},
    time::sleep,
};

const FIRST_SYNC: usize = 50;
/// How many more the inbox gets each time you reach its end.
const OLDER: usize = 50;
/// They appear in steps of this many, so the first ones show at once.
const STEP: usize = 10;
/// The background brings in older mail until the inbox is this long. Beyond that, scrolling does.
const AHEAD: usize = 500;
/// Until it is this long, the lines come before any texts, since scrolling is what shows their absence.
const LINES_FIRST: usize = 200;
/// More new conversations than this get their first words now and their text later.
const FEW: usize = 10;
const AT_ONCE: usize = 6;
/// How long the background rests when it reaches Google's limit.
const PAUSE: Duration = Duration::from_secs(5);
/// The background stops for now after this many conversations that Google fails on.
const FAILURES: usize = 5;
/// Past this many changed conversations, starting over is cheaper than catching up.
const TOO_MANY: usize = 200;

pub struct Account {
    pub store: Store,
    google: Google,
    secrets: Secrets,
    /// Only one of sync, sending changes and signing out runs at a time.
    turn: Mutex<()>,
    /// Held by the one that works in the background. Holds what Google failed on, so that it does not block the rest.
    filling: Mutex<HashSet<String>>,
    signing_in: std::sync::Mutex<Option<oneshot::Sender<()>>>,
    searching: std::sync::Mutex<Option<oneshot::Sender<()>>>,
    opening: std::sync::Mutex<Option<oneshot::Sender<()>>>,
    /// Where files went since Ada started, by message and part, so that opening one twice does not save it twice.
    saved: std::sync::Mutex<HashMap<(String, String), PathBuf>>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub email: Option<String>,
    pub has_key: bool,
}

impl Account {
    pub fn new(store: Store, google: Google, secrets: Secrets) -> Self {
        Self {
            store,
            google,
            secrets,
            turn: Mutex::new(()),
            filling: Default::default(),
            signing_in: Default::default(),
            searching: Default::default(),
            opening: Default::default(),
            saved: Default::default(),
        }
    }

    pub fn status(&self) -> Result<Status> {
        Ok(Status {
            email: self.store.meta("email")?,
            has_key: self.store.meta("client-id")?.is_some(),
        })
    }

    async fn client(&self) -> Result<Client> {
        Ok(Client {
            id: self.store.meta("client-id")?.ok_or(Error::SignedOut)?,
            secret: self.secrets.get("client-secret").await?.ok_or(Error::SignedOut)?,
        })
    }

    /// Signs in with `key`, or with the key from last time. A second call replaces the first.
    pub async fn sign_in(&self, key: Option<(String, String)>, open: impl FnOnce(&str) -> Result<()>) -> Result<()> {
        let (stop, stopped) = oneshot::channel();
        *self.signing_in.lock().unwrap() = Some(stop);

        let client = match key {
            Some((id, secret)) => Client {
                id: id.trim().into(),
                secret: secret.trim().into(),
            },
            None => self.client().await?,
        };
        let refresh = tokio::select! {
            r = self.google.sign_in(&client, open) => r?,
            _ = stopped => return Err(Error::Cancelled),
        };

        let _turn = self.turn.lock().await;
        let profile = self.google.session(&client, &self.secrets).profile().await?;
        if self.store.meta("email")?.is_some_and(|e| e != profile.email_address) {
            self.store.wipe()?;
        }
        self.secrets.set("client-secret", client.secret).await?;
        self.secrets.set("refresh-token", refresh).await?;
        self.store.set_meta("client-id", &client.id)?;
        self.store.set_meta("email", &profile.email_address)
    }

    pub fn cancel_sign_in(&self) {
        self.signing_in.lock().unwrap().take();
    }

    /// Takes all mail, the sign-in and the key off this computer. Nothing in Gmail changes.
    pub async fn sign_out(&self) -> Result<()> {
        let _turn = self.turn.lock().await;
        if let Ok(client) = self.client().await {
            let _ = self.send_changes(&self.google.session(&client, &self.secrets)).await;
        }
        if let Ok(Some(refresh)) = self.secrets.get("refresh-token").await {
            self.google.revoke(&refresh).await;
        }
        self.google.forget().await;
        self.saved.lock().unwrap().clear();
        self.store.wipe()?;
        self.secrets.clear("refresh-token").await?;
        self.secrets.clear("client-secret").await
    }

    /// Tells Gmail about changes made here.
    pub async fn flush(&self) -> Result<()> {
        let _turn = self.turn.lock().await;
        let client = self.client().await?;
        self.send_changes(&self.google.session(&client, &self.secrets)).await
    }

    async fn send_changes(&self, gmail: &Session<'_>) -> Result<()> {
        for p in self.store.pending()? {
            match gmail.set_label(&p.thread, &p.label, p.on).await {
                Ok(()) => self.store.settle(p.seq)?,
                Err(Error::Status(404)) => self.store.remove(&p.thread)?,
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }

    /// Sends local changes, then brings in what is new. `progress` runs whenever something was saved, except that new
    /// mail comes in all at once when there is already a list to look at, so that the list moves only once.
    pub async fn sync(&self, progress: impl Fn()) -> Result<()> {
        let _turn = self.turn.lock().await;
        let client = self.client().await?;
        let gmail = self.google.session(&client, &self.secrets);
        self.send_changes(&gmail).await?;
        let empty = self.store.inbox()?.rows.is_empty();
        let each = || {
            if empty {
                progress();
            }
        };

        if let Some(from) = self.store.meta("history-id")? {
            match gmail.changes(&from).await {
                Ok(c) => {
                    let mut ids = vec![];
                    for (id, inbox) in c.threads {
                        if inbox || self.store.has(&id)? {
                            ids.push(id);
                        }
                    }
                    if ids.len() <= TOO_MANY {
                        let whole = ids.len() <= FEW;
                        self.fetch(&gmail, ids, whole, &each).await?;
                        progress();
                        return self.store.set_meta("history-id", &c.history_id);
                    }
                }
                Err(Error::Status(404)) => {}
                Err(e) => return Err(e),
            }
        }

        // The position is read before the mail, so anything arriving meanwhile is picked up next time.
        let position = gmail.profile().await?.history_id;
        let (newest, more) = gmail.inbox(&HashSet::new(), FIRST_SYNC).await?;
        // Only the first words. The whole text would use up Google's limit for a minute, and everything else would wait.
        self.lines(&gmail, &newest)
            .try_for_each(|(id, line)| {
                let each = &each;
                async move {
                    match line {
                        Some(t) => self.store.save(&t)?,
                        None => self.store.remove(id)?,
                    }
                    each();
                    Ok(())
                }
            })
            .await?;
        let ids: Vec<_> = newest.into_iter().map(|m| m.thread_id).collect();
        self.store.keep_only(&ids.iter().cloned().collect::<HashSet<_>>())?;
        self.store.clear_meta("inbox-from")?;
        self.store.extend_inbox(&ids, more)?;
        progress();
        self.store.set_meta("history-id", &position)
    }

    /// Gets older mail and missing text ready while nobody is waiting, as far as Google's limit allows.
    /// Goes on until all is done, with a pause whenever the limit is reached.
    pub async fn fill(&self, progress: impl Fn()) -> Result<()> {
        let Ok(mut failed) = self.filling.try_lock() else {
            return Ok(());
        };
        while self.fill_to_limit(&mut failed, &progress).await? {
            sleep(PAUSE).await;
        }
        Ok(())
    }

    /// Says whether it stopped at the limit with work left.
    async fn fill_to_limit(&self, failed: &mut HashSet<String>, progress: &impl Fn()) -> Result<bool> {
        let (mut lines, mut failures) = (true, 0);
        while failures < FAILURES {
            // Taken anew each round, so that anything the person does gets its turn in between.
            let _turn = self.turn.lock().await;
            let client = self.client().await?;
            let gmail = self.google.session(&client, &self.secrets).background();
            let inbox = self.store.inbox()?;
            let ahead = lines && inbox.more && inbox.rows.len() < AHEAD;
            if ahead {
                match self.extend(&gmail, STEP, progress).await {
                    Ok(()) if inbox.rows.len() < LINES_FIRST => continue,
                    Ok(()) => {}
                    Err(Error::Busy) => return Ok(true),
                    Err(e @ (Error::Offline | Error::SignedOut)) => return Err(e),
                    // The texts can still come.
                    Err(_) => lines = false,
                }
            }
            let unfinished = self.store.unfinished(failed.len() as u32 + 1)?;
            let Some(id) = unfinished.into_iter().find(|id| !failed.contains(id)) else {
                if ahead {
                    continue;
                }
                break;
            };
            match self.fetch(&gmail, vec![id.clone()], true, progress).await {
                Ok(()) => {}
                Err(Error::Busy) => return Ok(true),
                Err(e @ (Error::Offline | Error::SignedOut)) => return Err(e),
                Err(_) => {
                    failed.insert(id);
                    failures += 1;
                }
            }
        }
        Ok(false)
    }

    /// The line for each of `messages` in the inbox, with only the newest message of its conversation. Whether an older
    /// message is unread shows once the full text is here.
    fn lines<'a>(
        &'a self,
        gmail: &'a Session<'_>,
        messages: impl IntoIterator<Item = &'a InInbox>,
    ) -> impl Stream<Item = Result<(&'a str, Option<Thread>)>> {
        let messages: Vec<_> = messages.into_iter().collect();
        stream::iter(messages)
            .map(move |m| async move {
                let me = self.store.meta("email")?.unwrap_or_default();
                let id = m.thread_id.as_str();
                let line = match gmail.first_words(&m.id).await {
                    Ok(raw) => {
                        let messages = vec![raw];
                        mail::read_thread(
                            GmailThread {
                                id: id.into(),
                                messages,
                            },
                            &me,
                            false,
                        )
                    }
                    Err(Error::Status(404)) => None,
                    Err(e) => return Err(e),
                };
                if line.is_some() {
                    return Ok((id, line));
                }
                // That message was just deleted. The others in its conversation may still be there.
                match gmail.thread(id, false).await {
                    Ok(raw) => Ok((id, mail::read_thread(raw, &me, false))),
                    Err(Error::Status(404)) => Ok((id, None)),
                    Err(e) => Err(e),
                }
            })
            .buffered(AT_ONCE)
    }

    /// Whether something waits because of Google's limit.
    pub fn is_held_up(&self) -> bool {
        self.google.is_held_up()
    }

    async fn fetch(&self, gmail: &Session<'_>, ids: Vec<String>, whole: bool, progress: &impl Fn()) -> Result<()> {
        let me = self.store.meta("email")?.unwrap_or_default();
        let me = me.as_str();
        stream::iter(ids)
            .map(|id| async move {
                match gmail.thread(&id, whole).await {
                    Ok(raw) => Ok((id, mail::read_thread(raw, me, whole))),
                    Err(Error::Status(404)) => Ok((id, None)),
                    Err(e) => Err(e),
                }
            })
            .buffered(AT_ONCE)
            .try_for_each(|(id, thread)| async move {
                match thread {
                    Some(t) => self.store.save(&t)?,
                    None => self.store.remove(&id)?,
                }
                progress();
                Ok(())
            })
            .await
    }

    /// Saves the first words of conversations that are not here yet.
    async fn look_up(&self, gmail: &Session<'_>, ids: &[String]) -> Result<()> {
        let me = self.store.meta("email")?.unwrap_or_default();
        let me = me.as_str();
        let asked = Instant::now();
        let mut missing = vec![];
        for id in ids {
            if !self.store.has(id)? {
                missing.push(id.clone());
            }
        }
        stream::iter(missing)
            .map(|id| async move {
                match gmail.thread(&id, false).await {
                    Ok(raw) => Ok(mail::read_thread(raw, me, false)),
                    Err(Error::Status(404)) => Ok(None),
                    Err(e) => Err(e),
                }
            })
            .buffered(AT_ONCE)
            .try_for_each(|thread| async move { thread.map_or(Ok(()), |t| self.store.add(&t, me, asked)) })
            .await
    }

    /// Brings in the next stretch of older inbox mail.
    pub async fn older(&self, progress: impl Fn()) -> Result<()> {
        let _turn = self.turn.lock().await;
        let client = self.client().await?;
        self.extend(&self.google.session(&client, &self.secrets), OLDER, &progress)
            .await
    }

    async fn extend(&self, gmail: &Session<'_>, count: usize, progress: &impl Fn()) -> Result<()> {
        let here = self.store.inbox()?.rows.into_iter().map(|r| r.id).collect();
        let (next, more) = gmail.inbox(&here, count).await?;
        let me = self.store.meta("email")?.unwrap_or_default();
        let me = me.as_str();
        let asked = Instant::now();
        for step in next.chunks(STEP) {
            let mut missing = vec![];
            for m in step {
                if !self.store.has(&m.thread_id)? {
                    missing.push(m);
                }
            }
            self.lines(gmail, missing)
                .try_for_each(|(_, line)| async move { line.map_or(Ok(()), |t| self.store.add(&t, me, asked)) })
                .await?;
            let ids: Vec<_> = step.iter().map(|m| m.thread_id.clone()).collect();
            self.store.extend_inbox(&ids, true)?;
            progress();
        }
        if !more {
            self.store.extend_inbox(&[], false)?;
            progress();
        }
        Ok(())
    }

    /// Searches the whole mailbox at Gmail. A newer search ends the one before it.
    pub async fn search(&self, typed: &str, count: u32) -> Result<Rows> {
        let (stop, stopped) = oneshot::channel();
        *self.searching.lock().unwrap() = Some(stop);
        let find = async {
            let client = self.client().await?;
            let gmail = self.google.session(&client, &self.secrets);
            let (ids, more) = gmail.search(typed, count).await?;
            self.look_up(&gmail, &ids).await?;
            Ok(Rows {
                rows: self.store.rows(&ids)?,
                more,
            })
        };
        tokio::select! {
            found = find => found,
            _ = stopped => Err(Error::Cancelled),
        }
    }

    /// Searches the mail on this computer.
    pub fn search_saved(&self, typed: &str) -> Result<Vec<Row>> {
        self.store.search(typed, 50)
    }

    /// A conversation with its full text, from Gmail if it is not all here. Something found by a search can have been
    /// dropped again by a sync that started over. Opening another one ends this.
    pub async fn whole_conversation(&self, id: &str) -> Result<Option<Conversation>> {
        let (stop, stopped) = oneshot::channel();
        *self.opening.lock().unwrap() = Some(stop);
        let get = async {
            if !self.store.is_whole(id)? {
                let me = self.store.meta("email")?.unwrap_or_default();
                let client = self.client().await?;
                let gmail = self.google.session(&client, &self.secrets).urgent();
                let asked = Instant::now();
                match gmail.thread(id, true).await {
                    Ok(raw) => match mail::read_thread(raw, &me, true) {
                        Some(t) => self.store.add(&t, &me, asked)?,
                        None => self.store.remove(id)?,
                    },
                    Err(Error::Status(404)) => self.store.remove(id)?,
                    Err(e) => return Err(e),
                }
            }
            self.store.conversation(id)
        };
        tokio::select! {
            found = get => found,
            _ = stopped => Err(Error::Cancelled),
        }
    }

    async fn contents(&self, gmail: &Session<'_>, message: &str, part: &mail::Part) -> Result<Vec<u8>> {
        let missing = || Error::Google("Gmail did not hand over this file. Open the mail in Gmail to get it.".into());
        let data = match (&part.body.data, &part.body.attachment_id) {
            (Some(data), _) => mail::bytes(data),
            (None, Some(id)) => {
                let body = gmail.attachment(message, id).await?;
                body.data.as_deref().and_then(mail::bytes)
            }
            _ => None,
        };
        data.ok_or_else(missing)
    }

    /// Puts a file from a message in `folder`, once, and says where.
    pub async fn save_file(&self, message: &str, part: &str, folder: &Path) -> Result<PathBuf> {
        let key = (message.to_string(), part.to_string());
        if let Some(path) = self.saved_file(message, part) {
            return Ok(path);
        }
        let client = self.client().await?;
        let gmail = self.google.session(&client, &self.secrets).urgent();
        let mail = gmail.message(message).await?;
        let all = mail.payload.all();
        let found = all.iter().find(|p| p.part_id == part && !p.filename.is_empty());
        let found = found.ok_or_else(|| Error::Google("This file is no longer in Gmail.".into()))?;
        let contents = self.contents(&gmail, message, found).await?;
        let path = files::save(folder, &found.filename, &contents)?;
        self.saved.lock().unwrap().insert(key, path.clone());
        Ok(path)
    }

    /// Where a file was put earlier, if it is still there.
    pub fn saved_file(&self, message: &str, part: &str) -> Option<PathBuf> {
        let saved = self.saved.lock().unwrap();
        saved
            .get(&(message.to_string(), part.to_string()))
            .filter(|p| p.is_file())
            .cloned()
    }

    /// The pictures a message places in its text, ready to show, by the name the text uses for them.
    pub async fn pictures(&self, message: &str) -> Result<HashMap<String, String>> {
        let client = self.client().await?;
        let gmail = self.google.session(&client, &self.secrets).urgent();
        let mail = gmail.message(message).await?;
        let (mut found, mut problem) = (HashMap::new(), None);
        for part in mail.payload.placed_pictures() {
            // One that fails does not hide the others.
            match self.contents(&gmail, message, part).await {
                Ok(contents) => {
                    let kind = part.picture().unwrap_or_default();
                    let shown = format!("data:{kind};base64,{}", STANDARD.encode(contents));
                    found.insert(part.content_id().into(), shown);
                }
                Err(e) => problem = Some(e),
            }
        }
        if let (true, Some(e)) = (found.is_empty(), problem) {
            return Err(e);
        }
        Ok(found)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::google::Endpoints;
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use serde_json::json;
    use std::{collections::HashMap, sync::Arc};
    use url::Url;
    use wiremock::{
        Mock, MockServer, ResponseTemplate,
        matchers::{body_json, body_string_contains, method, path, query_param},
    };

    fn account(server: &MockServer) -> Account {
        Account::new(
            Store::in_memory(),
            Google::new(Endpoints::local(&server.uri())),
            Secrets::Memory(Arc::default()),
        )
    }

    fn ok(v: serde_json::Value) -> ResponseTemplate {
        ResponseTemplate::new(200).set_body_json(v)
    }

    fn token(scope: &str) -> ResponseTemplate {
        ok(json!({"access_token":"at","expires_in":3599,"refresh_token":"rt","scope":scope}))
    }

    fn thread(id: &str, labels: &[&str]) -> serde_json::Value {
        json!({"id":id,"messages":[{"id":format!("m{id}"),"labelIds":labels,"internalDate":"1","payload":
            {"mimeType":"text/plain","headers":[{"name":"From","value":"Sofie <s@x.dk>"},{"name":"Subject","value":id}],"body":{"data":"aGk"}}}]})
    }

    async fn on(server: &MockServer, verb: &str, at: &str, reply: ResponseTemplate) {
        Mock::given(method(verb))
            .and(path(at))
            .respond_with(reply)
            .mount(server)
            .await;
    }

    /// Plays the browser: follows Google's page back to Ada with the given answer.
    fn browser(answer: &'static str) -> impl FnOnce(&str) -> Result<()> {
        move |page| {
            let q: HashMap<_, _> = Url::parse(page).unwrap().query_pairs().into_owned().collect();
            assert_eq!(q["code_challenge_method"], "S256");
            let (back, state) = (q["redirect_uri"].clone(), q["state"].clone());
            tokio::spawn(async move {
                // A stranger without the right state is ignored.
                let wrong = reqwest::get(format!("{back}/?code=evil&state=nope")).await.unwrap();
                assert_eq!(wrong.status(), 404);
                reqwest::get(format!("{back}/?{answer}&state={state}")).await.unwrap();
            });
            Ok(())
        }
    }

    const MODIFY: &str = "https://www.googleapis.com/auth/gmail.modify";

    async fn signed_in(server: &MockServer) -> Account {
        on(server, "POST", "/token", token(MODIFY)).await;
        on(
            server,
            "GET",
            "/gmail/profile",
            ok(json!({"emailAddress":"me@x.dk","historyId":"10"})),
        )
        .await;
        let a = account(server);
        a.sign_in(Some((" id ".into(), "secret".into())), browser("code=good"))
            .await
            .unwrap();
        a
    }

    fn inbox(a: &Account) -> Vec<String> {
        let mut ids: Vec<_> = a.store.inbox().unwrap().rows.into_iter().map(|r| r.id).collect();
        ids.sort();
        ids
    }

    #[tokio::test]
    async fn signs_in_and_out() {
        let server = MockServer::start().await;
        let a = signed_in(&server).await;
        assert_eq!(a.status().unwrap().email.as_deref(), Some("me@x.dk"));
        assert_eq!(a.secrets.get("refresh-token").await.unwrap().as_deref(), Some("rt"));
        on(&server, "POST", "/revoke", ok(json!({}))).await;
        a.sign_out().await.unwrap();
        let s = a.status().unwrap();
        assert!(s.email.is_none() && !s.has_key);
        assert!(a.secrets.get("refresh-token").await.unwrap().is_none());
    }

    #[tokio::test]
    async fn refuses_a_sign_in_without_mail_permission() {
        let server = MockServer::start().await;
        on(&server, "POST", "/token", token("openid")).await;
        let a = account(&server);
        let r = a.sign_in(Some(("id".into(), "s".into())), browser("code=good")).await;
        assert!(matches!(r, Err(Error::Google(_))));
        let r = a
            .sign_in(Some(("id".into(), "s".into())), browser("error=access_denied"))
            .await;
        assert!(matches!(r, Err(Error::Cancelled)));
        assert!(a.status().unwrap().email.is_none());
    }

    #[tokio::test]
    async fn syncs_archives_and_catches_up() {
        let server = MockServer::start().await;
        let a = signed_in(&server).await;
        on(
            &server,
            "GET",
            "/gmail/messages",
            ok(json!({"messages":[{"id":"ma","threadId":"a"},{"id":"mb","threadId":"b"},{"id":"mb0","threadId":"b"},{"id":"mgone","threadId":"gone"},{"id":"mpart","threadId":"part"}]})),
        )
        .await;
        on(&server, "GET", "/gmail/messages/mgone", ResponseTemplate::new(404)).await;
        on(&server, "GET", "/gmail/threads/gone", ResponseTemplate::new(404)).await;
        // Only the newest message of this one was deleted.
        on(&server, "GET", "/gmail/messages/mpart", ResponseTemplate::new(404)).await;
        on(&server, "GET", "/gmail/threads/part", ok(thread("part", &["INBOX"]))).await;
        // The first try for "a" hits Google's speed limit.
        Mock::given(path("/gmail/messages/ma"))
            .respond_with(ResponseTemplate::new(403).set_body_string("rateLimitExceeded"))
            .up_to_n_times(1)
            .mount(&server)
            .await;
        for id in ["a", "b"] {
            on(
                &server,
                "GET",
                &format!("/gmail/messages/m{id}"),
                ok(thread(id, &["INBOX", "UNREAD"])["messages"][0].clone()),
            )
            .await;
        }
        a.sync(|| ()).await.unwrap();
        assert_eq!(inbox(&a), ["a", "b", "part"]);

        Mock::given(path("/gmail/threads/a/modify"))
            .and(body_json(json!({"removeLabelIds":["INBOX"]})))
            .respond_with(ok(json!({})))
            .expect(1)
            .mount(&server)
            .await;
        a.store.set_label("a", "INBOX", false).unwrap();
        assert_eq!(inbox(&a), ["b", "part"]);
        a.flush().await.unwrap();
        assert!(a.store.pending().unwrap().is_empty());

        // Two new mails: one in the inbox, one that Gmail filed away. "b" was archived elsewhere.
        Mock::given(path("/gmail/history"))
            .and(query_param("startHistoryId", "10"))
            .respond_with(ok(json!({"historyId":"20","history":[
                {"messages":[{"id":"x","threadId":"c"}],"messagesAdded":[{"message":{"id":"x","threadId":"c","labelIds":["INBOX"]}}]},
                {"messages":[{"id":"y","threadId":"filed"}],"messagesAdded":[{"message":{"id":"y","threadId":"filed","labelIds":["CATEGORY_PROMOTIONS"]}}]},
                {"messages":[{"id":"z","threadId":"b"}]}]})))
            .mount(&server)
            .await;
        on(&server, "GET", "/gmail/threads/c", ok(thread("c", &["INBOX"]))).await;
        server.reset_b().await;
        a.sync(|| ()).await.unwrap();
        assert_eq!(inbox(&a), ["c", "part"]);
        assert!(!a.store.has("filed").unwrap());
        assert_eq!(a.store.meta("history-id").unwrap().as_deref(), Some("20"));
    }

    trait ResetB {
        async fn reset_b(&self);
    }

    impl ResetB for MockServer {
        /// From now on "b" is archived.
        async fn reset_b(&self) {
            Mock::given(path("/gmail/threads/b"))
                .respond_with(ok(thread("b", &[])))
                .with_priority(1)
                .mount(self)
                .await;
        }
    }

    #[tokio::test]
    async fn starts_over_when_gmail_forgot_the_position() {
        let server = MockServer::start().await;
        let a = signed_in(&server).await;
        a.store.set_meta("history-id", "1").unwrap();
        a.store
            .save(&mail::read_thread(serde_json::from_value(thread("old", &["INBOX"])).unwrap(), "", true).unwrap())
            .unwrap();
        on(&server, "GET", "/gmail/history", ResponseTemplate::new(404)).await;
        on(
            &server,
            "GET",
            "/gmail/messages",
            ok(json!({"messages":[{"id":"ma","threadId":"a"}]})),
        )
        .await;
        on(
            &server,
            "GET",
            "/gmail/messages/ma",
            ok(thread("a", &["INBOX"])["messages"][0].clone()),
        )
        .await;
        a.sync(|| ()).await.unwrap();
        assert_eq!(inbox(&a), ["a"]);
        assert!(!a.store.has("old").unwrap());
    }

    #[tokio::test]
    async fn says_so_when_google_ended_the_sign_in() {
        let server = MockServer::start().await;
        let a = signed_in(&server).await;
        server.reset().await;
        a.google.forget().await;
        Mock::given(path("/token"))
            .and(body_string_contains("grant_type=refresh_token"))
            .respond_with(ResponseTemplate::new(400).set_body_json(json!({"error":"invalid_grant"})))
            .mount(&server)
            .await;
        assert!(matches!(a.sync(|| ()).await, Err(Error::SignedOut)));
        // The mail and the key are still here, so signing in again is one press.
        let s = a.status().unwrap();
        assert!(s.email.is_some() && s.has_key);
    }

    #[tokio::test]
    async fn a_new_sign_in_or_cancel_ends_the_old_one() {
        let server = MockServer::start().await;
        let a = Arc::new(account(&server));
        let b = a.clone();
        let waiting = tokio::spawn(async move { b.sign_in(Some(("id".into(), "s".into())), |_| Ok(())).await });
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        a.cancel_sign_in();
        assert!(matches!(waiting.await.unwrap(), Err(Error::Cancelled)));
    }

    /// A mailbox whose conversations are named by age, newest first, listed on two pages.
    async fn mailbox(server: &MockServer, names: &[&str]) {
        let list = |ids: &[&str], next: Option<&str>| {
            let messages: Vec<_> = ids
                .iter()
                .map(|id| json!({"id":format!("m{id}"),"threadId":id}))
                .collect();
            ok(json!({"messages":messages,"nextPageToken":next}))
        };
        let (first, rest) = names.split_at(names.len() / 2);
        Mock::given(path("/gmail/messages"))
            .and(query_param("pageToken", "2"))
            .respond_with(list(rest, None))
            .with_priority(1)
            .mount(server)
            .await;
        Mock::given(path("/gmail/messages"))
            .and(query_param("labelIds", "INBOX"))
            .respond_with(list(first, Some("2")))
            .mount(server)
            .await;
        for (age, id) in names.iter().enumerate() {
            let mut t = thread(id, &["INBOX"]);
            t["messages"][0]["internalDate"] = json!((1000 - age).to_string());
            on(
                server,
                "GET",
                &format!("/gmail/messages/m{id}"),
                ok(t["messages"][0].clone()),
            )
            .await;
            on(server, "GET", &format!("/gmail/threads/{id}"), ok(t)).await;
        }
    }

    fn names(count: usize) -> Vec<String> {
        (100..100 + count).map(|i| format!("t{i}")).collect()
    }

    #[tokio::test]
    async fn brings_in_older_mail_and_then_its_text() {
        let server = MockServer::start().await;
        let a = signed_in(&server).await;
        let all = names(75);
        mailbox(&server, &all.iter().map(String::as_str).collect::<Vec<_>>()).await;
        a.sync(|| ()).await.unwrap();
        assert_eq!(inbox(&a), all[..50]);
        assert!(a.store.inbox().unwrap().more);

        a.older(|| ()).await.unwrap();
        assert_eq!(inbox(&a), all);
        assert!(!a.store.inbox().unwrap().more);

        // Opening one fetches its text at once.
        assert!(!a.store.conversation("t174").unwrap().unwrap().whole);
        let old = a.whole_conversation("t174").await.unwrap().unwrap();
        assert!(old.whole);
        assert_eq!(old.messages[0].text.as_deref(), Some("hi"));
        assert_eq!(a.store.unfinished(99).unwrap().len(), 74);
    }

    #[tokio::test]
    async fn gets_older_mail_ready_in_the_background() {
        let server = MockServer::start().await;
        let a = signed_in(&server).await;
        let all = names(75);
        mailbox(&server, &all.iter().map(String::as_str).collect::<Vec<_>>()).await;
        a.sync(|| ()).await.unwrap();
        assert!(a.fill_to_limit(&mut HashSet::new(), &|| ()).await.unwrap());
        // Every line is here. The texts do not all fit in the background's share of a minute, so some wait.
        assert_eq!(inbox(&a), all);
        let waiting = a.store.unfinished(99).unwrap().len();
        assert!(waiting > 0 && waiting < 75, "{waiting}");
        assert!(!a.is_held_up());
    }

    #[tokio::test]
    async fn one_bad_conversation_does_not_stop_the_background() {
        let server = MockServer::start().await;
        let a = signed_in(&server).await;
        mailbox(&server, &["t1", "t2", "t3", "t4"]).await;
        Mock::given(path("/gmail/threads/t1"))
            .respond_with(ResponseTemplate::new(500))
            .with_priority(1)
            .expect(1)
            .mount(&server)
            .await;
        a.sync(|| ()).await.unwrap();
        a.fill(|| ()).await.unwrap();
        a.fill(|| ()).await.unwrap();
        assert_eq!(a.store.unfinished(9).unwrap(), ["t1"]);
    }

    #[tokio::test]
    async fn searches_gmail_without_filling_the_inbox() {
        let server = MockServer::start().await;
        let a = signed_in(&server).await;
        let all = names(75);
        mailbox(&server, &all.iter().map(String::as_str).collect::<Vec<_>>()).await;
        a.sync(|| ()).await.unwrap();
        Mock::given(path("/gmail/threads"))
            .and(query_param("q", "from:sofie t170"))
            .respond_with(ok(json!({"threads":[{"id":"t170"},{"id":"t100"}],"nextPageToken":"x"})))
            .mount(&server)
            .await;
        let found = a.search("from:sofie t170", 25).await.unwrap();
        assert!(found.more);
        assert_eq!(
            found.rows.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
            ["t170", "t100"]
        );
        // Others between them are still missing, so the inbox does not pretend to reach the old one.
        assert_eq!(inbox(&a), all[..50]);
        assert_eq!(a.search_saved("t170").unwrap().len(), 1);

        // A sync that starts over drops the result while it is still on screen. It opens all the same.
        a.store.keep_only(&HashSet::new()).unwrap();
        assert!(a.whole_conversation("t170").await.unwrap().is_some());
        on(&server, "GET", "/gmail/threads/gone", ResponseTemplate::new(404)).await;
        assert!(a.whole_conversation("gone").await.unwrap().is_none());
    }

    #[tokio::test]
    async fn a_newer_search_ends_the_old_one() {
        let server = MockServer::start().await;
        let a = signed_in(&server).await;
        let slow = ok(json!({})).set_delay(std::time::Duration::from_secs(20));
        Mock::given(query_param("q", "so"))
            .respond_with(slow)
            .mount(&server)
            .await;
        Mock::given(query_param("q", "sofie"))
            .respond_with(ok(json!({})))
            .mount(&server)
            .await;
        let (old, new) = tokio::join!(a.search("so", 25), a.search("sofie", 25));
        assert!(matches!(old, Err(Error::Cancelled)));
        assert!(new.unwrap().rows.is_empty());
    }

    #[tokio::test]
    async fn fetches_files_and_placed_pictures() {
        let server = MockServer::start().await;
        let a = signed_in(&server).await;
        let message = json!({"id":"m","payload":{"mimeType":"multipart/mixed","parts":[
            {"partId":"0","mimeType":"text/html","body":{"data":URL_SAFE_NO_PAD.encode("<img src=cid:pic><img src=cid:gone>")}},
            {"partId":"1","mimeType":"application/pdf","filename":"../plan.pdf","body":{"attachmentId":"x","size":2}},
            {"partId":"2","mimeType":"image/png","filename":"p.png","headers":[{"name":"Content-ID","value":"<pic>"}],"body":{"data":"aGk"}},
            {"partId":"3","mimeType":"image/png","filename":"g.png","headers":[{"name":"Content-ID","value":"<gone>"}],"body":{"attachmentId":"404"}},
            {"partId":"4","mimeType":"image/png","filename":"big.png","headers":[{"name":"Content-ID","value":"<photo>"}],"body":{"attachmentId":"big"}}]}});
        // A photo the text does not place is never fetched to show the message.
        Mock::given(path("/gmail/messages/m/attachments/big"))
            .respond_with(ok(json!({})))
            .expect(0)
            .mount(&server)
            .await;
        on(&server, "GET", "/gmail/messages/m", ok(message)).await;
        Mock::given(path("/gmail/messages/m/attachments/x"))
            .respond_with(ok(json!({"data":"aGk=","size":2})))
            .expect(1)
            .mount(&server)
            .await;
        let folder = std::env::temp_dir().join(format!("ada-account-{}", std::process::id()));
        let path = a.save_file("m", "1", &folder).await.unwrap();
        assert_eq!(path.parent().unwrap(), folder);
        assert_eq!(std::fs::read(&path).unwrap(), b"hi");
        assert_eq!(a.save_file("m", "1", &folder).await.unwrap(), path);
        assert!(a.save_file("m", "0", &folder).await.is_err());
        std::fs::remove_dir_all(folder).unwrap();
        assert!(a.saved_file("m", "1").is_none());
        let pictures = a.pictures("m").await.unwrap();
        assert_eq!(
            pictures,
            HashMap::from([("pic".into(), "data:image/png;base64,aGk=".into())])
        );
    }
}
