mod account;
mod error;
mod files;
mod google;
mod mail;
mod secrets;
mod store;
mod updates;

use account::{Account, Status};
use error::{Error, Result};
use google::{Endpoints, Google};
use secrets::Secrets;
use serde::Deserialize;
use std::{collections::HashMap, sync::Arc};
use store::{Conversation, Row, Rows, Store};
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_opener::OpenerExt;
use updates::Updates;

type Ada<'a> = State<'a, Arc<Account>>;

#[derive(Deserialize)]
struct Key {
    id: String,
    secret: String,
}

#[tauri::command]
fn status(ada: Ada) -> Result<Status> {
    ada.status()
}

#[tauri::command]
async fn sign_in(app: AppHandle, ada: Ada<'_>, key: Option<Key>) -> Result<()> {
    ada.sign_in(key.map(|k| (k.id, k.secret)), |page| {
        app.opener()
            .open_url(page, None::<&str>)
            .map_err(|e| Error::Internal(format!("the browser did not open: {e}")))
    })
    .await?;
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.set_focus();
    }
    Ok(())
}

#[tauri::command]
fn cancel_sign_in(ada: Ada) {
    ada.cancel_sign_in();
}

#[tauri::command]
async fn sign_out(ada: Ada<'_>) -> Result<()> {
    ada.sign_out().await
}

#[tauri::command]
async fn inbox(ada: Ada<'_>) -> Result<Rows> {
    ada.store.inbox()
}

#[tauri::command]
async fn conversation(ada: Ada<'_>, id: String) -> Result<Option<Conversation>> {
    ada.store.conversation(&id)
}

#[tauri::command]
async fn whole_conversation(ada: Ada<'_>, id: String) -> Result<Option<Conversation>> {
    ada.whole_conversation(&id).await
}

#[tauri::command]
async fn older(app: AppHandle, ada: Ada<'_>) -> Result<()> {
    ada.older(|| {
        let _ = app.emit("mail-changed", ());
    })
    .await
}

#[tauri::command]
async fn search_saved(ada: Ada<'_>, typed: String) -> Result<Vec<Row>> {
    ada.search_saved(&typed)
}

#[tauri::command]
async fn search(ada: Ada<'_>, typed: String, count: u32) -> Result<Rows> {
    ada.search(&typed, count.min(500)).await
}

#[tauri::command]
async fn pictures(ada: Ada<'_>, message: String) -> Result<HashMap<String, String>> {
    ada.pictures(&message).await
}

/// Puts a file in Downloads and returns the name it got there. `open` also opens it, if it is a kind that is safe to.
#[tauri::command]
async fn save_file(app: AppHandle, ada: Ada<'_>, message: String, part: String, open: bool) -> Result<String> {
    let folder = app.path().download_dir().map_err(|e| Error::Internal(e.to_string()))?;
    let path = ada.save_file(&message, &part, &folder).await?;
    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    if open && files::opens(&name) {
        app.opener()
            .open_path(path.to_string_lossy(), None::<&str>)
            .map_err(|_| Error::Internal(format!("no app could open {name}. It is in Downloads.")))?;
    }
    Ok(name)
}

#[tauri::command]
fn show_file(app: AppHandle, ada: Ada, message: String, part: String) -> Result<()> {
    let path = ada
        .saved_file(&message, &part)
        .ok_or_else(|| Error::Internal("the file is no longer in Downloads.".into()))?;
    app.opener()
        .reveal_item_in_dir(path)
        .map_err(|e| Error::Internal(e.to_string()))
}

#[tauri::command]
async fn sync(app: AppHandle, ada: Ada<'_>) -> Result<()> {
    let news = move || {
        let _ = app.emit("mail-changed", ());
    };
    ada.sync(&news).await?;
    let ada = Arc::clone(&ada);
    // If this ends early, such as offline, the next sync starts it again.
    tauri::async_runtime::spawn(async move { ada.fill(news).await });
    Ok(())
}

/// Whether something waits because Google limits how much Ada may fetch per minute.
#[tauri::command]
fn held_up(ada: Ada) -> bool {
    ada.is_held_up()
}

fn change(ada: &Ada, id: &str, label: &str, on: bool) -> Result<()> {
    ada.store.set_label(id, label, on)?;
    let ada = Arc::clone(ada);
    // If this fails the change stays queued, and the next sync sends it.
    tauri::async_runtime::spawn(async move { ada.flush().await });
    Ok(())
}

#[tauri::command]
async fn set_archived(ada: Ada<'_>, id: String, archived: bool) -> Result<()> {
    change(&ada, &id, "INBOX", !archived)
}

#[tauri::command]
async fn mark_read(ada: Ada<'_>, id: String) -> Result<()> {
    change(&ada, &id, "UNREAD", false)
}

#[tauri::command]
async fn look_for_update(app: AppHandle, updates: State<'_, Updates>) -> Result<Option<String>> {
    updates.look(&app).await
}

#[tauri::command]
async fn install_update(app: AppHandle, updates: State<'_, Updates>) -> Result<()> {
    updates.install(&app).await
}

/// Debug builds can talk to a stand-in for Google, with secrets kept in memory. Release builds cannot.
fn outside_world() -> (Endpoints, Secrets) {
    #[cfg(debug_assertions)]
    if let Ok(base) = std::env::var("ADA_FAKE_GOOGLE") {
        return (Endpoints::local(&base), Secrets::Memory(Arc::default()));
    }
    (Endpoints::default(), Secrets::System)
}

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.unminimize();
                let _ = window.set_focus();
            }
        }))
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(Updates::default())
        .setup(|app| {
            let dir = app.path().app_local_data_dir()?;
            std::fs::create_dir_all(&dir)?;
            let (at, secrets) = outside_world();
            let account = Arc::new(Account::new(
                Store::open(&dir.join("mail.db"))?,
                Google::new(at),
                secrets,
            ));
            app.manage(account);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            status,
            sign_in,
            cancel_sign_in,
            sign_out,
            inbox,
            conversation,
            whole_conversation,
            older,
            search_saved,
            search,
            pictures,
            save_file,
            show_file,
            sync,
            held_up,
            set_archived,
            mark_read,
            look_for_update,
            install_update
        ])
        .run(tauri::generate_context!())
        .expect("Ada could not start");
}
