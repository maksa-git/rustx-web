use super::*;
use tower::ServiceExt;

fn test_portal(auth: Arc<auth::AuthManager>) -> Shared {
    Arc::new(Portal {
        state: Mutex::new(Supervisor {
            mode: Mode::Portal,
            auth,
            settings: Settings::defaults(8080),
            listeners: HashMap::new(),
            instances: HashMap::new(),
        }),
        config_path: PathBuf::new(),
        settings_path: PathBuf::new(),
        main_port: 8080,
        browser_hosts: vec!["localhost".into()],
        resolution: "800x600".into(),
        tls: None,
        cpu: SyncMutex::new(None),
        update: Mutex::default(),
        store_job: Mutex::default(),
        boot_id: String::new(),
    })
}

fn request(path: &str) -> axum::http::request::Builder {
    axum::http::Request::builder()
        .uri(path)
        .header(header::HOST, "localhost:8080")
        .extension(SocketAddr::from(([127, 0, 0, 1], 12345)))
}

#[tokio::test]
async fn auth_is_shared_across_ports_and_never_accepted_from_urls() {
    let portal = test_portal(Arc::new(auth::AuthManager::new("test", false)));
    let router = portal.router(8080);
    let login = request("/api/auth/login")
        .method(Method::POST)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(r#"{"password":"test"}"#))
        .unwrap();
    let response = router.clone().oneshot(login).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    let cookie = response.headers()[header::SET_COOKIE]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap();
    let token = cookie.split_once('=').unwrap().1;
    let query = request(&format!("/api/portal/setup?token={token}"))
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        router.clone().oneshot(query).await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );
    let setup = || {
        request("/api/portal/setup")
            .header(header::COOKIE, cookie)
            .body(Body::empty())
            .unwrap()
    };
    assert_eq!(
        router.clone().oneshot(setup()).await.unwrap().status(),
        StatusCode::OK
    );
    let logout = request("/api/auth/logout")
        .method(Method::POST)
        .header(header::COOKIE, cookie)
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        portal.router(8089).oneshot(logout).await.unwrap().status(),
        StatusCode::OK
    );
    assert_eq!(
        router.oneshot(setup()).await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );
}

#[tokio::test]
async fn locked_root_does_not_disclose_or_launch_an_app() {
    let portal = test_portal(Arc::new(auth::AuthManager::new("test", false)));
    let response = portal
        .router(8089)
        .oneshot(request("/").body(Body::empty()).unwrap())
        .await
        .unwrap();
    let body = axum::body::to_bytes(response.into_body(), 100_000)
        .await
        .unwrap();
    assert!(!std::str::from_utf8(&body)
        .unwrap()
        .contains("Desktop Session"));
    assert!(portal.state.lock().await.instances.is_empty());
}

#[tokio::test]
async fn password_rotation_invalidates_in_flight_mutations() {
    let portal = test_portal(Arc::new(auth::AuthManager::new("", false)));
    let mut state = portal.state.lock().await;
    let grant = state.auth.authorize(&HeaderMap::new()).unwrap();
    assert!(check_auth(&state, &grant).is_ok());
    let _ = update_auth(&mut state, Some("test".into()), json!({}));
    assert!(matches!(
        check_auth(&state, &grant),
        Err(ApiError(StatusCode::UNAUTHORIZED, _))
    ));
}

#[test]
fn broken_on_demand_sessions_stop_retrying() {
    let mut app = App::desktop(DESKTOP, 8089);
    app.auto_restart = true;
    let mut instance = Instance::default();
    for _ in 0..3 {
        instance.failed(&app, "failed".into());
        assert!(instance.retry_at.is_some());
    }
    instance.failed(&app, "failed".into());
    assert!(instance.retry_at.is_none());
    instance.reset();
    assert_eq!(instance.failures, 0);
    assert!(instance.error.is_none());
}

#[tokio::test]
async fn restart_is_queued_until_cleanup_completes() {
    let cleanup = tokio::spawn(std::future::pending());
    let mut instance = Instance {
        stopping: Some(cleanup),
        ..Default::default()
    };
    let app = App::desktop(DESKTOP, 8089);
    instance.start(&app, "800x600");
    instance.tick(&app, "800x600");
    assert!(instance.session.is_none());
    assert!(instance.retry_at.is_some());
    instance.reset();
    assert!(instance.retry_at.is_none());
    instance.stopping.unwrap().abort();
}

#[test]
fn metadata_edits_preserve_the_runner() {
    let old = App::desktop(DESKTOP, 8089);
    let mut new = old.clone();
    new.name = "Work".into();
    new.idle_timeout_secs = 60;
    assert!(old.same_runner(&new));
    new.enabled = false;
    assert!(!old.same_runner(&new));
}
