//! Turns Gmail's JSON into the few fields Ada shows.

use crate::files;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashSet};

#[derive(Deserialize)]
pub struct GmailThread {
    pub id: String,
    #[serde(default)]
    pub messages: Vec<GmailMessage>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GmailMessage {
    pub id: String,
    #[serde(default)]
    pub label_ids: Vec<String>,
    #[serde(default)]
    pub snippet: String,
    #[serde(default)]
    pub internal_date: String,
    #[serde(default)]
    pub payload: Part,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Part {
    pub part_id: String,
    pub mime_type: String,
    pub filename: String,
    pub headers: Vec<Header>,
    pub body: Body,
    pub parts: Vec<Part>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Header {
    pub name: String,
    pub value: String,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Body {
    pub data: Option<String>,
    /// Gmail makes a new one for every answer, so it is never saved.
    pub attachment_id: Option<String>,
    pub size: u64,
}

/// A file that came with a message. Its contents stay in Gmail until asked for.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct File {
    pub name: String,
    pub size: u64,
    /// Where it sits in the message. None when Gmail does not hand it out as a file.
    pub part: Option<String>,
    /// Whether Ada may open it, or only save it.
    pub opens: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Thread {
    pub id: String,
    pub subject: String,
    pub sender: String,
    pub snippet: String,
    pub date: i64,
    pub unread: bool,
    pub in_inbox: bool,
    pub starred: bool,
    /// The ids of the labels the person made. Gmail's own have fixed names and are left out.
    pub labels: Vec<String>,
    /// False while only the names, the subject and the first words are here.
    pub whole: bool,
    pub messages: Vec<Message>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Message {
    pub id: String,
    pub date: i64,
    pub from_name: String,
    pub from_email: String,
    pub to: String,
    pub cc: String,
    pub snippet: String,
    pub html: Option<String>,
    pub text: Option<String>,
    pub files: Vec<File>,
    pub mine: bool,
}

impl Part {
    fn header(&self, name: &str) -> &str {
        self.headers
            .iter()
            .find(|h| h.name.eq_ignore_ascii_case(name))
            .map_or("", |h| h.value.as_str())
    }

    /// The name a message's text uses to place this part.
    pub fn content_id(&self) -> &str {
        self.header("Content-ID").trim().trim_matches(['<', '>'])
    }

    /// The kind of picture this is, if it is one the window can show.
    pub fn picture(&self) -> Option<&'static str> {
        match self.mime_type.to_ascii_lowercase().as_str() {
            "image/png" => Some("image/png"),
            "image/jpeg" | "image/jpg" => Some("image/jpeg"),
            "image/gif" => Some("image/gif"),
            "image/webp" => Some("image/webp"),
            _ => None,
        }
    }

    /// The pictures this message shows inside its text.
    pub fn placed_pictures(&self) -> Vec<&Part> {
        let placed = placed_ids(&Contents::of(self).html.unwrap_or_default());
        let mut all = self.all();
        all.retain(|p| p.picture().is_some() && placed.contains(p.content_id()));
        all
    }

    /// This part and everything inside it, in reading order.
    pub fn all(&self) -> Vec<&Part> {
        let mut found = vec![];
        let mut todo = vec![self];
        while let Some(part) = todo.pop() {
            found.push(part);
            todo.extend(part.parts.iter().rev());
        }
        found
    }

    fn decode(&self, data: &str) -> String {
        let bytes = bytes(data).unwrap_or_default();
        // Gmail normally hands over UTF-8 whatever the header says, so the header is the fallback.
        match String::from_utf8(bytes) {
            Ok(text) => text,
            Err(e) => {
                let kind = self.header("Content-Type").to_ascii_lowercase();
                let name = kind
                    .split("charset=")
                    .nth(1)
                    .map(|c| c.trim_start_matches('"'))
                    .and_then(|c| c.split(['"', ';', ' ']).next())
                    .unwrap_or("windows-1252");
                let encoding = encoding_rs::Encoding::for_label(name.as_bytes()).unwrap_or(encoding_rs::WINDOWS_1252);
                encoding.decode(e.as_bytes()).0.into_owned()
            }
        }
    }
}

/// Gmail's way of writing bytes as text.
pub fn bytes(data: &str) -> Option<Vec<u8>> {
    URL_SAFE_NO_PAD.decode(data.trim_end_matches('=')).ok()
}

/// What a message is made of, once its nesting is gone.
#[derive(Default)]
struct Contents {
    html: Option<String>,
    text: Option<String>,
    files: Vec<File>,
}

impl Contents {
    /// Goes through the parts in reading order. Text that continues after a picture or a file is joined up again.
    fn of(message: &Part) -> Self {
        let mut found = Self::default();
        let mut files = vec![];
        let mut todo = vec![message];
        while let Some(part) = todo.pop() {
            let kind = part.mime_type.to_ascii_lowercase();
            if !part.filename.is_empty() {
                files.push((Some(part), File::of(part)));
                continue;
            }
            let slot = match kind.as_str() {
                "text/html" => &mut found.html,
                "text/plain" => &mut found.text,
                // Someone else's whole mail, attached without a name.
                "message/rfc822" => {
                    let name = "Attached mail".into();
                    files.push((
                        None,
                        File {
                            name,
                            size: 0,
                            part: None,
                            opens: false,
                        },
                    ));
                    continue;
                }
                _ => {
                    todo.extend(part.parts.iter().rev());
                    continue;
                }
            };
            if let Some(data) = &part.body.data {
                let more = part.decode(data);
                match slot {
                    Some(so_far) => {
                        so_far.push('\n');
                        so_far.push_str(&more);
                    }
                    None => *slot = Some(more),
                }
            }
        }
        // A picture the text places is already in view there. Everything else is listed, so nothing goes unseen.
        let ids = placed_ids(found.html.as_deref().unwrap_or_default());
        let placed = |p: &Part| p.picture().is_some() && ids.contains(p.content_id());
        found.files = files
            .into_iter()
            .filter(|(part, _)| !part.is_some_and(placed))
            .map(|(_, file)| file)
            .collect();
        found
    }
}

impl File {
    fn of(part: &Part) -> Self {
        Self {
            name: part.filename.clone(),
            size: part.body.size,
            part: Some(part.part_id.clone()),
            opens: files::opens(&part.filename),
        }
    }
}

/// The names of the parts that a message's HTML places, from addresses such as cid:logo@example.
fn placed_ids(html: &str) -> HashSet<String> {
    let mut found = HashSet::new();
    let mut rest = after(html, "cid:");
    while !rest.is_empty() {
        let end = rest.find(|c: char| c.is_whitespace() || "\"'<>)".contains(c));
        let id = &rest[..end.unwrap_or(rest.len())];
        found.insert(unescape(&html_escape::decode_html_entities(id)));
        rest = after(rest, "cid:");
    }
    found.remove("");
    found
}

/// Turns %40 back into @, and so on.
fn unescape(address: &str) -> String {
    let mut out = vec![];
    let mut rest = address.as_bytes();
    while let [first, tail @ ..] = rest {
        let hex = tail.get(..2).filter(|_| *first == b'%');
        let byte = hex
            .and_then(|h| std::str::from_utf8(h).ok())
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        out.push(byte.unwrap_or(*first));
        rest = if byte.is_some() { &tail[2..] } else { tail };
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The words in a message's HTML, for searching. Never shown.
pub fn words(html: &str) -> String {
    let mut out = String::new();
    let mut rest = html;
    while let Some(open) = rest.find('<') {
        out.push_str(&rest[..open]);
        out.push(' ');
        rest = &rest[open..];
        let start = rest.as_bytes()[..rest.len().min(7)].to_ascii_lowercase();
        let end = if start.starts_with(b"<style") {
            "</style>"
        } else if start.starts_with(b"<script") {
            "</script>"
        } else if start.starts_with(b"<!--") {
            "-->"
        } else {
            ">"
        };
        rest = after(rest, end);
    }
    out.push_str(rest);
    html_escape::decode_html_entities(&out).into_owned()
}

/// What follows the first `end`, in any case, or nothing.
fn after<'a>(text: &'a str, end: &str) -> &'a str {
    text.as_bytes()
        .windows(end.len())
        .position(|w| w.eq_ignore_ascii_case(end.as_bytes()))
        .map_or("", |at| &text[at + end.len()..])
}

/// Splits `"Sofie Krag" <sofie@example.com>` into name and address.
pub fn address(raw: &str) -> (String, String) {
    let raw = raw.trim();
    if let (Some(open), true) = (raw.rfind('<'), raw.ends_with('>')) {
        let email = raw[open + 1..raw.len() - 1].trim().to_string();
        let name = raw[..open]
            .trim()
            .trim_matches('"')
            .replace("\\\"", "\"")
            .trim()
            .to_string();
        return (if name.is_empty() { email.clone() } else { name }, email);
    }
    (raw.to_string(), raw.to_string())
}

fn without_reply_marks(mut subject: &str) -> &str {
    while let Some((mark, rest)) = subject.split_once(':') {
        if !["re", "sv", "aw", "vs"].contains(&mark.trim().to_ascii_lowercase().as_str()) {
            break;
        }
        subject = rest.trim_start();
    }
    subject
}

/// None when nothing in the thread should be shown, such as a thread in the bin.
/// `whole` says whether Gmail was asked for the full messages.
pub fn read_thread(raw: GmailThread, me: &str, whole: bool) -> Option<Thread> {
    let has = |m: &GmailMessage, l: &str| m.label_ids.iter().any(|x| x == l);
    let shown: Vec<_> = raw
        .messages
        .into_iter()
        .filter(|m| !["DRAFT", "TRASH", "SPAM"].iter().any(|l| has(m, l)))
        .collect();
    let subject = shown.first()?.payload.header("Subject").trim();
    // Without the first message, its subject is what is left once the marks that replies add are gone.
    let subject = if whole { subject } else { without_reply_marks(subject) }.to_string();
    let unread = shown.iter().any(|m| has(m, "UNREAD"));
    let starred = shown.iter().any(|m| has(m, "STARRED"));
    let labels: BTreeSet<_> = shown.iter().flat_map(|m| &m.label_ids).cloned().collect();
    let labels = labels.into_iter().filter(|l| l.starts_with("Label_")).collect();
    let newest_in_inbox = shown.iter().rposition(|m| has(m, "INBOX"));

    let messages: Vec<Message> = shown
        .into_iter()
        .map(|m| {
            let (from_name, from_email) = address(m.payload.header("From"));
            let Contents { html, text, files } = Contents::of(&m.payload);
            Message {
                date: m.internal_date.parse().unwrap_or(0),
                mine: from_email.eq_ignore_ascii_case(me),
                from_name,
                from_email,
                to: m.payload.header("To").to_string(),
                cc: m.payload.header("Cc").to_string(),
                snippet: html_escape::decode_html_entities(&m.snippet).into_owned(),
                html,
                text,
                files,
                id: m.id,
            }
        })
        .collect();

    let last = messages.last()?;
    // Gmail lists the inbox by this date too. A reply of your own does not move the conversation.
    let date = newest_in_inbox.map_or(last.date, |i| messages[i].date);
    let other = messages.iter().rev().find(|m| !m.mine).unwrap_or(last);
    Some(Thread {
        id: raw.id,
        subject: if subject.is_empty() {
            "(no subject)".into()
        } else {
            subject
        },
        sender: other.from_name.clone(),
        snippet: last.snippet.clone(),
        date,
        unread,
        in_inbox: newest_in_inbox.is_some(),
        starred,
        labels,
        whole,
        messages,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn b64(bytes: &[u8]) -> String {
        URL_SAFE_NO_PAD.encode(bytes)
    }

    #[test]
    fn splits_addresses() {
        let pair = |a: &str, b: &str| (a.to_string(), b.to_string());
        assert_eq!(address("\"Krag, Sofie\" <s@x.dk>"), pair("Krag, Sofie", "s@x.dk"));
        assert_eq!(address("<s@x.dk>"), pair("s@x.dk", "s@x.dk"));
        assert_eq!(address("s@x.dk"), pair("s@x.dk", "s@x.dk"));
    }

    #[test]
    fn reads_nested_bodies_files_and_odd_charsets() {
        let raw = json!({"id":"t","messages":[{"id":"m","labelIds":["INBOX","UNREAD"],"internalDate":"5","snippet":"It&#39;s",
        "payload":{"mimeType":"multipart/mixed","headers":[{"name":"from","value":"Søren <s@x.dk>"},{"name":"Subject","value":"Hi"}],
        "parts":[
            {"mimeType":"multipart/alternative","parts":[
                {"mimeType":"text/plain","headers":[{"name":"Content-Type","value":"text/plain; charset=\"iso-8859-1\""}],"body":{"data":b64(&[b'b',0xe5,b'd'])}},
                {"mimeType":"text/html","body":{"data":b64("<p>båd<img src=\"cid:l\"></p>".as_bytes())}}]},
            {"mimeType":"text/plain","filename":"notes.txt","partId":"1","body":{"attachmentId":"a","size":5}},
            {"mimeType":"image/png","filename":"logo.png","headers":[{"name":"Content-ID","value":"<l>"},{"name":"Content-Disposition","value":"inline; filename=logo.png"}],"body":{"attachmentId":"b"}}
        ]}}]});
        let t = read_thread(serde_json::from_value(raw).unwrap(), "me@x.dk", true).unwrap();
        assert!(t.unread && t.in_inbox);
        assert_eq!((t.sender.as_str(), t.snippet.as_str()), ("Søren", "It's"));
        assert_eq!(t.messages[0].text.as_deref(), Some("båd"));
        assert_eq!(t.messages[0].html.as_deref(), Some("<p>båd<img src=\"cid:l\"></p>"));
        let notes = File {
            name: "notes.txt".into(),
            size: 5,
            part: Some("1".into()),
            opens: true,
        };
        assert_eq!(t.messages[0].files, [notes]);
    }

    #[test]
    fn joins_split_text_and_leaves_attached_mail_closed() {
        let text = |s: &str| json!({"mimeType":"text/plain","body":{"data":b64(s.as_bytes())}});
        let part: Part = serde_json::from_value(json!({"mimeType":"multipart/mixed","parts":[
            text("Before"),
            {"mimeType":"application/pdf","filename":"plan.pdf"},
            text("After"),
            {"mimeType":"message/rfc822","parts":[text("Not mine")]}
        ]}))
        .unwrap();
        let c = Contents::of(&part);
        assert_eq!(c.text.as_deref(), Some("Before\nAfter"));
        let files: Vec<_> = c.files.iter().map(|f| (f.name.as_str(), f.part.is_some())).collect();
        assert_eq!(files, [("plan.pdf", true), ("Attached mail", false)]);
    }

    #[test]
    fn lists_every_picture_the_text_does_not_show() {
        let picture = |kind: &str, name: &str, id: &str| json!({"mimeType":kind,"filename":name,"headers":[{"name":"Content-ID","value":id}]});
        let part: Part = serde_json::from_value(json!({"parts":[
            {"mimeType":"text/html","body":{"data":b64(b"<img src='cid:in%40x'><img src=\"CID:img10\"><img src=cid:phone>")}},
            picture("image/png", "in.png", "<in@x>"),
            picture("image/png", "ten.png", "<img10>"),
            picture("image/png", "one.png", "<img1>"),
            picture("image/heic", "phone.heic", "<phone>"),
        ]}))
        .unwrap();
        let listed: Vec<_> = Contents::of(&part).files.into_iter().map(|f| f.name).collect();
        assert_eq!(listed, ["one.png", "phone.heic"]);
        let shown: Vec<_> = part.placed_pictures().iter().map(|p| p.filename.as_str()).collect();
        assert_eq!(shown, ["in.png", "ten.png"]);
    }

    #[test]
    fn finds_the_words_in_html() {
        let html =
            "<STYLE>p{color:red}</style><p>Smørrebrød &amp; <b>kaffe</b><!-- <hidden> --><script>x()</script> 1 < 2";
        let found = words(html);
        assert_eq!(
            found.split_whitespace().collect::<Vec<_>>(),
            ["Smørrebrød", "&", "kaffe", "1"]
        );
        assert_eq!(words("<style>never closed").trim(), "");
    }

    #[test]
    fn a_line_shows_the_subject_without_reply_marks() {
        for (raw, shown) in [
            ("Re: SV: Launch: when", "Launch: when"),
            ("Launch", "Launch"),
            ("Re:", ""),
        ] {
            assert_eq!(without_reply_marks(raw), shown);
        }
    }

    #[test]
    fn hides_binned_threads_and_drafts() {
        let raw = json!({"id":"t","messages":[{"id":"a","labelIds":["TRASH"]},{"id":"b","labelIds":["DRAFT"]}]});
        assert!(read_thread(serde_json::from_value(raw).unwrap(), "me", true).is_none());
    }
}
