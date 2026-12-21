mod config;
mod session;
mod store;
#[cfg(test)]
mod tests;
mod update;

use super::{auth, AppConfig};
pub(crate) use session::{inherited_listener, run_session};

use anyhow::{bail, Context, Result};
use axum::{
    body::Body,
    extract::{DefaultBodyLimit, Path as RoutePath, Request, State},
    http::{header, HeaderMap, Method, StatusCode, Uri},
    middleware::{self, Next},
    response::{Html, IntoResponse, Redirect, Response},
    routing::{get, post, put},
    Json, Router,
};
use config::{App, Mode, RunMode, Settings, DESKTOP, PRIMARY};
use hyper_util::rt::TokioIo;
use serde::Deserialize;
use serde_json::{json, Value};
use session::Session;
use std::{
    collections::{BTreeMap, HashMap},
    fs, io,
    net::SocketAddr,
    path::PathBuf,
    sync::{Arc, Mutex as SyncMutex},
    time::{Duration, Instant},
};
use tokio::{
    net::{TcpListener, TcpStream},
    sync::Mutex,
    task::JoinHandle,
};
use tokio_rustls::TlsAcceptor;

const CONTROL: &str = "/control";
const START_LIMIT: Duration = Duration::from_secs(25);
const RESTART_DELAY: Duration = Duration::from_secs(5);
const WORKER_HEADER: &str = "x-rustx-worker";
pub(crate) const PROTECTION_HEADER: &str = "x-rustx-auth-enabled";

type Shared = Arc<Portal>;

struct Portal {
    state: Mutex<Supervisor>,
    config_path: PathBuf,
    settings_path: PathBuf,
    main_port: u16,
    browser_hosts: Vec<String>,
    resolution: String,
    tls: Option<TlsAcceptor>,
    cpu: SyncMutex<Option<(u64, u64)>>,
    update: Mutex<update::Update>,
    store_job: Mutex<store::Job>,
    boot_id: String,
}

struct Supervisor {
    mode: Mode,
    auth: Arc<auth::AuthManager>,
    settings: Settings,
    listeners: HashMap<u16, JoinHandle<Result<()>>>,
    instances: HashMap<String, Instance>,
}

#[derive(Default)]
struct Instance {
    session: Option<Session>,
    stopping: Option<JoinHandle<()>>,
    error: Option<String>,
    retry_at: Option<Instant>,
    failures: u8,
    held: bool,
}

impl Instance {
    fn stopping(&self) -> bool {
        self.stopping
            .as_ref()
            .is_some_and(|task| !task.is_finished())
    }

    fn start(&mut self, app: &App, resolution: &str) {
        if self.session.is_some() {
            return;
        }
        self.held = false;
        if self.stopping() {
            self.retry_at = Some(Instant::now());
            self.error = None;
            return;
        }
        self.stopping = None;
        self.retry_at = None;
        match Session::start(app, resolution) {
            Ok(session) => {
                self.session = Some(session);
                self.error = None;
            }
            Err(error) => self.failed(app, format!("{error:#}")),
        }
    }

    fn failed(&mut self, app: &App, error: String) {
        tracing::warn!("Session {}: {error}", app.id);
        self.error = Some(error);
        self.failures = self.failures.saturating_add(1);
        // Do not spin forever on a broken on-demand command after the visitor leaves.
        let retry = app.auto_restart && (app.run_mode == RunMode::AlwaysOn || self.failures <= 3);
        let delay = RESTART_DELAY * (1 << (self.failures - 1).min(4));
        self.retry_at = retry.then(|| Instant::now() + delay);
    }

    // Keep ownership of teardown even if the HTTP requester disconnects.
    // A replacement can only start after the previous runner has been reaped.
    fn stop(&mut self) {
        self.retry_at = None;
        if let Some(session) = self.session.take() {
            self.stopping = Some(tokio::spawn(session.stop()));
        }
    }

    fn reset(&mut self) {
        self.stop();
        self.held = false;
        self.failures = 0;
        self.error = None;
    }

    fn tick(&mut self, app: &App, resolution: &str) {
        if self.stopping() {
            return;
        }
        if let Some(session) = self.session.as_mut() {
            let ready = session.ready();
            if ready && session.started.elapsed() >= Duration::from_secs(60) {
                self.failures = 0;
            }
            if let Some(code) = session.exit_code() {
                self.stop();
                if code == session::KIOSK_CRASH_LOOP {
                    self.error =
                        Some("App closed repeatedly. Check its command and try again.".into());
                } else if code != 0 || !ready {
                    self.failed(
                        app,
                        "Session exited before it could continue; see the service log.".into(),
                    );
                } else if app.auto_restart {
                    self.retry_at = Some(Instant::now() + RESTART_DELAY);
                } else {
                    self.held = true;
                }
            } else if !ready && session.started.elapsed() >= START_LIMIT {
                self.stop();
                self.failed(app, "Timed out starting the GUI session.".into());
            } else if ready
                && app.run_mode == RunMode::OnDemand
                && session.idle(Duration::from_secs(app.idle_timeout_secs))
            {
                self.reset();
            }
            return;
        }
        if !self.held
            && (self.retry_at.is_some_and(|time| Instant::now() >= time)
                || (app.run_mode == RunMode::AlwaysOn
                    && self.error.is_none()
                    && self.retry_at.is_none()))
        {
            self.start(app, resolution);
        }
    }
}

fn primary(port: u16) -> App {
    let mut app = App::desktop(PRIMARY, port);
    app.run_mode = RunMode::AlwaysOn;
    app.auto_restart = true;
    app
}

async fn bind(port: u16) -> io::Result<TcpListener> {
    TcpListener::bind(SocketAddr::from(([0, 0, 0, 0], port))).await
}

impl Portal {
    fn listen(self: &Arc<Self>, listener: TcpListener, port: u16) -> JoinHandle<Result<()>> {
        let router = self.router(port);
        tokio::spawn(super::serve(listener, router, self.tls.clone()))
    }

    fn router(self: &Arc<Self>, port: u16) -> Router {
        let main = port == self.main_port;
        let mut router = Router::new()
            .route("/portal.css", get(portal_css))
            .route("/portal.js", get(portal_js))
            .route("/favicon.svg", get(super::serve_favicon))
            .route("/m3e-tokens.css", get(super::serve_tokens))
            .route("/gsflex-regular.ttf", get(super::serve_regular_font))
            .route("/gsflex-semibold.ttf", get(super::serve_semibold_font))
            .route("/api/auth/status", get(auth_status))
            .route(
                "/api/auth/login",
                post(auth_login).layer(DefaultBodyLimit::max(8192)),
            )
            .route("/api/auth/logout", post(auth_logout));
        if main {
            router = router
                .route(CONTROL, get(|| async { native_page("control", "") }))
                .route("/api/portal/setup", get(setup_status).post(complete_setup))
                .route("/api/portal/mode", put(change_mode))
                .route("/api/portal/password", put(change_password))
                .route("/api/portal/stats", get(stats))
                .route("/api/portal/update", get(update::status))
                .route("/api/portal/update/check", post(update::check))
                .route("/api/portal/update/apply", post(update::apply))
                .route("/api/portal/store/catalog", get(store::catalog))
                .route("/api/portal/store/install", post(store::install))
                .route("/api/portal/store/remove", post(store::remove))
                .route("/api/portal/store/job", get(store::job))
                .route("/api/portal/store/icon/{name}", get(store::icon))
                .route("/api/portal/installed", get(installed))
                .route("/api/portal/apps", get(apps).post(create_app))
                .route("/api/portal/apps/next-port", get(next_app_port))
                .route("/api/portal/apps/{id}", put(update_app).delete(delete_app))
                .route("/api/portal/apps/{id}/{action}", post(app_action));
        } else {
            router = router.route(CONTROL, get(control_redirect));
        }
        let portal = self.clone();
        router
            .fallback(move |req| proxy(portal.clone(), port, req))
            .layer(middleware::from_fn_with_state(self.clone(), request_guard))
            .layer(middleware::from_fn(auth::no_store_api))
            .with_state(self.clone())
    }

    async fn tick(self: &Arc<Self>) {
        let mut state = self.state.lock().await;
        let Supervisor {
            instances,
            settings,
            mode,
            ..
        } = &mut *state;
        instances.retain(|id, instance| {
            instance.stopping()
                || (id == PRIMARY && *mode == Mode::Desktop)
                || settings.all().any(|app| app.enabled && app.id == *id)
        });
        state.listeners.retain(|_, task| !task.is_finished());
        let missing: Vec<_> = state
            .settings
            .all()
            .filter(|app| app.enabled && !state.listeners.contains_key(&app.port))
            .map(|app| app.port)
            .collect();
        for port in missing {
            if let Ok(listener) = bind(port).await {
                state.listeners.insert(port, self.listen(listener, port));
                tracing::info!("Recovered app listener on port {port}");
            }
        }
        if state.mode == Mode::Setup {
            return;
        }
        let mut configured: Vec<App> = state
            .settings
            .all()
            .filter(|app| app.enabled && state.listeners.contains_key(&app.port))
            .cloned()
            .collect();
        if state.mode == Mode::Desktop {
            configured.push(primary(self.main_port));
        }
        for app in configured {
            state
                .instances
                .entry(app.id.clone())
                .or_default()
                .tick(&app, &self.resolution);
        }
    }

    async fn save_apps(
        self: &Arc<Self>,
        state: &mut Supervisor,
        settings: Settings,
    ) -> ApiResult<()> {
        settings
            .validate(self.main_port)
            .map_err(ApiError::invalid)?;
        let mut new_listeners = Vec::new();
        for app in settings
            .all()
            .filter(|app| app.enabled && !state.listeners.contains_key(&app.port))
        {
            let was_enabled = state
                .settings
                .all()
                .any(|old| old.enabled && old.id == app.id && old.port == app.port);
            if was_enabled {
                if let Ok(listener) = bind(app.port).await {
                    new_listeners.push((app.port, listener));
                }
                continue;
            }
            let listener = bind(app.port).await.map_err(|err| {
                ApiError(StatusCode::CONFLICT, format!("Port {}: {err}", app.port))
            })?;
            new_listeners.push((app.port, listener));
        }
        let data = serde_json::to_vec_pretty(&settings).map_err(ApiError::internal)?;
        config::atomic_write(&self.settings_path, &data).map_err(ApiError::internal)?;
        state.listeners.retain(|port, task| {
            let keep = settings.all().any(|app| app.enabled && app.port == *port);
            if !keep {
                task.abort();
            }
            keep
        });
        for (id, instance) in &mut state.instances {
            if id == PRIMARY {
                continue;
            }
            let before = state.settings.all().find(|app| app.id == *id);
            let after = settings.all().find(|app| app.id == *id);
            if !matches!((before, after), (Some(old), Some(new)) if old.same_runner(new)) {
                instance.reset();
            }
        }
        for (port, listener) in new_listeners {
            state.listeners.insert(port, self.listen(listener, port));
        }
        state.settings = settings;
        Ok(())
    }
}

pub(crate) async fn run(config: AppConfig, contents: String) -> Result<()> {
    // Adopt descendants of exited runners so teardown can reap them even when
    // the supervisor was started without an init system.
    if unsafe { libc::prctl(libc::PR_SET_CHILD_SUBREAPER, 1, 0, 0, 0) } == -1 {
        tracing::warn!(
            "Could not enable session reaping: {}",
            io::Error::last_os_error()
        );
    }
    let path = super::config_path();
    let mode = Mode::read(&contents)?;
    let resolution = config::value(&contents, "RESOLUTION")
        .unwrap_or("1920x1080")
        .to_owned();
    let tls = auth::tls_acceptor(&config.tls_cert, &config.tls_key)?;
    let settings_path = config::settings_path(&contents);
    let browser_hosts = auth::browser_hosts(&config.portal_hosts);
    drop(contents);
    let settings = match fs::read(&settings_path) {
        Ok(bytes) => serde_json::from_slice::<Settings>(&bytes).context("Parse portal settings")?,
        Err(error) if error.kind() == io::ErrorKind::NotFound => Settings::defaults(config.port),
        Err(error) => return Err(error).context("Read portal settings"),
    };
    settings.validate(config.port)?;
    let main_listener = bind(config.port).await?;
    let portal = Arc::new(Portal {
        state: Mutex::new(Supervisor {
            mode,
            auth: Arc::new(auth::AuthManager::new(&config.auth_password, tls.is_some())),
            settings: settings.clone(),
            listeners: HashMap::new(),
            instances: HashMap::new(),
        }),
        config_path: path,
        settings_path,
        main_port: config.port,
        browser_hosts,
        resolution,
        tls,
        cpu: SyncMutex::new(cpu_ticks()),
        update: Mutex::default(),
        store_job: Mutex::default(),
        boot_id: auth::random_token()?,
    });
    let mut main = portal.listen(main_listener, config.port);
    {
        let mut state = portal.state.lock().await;
        for app in settings.all().filter(|app| app.enabled) {
            match bind(app.port).await {
                Ok(listener) => {
                    state
                        .listeners
                        .insert(app.port, portal.listen(listener, app.port));
                }
                Err(error) => tracing::warn!(
                    "Could not listen for {} on port {}: {error}",
                    app.id,
                    app.port
                ),
            }
        }
    }
    tracing::info!("rustx-web {} mode on port {}", mode.name(), config.port);
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut terminate = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    let mut interrupt = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::interrupt())?;
    let result = loop {
        tokio::select! {
            result = &mut main => break result.context("Control Panel listener stopped").and_then(|result| result),
            _ = tick.tick() => portal.tick().await,
            _ = terminate.recv() => break Ok(()),
            _ = interrupt.recv() => break Ok(()),
        }
    };
    main.abort();
    let mut state = portal.state.lock().await;
    for (_, task) in state.listeners.drain() {
        task.abort();
    }
    for (_, instance) in state.instances.iter_mut() {
        instance.stop();
    }
    for (_, instance) in state.instances.drain() {
        if let Some(task) = instance.stopping {
            let _ = task.await;
        }
    }
    result
}

type ApiResult<T> = std::result::Result<T, ApiError>;

struct ApiError(StatusCode, String);

impl ApiError {
    fn invalid(error: impl std::fmt::Display) -> Self {
        Self(StatusCode::BAD_REQUEST, error.to_string())
    }

    fn internal(error: impl std::fmt::Display) -> Self {
        tracing::warn!("{error}");
        Self(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Operation failed. See the service log.".into(),
        )
    }

    fn missing() -> Self {
        Self(StatusCode::NOT_FOUND, "App not found".into())
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(json!({ "error": self.1 }))).into_response()
    }
}

fn authority<'a>(headers: &'a HeaderMap, uri: &'a Uri) -> Option<&'a str> {
    uri.authority()
        .map(|host| host.as_str())
        .or_else(|| headers.get(header::HOST)?.to_str().ok())
}

async fn request_guard(State(portal): State<Shared>, mut req: Request, next: Next) -> Response {
    let state = portal.state.lock().await;
    let auth = state.auth.clone();
    if let Err(reason) = auth::check_origin(&req, &auth, &portal.browser_hosts) {
        return (StatusCode::FORBIDDEN, reason).into_response();
    }
    let path = req.uri().path();
    if path.starts_with("/api/")
        && !matches!(
            path,
            "/api/auth/login" | "/api/auth/logout" | "/api/auth/status"
        )
    {
        let Some(grant) = auth.authorize(req.headers()) else {
            return ApiError(StatusCode::UNAUTHORIZED, "Authentication required".into())
                .into_response();
        };
        req.extensions_mut().insert(grant);
    }
    drop(state);
    // Auth handlers use the same manager that checked this request. Management
    // mutations additionally recheck it under the supervisor lock.
    req.extensions_mut().insert(auth);
    next.run(req).await
}

async fn auth_status(
    axum::Extension(auth): axum::Extension<Arc<auth::AuthManager>>,
    headers: HeaderMap,
) -> impl IntoResponse {
    auth::auth_status(State(auth), headers).await
}

async fn auth_login(
    State(portal): State<Shared>,
    axum::Extension(auth): axum::Extension<Arc<auth::AuthManager>>,
    peer: axum::Extension<SocketAddr>,
    body: Json<auth::LoginRequest>,
) -> Response {
    let response = auth::auth_login(State(auth.clone()), peer, body).await;
    if Arc::ptr_eq(&portal.state.lock().await.auth, &auth) {
        response
    } else {
        StatusCode::UNAUTHORIZED.into_response()
    }
}

async fn auth_logout(
    axum::Extension(auth): axum::Extension<Arc<auth::AuthManager>>,
    headers: HeaderMap,
) -> Response {
    auth::auth_logout(State(auth), headers).await
}

// Require the supervisor lock here: authorisation may change during body
// extraction, password derivation, or while waiting for another mutation.
fn check_auth(_state: &Supervisor, grant: &auth::Grant) -> ApiResult<()> {
    if !grant.valid() {
        return Err(ApiError(
            StatusCode::UNAUTHORIZED,
            "Authentication settings changed".into(),
        ));
    }
    Ok(())
}

async fn setup_status(State(portal): State<Shared>) -> Json<Value> {
    let state = portal.state.lock().await;
    Json(
        json!({ "mode": state.mode, "setup_required": state.mode == Mode::Setup,
        "password_enabled": state.auth.enabled(), "port": portal.main_port }),
    )
}

#[derive(Deserialize)]
struct Setup {
    mode: Mode,
    password: Option<String>,
}

#[derive(Deserialize)]
struct ChangeMode {
    mode: Mode,
}

#[derive(Deserialize)]
struct Password {
    password: String,
}

async fn password_spec(password: String) -> ApiResult<String> {
    if password.len() > 1024 {
        return Err(ApiError::invalid("Password is too long"));
    }
    auth::password_job(move || auth::password_spec(&password))
        .await
        .map_err(|status| ApiError(status, "Password service busy; try again shortly".into()))?
        .map_err(ApiError::internal)
}

async fn complete_setup(
    State(portal): State<Shared>,
    axum::Extension(auth): axum::Extension<auth::Grant>,
    Json(setup): Json<Setup>,
) -> ApiResult<Response> {
    set_mode(&portal, &auth, setup.mode, true, setup.password).await
}

async fn change_mode(
    State(portal): State<Shared>,
    axum::Extension(auth): axum::Extension<auth::Grant>,
    Json(body): Json<ChangeMode>,
) -> ApiResult<Response> {
    set_mode(&portal, &auth, body.mode, false, None).await
}

async fn set_mode(
    portal: &Portal,
    auth: &auth::Grant,
    mode: Mode,
    setup: bool,
    password: Option<String>,
) -> ApiResult<Response> {
    let password = match password {
        Some(value) => Some(password_spec(value).await?),
        None => None,
    };
    let mut state = portal.state.lock().await;
    check_auth(&state, auth)?;
    state
        .mode
        .transition(mode, setup)
        .map_err(ApiError::invalid)?;
    config::persist_mode(&portal.config_path, mode, password.as_deref())
        .map_err(ApiError::internal)?;
    state.mode = mode;
    if mode == Mode::Desktop {
        state
            .instances
            .entry(PRIMARY.into())
            .or_default()
            .start(&primary(portal.main_port), &portal.resolution);
    } else if let Some(instance) = state.instances.get_mut(PRIMARY) {
        instance.reset();
    }
    Ok(update_auth(&mut state, password, json!({ "mode": mode })))
}

async fn change_password(
    State(portal): State<Shared>,
    axum::Extension(auth): axum::Extension<auth::Grant>,
    Json(body): Json<Password>,
) -> ApiResult<Response> {
    let password = password_spec(body.password).await?;
    let mut state = portal.state.lock().await;
    check_auth(&state, &auth)?;
    config::persist_mode(&portal.config_path, state.mode, Some(&password))
        .map_err(ApiError::internal)?;
    Ok(update_auth(
        &mut state,
        Some(password),
        json!({ "ok": true }),
    ))
}

fn update_auth(state: &mut Supervisor, password: Option<String>, body: Value) -> Response {
    if let Some(password) = password {
        state.auth.revoke_all();
        state.auth = Arc::new(auth::AuthManager::new(&password, state.auth.tls_active));
        return state.auth.session_response(body);
    }
    Json(body).into_response()
}

async fn installed() -> ApiResult<Json<Vec<config::InstalledApp>>> {
    tokio::task::spawn_blocking(config::discover)
        .await
        .map(Json)
        .map_err(ApiError::internal)
}

async fn next_app_port(State(portal): State<Shared>) -> ApiResult<Json<u16>> {
    let used: std::collections::HashSet<_> = portal
        .state
        .lock()
        .await
        .settings
        .all()
        .map(|app| app.port)
        .chain(std::iter::once(portal.main_port))
        .collect();
    for port in 8081..=u16::MAX {
        if !used.contains(&port) && bind(port).await.is_ok() {
            return Ok(Json(port));
        }
    }
    Err(ApiError(
        StatusCode::CONFLICT,
        "No free app port found".into(),
    ))
}

async fn apps(State(portal): State<Shared>) -> Json<Value> {
    let running = portal
        .state
        .lock()
        .await
        .instances
        .values()
        .any(|instance| instance.session.is_some());
    let rss = if running {
        tokio::task::spawn_blocking(|| {
            let mut rss = BTreeMap::<i32, u64>::new();
            for process in session::processes() {
                *rss.entry(process.sid).or_default() += process.rss;
            }
            rss
        })
        .await
        .unwrap_or_default()
    } else {
        BTreeMap::new()
    };
    let state = portal.state.lock().await;
    Json(json!(state.settings.all().map(|app| {
        let instance = state.instances.get(&app.id);
        let session = instance.and_then(|instance| instance.session.as_ref());
        let listening = state.listeners.contains_key(&app.port);
        let error = if app.enabled && !listening {
            Some("Port is unavailable")
        } else {
            instance.and_then(|instance| instance.error.as_deref())
        };
        let status = match session {
            Some(session) if session.ready() => "running",
            Some(_) => "starting",
            None if !app.enabled => "disabled",
            None if error.is_some() => "error",
            None if instance.is_some_and(|i| i.retry_at.is_some()) => "starting",
            None if instance.is_some_and(Instance::stopping) => "stopping",
            None => "stopped",
        };
        json!({ "app": app, "status": status, "error": error,
            "clients": session.map_or(0, Session::clients),
            "ram_bytes": session.and_then(|session| rss.get(&session.session_id())).copied().unwrap_or(0) })
    }).collect::<Vec<_>>()))
}

async fn create_app(
    State(portal): State<Shared>,
    axum::Extension(auth): axum::Extension<auth::Grant>,
    Json(app): Json<App>,
) -> ApiResult<StatusCode> {
    let mut state = portal.state.lock().await;
    check_auth(&state, &auth)?;
    let mut settings = state.settings.clone();
    settings.apps.push(app);
    portal.save_apps(&mut state, settings).await?;
    Ok(StatusCode::CREATED)
}

async fn update_app(
    State(portal): State<Shared>,
    axum::Extension(auth): axum::Extension<auth::Grant>,
    RoutePath(id): RoutePath<String>,
    Json(app): Json<App>,
) -> ApiResult<StatusCode> {
    if app.id != id {
        return Err(ApiError::invalid("App ID cannot be changed"));
    }
    let mut state = portal.state.lock().await;
    check_auth(&state, &auth)?;
    let mut settings = state.settings.clone();
    if id == DESKTOP {
        settings.desktop = app;
    } else {
        *settings
            .apps
            .iter_mut()
            .find(|app| app.id == id)
            .ok_or_else(ApiError::missing)? = app;
    }
    portal.save_apps(&mut state, settings).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn delete_app(
    State(portal): State<Shared>,
    axum::Extension(auth): axum::Extension<auth::Grant>,
    RoutePath(id): RoutePath<String>,
) -> ApiResult<StatusCode> {
    let mut state = portal.state.lock().await;
    check_auth(&state, &auth)?;
    let mut settings = state.settings.clone();
    let index = settings
        .apps
        .iter()
        .position(|app| app.id == id)
        .ok_or_else(ApiError::missing)?;
    settings.apps.remove(index);
    portal.save_apps(&mut state, settings).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn app_action(
    State(portal): State<Shared>,
    axum::Extension(auth): axum::Extension<auth::Grant>,
    RoutePath((id, action)): RoutePath<(String, String)>,
) -> ApiResult<StatusCode> {
    let mut state = portal.state.lock().await;
    check_auth(&state, &auth)?;
    let app = state
        .settings
        .all()
        .find(|app| app.id == id)
        .cloned()
        .ok_or_else(ApiError::missing)?;
    if state.mode == Mode::Setup || !app.enabled || !state.listeners.contains_key(&app.port) {
        return Err(ApiError(
            StatusCode::CONFLICT,
            "Session is unavailable".into(),
        ));
    }
    let instance = state.instances.entry(id).or_default();
    match action.as_str() {
        "stop" => {
            instance.reset();
            instance.held = true;
        }
        "start" | "restart" => {
            if action == "restart" {
                instance.reset();
            }
            instance.failures = 0;
            instance.start(&app, &portal.resolution);
            if let Some(error) = &instance.error {
                return Err(ApiError::internal(error));
            }
        }
        _ => return Err(ApiError::missing()),
    }
    Ok(if instance.stopping() {
        StatusCode::ACCEPTED
    } else {
        StatusCode::NO_CONTENT
    })
}

fn cpu_ticks() -> Option<(u64, u64)> {
    let stat = fs::read_to_string("/proc/stat").ok()?;
    let ticks: Vec<u64> = stat
        .lines()
        .next()?
        .split_whitespace()
        .skip(1)
        .take(8)
        .map(str::parse)
        .collect::<std::result::Result<_, _>>()
        .ok()?;
    Some((ticks.iter().sum(), ticks.get(3)? + ticks.get(4)?))
}

async fn stats(State(portal): State<Shared>) -> Json<Value> {
    let hostname = fs::read_to_string("/proc/sys/kernel/hostname").unwrap_or_default();
    let memory = fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let read_memory = |field: &str| {
        memory
            .lines()
            .find_map(|line| {
                line.strip_prefix(field)?
                    .split_whitespace()
                    .next()?
                    .parse::<u64>()
                    .ok()
            })
            .unwrap_or(0)
            * 1024
    };
    let current = cpu_ticks();
    let previous = std::mem::replace(&mut *portal.cpu.lock().unwrap(), current);
    let cpu_percent =
        current
            .zip(previous)
            .and_then(|((total, idle), (previous_total, previous_idle))| {
                let elapsed = total.checked_sub(previous_total)?;
                (elapsed > 0).then(|| {
                    100.0 * elapsed.saturating_sub(idle.saturating_sub(previous_idle)) as f64
                        / elapsed as f64
                })
            });
    Json(json!({
        "hostname": hostname.trim(),
        "cpu_percent": cpu_percent,
        "logical_cpus": std::thread::available_parallelism().map_or(1, usize::from),
        "ram_total_bytes": read_memory("MemTotal:"),
        "ram_available_bytes": read_memory("MemAvailable:"),
    }))
}

fn native_page(view: &str, app: &str) -> Response {
    // App names can originate in a desktop entry or a management request.
    let escaped = app
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;");
    let html = include_str!("../../web-client/portal.html")
        .replace("__UI_VERSION__", super::UI_VERSION)
        .replace("__PORTAL_VIEW__", view)
        .replace("__APP_NAME__", &escaped);
    (
        [
            ("cache-control", "no-store"),
            ("x-content-type-options", "nosniff"),
            (
                "content-security-policy",
                "default-src 'self'; frame-ancestors 'none'; form-action 'self'",
            ),
        ],
        Html(html),
    )
        .into_response()
}

async fn portal_css() -> impl IntoResponse {
    (
        [("content-type", "text/css"), ("cache-control", "no-cache")],
        include_str!("../../web-client/portal.css"),
    )
}

async fn portal_js() -> impl IntoResponse {
    (
        [
            ("content-type", "application/javascript"),
            ("cache-control", "no-cache"),
        ],
        include_str!("../../web-client/portal.js"),
    )
}

async fn control_redirect(State(portal): State<Shared>, headers: HeaderMap, uri: Uri) -> Response {
    let host = authority(&headers, &uri)
        .and_then(|value| value.parse::<axum::http::uri::Authority>().ok());
    let Some(host) = host else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let scheme = if portal.tls.is_some() {
        "https"
    } else {
        "http"
    };
    Redirect::temporary(&format!(
        "{scheme}://{}:{}{CONTROL}",
        host.host(),
        portal.main_port
    ))
    .into_response()
}

async fn proxy(portal: Shared, port: u16, req: Request) -> Response {
    let root = req.uri().path() == "/" && matches!(*req.method(), Method::GET | Method::HEAD);
    let upgrade = req
        .headers()
        .get(header::UPGRADE)
        .is_some_and(|value| value.as_bytes().eq_ignore_ascii_case(b"websocket"));
    let (addr, secret, client, protected) = {
        let mut state = portal.state.lock().await;
        let main = port == portal.main_port;
        if main && state.mode != Mode::Desktop {
            return if root {
                native_page("control", "")
            } else {
                StatusCode::NOT_FOUND.into_response()
            };
        }
        let app = if main {
            primary(port)
        } else {
            let Some(app) = state
                .settings
                .all()
                .find(|app| app.enabled && app.port == port)
            else {
                return StatusCode::NOT_FOUND.into_response();
            };
            app.clone()
        };
        if !req
            .extensions()
            .get::<Arc<auth::AuthManager>>()
            .is_some_and(|old| Arc::ptr_eq(old, &state.auth))
        {
            return StatusCode::UNAUTHORIZED.into_response();
        }
        let Some(grant) = state.auth.authorize(req.headers()) else {
            return if root {
                native_page("open", "")
            } else {
                StatusCode::UNAUTHORIZED.into_response()
            };
        };
        if state.mode == Mode::Setup {
            return if root {
                native_page("setup-pending", &app.name)
            } else {
                StatusCode::SERVICE_UNAVAILABLE.into_response()
            };
        }
        let protected = state.auth.enabled();
        let instance = state.instances.entry(app.id.clone()).or_default();
        if root && req.method() == Method::GET && instance.session.is_none() {
            let retry = req.uri().query() == Some("retry=1");
            if retry {
                instance.failures = 0;
            }
            if retry || (instance.error.is_none() && instance.retry_at.is_none()) {
                instance.start(&app, &portal.resolution);
            }
        }
        let Some(session) = instance.session.as_ref() else {
            return if root {
                let view = if instance.retry_at.is_some() {
                    "starting"
                } else {
                    "failed"
                };
                (
                    StatusCode::SERVICE_UNAVAILABLE,
                    native_page(view, &app.name),
                )
                    .into_response()
            } else {
                StatusCode::SERVICE_UNAVAILABLE.into_response()
            };
        };
        if root {
            session.touch();
        }
        if !session.ready() {
            return if root {
                native_page("starting", &app.name)
            } else {
                StatusCode::SERVICE_UNAVAILABLE.into_response()
            };
        }
        (
            session.addr,
            session.secret.clone(),
            upgrade.then(|| (session.client(req.uri().path() == "/ws"), grant)),
            protected,
        )
    };
    match forward(req, addr, secret, client, protected).await {
        Ok(response) => response,
        Err(error) => {
            tracing::debug!("Stream proxy error: {error:#}");
            StatusCode::BAD_GATEWAY.into_response()
        }
    }
}

fn strip_hop_headers(headers: &mut HeaderMap, upgrade: bool) {
    let nominated: Vec<_> = headers
        .get_all(header::CONNECTION)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .filter_map(|name| header::HeaderName::from_bytes(name.trim().as_bytes()).ok())
        .collect();
    for name in nominated {
        if !upgrade || name != header::UPGRADE {
            headers.remove(name);
        }
    }
    for key in [
        header::CONNECTION,
        header::TE,
        header::TRAILER,
        header::TRANSFER_ENCODING,
        header::PROXY_AUTHORIZATION,
        header::PROXY_AUTHENTICATE,
    ] {
        headers.remove(key);
    }
    headers.remove("keep-alive");
    headers.remove("proxy-connection");
    if upgrade {
        headers.insert(
            header::CONNECTION,
            header::HeaderValue::from_static("upgrade"),
        );
    } else {
        headers.remove(header::UPGRADE);
    }
}

async fn forward(
    mut req: Request,
    addr: SocketAddr,
    secret: String,
    client: Option<(session::Client, auth::Grant)>,
    protected: bool,
) -> Result<Response> {
    let upgrade = client.is_some();
    let downstream = upgrade.then(|| hyper::upgrade::on(&mut req));
    strip_hop_headers(req.headers_mut(), upgrade);
    req.headers_mut().remove(header::COOKIE);
    req.headers_mut().remove(header::AUTHORIZATION);
    req.headers_mut().remove(header::EXPECT);
    req.headers_mut()
        .insert(header::HOST, addr.to_string().parse()?);
    let mut secret = header::HeaderValue::from_str(&secret)?;
    secret.set_sensitive(true);
    req.headers_mut().insert(WORKER_HEADER, secret);
    req.headers_mut().insert(
        PROTECTION_HEADER,
        header::HeaderValue::from_static(if protected { "1" } else { "0" }),
    );
    *req.uri_mut() = req
        .uri()
        .path_and_query()
        .map_or("/", |path| path.as_str())
        .parse()?;
    *req.version_mut() = axum::http::Version::HTTP_11;
    let stream = tokio::time::timeout(Duration::from_secs(2), TcpStream::connect(addr)).await??;
    stream.set_nodelay(true)?;
    let (mut sender, connection) =
        hyper::client::conn::http1::handshake(TokioIo::new(stream)).await?;
    tokio::spawn(connection.with_upgrades());
    let mut response = if upgrade {
        tokio::time::timeout(Duration::from_secs(10), sender.send_request(req)).await??
    } else {
        sender.send_request(req).await?
    };
    let switching = response.status() == StatusCode::SWITCHING_PROTOCOLS;
    if switching {
        let (Some(downstream), Some((client, grant))) = (downstream, client) else {
            bail!("Unexpected worker upgrade");
        };
        let upstream = hyper::upgrade::on(&mut response);
        tokio::spawn(async move {
            let _client = client;
            if let Ok(Ok((downstream, upstream))) =
                tokio::time::timeout(Duration::from_secs(10), async {
                    tokio::try_join!(downstream, upstream)
                })
                .await
            {
                let mut downstream = TokioIo::new(downstream);
                let mut upstream = TokioIo::new(upstream);
                tokio::select! {
                    biased;
                    _ = grant.revoked() => {}
                    _ = tokio::io::copy_bidirectional(&mut downstream, &mut upstream) => {}
                }
            }
        });
    }
    strip_hop_headers(response.headers_mut(), switching);
    Ok(response.map(Body::new))
}
