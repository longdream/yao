#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use anyhow::Result;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::io::Write as _;
use tauri::Manager;
use tauri::Window;
use tauri::Emitter;
use futures_util::StreamExt;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelConfig {
  pub name: String,
  pub provider: String,
  pub base_url: String,
  pub api_key: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppConfig {
  pub provider: String,
  pub base_url: String,
  pub api_key: Option<String>,
  pub model: Option<String>,
  #[serde(default)]
  pub models: Option<Vec<ModelConfig>>,
  #[serde(default)]
  pub streaming_enabled: Option<bool>,
  #[serde(default)]
  pub default_think: Option<bool>,
  #[serde(default)]
  pub max_context_messages: Option<u32>,
  #[serde(default)]
  pub temperature: Option<f64>,
}

#[tauri::command]
async fn proxy_models(config: AppConfig) -> Result<String, String> {
  let client = Client::new();
  let url = format!("{}/v1/models", config.base_url.trim_end_matches('/'));
  let mut req = client.get(url);
  if let Some(k) = config.api_key {
    req = req.bearer_auth(k);
  }
  let resp = req.send().await.map_err(|e| e.to_string())?;
  let v: serde_json::Value = resp.json().await.map_err(|e| e.to_string())?;
  let list = v.get("data").and_then(|m| m.as_array()).map(|arr| {
    arr.iter()
      .filter_map(|m| m.get("id").and_then(|n| n.as_str()).map(|s| s.to_string()))
      .collect::<Vec<String>>()
  }).unwrap_or_default();
  let result = serde_json::to_string(&list).map_err(|e| e.to_string())?;
  Ok(result)
}

#[tauri::command]
async fn proxy_chat_stream(body: String) -> Result<String, String> {
  // Return the body handle string back for processing
  Ok(body)
}

#[tauri::command]
async fn proxy_chat(handle: String) -> Result<String, String> {
  #[derive(Deserialize)]
  struct InBody { config: AppConfig, messages: Vec<Message>, model: String, #[serde(default)] think: bool }
  let parsed: InBody = serde_json::from_str(&handle).map_err(|e| e.to_string())?;
  chat_once(parsed.config, parsed.messages, parsed.model, parsed.think).await.map_err(|e| e.to_string())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Message { role: String, content: String }

async fn chat_once(config: AppConfig, messages: Vec<Message>, model: String, think: bool) -> Result<String> {
  eprintln!("[DEBUG] chat_once called with config: provider={}, baseUrl={}, apiKey={:?}", 
    config.provider, config.base_url, config.api_key.as_ref().map(|k| format!("{}...", &k[..std::cmp::min(8, k.len())])));
  let client = Client::new();
  let url = format!("{}/chat/completions", config.base_url.trim_end_matches('/'));
  eprintln!("[DEBUG] OpenAI API URL: {}", url);
  let body = serde_json::json!({
    "model": model,
    "messages": messages,
    "stream": false,
    "temperature": config.temperature.unwrap_or(0.6)
  });
  eprintln!("[DEBUG] Request body: {}", serde_json::to_string_pretty(&body).unwrap_or_default());
  let mut req = client.post(url)
    .header("Content-Type", "application/json")
    .header("User-Agent", "Yao/1.0")
    .json(&body);
  if let Some(k) = &config.api_key {
    if !k.is_empty() {
      eprintln!("[DEBUG] Using API key: {}...", &k[..std::cmp::min(8, k.len())]);
      req = req.bearer_auth(k);
    } else {
      eprintln!("[DEBUG] API key is empty");
    }
  } else {
    eprintln!("[DEBUG] No API key provided");
  }
  let resp = req.send().await?;
  let status = resp.status();
  let text = resp.text().await?;
  eprintln!("[DEBUG] Response status: {}", status);
  eprintln!("[DEBUG] Response body: {}", text);
  if let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) {
    if let Some(content) = v
      .get("choices")
      .and_then(|c| c.get(0))
      .and_then(|c| c.get("message"))
      .and_then(|m| m.get("content"))
      .and_then(|c| c.as_str())
    {
      return Ok(content.to_string());
    }
    if !status.is_success() {
      let err = v.get("error").and_then(|e| e.get("message")).and_then(|m| m.as_str()).unwrap_or(text.as_str());
      anyhow::bail!(err.to_string());
    }
  }
  anyhow::bail!(format!("openai empty response: status={} body={}", status, text))
}

#[tauri::command]
async fn get_log_path(_app: tauri::AppHandle) -> Result<String, String> {
  // Prefer executable directory /logs/app.log
  if let Ok(exe) = std::env::current_exe() {
    if let Some(dir) = exe.parent() {
      let p = dir.join("logs").join("app.log");
      return Ok(p.to_string_lossy().into_owned());
    }
  }
  // Fallback to app data dir
  let base = _app.path().app_local_data_dir().map_err(|e| e.to_string())?;
  let p = base.join("logs").join("app.log");
  Ok(p.to_string_lossy().into_owned())
}

#[tauri::command]
async fn get_conversations_path(_app: tauri::AppHandle) -> Result<String, String> {
  if let Ok(exe) = std::env::current_exe() {
    if let Some(dir) = exe.parent() {
      let p = dir.join("conversations.json");
      return Ok(p.to_string_lossy().into_owned());
    }
  }
  let base = _app.path().app_local_data_dir().map_err(|e| e.to_string())?;
  let p = base.join("conversations.json");
  Ok(p.to_string_lossy().into_owned())
}

#[tauri::command]
async fn write_log_line(_app: tauri::AppHandle, line: String) -> Result<(), String> {
  // Use exe dir logs
  let base = std::env::current_exe().map_err(|e| e.to_string())?;
  let dir = base.parent().ok_or("no parent")?.join("logs");
  std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
  let file = dir.join("app.log");
  let mut f = std::fs::OpenOptions::new()
    .create(true)
    .append(true)
    .open(file)
    .map_err(|e| e.to_string())?;
  writeln!(f, "{}", line).map_err(|e| e.to_string())?;
  Ok(())
}

#[tauri::command]
async fn get_config_path(_app: tauri::AppHandle) -> Result<String, String> {
  // Always use app data directory for safety and permission compliance
  let base = _app.path().app_local_data_dir().map_err(|e| e.to_string())?;
  
  // Ensure directory exists
  if let Err(e) = std::fs::create_dir_all(&base) {
    eprintln!("Failed to create config directory: {}", e);
  }
  
  let p = base.join("settings.json");
  Ok(p.to_string_lossy().into_owned())
}

#[tauri::command]
async fn start_chat_stream(window: Window, body: String) -> Result<String, String> {
  #[derive(Deserialize)]
  struct InBody { config: AppConfig, messages: Vec<Message>, model: String, #[serde(default)] think: bool }
  let parsed: InBody = serde_json::from_str(&body).map_err(|e| e.to_string())?;
  // simple unique id without external deps
  let millis = std::time::SystemTime::now()
    .duration_since(std::time::UNIX_EPOCH)
    .unwrap_or_else(|_| std::time::Duration::from_millis(0))
    .as_millis();
  let stream_id = format!("stream-{}", millis);
  let sid = stream_id.clone();

  // log start
  if let Ok(_path) = get_log_path(window.app_handle().clone()).await {
    let _ = write_log_line(window.app_handle().clone(), format!(
      "[chat-start] id={} model={} think={} input={}",
      stream_id,
      parsed.model,
      parsed.think,
      parsed
        .messages
        .iter()
        .rev()
        .find(|m| m.role == "user")
        .map(|m| m.content.as_str())
        .unwrap_or("")
    ))
    .await;
  }

  // spawn task
  let win = window.clone();
  tauri::async_runtime::spawn(async move {
    match chat_once(parsed.config, parsed.messages.clone(), parsed.model.clone(), parsed.think).await {
      Ok(content) => {
        // emit chunks by characters batches of 8 for smoother UI
        let mut buf = String::new();
        for (i, ch) in content.chars().enumerate() {
          buf.push(ch);
          if buf.len() >= 8 || i == content.chars().count().saturating_sub(1) {
            let _ = win.emit(&format!("chat-chunk:{}", sid), buf.clone());
            buf.clear();
          }
        }
        let _ = win.emit(&format!("chat-end:{}", sid), "");
        let _ = write_log_line(win.app_handle().clone(), format!(
          "[chat-end] id={} output_len={}",
          sid,
          content.len()
        ))
        .await;
      }
      Err(err) => {
        let _ = win.emit(&format!("chat-error:{}", sid), err.to_string());
        let _ = write_log_line(win.app_handle().clone(), format!(
          "[chat-error] id={} err={}",
          sid,
          err.to_string()
        ))
        .await;
      }
    }
  });

  Ok(stream_id)
}

#[tokio::main]
async fn main() {
  tauri::Builder::default()
    .plugin(tauri_plugin_store::Builder::new().build())
    .plugin(tauri_plugin_process::init())
    .plugin(tauri_plugin_shell::init())
    .plugin(tauri_plugin_fs::init())
    .invoke_handler(tauri::generate_handler![
      proxy_models,
      proxy_chat_stream,
      proxy_chat,
      get_log_path,
      write_log_line,
      get_config_path,
      get_conversations_path,
      start_chat_stream
    ])
    .run(tauri::generate_context!())
    .expect("error while running tauri application");
}