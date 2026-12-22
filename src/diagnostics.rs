//! Opt-in, short-lived status output for troubleshooting a local launch.
//! No key values, application names, audio, or transcripts are written.
use std::sync::OnceLock;
use std::time::{Duration, Instant};

pub fn status(message: &'static str) {
    static STARTED: OnceLock<Option<Instant>> = OnceLock::new();
    let enabled = STARTED.get_or_init(|| {
        (std::env::var_os("FNTYPE_DIAGNOSTICS").as_deref() == Some(std::ffi::OsStr::new("1")))
            .then(Instant::now)
    });
    if let Some(start) = enabled
        && start.elapsed() < Duration::from_secs(300)
    {
        eprintln!("FnType +{:.2}s {message}", start.elapsed().as_secs_f64());
    }
}
