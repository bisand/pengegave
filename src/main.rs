use std::sync::Arc;

use pengegave::{
    AppState, app, auto_archive, listen,
    mail::Postbud,
    migrate,
    notify::{ApnsNotifier, DynNotifier, FcmNotifier, Push, WebPushNotifier},
    now, purge,
};
use sqlx::postgres::PgPoolOptions;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .init();

    let env = |k: &str, default: &str| std::env::var(k).unwrap_or_else(|_| default.into());
    let db_url = env(
        "DATABASE_URL",
        "postgres://pengegave:pengegave@localhost:5432/pengegave",
    );
    let base_url = env("BASE_URL", "http://localhost:3000");
    let addr = env("LISTEN_ADDR", "127.0.0.1:3000");
    let max_conn: u32 = env("DB_MAX_CONNECTIONS", "10").parse()?;

    let db = PgPoolOptions::new()
        .max_connections(max_conn)
        .connect(&db_url)
        .await?;
    // Postgres serializes concurrent migrators with an advisory lock, so every replica may run this.
    migrate(&db).await?;

    let web = match std::env::var("VAPID_KEY_FILE") {
        Ok(path) => Some(WebPushNotifier::new(
            &std::fs::read(path)?,
            env("VAPID_SUBJECT", &base_url),
            db.clone(),
        )?),
        Err(_) => {
            tracing::warn!("VAPID_KEY_FILE not set: web push notifications are only logged");
            None
        }
    };
    // The key file comes from an optional secret: missing, pushes to the iOS app are only logged.
    let apns = match (
        std::env::var("APNS_KEY_FILE")
            .ok()
            .and_then(|p| std::fs::read(p).ok()),
        std::env::var("APNS_KEY_ID"),
        std::env::var("APPLE_APP_ID"),
    ) {
        (Some(p8), Ok(key_id), Ok(app_id)) => Some(ApnsNotifier::new(
            &p8,
            key_id,
            &app_id,
            std::env::var("APNS_SANDBOX").is_ok_and(|v| v == "1"),
            db.clone(),
        )?),
        _ => {
            tracing::warn!(
                "no APNs key (APNS_KEY_FILE, APNS_KEY_ID, APPLE_APP_ID): iOS pushes are only logged"
            );
            None
        }
    };
    // From an optional secret too: missing, pushes to the Android app are only logged.
    let fcm = match std::env::var("FCM_SERVICE_ACCOUNT_FILE")
        .ok()
        .and_then(|p| std::fs::read(p).ok())
    {
        Some(json) => Some(FcmNotifier::new(&json, db.clone())?),
        None => {
            tracing::warn!("no FCM key (FCM_SERVICE_ACCOUNT_FILE): Android pushes are only logged");
            None
        }
    };
    let notifier: DynNotifier = Arc::new(Push { web, apns, fcm });

    let mut state = AppState::new(db, notifier, base_url);
    match std::env::var("EMAIL_HASH_KEY") {
        Ok(k) if k.len() >= 32 => state.email_key = Arc::from(k.into_bytes()),
        Ok(_) => return Err("EMAIL_HASH_KEY must be at least 32 characters".into()),
        Err(_) => tracing::warn!("EMAIL_HASH_KEY not set: using the dev key"),
    }
    if let (Ok(url), Ok(key)) = (std::env::var("POSTBUD_URL"), std::env::var("POSTBUD_KEY")) {
        state.mailer = Arc::new(Postbud {
            url,
            key,
            from: env("MAIL_FROM", "no-reply@pengegave.eu"),
            base_url: state.base_url.clone(),
            http: reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(10))
                .build()?,
        });
    }
    state.apple_app_id = std::env::var("APPLE_APP_ID").ok();
    state.android_cert_sha256 = std::env::var("ANDROID_CERT_SHA256").ok();
    let purge_db = state.db.clone();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(std::time::Duration::from_secs(60 * 60));
        loop {
            tick.tick().await;
            match purge(&purge_db, now()).await {
                Ok(n) => tracing::info!(gifts = n, "purged"),
                Err(e) => tracing::warn!(error = %e, "purge failed"),
            }
            if let Err(e) = auto_archive(&purge_db, now()).await {
                tracing::warn!(error = %e, "auto-archive failed");
            }
        }
    });
    let listener_state = state.clone();
    tokio::spawn(async move {
        if let Err(e) = listen(listener_state).await {
            // Without it SSE goes quiet on this replica; let the orchestrator restart us.
            tracing::error!(error = %e, "LISTEN failed");
            std::process::exit(1);
        }
    });

    let shutdown = state.shutdown.clone();
    let listener = tokio::net::TcpListener::bind(&addr).await?;
    tracing::info!("listening on {addr}");
    axum::serve(
        listener,
        app(state).into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .with_graceful_shutdown(async move {
        let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("SIGTERM handler");
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = term.recv() => {}
        }
        let _ = shutdown.send(true);
    })
    .await?;
    Ok(())
}
