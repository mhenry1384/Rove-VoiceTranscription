//! Google Gemini API calls (blocking; call from a worker thread).

use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::sync::{LazyLock, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const API: &str = "https://generativelanguage.googleapis.com/v1beta";

const PROMPT: &str = "You are a speech-to-text engine. Transcribe the speech in the audio \
exactly as spoken, in the language it is spoken in, with correct punctuation and \
capitalization. Output only the transcript: no commentary, labels, quotes, or timestamps. \
If there is no intelligible speech (silence, background noise, breathing, music, coughs), \
output exactly [NO_SPEECH] and nothing else: never guess, invent, or fill in words that \
were not clearly spoken.";
const NO_SPEECH: &str = "[NO_SPEECH]";

/// The timing log is moved to `.old` once it grows past this.
const LOG_MAX_BYTES: u64 = 512 * 1024;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Thinking {
    Budget,
    Minimal,
    Low,
    Default,
}

/// The app's config folder: where the thinking settings and the timing log are kept.
static DIR: OnceLock<PathBuf> = OnceLock::new();

/// The thinking setting each model accepted, so later requests skip the ones it rejects.
/// Saved to disk so the first request after a restart doesn't have to find it again.
static THINKING: LazyLock<Mutex<HashMap<String, Thinking>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// One client for every request, so its connection to Google is reused instead of
/// opening a new one (and doing the TLS handshake) each time.
static CLIENT: LazyLock<Result<reqwest::blocking::Client, String>> = LazyLock::new(|| {
    reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(120))
        .pool_idle_timeout(Duration::from_secs(90))
        .build()
        .map_err(|e| e.to_string())
});

fn client() -> Result<&'static reqwest::blocking::Client, String> {
    CLIENT.as_ref().map_err(Clone::clone)
}

fn thinking_path(dir: &PathBuf) -> PathBuf {
    dir.join("gemini-thinking.json")
}

fn log_path(dir: &PathBuf) -> PathBuf {
    dir.join("transcriptions.log")
}

/// Call once at startup with the config folder.
pub fn init(dir: PathBuf) {
    if let Some(saved) = fs::read_to_string(thinking_path(&dir))
        .ok()
        .and_then(|s| serde_json::from_str::<HashMap<String, Thinking>>(&s).ok())
    {
        *THINKING.lock().unwrap() = saved;
    }
    let _ = DIR.set(dir);
}

fn remember_thinking(id: &str, thinking: Thinking) {
    let mut map = THINKING.lock().unwrap();
    if map.get(id) == Some(&thinking) {
        return;
    }
    map.insert(id.to_string(), thinking);
    if let (Some(dir), Ok(json)) = (DIR.get(), serde_json::to_string_pretty(&*map)) {
        let _ = fs::create_dir_all(dir);
        let _ = fs::write(thinking_path(dir), json);
    }
}

/// Opens the connection to Google in the background (call when recording starts), so
/// it is ready by the time the recording is sent.
pub fn warm_up() {
    std::thread::spawn(|| {
        if let Ok(client) = client() {
            let _ = client.head(API).send();
        }
    });
}

fn model_id(model: &str) -> String {
    let m = model.trim();
    let m = m.strip_prefix("models/").unwrap_or(m);
    if m.is_empty() {
        "gemini-3.1-flash-lite".into()
    } else {
        m.into()
    }
}

fn error_message(body: &str, status: reqwest::StatusCode) -> String {
    serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| v["error"]["message"].as_str().map(str::to_string))
        .unwrap_or_else(|| format!("Gemini returned {status}"))
}

/// UTC time as `YYYY-MM-DD HH:MM:SS`.
pub fn timestamp() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    // Days since 1970-01-01 to a civil date (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + if month <= 2 { 1 } else { 0 };
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02}",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

/// Appends one line per transcription to `transcriptions.log` in the config folder:
/// when, which model, how long the audio was, the total time, and every request made
/// (thinking setting, HTTP status or error, time).
pub fn log_line(line: &str) {
    let Some(dir) = DIR.get() else { return };
    let path = log_path(dir);
    if fs::metadata(&path).is_ok_and(|m| m.len() > LOG_MAX_BYTES) {
        let _ = fs::rename(&path, dir.join("transcriptions.old.log"));
    }
    if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(f, "{line}");
    }
}

pub fn transcribe(api_key: &str, model: &str, wav: &[u8], seconds: f32, extra: &str) -> Result<String, String> {
    let id = model_id(model);
    let started = Instant::now();
    let mut attempts: Vec<String> = Vec::new();
    let result = request(api_key, &id, wav, extra, &mut attempts);
    let outcome = match &result {
        Ok(text) if text.is_empty() => "no speech".to_string(),
        Ok(text) => format!("ok {} chars", text.chars().count()),
        Err(e) => format!("error: {e}"),
    };
    log_line(&format!(
        "{} UTC  {id}  audio {seconds:.1}s  total {}ms  [{}]  {outcome}",
        timestamp(),
        started.elapsed().as_millis(),
        attempts.join(", "),
    ));
    result
}

fn request(api_key: &str, id: &str, wav: &[u8], extra: &str, attempts: &mut Vec<String>) -> Result<String, String> {
    let audio = base64::engine::general_purpose::STANDARD.encode(wav);
    let mut system = PROMPT.to_string();
    if !extra.trim().is_empty() {
        system.push_str("\n\nAdditional instructions from the user:\n");
        system.push_str(extra.trim());
    }
    // How to keep the model from thinking, which only adds delay to a transcription.
    // Gemini 2.5 takes a thinking budget; Gemini 3 takes a thinking level, and some
    // models reject one or the other with a bare "invalid argument".
    let body = |thinking: Thinking| {
        let mut generation = json!({ "temperature": 0 });
        match thinking {
            Thinking::Budget => generation["thinkingConfig"] = json!({ "thinkingBudget": 0 }),
            Thinking::Minimal => generation["thinkingConfig"] = json!({ "thinkingLevel": "minimal" }),
            Thinking::Low => generation["thinkingConfig"] = json!({ "thinkingLevel": "low" }),
            Thinking::Default => {}
        }
        json!({
            "systemInstruction": { "parts": [{ "text": system }] },
            "contents": [{
                "role": "user",
                "parts": [
                    { "inlineData": { "mimeType": "audio/wav", "data": audio } },
                    { "text": "Transcribe this recording." }
                ]
            }],
            "generationConfig": generation
        })
    };

    let url = format!("{API}/models/{id}:generateContent");
    let client = client()?;
    let mut send = |thinking: Thinking| -> Result<(reqwest::StatusCode, String), String> {
        let payload = body(thinking);
        // Retry briefly when the model is overloaded ("high demand") or rate limited.
        let mut attempt = 0;
        loop {
            let t = Instant::now();
            let resp = client
                .post(&url)
                .header("x-goog-api-key", api_key.trim())
                .json(&payload)
                .send();
            let resp = match resp {
                Ok(r) => r,
                Err(e) => {
                    attempts.push(format!("{thinking:?} failed {}ms", t.elapsed().as_millis()));
                    return Err(format!("Could not reach Gemini: {e}"));
                }
            };
            let status = resp.status();
            let text = resp.text().unwrap_or_default();
            attempts.push(format!("{thinking:?} {} {}ms", status.as_u16(), t.elapsed().as_millis()));
            let busy = matches!(status.as_u16(), 429 | 500 | 503);
            if !busy || attempt >= 2 {
                return Ok((status, text));
            }
            attempt += 1;
            std::thread::sleep(Duration::from_millis(1000 * attempt));
        }
    };

    // Start with whatever worked last time for this model, then try the others.
    let known = THINKING.lock().unwrap().get(id).copied();
    let mut order = vec![Thinking::Budget, Thinking::Minimal, Thinking::Low, Thinking::Default];
    if let Some(k) = known {
        order.retain(|t| *t != k);
        order.insert(0, k);
    }
    let mut result = None;
    for thinking in order {
        let (status, text) = send(thinking)?;
        if status.as_u16() == 400 && thinking != Thinking::Default {
            // Probably the thinking setting; try the next one.
            result = Some((status, text));
            continue;
        }
        if status.is_success() {
            remember_thinking(id, thinking);
        }
        result = Some((status, text));
        break;
    }
    let (status, text) = result.expect("at least one attempt");
    if !status.is_success() {
        return Err(error_message(&text, status));
    }

    let v: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let parts = v["candidates"][0]["content"]["parts"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let transcript: String = parts
        .iter()
        .filter(|p| !p["thought"].as_bool().unwrap_or(false))
        .filter_map(|p| p["text"].as_str())
        .collect();
    if transcript.is_empty() {
        if let Some(reason) = v["promptFeedback"]["blockReason"].as_str() {
            return Err(format!("Gemini blocked the request ({reason})"));
        }
    }
    Ok(transcript.replace(NO_SPEECH, "").trim().to_string())
}

/// Lists the Gemini models this key can use for generateContent.
pub fn list_models(api_key: &str) -> Result<Vec<String>, String> {
    let resp = client()?
        .get(format!("{API}/models?pageSize=1000"))
        .header("x-goog-api-key", api_key.trim())
        .send()
        .map_err(|e| format!("Could not reach Gemini: {e}"))?;
    let status = resp.status();
    let text = resp.text().unwrap_or_default();
    if !status.is_success() {
        return Err(error_message(&text, status));
    }
    let v: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let mut models: Vec<String> = v["models"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .filter(|m| {
            m["supportedGenerationMethods"]
                .as_array()
                .is_some_and(|a| a.iter().any(|x| x == "generateContent"))
        })
        .filter_map(|m| m["name"].as_str())
        .map(|n| n.trim_start_matches("models/").to_string())
        .filter(|n| n.starts_with("gemini"))
        .collect();
    models.sort();
    Ok(models)
}
