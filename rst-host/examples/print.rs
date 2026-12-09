//! Export UDP, a serial device, or a downloaded flash recording to long-form CSV.
use std::{
    io::{self, Read, Write},
    thread,
    time::Duration,
};
fn quote(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\"\""))
}
// Live capture and flash replay share the same CSV columns and scaling.
fn write_rows(d: &rst_host::Decoder, last: u64, mut batch: impl Write) -> io::Result<()> {
    for s in d.samples.iter().filter(|s| s.id > last) {
        let ch = &d.channels[&s.channel];
        for (v, f) in s.values.iter().zip(&ch.fields) {
            writeln!(
                batch,
                "{},{},{},{},{},{},{}",
                s.t_us,
                s.channel,
                quote(&ch.name),
                s.seq,
                quote(&f.name),
                v,
                quote(&f.unit)
            )?;
        }
    }
    Ok(())
}

// Feed one bounded chunk at a time and emit it before the next read can evict samples.
fn replay(path: &str) -> io::Result<()> {
    let mut file = std::fs::File::open(path)?;
    let mut decoder = rst_host::Decoder::new(1); // Emit each frame before decoding the next.
    let mut buf = [0; 4096];
    let mut tail = false;
    let mut out = io::stdout().lock();
    loop {
        let n = file.read(&mut buf)?; // Decoder retains partial frames across reads.
        if n == 0 {
            break;
        }
        // Emit before a later descriptor can replace the schema for a queued sample.
        for part in buf[..n].split_inclusive(|b| *b == 0) {
            tail = part.last() != Some(&0); // A final unterminated record indicates an interrupted write.
            decoder.stream(part);
            write_rows(&decoder, 0, &mut out)?;
            decoder.samples.clear(); // Retain channel schemas and sequence counters.
        }
    }
    let s = &decoder.stats;
    eprintln!(
        "Replay: {} lost, {} rejected, partial tail: {}",
        s.lost,
        s.crc_errors
            + s.cobs_errors
            + s.length_errors
            + s.version_errors
            + s.unknown_schema
            + s.schema_errors,
        tail
    );
    Ok(())
}
fn main() -> io::Result<()> {
    let mut args = std::env::args().skip(1);
    let source = args.next();
    if source.as_deref() == Some("--file") {
        let path = args.next().ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "--file requires a recording")
        })?;
        println!("t_us,channel_id,channel,seq,field,value,unit");
        return replay(&path);
    }
    let state = rst_host::start(source)?;
    let mut last = 0;
    println!("t_us,channel_id,channel,seq,field,value,unit");
    loop {
        let mut batch = Vec::new();
        {
            let d = state.lock().unwrap();
            // One sample can contain several fields. Give each field its own
            // CSV row so channels with different layouts can share the same file.
            write_rows(&d, last, &mut batch)?;
            if let Some(s) = d.samples.back() {
                last = s.id;
            }
        }
        // The decoder lock is already released. Slow disk or terminal output
        // can delay this logger without holding up the receiver thread.
        io::stdout().lock().write_all(&batch)?;
        thread::sleep(Duration::from_millis(40));
    }
}
