pub mod certs;
pub mod config;
pub mod hosts;
pub mod mitm;
pub mod providers;
pub mod slots;
pub mod traffic;
pub mod websearch;

use crate::certs::{
    MitmCertAuthority, install_ca_cert as install_root_ca, is_ca_cert_trusted, is_ca_dir_trusted,
};
use crate::config::{
    AppConfig, ModelInfo, ModelTarget, ProviderConfig, WebSearchStrategy, config_file_path,
    data_root_dir, load_config_from, save_config_to,
};
use crate::hosts::{
    disable_hosts_redirect, enable_hosts_redirect, has_celestial_hosts_entries,
};
use crate::mitm::{MitmRuntimeDeps, MitmServerHandle, spawn_mitm_server};
use crate::providers::fetch_models_for_provider;
use crate::slots::{AntigravitySlotInfo, QuotaSnapshot, SlotCatalog};
use crate::traffic::{TrafficRecord, TrafficRing};
use crate::websearch::{SearchHit, execute_public_mcp_search};
use serde::Serialize;
use std::path::PathBuf;
use std::sync::{Arc, RwLock};
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, RunEvent, State, WindowEvent};
use tokio::sync::Mutex as AsyncMutex;

pub struct AppState {
    pub config: Arc<RwLock<AppConfig>>,
    pub config_path: PathBuf,
    pub ca_dir: PathBuf,
    pub slots: SlotCatalog,
    pub traffic: TrafficRing,
    pub mitm_handle: AsyncMutex<Option<MitmServerHandle>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct MitmStatus {
    pub running: bool,
    pub hosts_active: bool,
    pub ca_trusted: bool,
    pub port: u16,
    pub ca_path: String,
    pub capture_full: bool,
}

#[must_use]
pub fn is_process_elevated() -> bool {
    #[cfg(target_os = "windows")]
    {
        winreg::RegKey::predef(winreg::enums::HKEY_USERS)
            .open_subkey("S-1-5-19")
            .is_ok()
    }
    #[cfg(not(target_os = "windows"))]
    {
        true
    }
}

pub fn ensure_windows_admin_or_relaunch() {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;

        if is_process_elevated() || std::env::var_os("CELESTIAL_SKIP_ADMIN_CHECK").is_some() {
            return;
        }
        if std::env::args().any(|a| a == "--elevated-relaunch") {
            let _ = std::process::Command::new("powershell")
                .args([
                    "-NoProfile",
                    "-WindowStyle",
                    "Hidden",
                    "-Command",
                    "Add-Type -AssemblyName System.Windows.Forms; [void][System.Windows.Forms.MessageBox]::Show('Celestial requires Administrator privileges to bind port 443 and manage hosts.', 'Celestial - Administrator Required', 'OK', 'Warning')",
                ])
                .creation_flags(CREATE_NO_WINDOW)
                .status();
            std::process::exit(1);
        }
        if let Ok(exe) = std::env::current_exe() {
            let _ = std::process::Command::new("powershell")
                .args([
                    "-NoProfile",
                    "-WindowStyle",
                    "Hidden",
                    "-Command",
                    "Remove-Item Env:__COMPAT_LAYER -ErrorAction SilentlyContinue; Start-Process -FilePath $env:CELESTIAL_SELF_EXE -ArgumentList '--elevated-relaunch' -Verb RunAs",
                ])
                .env_remove("__COMPAT_LAYER")
                .env("CELESTIAL_SELF_EXE", &exe)
                .creation_flags(CREATE_NO_WINDOW)
                .spawn();
        }
        std::process::exit(0);
    }
}

fn persist_config(state: &AppState) -> Result<(), String> {
    let snapshot = state.config.read().unwrap_or_else(|e| e.into_inner()).clone();
    save_config_to(&state.config_path, &snapshot)
}

async fn shutdown_mitm_clean(state: &AppState) {
    let handle = state.mitm_handle.lock().await.take();
    if let Some(h) = handle {
        h.stop().await;
    }
    let _ = disable_hosts_redirect();
}

fn show_main_window(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.show();
        let _ = win.unminimize();
        let _ = win.set_focus();
    }
}

fn notify_minimized_to_tray(mitm_running: bool) {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let msg = if mitm_running {
            "Celestial is minimized to the system tray. MITM remains active."
        } else {
            "Celestial is minimized to the system tray."
        };
        let ps = format!(
            "Add-Type -AssemblyName System.Windows.Forms; \
             Add-Type -AssemblyName System.Drawing; \
             $n = New-Object System.Windows.Forms.NotifyIcon; \
             $n.Icon = [System.Drawing.SystemIcons]::Information; \
             $n.BalloonTipTitle = 'Celestial'; \
             $n.BalloonTipText = '{msg}'; \
             $n.Visible = $true; \
             $n.ShowBalloonTip(3500); \
             Start-Sleep -Milliseconds 4000; \
             $n.Dispose()"
        );
        std::thread::spawn(move || {
            let _ = std::process::Command::new("powershell")
                .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &ps])
                .creation_flags(CREATE_NO_WINDOW)
                .output();
        });
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = mitm_running;
    }
}

async fn build_status_snapshot(state: &AppState) -> MitmStatus {
    let running = state.mitm_handle.lock().await.is_some();
    let cfg = state.config.read().unwrap_or_else(|e| e.into_inner());
    MitmStatus {
        running,
        hosts_active: has_celestial_hosts_entries(),
        ca_trusted: is_ca_dir_trusted(&state.ca_dir),
        port: cfg.mitm_port,
        ca_path: state.ca_dir.join("rootCA.crt").to_string_lossy().into_owned(),
        capture_full: cfg.capture_full,
    }
}

async fn start_mitm_if_stopped(app: &AppHandle, state: &AppState) -> Result<MitmStatus, String> {
    let mut handle_guard = state.mitm_handle.lock().await;
    if handle_guard.is_none() {
        let auth = MitmCertAuthority::load_or_generate(&state.ca_dir)?;
        if !is_ca_cert_trusted(&auth) {
            install_root_ca(&auth)?;
        }
        let port = state.config.read().unwrap_or_else(|e| e.into_inner()).mitm_port;
        let deps = MitmRuntimeDeps {
            config: Arc::clone(&state.config),
            slots: state.slots.clone(),
            traffic: state.traffic.clone(),
            ca_dir: state.ca_dir.clone(),
            app_handle: Some(app.clone()),
        };
        let handle = spawn_mitm_server(deps, port).await?;
        if let Err(err) = enable_hosts_redirect(handle.ipv6_bound) {
            handle.stop().await;
            return Err(err);
        }
        *handle_guard = Some(handle);
    }
    drop(handle_guard);
    Ok(build_status_snapshot(state).await)
}

#[tauri::command]
async fn get_status(state: State<'_, AppState>) -> Result<MitmStatus, String> {
    Ok(build_status_snapshot(&state).await)
}

#[tauri::command]
async fn toggle_mitm(app: AppHandle, state: State<'_, AppState>) -> Result<MitmStatus, String> {
    let mut handle_guard = state.mitm_handle.lock().await;
    if let Some(handle) = handle_guard.take() {
        handle.stop().await;
        disable_hosts_redirect()?;
        drop(handle_guard);
        let status = build_status_snapshot(&state).await;
        let _ = app.emit("mitm-status-changed", &status);
        Ok(status)
    } else {
        drop(handle_guard);
        let status = start_mitm_if_stopped(&app, &state).await?;
        let _ = app.emit("mitm-status-changed", &status);
        Ok(status)
    }
}

#[tauri::command]
async fn minimize_to_tray(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    let mitm_running = state.mitm_handle.lock().await.is_some();
    if let Some(win) = app.get_webview_window("main") {
        win.hide().map_err(|e| format!("failed hiding window: {e}"))?;
    }
    notify_minimized_to_tray(mitm_running);
    Ok(())
}

#[tauri::command]
async fn quit_app(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    shutdown_mitm_clean(&state).await;
    app.exit(0);
    Ok(())
}

#[tauri::command]
async fn set_capture_full(enabled: bool, state: State<'_, AppState>) -> Result<bool, String> {
    state.config.write().unwrap_or_else(|e| e.into_inner()).capture_full = enabled;
    persist_config(&state)?;
    Ok(enabled)
}

#[tauri::command]
async fn install_ca_cert(state: State<'_, AppState>) -> Result<String, String> {
    let auth = MitmCertAuthority::load_or_generate(&state.ca_dir)?;
    install_root_ca(&auth)
}

#[tauri::command]
async fn get_slots(state: State<'_, AppState>) -> Result<Vec<AntigravitySlotInfo>, String> {
    let mappings = state.config.read().unwrap_or_else(|e| e.into_inner()).mappings.clone();
    Ok(state.slots.list_with_mappings(&mappings))
}

#[tauri::command]
async fn get_quota(state: State<'_, AppState>) -> Result<QuotaSnapshot, String> {
    Ok(state.slots.get_quota())
}

#[tauri::command]
async fn fetch_quota(app: AppHandle, state: State<'_, AppState>) -> Result<QuotaSnapshot, String> {
    let snap = state.slots.active_fetch_quota().await?;
    let _ = app.emit("quota-updated", &snap);
    Ok(snap)
}

#[tauri::command]
async fn set_mapping(
    family: String,
    target: ModelTarget,
    state: State<'_, AppState>,
) -> Result<Vec<AntigravitySlotInfo>, String> {
    let clean = family.trim().to_ascii_lowercase();
    if clean.is_empty() {
        return Err("slot family cannot be empty".to_owned());
    }
    state.config.write().unwrap_or_else(|e| e.into_inner()).mappings.insert(clean, target);
    persist_config(&state)?;
    get_slots(state).await
}

#[tauri::command]
async fn remove_mapping(
    family: String,
    state: State<'_, AppState>,
) -> Result<Vec<AntigravitySlotInfo>, String> {
    state.config.write().unwrap_or_else(|e| e.into_inner()).mappings.remove(family.trim());
    persist_config(&state)?;
    get_slots(state).await
}

#[tauri::command]
async fn get_providers(state: State<'_, AppState>) -> Result<Vec<ProviderConfig>, String> {
    Ok(state.config.read().unwrap_or_else(|e| e.into_inner()).providers.clone())
}

#[tauri::command]
async fn save_provider(
    provider: ProviderConfig,
    state: State<'_, AppState>,
) -> Result<Vec<ProviderConfig>, String> {
    {
        let mut cfg = state.config.write().unwrap_or_else(|e| e.into_inner());
        if let Some(existing) = cfg.providers.iter_mut().find(|p| p.id == provider.id) {
            let prev_models = existing.models.clone();
            *existing = provider;
            if existing.models.is_empty() {
                existing.models = prev_models;
            }
        } else {
            cfg.providers.push(provider);
        }
    }
    persist_config(&state)?;
    Ok(state.config.read().unwrap_or_else(|e| e.into_inner()).providers.clone())
}

#[tauri::command]
async fn delete_provider(
    provider_id: String,
    state: State<'_, AppState>,
) -> Result<Vec<ProviderConfig>, String> {
    {
        let mut cfg = state.config.write().unwrap_or_else(|e| e.into_inner());
        cfg.providers.retain(|p| p.id != provider_id);
        cfg.mappings.retain(|_, t| t.provider_id != provider_id);
    }
    persist_config(&state)?;
    Ok(state.config.read().unwrap_or_else(|e| e.into_inner()).providers.clone())
}

#[tauri::command]
async fn fetch_provider_models(
    provider_id: String,
    state: State<'_, AppState>,
) -> Result<Vec<ModelInfo>, String> {
    let provider = state
        .config
        .read().unwrap_or_else(|e| e.into_inner())
        .providers
        .iter()
        .find(|p| p.id == provider_id)
        .cloned()
        .ok_or_else(|| format!("provider '{provider_id}' not found"))?;

    let models = fetch_models_for_provider(&provider).await?;
    {
        let mut cfg = state.config.write().unwrap_or_else(|e| e.into_inner());
        if let Some(p) = cfg.providers.iter_mut().find(|p| p.id == provider_id) {
            p.models = models.clone();
        }
    }
    persist_config(&state)?;
    Ok(models)
}

#[tauri::command]
async fn get_traffic(state: State<'_, AppState>) -> Result<Vec<TrafficRecord>, String> {
    Ok(state.traffic.list())
}

#[tauri::command]
async fn clear_traffic(state: State<'_, AppState>) -> Result<(), String> {
    state.traffic.clear();
    Ok(())
}

#[tauri::command]
async fn get_web_search_strategy(state: State<'_, AppState>) -> Result<WebSearchStrategy, String> {
    Ok(state
        .config
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .web_search_strategy)
}

#[tauri::command]
async fn set_web_search_strategy(
    strategy: WebSearchStrategy,
    state: State<'_, AppState>,
) -> Result<WebSearchStrategy, String> {
    state
        .config
        .write()
        .unwrap_or_else(|e| e.into_inner())
        .web_search_strategy = strategy;
    persist_config(&state)?;
    Ok(strategy)
}

#[tauri::command]
async fn test_web_search(
    query: String,
    strategy: WebSearchStrategy,
) -> Result<Vec<SearchHit>, String> {
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(15))
        .use_rustls_tls()
        .build()
        .map_err(|e| format!("failed building search HTTP client: {e}"))?;
    execute_public_mcp_search(&client, strategy, &query, 6).await
}

pub fn run() {
    let data_dir = data_root_dir();
    let config_path = config_file_path();
    let cfg = load_config_from(&config_path).unwrap_or_default();
    let slots = SlotCatalog::new();
    slots.configure_alias_cache(data_dir.join("slot_aliases.json"));
    let state = AppState {
        config: Arc::new(RwLock::new(cfg)),
        config_path,
        ca_dir: data_dir.join("mitm"),
        slots,
        traffic: TrafficRing::new(),
        mitm_handle: AsyncMutex::new(None),
    };

    let builder = tauri::Builder::default()
        .manage(state)
        .setup(|app| {
            let show_item = MenuItem::with_id(app, "show", "Show Celestial", true, None::<&str>)?;
            let quit_item =
                MenuItem::with_id(app, "quit", "Quit (Turn Off MITM)", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&show_item, &quit_item])?;

            let mut tray_builder = TrayIconBuilder::with_id("celestial-tray")
                .menu(&menu)
                .tooltip("Celestial - Simple Antigravity MITM")
                .show_menu_on_left_click(false)
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "show" => show_main_window(app),
                    "quit" => {
                        let app_handle = app.clone();
                        tauri::async_runtime::spawn(async move {
                            let st = app_handle.state::<AppState>();
                            shutdown_mitm_clean(&st).await;
                            app_handle.exit(0);
                        });
                    }
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        show_main_window(tray.app_handle());
                    }
                });

            if let Some(icon) = app.default_window_icon() {
                tray_builder = tray_builder.icon(icon.clone());
            }
            tray_builder.build(app)?;

            let auto_app = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                let st = auto_app.state::<AppState>();
                if let Ok(status) = start_mitm_if_stopped(&auto_app, &st).await {
                    let _ = auto_app.emit("mitm-status-changed", &status);
                }
            });

            let hydrate_app = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                let st = hydrate_app.state::<AppState>();
                if let Ok(snap) = st.slots.active_fetch_quota().await {
                    let _ = hydrate_app.emit("quota-updated", &snap);
                }
            });

            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.emit("close-requested", ());
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_status,
            toggle_mitm,
            minimize_to_tray,
            quit_app,
            set_capture_full,
            install_ca_cert,
            get_slots,
            get_quota,
            fetch_quota,
            set_mapping,
            remove_mapping,
            get_providers,
            save_provider,
            delete_provider,
            fetch_provider_models,
            get_traffic,
            clear_traffic,
            get_web_search_strategy,
            set_web_search_strategy,
            test_web_search,
        ]);

    let built = match builder.build(tauri::generate_context!()) {
        Ok(app) => app,
        Err(err) => {
            eprintln!("Celestial Tauri build error: {err}");
            return;
        }
    };

    built.run(|app_handle, event| {
        if let RunEvent::Exit = event {
            let st = app_handle.state::<AppState>();
            tauri::async_runtime::block_on(shutdown_mitm_clean(&st));
        }
    });
}
