use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;
use web_sys::{Request, RequestInit, RequestMode, Response};
use std::sync::OnceLock;

mod state;
use state::WebAppState;

/// Global application state
static APP_STATE: OnceLock<WebAppState> = OnceLock::new();

/// Get or initialize the global app state
fn get_state() -> &'static WebAppState {
    APP_STATE.get_or_init(|| WebAppState::default())
}

/// WASM entry point - sets up panic hook and initializes the app
#[wasm_bindgen(start)]
pub fn start() {
    // Set up console panic hook for better error messages in browser
    #[cfg(feature = "console_error_panic_hook")]
    console_error_panic_hook::set_once();

    log("Evolver Web UI initialized");
}

/// Connect to the evolver daemon at the given URL
#[wasm_bindgen]
pub fn connect_daemon(url: String) {
    let state = get_state();
    state.set_daemon_url(url.clone());
    log(&format!("Connected to daemon at: {}", url));
}

/// Get the current status from the daemon
/// Returns a Promise that resolves to the status JSON string
#[wasm_bindgen]
pub async fn get_status() -> Result<JsValue, JsValue> {
    let state = get_state();
    let daemon_url = state.get_daemon_url();
    let url = format!("{}/status", daemon_url);

    match fetch_json(&url).await {
        Ok(json_str) => {
            state.update_status(json_str.clone());
            Ok(JsValue::from_str(&json_str))
        }
        Err(e) => {
            let error_msg = format!("Failed to get status: {}", e);
            log_error(&error_msg);
            Err(JsValue::from_str(&error_msg))
        }
    }
}

/// Send a command to the daemon (run, stop, pause, resume)
/// Returns a Promise that resolves when the command is sent
#[wasm_bindgen]
pub async fn send_command(cmd: String) -> Result<JsValue, JsValue> {
    let state = get_state();
    let daemon_url = state.get_daemon_url();
    let url = format!("{}/{}", daemon_url, cmd);

    match post_request(&url).await {
        Ok(response) => {
            log(&format!("Command '{}' sent successfully", cmd));
            Ok(JsValue::from_str(&response))
        }
        Err(e) => {
            let error_msg = format!("Failed to send command '{}': {}", cmd, e);
            log_error(&error_msg);
            Err(JsValue::from_str(&error_msg))
        }
    }
}

/// Get the list of ideas from the daemon
#[wasm_bindgen]
pub async fn get_ideas() -> Result<JsValue, JsValue> {
    let state = get_state();
    let daemon_url = state.get_daemon_url();
    let url = format!("{}/ideas", daemon_url);

    match fetch_json(&url).await {
        Ok(json_str) => Ok(JsValue::from_str(&json_str)),
        Err(e) => {
            let error_msg = format!("Failed to get ideas: {}", e);
            log_error(&error_msg);
            Err(JsValue::from_str(&error_msg))
        }
    }
}

/// Get the list of agents from the registry
#[wasm_bindgen]
pub async fn get_agents() -> Result<JsValue, JsValue> {
    let state = get_state();
    let daemon_url = state.get_daemon_url();
    let url = format!("{}/registry/agents", daemon_url);

    match fetch_json(&url).await {
        Ok(json_str) => Ok(JsValue::from_str(&json_str)),
        Err(e) => {
            let error_msg = format!("Failed to get agents: {}", e);
            log_error(&error_msg);
            Err(JsValue::from_str(&error_msg))
        }
    }
}

/// Fetch JSON from a URL using the Fetch API
async fn fetch_json(url: &str) -> Result<String, String> {
    let opts = RequestInit::new();
    opts.set_method("GET");
    opts.set_mode(RequestMode::Cors);

    let request = Request::new_with_str_and_init(url, &opts)
        .map_err(|e| format!("Failed to create request: {:?}", e))?;

    let window = web_sys::window()
        .ok_or_else(|| "No window object".to_string())?;

    let resp_value = JsFuture::from(window.fetch_with_request(&request))
        .await
        .map_err(|e| format!("Fetch failed: {:?}", e))?;

    let resp: Response = resp_value
        .dyn_into()
        .map_err(|_| "Response is not a Response object".to_string())?;

    if !resp.ok() {
        return Err(format!("HTTP error: {}", resp.status()));
    }

    let json = JsFuture::from(
        resp.text()
            .map_err(|e| format!("Failed to get response text: {:?}", e))?,
    )
    .await
    .map_err(|e| format!("Failed to read response text: {:?}", e))?;

    json.as_string()
        .ok_or_else(|| "Response is not a string".to_string())
}

/// Send a POST request to a URL
async fn post_request(url: &str) -> Result<String, String> {
    let opts = RequestInit::new();
    opts.set_method("POST");
    opts.set_mode(RequestMode::Cors);

    let request = Request::new_with_str_and_init(url, &opts)
        .map_err(|e| format!("Failed to create request: {:?}", e))?;

    let window = web_sys::window()
        .ok_or_else(|| "No window object".to_string())?;

    let resp_value = JsFuture::from(window.fetch_with_request(&request))
        .await
        .map_err(|e| format!("Fetch failed: {:?}", e))?;

    let resp: Response = resp_value
        .dyn_into()
        .map_err(|_| "Response is not a Response object".to_string())?;

    if !resp.ok() {
        return Err(format!("HTTP error: {}", resp.status()));
    }

    let json = JsFuture::from(
        resp.text()
            .map_err(|e| format!("Failed to get response text: {:?}", e))?,
    )
    .await
    .map_err(|e| format!("Failed to read response text: {:?}", e))?;

    json.as_string()
        .ok_or_else(|| "Response is not a string".to_string())
}

/// Log a message to the browser console
fn log(msg: &str) {
    web_sys::console::log_1(&JsValue::from_str(msg));
}

/// Log an error message to the browser console
fn log_error(msg: &str) {
    web_sys::console::error_1(&JsValue::from_str(msg));
}
