//! Google Gemini API calls (blocking; call from a worker thread).

use base64::Engine;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

const API: &str = "https://generativelanguage.googleapis.com/v1beta";

const PROMPT: &str = "You are a speech-to-text engine. Transcribe the speech in the audio \
exactly as spoken, in the language it is spoken in, with correct punctuation and \
capitalization. Output only the transcript: no commentary, labels, quotes, or timestamps. \
If there is no intelligible speech, output nothing at all: never guess, invent, or fill in words that were not clearly spoken.";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Thinking {
    Budget,
    Minimal,
    Low,
    Default,
}

/// The thinking setting each model accepted, so later requests skip the ones it rejects.
static THINKING: LazyLock<Mutex<HashMap<String, Thinking>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn client() -> Result<reqwest::blocking::Client, String> {
    reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(120))
        .build()
        .map_err(|e| e.to_string())
}

fn model_id(model: &str) -> String {
    let m = model.trim();
    let m = m.strip_prefix("models/").unwrap_or(m);
    if m.is_empty() {
        "gemini-flash-latest".into()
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

pub fn transcribe(api_key: &str, model: &str, wav: &[u8], extra: &str) -> Result<String, String> {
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

    let id = model_id(model);
    let url = format!("{API}/models/{id}:generateContent");
    let client = client()?;
    let send = |payload: &Value| -> Result<(reqwest::StatusCode, String), String> {
        // Retry briefly when the model is overloaded ("high demand") or rate limited.
        let mut attempt = 0;
        loop {
            let resp = client
                .post(&url)
                .header("x-goog-api-key", api_key.trim())
                .json(payload)
                .send()
                .map_err(|e| format!("Could not reach Gemini: {e}"))?;
            let status = resp.status();
            let text = resp.text().unwrap_or_default();
            let busy = matches!(status.as_u16(), 429 | 500 | 503);
            if !busy || attempt >= 2 {
                return Ok((status, text));
            }
            attempt += 1;
            std::thread::sleep(Duration::from_millis(1000 * attempt));
        }
    };

    // Start with whatever worked last time for this model, then try the others.
    let known = THINKING.lock().unwrap().get(&id).copied();
    let mut order = vec![Thinking::Budget, Thinking::Minimal, Thinking::Low, Thinking::Default];
    if let Some(k) = known {
        order.retain(|t| *t != k);
        order.insert(0, k);
    }
    let mut result = None;
    for thinking in order {
        let (status, text) = send(&body(thinking))?;
        if status.as_u16() == 400 && thinking != Thinking::Default {
            // Probably the thinking setting; try the next one.
            result = Some((status, text));
            continue;
        }
        if status.is_success() {
            THINKING.lock().unwrap().insert(id.clone(), thinking);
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
    Ok(transcript.trim().to_string())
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
