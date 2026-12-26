//! The copy of the mailbox on this computer. Every change lands here first and Gmail catches up.

use crate::{
    error::Result,
    mail::{self, Message, Thread},
};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
    sync::{Mutex, MutexGuard},
    time::{Instant, SystemTime, UNIX_EPOCH},
};

pub struct Store {
    db: Mutex<Connection>,
    /// When a conversation's labels last became certain, either from sync or because Gmail confirmed a change.
    certain: Mutex<HashMap<String, Instant>>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Row {
    pub id: String,
    pub sender: String,
    pub subject: String,
    pub snippet: String,
    pub date: i64,
    pub unread: bool,
    pub count: i64,
    pub in_inbox: bool,
    pub starred: bool,
    /// The ids of its Gmail labels.
    pub labels: Vec<String>,
    /// When it comes back, while it is put off.
    pub later: Option<i64>,
    /// When it came back, if it was put off.
    pub back: Option<i64>,
    /// How Ada sorted it. None once a newer message arrived.
    pub sorted: Option<Verdict>,
}

/// What Ada made of a conversation, up to its newest message.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Verdict {
    pub kind: String,
    /// What it asks of you, in a few words. Can be empty.
    pub line: String,
}

/// Something only Ada knows about a conversation, or a setting when `thread` is empty. These are what your computers
/// match through Google Drive. The newer one wins, and `value` is null once it was taken back.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Note {
    pub thread: String,
    pub what: String,
    pub value: Value,
    pub at: i64,
}

/// A label the person made in Gmail.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Label {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Serialize)]
pub struct Rows {
    pub rows: Vec<Row>,
    /// Gmail has older ones that are not in this list yet.
    pub more: bool,
}

#[derive(Debug, Serialize)]
pub struct Conversation {
    pub id: String,
    pub subject: String,
    pub unread: bool,
    /// False while the messages have only their first words.
    pub whole: bool,
    pub messages: Vec<Message>,
}

/// A label change Gmail has not confirmed yet.
#[derive(Debug, Clone, PartialEq)]
pub struct Pending {
    pub seq: i64,
    pub thread: String,
    pub label: String,
    pub on: bool,
}

/// Stands for the Gmail label that marks mail put off here. Its id is only known once Gmail made it.
pub const LATER: &str = "LATER";
/// Notes older than this are forgotten on every computer, unless a mail still waits because of them.
const FORGET: i64 = 90 * 86_400_000;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS threads (
  id TEXT PRIMARY KEY, subject TEXT NOT NULL, sender TEXT NOT NULL, snippet TEXT NOT NULL,
  date INTEGER NOT NULL, unread INTEGER NOT NULL, in_inbox INTEGER NOT NULL, whole INTEGER NOT NULL,
  starred INTEGER NOT NULL DEFAULT 0, labels TEXT NOT NULL DEFAULT '[]');
CREATE INDEX IF NOT EXISTS inbox ON threads (in_inbox, date DESC);
CREATE TABLE IF NOT EXISTS messages (
  id TEXT PRIMARY KEY, thread TEXT NOT NULL REFERENCES threads(id) ON DELETE CASCADE, position INTEGER NOT NULL,
  date INTEGER NOT NULL, from_name TEXT NOT NULL, from_email TEXT NOT NULL, to_line TEXT NOT NULL, cc_line TEXT NOT NULL,
  snippet TEXT NOT NULL, html TEXT, text TEXT, files TEXT NOT NULL, mine INTEGER NOT NULL);
CREATE INDEX IF NOT EXISTS by_thread ON messages (thread, position);
CREATE TABLE IF NOT EXISTS pending (
  seq INTEGER PRIMARY KEY AUTOINCREMENT, thread TEXT NOT NULL, label TEXT NOT NULL, wanted INTEGER NOT NULL,
  UNIQUE (thread, label));
CREATE TABLE IF NOT EXISTS labels (id TEXT PRIMARY KEY, name TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS notes (
  thread TEXT NOT NULL, what TEXT NOT NULL, value TEXT NOT NULL, at INTEGER NOT NULL, PRIMARY KEY (thread, what));
CREATE VIRTUAL TABLE IF NOT EXISTS words USING fts5(text, tokenize = 'unicode61 remove_diacritics 2');
INSERT INTO words (words, rank) VALUES ('secure-delete', 1);
CREATE TRIGGER IF NOT EXISTS forget_words AFTER DELETE ON threads BEGIN
  DELETE FROM words WHERE rowid = old.rowid;
END;
PRAGMA user_version = 3;
";

/// Version 1 kept only the names of files. Gmail has it all, so the copy is dropped and fetched again.
const FROM_1: &str = "
DROP TABLE IF EXISTS messages; DROP TABLE IF EXISTS threads;
DELETE FROM meta WHERE key = 'history-id';
";

/// Version 2 did not know stars and labels. Marking the texts as incomplete has them looked at again in the background,
/// and they can be read meanwhile.
const FROM_2: &str = "
ALTER TABLE threads ADD COLUMN starred INTEGER NOT NULL DEFAULT 0;
ALTER TABLE threads ADD COLUMN labels TEXT NOT NULL DEFAULT '[]';
UPDATE threads SET whole = 0;
";

/// `until`: it is put off. `back`: it came back then, and is listed as if it had arrived then.
const ROW: &str = "SELECT * FROM (SELECT t.rowid AS at, t.id, sender, subject, t.snippet, t.date, unread,
    (SELECT count(*) FROM messages WHERE thread = t.id) AS count, in_inbox, starred, labels, whole,
    CASE WHEN l.value ->> 'back' THEN NULL ELSE l.value ->> 'until' END AS until,
    CASE WHEN l.value ->> 'back' THEN l.value ->> 'until' END AS back,
    m.mine, s.value ->> 'kind' AS kind, s.value ->> 'line' AS line,
    s.value ->> 'message' IS m.id AS current
  FROM threads t
  LEFT JOIN messages m ON m.id = (SELECT id FROM messages WHERE thread = t.id ORDER BY position DESC LIMIT 1)
  LEFT JOIN notes l ON l.thread = t.id AND l.what = 'later'
  LEFT JOIN notes s ON s.thread = t.id AND s.what = 'sorted')";

/// Which rows since ?1 are still to be sorted. What you answered last waits for someone else, so it needs no sorting.
const UNSORTED: &str =
    "in_inbox = 1 AND until IS NULL AND mine IS NOT 1 AND date >= ?1 AND NOT (current AND kind IS NOT NULL)";

fn row(r: &rusqlite::Row) -> rusqlite::Result<Row> {
    let verdict = match (r.get("current")?, r.get("kind")?, r.get("line")?) {
        (true, Some(kind), line) => Some(Verdict {
            kind,
            line: Option::unwrap_or_default(line),
        }),
        _ => None,
    };
    Ok(Row {
        id: r.get("id")?,
        sender: r.get("sender")?,
        subject: r.get("subject")?,
        snippet: r.get("snippet")?,
        date: r.get("date")?,
        unread: r.get("unread")?,
        count: r.get("count")?,
        in_inbox: r.get("in_inbox")?,
        starred: r.get("starred")?,
        labels: serde_json::from_str(&r.get::<_, String>("labels")?).unwrap_or_default(),
        later: r.get("until")?,
        back: r.get("back")?,
        sorted: verdict,
    })
}

pub fn now() -> i64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    since.as_millis() as i64
}

fn note(db: &Connection, thread: &str, what: &str) -> Result<Option<Note>> {
    let found = db
        .query_row(
            "SELECT value, at FROM notes WHERE thread = ?1 AND what = ?2",
            [thread, what],
            |r| Ok((r.get::<_, String>(0)?, r.get(1)?)),
        )
        .optional()?;
    Ok(found.map(|(value, at)| Note {
        thread: thread.into(),
        what: what.into(),
        value: serde_json::from_str(&value).unwrap_or_default(),
        at,
    }))
}

fn set_note(db: &Connection, thread: &str, what: &str, value: &Value) -> Result<()> {
    // Always newer than what it replaces, also when another computer's clock is ahead.
    let at = note(db, thread, what)?.map_or(now(), |n| now().max(n.at + 1));
    db.execute(
        "INSERT OR REPLACE INTO notes VALUES (?1, ?2, ?3, ?4)",
        params![thread, what, value.to_string(), at],
    )?;
    Ok(())
}

/// Until when a conversation is put off, if it is.
fn put_off_until(db: &Connection, thread: &str) -> Result<Option<i64>> {
    let later = note(db, thread, "later")?.map(|n| n.value).unwrap_or_default();
    Ok(later["until"].as_i64().filter(|_| later["back"] != true))
}

/// Changes one label in the local copy and queues it for Gmail. A newer change to the same label replaces the older.
fn change(db: &Connection, thread: &str, label: &str, on: bool) -> Result<()> {
    let changed = match column(label) {
        Some(col) => db.execute(
            &format!("UPDATE threads SET {col} = ?2 WHERE id = ?1 AND {col} <> ?2"),
            params![thread, on],
        )?,
        None if label == LATER => 1,
        None => {
            let here: Option<String> = db
                .query_row("SELECT labels FROM threads WHERE id = ?1", [thread], |r| r.get(0))
                .optional()?;
            let mut labels: Vec<String> = here.and_then(|l| serde_json::from_str(&l).ok()).unwrap_or_default();
            if labels.iter().any(|l| l == label) == on {
                return Ok(());
            }
            switch(&mut labels, label, on);
            db.execute(
                "UPDATE threads SET labels = ?2 WHERE id = ?1",
                params![thread, json!(labels).to_string()],
            )?
        }
    };
    if changed > 0 {
        db.execute(
            "INSERT OR REPLACE INTO pending (thread, label, wanted) VALUES (?1, ?2, ?3)",
            params![thread, label, on],
        )?;
    }
    Ok(())
}

fn switch(labels: &mut Vec<String>, label: &str, on: bool) {
    labels.retain(|l| l != label);
    if on {
        labels.push(label.into());
        labels.sort();
    }
}

/// Turns what was typed into a query for the saved mail, where every word may be unfinished.
/// None for Gmail's own search words, such as from:sofie, which only Gmail understands.
fn local_query(typed: &str) -> Option<String> {
    if typed.contains([':', '"', '(', '{']) || typed.split_whitespace().any(|w| w.starts_with('-') || w == "OR") {
        return None;
    }
    let words: Vec<_> = typed
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(|w| format!("\"{w}\"*"))
        .collect();
    (!words.is_empty()).then(|| words.join(" "))
}

/// Which column mirrors one of Gmail's own labels.
fn column(label: &str) -> Option<&'static str> {
    match label {
        "INBOX" => Some("in_inbox"),
        "UNREAD" => Some("unread"),
        "STARRED" => Some("starred"),
        _ => None,
    }
}

fn messages(db: &Connection, thread: &str) -> Result<Vec<Message>> {
    let mut q = db.prepare(
        "SELECT id, date, from_name, from_email, to_line, cc_line, snippet, html, text, files, mine
         FROM messages WHERE thread = ?1 ORDER BY position",
    )?;
    let found = q.query_map([thread], |r| {
        Ok(Message {
            id: r.get(0)?,
            date: r.get(1)?,
            from_name: r.get(2)?,
            from_email: r.get(3)?,
            to: r.get(4)?,
            cc: r.get(5)?,
            snippet: r.get(6)?,
            html: r.get(7)?,
            text: r.get(8)?,
            files: serde_json::from_str(&r.get::<_, String>(9)?).unwrap_or_default(),
            mine: r.get(10)?,
        })
    })?;
    Ok(found.collect::<rusqlite::Result<_>>()?)
}

/// Adds the messages whose text is already here to `t`, which came without any.
fn keep_text(db: &Connection, t: &mut Thread) -> Result<()> {
    let mut here = messages(db, &t.id)?;
    here.retain(|m| m.html.is_some() || m.text.is_some());
    if here.is_empty() {
        return Ok(());
    }
    t.subject = db.query_row("SELECT subject FROM threads WHERE id = ?1", [&t.id], |r| r.get(0))?;
    t.messages.retain(|m| here.iter().all(|h| h.id != m.id));
    t.messages.append(&mut here);
    t.messages.sort_by_key(|m| m.date);
    Ok(())
}

fn put(tx: &Transaction, t: &Thread) -> Result<()> {
    // What you did here wins over what Gmail said before it heard about it.
    let mut t = t.clone();
    let mut moved_here = false;
    for p in pending(tx, Some(&t.id))? {
        match p.label.as_str() {
            "INBOX" => (t.in_inbox, moved_here) = (p.on, true),
            "UNREAD" => t.unread = p.on,
            "STARRED" => t.starred = p.on,
            LATER => {}
            _ => switch(&mut t.labels, &p.label, p.on),
        }
    }
    // An answer brings a put off mail back at once, and so does moving it to the inbox in Gmail.
    if t.in_inbox && !moved_here && put_off_until(tx, &t.id)?.is_some() {
        let seen = note(tx, &t.id, "later")?.and_then(|n| n.value["seen"].as_i64());
        let was_out = tx
            .query_row("SELECT in_inbox = 0 FROM threads WHERE id = ?1", [&t.id], |r| r.get(0))
            .optional()?
            .unwrap_or(false);
        if was_out || seen.is_some_and(|seen| t.date > seen) {
            // Dated right after what it ends, because the other computer may have brought it back and says so later.
            tx.execute(
                "UPDATE notes SET value = 'null', at = at + 1 WHERE thread = ?1 AND what = 'later'",
                [&t.id],
            )?;
            change(tx, &t.id, LATER, false)?;
        }
    }
    tx.execute("DELETE FROM threads WHERE id = ?1", [&t.id])?;
    tx.execute(
        "INSERT INTO threads VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        params![
            t.id,
            t.subject,
            t.sender,
            t.snippet,
            t.date,
            t.unread,
            t.in_inbox,
            t.whole,
            t.starred,
            json!(t.labels).to_string()
        ],
    )?;
    let at = tx.last_insert_rowid();
    let mut text = t.subject.clone();
    for (i, m) in t.messages.iter().enumerate() {
        let files = serde_json::to_string(&m.files).unwrap_or_else(|_| "[]".into());
        tx.execute(
            "INSERT INTO messages VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            params![
                m.id,
                t.id,
                i as i64,
                m.date,
                m.from_name,
                m.from_email,
                m.to,
                m.cc,
                m.snippet,
                m.html,
                m.text,
                files,
                m.mine
            ],
        )?;
        let body = match (&m.text, &m.html) {
            (Some(text), _) if !text.trim().is_empty() => text.clone(),
            (_, Some(html)) => mail::words(html),
            _ => m.snippet.clone(),
        };
        for part in [&m.from_name, &m.from_email, &m.to, &m.cc, &body] {
            text.push('\n');
            text.push_str(part);
        }
        for f in &m.files {
            text.push('\n');
            text.push_str(&f.name);
        }
    }
    tx.execute("INSERT INTO words (rowid, text) VALUES (?1, ?2)", params![at, text])?;
    Ok(())
}

fn pending(db: &Connection, thread: Option<&str>) -> Result<Vec<Pending>> {
    let mut q =
        db.prepare("SELECT seq, thread, label, wanted FROM pending WHERE ?1 IS NULL OR thread = ?1 ORDER BY seq")?;
    let rows = q.query_map([thread], |r| {
        Ok(Pending {
            seq: r.get(0)?,
            thread: r.get(1)?,
            label: r.get(2)?,
            on: r.get(3)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        Self::init(Connection::open(path)?)
    }

    #[cfg(test)]
    pub fn in_memory() -> Self {
        Self::init(Connection::open_in_memory().unwrap()).unwrap()
    }

    fn init(db: Connection) -> Result<Self> {
        let version: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        db.execute_batch("PRAGMA secure_delete = ON; PRAGMA foreign_keys = ON;")?;
        // All or nothing, so that closing Ada halfway leaves the old version in place.
        let before = match version {
            1 => FROM_1,
            2 => FROM_2,
            _ => "",
        };
        db.execute_batch(&format!("BEGIN; {before} {SCHEMA} COMMIT;"))?;
        Ok(Self {
            db: Mutex::new(db),
            certain: Default::default(),
        })
    }

    fn db(&self) -> MutexGuard<'_, Connection> {
        self.db.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn certain(&self) -> MutexGuard<'_, HashMap<String, Instant>> {
        self.certain.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn meta(&self, key: &str) -> Result<Option<String>> {
        Ok(self
            .db()
            .query_row("SELECT value FROM meta WHERE key = ?1", [key], |r| r.get(0))
            .optional()?)
    }

    pub fn set_meta(&self, key: &str, value: &str) -> Result<()> {
        self.db()
            .execute("INSERT OR REPLACE INTO meta VALUES (?1, ?2)", [key, value])?;
        Ok(())
    }

    pub fn clear_meta(&self, key: &str) -> Result<()> {
        self.db().execute("DELETE FROM meta WHERE key = ?1", [key])?;
        Ok(())
    }

    /// Saves what sync brought. If that is only first words, the text already here stays until the new one arrives.
    pub fn save(&self, t: &Thread) -> Result<()> {
        let mut db = self.db();
        let tx = db.transaction()?;
        let mut t = t.clone();
        if !t.whole {
            keep_text(&tx, &mut t)?;
        }
        self.certain().insert(t.id.clone(), Instant::now());
        put(&tx, &t)?;
        tx.commit()?;
        Ok(())
    }

    /// Saves something looked up outside sync, for the account `me`. Skipped when that account has since signed
    /// out, and when sync brought as much or more in the meantime. `asked` is when the question went to Gmail. If the
    /// labels here became certain after that, they stay, because an archive can reach Gmail while the older answer is
    /// still on its way here.
    pub fn add(&self, t: &Thread, me: &str, asked: Instant) -> Result<()> {
        let mut db = self.db();
        let tx = db.transaction()?;
        let email: Option<String> = tx
            .query_row("SELECT value FROM meta WHERE key = 'email'", [], |r| r.get(0))
            .optional()?;
        let here: Option<(bool, bool, bool, bool, String)> = tx
            .query_row(
                "SELECT whole, unread, in_inbox, starred, labels FROM threads WHERE id = ?1",
                [&t.id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .optional()?;
        if email.as_deref() == Some(me) && here.as_ref().is_none_or(|(whole, ..)| t.whole && !whole) {
            let mut t = t.clone();
            let newer_here = self.certain().get(&t.id).is_some_and(|at| *at > asked);
            if let (Some((_, unread, in_inbox, starred, labels)), true) = (here, newer_here) {
                (t.unread, t.in_inbox, t.starred) = (unread, in_inbox, starred);
                t.labels = serde_json::from_str(&labels).unwrap_or_default();
            }
            put(&tx, &t)?;
            tx.commit()?;
        }
        Ok(())
    }

    pub fn remove(&self, id: &str) -> Result<()> {
        let db = self.db();
        db.execute("DELETE FROM threads WHERE id = ?1", [id])?;
        db.execute("DELETE FROM pending WHERE thread = ?1", [id])?;
        if put_off_until(&db, id)?.is_some() {
            set_note(&db, id, "later", &Value::Null)?;
        }
        Ok(())
    }

    /// Drops every conversation that is not in `ids`, except those with unsent changes and those put off.
    pub fn keep_only(&self, ids: &HashSet<String>) -> Result<()> {
        let mut db = self.db();
        let tx = db.transaction()?;
        let all: Vec<String> = tx
            .prepare(
                "SELECT id FROM threads WHERE id NOT IN (SELECT thread FROM pending) AND id NOT IN (
                   SELECT thread FROM notes WHERE what = 'later' AND value ->> 'until' IS NOT NULL)",
            )?
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        for id in all.iter().filter(|id| !ids.contains(*id)) {
            tx.execute("DELETE FROM threads WHERE id = ?1", [id])?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn has(&self, id: &str) -> Result<bool> {
        Ok(self
            .db()
            .query_row("SELECT 1 FROM threads WHERE id = ?1", [id], |_| Ok(()))
            .optional()?
            .is_some())
    }

    /// The inbox down to where it has been fetched without gaps. Older mail that a search happened to save waits
    /// until the list gets there.
    pub fn inbox(&self) -> Result<Rows> {
        let from = self.meta("inbox-from")?.and_then(|d| d.parse::<i64>().ok());
        let db = self.db();
        let mut q = db.prepare(&format!(
            "{ROW} WHERE in_inbox = 1 AND until IS NULL AND max(date, ifnull(back, 0)) >= ?1
             ORDER BY max(date, ifnull(back, 0)) DESC, id"
        ))?;
        let rows = q
            .query_map([from.unwrap_or(i64::MIN)], row)?
            .collect::<rusqlite::Result<_>>()?;
        Ok(Rows {
            rows,
            more: from.is_some(),
        })
    }

    /// What is put off, soonest first.
    pub fn put_off(&self) -> Result<Vec<Row>> {
        let db = self.db();
        let mut q = db.prepare(&format!("{ROW} WHERE until IS NOT NULL ORDER BY until, id"))?;
        let rows = q.query_map([], row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Moves the end of the inbox down to the oldest of `ids`, or opens it completely when Gmail has no more.
    pub fn extend_inbox(&self, ids: &[String], more: bool) -> Result<()> {
        if !more {
            return self.clear_meta("inbox-from");
        }
        let mut from = self.meta("inbox-from")?.and_then(|d| d.parse::<i64>().ok());
        for row in self.rows(ids)? {
            from = Some(from.map_or(row.date, |f| f.min(row.date)));
        }
        match from {
            Some(from) => self.set_meta("inbox-from", &from.to_string()),
            None => Ok(()),
        }
    }

    /// The saved ones among `ids`, in the same order.
    pub fn rows(&self, ids: &[String]) -> Result<Vec<Row>> {
        let db = self.db();
        let mut q = db.prepare(&format!("{ROW} WHERE id = ?1"))?;
        let mut rows = vec![];
        for id in ids {
            rows.extend(q.query_row([id], row).optional()?);
        }
        Ok(rows)
    }

    /// Searches the mail on this computer, newest first.
    pub fn search(&self, typed: &str, count: u32) -> Result<Vec<Row>> {
        let Some(query) = local_query(typed) else {
            return Ok(vec![]);
        };
        let db = self.db();
        let mut q = db.prepare(&format!(
            "{ROW} WHERE at IN (SELECT rowid FROM words WHERE words MATCH ?1) ORDER BY date DESC, id LIMIT ?2"
        ))?;
        let rows = q.query_map(params![query, count], row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn is_whole(&self, id: &str) -> Result<bool> {
        Ok(self
            .db()
            .query_row("SELECT whole FROM threads WHERE id = ?1", [id], |r| r.get(0))
            .optional()?
            .unwrap_or(false))
    }

    /// The newest conversations in the inbox, or with some text here, whose text is not complete.
    pub fn unfinished(&self, count: u32) -> Result<Vec<String>> {
        let db = self.db();
        let mut q = db.prepare(
            "SELECT id FROM threads WHERE whole = 0 AND (in_inbox = 1 OR EXISTS (
               SELECT 1 FROM messages WHERE thread = threads.id AND (html IS NOT NULL OR text IS NOT NULL)))
             ORDER BY date DESC LIMIT ?1",
        )?;
        let ids = q.query_map([count], |r| r.get(0))?;
        Ok(ids.collect::<rusqlite::Result<_>>()?)
    }

    pub fn conversation(&self, id: &str) -> Result<Option<Conversation>> {
        let db = self.db();
        let found: Option<(String, bool, bool)> = db
            .query_row("SELECT subject, unread, whole FROM threads WHERE id = ?1", [id], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })
            .optional()?;
        let Some((subject, unread, whole)) = found else {
            return Ok(None);
        };
        Ok(Some(Conversation {
            id: id.into(),
            subject,
            unread,
            whole,
            messages: messages(&db, id)?,
        }))
    }

    /// Changes the local copy and remembers to tell Gmail.
    pub fn set_label(&self, thread: &str, label: &str, on: bool) -> Result<()> {
        let mut db = self.db();
        let tx = db.transaction()?;
        change(&tx, thread, label, on)?;
        if label == "INBOX" && put_off_until(&tx, thread)?.is_some() {
            set_note(&tx, thread, "later", &Value::Null)?;
            change(&tx, thread, LATER, false)?;
        }
        Ok(tx.commit()?)
    }

    /// Takes a conversation out of the inbox until then, or puts it back where it was.
    pub fn set_later(&self, thread: &str, until: Option<i64>) -> Result<()> {
        let mut db = self.db();
        let tx = db.transaction()?;
        let seen: Option<i64> = tx.query_row("SELECT max(date) FROM messages WHERE thread = ?1", [thread], |r| {
            r.get(0)
        })?;
        let value = until.map_or(Value::Null, |until| json!({"until": until, "seen": seen}));
        set_note(&tx, thread, "later", &value)?;
        change(&tx, thread, "INBOX", until.is_none())?;
        change(&tx, thread, LATER, until.is_some())?;
        Ok(tx.commit()?)
    }

    /// Puts what is due back in the inbox, at the top. Says whether anything was.
    pub fn wake(&self, now: i64) -> Result<bool> {
        let due: Vec<_> = self
            .put_off()?
            .into_iter()
            .filter(|r| r.later.is_some_and(|until| until <= now))
            .collect();
        for row in &due {
            self.bring_back(&row.id, row.later.unwrap_or(now))?;
        }
        Ok(!due.is_empty())
    }

    /// Puts one back at the place in the inbox that belongs to `at`.
    pub fn bring_back(&self, thread: &str, at: i64) -> Result<()> {
        let mut db = self.db();
        let tx = db.transaction()?;
        set_note(&tx, thread, "later", &json!({"until": at, "back": true}))?;
        change(&tx, thread, "INBOX", true)?;
        change(&tx, thread, LATER, false)?;
        Ok(tx.commit()?)
    }

    pub fn labels(&self) -> Result<Vec<Label>> {
        let db = self.db();
        let mut q = db.prepare("SELECT id, name FROM labels ORDER BY name COLLATE NOCASE")?;
        let rows = q.query_map([], |r| {
            Ok(Label {
                id: r.get(0)?,
                name: r.get(1)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn set_labels(&self, labels: &[Label]) -> Result<()> {
        let mut db = self.db();
        let tx = db.transaction()?;
        tx.execute("DELETE FROM labels", [])?;
        for l in labels {
            tx.execute("INSERT OR REPLACE INTO labels VALUES (?1, ?2)", [&l.id, &l.name])?;
        }
        Ok(tx.commit()?)
    }

    /// A setting that all your computers share. Null when it was never set.
    pub fn setting(&self, name: &str) -> Result<Value> {
        Ok(note(&self.db(), "", name)?.map(|n| n.value).unwrap_or_default())
    }

    pub fn set_setting(&self, name: &str, value: &Value) -> Result<()> {
        set_note(&self.db(), "", name, value)
    }

    /// Everything to match with your other computers, always in the same order.
    pub fn notes(&self, now: i64) -> Result<Vec<Note>> {
        let db = self.db();
        db.execute(
            "DELETE FROM notes WHERE thread <> '' AND at < ?1
             AND NOT (what = 'later' AND value ->> 'until' IS NOT NULL AND value ->> 'back' IS NULL)",
            [now - FORGET],
        )?;
        let mut q = db.prepare("SELECT thread, what, value, at FROM notes ORDER BY thread, what")?;
        let rows = q.query_map([], |r| {
            Ok(Note {
                thread: r.get(0)?,
                what: r.get(1)?,
                value: serde_json::from_str(&r.get::<_, String>(2)?).unwrap_or_default(),
                at: r.get(3)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Takes over what another computer knew later than this one. Says whether anything was.
    pub fn take_notes(&self, notes: &[Note]) -> Result<bool> {
        let mut db = self.db();
        let tx = db.transaction()?;
        let mut news = false;
        for n in notes {
            let here = note(&tx, &n.thread, &n.what)?;
            // The same moment twice has to end the same way on both.
            if here.is_none_or(|h| (h.at, h.value.to_string()) < (n.at, n.value.to_string())) {
                tx.execute(
                    "INSERT OR REPLACE INTO notes VALUES (?1, ?2, ?3, ?4)",
                    params![n.thread, n.what, n.value.to_string(), n.at],
                )?;
                news = true;
            }
        }
        tx.commit()?;
        Ok(news)
    }

    /// Conversations another computer put off that are not saved here.
    pub fn put_off_elsewhere(&self) -> Result<Vec<String>> {
        let db = self.db();
        let mut q = db.prepare(
            "SELECT thread FROM notes WHERE what = 'later' AND value ->> 'until' IS NOT NULL
             AND value ->> 'back' IS NULL AND thread NOT IN (SELECT id FROM threads)",
        )?;
        let ids = q.query_map([], |r| r.get(0))?;
        Ok(ids.collect::<rusqlite::Result<_>>()?)
    }

    /// How much inbox mail since then is not sorted yet, with what still waits for its text.
    pub fn count_unsorted(&self, since: i64) -> Result<usize> {
        let sql = format!("SELECT count(*) FROM ({ROW} WHERE {UNSORTED})");
        Ok(self.db().query_row(&sql, [since], |r| r.get(0))?)
    }

    /// The ones that have their text and can be sorted now, newest first.
    pub fn unsorted(&self, since: i64, count: u32) -> Result<Vec<String>> {
        let db = self.db();
        let mut q = db.prepare(&format!(
            "SELECT id FROM ({ROW} WHERE {UNSORTED} AND whole = 1 ORDER BY date DESC LIMIT ?2)"
        ))?;
        let ids = q.query_map([since, count.into()], |r| r.get(0))?;
        Ok(ids.collect::<rusqlite::Result<_>>()?)
    }

    /// Notes how a conversation was sorted, up to `message`. Skipped when it is no longer here.
    pub fn set_sorted(&self, thread: &str, message: &str, verdict: &Verdict) -> Result<()> {
        if !self.has(thread)? {
            return Ok(());
        }
        let value = json!({"message": message, "kind": verdict.kind, "line": verdict.line});
        set_note(&self.db(), thread, "sorted", &value)
    }

    /// Corrects how Ada sorted a conversation.
    pub fn resort(&self, thread: &str, kind: &str) -> Result<()> {
        let (Some(row), Some(c)) = (self.rows(&[thread.into()])?.pop(), self.conversation(thread)?) else {
            return Ok(());
        };
        let Some(last) = c.messages.last() else {
            return Ok(());
        };
        let line = row.sorted.map(|v| v.line).unwrap_or_default();
        let kind = kind.into();
        self.set_sorted(thread, &last.id, &Verdict { kind, line })
    }

    /// The newest message of a conversation.
    pub fn newest_message(&self, thread: &str) -> Result<Option<String>> {
        let db = self.db();
        let id = db.query_row(
            "SELECT id FROM messages WHERE thread = ?1 ORDER BY position DESC LIMIT 1",
            [thread],
            |r| r.get(0),
        );
        Ok(id.optional()?)
    }

    pub fn pending(&self) -> Result<Vec<Pending>> {
        pending(&self.db(), None)
    }

    /// Matching on `seq` leaves a change made while this one was on its way to Gmail.
    pub fn settle(&self, seq: i64) -> Result<()> {
        let db = self.db();
        let thread: Option<String> = db
            .query_row("DELETE FROM pending WHERE seq = ?1 RETURNING thread", [seq], |r| {
                r.get(0)
            })
            .optional()?;
        self.certain().extend(thread.map(|t| (t, Instant::now())));
        Ok(())
    }

    /// Removes all mail and account details from this computer.
    pub fn wipe(&self) -> Result<()> {
        self.db().execute_batch(
            "DELETE FROM pending; DELETE FROM messages; DELETE FROM threads; DELETE FROM meta;
             DELETE FROM labels; DELETE FROM notes; VACUUM;",
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn thread(id: &str) -> Thread {
        Thread {
            id: id.into(),
            subject: "Hi".into(),
            sender: "Sofie".into(),
            snippet: String::new(),
            date: 1,
            unread: true,
            in_inbox: true,
            whole: true,
            starred: false,
            labels: vec![],
            messages: vec![],
        }
    }

    #[test]
    fn unsent_changes_survive_a_sync() {
        let s = Store::in_memory();
        s.save(&thread("a")).unwrap();
        s.set_label("a", "INBOX", false).unwrap();
        s.save(&thread("a")).unwrap();
        assert!(s.inbox().unwrap().rows.is_empty());
        s.keep_only(&HashSet::new()).unwrap();
        assert!(s.has("a").unwrap());
    }

    #[test]
    fn undo_while_archiving_is_not_lost() {
        let s = Store::in_memory();
        s.save(&thread("a")).unwrap();
        s.set_label("a", "INBOX", false).unwrap();
        let sent = s.pending().unwrap().remove(0);
        s.set_label("a", "INBOX", true).unwrap();
        s.settle(sent.seq).unwrap();
        let left = s.pending().unwrap();
        assert_eq!(left.len(), 1);
        assert!(left[0].on);
        assert_eq!(s.inbox().unwrap().rows.len(), 1);
    }

    #[test]
    fn wipe_leaves_nothing() {
        let s = Store::in_memory();
        s.save(&thread("a")).unwrap();
        s.set_meta("email", "x").unwrap();
        s.wipe().unwrap();
        assert!(s.meta("email").unwrap().is_none() && !s.has("a").unwrap());
    }

    fn ids(rows: Vec<Row>) -> Vec<String> {
        rows.into_iter().map(|r| r.id).collect()
    }

    #[test]
    fn finds_saved_mail_by_unfinished_words() {
        let s = Store::in_memory();
        let mut t = thread("a");
        t.subject = "Tilbud på Smørrebrød".into();
        s.save(&t).unwrap();
        s.save(&t).unwrap();
        s.save(&thread("b")).unwrap();
        for typed in ["smør", "TILBUD smørre", "pa", "smørrebrød, tilbud"] {
            assert_eq!(ids(s.search(typed, 9).unwrap()), ["a"], "{typed}");
        }
        for typed in ["", "  ", "*", "from:sofie", "\"x", "-hi", "tilbud zzz", "NEAR(", "'"] {
            assert!(s.search(typed, 9).unwrap().is_empty(), "{typed}");
        }
        s.keep_only(&HashSet::new()).unwrap();
        assert!(s.search("tilbud", 9).unwrap().is_empty());
        let left: i64 = s
            .db()
            .query_row("SELECT count(*) FROM words", [], |r| r.get(0))
            .unwrap();
        assert_eq!(left, 0);
    }

    #[test]
    fn the_inbox_never_shows_a_gap() {
        let s = Store::in_memory();
        for (id, date) in [("new", 9), ("mid", 5), ("old", 2)] {
            s.save(&Thread { date, ..thread(id) }).unwrap();
        }
        s.extend_inbox(&["new".into()], true).unwrap();
        let inbox = s.inbox().unwrap();
        assert!(inbox.more);
        assert_eq!(ids(inbox.rows), ["new"]);
        s.extend_inbox(&["mid".into()], true).unwrap();
        assert_eq!(ids(s.inbox().unwrap().rows), ["new", "mid"]);
        s.extend_inbox(&[], false).unwrap();
        let inbox = s.inbox().unwrap();
        assert!(!inbox.more);
        assert_eq!(inbox.rows.len(), 3);
    }

    #[test]
    fn looked_up_mail_never_replaces_better_or_foreign_mail() {
        let s = Store::in_memory();
        let thin = Thread {
            whole: false,
            ..thread("a")
        };
        let asked = Instant::now();
        s.add(&thin, "me", asked).unwrap();
        assert!(!s.has("a").unwrap());
        s.set_meta("email", "me").unwrap();
        s.add(&thin, "me", asked).unwrap();
        assert_eq!(s.unfinished(5).unwrap(), ["a"]);
        // Archived, and Gmail knows, before the full text arrives with the old labels.
        s.set_label("a", "INBOX", false).unwrap();
        s.settle(s.pending().unwrap()[0].seq).unwrap();
        s.add(&thread("a"), "me", asked).unwrap();
        assert!(s.inbox().unwrap().rows.is_empty());
        s.add(&thin, "me", asked).unwrap();
        assert!(s.is_whole("a").unwrap());
    }

    #[test]
    fn the_full_text_corrects_what_a_line_missed() {
        let s = Store::in_memory();
        s.set_meta("email", "me").unwrap();
        // The newest message is read, an older one is not.
        s.save(&Thread {
            whole: false,
            unread: false,
            ..thread("a")
        })
        .unwrap();
        s.add(&thread("a"), "me", Instant::now()).unwrap();
        assert!(s.conversation("a").unwrap().unwrap().unread);
    }

    #[test]
    fn first_words_never_replace_text() {
        let s = Store::in_memory();
        let message = |id: &str, date, text: Option<&str>| Message {
            id: id.into(),
            date,
            from_name: "Sofie".into(),
            from_email: "s@x.dk".into(),
            to: String::new(),
            cc: String::new(),
            snippet: "first".into(),
            html: None,
            text: text.map(Into::into),
            files: vec![],
            mine: false,
        };
        s.save(&Thread {
            messages: vec![message("1", 1, Some("saffron")), message("2", 2, Some("cumin"))],
            ..thread("a")
        })
        .unwrap();
        s.save(&Thread {
            whole: false,
            in_inbox: false,
            subject: "Other".into(),
            messages: vec![message("2", 2, None), message("3", 3, None)],
            ..thread("a")
        })
        .unwrap();
        let c = s.conversation("a").unwrap().unwrap();
        let texts: Vec<_> = c.messages.iter().map(|m| m.text.as_deref()).collect();
        assert_eq!(texts, [Some("saffron"), Some("cumin"), None]);
        assert!(!c.whole && c.subject == "Hi");
        assert_eq!(s.search("saffron", 9).unwrap().len(), 1);
        // Archived or not, the rest is still fetched.
        assert_eq!(s.unfinished(5).unwrap(), ["a"]);
    }

    fn said(id: &str, date: i64, mine: bool) -> Message {
        Message {
            id: id.into(),
            date,
            from_name: "Sofie".into(),
            from_email: "s@x.dk".into(),
            to: String::new(),
            cc: String::new(),
            snippet: String::new(),
            html: None,
            text: Some("hi".into()),
            files: vec![],
            mine,
        }
    }

    fn with(id: &str, date: i64, messages: Vec<Message>) -> Thread {
        Thread {
            date,
            messages,
            ..thread(id)
        }
    }

    fn queued(s: &Store) -> Vec<(String, bool)> {
        s.pending().unwrap().into_iter().map(|p| (p.label, p.on)).collect()
    }

    #[test]
    fn puts_mail_off_and_brings_it_back_on_top() {
        let s = Store::in_memory();
        s.save(&with("old", 1, vec![said("1", 1, false)])).unwrap();
        s.save(&with("new", 5, vec![said("2", 5, false)])).unwrap();
        s.set_later("old", Some(100)).unwrap();
        assert_eq!(ids(s.inbox().unwrap().rows), ["new"]);
        assert_eq!(s.put_off().unwrap()[0].later, Some(100));
        assert_eq!(queued(&s), [("INBOX".into(), false), (LATER.into(), true)]);
        // Gmail heard, and says so.
        for p in s.pending().unwrap() {
            s.settle(p.seq).unwrap();
        }
        let away = Thread {
            in_inbox: false,
            ..with("old", 1, vec![said("1", 1, false)])
        };
        s.save(&away).unwrap();
        s.keep_only(&HashSet::from(["new".into()])).unwrap();
        assert!(!s.wake(99).unwrap());
        assert!(s.wake(100).unwrap());
        let rows = s.inbox().unwrap().rows;
        assert_eq!((rows[0].id.as_str(), rows[0].back, rows[0].date), ("old", Some(100), 1));
        assert!(s.put_off().unwrap().is_empty());
        assert_eq!(queued(&s), [("INBOX".into(), true), (LATER.into(), false)]);
        assert!(!s.wake(101).unwrap());
    }

    #[test]
    fn an_answer_brings_put_off_mail_back() {
        let s = Store::in_memory();
        s.save(&with("a", 1, vec![said("1", 1, false)])).unwrap();
        s.set_later("a", Some(100)).unwrap();
        for p in s.pending().unwrap() {
            s.settle(p.seq).unwrap();
        }
        // On another computer the note can come before the archive. Then nothing has happened yet.
        let other = Store::in_memory();
        other.save(&with("a", 1, vec![said("1", 1, false)])).unwrap();
        assert!(other.take_notes(&s.notes(0).unwrap()).unwrap());
        other.save(&with("a", 1, vec![said("1", 1, false)])).unwrap();
        assert!(other.inbox().unwrap().rows.is_empty());
        for store in [&s, &other] {
            store
                .save(&with("a", 2, vec![said("1", 1, false), said("2", 2, false)]))
                .unwrap();
            assert_eq!(ids(store.inbox().unwrap().rows), ["a"]);
            assert!(store.put_off().unwrap().is_empty());
        }
    }

    #[test]
    fn mail_another_computer_brought_back_is_on_top_here_too() {
        let (s, other) = (Store::in_memory(), Store::in_memory());
        for store in [&s, &other] {
            store.save(&with("a", 1, vec![said("1", 1, false)])).unwrap();
            store.save(&with("b", 5, vec![said("2", 5, false)])).unwrap();
        }
        s.set_later("a", Some(100)).unwrap();
        other.take_notes(&s.notes(0).unwrap()).unwrap();
        let mut out = with("a", 1, vec![said("1", 1, false)]);
        out.in_inbox = false;
        other.save(&out).unwrap();
        s.wake(100).unwrap();
        // Gmail tells before the shared notes do.
        other.save(&with("a", 1, vec![said("1", 1, false)])).unwrap();
        assert!(other.put_off().unwrap().is_empty());
        other.take_notes(&s.notes(0).unwrap()).unwrap();
        assert_eq!(ids(other.inbox().unwrap().rows), ["a", "b"]);
        assert!(!s.take_notes(&other.notes(0).unwrap()).unwrap());
    }

    #[test]
    fn archiving_or_undoing_ends_later() {
        let s = Store::in_memory();
        s.save(&with("a", 1, vec![said("1", 1, false)])).unwrap();
        s.set_later("a", Some(100)).unwrap();
        s.set_label("a", "INBOX", false).unwrap();
        assert!(s.put_off().unwrap().is_empty() && s.inbox().unwrap().rows.is_empty());
        s.set_later("a", Some(100)).unwrap();
        s.set_later("a", None).unwrap();
        assert_eq!(s.inbox().unwrap().rows[0].back, None);
    }

    #[test]
    fn computers_end_up_with_the_same_notes() {
        let (a, b) = (Store::in_memory(), Store::in_memory());
        let n = |value: Value, at| Note {
            thread: "t".into(),
            what: "later".into(),
            value,
            at,
        };
        let (first, second) = (n(json!({"until": 5}), 10), n(Value::Null, 11));
        a.take_notes(&[first.clone(), second.clone()]).unwrap();
        b.take_notes(std::slice::from_ref(&second)).unwrap();
        assert!(!b.take_notes(&[first]).unwrap());
        assert_eq!(a.notes(0).unwrap(), b.notes(0).unwrap());
        assert_eq!(a.notes(0).unwrap(), [second]);
        assert!(a.notes(11 + FORGET + 1).unwrap().is_empty());
        // Made at the same moment.
        let (x, y) = (n(json!({"until": 5}), 20), n(json!({"until": 6}), 20));
        a.take_notes(&[x.clone(), y.clone()]).unwrap();
        b.take_notes(&[y, x]).unwrap();
        assert_eq!(a.notes(0).unwrap(), b.notes(0).unwrap());
    }

    #[test]
    fn stars_and_labels_survive_a_sync() {
        let s = Store::in_memory();
        s.save(&thread("a")).unwrap();
        s.set_label("a", "STARRED", true).unwrap();
        s.set_label("a", "Label_2", true).unwrap();
        s.set_label("a", "Label_2", true).unwrap();
        let theirs = Thread {
            labels: vec!["Label_1".into()],
            ..thread("a")
        };
        s.save(&theirs).unwrap();
        let row = s.inbox().unwrap().rows.remove(0);
        assert!(row.starred);
        assert_eq!(row.labels, ["Label_1", "Label_2"]);
        assert_eq!(queued(&s), [("STARRED".into(), true), ("Label_2".into(), true)]);
    }

    #[test]
    fn sorts_each_newest_message_once() {
        let s = Store::in_memory();
        s.save(&with("a", 5, vec![said("1", 5, false)])).unwrap();
        s.save(&with("mine", 6, vec![said("2", 6, true)])).unwrap();
        s.save(&with("old", 1, vec![said("3", 1, false)])).unwrap();
        s.save(&Thread {
            whole: false,
            ..with("line", 7, vec![said("5", 7, false)])
        })
        .unwrap();
        assert_eq!(s.unsorted(2, 9).unwrap(), ["a"]);
        assert_eq!(s.count_unsorted(2).unwrap(), 2);
        let v = Verdict {
            kind: "reply".into(),
            line: "Sofie asks".into(),
        };
        s.set_sorted("a", "1", &v).unwrap();
        s.set_sorted("gone", "1", &v).unwrap();
        assert!(s.unsorted(2, 9).unwrap().is_empty());
        s.resort("a", "other").unwrap();
        let sorted = s.rows(&["a".into()]).unwrap().remove(0).sorted.unwrap();
        assert_eq!((sorted.kind.as_str(), sorted.line.as_str()), ("other", "Sofie asks"));
        s.save(&with("a", 7, vec![said("1", 5, false), said("4", 7, false)]))
            .unwrap();
        assert!(s.rows(&["a".into()]).unwrap()[0].sorted.is_none());
        assert_eq!(s.unsorted(2, 9).unwrap(), ["a"]);
    }

    #[test]
    fn moves_on_from_the_second_version() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            "CREATE TABLE threads (
               id TEXT PRIMARY KEY, subject TEXT NOT NULL, sender TEXT NOT NULL, snippet TEXT NOT NULL,
               date INTEGER NOT NULL, unread INTEGER NOT NULL, in_inbox INTEGER NOT NULL, whole INTEGER NOT NULL);
             INSERT INTO threads VALUES ('a', 'Hi', 'Sofie', '', 1, 0, 1, 1);
             PRAGMA user_version = 2;",
        )
        .unwrap();
        let s = Store::init(db).unwrap();
        assert_eq!(ids(s.inbox().unwrap().rows), ["a"]);
        assert_eq!(s.unfinished(9).unwrap(), ["a"]);
        s.save(&thread("a")).unwrap();
    }

    #[test]
    fn moves_on_from_the_first_version() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            "CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
             CREATE TABLE threads (id TEXT PRIMARY KEY);
             CREATE TABLE messages (id TEXT PRIMARY KEY, thread TEXT NOT NULL REFERENCES threads(id));
             CREATE TABLE pending (seq INTEGER PRIMARY KEY AUTOINCREMENT, thread TEXT NOT NULL, label TEXT NOT NULL,
               wanted INTEGER NOT NULL, UNIQUE (thread, label));
             INSERT INTO meta VALUES ('email', 'me'), ('history-id', '5');
             INSERT INTO threads VALUES ('a'); INSERT INTO messages VALUES ('m', 'a');
             INSERT INTO pending (thread, label, wanted) VALUES ('a', 'INBOX', 0);
             PRAGMA user_version = 1;",
        )
        .unwrap();
        let s = Store::init(db).unwrap();
        assert_eq!(s.meta("email").unwrap().as_deref(), Some("me"));
        assert_eq!(s.db().query_row("PRAGMA foreign_keys", [], |r| r.get(0)), Ok(1));
        assert!(s.meta("history-id").unwrap().is_none() && !s.has("a").unwrap());
        // An archive that Gmail had not heard about still counts.
        s.save(&thread("a")).unwrap();
        assert!(s.inbox().unwrap().rows.is_empty());
    }
}
