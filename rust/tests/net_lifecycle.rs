#![cfg(feature = "net")]

use rpc_core::net::{
    config::TcpConfig, config_builder::RpcConfigBuilder, rpc_client::RpcClient,
    rpc_server::RpcServer, tcp_client::TcpClient, tcp_server::TcpServer,
};
use std::rc::Rc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::timeout;

// Allow for real TCP delivery and scheduler delays on CI runners.
const HEARTBEAT_TIMEOUT_MS: u32 = 250;

fn run(future: impl std::future::Future<Output = ()>) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(tokio::task::LocalSet::new().run_until(async {
        timeout(Duration::from_secs(3), future).await.unwrap();
    }));
}

#[test]
fn dropping_connected_client_closes_socket() {
    run(async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let client = TcpClient::new(TcpConfig::new());
        let weak = client.downgrade();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        client.on_open(move || {
            tx.send(()).unwrap();
        });
        client.open("127.0.0.1", listener.local_addr().unwrap().port());
        let (mut peer, _) = listener.accept().await.unwrap();
        rx.recv().await.unwrap();
        drop(client);
        assert!(weak.upgrade().is_none());
        assert_eq!(peer.read(&mut [0]).await.unwrap(), 0);
    });
}

#[test]
fn dropping_client_cancels_connection_and_reconnect_tasks() {
    run(async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let client = TcpClient::new(TcpConfig::new());
        let weak = client.downgrade();
        client.open("127.0.0.1", port);
        drop(client);
        assert!(weak.upgrade().is_none());
        assert!(timeout(Duration::from_millis(30), listener.accept())
            .await
            .is_err());

        let client = TcpClient::new(TcpConfig::new());
        let weak = client.downgrade();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        client.on_close(move || {
            tx.send(()).unwrap();
        });
        client.set_reconnect(30);
        client.open("127.0.0.1", port);
        let (peer, _) = listener.accept().await.unwrap();
        drop(peer);
        rx.recv().await.unwrap();
        drop(client);
        assert!(weak.upgrade().is_none());
        assert!(timeout(Duration::from_millis(60), listener.accept())
            .await
            .is_err());
    });
}

async fn unused_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

#[test]
fn ipv6_enabled_servers_accept_ipv6_clients() {
    run(async {
        let probe = match TcpListener::bind("[::1]:0").await {
            Ok(probe) => probe,
            Err(error) => {
                eprintln!("IPv6 loopback is unavailable: {error}");
                return;
            }
        };
        let port = probe.local_addr().unwrap().port();
        drop(probe);
        let mut config = TcpConfig::new();
        config.enable_ipv6 = true;
        let server = TcpServer::new(port, config);
        server.start();
        tokio::task::yield_now().await;
        let peer = TcpStream::connect(("::1", port)).await.unwrap();
        drop(peer);
        server.stop();
        tokio::task::yield_now().await;

        let server = RpcServer::new(port, RpcConfigBuilder::new().enable_ipv6(true).build());
        server.on_session(|session| {
            session
                .upgrade()
                .unwrap()
                .rpc
                .borrow()
                .subscribe("echo", |value: String| value);
        });
        server.start();
        tokio::task::yield_now().await;
        let client = RpcClient::new(RpcConfigBuilder::new().build());
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        client.on_open(move |rpc| {
            tx.send(rpc).unwrap();
        });
        client.open("::1", port);
        let rpc = rx.recv().await.unwrap();
        let result = rpc.cmd("echo").msg("ipv6").future::<String>().await;
        assert_eq!(result.unwrap(), "ipv6");
        client.close();
        server.stop();
    });
}

#[test]
fn dropping_servers_stops_listening() {
    run(async {
        let port = unused_port().await;
        let server = TcpServer::new(port, TcpConfig::new());
        let weak = server.downgrade();
        server.start();
        tokio::task::yield_now().await;
        let peer = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        drop(peer);
        drop(server);
        assert!(weak.upgrade().is_none());
        tokio::task::yield_now().await;
        assert!(TcpStream::connect(("127.0.0.1", port)).await.is_err());

        let server = RpcServer::new(port, RpcConfigBuilder::new().build());
        server.start();
        tokio::task::yield_now().await;
        drop(server);
        tokio::task::yield_now().await;
        assert!(TcpStream::connect(("127.0.0.1", port)).await.is_err());
    });
}

#[test]
fn immediate_server_restart_releases_old_listener() {
    run(async {
        let port = unused_port().await;
        let server = TcpServer::new(port, TcpConfig::new());
        server.start();
        tokio::task::yield_now().await;
        server.stop();
        server.start();
        tokio::task::yield_now().await;
        let _peer = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        server.stop();
    });
}

async fn read_ping(peer: &mut TcpStream) -> Vec<u8> {
    let size = peer.read_u32_le().await.unwrap();
    let mut payload = vec![0; size as usize];
    peer.read_exact(&mut payload).await.unwrap();
    assert!(payload.len() >= 7);
    let cmd_len = u16::from_le_bytes([payload[4], payload[5]]) as usize;
    assert_eq!(payload[6 + cmd_len] & 0x0d, 0x0d);
    payload
}

async fn pong(peer: &mut TcpStream, mut payload: Vec<u8>) {
    let cmd_len = u16::from_le_bytes([payload[4], payload[5]]) as usize;
    payload[6 + cmd_len] = 2 | 16;
    // Small, split writes can wait for a delayed ACK when Nagle is enabled.
    peer.set_nodelay(true).unwrap();
    let frame = [(payload.len() as u32).to_le_bytes().as_slice(), &payload].concat();
    peer.write_all(&frame).await.unwrap();
}

async fn answer_pings_for(peer: &mut TcpStream, duration: Duration) {
    let start = Instant::now();
    while start.elapsed() < duration {
        let ping = read_ping(peer).await;
        pong(peer, ping).await;
    }
}

#[test]
fn client_heartbeat_accepts_pong_and_closes_on_timeout() {
    run(async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let client = RpcClient::new(
            RpcConfigBuilder::new()
                .ping_interval_ms(5)
                .pong_timeout_ms(HEARTBEAT_TIMEOUT_MS)
                .build(),
        );
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        client.on_open(move |rpc| {
            tx.send(rpc).unwrap();
        });
        client.open("127.0.0.1", listener.local_addr().unwrap().port());
        let (mut peer, _) = listener.accept().await.unwrap();
        let rpc = rx.recv().await.unwrap();
        for _ in 0..2 {
            let ping = read_ping(&mut peer).await;
            pong(&mut peer, ping).await;
        }
        let _ping = read_ping(&mut peer).await;
        assert_eq!(peer.read(&mut [0]).await.unwrap(), 0);
        tokio::task::yield_now().await;
        assert!(!rpc.is_ready());
        client.close();
    });
}

#[test]
fn server_heartbeat_and_client_drop_release_pending_ping() {
    run(async {
        let port = unused_port().await;
        let server = RpcServer::new(
            port,
            RpcConfigBuilder::new()
                .ping_interval_ms(5)
                .pong_timeout_ms(HEARTBEAT_TIMEOUT_MS)
                .build(),
        );
        server.start();
        tokio::task::yield_now().await;
        let mut peer = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        let ping = read_ping(&mut peer).await;
        pong(&mut peer, ping).await;
        let _ping = read_ping(&mut peer).await;
        assert_eq!(peer.read(&mut [0]).await.unwrap(), 0);
        server.stop();

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let client = RpcClient::new(
            RpcConfigBuilder::new()
                .ping_interval_ms(5)
                .pong_timeout_ms(10000)
                .build(),
        );
        let weak = Rc::downgrade(&client);
        client.open("127.0.0.1", listener.local_addr().unwrap().port());
        let (mut peer, _) = listener.accept().await.unwrap();
        let _ping = read_ping(&mut peer).await;
        drop(client);
        assert!(weak.upgrade().is_none());
        assert_eq!(peer.read(&mut [0]).await.unwrap(), 0);
    });
}

#[test]
fn old_heartbeat_cannot_close_reconnected_or_reset_session() {
    run(async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let rpc = rpc_core::rpc::Rpc::new(None);
        let client = RpcClient::new(
            RpcConfigBuilder::new()
                .rpc(Some(rpc.clone()))
                .ping_interval_ms(5)
                .pong_timeout_ms(HEARTBEAT_TIMEOUT_MS)
                .build(),
        );
        client.set_reconnect(1);
        client.open("127.0.0.1", listener.local_addr().unwrap().port());
        let (mut old_peer, _) = listener.accept().await.unwrap();
        let _old_ping = read_ping(&mut old_peer).await;
        drop(old_peer);
        let (mut peer, _) = listener.accept().await.unwrap();
        let timeout = Duration::from_millis(HEARTBEAT_TIMEOUT_MS.into());
        answer_pings_for(&mut peer, timeout).await;
        assert!(rpc.is_ready());
        let obsolete_ping = read_ping(&mut peer).await;
        rpc.reset_session();
        pong(&mut peer, obsolete_ping).await;
        let ping = read_ping(&mut peer).await;
        pong(&mut peer, ping).await;
        assert!(rpc.is_ready());
        client.close();
    });
}

#[test]
fn default_rpc_frame_limit_rejects_header_without_waiting_for_body() {
    run(async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let client = RpcClient::new(RpcConfigBuilder::new().build());
        let (tx, mut closed) = tokio::sync::mpsc::unbounded_channel();
        client.on_close(move || {
            tx.send(()).unwrap();
        });
        client.open("127.0.0.1", listener.local_addr().unwrap().port());
        let (mut peer, _) = listener.accept().await.unwrap();
        peer.write_all(&u32::MAX.to_le_bytes()).await.unwrap();
        closed.recv().await.unwrap();
        assert_eq!(peer.read(&mut [0]).await.unwrap(), 0);
        client.close();
    });
}

#[test]
fn completed_and_canceled_timers_do_not_block_local_set_shutdown() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let local = tokio::task::LocalSet::new();
        local
            .run_until(async {
                let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
                let client = RpcClient::new(RpcConfigBuilder::new().build());
                let (open_tx, mut opened) = tokio::sync::mpsc::unbounded_channel();
                client.on_open(move |rpc| {
                    open_tx.send(rpc).unwrap();
                });
                client.open("127.0.0.1", listener.local_addr().unwrap().port());
                let (_peer, _) = listener.accept().await.unwrap();
                let rpc = opened.recv().await.unwrap();
                let req = rpc.cmd("pending");
                req.timeout_ms(60_000).rsp(|_: String| {}).call().unwrap();
                req.cancel();
                client.stop();
                assert!(!rpc.is_ready());
                drop(client);
                drop(rpc);
            })
            .await;
        // All spawned timer tasks must be aborted so LocalSet finishes immediately.
        timeout(Duration::from_millis(500), local)
            .await
            .expect("dangling timer tasks blocked LocalSet shutdown");
    });
}

#[test]
fn shared_rpc_server_rejects_second_client_while_paused() {
    run(async {
        let port = unused_port().await;
        let shared_rpc = rpc_core::rpc::Rpc::new(None);
        let server = RpcServer::new(
            port,
            RpcConfigBuilder::new()
                .rpc(Some(shared_rpc.clone()))
                .build(),
        );
        let (session_tx, mut sessions) = tokio::sync::mpsc::unbounded_channel();
        server.on_session(move |session| {
            session_tx.send(session).unwrap();
        });
        server.start();
        tokio::task::yield_now().await;

        let mut first = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        let _first_session = sessions.recv().await.unwrap();
        assert!(shared_rpc.is_ready());

        // Pausing the logical session must not let another TCP peer attach to shared_rpc.
        shared_rpc.set_ready(false);
        let mut second = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        assert_eq!(second.read(&mut [0]).await.unwrap(), 0);
        assert!(sessions.try_recv().is_err());

        drop(first.shutdown().await);
        drop(first);
        server.stop();
    });
}

#[test]
fn server_callback_can_borrow_mut_session_rpc() {
    run(async {
        let port = unused_port().await;
        let server = RpcServer::new(
            port,
            RpcConfigBuilder::new()
                .socket_send_buffer_size(64 * 1024)
                .socket_recv_buffer_size(64 * 1024)
                .build(),
        );
        let (done_tx, mut done_rx) = tokio::sync::mpsc::unbounded_channel();
        server.on_session(move |session_weak| {
            let session = session_weak.upgrade().unwrap();
            let sw = session_weak.clone();
            let done_tx = done_tx.clone();
            session
                .rpc
                .borrow()
                .subscribe("echo", move |msg: String| -> String {
                    let s = sw.upgrade().unwrap();
                    let _guard = s.rpc.borrow_mut();
                    done_tx.send(()).unwrap();
                    msg
                });
        });
        server.start();
        tokio::task::yield_now().await;

        let client = RpcClient::new(
            RpcConfigBuilder::new()
                .socket_send_buffer_size(64 * 1024)
                .socket_recv_buffer_size(64 * 1024)
                .build(),
        );
        let (open_tx, mut opened) = tokio::sync::mpsc::unbounded_channel();
        client.on_open(move |rpc| {
            open_tx.send(rpc).unwrap();
        });
        client.set_reconnect(10);
        client.open("localhost", port);
        let rpc = opened.recv().await.unwrap();
        let reply = rpc.cmd("echo").msg("hi").future::<String>().await;
        assert_eq!(reply.unwrap(), "hi");
        done_rx.recv().await.unwrap();
        client.close();
        server.stop();
    });
}

#[test]
fn reconnect_close_in_expired_callback_suppresses_on_open() {
    run(async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let client = RpcClient::new(RpcConfigBuilder::new().build());
        client.set_reconnect(1);

        let opens = Rc::new(std::cell::Cell::new(0));
        let opens_cb = opens.clone();
        let (open_tx, mut opened) = tokio::sync::mpsc::unbounded_channel();
        client.on_open(move |rpc| {
            opens_cb.set(opens_cb.get() + 1);
            open_tx.send(rpc).unwrap();
        });
        client.open("127.0.0.1", port);
        let (peer1, _) = listener.accept().await.unwrap();
        let rpc1 = opened.recv().await.unwrap();
        assert_eq!(opens.get(), 1);

        let client_weak = Rc::downgrade(&client);
        rpc1.cmd("hold")
            .rsp(|_: String| {})
            .finally(move |status| {
                if status == rpc_core::request::FinallyType::RpcExpired {
                    if let Some(client) = client_weak.upgrade() {
                        client.close();
                    }
                }
            })
            .call()
            .unwrap();
        drop(rpc1);
        drop(peer1);

        let (mut peer2, _) = listener.accept().await.unwrap();
        assert_eq!(peer2.read(&mut [0]).await.unwrap(), 0);
        tokio::task::yield_now().await;
        assert_eq!(opens.get(), 1);
    });
}
