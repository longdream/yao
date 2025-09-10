#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use anyhow::Result;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::io::Write as _;
use tauri::Manager;
use tauri::Window;
use tauri::Emitter;
use enigo::{Enigo, Key, Keyboard, Settings};
use std::sync::{Arc, Mutex};

// 全局光标位置存储
static CURSOR_POSITION: std::sync::OnceLock<Arc<Mutex<Option<(i32, i32)>>>> = std::sync::OnceLock::new();

// 全局应用句柄存储
static APP_HANDLE: std::sync::OnceLock<Arc<Mutex<Option<tauri::AppHandle>>>> = std::sync::OnceLock::new();

#[cfg(target_os = "windows")]
use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, SetWindowsHookExW, CallNextHookEx, WH_MOUSE_LL, WM_LBUTTONDOWN};
#[cfg(target_os = "windows")]
use windows::Win32::Foundation::{POINT, WPARAM, LPARAM, LRESULT, HINSTANCE};
#[cfg(target_os = "windows")]
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_CONTROL, GetAsyncKeyState};
#[cfg(target_os = "windows")]
use windows::Win32::System::LibraryLoader::GetModuleHandleW;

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

async fn chat_once(config: AppConfig, messages: Vec<Message>, model: String, _think: bool) -> Result<String> {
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

// 获取当前鼠标光标位置
#[cfg(target_os = "windows")]
fn get_cursor_position() -> Result<(i32, i32), String> {
  unsafe {
    let mut point = POINT { x: 0, y: 0 };
    if GetCursorPos(&mut point).is_ok() {
      Ok((point.x, point.y))
    } else {
      Err("Failed to get cursor position".to_string())
    }
  }
}

#[cfg(not(target_os = "windows"))]
fn get_cursor_position() -> Result<(i32, i32), String> {
  Err("Cursor position detection not supported on this platform".to_string())
}

// 设置鼠标光标位置
#[cfg(target_os = "windows")]
fn set_cursor_position(x: i32, y: i32) -> Result<(), String> {
  use windows::Win32::UI::WindowsAndMessaging::SetCursorPos;
  unsafe {
    if SetCursorPos(x, y).is_ok() {
      Ok(())
    } else {
      Err("Failed to set cursor position".to_string())
    }
  }
}

#[cfg(not(target_os = "windows"))]
fn set_cursor_position(_x: i32, _y: i32) -> Result<(), String> {
  Err("Cursor position setting not supported on this platform".to_string())
}

// 在指定位置点击鼠标
#[cfg(target_os = "windows")]
fn click_at_position(x: i32, y: i32) -> Result<(), String> {
  use windows::Win32::UI::WindowsAndMessaging::SetCursorPos;
  use windows::Win32::UI::Input::KeyboardAndMouse::{SendInput, INPUT, INPUT_MOUSE, MOUSEINPUT};
  use windows::Win32::UI::Input::KeyboardAndMouse::{MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP};
  
  unsafe {
    // 设置光标位置
    SetCursorPos(x, y).map_err(|e| format!("Failed to set cursor position: {}", e))?;
    
    // 创建鼠标按下事件
    let input_down = INPUT {
      r#type: INPUT_MOUSE,
      Anonymous: windows::Win32::UI::Input::KeyboardAndMouse::INPUT_0 {
        mi: MOUSEINPUT {
          dx: 0,
          dy: 0,
          mouseData: 0,
          dwFlags: MOUSEEVENTF_LEFTDOWN,
          time: 0,
          dwExtraInfo: 0,
        },
      },
    };
    
    // 创建鼠标释放事件
    let input_up = INPUT {
      r#type: INPUT_MOUSE,
      Anonymous: windows::Win32::UI::Input::KeyboardAndMouse::INPUT_0 {
        mi: MOUSEINPUT {
          dx: 0,
          dy: 0,
          mouseData: 0,
          dwFlags: MOUSEEVENTF_LEFTUP,
          time: 0,
          dwExtraInfo: 0,
        },
      },
    };
    
    // 发送按下事件
    SendInput(&[input_down], std::mem::size_of::<INPUT>() as i32);
    // 短暂延迟
    std::thread::sleep(std::time::Duration::from_millis(10));
    // 发送释放事件
    SendInput(&[input_up], std::mem::size_of::<INPUT>() as i32);
    
    Ok(())
  }
}

#[cfg(not(target_os = "windows"))]
fn click_at_position(_x: i32, _y: i32) -> Result<(), String> {
  Err("Mouse clicking not supported on this platform".to_string())
}

// Windows鼠标钩子回调函数
#[cfg(target_os = "windows")]
unsafe extern "system" fn mouse_hook_proc(n_code: i32, w_param: WPARAM, l_param: LPARAM) -> LRESULT {
  if n_code >= 0 && w_param.0 as u32 == WM_LBUTTONDOWN {
    // 检查Ctrl键是否按下
    if GetAsyncKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000 != 0 {
      println!("🎯 Ctrl+Left Click detected!");
      
      // 获取鼠标位置 - 直接使用GetCursorPos而不是从钩子参数获取
      let mut point = POINT { x: 0, y: 0 };
      if GetCursorPos(&mut point).is_ok() {
        let x = point.x;
        let y = point.y;
        
        println!("📍 Mouse position: ({}, {})", x, y);
        
        // 存储光标位置
        let cursor_pos = CURSOR_POSITION.get_or_init(|| Arc::new(Mutex::new(None)));
        if let Ok(mut pos) = cursor_pos.lock() {
          *pos = Some((x, y));
        }
        
        // 获取应用句柄并显示快速输入窗口
        if let Some(app_handle_storage) = APP_HANDLE.get() {
          if let Ok(app_handle_opt) = app_handle_storage.lock() {
            if let Some(app_handle) = app_handle_opt.as_ref() {
              let app_clone = app_handle.clone();
              tauri::async_runtime::spawn(async move {
                println!("📝 Starting to show quick input window from mouse hook...");
                if let Err(e) = show_quick_input_window(app_clone).await {
                  eprintln!("❌ Failed to show quick input window: {}", e);
                } else {
                  println!("✅ Quick input window command completed successfully");
                }
              });
            }
          }
        }
        
        // 阻止默认的鼠标点击行为，防止误操作
        return LRESULT(1);
      }
    }
  }
  
  CallNextHookEx(None, n_code, w_param, l_param)
}

// 设置全局鼠标钩子
#[cfg(target_os = "windows")]
fn setup_mouse_hook() -> Result<(), String> {
  unsafe {
    let h_instance = GetModuleHandleW(None).map_err(|e| format!("Failed to get module handle: {}", e))?;
    let hook = SetWindowsHookExW(
      WH_MOUSE_LL,
      Some(mouse_hook_proc),
      HINSTANCE(h_instance.0),
      0
    ).map_err(|e| format!("Failed to set mouse hook: {}", e))?;
    
    if hook.is_invalid() {
      return Err("Failed to install mouse hook".to_string());
    }
    
    println!("✅ Global mouse hook installed successfully");
    Ok(())
  }
}

#[cfg(not(target_os = "windows"))]
fn setup_mouse_hook() -> Result<(), String> {
  Err("Mouse hook not supported on this platform".to_string())
}

#[tauri::command]
async fn simulate_text_input(text: String) -> Result<(), String> {
  println!("🔤 Starting text input simulation: {}", text);
  
  // 短暂延迟确保窗口隐藏完成
  tokio::time::sleep(std::time::Duration::from_millis(500)).await;
  
  // 获取记录的光标位置
  let cursor_pos = CURSOR_POSITION.get_or_init(|| Arc::new(Mutex::new(None)));
  let saved_position = if let Ok(pos) = cursor_pos.lock() {
    *pos
  } else {
    None
  };
  
  // 如果有保存的光标位置，先设置到该位置并点击
  if let Some((x, y)) = saved_position {
    println!("🎯 Moving cursor to saved position: ({}, {})", x, y);
    if let Err(e) = set_cursor_position(x, y) {
      println!("⚠️ Failed to set cursor position: {}", e);
    }
    
    // 点击一下确保焦点和激活文本输入位置
    println!("🖱️ Clicking at cursor position to activate");
    if let Err(e) = click_at_position(x, y) {
      println!("⚠️ Failed to click at position: {}", e);
    }
    
    // 等待点击生效
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
  } else {
    println!("⚠️ No saved cursor position found");
  }
  
  let mut enigo = Enigo::new(&Settings::default()).map_err(|e| e.to_string())?;
  
  // 逐字符输入，支持中文
  for char in text.chars() {
    if char == '\n' {
      enigo.key(Key::Return, enigo::Direction::Click).map_err(|e| e.to_string())?;
    } else {
      enigo.text(&char.to_string()).map_err(|e| e.to_string())?;
    }
    // 短暂延迟模拟自然打字
    tokio::time::sleep(std::time::Duration::from_millis(30)).await;
  }
  
  println!("✅ Text input simulation completed");
  Ok(())
}

#[tauri::command]
async fn show_quick_input_window(app: tauri::AppHandle) -> Result<(), String> {
  println!("🔍 show_quick_input_window called");
  
  if let Some(window) = app.get_webview_window("quick-input") {
    println!("✅ Found existing quick-input window, showing it");
    match window.show() {
      Ok(_) => println!("✅ Existing window.show() successful"),
      Err(e) => {
        println!("❌ Existing window.show() failed: {}", e);
        return Err(e.to_string());
      }
    }
    match window.set_focus() {
      Ok(_) => println!("✅ Existing window.set_focus() successful"),
      Err(e) => {
        println!("❌ Existing window.set_focus() failed: {}", e);
        return Err(e.to_string());
      }
    }
    match window.center() {
      Ok(_) => println!("✅ Existing window.center() successful"),
      Err(e) => println!("⚠️ Existing window.center() failed: {}", e),
    }
  } else {
    println!("🔨 Creating new quick-input window");
    println!("📍 Window URL: quick-input.html");
    println!("📐 Window size: 520x80, transparent: true, always_on_top: true");
    
    // 如果窗口不存在，创建新窗口
    let window = tauri::WebviewWindowBuilder::new(
      &app,
      "quick-input",
      tauri::WebviewUrl::App("quick-input.html".into())
    )
    .title("Yao Quick Input")
    .inner_size(520.0, 80.0)
    .resizable(false)
    .decorations(false)
    .transparent(true)
    .always_on_top(true)
    .skip_taskbar(true)
    .center()
    .build()
    .map_err(|e| {
      println!("❌ Failed to create quick-input window: {}", e);
      e.to_string()
    })?;
    
    println!("✅ Quick-input window created successfully");
    
    match window.show() {
      Ok(_) => println!("✅ New window.show() successful"),
      Err(e) => {
        println!("❌ New window.show() failed: {}", e);
        return Err(e.to_string());
      }
    }
    
    match window.set_focus() {
      Ok(_) => println!("✅ New window.set_focus() successful"),
      Err(e) => {
        println!("❌ New window.set_focus() failed: {}", e);
        return Err(e.to_string());
      }
    }
  }
  
  println!("🎉 show_quick_input_window completed successfully");
  Ok(())
}

#[tauri::command]
async fn register_global_shortcut(_app: tauri::AppHandle) -> Result<(), String> {
  // 全局快捷键已在 setup 中注册，这个命令主要用于前端确认注册状态
  Ok(())
}

#[tokio::main]
async fn main() {
  tauri::Builder::default()
    .plugin(tauri_plugin_store::Builder::new().build())
    .plugin(tauri_plugin_process::init())
    .plugin(tauri_plugin_shell::init())
    .plugin(tauri_plugin_fs::init())
    .plugin(tauri_plugin_global_shortcut::Builder::new().build())
    .setup(|app| {
      println!("🚀 Setting up application...");
      
      // 存储应用句柄供鼠标钩子使用
      let app_handle = app.handle().clone();
      let app_handle_storage = APP_HANDLE.get_or_init(|| Arc::new(Mutex::new(None)));
      if let Ok(mut handle) = app_handle_storage.lock() {
        *handle = Some(app_handle);
      }
      
      // 设置全局鼠标钩子 (Ctrl+鼠标左键)
      println!("🖱️ Setting up global mouse hook for Ctrl+Left Click...");
      match setup_mouse_hook() {
        Ok(_) => println!("✅ Global mouse hook set up successfully"),
        Err(e) => {
          println!("⚠️ Failed to set up mouse hook: {}", e);
          println!("⚠️ Ctrl+Left Click functionality will not be available");
        }
      }
      
      println!("🎉 Application setup completed successfully");
      Ok(())
    })
    .invoke_handler(tauri::generate_handler![
      proxy_models,
      proxy_chat_stream,
      proxy_chat,
      get_log_path,
      write_log_line,
      get_config_path,
      get_conversations_path,
      start_chat_stream,
      simulate_text_input,
      show_quick_input_window,
      register_global_shortcut
    ])
    .run(tauri::generate_context!())
    .expect("error while running tauri application");
}