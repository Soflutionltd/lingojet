mod api;
mod glossary;
mod marked;
mod pool;
mod ratelimit;

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

use tokio::net::TcpListener;
use tokio::sync::Semaphore;

use crate::api::{build_router, AppState};
use crate::pool::EnginePool;
use crate::ratelimit::{LimitsConfig, RateLimiter};

fn env_usize(name: &str, default: usize) -> usize {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .filter(|&v| v > 0)
        .unwrap_or(default)
}

fn env_u64(name: &str, default: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .filter(|&v| v > 0)
        .unwrap_or(default)
}

#[tokio::main]
async fn main() {
    let host = std::env::var("HOST").unwrap_or_else(|_| "0.0.0.0".to_string());
    let port: u16 = std::env::var("PORT")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(4780);
    let cache_dir = PathBuf::from(
        std::env::var("LINGOJET_CACHE_DIR").unwrap_or_else(|_| "/models".to_string()),
    );
    let threads = env_usize("LINGOJET_THREADS", 6);
    let max_pairs = env_usize("LINGOJET_MAX_CACHED_PAIRS", 6);
    let max_concurrent = env_usize("LINGOJET_MAX_CONCURRENT", 2);

    let priority_tokens: Vec<String> = std::env::var("LINGOJET_PRIORITY_TOKENS")
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();

    let limits = LimitsConfig {
        priority_tokens,
        free_rpm: env_usize("LINGOJET_SITE_RPM", 60),
        free_daily_chars: env_u64("LINGOJET_SITE_DAILY_CHARS", 200_000),
        priority_rpm: env_usize("LINGOJET_PRIORITY_RPM", 300),
        priority_daily_chars: env_u64("LINGOJET_PRIORITY_DAILY_CHARS", 5_000_000),
        global_daily_chars: env_u64("LINGOJET_GLOBAL_DAILY_CHARS", 5_000_000),
    };

    let pool = Arc::new(EnginePool::new(cache_dir.clone(), threads, max_pairs));

    // Warm up the catalog in the background so `/health` immediately knows the language count
    // without blocking container startup.
    let warmup_pool = pool.clone();
    tokio::task::spawn_blocking(move || match warmup_pool.languages() {
        Ok(langs) => eprintln!("[startup] catalog loaded: {} languages", langs.len()),
        Err(err) => eprintln!("[startup] catalog warmup deferred: {err}"),
    });

    let state = Arc::new(AppState {
        pool,
        limiter: Arc::new(RateLimiter::new(limits)),
        inference_slots: Arc::new(Semaphore::new(max_concurrent)),
    });

    let app = build_router(state);
    let addr: SocketAddr = format!("{host}:{port}")
        .parse()
        .expect("invalid HOST:PORT bind address");

    let listener = TcpListener::bind(addr)
        .await
        .expect("failed to bind TCP listener");
    eprintln!(
        "[startup] lingojet-server listening on {} (threads={}, max_pairs={}, cache={})",
        addr,
        threads,
        max_pairs,
        cache_dir.display()
    );

    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await
        .expect("server error");
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut sig) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            sig.recv().await;
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
    eprintln!("[shutdown] signal received, draining requests");
}
