//! HTTP API routes for `lingojet-server`.
//!
//! Privacy invariant: NEVER log request text or translated text anywhere.

use std::sync::Arc;
use std::time::Instant;

use axum::extract::{DefaultBodyLimit, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use tokio::sync::Semaphore;

use crate::glossary;
use crate::marked;
use crate::pool::EnginePool;
use crate::ratelimit::{RateLimiter, Tier};

const MAX_BODY_BYTES: usize = 256 * 1024;
const MAX_TEXTS_PER_REQUEST: usize = 64;
const MAX_CHARS_PER_REQUEST: usize = 30_000;

pub struct AppState {
    pub pool: Arc<EnginePool>,
    pub limiter: Arc<RateLimiter>,
    pub inference_slots: Arc<Semaphore>,
}

#[derive(Deserialize)]
pub struct TranslateRequest {
    pub source: String,
    pub target: String,
    pub texts: Vec<String>,
    #[serde(default)]
    pub format: Option<String>,
}

#[derive(Serialize)]
struct TranslateResponse {
    translations: Vec<String>,
    engine: &'static str,
    pivot: Option<String>,
    duration_ms: u64,
}

#[derive(Serialize)]
struct HealthResponse {
    ok: bool,
    version: &'static str,
    cached_pairs: Vec<String>,
    languages_count: usize,
}

#[derive(Serialize)]
struct LanguagesResponse {
    languages: Vec<String>,
    mirror: &'static str,
}

#[derive(Serialize)]
struct ErrorBody {
    error: String,
}

pub fn build_router(state: Arc<AppState>) -> Router {
    Router::new()
        .route("/health", get(health))
        .route("/v1/languages", get(languages))
        .route("/v1/translate", post(translate))
        .layer(DefaultBodyLimit::max(MAX_BODY_BYTES))
        .with_state(state)
}

fn security_headers(mut response: Response) -> Response {
    let headers = response.headers_mut();
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

fn json_error(status: StatusCode, msg: impl Into<String>) -> Response {
    security_headers((status, Json(ErrorBody { error: msg.into() })).into_response())
}

fn normalize_lang(raw: &str) -> Option<String> {
    let trimmed = raw.trim().to_ascii_lowercase();
    if trimmed.len() < 2 || trimmed.len() > 10 {
        return None;
    }
    let primary = trimmed.split(['-', '_']).next().unwrap_or("");
    if (2..=3).contains(&primary.len()) && primary.bytes().all(|b| b.is_ascii_lowercase()) {
        Some(primary.to_string())
    } else {
        None
    }
}

fn extract_bearer(headers: &HeaderMap) -> Option<&str> {
    let value = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    value
        .strip_prefix("Bearer ")
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn extract_client_key(headers: &HeaderMap, tier: Tier) -> String {
    if tier == Tier::Priority {
        if let Some(site) = headers
            .get("x-lightframe-site")
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .filter(|s| !s.is_empty() && s.len() <= 64)
        {
            return format!("prio:{site}");
        }
        return "prio:default".to_string();
    }

    let ip = headers
        .get("cf-connecting-ip")
        .or_else(|| headers.get("x-forwarded-for"))
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.split(',').next())
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.len() <= 64)
        .unwrap_or("unknown");

    let site = headers
        .get("x-lightframe-site")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.len() <= 64);

    match site {
        Some(id) => format!("free:{ip}:{id}"),
        None => format!("free:{ip}"),
    }
}

async fn health(State(state): State<Arc<AppState>>) -> Response {
    let (cached_pairs, languages_count) = state.pool.health_snapshot();
    security_headers(
        Json(HealthResponse {
            ok: true,
            version: env!("CARGO_PKG_VERSION"),
            cached_pairs,
            languages_count,
        })
        .into_response(),
    )
}

async fn languages(State(state): State<Arc<AppState>>) -> Response {
    let pool = state.pool.clone();
    match tokio::task::spawn_blocking(move || pool.languages()).await {
        Ok(Ok(languages)) => security_headers(
            Json(LanguagesResponse {
                languages,
                mirror: lingojet::remote::MIRROR,
            })
            .into_response(),
        ),
        Ok(Err(err)) => json_error(
            StatusCode::BAD_GATEWAY,
            format!("catalog unavailable: {err}"),
        ),
        Err(err) => json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("worker error: {err}"),
        ),
    }
}

async fn translate(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(req): Json<TranslateRequest>,
) -> Response {
    let started = Instant::now();

    let Some(source) = normalize_lang(&req.source) else {
        return json_error(StatusCode::BAD_REQUEST, "invalid source language code");
    };
    let Some(target) = normalize_lang(&req.target) else {
        return json_error(StatusCode::BAD_REQUEST, "invalid target language code");
    };
    if req.texts.is_empty() {
        return security_headers(
            Json(TranslateResponse {
                translations: Vec::new(),
                engine: "lingojet",
                pivot: None,
                duration_ms: 0,
            })
            .into_response(),
        );
    }
    if req.texts.len() > MAX_TEXTS_PER_REQUEST {
        return json_error(
            StatusCode::BAD_REQUEST,
            format!("too many texts (max {MAX_TEXTS_PER_REQUEST})"),
        );
    }
    let total_chars: usize = req.texts.iter().map(|s| s.chars().count()).sum();
    if total_chars > MAX_CHARS_PER_REQUEST {
        return json_error(
            StatusCode::BAD_REQUEST,
            format!("payload too large (max {MAX_CHARS_PER_REQUEST} characters)"),
        );
    }

    let is_marked = match req.format.as_deref().unwrap_or("plain") {
        "plain" => false,
        "marked" => true,
        _ => {
            return json_error(
                StatusCode::BAD_REQUEST,
                "format must be 'plain' or 'marked'",
            )
        }
    };

    let tier = state.limiter.classify_token(extract_bearer(&headers));
    let client_key = extract_client_key(&headers, tier);
    if let Err(hit) = state
        .limiter
        .check_and_consume(&client_key, tier, total_chars as u64)
    {
        let mut resp = json_error(StatusCode::TOO_MANY_REQUESTS, hit.reason);
        if let Ok(val) = HeaderValue::from_str(&hit.retry_after_secs.to_string()) {
            resp.headers_mut().insert(header::RETRY_AFTER, val);
        }
        return resp;
    }

    // Identity translation short-circuit.
    if source == target {
        return security_headers(
            Json(TranslateResponse {
                translations: req.texts,
                engine: "lingojet",
                pivot: None,
                duration_ms: started.elapsed().as_millis() as u64,
            })
            .into_response(),
        );
    }

    // Resolve empty strings and short exact UI glossary hits before acquiring a neural slot.
    let mut output: Vec<Option<String>> = vec![None; req.texts.len()];
    let mut plain_indices: Vec<usize> = Vec::new();
    let mut marked_indices: Vec<usize> = Vec::new();

    for (idx, text) in req.texts.iter().enumerate() {
        if text.trim().is_empty() {
            output[idx] = Some(text.clone());
            continue;
        }
        if !is_marked {
            if let Some(hit) = glossary::lookup(&source, &target, text) {
                output[idx] = Some(hit);
                continue;
            }
            plain_indices.push(idx);
        } else if marked::has_markers(text) {
            marked_indices.push(idx);
        } else if let Some(hit) = glossary::lookup(&source, &target, text) {
            output[idx] = Some(hit);
        } else {
            plain_indices.push(idx);
        }
    }

    if plain_indices.is_empty() && marked_indices.is_empty() {
        let translations = output.into_iter().map(|v| v.unwrap_or_default()).collect();
        return security_headers(
            Json(TranslateResponse {
                translations,
                engine: "lingojet",
                pivot: None,
                duration_ms: started.elapsed().as_millis() as u64,
            })
            .into_response(),
        );
    }

    let _permit = match state.inference_slots.clone().acquire_owned().await {
        Ok(permit) => permit,
        Err(_) => return json_error(StatusCode::SERVICE_UNAVAILABLE, "server shutting down"),
    };

    let pool = state.pool.clone();
    let src_clone = source.clone();
    let trg_clone = target.clone();
    let texts = req.texts;

    let result =
        tokio::task::spawn_blocking(move || -> Result<(Vec<String>, Option<String>), String> {
            let translation = pool.get_or_load(&src_clone, &trg_clone)?;
            let pivot = translation.pivot().map(str::to_string);

            if !plain_indices.is_empty() {
                let batch: Vec<&str> = plain_indices.iter().map(|&i| texts[i].as_str()).collect();
                let translated = translation.translate_texts(&batch);
                for (idx, tr) in plain_indices.into_iter().zip(translated) {
                    output[idx] = Some(tr);
                }
            }

            if !marked_indices.is_empty() {
                let batch: Vec<&str> = marked_indices.iter().map(|&i| texts[i].as_str()).collect();
                let translated = marked::translate_marked_batch(&translation, &batch);
                for (idx, tr) in marked_indices.into_iter().zip(translated) {
                    output[idx] = Some(tr);
                }
            }

            let final_out: Vec<String> =
                output.into_iter().map(|v| v.unwrap_or_default()).collect();
            Ok((final_out, pivot))
        })
        .await;

    let duration_ms = started.elapsed().as_millis() as u64;

    match result {
        Ok(Ok((translations, pivot))) => {
            eprintln!(
                "[translate] {}->{} texts={} chars={} ms={} tier={} pivot={}",
                source,
                target,
                translations.len(),
                total_chars,
                duration_ms,
                tier.as_str(),
                pivot.as_deref().unwrap_or("none")
            );
            security_headers(
                Json(TranslateResponse {
                    translations,
                    engine: "lingojet",
                    pivot,
                    duration_ms,
                })
                .into_response(),
            )
        }
        Ok(Err(err)) => {
            let status = if err.contains("no route")
                || err.contains("unsupported")
                || err.contains("no model")
            {
                StatusCode::UNPROCESSABLE_ENTITY
            } else {
                StatusCode::BAD_GATEWAY
            };
            eprintln!(
                "[translate-error] {}->{} status={} ms={} err={}",
                source,
                target,
                status.as_u16(),
                duration_ms,
                err
            );
            json_error(status, err)
        }
        Err(err) => json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("worker error: {err}"),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_language_codes() {
        assert_eq!(normalize_lang("FR").as_deref(), Some("fr"));
        assert_eq!(normalize_lang("en-US").as_deref(), Some("en"));
        assert_eq!(normalize_lang("pt_BR").as_deref(), Some("pt"));
        assert_eq!(normalize_lang("123"), None);
        assert_eq!(normalize_lang("x"), None);
    }
}
