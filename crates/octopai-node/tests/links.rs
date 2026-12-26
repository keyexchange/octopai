//! Two nodes that carry events between them over loopback UDP, and the status route.

use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use axum::Router;
use http_body_util::BodyExt;
use octopai_crypto::SecretBox;
use octopai_link::{system_time, DeviceKey, FleetKey, Role};
use octopai_node::config::{AppConfig, UdpLinkConfig};
use octopai_node::db::{self, DEFAULT_WORKSPACE};
use octopai_node::state::{AppState, SharedState};
use octopai_node::{build_router, links};
use serde_json::{json, Value};
use std::net::UdpSocket;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;
use tower::ServiceExt;

const PASSWORD: &str = "deep-ocean-lantern-99!";

struct Folder(PathBuf);

impl Folder {
    fn new() -> Self {
        let name = format!("octopai_links_{}", uuid::Uuid::new_v4().simple());
        let path = std::env::temp_dir().join(name);
        std::fs::create_dir_all(path.join("certificates")).unwrap();
        Self(path)
    }

    fn at(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Ports that were free a moment ago.
fn free_ports<const N: usize>() -> [u16; N] {
    let sockets: [UdpSocket; N] = std::array::from_fn(|_| UdpSocket::bind("127.0.0.1:0").unwrap());
    sockets.map(|s| s.local_addr().unwrap().port())
}

/// A fleet of two nodes whose files are in one folder.
struct Pair {
    folder: Folder,
    ports: [u16; 2],
    fleet: FleetKey,
    keys: Vec<DeviceKey>,
}

impl Pair {
    /// Write the certificate of node `i` again.
    fn issue(&self, i: usize, name: &str, seconds: u64) {
        let expires = system_time() + seconds;
        let cert = self
            .fleet
            .issue(name, Role::Node, self.keys[i].public(), expires);
        std::fs::write(
            self.folder.at(&format!("certificates/{i}.json")),
            serde_json::to_string(&cert).unwrap(),
        )
        .unwrap();
    }

    fn new() -> Self {
        let folder = Folder::new();
        let fleet = FleetKey::generate();
        std::fs::write(
            folder.at("fleet.json"),
            serde_json::to_string(&fleet.public()).unwrap(),
        )
        .unwrap();
        let keys: Vec<_> = (0..2).map(|_| DeviceKey::generate()).collect();
        for (i, key) in keys.iter().enumerate() {
            std::fs::write(
                folder.at(&format!("{i}.key")),
                hex::encode(key.secret_bytes().as_slice()),
            )
            .unwrap();
        }
        let pair = Self {
            folder,
            ports: free_ports(),
            fleet,
            keys,
        };
        pair.issue(0, "node-0", 3600);
        pair.issue(1, "node-1", 3600);
        pair
    }

    fn config(&self, i: usize) -> AppConfig {
        let mut config = AppConfig::default();
        config.security.allow_public_registration = true;
        config.links.enabled = true;
        config.links.device_key_file = Some(self.folder.at(&format!("{i}.key")));
        config.links.fleet_public_file = Some(self.folder.at("fleet.json"));
        config.links.certificates_dir = Some(self.folder.at("certificates"));
        config.links.key_exprs = vec!["fleet/**".into()];
        config.links.udp = vec![UdpLinkConfig {
            name: "wifi".into(),
            bind: format!("127.0.0.1:{}", self.ports[i]),
            targets: vec![format!("127.0.0.1:{}", self.ports[1 - i])],
            ..UdpLinkConfig::default()
        }];
        config
    }
}

fn state(config: AppConfig) -> SharedState {
    config.validate().unwrap();
    let secrets = SecretBox::generate();
    let (conn, identity) = db::open_memory(&secrets).unwrap();
    AppState::new(config, conn, secrets, identity).unwrap()
}

async fn get(app: &Router, uri: &str, cookie: &str) -> (StatusCode, Value) {
    let request = Request::builder()
        .uri(uri)
        .header(header::COOKIE, cookie)
        .body(Body::empty())
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

async fn post(
    app: &Router,
    uri: &str,
    cookie: &str,
    csrf: &str,
    body: Value,
) -> (StatusCode, String, Value) {
    let request = Request::builder()
        .method(Method::POST)
        .uri(uri)
        .header(header::COOKIE, cookie)
        .header(header::CONTENT_TYPE, "application/json")
        .header("x-csrf-token", csrf)
        .body(Body::from(body.to_string()))
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let cookies: Vec<_> = response
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok()?.split(';').next())
        .map(str::to_string)
        .collect();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        cookies.join("; "),
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

/// Create an account through `path` and return its cookies and CSRF token.
async fn sign_up(app: &Router, path: &str, username: &str) -> (String, String) {
    let request = Request::builder()
        .uri("/api/v1/auth/csrf")
        .body(Body::empty())
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    let cookie = response.headers()[header::SET_COOKIE]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let token: Value = serde_json::from_slice(&bytes).unwrap();
    let (status, cookies, body) = post(
        app,
        path,
        &cookie,
        token["csrf_token"].as_str().unwrap(),
        json!({ "username": username, "password": PASSWORD }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    (cookies, body["csrf_token"].as_str().unwrap().to_string())
}

async fn eventually(what: &str, mut check: impl AsyncFnMut() -> bool) {
    for _ in 0..400 {
        if check().await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("never happened: {what}");
}

#[tokio::test]
async fn chosen_events_travel_between_two_nodes() {
    let pair = Pair::new();
    let (a, b) = (state(pair.config(0)), state(pair.config(1)));
    links::start(&a).await.unwrap();
    links::start(&b).await.unwrap();
    let (app_a, app_b) = (build_router(a.clone()), build_router(b.clone()));
    let (cookie_a, csrf) = sign_up(&app_a, "/api/v1/auth/setup", "captain").await;
    let (cookie_b, _) = sign_up(&app_b, "/api/v1/auth/setup", "captain").await;

    eventually("the nodes find each other", async || {
        let (status, links) = get(&app_a, "/api/v1/links", &cookie_a).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(links["device"]["name"], "node-0");
        links["peers"][0]["links"][0]["up"] == true
    })
    .await;
    let (_, links) = get(&app_a, "/api/v1/links", &cookie_a).await;
    let peer = &links["peers"][0];
    assert_eq!(links["peers"].as_array().unwrap().len(), 1);
    assert_eq!(
        (&peer["name"], &peer["role"]),
        (&json!("node-1"), &json!("node"))
    );
    assert_eq!(
        (&peer["connected"], &peer["via_relay"]),
        (&json!(true), &json!(false))
    );
    assert_eq!(peer["links"][0]["link"], "wifi");
    assert!(peer["links"][0]["round_trip_ms"].as_f64().unwrap() >= 0.0);
    assert_eq!(peer["links"][0]["loss"], 0.0);
    assert!(peer["last_heard_ms"].as_f64().unwrap() >= 0.0);

    let publish = async |key_expr: &str, payload: Value| {
        let body = json!({ "key_expr": key_expr, "payload": payload });
        let (status, _, _) = post(&app_a, "/api/v1/mesh/publish", &cookie_a, &csrf, body).await;
        assert_eq!(status, StatusCode::CREATED);
    };
    publish("other/topic", json!("stays here")).await;
    publish("fleet/large", json!("x".repeat(5_000))).await;
    publish("fleet/r1/battery", json!({ "percent": 81 })).await;

    eventually("the event arrives", async || {
        let (_, found) = get(&app_b, "/api/v1/mesh/events?key_expr=fleet/**", &cookie_b).await;
        !found["events"].as_array().unwrap().is_empty()
    })
    .await;
    eventually("the counts are up to date", async || {
        let (_, links) = get(&app_a, "/api/v1/links", &cookie_a).await;
        links["events"]["delivered"] == 1 && links["events"]["too_large"] == 1
    })
    .await;
    let (_, all) = get(&app_b, "/api/v1/mesh/events?key_expr=**", &cookie_b).await;
    let carried: Vec<_> = all["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["event_type"] == "link")
        .collect();
    assert_eq!(carried.len(), 1);
    assert_eq!(carried[0]["key_expr"], "fleet/r1/battery");
    assert_eq!(
        carried[0]["payload"],
        json!({
            "from": "node-0",
            "run": carried[0]["payload"]["run"],
            "number": carried[0]["payload"]["number"],
            "payload": { "percent": 81 },
        })
    );

    // It does not come back to where it started.
    tokio::time::sleep(Duration::from_millis(500)).await;
    let (_, links) = get(&app_a, "/api/v1/links", &cookie_a).await;
    assert_eq!(links["events"]["received"], 0);

    // Deleting a certificate removes the device within seconds.
    std::fs::remove_file(pair.folder.at("certificates/1.json")).unwrap();
    eventually("the device is removed", async || {
        let (_, links) = get(&app_a, "/api/v1/links", &cookie_a).await;
        links["peers"].as_array().unwrap().is_empty()
    })
    .await;
    a.begin_shutdown();
    b.begin_shutdown();
}

#[tokio::test]
async fn events_are_checked_on_arrival() {
    let pair = Pair::new();
    let mut other = pair.config(1);
    // The other node carries more than this one accepts.
    other.links.key_exprs = vec!["**".into()];
    let (a, b) = (state(pair.config(0)), state(other));
    links::start(&a).await.unwrap();
    links::start(&b).await.unwrap();
    let app = build_router(a.clone());
    let (cookie, _) = sign_up(&app, "/api/v1/auth/setup", "captain").await;
    let publish = |workspace: &str, key_expr: &str, kind: &str| {
        let conn = b.db.lock().unwrap();
        b.emit_workspace_event(&conn, workspace, key_expr, kind, json!(1))
            .unwrap();
    };
    publish(DEFAULT_WORKSPACE, "secret/plan", "mesh");
    publish("ws_someone_else", "fleet/private", "mesh");
    publish(DEFAULT_WORKSPACE, "fleet/internal", "link");
    publish(DEFAULT_WORKSPACE, "fleet/ok", "mesh");
    eventually("one is taken and one refused", async || {
        let (_, links) = get(&app, "/api/v1/links", &cookie).await;
        links["events"]["received"] == 1 && links["events"]["refused"] == 1
    })
    .await;
    let (_, found) = get(&app, "/api/v1/mesh/events", &cookie).await;
    let from_links: Vec<_> = found["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["event_type"] == "link")
        .map(|e| e["key_expr"].clone())
        .collect();
    assert_eq!(from_links, [json!("fleet/ok")]);
}

/// The node's own view of its links, as the route returns it.
fn links_of(state: &SharedState) -> Value {
    state.links.get().unwrap().status(&state.config.links)
}

#[tokio::test]
async fn deleting_a_certificate_removes_the_device_even_after_a_refused_change() {
    // Both an earlier expiry and a name in use are refused.
    for (name, seconds) in [("node-1", 1800), ("node-0", 7200)] {
        let pair = Pair::new();
        let a = state(pair.config(0));
        links::start(&a).await.unwrap();
        assert_eq!(links_of(&a)["peers"][0]["name"], "node-1");
        pair.issue(1, name, seconds);
        // Longer than the folder is left alone between two looks.
        tokio::time::sleep(Duration::from_secs(6)).await;
        assert_eq!(links_of(&a)["peers"][0]["name"], "node-1");
        std::fs::remove_file(pair.folder.at("certificates/1.json")).unwrap();
        eventually("the device is removed", async || {
            links_of(&a)["peers"].as_array().unwrap().is_empty()
        })
        .await;
    }
}

#[tokio::test]
async fn a_burst_of_events_arrives_and_only_chosen_ones_are_counted() {
    let pair = Pair::new();
    let (a, b) = (state(pair.config(0)), state(pair.config(1)));
    links::start(&a).await.unwrap();
    links::start(&b).await.unwrap();
    eventually("the nodes find each other", async || {
        links_of(&a)["peers"][0]["links"][0]["up"] == true
    })
    .await;
    {
        let conn = a.db.lock().unwrap();
        for n in 0..200 {
            let workspace = if n % 2 == 0 {
                DEFAULT_WORKSPACE
            } else {
                "ws_x"
            };
            a.emit_workspace_event(&conn, workspace, "fleet/n", "mesh", json!(n));
        }
    }
    eventually("all chosen events arrive", async || {
        links_of(&a)["events"]["delivered"] == 100 && links_of(&b)["events"]["received"] == 100
    })
    .await;
    assert_eq!(links_of(&a)["events"]["undelivered"], 0);
}

#[tokio::test]
async fn the_status_route_needs_a_member_of_the_default_workspace() {
    let mut config = AppConfig::default();
    config.security.allow_public_registration = true;
    let state = state(config);
    links::start(&state).await.unwrap();
    let app = build_router(state);
    let (status, _) = get(&app, "/api/v1/links", "").await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (cookie, _) = sign_up(&app, "/api/v1/auth/setup", "captain").await;
    let (status, links) = get(&app, "/api/v1/links", &cookie).await;
    assert_eq!(
        (status, links),
        (StatusCode::OK, json!({ "enabled": false }))
    );
    let (cookie, _) = sign_up(&app, "/api/v1/auth/register", "visitor").await;
    let (status, _) = get(&app, "/api/v1/links", &cookie).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn mistakes_in_the_files_stop_the_start() {
    let pair = Pair::new();
    let fails = async |change: &dyn Fn(&mut AppConfig)| {
        let mut config = pair.config(0);
        change(&mut config);
        format!("{:#}", links::start(&state(config)).await.unwrap_err())
    };
    let missing = pair.folder.at("missing");
    let error = fails(&|c| c.links.device_key_file = Some(missing.clone())).await;
    assert!(error.contains("cannot read"), "{error}");
    let error = fails(&|c| c.links.device_key_file = Some(pair.folder.at("fleet.json"))).await;
    assert!(error.contains("does not hold a device key"), "{error}");
    let error = fails(&|c| c.links.fleet_public_file = Some(pair.folder.at("0.key"))).await;
    assert!(error.contains("cannot use"), "{error}");
    let error = fails(&|c| c.links.certificates_dir = Some(missing.clone())).await;
    assert!(error.contains("cannot read"), "{error}");
    let taken = UdpSocket::bind("127.0.0.1:0").unwrap();
    let address = taken.local_addr().unwrap().to_string();
    let error = fails(&|c| c.links.udp[0].bind = address.clone()).await;
    assert!(error.contains("cannot open link 'wifi'"), "{error}");
}

fn cli(args: &[&str]) -> (bool, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_octopai-cli"))
        .args(args)
        .output()
        .unwrap();
    let text = [out.stdout, out.stderr].concat();
    (out.status.success(), String::from_utf8_lossy(&text).into())
}

#[test]
fn the_command_line_makes_usable_keys_and_certificates() {
    let folder = Folder::new();
    let path = |name: &str| folder.at(name).display().to_string();
    let (fleet, public, device, cert) = (
        path("fleet.key"),
        path("fleet.json"),
        path("d.key"),
        path("c.json"),
    );
    let make_fleet = ["links", "fleet-key", "--out", &fleet, "--public", &public];
    let (ok, text) = cli(&make_fleet);
    assert!(ok, "{text}");
    let before = std::fs::read(&fleet).unwrap();
    assert!(!cli(&make_fleet).0, "a key is never replaced");
    assert_eq!(std::fs::read(&fleet).unwrap(), before);

    let (ok, text) = cli(&["links", "device-key", "--out", &device]);
    assert!(ok, "{text}");
    let key = links::read_device_key(Path::new(&device)).unwrap();
    assert!(text.contains(&key.public().to_string()) && text.contains(&key.id().to_string()));
    let secret = std::fs::read_to_string(&device).unwrap();
    assert!(!text.contains(&secret), "the private key is not shown");
    #[cfg(unix)]
    for file in [&fleet, &device] {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(file).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    let public_key = key.public().to_string();
    let issue = |name: &str, role: &str, device: &str| {
        cli(&[
            "links",
            "issue",
            "--fleet-key",
            &fleet,
            "--name",
            name,
            "--role",
            role,
            "--device",
            device,
            "--days",
            "30",
            "--out",
            &cert,
        ])
    };
    assert!(!issue("two words", "node", &public_key).0);
    assert!(!issue("n1", "pilot", &public_key).0);
    assert!(!issue("n1", "node", "abc").0);
    let (ok, text) = issue("n1", "node", &public_key);
    assert!(ok, "{text}");
    let issued: octopai_link::Certificate =
        serde_json::from_str(&std::fs::read_to_string(&cert).unwrap()).unwrap();
    let fleet: octopai_link::FleetPublic =
        serde_json::from_str(&std::fs::read_to_string(&public).unwrap()).unwrap();
    issued.verify(&fleet, system_time() + 29 * 86_400).unwrap();
    assert!(issued.verify(&fleet, system_time() + 31 * 86_400).is_err());
}

#[test]
fn making_keys_and_certificates_never_overwrites_a_private_key() {
    let folder = Folder::new();
    let path = |name: &str| folder.at(name).display().to_string();
    let (key, public, device) = (path("fleet.key"), path("fleet.json"), path("d.key"));

    let (ok, text) = cli(&["links", "fleet-key", "--out", &key, "--public", &key]);
    assert!(!ok, "one file for both keys is refused: {text}");
    assert!(!Path::new(&key).exists(), "nothing is left behind");

    // An existing public key is kept, and no private key without a public half appears.
    std::fs::write(&public, "in use").unwrap();
    assert!(!cli(&["links", "fleet-key", "--out", &key, "--public", &public]).0);
    assert_eq!(std::fs::read_to_string(&public).unwrap(), "in use");
    assert!(!Path::new(&key).exists());
    std::fs::remove_file(&public).unwrap();

    let (ok, text) = cli(&["links", "fleet-key", "--out", &key, "--public", &public]);
    assert!(ok, "{text}");
    let before = std::fs::read(&key).unwrap();
    assert!(cli(&["links", "device-key", "--out", &device]).0);
    let id = links::read_device_key(Path::new(&device)).unwrap();
    let public_key = id.public().to_string();
    let (ok, text) = cli(&[
        "links",
        "issue",
        "--fleet-key",
        &key,
        "--name",
        "n1",
        "--role",
        "node",
        "--device",
        &public_key,
        "--out",
        &key,
    ]);
    assert!(
        !ok && text.contains("--out is the fleet key file"),
        "{text}"
    );
    assert_eq!(std::fs::read(&key).unwrap(), before);

    // Any other file that is not a certificate is kept too, such as the device's private key.
    let issue = |out: &str| {
        cli(&[
            "links",
            "issue",
            "--fleet-key",
            &key,
            "--name",
            "n1",
            "--role",
            "node",
            "--device",
            &public_key,
            "--out",
            out,
        ])
    };
    for file in [&device, &public] {
        let before = std::fs::read(file).unwrap();
        let (ok, text) = issue(file);
        assert!(!ok && text.contains("is not a certificate"), "{text}");
        assert_eq!(std::fs::read(file).unwrap(), before);
    }
    // Renewing a certificate in place still works.
    let cert = path("c.json");
    assert!(issue(&cert).0);
    let first = std::fs::read(&cert).unwrap();
    std::thread::sleep(Duration::from_millis(1100));
    let (ok, text) = issue(&cert);
    assert!(ok, "{text}");
    assert_ne!(std::fs::read(&cert).unwrap(), first);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_node_without_its_own_certificate_keeps_its_links_off_until_it_gets_one() {
    let pair = Pair::new();
    let own = pair.folder.at("certificates/0.json");
    // As after deleting the file and restarting. Node 1 has its own copy of both certificates.
    let kept = pair.folder.at("kept");
    std::fs::create_dir_all(&kept).unwrap();
    for i in 0..2 {
        let name = format!("{i}.json");
        std::fs::copy(
            pair.folder.at(&format!("certificates/{name}")),
            kept.join(&name),
        )
        .unwrap();
    }
    std::fs::remove_file(&own).unwrap();
    let a = state(pair.config(0));
    let mut config = pair.config(1);
    config.links.certificates_dir = Some(kept.clone());
    let b = state(config);
    links::start(&a).await.unwrap();
    links::start(&b).await.unwrap();
    let connected = |s: &SharedState| links_of(s)["peers"][0]["connected"] == json!(true);
    tokio::time::sleep(Duration::from_secs(4)).await;
    assert!(!connected(&a) && !connected(&b), "the links stay off");

    std::fs::copy(kept.join("0.json"), &own).unwrap();
    eventually("the links to come up", async || {
        connected(&a) && connected(&b)
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn another_device_with_the_same_name_does_not_replace_the_nodes_own_certificate() {
    let pair = Pair::new();
    let folder = |name: &str| {
        let path = pair.folder.at(name);
        std::fs::create_dir_all(&path).unwrap();
        path
    };
    let (mine, theirs) = (folder("mine"), folder("theirs"));
    for (from, to) in [("1", &mine), ("0", &theirs), ("1", &theirs)] {
        let name = format!("{from}.json");
        std::fs::copy(
            pair.folder.at(&format!("certificates/{name}")),
            to.join(&name),
        )
        .unwrap();
    }
    // The hardware that node 0 replaced had the same name, and its file was left behind.
    let old = DeviceKey::generate();
    let left = pair
        .fleet
        .issue("node-0", Role::Node, old.public(), system_time() + 3600);
    let left_file = mine.join("0-old.json");
    std::fs::write(&left_file, serde_json::to_string(&left).unwrap()).unwrap();
    let start = async |i: usize, dir: &Path| {
        let mut config = pair.config(i);
        config.links.certificates_dir = Some(dir.to_path_buf());
        let s = state(config);
        links::start(&s).await.unwrap();
        s
    };
    let a = start(0, &mine).await;
    let b = start(1, &theirs).await;
    let connected = |s: &SharedState| {
        links_of(s)["peers"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["connected"] == json!(true))
    };

    // Its own certificate arrives while the name is taken. It is not enrolled, so nothing may run.
    let own = mine.join("0.json");
    std::fs::copy(theirs.join("0.json"), &own).unwrap();
    tokio::time::sleep(Duration::from_secs(9)).await;
    assert_eq!(links_of(&a)["device"]["name"], json!(null));
    assert!(!connected(&a) && !connected(&b), "links without enrolment");

    std::fs::remove_file(&left_file).unwrap();
    eventually("the links to come up", async || {
        connected(&a) && connected(&b)
    })
    .await;
    std::fs::remove_file(&own).unwrap();
    eventually("the links to stop", async || !connected(&a)).await;
}

#[tokio::test]
async fn at_startup_the_nodes_own_certificate_has_the_first_claim_to_its_name() {
    for _ in 0..8 {
        let pair = Pair::new();
        let old = DeviceKey::generate();
        let left = pair
            .fleet
            .issue("node-0", Role::Node, old.public(), system_time() + 3600);
        std::fs::write(
            pair.folder.at("certificates/0-old.json"),
            serde_json::to_string(&left).unwrap(),
        )
        .unwrap();
        let a = state(pair.config(0));
        links::start(&a).await.unwrap();
        assert_eq!(links_of(&a)["device"]["name"], "node-0");
    }
}

/// A folder that cannot be written to stands in for a full disk. Root ignores the mode, so then
/// there is nothing to see.
#[cfg(unix)]
#[test]
fn a_failed_renewal_keeps_the_old_certificate() {
    use std::os::unix::fs::PermissionsExt;
    let folder = Folder::new();
    let path = |name: &str| folder.at(name).display().to_string();
    let (key, public) = (path("fleet.key"), path("fleet.json"));
    assert!(cli(&["links", "fleet-key", "--out", &key, "--public", &public]).0);
    let device = DeviceKey::generate().public().to_string();
    let cert = path("certificates/n1.json");
    let issue = |days: &str| {
        cli(&[
            "links",
            "issue",
            "--fleet-key",
            &key,
            "--name",
            "n1",
            "--role",
            "node",
            "--device",
            &device,
            "--days",
            days,
            "--out",
            &cert,
        ])
    };
    assert!(issue("10").0);
    let before = std::fs::read(&cert).unwrap();
    let (ok, text) = issue("20");
    assert!(ok, "{text}");
    let renewed = std::fs::read(&cert).unwrap();
    assert_ne!(renewed, before);

    let dir = folder.at("certificates");
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o500)).unwrap();
    let refused = std::fs::write(dir.join("probe"), "").is_err();
    let ok = issue("30").0;
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    if refused {
        assert!(!ok);
        assert_eq!(std::fs::read(&cert).unwrap(), renewed);
    } else {
        std::fs::remove_file(dir.join("probe")).unwrap();
    }
    assert_eq!(
        std::fs::read_dir(&dir).unwrap().count(),
        1,
        "no temporary file"
    );
}
