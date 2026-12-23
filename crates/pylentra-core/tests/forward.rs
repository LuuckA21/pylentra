//! Local, remote and dynamic (SOCKS5) port forwarding over an in-process server.
mod support;

use std::io;
use std::sync::Arc;
use std::time::Duration;

use pylentra_core::known_hosts::KnownHosts;
use pylentra_core::model::{AuthMethod, Connection, ForwardRule};
use pylentra_core::secrets::{MemorySecretStore, SecretKind, SecretStore};
use pylentra_core::ssh::events::{ForwardState, SessionEvent, Stage};
use pylentra_core::ssh::{SessionId, SessionManager, SessionOptions};
use support::{CollectSink, ForwardQuirk, TestServer, TestServerConfig, spawn_tcp_echo};
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use uuid::Uuid;

const T: Duration = Duration::from_secs(5);
const PW: &str = "pw";

struct Env {
    _dir: TempDir,
    secrets: Arc<MemorySecretStore>,
    mgr: SessionManager,
    server: TestServer,
}

async fn env() -> Env {
    env_with(ForwardQuirk::None, SessionOptions::default()).await
}

async fn env_with(forward_quirk: ForwardQuirk, opts: SessionOptions) -> Env {
    let dir = TempDir::new().unwrap();
    let known_hosts = Arc::new(KnownHosts::new(dir.path().join("known_hosts"), None));
    let secrets = Arc::new(MemorySecretStore::default());
    let mgr = SessionManager::new(secrets.clone(), known_hosts.clone(), opts);
    let server = TestServer::start(TestServerConfig {
        password: Some(PW.into()),
        forward_quirk,
        ..Default::default()
    })
    .await;
    known_hosts
        .learn("127.0.0.1", server.addr.port(), &server.host_key)
        .unwrap();
    Env {
        _dir: dir,
        secrets,
        mgr,
        server,
    }
}

fn conn(env: &Env, forwards: Vec<ForwardRule>) -> Connection {
    let id = Uuid::new_v4();
    env.secrets
        .set(id, SecretKind::Password, &PW.to_string().into())
        .unwrap();
    Connection {
        id,
        name: "fwd".into(),
        group_id: None,
        host: "127.0.0.1".into(),
        port: env.server.addr.port(),
        username: "u".into(),
        auth: AuthMethod::Password { save: false },
        jump_via: None,
        forwards,
        color: None,
        icon: None,
        notes: None,
    }
}

fn is_ready(e: &SessionEvent) -> bool {
    *e == SessionEvent::Status {
        stage: Stage::Ready,
    }
}

async fn open_ready(env: &Env, forwards: Vec<ForwardRule>) -> (SessionId, Arc<CollectSink>) {
    let sink = Arc::new(CollectSink::default());
    let id = env
        .mgr
        .open(vec![conn(env, forwards)], 80, 24, sink.clone());
    sink.wait_event(is_ready, T).await;
    (id, sink)
}

#[tokio::test]
async fn an_unknown_rule_fails_to_start() {
    let env = env().await;
    let (id, sink) = open_ready(&env, vec![]).await;
    let err = env
        .mgr
        .forward_start(id, ForwardRule::Unknown)
        .await
        .unwrap_err();
    assert_eq!(err.code(), "config.needs_newer");
    sink.wait_event(
        |e| {
            matches!(e, SessionEvent::Forward { state: ForwardState::Failed { error }, .. }
                if error.code == "config.needs_newer")
        },
        T,
    )
    .await;
    env.mgr.close(id).await.unwrap();
}

/// Stored rules must name a port: a free one, as of now.
fn free_port() -> u16 {
    std::net::TcpListener::bind(("127.0.0.1", 0))
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn local(bind_port: u16, dest: u16, auto_start: bool) -> ForwardRule {
    ForwardRule::Local {
        bind_host: "127.0.0.1".into(),
        bind_port,
        dest_host: "127.0.0.1".into(),
        dest_port: dest,
        auto_start,
    }
}

fn remote(bind_port: u16, dest: u16) -> ForwardRule {
    ForwardRule::Remote {
        bind_port,
        dest_host: "127.0.0.1".into(),
        dest_port: dest,
        auto_start: false,
    }
}

fn dynamic(bind_port: u16, auto_start: bool) -> ForwardRule {
    ForwardRule::Dynamic {
        bind_host: "127.0.0.1".into(),
        bind_port,
        auto_start,
    }
}

/// SOCKS5 CONNECT by domain name (ATYP 0x03); returns the reply code and the open stream.
async fn socks_connect(port: u16, host: &str, dest_port: u16) -> io::Result<(u8, TcpStream)> {
    let mut tcp = TcpStream::connect(("127.0.0.1", port)).await?;
    tcp.write_all(&[5, 1, 0]).await?;
    let mut method = [0u8; 2];
    tcp.read_exact(&mut method).await?;
    assert_eq!(method, [5, 0]);
    let mut req = vec![5, 1, 0, 3, host.len() as u8];
    req.extend_from_slice(host.as_bytes());
    req.extend_from_slice(&dest_port.to_be_bytes());
    tcp.write_all(&req).await?;
    let mut reply = [0u8; 10];
    tokio::time::timeout(T, tcp.read_exact(&mut reply))
        .await
        .map_err(|_| io::ErrorKind::TimedOut)??;
    Ok((reply[1], tcp))
}

async fn echo_through(tcp: &mut TcpStream) {
    tcp.write_all(b"ping").await.unwrap();
    let mut buf = [0u8; 4];
    tokio::time::timeout(T, tcp.read_exact(&mut buf))
        .await
        .expect("echo timed out")
        .unwrap();
    assert_eq!(&buf, b"ping");
}

async fn state_of(sink: &CollectSink, id: u32, want: fn(&ForwardState) -> bool) -> ForwardState {
    let ev = sink
        .wait_event(
            |e| matches!(e, SessionEvent::Forward { forward_id, state, .. } if *forward_id == id && want(state)),
            T,
        )
        .await;
    let SessionEvent::Forward { state, .. } = ev else {
        unreachable!()
    };
    state
}

async fn bound_port(sink: &CollectSink, id: u32) -> u16 {
    match state_of(sink, id, |s| matches!(s, ForwardState::Active { .. })).await {
        ForwardState::Active { bound_port } => bound_port,
        _ => unreachable!(),
    }
}

async fn ping(port: u16) {
    let mut tcp = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    tcp.write_all(b"ping").await.unwrap();
    let mut buf = [0u8; 4];
    tokio::time::timeout(T, tcp.read_exact(&mut buf))
        .await
        .expect("echo timed out")
        .unwrap();
    assert_eq!(&buf, b"ping");
}

/// Connecting must fail, retrying briefly: a remote listener closes asynchronously.
async fn assert_refused(port: u16) {
    let deadline = tokio::time::Instant::now() + T;
    while TcpStream::connect(("127.0.0.1", port)).await.is_ok() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "port {port} still listening"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test]
async fn local_forward_relays_to_destination() {
    let env = env().await;
    let echo = spawn_tcp_echo().await;
    let (id, sink) = open_ready(&env, vec![]).await;

    let fid = env
        .mgr
        .forward_start(id, local(0, echo.port(), false))
        .await
        .unwrap();
    let port = bound_port(&sink, fid).await;
    ping(port).await;
    env.mgr.close(id).await.unwrap();
}

#[tokio::test]
async fn local_forward_port_in_use_keeps_session() {
    let env = env().await;
    let echo = spawn_tcp_echo().await;
    let (id, sink) = open_ready(&env, vec![]).await;
    let taken = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    let taken_port = taken.local_addr().unwrap().port();

    let err = env
        .mgr
        .forward_start(id, local(taken_port, echo.port(), false))
        .await
        .unwrap_err();
    assert_eq!(err.code(), "forward.port_in_use");
    let failed = sink
        .wait_event(
            |e| {
                matches!(e, SessionEvent::Forward { state: ForwardState::Failed { error }, .. }
                    if error.code == "forward.port_in_use")
            },
            T,
        )
        .await;
    assert!(matches!(failed, SessionEvent::Forward { .. }));

    // The session still echoes, and a later forward still works.
    env.mgr.write(id, b"hi".to_vec()).await.unwrap();
    sink.wait_data_len(2, T).await;
    let fid = env
        .mgr
        .forward_start(id, local(0, echo.port(), false))
        .await
        .unwrap();
    ping(bound_port(&sink, fid).await).await;
    env.mgr.close(id).await.unwrap();
}

#[tokio::test]
async fn remote_forward_relays_to_local_destination() {
    let env = env().await;
    let echo = spawn_tcp_echo().await;
    let (id, sink) = open_ready(&env, vec![]).await;

    let fid = env
        .mgr
        .forward_start(id, remote(0, echo.port()))
        .await
        .unwrap();
    let port = bound_port(&sink, fid).await;
    ping(port).await;
    // A second connection works too: the route outlives one use.
    ping(port).await;
    env.mgr.close(id).await.unwrap();
}

#[tokio::test]
async fn remote_forward_refused_destination_keeps_listener() {
    let env = env().await;
    let echo = spawn_tcp_echo().await;
    let dead = {
        let l = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap();
        l.local_addr().unwrap().port()
    };
    let (id, sink) = open_ready(&env, vec![]).await;

    let bad = env.mgr.forward_start(id, remote(0, dead)).await.unwrap();
    let bad_port = bound_port(&sink, bad).await;
    // The destination refuses: the connection is dropped, the forward lives on.
    let mut tcp = TcpStream::connect(("127.0.0.1", bad_port)).await.unwrap();
    let mut buf = [0u8; 1];
    let n = tokio::time::timeout(T, tcp.read(&mut buf)).await.unwrap();
    assert!(matches!(n, Ok(0) | Err(_)));
    let good = env
        .mgr
        .forward_start(id, remote(0, echo.port()))
        .await
        .unwrap();
    ping(bound_port(&sink, good).await).await;
    env.mgr.close(id).await.unwrap();
}

#[tokio::test]
async fn remote_forward_rejected_by_server() {
    let env = env().await;
    let echo = spawn_tcp_echo().await;
    let (id, sink) = open_ready(&env, vec![]).await;
    let first = env
        .mgr
        .forward_start(id, remote(0, echo.port()))
        .await
        .unwrap();
    let taken = bound_port(&sink, first).await;

    // The server cannot bind a port that is already taken.
    let err = env
        .mgr
        .forward_start(id, remote(taken, echo.port()))
        .await
        .unwrap_err();
    assert_eq!(err.code(), "forward.rejected");
    sink.wait_event(
        |e| {
            matches!(e, SessionEvent::Forward { state: ForwardState::Failed { error }, .. }
                if error.code == "forward.rejected")
        },
        T,
    )
    .await;
    // The rejection leaves the first forward's route intact.
    ping(taken).await;
    env.mgr.write(id, b"ok".to_vec()).await.unwrap();
    sink.wait_data_len(2, T).await;
    env.mgr.close(id).await.unwrap();
}

#[tokio::test]
async fn auto_start_forwards_active_before_ready() {
    let env = env().await;
    let echo = spawn_tcp_echo().await;
    let taken = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    let rules = vec![
        local(free_port(), echo.port(), true),
        // Not started: auto_start is off.
        local(0, echo.port(), false),
        // Fails, yet the session still reaches Ready.
        local(taken.local_addr().unwrap().port(), echo.port(), true),
    ];
    let (id, sink) = open_ready(&env, rules).await;

    let events = sink.events.lock().unwrap().clone();
    let ready = events.iter().position(is_ready).unwrap();
    let forwards: Vec<_> = events
        .iter()
        .enumerate()
        .filter_map(|(i, e)| match e {
            SessionEvent::Forward {
                forward_id, state, ..
            } => Some((i, *forward_id, state.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(forwards.len(), 2, "{forwards:?}");
    assert!(forwards.iter().all(|(i, ..)| *i < ready));
    assert_ne!(forwards[0].1, forwards[1].1);
    let ForwardState::Active { bound_port } = forwards[0].2 else {
        panic!("{forwards:?}")
    };
    assert!(
        matches!(&forwards[1].2, ForwardState::Failed { error } if error.code == "forward.port_in_use")
    );
    ping(bound_port).await;
    env.mgr.close(id).await.unwrap();
}

#[tokio::test]
async fn stop_forward_closes_listener() {
    let env = env().await;
    let echo = spawn_tcp_echo().await;
    let (id, sink) = open_ready(&env, vec![]).await;

    for rule in [local(0, echo.port(), false), remote(0, echo.port())] {
        let fid = env.mgr.forward_start(id, rule).await.unwrap();
        let port = bound_port(&sink, fid).await;
        ping(port).await;
        env.mgr.forward_stop(id, fid).await.unwrap();
        state_of(&sink, fid, |s| *s == ForwardState::Stopped).await;
        assert_refused(port).await;
        // Stopped twice is an unknown forward.
        let err = env.mgr.forward_stop(id, fid).await.unwrap_err();
        assert_eq!(err.code(), "not_found");
    }
    env.mgr.close(id).await.unwrap();
}

#[tokio::test]
async fn unknown_session_or_forward_is_not_found() {
    let env = env().await;
    let echo = spawn_tcp_echo().await;
    let err = env
        .mgr
        .forward_start(Uuid::new_v4(), local(0, echo.port(), false))
        .await
        .unwrap_err();
    assert_eq!(err.code(), "not_found");
    let err = env.mgr.forward_stop(Uuid::new_v4(), 1).await.unwrap_err();
    assert_eq!(err.code(), "not_found");
    let (id, _sink) = open_ready(&env, vec![]).await;
    let err = env.mgr.forward_stop(id, 99).await.unwrap_err();
    assert_eq!(err.code(), "not_found");
    env.mgr.close(id).await.unwrap();
}

#[tokio::test]
async fn session_close_stops_forwards() {
    let env = env().await;
    let echo = spawn_tcp_echo().await;
    let (id, sink) = open_ready(&env, vec![local(free_port(), echo.port(), true)]).await;
    let fid = env
        .mgr
        .forward_start(id, local(0, echo.port(), false))
        .await
        .unwrap();
    let manual = bound_port(&sink, fid).await;
    let auto = match sink.events.lock().unwrap().iter().find_map(|e| match e {
        SessionEvent::Forward {
            state: ForwardState::Active { bound_port },
            ..
        } if *bound_port != manual => Some(*bound_port),
        _ => None,
    }) {
        Some(p) => p,
        None => panic!("auto-started forward missing"),
    };
    // A live relayed connection must not keep the session (or its port) alive.
    let mut open = TcpStream::connect(("127.0.0.1", manual)).await.unwrap();
    open.write_all(b"x").await.unwrap();

    env.mgr.close(id).await.unwrap();
    assert!(TcpStream::connect(("127.0.0.1", manual)).await.is_err());
    assert!(TcpStream::connect(("127.0.0.1", auto)).await.is_err());
    // The final Closed is enough: no Stopped events.
    assert!(!sink.events.lock().unwrap().iter().any(|e| matches!(
        e,
        SessionEvent::Forward {
            state: ForwardState::Stopped,
            ..
        }
    )));
}

#[tokio::test]
async fn dynamic_forward_relays_to_destination() {
    let env = env().await;
    let echo = spawn_tcp_echo().await;
    let (id, sink) = open_ready(&env, vec![]).await;

    let fid = env.mgr.forward_start(id, dynamic(0, false)).await.unwrap();
    let port = bound_port(&sink, fid).await;
    let (code, mut tcp) = socks_connect(port, "127.0.0.1", echo.port()).await.unwrap();
    assert_eq!(code, 0x00);
    echo_through(&mut tcp).await;
    env.mgr.close(id).await.unwrap();
}

#[tokio::test]
async fn dynamic_forward_two_clients() {
    let env = env().await;
    let echo = spawn_tcp_echo().await;
    let (id, sink) = open_ready(&env, vec![]).await;

    let fid = env.mgr.forward_start(id, dynamic(0, false)).await.unwrap();
    let port = bound_port(&sink, fid).await;
    let (a, b) = tokio::join!(
        socks_connect(port, "127.0.0.1", echo.port()),
        socks_connect(port, "127.0.0.1", echo.port())
    );
    let ((ca, mut a), (cb, mut b)) = (a.unwrap(), b.unwrap());
    assert_eq!((ca, cb), (0x00, 0x00));
    echo_through(&mut a).await;
    echo_through(&mut b).await;
    env.mgr.close(id).await.unwrap();
}

#[tokio::test]
async fn dynamic_forward_unreachable_destination() {
    let env = env().await;
    let echo = spawn_tcp_echo().await;
    let dead = {
        let l = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap();
        l.local_addr().unwrap().port()
    };
    let (id, sink) = open_ready(&env, vec![]).await;

    let fid = env.mgr.forward_start(id, dynamic(0, false)).await.unwrap();
    let port = bound_port(&sink, fid).await;
    let (code, _) = socks_connect(port, "127.0.0.1", dead).await.unwrap();
    assert_eq!(code, 0x04);
    // The forward and the session live on.
    let (code, mut tcp) = socks_connect(port, "127.0.0.1", echo.port()).await.unwrap();
    assert_eq!(code, 0x00);
    echo_through(&mut tcp).await;
    env.mgr.write(id, b"ok".to_vec()).await.unwrap();
    sink.wait_data_len(2, T).await;
    env.mgr.close(id).await.unwrap();
}

#[tokio::test]
async fn dynamic_forward_port_in_use() {
    let env = env().await;
    let taken = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    let taken_port = taken.local_addr().unwrap().port();
    let (id, sink) = open_ready(&env, vec![]).await;

    let err = env
        .mgr
        .forward_start(id, dynamic(taken_port, false))
        .await
        .unwrap_err();
    assert_eq!(err.code(), "forward.port_in_use");
    sink.wait_event(
        |e| {
            matches!(e, SessionEvent::Forward { state: ForwardState::Failed { error }, .. }
                if error.code == "forward.port_in_use")
        },
        T,
    )
    .await;
    env.mgr.close(id).await.unwrap();
}

#[tokio::test]
async fn dynamic_forward_stop_frees_port() {
    let env = env().await;
    let (id, sink) = open_ready(&env, vec![]).await;

    let fid = env.mgr.forward_start(id, dynamic(0, false)).await.unwrap();
    let port = bound_port(&sink, fid).await;
    env.mgr.forward_stop(id, fid).await.unwrap();
    state_of(&sink, fid, |s| *s == ForwardState::Stopped).await;
    assert_refused(port).await;
    env.mgr.close(id).await.unwrap();
}

#[tokio::test]
async fn dynamic_auto_start() {
    let env = env().await;
    let echo = spawn_tcp_echo().await;
    let (id, sink) = open_ready(&env, vec![dynamic(free_port(), true), dynamic(0, false)]).await;

    let events = sink.events.lock().unwrap().clone();
    let ready = events.iter().position(is_ready).unwrap();
    let active: Vec<_> = events
        .iter()
        .enumerate()
        .filter_map(|(i, e)| match e {
            SessionEvent::Forward {
                state: ForwardState::Active { bound_port },
                ..
            } => Some((i, *bound_port)),
            _ => None,
        })
        .collect();
    assert_eq!(active.len(), 1, "{active:?}");
    assert!(active[0].0 < ready);
    let (code, mut tcp) = socks_connect(active[0].1, "127.0.0.1", echo.port())
        .await
        .unwrap();
    assert_eq!(code, 0x00);
    echo_through(&mut tcp).await;
    env.mgr.close(id).await.unwrap();
}

#[tokio::test]
async fn local_forward_caps_concurrent_relays() {
    let env = env().await;
    let echo = spawn_tcp_echo().await;
    let (id, sink) = open_ready(&env, vec![]).await;
    let fid = env
        .mgr
        .forward_start(id, local(0, echo.port(), false))
        .await
        .unwrap();
    let port = bound_port(&sink, fid).await;

    let mut held = Vec::new();
    for _ in 0..128 {
        let mut tcp = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        tcp.write_all(b"ping").await.unwrap();
        tcp.read_exact(&mut [0u8; 4]).await.unwrap();
        held.push(tcp);
    }
    // One past the cap is closed without a relay.
    let mut extra = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let n = tokio::time::timeout(T, extra.read(&mut [0u8; 1]))
        .await
        .unwrap();
    assert!(matches!(n, Ok(0) | Err(_)));
    // A slot freed by a closing relay is usable again.
    held.pop();
    tokio::time::sleep(Duration::from_millis(200)).await;
    ping(port).await;
    env.mgr.close(id).await.unwrap();
}

#[tokio::test]
async fn remote_forward_caps_server_opened_channels() {
    let env = env().await;
    let echo = spawn_tcp_echo().await;
    let (id, sink) = open_ready(&env, vec![]).await;
    let fid = env
        .mgr
        .forward_start(id, remote(0, echo.port()))
        .await
        .unwrap();
    let port = bound_port(&sink, fid).await;

    // Each connection to the server's port makes it open a forwarded-tcpip channel.
    let mut held = Vec::new();
    for _ in 0..128 {
        let mut tcp = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        tcp.write_all(b"ping").await.unwrap();
        tcp.read_exact(&mut [0u8; 4]).await.unwrap();
        held.push(tcp);
    }
    // The 129th channel is refused, so the server closes its connection.
    let mut extra = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let n = tokio::time::timeout(T, extra.read(&mut [0u8; 1]))
        .await
        .unwrap();
    assert!(matches!(n, Ok(0) | Err(_)));
    // A slot freed by a closing relay is usable again.
    held.pop();
    tokio::time::sleep(Duration::from_millis(200)).await;
    ping(port).await;
    env.mgr.close(id).await.unwrap();
}

#[tokio::test]
async fn remote_forward_never_replaces_an_occupied_route() {
    let env = env_with(ForwardQuirk::ReuseFirstPort, SessionOptions::default()).await;
    let echo = spawn_tcp_echo().await;
    let (id, sink) = open_ready(&env, vec![]).await;
    let first = env
        .mgr
        .forward_start(id, remote(0, echo.port()))
        .await
        .unwrap();
    let taken = bound_port(&sink, first).await;

    // The server answers the first forward's port for the second one.
    let err = env.mgr.forward_start(id, remote(0, 1)).await.unwrap_err();
    assert_eq!(err.code(), "forward.rejected");
    // The first route still reaches its own destination.
    ping(taken).await;
    env.mgr.close(id).await.unwrap();
}

#[tokio::test]
async fn stalled_forward_request_times_out_and_session_recovers() {
    let opts = SessionOptions {
        connect_timeout: Duration::from_millis(300),
        ..Default::default()
    };
    let env = env_with(ForwardQuirk::Stall(Duration::from_secs(2)), opts).await;
    let echo = spawn_tcp_echo().await;
    let (id, sink) = open_ready(&env, vec![]).await;

    let started = tokio::time::Instant::now();
    let err = env
        .mgr
        .forward_start(id, remote(0, echo.port()))
        .await
        .unwrap_err();
    assert_eq!(err.code(), "forward.timeout");
    assert!(started.elapsed() < Duration::from_millis(1500));
    // Input flows again once the stalled server wakes.
    env.mgr.write(id, b"ok".to_vec()).await.unwrap();
    sink.wait_data_len(2, T).await;
    env.mgr.close(id).await.unwrap();
}

#[tokio::test]
async fn auto_start_skips_rules_validation_refuses() {
    let env = env().await;
    let echo = spawn_tcp_echo().await;
    let bad = ForwardRule::Local {
        bind_host: "localhost".into(),
        bind_port: 1,
        dest_host: "127.0.0.1".into(),
        dest_port: echo.port(),
        auto_start: true,
    };
    let (id, sink) = open_ready(&env, vec![bad]).await;
    sink.wait_event(
        |e| {
            matches!(e, SessionEvent::Forward { state: ForwardState::Failed { error }, .. }
                if error.code == "config.invalid")
        },
        T,
    )
    .await;
    env.mgr.close(id).await.unwrap();
}
