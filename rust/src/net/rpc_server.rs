use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use log::{debug, trace};

use crate::net::config::RpcConfig;
use crate::net::detail::heartbeat::Heartbeat;
use crate::net::detail::tcp_channel::TcpChannel;
use crate::net::tcp_server::TcpServer;
use crate::rpc::Rpc;

pub struct RpcSession {
    pub rpc: RefCell<Rc<Rpc>>,
    on_close: RefCell<Option<Box<dyn Fn()>>>,
    on_internal_close: RefCell<Option<Box<dyn FnOnce()>>>,
    channel: Weak<TcpChannel>,
    heartbeat: RefCell<Option<Heartbeat>>,
    closed: Cell<bool>,
}

impl RpcSession {
    pub fn new(rpc: Rc<Rpc>, channel: Weak<TcpChannel>) -> Rc<Self> {
        Rc::new(Self {
            rpc: rpc.into(),
            on_close: None.into(),
            on_internal_close: RefCell::new(None),
            channel,
            heartbeat: RefCell::new(None),
            closed: Cell::new(false),
        })
    }

    fn close(&self) {
        if self.closed.replace(true) {
            return;
        }
        let heartbeat = self.heartbeat.borrow_mut().take();
        drop(heartbeat);
        if let Some(cleanup) = self.on_internal_close.borrow_mut().take() {
            cleanup();
        }
        let rpc = self.rpc.borrow().clone();
        rpc.set_ready(false);
        let callback = self.on_close.borrow_mut().take();
        if let Some(callback) = callback {
            callback();
        }
    }

    pub fn on_close<F>(&self, callback: F)
    where
        F: Fn() + 'static,
    {
        *self.on_close.borrow_mut() = Some(Box::new(callback));
    }
}

impl Drop for RpcSession {
    fn drop(&mut self) {
        trace!("~RpcSession");
    }
}

pub struct RpcServer {
    config: Rc<RefCell<RpcConfig>>,
    server: Rc<TcpServer>,
    on_session: RefCell<Option<Rc<dyn Fn(Weak<RpcSession>)>>>,
    active_shared_session: RefCell<Option<Weak<RpcSession>>>,
    this: RefCell<Weak<Self>>,
}

impl RpcServer {
    pub fn new(port: u16, config: RpcConfig) -> Rc<Self> {
        Rc::new_cyclic(|this_weak| {
            let tcp_config = config.to_tcp_config();
            let config = Rc::new(RefCell::new(config));

            let r = Self {
                config,
                server: TcpServer::new(port, tcp_config),
                on_session: None.into(),
                active_shared_session: RefCell::new(None),
                this: this_weak.clone().into(),
            };

            let this_weak = this_weak.clone();
            r.server.on_session(move |session| {
                let Some(this) = this_weak.upgrade() else {
                    return;
                };
                let Some(tcp_channel) = session.upgrade() else {
                    return;
                };
                let (rpc, shared_rpc) = if let Some(rpc) = this.config.borrow().rpc.clone() {
                    let occupied = this
                        .active_shared_session
                        .borrow()
                        .as_ref()
                        .and_then(Weak::upgrade)
                        .is_some();
                    if occupied {
                        debug!("rpc already connected");
                        tcp_channel.close();
                        return;
                    }
                    (rpc, true)
                } else {
                    (Rpc::new(None), false)
                };

                let rpc_session = RpcSession::new(rpc.clone(), Rc::downgrade(&tcp_channel));
                let rs_weak = Rc::downgrade(&rpc_session);
                if shared_rpc {
                    *this.active_shared_session.borrow_mut() = Some(rs_weak.clone());
                    let server_weak = this_weak.clone();
                    let session_weak = rs_weak.clone();
                    *rpc_session.on_internal_close.borrow_mut() = Some(Box::new(move || {
                        if let Some(server) = server_weak.upgrade() {
                            let mut active = server.active_shared_session.borrow_mut();
                            if active
                                .as_ref()
                                .is_some_and(|current| current.ptr_eq(&session_weak))
                            {
                                *active = None;
                            }
                        }
                    }));
                }

                {
                    let rs_weak = rs_weak.clone();
                    rpc.get_connection()
                        .borrow_mut()
                        .set_send_package_impl(Box::new(move |package: Vec<u8>| {
                            if let Some(rs) = rs_weak.upgrade() {
                                if let Some(channel) = rs.channel.upgrade() {
                                    return channel.send(package);
                                }
                            }
                            false
                        }));
                }
                {
                    let rs_weak = rs_weak.clone();
                    tcp_channel.on_data(move |package| {
                        if let Some(rs) = rs_weak.upgrade() {
                            let connection = rs.rpc.borrow().get_connection();
                            crate::connection::recv_package(&*connection, package);
                        }
                    });
                }

                rpc.set_cancellable_timer(|ms: u32, handle: Box<dyn Fn()>| {
                    let task = tokio::task::spawn_local(async move {
                        tokio::time::sleep(tokio::time::Duration::from_millis(ms as u64)).await;
                        handle();
                    });
                    let abort = task.abort_handle();
                    Box::new(move || abort.abort())
                });
                {
                    // bind rpc_session lifecycle to tcp_session and end with on_close
                    let rs = rpc_session.clone();
                    // let tc_weak = Rc::downgrade(&tcp_channel);
                    tcp_channel.on_close(move || {
                        rs.close();
                        // *tc_weak.upgrade().unwrap().on_close.borrow_mut() = None;
                    });
                }
                rpc_session.rpc.borrow_mut().set_ready(true);
                let channel = Rc::downgrade(&tcp_channel);
                let config = this.config.borrow();
                *rpc_session.heartbeat.borrow_mut() = Heartbeat::start(
                    &rpc,
                    config.ping_interval_ms,
                    config.pong_timeout_ms,
                    move || {
                        if let Some(channel) = channel.upgrade() {
                            channel.close();
                        }
                    },
                );
                drop(config);

                let callback = this.on_session.borrow().clone();
                if let Some(on_session) = callback {
                    on_session(rs_weak);
                }
            });
            r
        })
    }

    pub fn downgrade(&self) -> Weak<Self> {
        self.this.borrow().clone()
    }

    pub fn start(&self) {
        self.server.start();
    }

    pub fn stop(&self) {
        self.server.stop();
    }

    pub fn on_session<F>(&self, callback: F)
    where
        F: Fn(Weak<RpcSession>) + 'static,
    {
        *self.on_session.borrow_mut() = Some(Rc::new(callback));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn session_close_notifies_user_once() {
        let rpc = Rpc::new(None);
        rpc.set_ready(true);
        let session = RpcSession::new(rpc.clone(), Weak::new());
        let count = Rc::new(RefCell::new(0));
        let count_copy = count.clone();
        session.on_close(move || *count_copy.borrow_mut() += 1);
        session.close();
        session.close();
        assert!(!rpc.is_ready());
        assert_eq!(*count.borrow(), 1);
    }
}
