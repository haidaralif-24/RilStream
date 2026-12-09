use rst_host::Shared;
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    io::{self, BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    thread,
    time::{Duration, Instant},
};
use tungstenite::Message;

// Inspect the request line, then replay it for the WebSocket handshake.
struct Request {
    prefix: io::Cursor<Vec<u8>>,
    socket: BufReader<TcpStream>,
}
impl Read for Request {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let n = self.prefix.read(out)?;
        if n == 0 {
            self.socket.read(out)
        } else {
            Ok(n)
        }
    }
}
impl Write for Request {
    fn write(&mut self, input: &[u8]) -> io::Result<usize> {
        self.socket.get_mut().write(input)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.socket.get_mut().flush()
    }
}
fn client(socket: TcpStream, state: &Shared) -> Result<(), Box<dyn std::error::Error>> {
    socket.set_read_timeout(Some(Duration::from_secs(3)))?;
    socket.set_write_timeout(Some(Duration::from_secs(2)))?;
    let mut socket = BufReader::new(socket);
    let mut line = Vec::new();
    (&mut socket).take(2048).read_until(b'\n', &mut line)?;
    if line.starts_with(b"GET / HTTP/") {
        let page = include_str!("dashboard.html");
        write!(socket.get_mut(),"HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",page.len(),page)?;
        return Ok(());
    }
    if !line.starts_with(b"GET /ws HTTP/") {
        socket
            .get_mut()
            .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n")?;
        return Ok(());
    }
    let mut ws = tungstenite::accept(Request {
        prefix: io::Cursor::new(line),
        socket,
    })
    .map_err(|e| io::Error::other(e.to_string()))?;
    // Each browser connection gets its own cursor into shared sample history.
    // Opening a second tab therefore leaves the first tab's position intact.
    let mut last = 0;
    let mut schema_key = None;
    let mut next_stats = Instant::now();
    loop {
        let mut messages = Vec::new();
        {
            let d = state.lock().unwrap();
            // Descriptors arrive one channel at a time. A new channel can require
            // another plot even while the robot's schema ID stays the same.
            let key = (d.schema, d.channels.len());
            if schema_key != Some(key) {
                messages.push(json!({"type":"schema","id":d.schema,"channels":d.channels}));
                schema_key = Some(key);
            }
            let mut batches: BTreeMap<u8, (Vec<u64>, Vec<&Vec<f64>>)> = BTreeMap::new();
            // Start with the newest sample and stop at the browser's cursor.
            // Reverse each channel's batch below to restore arrival order.
            for s in d.samples.iter().rev().take_while(|s| s.id > last) {
                let batch = batches.entry(s.channel).or_default();
                batch.0.push(s.t_us);
                batch.1.push(&s.values);
            }
            for (channel, (mut times, mut values)) in batches {
                times.reverse();
                values.reverse();
                messages
                    .push(json!({"type":"samples","channel":channel,"t_us":times,"values":values}));
            }
            if let Some(s) = d.samples.back() {
                last = s.id;
            }
            if Instant::now() >= next_stats {
                messages.push(json!({"type":"stats","overall":d.stats,"channels":d.channel_stats}));
                next_stats = Instant::now() + Duration::from_millis(500);
            }
        }
        // Socket writes may wait on the browser. Send after releasing the shared
        // decoder lock so other clients and the receiver can continue.
        for msg in messages {
            ws.send(Message::Text(Value::to_string(&msg).into()))?;
        }
        thread::sleep(Duration::from_millis(40));
    }
}
fn main() -> io::Result<()> {
    let mut args = std::env::args().skip(1);
    let device = args.next();
    if matches!(device.as_deref(), Some("-h" | "--help")) {
        println!("Usage: rilstream-dashboard [SERIAL_DEVICE]\nOpen http://127.0.0.1:8080. With no device, receive RilStream telemetry over Wi-Fi.");
        return Ok(());
    }
    if args.next().is_some() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "expected at most one serial device path",
        ));
    }
    let state = rst_host::start(device)?;
    let listener = TcpListener::bind("127.0.0.1:8080")?;
    eprintln!("Dashboard: http://127.0.0.1:8080");
    for socket in listener.incoming() {
        let socket = socket?;
        let state = state.clone();
        thread::spawn(move || {
            let _ = client(socket, &state);
        });
    }
    Ok(())
}
