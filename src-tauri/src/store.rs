//! The copy of the mailbox on this computer. Every change lands here first and Gmail catches up.

use crate::{
    error::Result,
    mail::{self, Message, Thread},
};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde::Serialize;
use std::{
    collections::{HashMap, HashSet},
    path::Path,
    sync::{Mutex, MutexGuard},
    time::Instant,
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

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS threads (
  id TEXT PRIMARY KEY, subject TEXT NOT NULL, sender TEXT NOT NULL, snippet TEXT NOT NULL,
  date INTEGER NOT NULL, unread INTEGER NOT NULL, in_inbox INTEGER NOT NULL, whole INTEGER NOT NULL);
CREATE INDEX IF NOT EXISTS inbox ON threads (in_inbox, date DESC);
CREATE TABLE IF NOT EXISTS messages (
  id TEXT PRIMARY KEY, thread TEXT NOT NULL REFERENCES threads(id) ON DELETE CASCADE, position INTEGER NOT NULL,
  date INTEGER NOT NULL, from_name TEXT NOT NULL, from_email TEXT NOT NULL, to_line TEXT NOT NULL, cc_line TEXT NOT NULL,
  snippet TEXT NOT NULL, html TEXT, text TEXT, files TEXT NOT NULL, mine INTEGER NOT NULL);
CREATE INDEX IF NOT EXISTS by_thread ON messages (thread, position);
CREATE TABLE IF NOT EXISTS pending (
  seq INTEGER PRIMARY KEY AUTOINCREMENT, thread TEXT NOT NULL, label TEXT NOT NULL, wanted INTEGER NOT NULL,
  UNIQUE (thread, label));
CREATE VIRTUAL TABLE IF NOT EXISTS words USING fts5(text, tokenize = 'unicode61 remove_diacritics 2');
INSERT INTO words (words, rank) VALUES ('secure-delete', 1);
CREATE TRIGGER IF NOT EXISTS forget_words AFTER DELETE ON threads BEGIN
  DELETE FROM words WHERE rowid = old.rowid;
END;
PRAGMA user_version = 2;
";

/// Version 1 kept only the names of files. Gmail has it all, so the copy is dropped and fetched again.
const FROM_1: &str = "
DROP TABLE IF EXISTS messages; DROP TABLE IF EXISTS threads;
DELETE FROM meta WHERE key = 'history-id';
";

const ROW: &str = "SELECT id, sender, subject, snippet, date, unread,
  (SELECT count(*) FROM messages WHERE thread = threads.id), in_inbox FROM threads";

fn row(r: &rusqlite::Row) -> rusqlite::Result<Row> {
    Ok(Row {
        id: r.get(0)?,
        sender: r.get(1)?,
        subject: r.get(2)?,
        snippet: r.get(3)?,
        date: r.get(4)?,
        unread: r.get(5)?,
        count: r.get(6)?,
        in_inbox: r.get(7)?,
    })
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

/// Which column mirrors a Gmail label.
fn column(label: &str) -> &'static str {
    match label {
        "INBOX" => "in_inbox",
        _ => "unread",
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
    tx.execute("DELETE FROM threads WHERE id = ?1", [&t.id])?;
    tx.execute(
        "INSERT INTO threads VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            t.id, t.subject, t.sender, t.snippet, t.date, t.unread, t.in_inbox, t.whole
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
    // What you did here wins over what Gmail said before it heard about it.
    for label in ["INBOX", "UNREAD"] {
        let col = column(label);
        tx.execute(
            &format!(
                "UPDATE threads SET {col} = p.wanted FROM pending p
                 WHERE threads.id = ?1 AND p.thread = ?1 AND p.label = ?2"
            ),
            [&t.id, label],
        )?;
    }
    Ok(())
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
        let before = if version == 1 { FROM_1 } else { "" };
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
        let here: Option<(bool, bool, bool)> = tx
            .query_row(
                "SELECT whole, unread, in_inbox FROM threads WHERE id = ?1",
                [&t.id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        if email.as_deref() == Some(me) && here.is_none_or(|(whole, ..)| t.whole && !whole) {
            let mut t = t.clone();
            let newer_here = self.certain().get(&t.id).is_some_and(|at| *at > asked);
            if let (Some((_, unread, in_inbox)), true) = (here, newer_here) {
                (t.unread, t.in_inbox) = (unread, in_inbox);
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
        Ok(())
    }

    /// Drops every conversation that is not in `ids`, except those with unsent changes.
    pub fn keep_only(&self, ids: &HashSet<String>) -> Result<()> {
        let mut db = self.db();
        let tx = db.transaction()?;
        let all: Vec<String> = tx
            .prepare("SELECT id FROM threads WHERE id NOT IN (SELECT thread FROM pending)")?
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
            "{ROW} WHERE in_inbox = 1 AND date >= ?1 ORDER BY date DESC, id"
        ))?;
        let rows = q
            .query_map([from.unwrap_or(i64::MIN)], row)?
            .collect::<rusqlite::Result<_>>()?;
        Ok(Rows {
            rows,
            more: from.is_some(),
        })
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
            "{ROW} WHERE rowid IN (SELECT rowid FROM words WHERE words MATCH ?1) ORDER BY date DESC, id LIMIT ?2"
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

    /// Changes the local copy and remembers to tell Gmail. A newer change to the same label replaces the older one.
    pub fn set_label(&self, thread: &str, label: &str, on: bool) -> Result<()> {
        let mut db = self.db();
        let tx = db.transaction()?;
        let col = column(label);
        let changed = tx.execute(
            &format!("UPDATE threads SET {col} = ?2 WHERE id = ?1 AND {col} <> ?2"),
            params![thread, on],
        )?;
        if changed > 0 {
            tx.execute(
                "INSERT OR REPLACE INTO pending (thread, label, wanted) VALUES (?1, ?2, ?3)",
                params![thread, label, on],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn pending(&self) -> Result<Vec<Pending>> {
        let db = self.db();
        let mut q = db.prepare("SELECT seq, thread, label, wanted FROM pending ORDER BY seq")?;
        let rows = q.query_map([], |r| {
            Ok(Pending {
                seq: r.get(0)?,
                thread: r.get(1)?,
                label: r.get(2)?,
                on: r.get(3)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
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
            "DELETE FROM pending; DELETE FROM messages; DELETE FROM threads; DELETE FROM meta; VACUUM;",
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
