use std::path::PathBuf;
use std::sync::Arc;

use axum::{
    extract::{DefaultBodyLimit, Multipart, Query, State},
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use bytes::Bytes;
use serde::{Deserialize, Serialize};
use tower_http::cors::{Any, CorsLayer};
use tower_http::services::ServeDir;
use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt, EnvFilter};

use mania2mp4::error::{AppError, Result};
use mania2mp4::project::{load_project, unique_id, Source};
use mania2mp4::render::pipeline::{RenderOptions, RenderProgress};

#[derive(Clone)]
struct AppState {
    ffmpeg_path: String,
    tmp_dir: PathBuf,
}

#[derive(Debug, Deserialize)]
struct RenderQuery {
    #[serde(default)]
    width: Option<u32>,
    #[serde(default)]
    height: Option<u32>,
    #[serde(default)]
    fps: Option<u32>,
    #[serde(default, alias = "scrollSpeed")]
    scroll_speed: Option<f32>,
    #[serde(default, alias = "startTimeMs")]
    start_time_ms: Option<f64>,
    #[serde(default, alias = "endTimeMs")]
    end_time_ms: Option<f64>,
}

#[derive(Debug, Serialize)]
struct PrepareResponse {
    ok: bool,
    beatmap: BeatmapMeta,
    replay: ReplayMeta,
    skin: SkinMeta,
    warnings: Vec<String>,
}

#[derive(Debug, Serialize)]
struct BeatmapMeta {
    title: Option<String>,
    artist: Option<String>,
    creator: Option<String>,
    version: Option<String>,
    key_count: i32,
    overall_difficulty: f64,
    hit_objects: usize,
    timing_points: usize,
    audio_filename: Option<String>,
    background_filename: Option<String>,
}

#[derive(Debug, Serialize)]
struct ReplayMeta {
    player_name: String,
    mode: u8,
    frames: usize,
    max_combo: u16,
    total_score: u32,
    count_300: u16,
    count_100: u16,
    count_50: u16,
    count_geki: u16,
    count_katu: u16,
    count_miss: u16,
}

#[derive(Debug, Serialize)]
struct SkinMeta {
    name: Option<String>,
    sections: Vec<i32>,
    files: usize,
}

#[derive(Debug, Default)]
struct Uploaded {
    osr: Option<Bytes>,
    osz: Option<Bytes>,
    osk: Option<Bytes>,
}

async fn collect_uploads(mut mp: Multipart) -> Result<Uploaded> {
    let mut up = Uploaded::default();
    while let Some(field) = mp
        .next_field()
        .await
        .map_err(|e| AppError::Parse(format!("multipart: {e}")))?
    {
        let name = field.name().unwrap_or("").to_string();
        let filename = field.file_name().unwrap_or("").to_string();
        let data = field
            .bytes()
            .await
            .map_err(|e| AppError::Parse(format!("multipart read: {e}")))?;
        let lower = filename.to_ascii_lowercase();
        match name.as_str() {
            "osr" => up.osr = Some(data),
            "osz" => up.osz = Some(data),
            "osk" => up.osk = Some(data),
            _ => {
                if lower.ends_with(".osr") {
                    up.osr = Some(data);
                } else if lower.ends_with(".osz") {
                    up.osz = Some(data);
                } else if lower.ends_with(".osk") {
                    up.osk = Some(data);
                }
            }
        }
    }
    Ok(up)
}

async fn prepare_handler(
    mp: Multipart,
) -> std::result::Result<Json<PrepareResponse>, AppResponseError> {
    let up = collect_uploads(mp).await?;
    let osr = up
        .osr
        .ok_or_else(|| AppError::Parse("missing .osr".into()))?;
    let osz = up
        .osz
        .ok_or_else(|| AppError::Parse("missing .osz".into()))?;
    let osk = up.osk;

    let project = load_project(
        &osr,
        Source::Archive(&osz),
        osk.as_deref().map(Source::Archive),
    )?;
    let (beatmap, replay, skin) = (&project.beatmap, &project.replay, &project.skin);

    Ok(Json(PrepareResponse {
        ok: true,
        beatmap: BeatmapMeta {
            title: beatmap.title.clone(),
            artist: beatmap.artist.clone(),
            creator: beatmap.creator.clone(),
            version: beatmap.version.clone(),
            key_count: beatmap.key_count,
            overall_difficulty: beatmap.overall_difficulty,
            hit_objects: beatmap.hit_objects.len(),
            timing_points: beatmap.timing_points.len(),
            audio_filename: project.audio_filename.clone(),
            background_filename: beatmap.background_filename.clone(),
        },
        replay: ReplayMeta {
            player_name: replay.player_name.clone(),
            mode: replay.mode,
            frames: replay.frames.len(),
            max_combo: replay.max_combo,
            total_score: replay.total_score,
            count_300: replay.count_300,
            count_100: replay.count_100,
            count_50: replay.count_50,
            count_geki: replay.count_geki,
            count_katu: replay.count_katu,
            count_miss: replay.count_miss,
        },
        skin: SkinMeta {
            name: skin.skin_name.clone(),
            sections: skin.mania_sections.iter().map(|s| s.key_count).collect(),
            files: skin.file_map.len(),
        },
        warnings: project.warnings.clone(),
    }))
}

async fn render_handler(
    State(state): State<Arc<AppState>>,
    Query(q): Query<RenderQuery>,
    mp: Multipart,
) -> std::result::Result<Response, AppResponseError> {
    let up = collect_uploads(mp).await?;
    let osr_bytes = up
        .osr
        .ok_or_else(|| AppError::Parse("missing .osr".into()))?;
    let osz_bytes = up
        .osz
        .ok_or_else(|| AppError::Parse("missing .osz".into()))?;
    let osk_bytes = up.osk;

    let ffmpeg = state.ffmpeg_path.clone();
    let tmp_dir = state.tmp_dir.clone();
    std::fs::create_dir_all(&tmp_dir).ok();

    let job_id = unique_id();
    let output_path = tmp_dir.join(format!("{job_id}.mp4"));
    let output_str = output_path.to_string_lossy().to_string();

    let width = q.width.unwrap_or(1366);
    let height = q.height.unwrap_or(768);
    let fps = q.fps.unwrap_or(60);
    let scroll_speed = q.scroll_speed.unwrap_or(25.0);
    let start_ms = q.start_time_ms;
    let end_ms = q.end_time_ms;

    // heavy work in blocking pool
    let result: Result<Vec<u8>> = tokio::task::spawn_blocking(move || {
        let project = load_project(
            &osr_bytes,
            Source::Archive(&osz_bytes),
            osk_bytes.as_deref().map(Source::Archive),
        )?;
        let opts = RenderOptions {
            width,
            height,
            fps,
            scroll_speed,
            start_time_ms: start_ms,
            end_time_ms: end_ms,
            ffmpeg_path: ffmpeg,
            output_path: output_str.clone(),
            audio_path: None,
            cancel: None,
            progress: Some(Box::new(|p: RenderProgress| {
                tracing::info!(
                    frame = p.frame,
                    total = p.total_frames,
                    fps = p.fps,
                    elapsed = p.elapsed_secs,
                    "render"
                );
            })),
        };

        project.render(&tmp_dir, opts)?;
        let bytes = std::fs::read(&output_str)?;
        let _ = std::fs::remove_file(&output_str);
        Ok(bytes)
    })
    .await
    .map_err(|e| AppError::Render(format!("join: {e}")))?;

    let bytes = result?;
    let len = bytes.len();
    let resp = Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "video/mp4")
        .header(header::CONTENT_LENGTH, len.to_string())
        .header(
            header::CONTENT_DISPOSITION,
            "attachment; filename=\"replay.mp4\"",
        )
        .body(axum::body::Body::from(bytes))
        .map_err(|e| AppError::Render(format!("resp: {e}")))?;
    Ok(resp)
}

async fn healthz() -> &'static str {
    "ok"
}

struct AppResponseError(AppError);

impl From<AppError> for AppResponseError {
    fn from(e: AppError) -> Self {
        Self(e)
    }
}

impl IntoResponse for AppResponseError {
    fn into_response(self) -> Response {
        let body = serde_json::json!({
            "ok": false,
            "error": self.0.to_string(),
        });
        (StatusCode::BAD_REQUEST, Json(body)).into_response()
    }
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    // Local-only runtime configuration. Existing process environment values
    // still take precedence, so production hosts do not depend on this file.
    let _ = dotenvy::from_path(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(".env"));

    tracing_subscriber::registry()
        .with(EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")))
        .with(tracing_subscriber::fmt::layer())
        .init();

    let ffmpeg_path = std::env::var("FFMPEG_PATH").unwrap_or_else(|_| "ffmpeg".into());
    let tmp_dir: PathBuf = std::env::var("TMP_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| std::env::temp_dir().join("mania2mp4"));
    let port: u16 = std::env::var("PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(8787);

    let state = Arc::new(AppState {
        ffmpeg_path,
        tmp_dir,
    });

    let cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods(Any)
        .allow_headers(Any);

    // allow up to ~256 MB request body (skins can be big)
    let max_body = DefaultBodyLimit::max(256 * 1024 * 1024);

    let static_dir: PathBuf = std::env::var("STATIC_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("../frontend"));
    let app = Router::new()
        .route("/healthz", get(healthz))
        .route("/v1/prepare", post(prepare_handler))
        .route("/v1/render", post(render_handler))
        .with_state(state)
        .layer(max_body)
        .layer(cors)
        .fallback_service(ServeDir::new(static_dir));

    let addr = std::net::SocketAddr::from(([0, 0, 0, 0], port));
    tracing::info!("listening on http://{addr}");
    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, app).await?;
    Ok(())
}
