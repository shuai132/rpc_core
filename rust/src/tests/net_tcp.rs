use std::rc::Rc;

use log::info;

use rpc_core::net::config_builder::TcpConfigBuilder;
use rpc_core::net::{tcp_client, tcp_server};

#[test]
fn net_tcp() {
    std::env::set_var("RUST_LOG", "trace");
    let _ = env_logger::try_init();
    let port = {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap().port()
    };
    let received = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let received_client = received.clone();

    let thread_server = std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();

        runtime.block_on(async {
            let local = tokio::task::LocalSet::new();
            local
                .run_until(async move {
                    let server = tcp_server::TcpServer::new(
                        port,
                        TcpConfigBuilder::new().auto_pack(true).build(),
                    );
                    server.on_session(move |session| {
                        info!("session: on_open");
                        let session = session.upgrade().unwrap();
                        let sw = Rc::downgrade(&session);
                        session.on_data(move |data| {
                            let msg = String::from_utf8_lossy(data.as_slice());
                            info!("session: on_data: {}", msg);
                            assert_eq!(msg, "hello");
                            sw.upgrade().unwrap().send_str("world");
                        });
                        session.on_close(|| {
                            info!("session: on_close");
                        });
                    });
                    info!("server: start...");
                    server.start();
                    tokio::time::sleep(tokio::time::Duration::from_millis(300)).await;
                })
                .await;
        });
    });

    let thread_client = std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();

        runtime.block_on(async {
            let local = tokio::task::LocalSet::new();
            local
                .run_until(async move {
                    let client =
                        tcp_client::TcpClient::new(TcpConfigBuilder::new().auto_pack(true).build());
                    let client_weak = client.downgrade();
                    client.on_open(move || {
                        info!("client: on_open");
                        client_weak.upgrade().unwrap().send_str("hello");
                    });
                    client.on_open_failed(|e| {
                        info!("client: on_open_failed: {:?}", e);
                    });
                    let received_cb = received_client.clone();
                    client.on_data(move |data| {
                        let msg = String::from_utf8_lossy(data.as_slice());
                        info!("client: on_data: {}", msg);
                        assert_eq!(msg, "world");
                        received_cb.store(true, std::sync::atomic::Ordering::SeqCst);
                    });
                    client.on_close(|| {
                        info!("client: on_close");
                    });
                    client.set_reconnect(20);
                    client.open("localhost", port);
                    info!("client: start...");
                    for _ in 0..50 {
                        if received_client.load(std::sync::atomic::Ordering::SeqCst) {
                            break;
                        }
                        tokio::time::sleep(tokio::time::Duration::from_millis(10)).await;
                    }
                    client.close();
                })
                .await;
        });
    });

    thread_client.join().expect("thread_client: panic");
    thread_server.join().expect("thread_server: panic");
    assert!(received.load(std::sync::atomic::Ordering::SeqCst));
}
