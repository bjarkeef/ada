mod account;
mod ai;
mod error;
mod files;
#[cfg(windows)]
mod frame;
mod google;
mod mail;
mod ollama;
mod secrets;
mod store;
mod updates;

use account::{Account, AdaState, Status};
use ai::Ai;
use error::{Error, Result};
use google::{Endpoints, Google};
use ollama::{LocalModel, Ollama};
use secrets::Secrets;
use serde::Deserialize;
use std::{collections::HashMap, sync::Arc};
use store::{Conversation, Label, Row, Rows, Store};
use tauri::{AppHandle, Emitter, Manager, State, window::Color};
use tauri_plugin_opener::OpenerExt;
use updates::Updates;

type Ada<'a> = State<'a, Arc<Account>>;

#[derive(Deserialize)]
struct Key {
    id: String,
    secret: String,
}

/// Gives the Windows title bar and edge the colours of the screen. A Mac window is fine as it comes.
/// `dark` is empty while Ada follows the system.
#[tauri::command]
fn color_frame(window: tauri::WebviewWindow, dark: Option<bool>, canvas: Color, edge: Color) {
    #[cfg(windows)]
    frame::color(&window, dark, canvas, edge);
    #[cfg(not(windows))]
    let _ = (window, dark, canvas, edge);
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
async fn put_off(ada: Ada<'_>) -> Result<Vec<Row>> {
    ada.store.put_off()
}

#[tauri::command]
async fn labels(ada: Ada<'_>) -> Result<Vec<Label>> {
    ada.store.labels()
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
    let window = app.clone();
    let news = move || {
        let _ = window.emit("mail-changed", ());
    };
    ada.sync(&news).await?;
    let ada = Arc::clone(&ada);
    // If this ends early, such as offline, the next sync starts it again.
    sort_soon(&app, &ada);
    tauri::async_runtime::spawn(async move {
        ada.fill(|| {
            news();
            let (ada, news) = (Arc::clone(&ada), news.clone());
            tauri::async_runtime::spawn(async move { ada.sort_more(news).await });
        })
        .await
    });
    Ok(())
}

/// Whether something waits because Google limits how much Ada may fetch per minute.
#[tauri::command]
fn held_up(ada: Ada) -> bool {
    ada.is_held_up()
}

/// Sorts in the background. What goes wrong shows in `ada_state`, and the next sync tries again.
fn sort_soon(app: &AppHandle, ada: &Arc<Account>) {
    let (app, ada) = (app.clone(), Arc::clone(ada));
    tauri::async_runtime::spawn(async move {
        ada.sort(|| {
            let _ = app.emit("mail-changed", ());
        })
        .await
    });
}

/// Tells Google in the background. If this fails the change stays queued, and the next sync sends it.
fn send_soon(ada: &Ada) {
    let ada = Arc::clone(ada);
    tauri::async_runtime::spawn(async move { ada.flush().await });
}

#[tauri::command]
async fn set_archived(ada: Ada<'_>, id: String, archived: bool) -> Result<()> {
    ada.store.set_label(&id, "INBOX", !archived)?;
    send_soon(&ada);
    Ok(())
}

#[tauri::command]
async fn mark_read(ada: Ada<'_>, id: String) -> Result<()> {
    ada.store.set_label(&id, "UNREAD", false)?;
    send_soon(&ada);
    Ok(())
}

#[tauri::command]
async fn set_starred(ada: Ada<'_>, id: String, starred: bool) -> Result<()> {
    ada.store.set_label(&id, "STARRED", starred)?;
    send_soon(&ada);
    Ok(())
}

/// Adds or removes one of the person's own labels.
#[tauri::command]
async fn set_label(ada: Ada<'_>, id: String, label: String, on: bool) -> Result<()> {
    if !ada.store.labels()?.iter().any(|l| l.id == label) {
        return Err(Error::Internal("that label is gone.".into()));
    }
    ada.store.set_label(&id, &label, on)?;
    send_soon(&ada);
    Ok(())
}

#[tauri::command]
async fn make_label(ada: Ada<'_>, name: String) -> Result<Label> {
    ada.make_label(&name).await
}

/// Puts mail off until then. Without a time it goes back where it was.
#[tauri::command]
async fn set_later(ada: Ada<'_>, id: String, until: Option<i64>) -> Result<()> {
    ada.store.set_later(&id, until)?;
    send_soon(&ada);
    Ok(())
}

/// Puts it in the inbox as if it had arrived at `at`, or now.
#[tauri::command]
async fn bring_back(ada: Ada<'_>, id: String, at: Option<i64>) -> Result<()> {
    ada.store.bring_back(&id, at.unwrap_or_else(store::now))?;
    send_soon(&ada);
    Ok(())
}

#[tauri::command]
async fn ada_state(ada: Ada<'_>) -> Result<AdaState> {
    ada.ada()
}

#[tauri::command]
async fn set_sorting(app: AppHandle, ada: Ada<'_>, on: bool) -> Result<()> {
    ada.set_sorting(on)?;
    sort_soon(&app, &ada);
    send_soon(&ada);
    Ok(())
}

/// Whether a model on your own computers sorts, instead of Claude.
#[tauri::command]
async fn set_local(app: AppHandle, ada: Ada<'_>, on: bool) -> Result<()> {
    ada.set_local(on)?;
    sort_soon(&app, &ada);
    send_soon(&ada);
    Ok(())
}

#[tauri::command]
async fn local_models(ada: Ada<'_>) -> Result<Vec<LocalModel>> {
    ada.local_models().await
}

#[tauri::command]
async fn set_local_model(app: AppHandle, ada: Ada<'_>, model: String) -> Result<()> {
    ada.set_local_model(&model).await?;
    sort_soon(&app, &ada);
    Ok(())
}

#[tauri::command]
async fn set_model(app: AppHandle, ada: Ada<'_>, model: String) -> Result<()> {
    ada.set_model(&model)?;
    sort_soon(&app, &ada);
    send_soon(&ada);
    Ok(())
}

#[tauri::command]
async fn set_claude_key(app: AppHandle, ada: Ada<'_>, key: String) -> Result<()> {
    ada.set_claude_key(&key).await?;
    sort_soon(&app, &ada);
    Ok(())
}

#[tauri::command]
async fn resort(ada: Ada<'_>, id: String, kind: String) -> Result<()> {
    ada.store.resort(&id, &kind)?;
    send_soon(&ada);
    Ok(())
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
fn outside_world() -> (Endpoints, Secrets, Ai, Ollama) {
    #[cfg(debug_assertions)]
    if let Ok(base) = std::env::var("ADA_FAKE_GOOGLE") {
        return (
            Endpoints::local(&base),
            Secrets::Memory(Arc::default()),
            Ai {
                base: Some(base.clone()),
            },
            Ollama::new(Some(base)),
        );
    }
    (Endpoints::default(), Secrets::System, Ai::default(), Ollama::new(None))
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
            let (at, secrets, ai, ollama) = outside_world();
            let account = Arc::new(Account::new(
                Store::open(&dir.join("mail.db"))?,
                Google::new(at),
                secrets,
                ai,
                ollama,
            ));
            app.manage(account);
            #[cfg(windows)]
            if let Some(window) = app.get_webview_window("main") {
                frame::hide_title(&window);
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            color_frame,
            status,
            sign_in,
            cancel_sign_in,
            sign_out,
            inbox,
            put_off,
            labels,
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
            set_starred,
            set_label,
            make_label,
            set_later,
            bring_back,
            ada_state,
            set_sorting,
            set_model,
            set_local,
            local_models,
            set_local_model,
            set_claude_key,
            resort,
            look_for_update,
            install_update
        ])
        .run(tauri::generate_context!())
        .expect("Ada could not start");
}
