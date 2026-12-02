//! Protocol-aware outbound tunnels. Every hop runs its own TLS/authentication
//! handshake over the previous tunnel; only the first hop opens a TCP socket.
use super::hyper_client::{
    connect_direct, global_tls_connector, percent_decode_userinfo, send_tunnel_connect, ProxyStream,
};
use super::ProxyError;
use std::net::IpAddr;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

struct Hop {
    url: url::Url,
    host: String,
    port: u16,
    username: String,
    password: String,
}

impl Hop {
    fn parse(value: &str) -> Result<Self, ProxyError> {
        // Never embed the supplied URL in an error: it may contain credentials.
        let url = url::Url::parse(value.trim())
            .map_err(|e| ProxyError::ForwardFailed(format!("Invalid proxy URL: {e}")))?;
        if !matches!(url.scheme(), "http" | "https" | "socks5" | "socks5h") {
            return Err(ProxyError::ForwardFailed(
                "Unsupported proxy scheme; expected http, https, socks5 or socks5h".into(),
            ));
        }
        let host = url
            .host_str()
            .ok_or_else(|| ProxyError::ForwardFailed("Proxy URL has no host".into()))?
            .trim_start_matches('[')
            .trim_end_matches(']')
            .to_string();
        let port = url.port().unwrap_or(match url.scheme() {
            "https" => 443,
            "socks5" | "socks5h" => 1080,
            _ => 80,
        });
        let username = percent_decode_userinfo(url.username());
        let password = url
            .password()
            .map(percent_decode_userinfo)
            .unwrap_or_default();
        if url.scheme().starts_with("socks5") && (username.len() > 255 || password.len() > 255) {
            return Err(ProxyError::AuthError(
                "SOCKS5 credentials exceed 255 bytes".into(),
            ));
        }
        Ok(Self {
            url,
            host,
            port,
            username,
            password,
        })
    }
}

pub(super) async fn connect(
    hops: &[String],
    target_host: &str,
    target_port: u16,
) -> Result<ProxyStream, ProxyError> {
    connect_with_tls(hops, target_host, target_port, None).await
}

async fn connect_with_tls(
    hops: &[String],
    target_host: &str,
    target_port: u16,
    tls_connector: Option<&tokio_rustls::TlsConnector>,
) -> Result<ProxyStream, ProxyError> {
    // Validate every hop before opening a socket. An invalid later hop must not
    // silently disappear and leave the request on a shorter route.
    let hops = hops
        .iter()
        .map(|hop| Hop::parse(hop))
        .collect::<Result<Vec<_>, _>>()?;
    let Some(first) = hops.first() else {
        return Ok(ProxyStream::tcp(
            connect_direct(target_host, target_port).await?,
        ));
    };
    let mut stream = ProxyStream::tcp(connect_direct(&first.host, first.port).await?);
    for (index, hop) in hops.iter().enumerate() {
        if hop.url.scheme() == "https" {
            let name = rustls::pki_types::ServerName::try_from(hop.host.clone())
                .map_err(|e| ProxyError::ForwardFailed(format!("Invalid proxy TLS name: {e}")))?;
            let tls = tls_connector
                .unwrap_or_else(|| global_tls_connector())
                .connect(name, stream)
                .await
                .map_err(|e| {
                    ProxyError::ForwardFailed(format!("Proxy TLS handshake failed: {e}"))
                })?;
            stream = ProxyStream::Tls(Box::new(tls));
        }
        let (host, port) = hops
            .get(index + 1)
            .map(|next| (next.host.as_str(), next.port))
            .unwrap_or((target_host, target_port));
        if hop.url.scheme().starts_with("socks5") {
            socks5_handshake(&mut stream, hop, host, port).await?;
        } else {
            send_tunnel_connect(&mut stream, hop.url.as_str(), host, port).await?;
        }
    }
    Ok(stream)
}

async fn socks5_handshake(
    stream: &mut ProxyStream,
    hop: &Hop,
    host: &str,
    port: u16,
) -> Result<(), ProxyError> {
    // Offer exactly one method. Some authenticated endpoints reject a greeting
    // advertising both no-auth and username/password.
    let authenticated = !hop.username.is_empty() || !hop.password.is_empty();
    let method = if authenticated { 2 } else { 0 };
    stream.write_all(&[5, 1, method]).await.map_err(socks_io)?;
    stream.flush().await.map_err(socks_io)?;
    let mut selected = [0; 2];
    stream.read_exact(&mut selected).await.map_err(socks_io)?;
    if selected[0] != 5 {
        return Err(ProxyError::ForwardFailed(
            "Invalid SOCKS5 greeting version".into(),
        ));
    }
    if selected[1] != method {
        return Err(ProxyError::AuthError(
            "SOCKS5 proxy rejected the offered authentication method".into(),
        ));
    }
    if authenticated {
        let mut auth = vec![1, hop.username.len() as u8];
        auth.extend_from_slice(hop.username.as_bytes());
        auth.push(hop.password.len() as u8);
        auth.extend_from_slice(hop.password.as_bytes());
        stream.write_all(&auth).await.map_err(socks_io)?;
        stream.flush().await.map_err(socks_io)?;
        let mut reply = [0; 2];
        stream.read_exact(&mut reply).await.map_err(socks_io)?;
        if reply != [1, 0] {
            return Err(ProxyError::AuthError(
                "SOCKS5 username/password authentication failed".into(),
            ));
        }
    }
    let host = host.trim_start_matches('[').trim_end_matches(']');
    let literal = host.parse::<IpAddr>().ok();
    // socks5 resolves locally; socks5h sends the domain to the proxy.
    let ip = match (literal, hop.url.scheme()) {
        (Some(ip), _) => Some(ip),
        (None, "socks5") => Some(
            tokio::net::lookup_host((host, port))
                .await
                .map_err(|e| ProxyError::ForwardFailed(format!("SOCKS5 target DNS failed: {e}")))?
                .next()
                .ok_or_else(|| {
                    ProxyError::ForwardFailed("SOCKS5 target DNS returned no addresses".into())
                })?
                .ip(),
        ),
        _ => None,
    };
    let mut command = vec![5, 1, 0];
    match ip {
        Some(IpAddr::V4(ip)) => {
            command.push(1);
            command.extend_from_slice(&ip.octets());
        }
        Some(IpAddr::V6(ip)) => {
            command.push(4);
            command.extend_from_slice(&ip.octets());
        }
        None => {
            if host.is_empty() || host.len() > 255 {
                return Err(ProxyError::ForwardFailed(
                    "Invalid SOCKS5 target hostname length".into(),
                ));
            }
            command.extend_from_slice(&[3, host.len() as u8]);
            command.extend_from_slice(host.as_bytes());
        }
    }
    command.extend_from_slice(&port.to_be_bytes());
    stream.write_all(&command).await.map_err(socks_io)?;
    stream.flush().await.map_err(socks_io)?;
    let mut reply = [0; 4];
    stream.read_exact(&mut reply).await.map_err(socks_io)?;
    if reply[0] != 5 || reply[2] != 0 {
        return Err(ProxyError::ForwardFailed(
            "Invalid SOCKS5 CONNECT reply".into(),
        ));
    }
    if reply[1] != 0 {
        return Err(ProxyError::ForwardFailed(format!(
            "SOCKS5 CONNECT rejected (code {})",
            reply[1]
        )));
    }
    let bytes = match reply[3] {
        1 => 6,
        4 => 18,
        3 => stream.read_u8().await.map_err(socks_io)? as usize + 2,
        _ => {
            return Err(ProxyError::ForwardFailed(
                "Invalid SOCKS5 reply address type".into(),
            ))
        }
    };
    stream
        .read_exact(&mut vec![0; bytes])
        .await
        .map_err(socks_io)?;
    Ok(())
}

fn socks_io(error: std::io::Error) -> ProxyError {
    ProxyError::ForwardFailed(format!("SOCKS5 handshake failed: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proxy::hyper_client::transport_tests::{Protocol, TestProxy};
    use crate::proxy::upstream_pool::test_support::{tls_client_config, Reply, TestServer};

    #[tokio::test]
    async fn tls_is_negotiated_at_every_https_hop_and_then_at_target() {
        let upstream = TestServer::start_tls(|_| {
            let mut reply = Reply::fixed(b"tls-chain".to_vec());
            reply.after = crate::proxy::upstream_pool::test_support::AfterReply::Close;
            reply
        })
        .await;
        let first =
            TestProxy::start_with_tls(Protocol::Http, Some(("user@corp", "p:ss")), true).await;
        let second =
            TestProxy::start_with_tls(Protocol::Http, Some(("user@corp", "p:ss")), true).await;
        let connector = tokio_rustls::TlsConnector::from(tls_client_config());
        let stream = tokio::time::timeout(
            std::time::Duration::from_secs(3),
            connect_with_tls(
                &[first.url.clone(), second.url.clone()],
                "127.0.0.1",
                upstream.port(),
                Some(&connector),
            ),
        )
        .await
        .unwrap()
        .unwrap();
        let name = rustls::pki_types::ServerName::try_from("127.0.0.1").unwrap();
        let mut stream = connector.connect(name, stream).await.unwrap();
        stream
            .write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
            .await
            .unwrap();
        let mut response = Vec::new();
        tokio::time::timeout(
            std::time::Duration::from_secs(3),
            stream.read_to_end(&mut response),
        )
        .await
        .unwrap()
        .unwrap();
        assert!(response.ends_with(b"tls-chain"));
        assert_eq!(
            first.targets.lock().unwrap()[0].1,
            url::Url::parse(&second.url).unwrap().port().unwrap()
        );
        assert_eq!(second.targets.lock().unwrap()[0].1, upstream.port());
    }

    #[tokio::test]
    async fn socks5_dns_modes_and_ipv6_are_encoded_correctly() {
        for (scheme, host, expected_atyp) in [
            ("socks5", "localhost", 0),
            ("socks5h", "unresolvable.example.invalid", 3),
            ("socks5h", "[::1]", 4),
        ] {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let hop =
                Hop::parse(&format!("{scheme}://{}", listener.local_addr().unwrap())).unwrap();
            let server = tokio::spawn(async move {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut greeting = [0; 3];
                stream.read_exact(&mut greeting).await.unwrap();
                assert_eq!(greeting, [5, 1, 0]);
                stream.write_all(&[5, 0]).await.unwrap();
                let mut request = [0; 4];
                stream.read_exact(&mut request).await.unwrap();
                let atyp = request[3];
                let count = match atyp {
                    1 => 4,
                    4 => 16,
                    3 => stream.read_u8().await.unwrap() as usize,
                    _ => panic!("bad ATYP"),
                };
                let mut address = vec![0; count];
                stream.read_exact(&mut address).await.unwrap();
                assert_eq!(stream.read_u16().await.unwrap(), 443);
                stream
                    .write_all(&[5, 0, 0, 1, 127, 0, 0, 1, 0, 0])
                    .await
                    .unwrap();
                (atyp, address)
            });
            let mut stream = ProxyStream::tcp(connect_direct(&hop.host, hop.port).await.unwrap());
            socks5_handshake(&mut stream, &hop, host, 443)
                .await
                .unwrap();
            let (atyp, address) = server.await.unwrap();
            if expected_atyp == 0 {
                assert!(matches!(atyp, 1 | 4));
            } else {
                assert_eq!(atyp, expected_atyp);
            }
            if atyp == 3 {
                assert_eq!(address, host.as_bytes());
            }
        }
    }

    #[tokio::test]
    async fn socks_rejects_bad_authentication_and_truncated_reply_without_leaking_credentials() {
        for reply in [vec![1, 1], vec![2, 0], vec![1]] {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let proxy = format!(
                "socks5h://test-user:test-password@{}",
                listener.local_addr().unwrap()
            );
            let server = tokio::spawn(async move {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut greeting = [0; 3];
                stream.read_exact(&mut greeting).await.unwrap();
                assert_eq!(greeting, [5, 1, 2]);
                stream.write_all(&[5, 2]).await.unwrap();
                assert_eq!(stream.read_u8().await.unwrap(), 1);
                let len = stream.read_u8().await.unwrap();
                stream.read_exact(&mut vec![0; len as usize]).await.unwrap();
                let len = stream.read_u8().await.unwrap();
                stream.read_exact(&mut vec![0; len as usize]).await.unwrap();
                stream.write_all(&reply).await.unwrap();
            });
            let result = connect(&[proxy], "unresolvable.example.invalid", 443).await;
            let error = result
                .err()
                .expect("invalid authentication reply must fail")
                .to_string();
            assert!(!error.contains("test-user"));
            assert!(!error.contains("test-password"));
            server.await.unwrap();
        }
    }

    #[tokio::test]
    async fn invalid_later_hop_is_rejected_before_dialing_the_first() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let first = format!("http://{}", listener.local_addr().unwrap());
        assert!(connect(
            &[first, "ftp://localhost:21".into()],
            "unresolvable.example.invalid",
            443
        )
        .await
        .is_err());
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(20), listener.accept())
                .await
                .is_err()
        );
    }

    #[test]
    fn invalid_hops_are_rejected_and_credentials_decoded() {
        assert!(Hop::parse("ftp://localhost:21").is_err());
        let long = format!("socks5://{}:p@localhost", "a".repeat(256));
        assert!(matches!(Hop::parse(&long), Err(ProxyError::AuthError(_))));
        let hop = Hop::parse("socks5://user%40corp:p%3Ass@localhost").unwrap();
        assert_eq!(hop.username, "user@corp");
        assert_eq!(hop.password, "p:ss");
        assert_eq!(hop.port, 1080);
    }
}
