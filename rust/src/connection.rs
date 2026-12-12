use std::cell::RefCell;
use std::rc::Rc;

pub trait Connection {
    fn set_send_package_impl(&mut self, handle: Box<dyn Fn(Vec<u8>) -> bool>);
    /// true means accepted by the transport, not acknowledged by the peer.
    fn send_package(&self, package: Vec<u8>) -> bool;
    fn set_recv_package_impl(&mut self, handle: Box<dyn Fn(Vec<u8>)>);
    fn on_recv_package(&self, package: Vec<u8>);

    #[doc(hidden)]
    fn send_package_handle(&self) -> Option<Rc<dyn Fn(Vec<u8>) -> bool>> {
        None
    }

    #[doc(hidden)]
    fn recv_package_handle(&self) -> Option<Rc<dyn Fn(Vec<u8>)>> {
        None
    }
}

pub(crate) fn send_package(connection: &RefCell<dyn Connection>, package: Vec<u8>) -> bool {
    let handle = connection.borrow().send_package_handle();
    match handle {
        Some(handle) => handle(package),
        None => connection.borrow().send_package(package),
    }
}

pub(crate) fn recv_package(connection: &RefCell<dyn Connection>, package: Vec<u8>) {
    let handle = connection.borrow().recv_package_handle();
    match handle {
        Some(handle) => handle(package),
        None => connection.borrow().on_recv_package(package),
    }
}

#[derive(Default)]
pub struct DefaultConnection {
    send_package_impl: Option<Rc<dyn Fn(Vec<u8>) -> bool>>,
    recv_package_impl: Option<Rc<dyn Fn(Vec<u8>)>>,
}

impl DefaultConnection {
    pub fn new() -> Rc<RefCell<Self>> {
        Rc::new(RefCell::from(DefaultConnection::default()))
    }
}

impl Connection for DefaultConnection {
    fn set_send_package_impl(&mut self, handle: Box<dyn Fn(Vec<u8>) -> bool>) {
        self.send_package_impl = Some(Rc::from(handle));
    }

    fn send_package(&self, package: Vec<u8>) -> bool {
        self.send_package_impl
            .as_ref()
            .is_some_and(|handle| handle(package))
    }

    fn set_recv_package_impl(&mut self, handle: Box<dyn Fn(Vec<u8>)>) {
        self.recv_package_impl = Some(Rc::from(handle));
    }

    fn on_recv_package(&self, package: Vec<u8>) {
        if let Some(handle) = self.recv_package_impl.as_ref() {
            handle(package);
        }
    }

    fn send_package_handle(&self) -> Option<Rc<dyn Fn(Vec<u8>) -> bool>> {
        self.send_package_impl.clone()
    }

    fn recv_package_handle(&self) -> Option<Rc<dyn Fn(Vec<u8>)>> {
        self.recv_package_impl.clone()
    }
}

pub struct LoopbackConnection;

impl LoopbackConnection {
    #[allow(clippy::new_ret_no_self)]
    pub fn new() -> (
        Rc<RefCell<DefaultConnection>>,
        Rc<RefCell<DefaultConnection>>,
    ) {
        let c1 = Rc::new(RefCell::new(DefaultConnection::default()));
        let c1_weak = Rc::downgrade(&c1);
        let c2 = Rc::new(RefCell::new(DefaultConnection::default()));
        let c2_weak = Rc::downgrade(&c2);

        c1.borrow_mut()
            .set_send_package_impl(Box::new(move |package: Vec<u8>| {
                if let Some(peer) = c2_weak.upgrade() {
                    recv_package(&*peer, package);
                    return true;
                }
                false
            }));
        c2.borrow_mut()
            .set_send_package_impl(Box::new(move |package: Vec<u8>| {
                if let Some(peer) = c1_weak.upgrade() {
                    recv_package(&*peer, package);
                    return true;
                }
                false
            }));
        (c1, c2)
    }
}
