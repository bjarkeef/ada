//! Sorting new mail with a model on this computer, through Ollama. Mail never leaves the computer this way.

use crate::{
    ai::{self, LINE},
    error::{Error, Result},
    mail::Message,
    store::{Conversation, Verdict},
};
use reqwest::{Client, StatusCode, redirect};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::time::Duration;

/// Ollama's own address on every computer. Ada talks to no other, so "on this computer" stays true.
const HERE: &str = "http://127.0.0.1:11434";
/// Room for the instructions, the longest mail Ada sends and the answer. Ollama's usual 4,096 can be too short, and it
/// would then cut the mail without a word.
const CONTEXT: u32 = 8_192;
const LONGEST_ANSWER: u32 = 300;
/// A model without a graphics card needs a while for one mail.
const PATIENCE: Duration = Duration::from_secs(300);
/// Frees the memory soon after the last mail.
const STAY: &str = "1m";

pub struct Ollama {
    http: Client,
    base: String,
}

/// A model that can sort, as Settings lists it.
#[derive(Debug, Serialize, PartialEq)]
pub struct LocalModel {
    pub name: String,
    /// In bytes on the disk.
    pub size: u64,
}

#[derive(Deserialize)]
struct Models {
    #[serde(default)]
    models: Vec<Listed>,
}

#[derive(Deserialize)]
struct Listed {
    name: String,
    #[serde(default)]
    size: u64,
}

#[derive(Deserialize)]
struct Shown {
    #[serde(default)]
    capabilities: Vec<String>,
    /// Set for a model that runs on Ollama's servers and only looks like a local one.
    remote_host: Option<String>,
    remote_model: Option<String>,
}

impl Shown {
    fn runs_here(&self, name: &str) -> bool {
        let empty = |s: &Option<String>| s.as_deref().unwrap_or_default().is_empty();
        empty(&self.remote_host) && empty(&self.remote_model) && !name.ends_with("cloud")
    }

    fn can(&self, what: &str) -> bool {
        self.capabilities.iter().any(|c| c == what)
    }
}

#[derive(Deserialize)]
struct Reply {
    message: Said,
}

#[derive(Deserialize)]
struct Said {
    #[serde(default)]
    content: String,
}

/// A model that was looked at and can be used.
pub struct Ready {
    name: String,
    thinks: bool,
}

fn explain(e: reqwest::Error) -> Error {
    Error::Ai(if e.is_connect() {
        "Ollama is not running on this computer. Open it, and Ada goes on.".into()
    } else if e.is_timeout() {
        "The model took too long for one mail. Pick a smaller one in Settings.".into()
    } else if !e.is_decode() {
        "Ollama stopped before it answered. Check that it is still open.".into()
    } else {
        "Ollama sent an answer Ada could not read.".into()
    })
}

impl Ollama {
    pub fn new(base: Option<String>) -> Self {
        Self {
            // Neither a proxy nor a redirect may take mail elsewhere.
            http: Client::builder()
                .no_proxy()
                .redirect(redirect::Policy::none())
                .connect_timeout(Duration::from_secs(5))
                .timeout(PATIENCE)
                .build()
                .expect("the HTTP client has fixed settings"),
            base: base.unwrap_or_else(|| HERE.into()),
        }
    }

    async fn show(&self, name: &str) -> Result<Option<Shown>> {
        let url = format!("{}/api/show", self.base);
        let reply = self
            .http
            .post(url)
            .json(&json!({ "model": name }))
            .send()
            .await
            .map_err(explain)?;
        if reply.status() == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        Ok(Some(read(reply).await?))
    }

    /// The models on this computer that can write an answer.
    pub async fn models(&self) -> Result<Vec<LocalModel>> {
        let reply = self.http.get(format!("{}/api/tags", self.base)).send().await;
        let list: Models = read(reply.map_err(explain)?).await?;
        let mut found = vec![];
        for m in list.models {
            let shown = self.show(&m.name).await?;
            if shown.is_some_and(|s| s.runs_here(&m.name) && s.can("completion")) {
                found.push(LocalModel {
                    name: m.name,
                    size: m.size,
                });
            }
        }
        Ok(found)
    }

    /// Looks again right before mail goes to a model, because the name could stand for another one by now.
    pub async fn ready(&self, name: &str) -> Result<Ready> {
        match self.show(name).await? {
            None => Err(Error::Ai(format!(
                "Ollama no longer has {name}. Pick another model in Settings."
            ))),
            Some(s) if !s.runs_here(name) => Err(Error::Ai(format!(
                "{name} runs on Ollama's servers, so Ada does not use it. Pick another model in Settings."
            ))),
            Some(s) => Ok(Ready {
                name: name.into(),
                thinks: s.can("thinking"),
            }),
        }
    }

    pub async fn sort(&self, model: &Ready, c: &Conversation, m: &Message) -> Result<Verdict> {
        let mut ask = json!({
            "model": model.name,
            "messages": [
                // Some models and versions ignore `format`, so the shape is spelled out as well.
                {"role": "system", "content": format!("{}\n\nAnswer only with JSON that fits this schema: {}", ai::TASK, ai::schema())},
                {"role": "user", "content": ai::letter(c, m).to_string()},
            ],
            "format": ai::schema(),
            "stream": false,
            "keep_alive": STAY,
            "options": {"temperature": 0, "num_ctx": CONTEXT, "num_predict": LONGEST_ANSWER},
        });
        if model.thinks {
            ask["think"] = json!(false);
        }
        let url = format!("{}/api/chat", self.base);
        let reply = self.http.post(url).json(&ask).send().await.map_err(explain)?;
        let reply: Reply = read(reply).await?;
        // An answer that hit the limit has no closing bracket, or a wrong one, and then counts as none.
        Ok(ai::verdict(only_json(&reply.message.content)))
    }
}

/// The answer without what a model may write around it.
fn only_json(text: &str) -> Option<&str> {
    text.get(text.find('{')?..=text.rfind('}')?)
}

async fn read<T: for<'a> Deserialize<'a>>(reply: reqwest::Response) -> Result<T> {
    if reply.status().is_success() {
        return reply.json().await.map_err(explain);
    }
    let said: Value = reply.json().await.unwrap_or_default();
    let said: String = said["error"]
        .as_str()
        .unwrap_or("no reason given")
        .chars()
        .take(LINE)
        .collect();
    Err(Error::Ai(format!("Ollama could not do it: {said}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_json_in_an_answer() {
        assert_eq!(only_json("```json\n{\"a\": 1}\n```"), Some("{\"a\": 1}"));
        assert_eq!(only_json("no idea"), None);
        assert_eq!(only_json("} {"), None);
    }

    #[test]
    fn a_model_on_other_servers_is_not_local() {
        let shown = |json: Value| serde_json::from_value::<Shown>(json).unwrap();
        let local = shown(json!({"capabilities": ["completion"]}));
        assert!(local.runs_here("gemma4:12b") && !local.runs_here("gemma4:31b-cloud"));
        assert!(!shown(json!({"remote_host": "https://ollama.com:443"})).runs_here("mine"));
    }
}
