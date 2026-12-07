//! Native messaging host. The browser launches one instance per extension and
//! talks to it over stdin/stdout using length-prefixed JSON. The host is a
//! dumb relay to the long-lived Mirrorfox app, which listens on a Unix socket.

use std::io::{self, BufRead, Read, Write};
use std::path::PathBuf;

/// Browsers cap host -> browser messages at 1 MiB.
pub const MAX_TO_BROWSER: usize = 1024 * 1024;
/// Sanity cap for browser -> host messages (the browser allows far more).
pub const MAX_FROM_BROWSER: usize = 64 * 1024 * 1024;

/// Reads one native-messaging frame: u32 length in native byte order + payload.
/// Returns `Ok(None)` on a clean EOF at a frame boundary.
pub fn read_frame<R: Read>(r: &mut R) -> io::Result<Option<Vec<u8>>> {
    let mut len = [0u8; 4];
    match r.read_exact(&mut len) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    let len = u32::from_ne_bytes(len) as usize;
    if len > MAX_FROM_BROWSER {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "frame too large"));
    }
    let mut buf = vec![0u8; len];
    r.read_exact(&mut buf)?;
    Ok(Some(buf))
}

pub fn write_frame<W: Write>(w: &mut W, payload: &[u8]) -> io::Result<()> {
    if payload.len() > MAX_TO_BROWSER {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "message exceeds the 1 MiB browser limit",
        ));
    }
    w.write_all(&(payload.len() as u32).to_ne_bytes())?;
    w.write_all(payload)?;
    w.flush()
}

/// browser -> app: frames in, one compact JSON line out.
pub fn relay_to_app<R: Read, W: Write>(browser: &mut R, app: &mut W) -> io::Result<()> {
    while let Some(frame) = read_frame(browser)? {
        let value: serde_json::Value =
            serde_json::from_slice(&frame).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        serde_json::to_writer(&mut *app, &value)?;
        app.write_all(b"\n")?;
        app.flush()?;
    }
    Ok(())
}

/// app -> browser: JSON lines in, frames out.
pub fn relay_to_browser<R: BufRead, W: Write>(app: R, browser: &mut W) -> io::Result<()> {
    for line in app.lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        write_frame(browser, line.as_bytes())?;
    }
    Ok(())
}

/// Where the app listens: `~/Library/Application Support/Mirrorfox/mirrorfox.sock`.
pub fn socket_path() -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    home.join("Library/Application Support/Mirrorfox/mirrorfox.sock")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_roundtrip() {
        let mut buf = Vec::new();
        write_frame(&mut buf, br#"{"type":"changed"}"#).unwrap();
        let got = read_frame(&mut buf.as_slice()).unwrap().unwrap();
        assert_eq!(got, br#"{"type":"changed"}"#);
    }

    #[test]
    fn eof_at_boundary_is_none() {
        assert!(read_frame(&mut &[][..]).unwrap().is_none());
    }

    #[test]
    fn rejects_oversized_outgoing() {
        let big = vec![b'a'; MAX_TO_BROWSER + 1];
        assert!(write_frame(&mut Vec::new(), &big).is_err());
    }

    #[test]
    fn relays_frames_as_lines_and_back() {
        let mut input = Vec::new();
        write_frame(&mut input, br#"{ "type": "hello",  "browser": "chrome" }"#).unwrap();
        let mut app = Vec::new();
        relay_to_app(&mut input.as_slice(), &mut app).unwrap();
        assert_eq!(app, b"{\"browser\":\"chrome\",\"type\":\"hello\"}\n");

        let mut out = Vec::new();
        relay_to_browser(&b"{\"type\":\"request_tree\"}\n"[..], &mut out).unwrap();
        assert_eq!(
            read_frame(&mut out.as_slice()).unwrap().unwrap(),
            br#"{"type":"request_tree"}"#
        );
    }
}
