use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::time::Duration;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const IO_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_RESPONSE_BYTES: usize = 16 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum U64Mode {
    /// REST API `POST /v1/runners:run_prg` (reset, DMA-load, and execute).
    RestRun,
    /// REST API `POST /v1/runners:load_prg` (reset and DMA-load without running).
    RestLoad,
    /// Legacy Ultimate-II+ TCP port 64 DMA protocol (`$FF02` DMAJUMP / `$FF01` DMA).
    TcpDma { auto_run: bool },
}

#[derive(Debug, Clone)]
pub struct U64Target {
    pub host: String,
    pub password: Option<String>,
    pub mode: U64Mode,
}

/// Normalize and validate a user-supplied host string (accepts `192.168.1.64`,
/// `192.168.1.64:80`, `http://192.168.1.64/`, or `[::1]:80`).
fn parse_host_port(raw: &str, default_port: u16) -> Result<(String, u16, String), String> {
    let trimmed = raw
        .trim()
        .strip_prefix("http://")
        .unwrap_or(raw.trim())
        .trim_end_matches('/');

    if trimmed.is_empty() {
        return Err("Ultimate 64 host cannot be empty".into());
    }
    if trimmed
        .bytes()
        .any(|b| b <= 0x20 || b == 0x7f || matches!(b, b'/' | b'?' | b'#' | b'@'))
    {
        return Err(format!("Invalid Ultimate 64 host '{raw}'"));
    }

    if let Some(rest) = trimmed.strip_prefix('[') {
        let Some((addr, after)) = rest.split_once(']') else {
            return Err(format!("Invalid IPv6 Ultimate 64 host '{raw}'"));
        };
        if addr.is_empty() {
            return Err(format!("Invalid IPv6 Ultimate 64 host '{raw}'"));
        }
        let port = if let Some(p_str) = after.strip_prefix(':') {
            p_str
                .parse::<u16>()
                .map_err(|_| format!("Invalid port in Ultimate 64 host '{raw}'"))?
        } else if after.is_empty() {
            default_port
        } else {
            return Err(format!("Invalid IPv6 Ultimate 64 host '{raw}'"));
        };
        let header_host = if port == 80 {
            format!("[{addr}]")
        } else {
            format!("[{addr}]:{port}")
        };
        return Ok((addr.to_string(), port, header_host));
    }

    if trimmed.parse::<std::net::Ipv6Addr>().is_ok() {
        return parse_host_port(&format!("[{trimmed}]"), default_port);
    }
    if trimmed.matches(':').count() > 1 {
        return Err(format!("Invalid IPv6 Ultimate 64 host '{raw}'"));
    }
    let (host, port) = if let Some((h, p_str)) = trimmed.rsplit_once(':') {
        let port = p_str
            .parse::<u16>()
            .map_err(|_| format!("Invalid port in Ultimate 64 host '{raw}'"))?;
        (h, port)
    } else {
        (trimmed, default_port)
    };

    if host.is_empty() {
        return Err(format!("Invalid Ultimate 64 host '{raw}'"));
    }
    let header_host = if port == 80 {
        host.to_string()
    } else {
        format!("{host}:{port}")
    };
    Ok((host.to_string(), port, header_host))
}

fn validate_password(pw: &str) -> Result<(), String> {
    if pw.bytes().any(|b| b == b'\r' || b == b'\n' || b == 0) {
        return Err("Ultimate 64 password cannot contain CR, LF, or NUL characters".into());
    }
    Ok(())
}

fn connect_with_timeout(host: &str, port: u16) -> Result<TcpStream, String> {
    let addrs: Vec<SocketAddr> = (host, port)
        .to_socket_addrs()
        .map_err(|e| format!("Could not resolve Ultimate 64 host '{host}:{port}': {e}"))?
        .collect();
    if addrs.is_empty() {
        return Err(format!("No addresses resolved for '{host}:{port}'"));
    }
    let mut last_err = None;
    for addr in addrs {
        match TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT) {
            Ok(stream) => {
                let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
                let _ = stream.set_write_timeout(Some(IO_TIMEOUT));
                return Ok(stream);
            }
            Err(e) => last_err = Some(e),
        }
    }
    Err(format!(
        "Could not connect to Ultimate 64 at '{host}:{port}': {}",
        last_err.unwrap()
    ))
}

/// Upload a C64 `.prg` byte buffer to an Ultimate 64 / 1541 Ultimate-II+.
pub fn deploy_prg(target: &U64Target, prg_bytes: &[u8]) -> Result<String, String> {
    if prg_bytes.len() < 2 {
        return Err("Cannot deploy empty PRG (missing 2-byte load address header)".into());
    }
    if prg_bytes.len() > 65538 {
        return Err(format!(
            "PRG payload ({} bytes) exceeds 64 KiB C64 RAM limit",
            prg_bytes.len()
        ));
    }

    match target.mode {
        U64Mode::RestRun => send_rest(
            target,
            "POST",
            "/v1/runners:run_prg",
            Some(prg_bytes),
            "run_prg",
        ),
        U64Mode::RestLoad => send_rest(
            target,
            "POST",
            "/v1/runners:load_prg",
            Some(prg_bytes),
            "load_prg",
        ),
        U64Mode::TcpDma { auto_run } => deploy_tcp_dma(target, auto_run, prg_bytes),
    }
}

/// Reset the Ultimate 64 via `PUT /v1/machine:reset`.
pub fn reset_machine(target: &U64Target) -> Result<String, String> {
    send_rest(target, "PUT", "/v1/machine:reset", None, "machine:reset")
}

/// Upload and play a `.sid` file on the Ultimate 64 via `POST /v1/runners:sidplay`.
pub fn play_sid(target: &U64Target, sid_bytes: &[u8]) -> Result<String, String> {
    if sid_bytes.len() < 0x76 {
        return Err("Invalid SID file (too small for PSID/RSID header)".into());
    }
    if sid_bytes.len() > 128 * 1024 {
        return Err(format!(
            "SID file ({} bytes) exceeds 128 KiB upload limit",
            sid_bytes.len()
        ));
    }
    send_rest(
        target,
        "POST",
        "/v1/runners:sidplay",
        Some(sid_bytes),
        "sidplay",
    )
}

fn send_rest(
    target: &U64Target,
    method: &str,
    endpoint: &str,
    body: Option<&[u8]>,
    action: &str,
) -> Result<String, String> {
    let (host, port, header_host) = parse_host_port(&target.host, 80)?;
    if let Some(ref pw) = target.password {
        validate_password(pw)?;
    }

    let payload = body.unwrap_or(&[]);
    let mut stream = connect_with_timeout(&host, port)?;
    send_rest_over_stream(
        &mut stream,
        (&host, port, &header_host),
        method,
        endpoint,
        payload,
        target.password.as_deref(),
        action,
    )
}

fn send_rest_over_stream<S: Read + Write>(
    stream: &mut S,
    (host, port, header_host): (&str, u16, &str),
    method: &str,
    endpoint: &str,
    payload: &[u8],
    password: Option<&str>,
    action: &str,
) -> Result<String, String> {
    let mut req = format!(
        "{method} {endpoint} HTTP/1.1\r\n\
         Host: {header_host}\r\n\
         User-Agent: dropkick\r\n\
         Content-Length: {}\r\n\
         Connection: close\r\n",
        payload.len()
    );
    if !payload.is_empty() {
        req.push_str("Content-Type: application/octet-stream\r\n");
    }
    if let Some(pw) = password {
        if !pw.is_empty() {
            req.push_str(&format!("X-Password: {pw}\r\n"));
        }
    }
    req.push_str("\r\n");

    stream
        .write_all(req.as_bytes())
        .and_then(|_| {
            if !payload.is_empty() {
                stream.write_all(payload)
            } else {
                Ok(())
            }
        })
        .and_then(|_| stream.flush())
        .map_err(|e| format!("Failed sending {action} to Ultimate 64 '{host}:{port}': {e}"))?;

    let resp_buf = read_response(stream)
        .map_err(|e| format!("Failed reading response from Ultimate 64 '{host}:{port}': {e}"))?;
    let resp_text = String::from_utf8_lossy(&resp_buf);
    let status_line = resp_text.lines().next().unwrap_or("");
    let status_code: u16 = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);

    if (200..300).contains(&status_code) {
        if payload.is_empty() {
            Ok(format!("Sent {action} to Ultimate 64 ({host}:{port})"))
        } else {
            Ok(format!(
                "Sent {} bytes to Ultimate 64 ({host}:{port}) via {action}",
                payload.len()
            ))
        }
    } else if status_code == 403 {
        Err(format!(
            "Ultimate 64 ({host}:{port}) returned 403 Forbidden — pass --u64-password <pw> or set U64_PASSWORD"
        ))
    } else {
        let resp_body = resp_text
            .split_once("\r\n\r\n")
            .map(|(_, b)| b.trim())
            .unwrap_or("");
        if resp_body.is_empty() {
            Err(format!(
                "Ultimate 64 ({host}:{port}) rejected {endpoint}: '{status_line}'"
            ))
        } else {
            Err(format!(
                "Ultimate 64 ({host}:{port}) rejected {endpoint}: '{status_line}' ({resp_body})"
            ))
        }
    }
}

/// Read a response up to the end given by `Content-Length`. Not every server closes the
/// connection when asked to, so waiting for the end of the stream could take forever.
fn read_response<S: Read>(stream: &mut S) -> std::io::Result<Vec<u8>> {
    let mut response = Vec::new();
    let mut chunk = [0u8; 1024];
    loop {
        let headers = response
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
            .map(|end| end + 4);
        let wanted = headers
            .and_then(|end| Some(end.saturating_add(content_length(&response[..end])?)))
            .unwrap_or(MAX_RESPONSE_BYTES)
            .min(MAX_RESPONSE_BYTES);
        if response.len() >= wanted {
            response.truncate(wanted);
            return Ok(response);
        }
        let limit = chunk.len().min(wanted - response.len());
        match stream.read(&mut chunk[..limit]) {
            Ok(0) if headers.is_some() => return Ok(response),
            Ok(0) => return Err(ErrorKind::UnexpectedEof.into()),
            Ok(n) => response.extend_from_slice(&chunk[..n]),
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            // The status is known, only the text of the body is incomplete
            Err(_) if headers.is_some() => return Ok(response),
            Err(e) => return Err(e),
        }
    }
}

fn content_length(headers: &[u8]) -> Option<usize> {
    String::from_utf8_lossy(headers)
        .lines()
        .filter_map(|line| line.split_once(':'))
        .find(|(name, _)| name.trim().eq_ignore_ascii_case("content-length"))
        .and_then(|(_, value)| value.trim().parse().ok())
}

/// Legacy Ultimate-II+ raw TCP DMA protocol (default port 64):
///   `[cmd_lo, cmd_hi, len_lo, len_hi, prg_bytes...]`
///   - `$FF02` (`SOCKET_CMD_DMAJUMP`): DMA-load and run
///   - `$FF01` (`SOCKET_CMD_DMA`): DMA-load without running
fn deploy_tcp_dma(target: &U64Target, auto_run: bool, prg_bytes: &[u8]) -> Result<String, String> {
    let (host, port, _) = parse_host_port(&target.host, 64)?;
    let mut stream = connect_with_timeout(&host, port)?;
    deploy_tcp_dma_over_stream(&mut stream, &host, port, auto_run, prg_bytes)
}

fn deploy_tcp_dma_over_stream<S: Write>(
    stream: &mut S,
    host: &str,
    port: u16,
    auto_run: bool,
    prg_bytes: &[u8],
) -> Result<String, String> {
    let len16 = u16::try_from(prg_bytes.len()).map_err(|_| {
        format!(
            "PRG ({} bytes) too large for legacy TCP DMA",
            prg_bytes.len()
        )
    })?;
    let cmd: u16 = if auto_run { 0xFF02 } else { 0xFF01 };
    let header = [
        (cmd & 0xff) as u8,
        (cmd >> 8) as u8,
        (len16 & 0xff) as u8,
        (len16 >> 8) as u8,
    ];

    stream
        .write_all(&header)
        .and_then(|_| stream.write_all(prg_bytes))
        .and_then(|_| stream.flush())
        .map_err(|e| format!("Failed sending TCP DMA PRG to '{host}:{port}': {e}"))?;

    let label = if auto_run { "DMAJUMP" } else { "DMA" };
    Ok(format!(
        "Deployed {} bytes to Ultimate 64 ({host}:{port}) via TCP {label}",
        prg_bytes.len()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    struct MockStream {
        written: Vec<u8>,
        response: Cursor<Vec<u8>>,
    }

    impl MockStream {
        fn new(response: &[u8]) -> Self {
            Self {
                written: Vec::new(),
                response: Cursor::new(response.to_vec()),
            }
        }
    }

    impl Read for MockStream {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            self.response.read(buf)
        }
    }

    impl Write for MockStream {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.written.extend_from_slice(buf);
            Ok(buf.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn rest_run_prg_sends_password_and_prg_body() {
        let prg = vec![
            0x01, 0x08, 0x0b, 0x08, 0x0a, 0x00, 0x9e, b'4', b'0', b'9', b'6', 0x00,
        ];
        let mut mock =
            MockStream::new(b"HTTP/1.1 200 OK\r\nContent-Length: 13\r\n\r\n{\"errors\":[]}");
        let (host, port, hhost) = parse_host_port("http://192.168.1.64/", 80).unwrap();
        let msg = send_rest_over_stream(
            &mut mock,
            (&host, port, &hhost),
            "POST",
            "/v1/runners:run_prg",
            &prg,
            Some("c64secret"),
            "run_prg",
        )
        .unwrap();
        assert!(msg.contains("run_prg"), "{msg}");

        let pos = mock
            .written
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
            .unwrap();
        let headers = String::from_utf8_lossy(&mock.written[..pos]);
        assert!(headers.starts_with("POST /v1/runners:run_prg HTTP/1.1\r\n"));
        assert!(headers.contains("Host: 192.168.1.64\r\n"));
        assert!(headers.contains("X-Password: c64secret"));
        assert_eq!(&mock.written[pos + 4..], prg.as_slice());
    }

    #[test]
    fn rest_403_reports_password_hint() {
        let mut mock = MockStream::new(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n");
        let err = send_rest_over_stream(
            &mut mock,
            ("192.168.1.64", 80, "192.168.1.64"),
            "POST",
            "/v1/runners:load_prg",
            &[0x00, 0x10, 0xea],
            None,
            "load_prg",
        )
        .unwrap_err();
        assert!(
            err.contains("403 Forbidden") && err.contains("--u64-password"),
            "{err}"
        );
    }

    /// Returns its data in small parts, then fails like a connection that stays open.
    struct OpenConnection(Cursor<Vec<u8>>);

    impl Read for OpenConnection {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let len = buf.len().min(7);
            match self.0.read(&mut buf[..len])? {
                0 => Err(ErrorKind::WouldBlock.into()),
                n => Ok(n),
            }
        }
    }

    #[test]
    fn response_ends_at_content_length_when_connection_stays_open() {
        let read = |data: &str| read_response(&mut OpenConnection(Cursor::new(data.into())));
        let complete = "HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\n{}";
        assert_eq!(
            read(&format!("{complete}next")).unwrap(),
            complete.as_bytes()
        );
        // Without a usable length, the headers are enough
        let no_length = "HTTP/1.1 200 OK\r\n\r\nbody";
        assert_eq!(read(no_length).unwrap(), no_length.as_bytes());
        assert!(read("HTTP/1.1 200 OK\r\n").is_err());
        assert!(read_response(&mut Cursor::new(b"HTTP/1.1 20".to_vec())).is_err());
    }

    #[test]
    fn tcp_dma_frames_command_and_length() {
        let prg = vec![0x00, 0x10, 0xa9, 0x01, 0x60];
        let mut mock = MockStream::new(b"");
        deploy_tcp_dma_over_stream(&mut mock, "192.168.1.64", 64, true, &prg).unwrap();
        // $FF02 little-endian + length 5 little-endian + PRG bytes
        assert_eq!(
            mock.written,
            vec![0x02, 0xFF, 0x05, 0x00, 0x00, 0x10, 0xa9, 0x01, 0x60]
        );
    }

    #[test]
    fn rest_reset_and_sidplay_use_expected_endpoints() {
        let mut mock_reset = MockStream::new(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}");
        assert!(send_rest_over_stream(
            &mut mock_reset,
            ("192.168.1.64", 80, "192.168.1.64"),
            "PUT",
            "/v1/machine:reset",
            &[],
            None,
            "machine:reset",
        )
        .is_ok());
        assert!(String::from_utf8_lossy(&mock_reset.written)
            .starts_with("PUT /v1/machine:reset HTTP/1.1\r\n"));

        let mut mock_sid = MockStream::new(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}");
        let fake_sid = vec![b'P'; 0x80];
        assert!(send_rest_over_stream(
            &mut mock_sid,
            ("192.168.1.64", 80, "192.168.1.64"),
            "POST",
            "/v1/runners:sidplay",
            &fake_sid,
            None,
            "sidplay",
        )
        .is_ok());
        assert!(String::from_utf8_lossy(&mock_sid.written)
            .starts_with("POST /v1/runners:sidplay HTTP/1.1\r\n"));
    }

    #[test]
    fn rejects_header_injection_in_host_and_password() {
        let bad_host = U64Target {
            host: "127.0.0.1\r\nEvil: 1".into(),
            password: None,
            mode: U64Mode::RestRun,
        };
        assert!(deploy_prg(&bad_host, &[0x00, 0x10]).is_err());

        let bad_pw = U64Target {
            host: "127.0.0.1:80".into(),
            password: Some("ok\r\nX-Injected: yes".into()),
            mode: U64Mode::RestRun,
        };
        assert!(deploy_prg(&bad_pw, &[0x00, 0x10]).is_err());
    }
}

#[test]
fn bare_ipv6_uses_default_port() {
    assert_eq!(
        parse_host_port("::1", 64).unwrap(),
        ("::1".into(), 64, "[::1]:64".into())
    );
}
