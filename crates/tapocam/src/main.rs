//! tapocam hub: serves the PWA, relays live video over WebRTC, proxies
//! camera control and pushes detection events to ntfy.

mod annexb;
mod auth;
mod camera;
mod config;
mod events;
mod http;
mod media;
mod onvif;
mod playback;
mod rtc;
mod talk;
mod tsdemux;
mod tsmux;

use std::sync::Arc;

use clap::Parser as _;
use tracing::info;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "tapocam=info,tapo=info,tower_http=warn".into()),
        )
        .init();
    str0m::crypto::from_feature_flags().install_process_default();
    let cfg = Arc::new(config::Config::parse());
    let camera = tapo::Client::new(&cfg.camera, tapo::Credentials::new(&cfg.password))?;
    let signaling = rtc::start(Arc::clone(&cfg)).await?;
    let events = events::Events::load(Arc::clone(&cfg)).await?;
    tokio::spawn(Arc::clone(&events).run_onvif());
    tokio::spawn(Arc::clone(&events).run_clock_sync());
    let state = Arc::new(http::AppState {
        cfg: Arc::clone(&cfg),
        camera,
        signaling,
        events: Arc::clone(&events),
    });
    let auth = match (&cfg.oidc_issuer, &cfg.oidc_client_secret, &cfg.public_url) {
        (Some(issuer), Some(secret), Some(public)) => {
            info!(%issuer, "OIDC login enabled");
            let oidc = auth::OidcConfig {
                issuer: issuer.clone(),
                client_id: cfg.oidc_client_id.clone(),
                client_secret: secret.clone(),
                public_url: public.clone(),
            };
            Some(auth::Auth::new(oidc, &cfg.data_dir).await)
        }
        (None, _, _) => {
            tracing::warn!("no TAPOCAM_OIDC_ISSUER: running without login");
            None
        }
        _ => return Err("OIDC needs TAPOCAM_OIDC_CLIENT_SECRET and TAPOCAM_PUBLIC_URL".into()),
    };
    let app = http::router(state, &cfg.web_dir, auth);
    let listener = tokio::net::TcpListener::bind(cfg.http).await?;
    info!(addr = %cfg.http, "HTTP listening");
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown())
        .await?;
    events.close().await;
    info!("stopped");
    Ok(())
}

async fn shutdown() {
    use tokio::signal::unix::{SignalKind, signal};
    // podman stop sends SIGTERM; a terminal sends SIGINT.
    match signal(SignalKind::terminate()) {
        Ok(mut term) => {
            tokio::select! {
                _ = term.recv() => {}
                _ = tokio::signal::ctrl_c() => {}
            }
        }
        Err(_) => {
            let _ = tokio::signal::ctrl_c().await;
        }
    }
}
