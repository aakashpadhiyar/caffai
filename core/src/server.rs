//! The control socket: one JSON line each way. `caffai serve` owns it; the CLI and the Swift app are clients.
use crate::engine::Engine;
use crate::focus::restore_orphans;
use crate::proto::{Req, Resp};
use crate::util::sock_path;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// Returns None when nothing is listening.
pub fn send(r: &Req) -> Option<Resp> {
    let mut s = UnixStream::connect(sock_path()).ok()?;
    s.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
    s.set_write_timeout(Some(Duration::from_secs(5))).ok()?;
    let mut line = serde_json::to_vec(r).ok()?;
    line.push(b'\n');
    s.write_all(&line).ok()?;
    let mut buf = String::new();
    BufReader::new(s).read_line(&mut buf).ok()?;
    serde_json::from_str(&buf).ok()
}

pub fn running() -> bool { send(&Req::cmd("status")).is_some() }

static STOP: AtomicBool = AtomicBool::new(false);
extern "C" fn on_signal(_: libc::c_int) { STOP.store(true, Ordering::SeqCst) }

type Job = (Req, mpsc::Sender<Resp>);
static CLIENTS: AtomicUsize = AtomicUsize::new(0);

/// Reads one request line (a client has half a second to send it) and answers it.
fn talk(mut c: UnixStream, tx: mpsc::Sender<Job>) {
    let _ = c.set_read_timeout(Some(Duration::from_millis(500)));
    let mut line = String::new();
    if BufReader::new(&c).read_line(&mut line).is_err() || line.is_empty() { return }
    let resp = match serde_json::from_str::<Req>(&line) {
        Ok(req) => {
            let (rtx, rrx) = mpsc::channel();
            if tx.send((req, rtx)).is_err() { return }
            rrx.recv_timeout(Duration::from_secs(5)).unwrap_or_default()
        }
        Err(e) => Resp { msg: format!("bad request: {e}"), ..Default::default() },
    };
    if let Ok(mut out) = serde_json::to_vec(&resp) { out.push(b'\n'); let _ = c.write_all(&out); }
}

/// Runs until told to quit, signalled, or idle (nothing on, no live signals) for a minute.
pub fn serve() {
    if running() { return } // someone else is serving: leave its ledger alone
    unsafe { libc::setsid() }; // outlive the terminal or app that started us
    let path = sock_path();
    let _ = std::fs::remove_file(&path);
    let Ok(listener) = UnixListener::bind(&path) else { eprintln!("caffai: can't open {}", path.display()); return };
    let _ = std::fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o600));
    restore_orphans(); // only now that we own the socket: never resume apps another instance has paused
    for sig in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
        unsafe { libc::signal(sig, on_signal as *const () as libc::sighandler_t) };
    }

    let (tx, rx) = mpsc::channel::<Job>();
    std::thread::spawn(move || {
        for conn in listener.incoming() {
            let Ok(c) = conn else { continue };
            // one thread per client, so a client that connects and says nothing can't hold up the others
            if CLIENTS.fetch_add(1, Ordering::SeqCst) >= 64 { CLIENTS.fetch_sub(1, Ordering::SeqCst); continue }
            let tx = tx.clone();
            std::thread::spawn(move || { talk(c, tx); CLIENTS.fetch_sub(1, Ordering::SeqCst); });
        }
    });

    let mut engine = Engine::default();
    let mut next = Instant::now() + Duration::from_secs(1);
    let mut idle = 0;
    loop {
        if STOP.load(Ordering::SeqCst) { engine.stop("caffai exited"); break }
        match rx.recv_timeout(next.saturating_duration_since(Instant::now())) {
            Ok((req, reply)) if req.cmd == "quit" => {
                engine.stop("caffai quit");
                let _ = reply.send(Resp { ok: true, msg: "bye".into(), status: None });
                std::thread::sleep(Duration::from_millis(200));
                break;
            }
            Ok((req, reply)) => { let _ = reply.send(engine.handle(&req)); }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                next += Duration::from_secs(1);
                engine.tick();
                idle = if engine.active() || engine.live_signals() { 0 } else { idle + 1 };
                if idle >= 60 { break } // nothing to do: don't linger
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    let _ = std::fs::remove_file(&path);
}
