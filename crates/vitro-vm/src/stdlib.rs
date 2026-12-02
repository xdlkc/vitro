use std::fmt::Write as _;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::Duration;

use vitro_syntax::Span;

use crate::error::{RuntimeError, RuntimeErrorKind};

const SHA256_K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

const SHA256_H0: [u32; 8] = [
    0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
];

/// Computes the standard FIPS 180-4 SHA-256 digest as a 64-character lowercase hex string.
pub fn sha256_hex(input: &[u8]) -> String {
    let mut state = SHA256_H0;

    let bit_len = (input.len() as u64).wrapping_mul(8);
    let mut padded = Vec::with_capacity(input.len() + 64);
    padded.extend_from_slice(input);
    padded.push(0x80);
    while (padded.len() % 64) != 56 {
        padded.push(0x00);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    let (chunks, _) = padded.as_chunks::<64>();
    for chunk in chunks {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = state;

        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(SHA256_K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }

        state[0] = state[0].wrapping_add(a);
        state[1] = state[1].wrapping_add(b);
        state[2] = state[2].wrapping_add(c);
        state[3] = state[3].wrapping_add(d);
        state[4] = state[4].wrapping_add(e);
        state[5] = state[5].wrapping_add(f);
        state[6] = state[6].wrapping_add(g);
        state[7] = state[7].wrapping_add(h);
    }

    let mut out = String::with_capacity(64);
    for word in state {
        let _ = write!(out, "{word:08x}");
    }
    out
}

pub fn is_builtin_cap_method(cap: &str, method: &str) -> bool {
    matches!(
        (cap, method),
        ("io", "println")
            | ("sys_clock", "now_ms")
            | ("fs", "read_text" | "write_text" | "exists")
            | ("log", "info" | "warn")
            | ("json", "stringify_str" | "stringify_int" | "pair" | "object" | "parse_object" | "get_str" | "get_int")
            | ("http", "get" | "respond_once" | "serve")
            | ("env", "args" | "get")
            | ("hash", "sha256")
            | ("task", "sleep_ms" | "spawn" | "parallel_map")
    )
}

pub fn read_http_request(stream: &mut TcpStream) -> (String, String) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));

    let mut req_buf = Vec::new();
    let mut chunk = [0u8; 1024];
    loop {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                req_buf.extend_from_slice(&chunk[..n]);
                if req_buf.windows(4).any(|w| w == b"\r\n\r\n")
                    || req_buf.windows(2).any(|w| w == b"\n\n")
                {
                    break;
                }
            }
            Err(_) => break,
        }
    }

    let req_text = String::from_utf8_lossy(&req_buf);
    let first_line = req_text.lines().next().unwrap_or("").trim();
    let mut parts = first_line.split_whitespace();
    let method = parts.next().unwrap_or("").to_string();
    let path = parts.next().unwrap_or("/").to_string();
    (method, path)
}

pub fn write_http_response(stream: &mut TcpStream, body: &str) -> Result<(), String> {
    let resp = format!(
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream
        .write_all(resp.as_bytes())
        .map_err(|e| format!("failed writing HTTP response: {e}"))?;
    let _ = stream.flush();
    Ok(())
}

/// Accepts up to `max_requests` TCP connections and handles each concurrently on its own OS thread,
/// joining all worker threads before returning the served request count.
pub fn serve_http_concurrent<F, H>(
    port: i64,
    max_requests: i64,
    span: Span,
    mut make_worker: F,
) -> Result<Result<i64, String>, RuntimeError>
where
    F: FnMut() -> H,
    H: FnOnce(String, String) -> Result<String, RuntimeError> + Send + 'static,
{
    if !(1..=65535).contains(&port) {
        return Ok(Err(format!("invalid port {port} (must be 1..=65535)")));
    }
    if max_requests < 0 {
        return Ok(Err(format!(
            "invalid max_requests {max_requests} (must be >= 0)"
        )));
    }

    let listener = match TcpListener::bind(("127.0.0.1", port as u16)) {
        Ok(l) => l,
        Err(e) => {
            return Ok(Err(format!("failed to bind 127.0.0.1:{port}: {e}")));
        }
    };

    let mut handles: Vec<std::thread::JoinHandle<Result<Result<(), String>, RuntimeError>>> =
        Vec::with_capacity(max_requests as usize);
    for _ in 0..max_requests {
        let (mut stream, _) = match listener.accept() {
            Ok(conn) => conn,
            Err(e) => {
                drop(listener);
                for h in handles {
                    let _ = h.join();
                }
                return Ok(Err(format!("accept failed on port {port}: {e}")));
            }
        };
        let worker = make_worker();
        let handle = std::thread::spawn(move || -> Result<Result<(), String>, RuntimeError> {
            let (method, path) = read_http_request(&mut stream);
            let body = worker(method, path)?;
            Ok(write_http_response(&mut stream, &body))
        });
        handles.push(handle);
    }
    drop(listener);

    let mut served = 0i64;
    let mut first_runtime_err: Option<RuntimeError> = None;
    let mut first_io_err: Option<String> = None;

    for handle in handles {
        match handle.join() {
            Ok(Ok(Ok(()))) => {
                served += 1;
            }
            Ok(Ok(Err(io_err))) => {
                if first_io_err.is_none() {
                    first_io_err = Some(io_err);
                }
            }
            Ok(Err(rt_err)) => {
                if first_runtime_err.is_none() {
                    first_runtime_err = Some(rt_err);
                }
            }
            Err(_) => {
                if first_runtime_err.is_none() {
                    first_runtime_err = Some(RuntimeError::with_span(
                        RuntimeErrorKind::ControlFlowError,
                        "http.serve worker thread panicked",
                        span,
                    ));
                }
            }
        }
    }

    if let Some(err) = first_runtime_err {
        return Err(err);
    }
    if let Some(io_err) = first_io_err {
        return Ok(Err(io_err));
    }

    Ok(Ok(served))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_matches_fips_180_4_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            sha256_hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
    }
}
