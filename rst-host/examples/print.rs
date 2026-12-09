//! Print long-form CSV; an optional argument selects a USB serial device.
use std::{
    io::{self, Write},
    thread,
    time::Duration,
};
fn quote(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\"\""))
}
fn main() -> io::Result<()> {
    let state = rst_host::start(std::env::args().nth(1))?;
    let mut last = 0;
    println!("t_us,channel_id,channel,seq,field,value,unit");
    loop {
        let mut batch = Vec::new();
        {
            let d = state.lock().unwrap();
            // One sample can contain several fields. Give each field its own
            // CSV row so channels with different layouts can share the same file.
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
