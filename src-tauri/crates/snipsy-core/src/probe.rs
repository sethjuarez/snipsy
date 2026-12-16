//! Read-only readiness probes shared by the app's automation runner and the
//! CLI's live checks: is a program launchable, is a URL or port answering.
//! Nothing here launches a program or changes state.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::rules::CheckedWaitTarget;

/// A path as written in a launchApp action, relative to the project folder.
pub fn absolutize(project_dir: &Path, path: &str) -> PathBuf {
    let candidate = Path::new(path);
    if candidate.is_absolute() {
        candidate.to_path_buf()
    } else {
        project_dir.join(candidate)
    }
}

pub fn is_launchable(path: &Path) -> bool {
    if path.is_file() {
        return true;
    }
    cfg!(target_os = "macos")
        && path.is_dir()
        && path.extension().map(|ext| ext == "app").unwrap_or(false)
}

/// A path, or a bare program name looked up in the project folder and then on PATH.
pub fn find_program(project_dir: &Path, path: &str) -> Option<PathBuf> {
    let direct = absolutize(project_dir, path);
    if is_launchable(&direct) {
        return Some(direct);
    }
    let bare = !path.contains('/') && !path.contains('\\');
    if !bare {
        return None;
    }
    let search = std::env::var_os("PATH")?;
    let extensions: Vec<String> =
        if cfg!(target_os = "windows") && Path::new(path).extension().is_none() {
            std::env::var("PATHEXT")
                .unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".into())
                .split(';')
                .filter(|ext| !ext.is_empty())
                .map(str::to_string)
                .collect()
        } else {
            vec![String::new()]
        };
    for dir in std::env::split_paths(&search) {
        for ext in &extensions {
            let candidate = dir.join(format!("{path}{ext}"));
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}


pub fn probe_target(target: &CheckedWaitTarget, timeout: Duration) -> Result<(), String> {
    match target {
        CheckedWaitTarget::Port { host, port } => {
            use std::net::{TcpStream, ToSocketAddrs};
            let deadline = Instant::now() + timeout;
            // Name lookup can't be given a timeout, so it runs on its own thread
            // and the probe stops waiting for it at the deadline.
            let (sender, receiver) = std::sync::mpsc::channel();
            let lookup = (host.clone(), *port);
            std::thread::spawn(move || {
                let _ = sender.send(lookup.to_socket_addrs().map(Vec::from_iter));
            });
            let addresses = match receiver.recv_timeout(timeout) {
                Ok(result) => result.map_err(|e| format!("Couldn't resolve {host}: {e}"))?,
                Err(_) => return Err(format!("Looking up {host} took too long")),
            };
            let mut last = format!("{host} has no addresses");
            for address in addresses {
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    break;
                }
                match TcpStream::connect_timeout(&address, remaining) {
                    Ok(_) => return Ok(()),
                    Err(error) => last = error.to_string(),
                }
            }
            Err(last)
        }
        CheckedWaitTarget::Url { url } => http_probe(url, timeout),
    }
}

pub fn is_loopback_url(url: &str) -> bool {
    let Ok(parsed) = reqwest::Url::parse(url) else {
        return false;
    };
    let Some(host) = parsed.host_str() else {
        return false;
    };
    let host = host.trim_start_matches('[').trim_end_matches(']');
    match host.parse::<std::net::IpAddr>() {
        Ok(ip) => ip.is_loopback(),
        Err(_) => {
            host.eq_ignore_ascii_case("localhost")
                || host.to_ascii_lowercase().ends_with(".localhost")
        }
    }
}

pub fn error_chain(error: &dyn std::error::Error) -> String {
    let mut message = error.to_string();
    let mut source = error.source();
    while let Some(inner) = source {
        message.push_str(": ");
        message.push_str(&inner.to_string());
        source = inner.source();
    }
    message
}

/// GET the URL; any 2xx (after redirects) means ready. Local dev servers often
/// use self-signed certificates, so loopback hosts skip certificate checks.
pub fn http_probe(url: &str, timeout: Duration) -> Result<(), String> {
    let url = url.to_string();
    // reqwest's blocking client must not run inside the async runtime's context.
    std::thread::spawn(move || {
        if rustls::crypto::CryptoProvider::get_default().is_none() {
            let _ = rustls::crypto::ring::default_provider().install_default();
        }
        let loopback = is_loopback_url(&url);
        // The certificate exemption is only for loopback, so it must not follow a redirect elsewhere.
        let redirects = if loopback {
            reqwest::redirect::Policy::custom(|attempt| {
                if attempt.previous().len() >= 10 {
                    attempt.error("too many redirects")
                } else if is_loopback_url(attempt.url().as_str()) {
                    attempt.follow()
                } else {
                    attempt.error("a localhost check can't redirect to another host")
                }
            })
        } else {
            reqwest::redirect::Policy::limited(10)
        };
        let client = reqwest::blocking::Client::builder()
            .timeout(timeout)
            .redirect(redirects)
            .tls_danger_accept_invalid_certs(loopback)
            .build()
            .map_err(|error| error_chain(&error))?;
        let response = client
            .get(&url)
            .send()
            .map_err(|error| error_chain(&error))?;
        if response.status().is_success() {
            Ok(())
        } else {
            Err(format!("HTTP {}", response.status()))
        }
    })
    .join()
    .map_err(|_| "The URL check stopped unexpectedly.".to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_listening_port_is_ready_and_a_closed_one_is_not() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let open = CheckedWaitTarget::Port { host: "127.0.0.1".into(), port };
        assert!(probe_target(&open, Duration::from_secs(2)).is_ok());
        drop(listener);
        assert!(probe_target(&open, Duration::from_millis(500)).is_err());
    }

    #[test]
    fn a_local_http_server_answering_200_is_ready() {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut buffer = [0u8; 1024];
                let _ = stream.read(&mut buffer);
                let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok");
            }
        });
        let url = CheckedWaitTarget::Url { url: format!("http://127.0.0.1:{port}/") };
        assert_eq!(probe_target(&url, Duration::from_secs(5)), Ok(()));
    }

    #[test]
    fn programs_resolve_relative_to_the_project_and_missing_ones_do_not() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("tool.exe"), b"").unwrap();
        assert_eq!(find_program(dir.path(), "tool.exe"), Some(dir.path().join("tool.exe")));
        assert_eq!(find_program(dir.path(), "./missing/tool.exe"), None);
        assert_eq!(find_program(dir.path(), "definitely-not-a-real-program-xyz"), None);
    }

    #[test]
    fn only_loopback_hosts_count_as_loopback() {
        assert!(is_loopback_url("https://localhost:5173/"));
        assert!(is_loopback_url("http://[::1]/"));
        assert!(is_loopback_url("http://app.localhost/"));
        assert!(!is_loopback_url("https://example.com/"));
    }
}
