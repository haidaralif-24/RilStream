//! RilStream receivers. UDP preserves packet boundaries; serial and mocks use delimiters.
pub use rst_proto as proto;
mod decoder;
pub use decoder::*;
use std::{
    io::{self, Read},
    net::{SocketAddr, UdpSocket},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

/// A UDP read returns a whole packet. A serial read can end in the middle of
/// a packet or contain several. `is_datagram` selects the matching decoder.
pub trait Transport: Send {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize>;
    fn is_datagram(&self) -> bool {
        false
    }
}
pub struct StreamTransport<R>(pub R);
impl<R: Read + Send> Transport for StreamTransport<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.0.read(buf)
    }
}
pub type MockTransport = StreamTransport<io::Cursor<Vec<u8>>>;

pub struct UdpTransport {
    data: UdpSocket,
    ctrl: UdpSocket,
    peer: Option<SocketAddr>,
    last: Instant,
}
impl UdpTransport {
    pub fn open() -> io::Result<Self> {
        let data = UdpSocket::bind("0.0.0.0:9000")?;
        let ctrl = UdpSocket::bind("0.0.0.0:9001")?;
        ctrl.set_nonblocking(true)?;
        // Wake periodically during quiet runs so discovery and keepalives
        // still get serviced by the same receiver thread.
        data.set_read_timeout(Some(Duration::from_millis(50)))?;
        Ok(Self {
            data,
            ctrl,
            peer: None,
            last: Instant::now(),
        })
    }
}
impl Transport for UdpTransport {
    fn is_datagram(&self) -> bool {
        true
    }
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let mut msg = [0; 16];
        match self.ctrl.recv_from(&mut msg) {
            Ok((n, peer)) if &msg[..n] == b"LINK?" => {
                self.peer = Some(peer);
                self.ctrl.send_to(b"LINK!", peer)?;
                self.last = Instant::now();
            }
            Err(e) if e.kind() != io::ErrorKind::WouldBlock => return Err(e),
            _ => {}
        }
        if self.last.elapsed() >= Duration::from_secs(1) {
            if let Some(peer) = self.peer {
                self.ctrl.send_to(b"LINK!", peer)?;
            }
            self.last = Instant::now();
        }
        self.data.recv(buf)
    }
}
/// The receiver owns incoming reads. Consumers share access to its recent history.
/// Reading from the socket happens outside the lock so an idle robot cannot stall a viewer.
pub type Shared = Arc<Mutex<Decoder>>;
pub fn receive(mut source: impl Transport, state: &Shared) -> io::Result<()> {
    let mut buf = [0; 2048];
    loop {
        match source.read(&mut buf) {
            Ok(0) if !source.is_datagram() => return Ok(()),
            Ok(n) => {
                let mut d = state.lock().unwrap();
                if source.is_datagram() {
                    d.datagram(&buf[..n])
                } else {
                    d.stream(&buf[..n])
                }
            }
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::TimedOut
                        | io::ErrorKind::WouldBlock
                        | io::ErrorKind::Interrupted
                ) => {}
            Err(e) => return Err(e),
        }
    }
}
/// Start the background receiver. Pass a device path for serial or `None` for UDP.
/// The returned history holds the latest 2048 samples across all channels.
pub fn start(serial: Option<String>) -> io::Result<Shared> {
    let state = Arc::new(Mutex::new(Decoder::new(2048)));
    fn launch(source: impl Transport + 'static, state: Shared) {
        thread::spawn(move || {
            if let Err(err) = receive(source, &state) {
                eprintln!("Receiver stopped: {err}");
            }
        });
    }
    if let Some(path) = serial {
        let port = serialport::new(path, 115200)
            .timeout(Duration::from_millis(100))
            .open()?;
        launch(StreamTransport(port), state.clone());
    } else {
        launch(UdpTransport::open()?, state.clone());
    }
    Ok(state)
}
