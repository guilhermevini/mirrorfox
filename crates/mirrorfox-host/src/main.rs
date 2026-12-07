use std::io::{self, BufReader};
use std::os::unix::net::UnixStream;
use std::process::ExitCode;
use std::thread;

use mirrorfox_host::{relay_to_app, relay_to_browser, socket_path, write_frame};

fn main() -> ExitCode {
    let stream = match UnixStream::connect(socket_path()) {
        Ok(s) => s,
        Err(_) => {
            // The app isn't running: tell the extension, then exit so it can retry later.
            let msg = br#"{"type":"error","message":"Mirrorfox app is not running"}"#;
            let _ = write_frame(&mut io::stdout().lock(), msg);
            return ExitCode::FAILURE;
        }
    };
    let mut to_app = stream.try_clone().expect("clone socket");
    let from_app = BufReader::new(stream);

    // app -> browser in a thread; browser -> app on the main thread.
    // When the browser closes stdin (or the app hangs up) the process exits.
    thread::spawn(move || {
        let _ = relay_to_browser(from_app, &mut io::stdout().lock());
        std::process::exit(0);
    });
    let _ = relay_to_app(&mut io::stdin().lock(), &mut to_app);
    ExitCode::SUCCESS
}
