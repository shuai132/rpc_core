use std::cell::RefCell;
use std::net::SocketAddr;
use std::rc::{Rc, Weak};

use log::{debug, error};
use tokio::net::{TcpListener, TcpSocket};
use tokio::task::JoinHandle;

use crate::net::config::TcpConfig;
use crate::net::detail::tcp_channel::TcpChannel;

pub struct TcpServer {
    port: RefCell<u16>,
    config: Rc<RefCell<TcpConfig>>,
    on_session: RefCell<Option<Rc<dyn Fn(Weak<TcpChannel>)>>>,
    accept_task: RefCell<Option<JoinHandle<()>>>,
    this: RefCell<Weak<Self>>,
}

// public
impl TcpServer {
    pub fn new(port: u16, config: TcpConfig) -> Rc<Self> {
        Rc::new_cyclic(|this_weak| Self {
            port: port.into(),
            config: Rc::new(RefCell::new(config)),
            on_session: None.into(),
            accept_task: RefCell::new(None),
            this: this_weak.clone().into(),
        })
    }

    pub fn downgrade(&self) -> Weak<Self> {
        self.this.borrow().clone()
    }

    pub fn start(&self) {
        self.config.borrow_mut().init();
        let port = *self.port.borrow();
        let (enable_ipv6, send_buf, recv_buf) = {
            let config = self.config.borrow();
            (
                config.enable_ipv6,
                config.socket_send_buffer_size,
                config.socket_recv_buffer_size,
            )
        };
        let host = if enable_ipv6 { "::" } else { "0.0.0.0" };

        let this_weak = self.this.borrow().clone();

        let previous = self.accept_task.borrow_mut().take();
        if let Some(task) = &previous {
            task.abort();
        }
        let task = tokio::task::spawn_local(async move {
            if let Some(previous) = previous {
                let _ = previous.await;
            }
            debug!("listen: [{host}]:{port}");
            let listener = match Self::bind_listener(enable_ipv6, port, send_buf, recv_buf).await {
                Ok(listener) => listener,
                Err(err) => {
                    error!("Failed to listen on [{host}]:{port}: {err}");
                    return;
                }
            };
            loop {
                let result = listener.accept().await;
                let Some(this) = this_weak.upgrade() else {
                    break;
                };
                match result {
                    Ok((stream, addr)) => {
                        debug!("accept addr: {addr}");
                        let callback = this.on_session.borrow().clone();
                        if let Some(on_session) = callback {
                            let session = TcpChannel::new(this.config.clone());
                            session.do_open(stream);
                            on_session(Rc::downgrade(&session));
                        }
                    }
                    Err(err) => {
                        error!("Error accepting connection: {err}");
                        tokio::time::sleep(tokio::time::Duration::from_millis(50)).await;
                    }
                }
            }
        });
        *self.accept_task.borrow_mut() = Some(task);
    }

    async fn bind_listener(
        enable_ipv6: bool,
        port: u16,
        send_buf: u32,
        recv_buf: u32,
    ) -> std::io::Result<TcpListener> {
        if send_buf == 0 && recv_buf == 0 {
            let host = if enable_ipv6 { "::" } else { "0.0.0.0" };
            return TcpListener::bind((host, port)).await;
        }
        let (socket, addr) = if enable_ipv6 {
            (TcpSocket::new_v6()?, SocketAddr::from(([0u16; 8], port)))
        } else {
            (TcpSocket::new_v4()?, SocketAddr::from(([0u8; 4], port)))
        };
        #[cfg(unix)]
        socket.set_reuseaddr(true)?;
        if send_buf != 0 {
            socket.set_send_buffer_size(send_buf)?;
        }
        if recv_buf != 0 {
            socket.set_recv_buffer_size(recv_buf)?;
        }
        socket.bind(addr)?;
        socket.listen(1024)
    }

    pub fn stop(&self) {
        if let Some(task) = self.accept_task.borrow().as_ref() {
            task.abort();
        }
    }

    pub fn on_session<F>(&self, callback: F)
    where
        F: Fn(Weak<TcpChannel>) + 'static,
    {
        *self.on_session.borrow_mut() = Some(Rc::new(callback));
    }
}

impl Drop for TcpServer {
    fn drop(&mut self) {
        if let Some(task) = self.accept_task.get_mut().take() {
            task.abort();
        }
    }
}
