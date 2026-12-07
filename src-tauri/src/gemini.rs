//! Google Gemini API calls (blocking; call from a worker thread).

use base64::Engine;
use serde_json::{json, Value};
use std::time::Duration;

const API: &str = "https://generativelanguage.googleapis.com/v1beta";

const PROMPT: &str = "You are a speech-to-text engine. Transcribe the speech in the audio \
exactly as spoken, in the language it is spoken in, with correct punctuation and \
capitalization. Output only the transcript: no commentary, labels, quotes, or timestamps. \
If there is no intelligible speech, output nothing at all.";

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
    let body = |no_thinking: bool| {
        let mut generation = json!({ "temperature": 0 });
        if no_thinking {
            // Thinking only adds delay to a transcription.
            generation["thinkingConfig"] = json!({ "thinkingBudget": 0 });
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

    let url = format!("{API}/models/{}:generateContent", model_id(model));
    let client = client()?;
    let send = |payload: Value| -> Result<(reqwest::StatusCode, String), String> {
        let resp = client
            .post(&url)
            .header("x-goog-api-key", api_key.trim())
            .json(&payload)
            .send()
            .map_err(|e| format!("Could not reach Gemini: {e}"))?;
        let status = resp.status();
        Ok((status, resp.text().unwrap_or_default()))
    };

    let (mut status, mut text) = send(body(true))?;
    if status.as_u16() == 400 {
        let lower = text.to_lowercase();
        if lower.contains("thinking") || lower.contains("budget") {
            (status, text) = send(body(false))?;
        }
    }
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
