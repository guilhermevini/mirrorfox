//! Glue between the engine and the outside world: the Unix socket the host
//! relays connect to, and the state file on disk.

use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};
use std::thread;

use mirrorfox_core::protocol::{Browser, ToApp, ToBrowser};

use crate::engine::{Engine, Event, Out, Persisted, Status};
use crate::log::log;

type StatusFn = Box<dyn Fn(Status) + Send + Sync>;

pub struct Hub {
    engine: Mutex<Engine>,
    conns: Mutex<HashMap<Browser, (u64, Sender<ToBrowser>)>>,
    next_conn: Mutex<u64>,
    state_path: PathBuf,
    on_status: StatusFn,
}

impl Hub {
    pub fn new(state_path: PathBuf, on_status: StatusFn) -> Arc<Self> {
        let persisted = fs::read(&state_path)
            .ok()
            .and_then(|b| serde_json::from_slice::<Persisted>(&b).ok())
            .unwrap_or_default();
        Arc::new(Hub {
            engine: Mutex::new(Engine::new(persisted)),
            conns: Mutex::new(HashMap::new()),
            next_conn: Mutex::new(0),
            state_path,
            on_status,
        })
    }

    pub fn dispatch(&self, ev: Event) {
        // Handle and execute under one lock so that outputs from concurrent
        // events (status updates, sends) keep their order. Nothing in here
        // blocks: sends go to channels and statuses to the event loop proxy.
        let mut engine = self.engine.lock().unwrap();
        let outs = engine.handle(ev);
        for out in outs {
            match out {
                Out::Send(b, msg) => {
                    if let Some((_, tx)) = self.conns.lock().unwrap().get(&b) {
                        let _ = tx.send(msg);
                    }
                }
                Out::Status(s) => {
                    log!("status: {s:?}");
                    (self.on_status)(s)
                }
                Out::Log(msg) => log!("{msg}"),
                Out::Save => {
                    let data = serde_json::to_vec_pretty(engine.persisted()).unwrap_or_default();
                    if let Err(e) = write_atomic(&self.state_path, &data) {
                        log!("could not save state: {e}");
                    }
                }
            }
        }
    }

    /// Binds the socket and serves connections on background threads.
    /// Fails with `AddrInUse` if another Mirrorfox instance is already running.
    pub fn listen(self: &Arc<Self>, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
            fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
        }
        if UnixStream::connect(path).is_ok() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::AddrInUse,
                "Mirrorfox is already running",
            ));
        }
        let _ = fs::remove_file(path); // stale socket from a previous run
        let listener = UnixListener::bind(path)?;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
        let hub = Arc::clone(self);
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let hub = Arc::clone(&hub);
                thread::spawn(move || hub.serve(stream));
            }
        });
        Ok(())
    }

    fn serve(&self, stream: UnixStream) {
        let Ok(mut writer) = stream.try_clone() else { return };
        let mut lines = BufReader::new(stream).lines();

        // The first message must identify the browser.
        let browser = match lines
            .next()
            .and_then(|l| l.ok())
            .and_then(|l| serde_json::from_str::<ToApp>(&l).ok())
        {
            Some(ToApp::Hello { browser }) => browser,
            _ => return,
        };

        let (tx, rx) = channel::<ToBrowser>();
        let id = {
            let mut n = self.next_conn.lock().unwrap();
            *n += 1;
            *n
        };
        self.conns.lock().unwrap().insert(browser, (id, tx));
        log!("{browser:?} connected");
        thread::spawn(move || {
            for msg in rx {
                let Ok(mut line) = serde_json::to_vec(&msg) else {
                    continue;
                };
                line.push(b'\n');
                if writer.write_all(&line).is_err() {
                    break;
                }
            }
        });
        self.dispatch(Event::Connected(browser));

        for line in lines.map_while(Result::ok) {
            match serde_json::from_str::<ToApp>(&line) {
                Ok(msg) => self.dispatch(Event::Msg(browser, msg)),
                Err(e) => log!("bad message from {browser:?}: {e}"),
            }
        }

        // Only act if a newer connection hasn't already replaced this one.
        let mut conns = self.conns.lock().unwrap();
        if conns.get(&browser).is_some_and(|(cid, _)| *cid == id) {
            conns.remove(&browser);
            drop(conns);
            log!("{browser:?} disconnected");
            self.dispatch(Event::Disconnected(browser));
        }
    }
}

fn write_atomic(path: &Path, data: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, data)?;
    fs::rename(tmp, path)
}
