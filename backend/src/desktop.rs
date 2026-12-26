//! mania2mp4 for Windows.
//!
//! Without arguments it opens the app window: the web UI in a WebView2, served
//! by an in-process server that only listens on this machine. With arguments it
//! renders one replay from the command line.
#![windows_subsystem = "windows"]

use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context};
use axum::extract::{DefaultBodyLimit, Multipart, Path as UrlPath, Query, Request, State};
use axum::http::{header, StatusCode, Uri};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::json;

use mania2mp4::osu_install::OsuInstall;
use mania2mp4::parse::osr::parse_osr;
use mania2mp4::parse::osz::{parse_osz, read_beatmap_folder};
use mania2mp4::project::{load_project, unique_id, Source};
use mania2mp4::render::pipeline::RenderOptions;
use mania2mp4::types::RenderProject;

/// The built web UI, without the website's example skins.
#[derive(rust_embed::RustEmbed)]
#[folder = "../frontend/build"]
#[exclude = "skins/*"]
struct Ui;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        if let Err(error) = run_window() {
            show_error(&format!("{error:#}"));
            std::process::exit(1);
        }
        return;
    }
    attach_console();
    if let Err(error) = run_command_line(&args) {
        eprintln!("error: {error:#}");
        std::process::exit(1);
    }
}

/// A GUI program has no console of its own; use the one it was started from.
fn attach_console() {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
        AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

fn show_error(message: &str) {
    // Shown as a page in the default browser: works even when WebView2 is what failed.
    let text = message.replace('&', "&amp;").replace('<', "&lt;");
    let page = std::env::temp_dir().join("mania2mp4-error.html");
    let html = format!("<meta charset=utf-8><title>mania2mp4</title><h1>mania2mp4 could not start</h1><pre>{text}</pre>");
    if std::fs::write(&page, html).is_ok() {
        let _ = open::that(page);
    }
}

fn exe_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_default()
}

/// ffmpeg next to the app, then `FFMPEG_PATH`, then PATH.
fn find_ffmpeg() -> Option<String> {
    let bundled = exe_dir().join("ffmpeg.exe");
    let mut candidates: Vec<PathBuf> = vec![bundled];
    candidates.extend(std::env::var_os("FFMPEG_PATH").map(PathBuf::from));
    if let Some(path) = std::env::var_os("PATH") {
        candidates.extend(std::env::split_paths(&path).map(|p| p.join("ffmpeg.exe")));
    }
    candidates
        .into_iter()
        .find(|p| p.is_file())
        .map(|p| p.to_string_lossy().into_owned())
}

fn require_ffmpeg() -> anyhow::Result<String> {
    find_ffmpeg().ok_or_else(|| {
        anyhow!("ffmpeg.exe was not found. Put it in the same folder as mania2mp4.exe.")
    })
}

/// The map's folder in osu!, for a replay given without an .osz.
fn installed_map(osr: &[u8]) -> anyhow::Result<PathBuf> {
    let replay = parse_osr(osr)?;
    OsuInstall::find()
        .and_then(|osu| osu.beatmap_folder(&replay.beatmap_md5))
        .context("this beatmap is not installed in osu!; add its .osz")
}

fn installed_skin(name: &str) -> anyhow::Result<PathBuf> {
    OsuInstall::find()
        .and_then(|osu| osu.skin_folder(name))
        .with_context(|| format!("osu! has no skin called \"{name}\""))
}

fn tmp_dir() -> PathBuf {
    std::env::temp_dir().join("mania2mp4")
}

fn output_dir() -> PathBuf {
    dirs::video_dir()
        .or_else(dirs::home_dir)
        .unwrap_or_else(std::env::temp_dir)
        .join("mania2mp4")
}

/// `name.mp4`, or `name (2).mp4` and so on: never overwrites an earlier video.
fn free_path(dir: &Path, name: &str) -> PathBuf {
    (1..)
        .map(|n| match n {
            1 => dir.join(format!("{name}.mp4")),
            n => dir.join(format!("{name} ({n}).mp4")),
        })
        .find(|path| !path.exists())
        .expect("unbounded")
}

/// Files win over what is installed in osu!.
fn open_project(
    osr: &[u8],
    osz: Option<&[u8]>,
    picked_folder: Option<&Path>,
    osk: Option<&[u8]>,
    skin: Option<&str>,
) -> anyhow::Result<RenderProject> {
    let map_folder;
    let map = match (osz, picked_folder) {
        (Some(osz), _) => Source::Archive(osz),
        (None, Some(folder)) => Source::Folder(folder),
        (None, None) => {
            map_folder = installed_map(osr)?;
            Source::Folder(&map_folder)
        }
    };
    let skin_folder;
    let skin = match (osk, skin) {
        (Some(osk), _) => Some(Source::Archive(osk)),
        (None, Some(name)) => {
            skin_folder = installed_skin(name)?;
            Some(Source::Folder(&skin_folder))
        }
        (None, None) => None,
    };
    Ok(load_project(osr, map, skin)?)
}

// ---------------------------------------------------------------- command line

const USAGE: &str =
    "usage: mania2mp4 --osr <replay.osr> [--osz <beatmap.osz>] [--osk <skin.osk> | --skin <installed skin>]
       [-o <video.mp4>] [--width 1920] [--height 1080] [--fps 60] [--speed 25] [--start <ms>] [--end <ms>]";

fn run_command_line(args: &[String]) -> anyhow::Result<()> {
    let mut values: HashMap<&str, &str> = HashMap::new();
    let mut rest = args.iter();
    while let Some(flag) = rest.next() {
        let known = [
            "--osr", "--osz", "--osk", "--skin", "-o", "--width", "--height", "--fps", "--speed",
            "--start", "--end",
        ];
        if !known.contains(&flag.as_str()) {
            println!("{USAGE}");
            if ["-h", "--help"].contains(&flag.as_str()) {
                return Ok(());
            }
            bail!("unknown option {flag}");
        }
        values.insert(
            flag,
            rest.next()
                .with_context(|| format!("{flag} needs a value"))?,
        );
    }
    fn number<T: std::str::FromStr>(
        values: &HashMap<&str, &str>,
        flag: &str,
    ) -> anyhow::Result<Option<T>> {
        values
            .get(flag)
            .map(|v| v.parse().map_err(|_| anyhow!("{flag}: not a number: {v}")))
            .transpose()
    }
    let read = |flag: &str| -> anyhow::Result<Option<Vec<u8>>> {
        values
            .get(flag)
            .map(|path| std::fs::read(path).with_context(|| format!("cannot read {path}")))
            .transpose()
    };
    let osr = read("--osr")?.ok_or_else(|| anyhow!("--osr is required\n{USAGE}"))?;
    let osz = read("--osz")?;
    let osk = read("--osk")?;
    let skin = values.get("--skin").copied();

    let ffmpeg_path = require_ffmpeg()?;
    let project = open_project(&osr, osz.as_deref(), None, osk.as_deref(), skin)?;
    for warning in &project.warnings {
        eprintln!("note: {warning}");
    }
    let output = values
        .get("-o")
        .map(PathBuf::from)
        .unwrap_or_else(|| free_path(Path::new("."), &project.suggested_name()));
    println!(
        "{}K, {} notes, {}x, mods: {}",
        project.beatmap.key_count,
        project.beatmap.hit_objects.len(),
        project.replay.play_mods.rate,
        project.replay.play_mods.acronyms.join(" "),
    );
    let last_percent = AtomicU32::new(0);
    project.render(
        &tmp_dir(),
        RenderOptions {
            width: number(&values, "--width")?.unwrap_or(1920),
            height: number(&values, "--height")?.unwrap_or(1080),
            fps: number(&values, "--fps")?.unwrap_or(60),
            scroll_speed: number(&values, "--speed")?.unwrap_or(25.0),
            start_time_ms: number(&values, "--start")?,
            end_time_ms: number(&values, "--end")?,
            ffmpeg_path,
            output_path: output.to_string_lossy().into_owned(),
            audio_path: None,
            cancel: None,
            progress: Some(Box::new(move |p| {
                let percent = p.frame * 100 / p.total_frames.max(1);
                if percent / 10 > last_percent.swap(percent, Ordering::Relaxed) / 10 {
                    println!("{percent}% ({:.0} fps)", p.fps);
                }
            })),
        },
    )?;
    println!("saved {}", output.display());
    Ok(())
}

// ---------------------------------------------------------------- app window

#[derive(Default)]
struct Job {
    cancel: Arc<AtomicBool>,
    frame: AtomicU32,
    total: AtomicU32,
    output: Mutex<Option<PathBuf>>,
}

#[derive(Default)]
struct App {
    jobs: Mutex<HashMap<String, Arc<Job>>>,
    running: AtomicU32,
    /// The window is closing: the page's queue must not start another render.
    closing: AtomicBool,
    /// File dialog owned by the app window.
    dialog: OnceLock<rfd::FileDialog>,
    /// Beatmaps chosen in that dialog. The page only gets their index, so it
    /// can't make the app read any other path.
    picked_maps: Mutex<Vec<PathBuf>>,
}

impl App {
    fn job(&self, id: &str) -> Option<Arc<Job>> {
        self.jobs.lock().unwrap().get(id).cloned()
    }
}

const WINDOW_HEIGHT: f64 = 960.0;
const TASKBAR_AND_TITLE: f64 = 90.0;

fn run_window() -> anyhow::Result<()> {
    use tao::dpi::LogicalSize;
    use tao::event::{Event, WindowEvent};
    use tao::event_loop::{ControlFlow, EventLoop};
    use tao::window::WindowBuilder;

    let app = Arc::new(App::default());
    // Port 0: the system picks a free one.
    let listener = std::net::TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0)))?;
    listener.set_nonblocking(true)?;
    let origin = format!("http://{}", listener.local_addr()?);
    let router = router(app.clone(), &origin);
    let runtime = tokio::runtime::Runtime::new()?;
    runtime.spawn(async move {
        let listener = tokio::net::TcpListener::from_std(listener).expect("local listener");
        axum::serve(listener, router).await.expect("local server");
    });

    let event_loop = EventLoop::new();
    // Tall enough to show everything without scrolling, if the screen allows it.
    let height = event_loop
        .primary_monitor()
        .map_or(WINDOW_HEIGHT, |monitor| {
            let screen = monitor.size().to_logical::<f64>(monitor.scale_factor());
            WINDOW_HEIGHT.min(screen.height - TASKBAR_AND_TITLE)
        });
    let window = WindowBuilder::new()
        .with_title("mania2mp4")
        .with_inner_size(LogicalSize::new(1200.0, height))
        .with_min_inner_size(LogicalSize::new(560.0, 480.0))
        .with_window_icon(window_icon())
        .build(&event_loop)?;

    let _ = app.dialog.set(rfd::FileDialog::new().set_parent(&window));

    let data_dir = dirs::data_local_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("mania2mp4");
    let mut context = wry::WebContext::new(Some(data_dir));
    let own_pages = origin.clone();
    let webview = wry::WebViewBuilder::new_with_web_context(&mut context)
        .with_url(&origin)
        .with_navigation_handler(move |url| {
            let own = url == own_pages || url.starts_with(&format!("{own_pages}/"));
            if !own
                && ["https://", "http://", "mailto:"]
                    .iter()
                    .any(|s| url.starts_with(s))
            {
                let _ = open::that_detached(&url);
            }
            own
        })
        .build(&window)
        .context("the app window needs the Microsoft Edge WebView2 Runtime")?;

    event_loop.run(move |event, _, control_flow| {
        let _keep_alive = (&webview, &runtime);
        *control_flow = ControlFlow::Wait;
        if let Event::WindowEvent {
            event: WindowEvent::CloseRequested,
            ..
        } = event
        {
            window.set_visible(false);
            // Let running renders stop ffmpeg and delete their unfinished file.
            app.closing.store(true, Ordering::Relaxed);
            for job in app.jobs.lock().unwrap().values() {
                job.cancel.store(true, Ordering::Relaxed);
            }
            let deadline = Instant::now() + Duration::from_secs(5);
            while app.running.load(Ordering::Relaxed) > 0 && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(50));
            }
            *control_flow = ControlFlow::Exit;
        }
    });
}

fn window_icon() -> Option<tao::window::Icon> {
    let image = image::load_from_memory(include_bytes!("../../frontend/static/favicon.png"));
    let image = image.ok()?.into_rgba8();
    let (width, height) = image.dimensions();
    tao::window::Icon::from_rgba(image.into_raw(), width, height).ok()
}

fn router(app: Arc<App>, origin: &str) -> Router {
    let host = origin.trim_start_matches("http://").to_string();
    let origin = origin.to_string();
    Router::new()
        .route("/healthz", get(|| async { "ok" }))
        .route("/v1/info", get(info))
        .route("/v1/beatmaps/:md5", get(beatmap))
        .route("/v1/pick-beatmap", post(pick_beatmap))
        .route("/v1/jobs/:id", post(render).get(progress))
        .route("/v1/jobs/:id/cancel", post(cancel))
        .route("/v1/jobs/:id/open", post(open_video))
        .route("/v1/jobs/:id/reveal", post(reveal_video))
        .fallback(asset)
        .with_state(app)
        .layer(DefaultBodyLimit::max(1024 * 1024 * 1024))
        // Web pages in the user's browser can reach localhost too: only accept
        // requests made by our own page.
        .layer(middleware::from_fn(move |request: Request, next: Next| {
            let is = |name, expected: &str| {
                request
                    .headers()
                    .get(name)
                    .map(|v| v.as_bytes() == expected.as_bytes())
            };
            let allowed = is(header::HOST, &host) == Some(true)
                && is(header::ORIGIN, &origin).unwrap_or(true);
            async move {
                if allowed {
                    next.run(request).await
                } else {
                    StatusCode::FORBIDDEN.into_response()
                }
            }
        }))
}

async fn asset(uri: Uri) -> Response {
    let path = percent_decode(uri.path().trim_start_matches('/'));
    // Unknown paths are client-side routes such as /contact.
    let (path, file) = match Ui::get(&path) {
        Some(file) => (path.as_str(), file),
        None => match Ui::get("index.html") {
            Some(file) => ("index.html", file),
            None => return StatusCode::NOT_FOUND.into_response(),
        },
    };
    ([(header::CONTENT_TYPE, mime(path))], file.data.into_owned()).into_response()
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = bytes
            .get(i + 1..i + 3)
            .filter(|_| bytes[i] == b'%')
            .and_then(|h| std::str::from_utf8(h).ok())
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        out.push(hex.unwrap_or(bytes[i]));
        i += if hex.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn mime(path: &str) -> &'static str {
    match path.rsplit('.').next().unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "js" => "text/javascript",
        "css" => "text/css",
        "json" => "application/json",
        "png" => "image/png",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        _ => "application/octet-stream",
    }
}

async fn info() -> Json<serde_json::Value> {
    let osu = OsuInstall::find().map(|osu| {
        json!({
            "folder": osu.root,
            "skins": osu.skins(),
            "currentSkin": osu.current_skin(),
            "maniaSpeed": osu.mania_speed(),
        })
    });
    Json(json!({
        "osu": osu,
        "desktop": true,
        "ffmpeg": find_ffmpeg().is_some(),
        "outputDir": output_dir(),
    }))
}

#[derive(Deserialize)]
struct PickQuery {
    /// Beatmap hash of the chosen replay, if there is one yet.
    #[serde(default)]
    md5: String,
}

/// Lets the user choose a beatmap, starting in osu!'s Songs folder. osu! unpacks
/// maps there, so a .osu file stands for the folder it is in.
async fn pick_beatmap(State(app): State<Arc<App>>, Query(query): Query<PickQuery>) -> Response {
    let result = tokio::task::spawn_blocking(move || choose_beatmap(&app, &query.md5)).await;
    match result {
        Ok(Ok(Some(value))) => Json(value).into_response(),
        Ok(Ok(None)) => StatusCode::NO_CONTENT.into_response(),
        Ok(Err(error)) => failure(format!("{error:#}")),
        Err(error) => failure(format!("the file dialog failed: {error}")),
    }
}

fn choose_beatmap(app: &App, md5: &str) -> anyhow::Result<Option<serde_json::Value>> {
    let mut dialog = app
        .dialog
        .get()
        .cloned()
        .unwrap_or_default()
        .add_filter("osu! beatmap", &["osu", "osz"]);
    if let Some(osu) = OsuInstall::find() {
        dialog = dialog.set_directory(osu.beatmap_folder(md5).unwrap_or_else(|| osu.songs()));
    }
    let Some(file) = dialog.pick_file() else {
        return Ok(None);
    };
    let archive = file
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("osz"));
    let map = if archive {
        file
    } else {
        file.parent()
            .context("the file has no folder")?
            .to_path_buf()
    };
    let contents = if archive {
        parse_osz(&std::fs::read(&map)?, md5)?
    } else {
        read_beatmap_folder(&map, md5)?
    };
    let name = map.file_name().map(|n| n.to_string_lossy().into_owned());
    let mut picked = app.picked_maps.lock().unwrap();
    picked.push(map);
    Ok(Some(json!({
        "id": picked.len() - 1,
        "name": name,
        "size": contents.files.values().map(|data| data.len()).sum::<usize>(),
        "matches": contents.difficulties.iter().any(|d| d.md5_matches),
    })))
}

/// Whether osu! has the map with this hash, so no .osz is needed.
async fn beatmap(UrlPath(md5): UrlPath<String>) -> Response {
    let folder =
        tokio::task::spawn_blocking(move || OsuInstall::find()?.beatmap_folder(&md5)).await;
    match folder.ok().flatten() {
        Some(path) => Json(json!({
            "name": path.file_name().map(|name| name.to_string_lossy()),
        }))
        .into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RenderQuery {
    width: Option<u32>,
    height: Option<u32>,
    fps: Option<u32>,
    scroll_speed: Option<f32>,
    /// Name of a skin installed in osu!; an uploaded .osk wins over it.
    skin: Option<String>,
    /// Beatmap chosen in the app's file dialog.
    map: Option<usize>,
}

struct Running<'a>(&'a AtomicU32);

impl Drop for Running<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

async fn render(
    State(app): State<Arc<App>>,
    UrlPath(id): UrlPath<String>,
    Query(query): Query<RenderQuery>,
    mut form: Multipart,
) -> Response {
    let job = Arc::new(Job::default());
    {
        let mut jobs = app.jobs.lock().unwrap();
        if app.closing.load(Ordering::Relaxed) {
            return StatusCode::SERVICE_UNAVAILABLE.into_response();
        }
        jobs.insert(id, job.clone());
    }

    let mut files: HashMap<String, axum::body::Bytes> = HashMap::new();
    loop {
        match form.next_field().await {
            Ok(Some(field)) => {
                let name = field.name().unwrap_or_default().to_string();
                match field.bytes().await {
                    Ok(data) => files.insert(name, data),
                    Err(e) => return failure(format!("upload: {e}")),
                };
            }
            Ok(None) => break,
            Err(e) => return failure(format!("upload: {e}")),
        }
    }

    let result = tokio::task::spawn_blocking(move || {
        app.running.fetch_add(1, Ordering::Relaxed);
        let _running = Running(&app.running);
        let picked_map = match query.map {
            Some(id) => {
                let path = app.picked_maps.lock().unwrap().get(id).cloned();
                Some(path.context("choose the beatmap again")?)
            }
            None => None,
        };
        render_job(&job, &files, &query, picked_map.as_deref())
    })
    .await;
    match result {
        Ok(Ok(value)) => Json(value).into_response(),
        Ok(Err(error)) => failure(format!("{error:#}")),
        Err(error) => failure(format!("the renderer crashed: {error}")),
    }
}

fn render_job(
    job: &Arc<Job>,
    files: &HashMap<String, axum::body::Bytes>,
    query: &RenderQuery,
    picked_map: Option<&Path>,
) -> anyhow::Result<serde_json::Value> {
    let file = |name: &str| files.get(name).map(|data| data.as_ref());
    let (picked_file, picked_folder) = match picked_map {
        Some(path) if path.is_dir() => (None, Some(path)),
        Some(path) => (Some(std::fs::read(path)?), None),
        None => (None, None),
    };
    let project = open_project(
        file("osr").context("missing .osr")?,
        file("osz").or(picked_file.as_deref()),
        picked_folder,
        file("osk"),
        query.skin.as_deref(),
    )?;
    let folder = output_dir();
    std::fs::create_dir_all(&folder)
        .with_context(|| format!("cannot create {}", folder.display()))?;

    // Rendered under a temporary name so the folder never shows a broken video.
    let partial = folder.join(format!(".{}.part.mp4", unique_id()));
    let shared = job.clone();
    project.render(
        &tmp_dir(),
        RenderOptions {
            width: query.width.unwrap_or(1366),
            height: query.height.unwrap_or(768),
            fps: query.fps.unwrap_or(60),
            scroll_speed: query.scroll_speed.unwrap_or(25.0),
            start_time_ms: None,
            end_time_ms: None,
            ffmpeg_path: require_ffmpeg()?,
            output_path: partial.to_string_lossy().into_owned(),
            audio_path: None,
            cancel: Some(job.cancel.clone()),
            progress: Some(Box::new(move |p| {
                shared.total.store(p.total_frames, Ordering::Relaxed);
                shared.frame.store(p.frame, Ordering::Relaxed);
            })),
        },
    )?;
    let output = free_path(&folder, &project.suggested_name());
    std::fs::rename(&partial, &output)?;
    let size = std::fs::metadata(&output)?.len();
    *job.output.lock().unwrap() = Some(output.clone());
    Ok(json!({
        "ok": true,
        "path": output,
        "size": size,
        "keys": project.beatmap.key_count,
        "mods": project.replay.play_mods.acronyms,
        "warnings": project.warnings,
    }))
}

fn failure(message: String) -> Response {
    let body = Json(json!({ "ok": false, "error": message }));
    (StatusCode::BAD_REQUEST, body).into_response()
}

async fn progress(State(app): State<Arc<App>>, UrlPath(id): UrlPath<String>) -> Response {
    match app.job(&id) {
        Some(job) => Json(json!({
            "frame": job.frame.load(Ordering::Relaxed),
            "total": job.total.load(Ordering::Relaxed),
        }))
        .into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn cancel(State(app): State<Arc<App>>, UrlPath(id): UrlPath<String>) -> StatusCode {
    match app.job(&id) {
        Some(job) => {
            job.cancel.store(true, Ordering::Relaxed);
            StatusCode::NO_CONTENT
        }
        None => StatusCode::NOT_FOUND,
    }
}

fn finished_video(app: &App, id: &str) -> Option<PathBuf> {
    let path = app.job(id)?.output.lock().unwrap().clone()?;
    path.is_file().then_some(path)
}

async fn open_video(State(app): State<Arc<App>>, UrlPath(id): UrlPath<String>) -> StatusCode {
    match finished_video(&app, &id).map(open::that_detached) {
        Some(Ok(())) => StatusCode::NO_CONTENT,
        _ => StatusCode::NOT_FOUND,
    }
}

async fn reveal_video(State(app): State<Arc<App>>, UrlPath(id): UrlPath<String>) -> StatusCode {
    let Some(path) = finished_video(&app, &id) else {
        return StatusCode::NOT_FOUND;
    };
    #[cfg(windows)]
    let shown = {
        use std::os::windows::process::CommandExt;
        // Explorer wants the quotes around the path only, not the whole argument.
        std::process::Command::new("explorer.exe")
            .raw_arg(format!("/select,\"{}\"", path.display()))
            .spawn()
            .is_ok()
    };
    #[cfg(not(windows))]
    let shown = path
        .parent()
        .is_some_and(|dir| open::that_detached(dir).is_ok());
    if shown {
        StatusCode::NO_CONTENT
    } else {
        StatusCode::NOT_FOUND
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asset_paths_are_decoded() {
        assert_eq!(
            percent_decode("files/Saint%20Cecilia.osk"),
            "files/Saint Cecilia.osk"
        );
        assert_eq!(percent_decode("100%"), "100%");
    }
}
