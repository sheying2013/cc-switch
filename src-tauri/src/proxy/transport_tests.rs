//! Local wire-level regression tests for the outbound proxy transport.
use super::*;
use crate::proxy::upstream_pool::test_support::{Reply, TestServer};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

trait TestIo: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send {}
impl<T: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send> TestIo for T {}

#[derive(Clone, Copy)]
pub(crate) enum Protocol {
    Http,
    Socks,
}

pub(crate) struct TestProxy {
    pub(crate) url: String,
    pub(crate) targets: Arc<Mutex<Vec<(String, u16)>>>,
    task: tokio::task::JoinHandle<()>,
}
impl Drop for TestProxy {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl TestProxy {
    pub(crate) async fn start(protocol: Protocol, auth: Option<(&str, &str)>) -> Self {
        Self::start_with_tls(protocol, auth, false).await
    }

    pub(crate) async fn start_with_tls(
        protocol: Protocol,
        auth: Option<(&str, &str)>,
        tls: bool,
    ) -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let targets = Arc::new(Mutex::new(Vec::new()));
        let captured = targets.clone();
        let auth = auth.map(|(user, pass)| (user.to_string(), pass.to_string()));
        let scheme = match protocol {
            Protocol::Http if tls => "https",
            Protocol::Http => "http",
            Protocol::Socks => "socks5h",
        };
        let acceptor = tls.then(|| {
            tokio_rustls::TlsAcceptor::from(
                crate::proxy::upstream_pool::test_support::tls_server_config(),
            )
        });
        let userinfo = if auth.is_some() {
            "user%40corp:p%3Ass@"
        } else {
            ""
        };
        let task = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let targets = captured.clone();
                let auth = auth.clone();
                let acceptor = acceptor.clone();
                tokio::spawn(async move {
                    let mut stream: Box<dyn TestIo> = if let Some(acceptor) = acceptor {
                        Box::new(acceptor.accept(stream).await.expect("proxy TLS handshake"))
                    } else {
                        Box::new(stream)
                    };
                    let target = match protocol {
                        Protocol::Socks => {
                            let mut greeting = [0; 2];
                            stream.read_exact(&mut greeting).await.unwrap();
                            assert_eq!(greeting[0], 5, "SOCKS port received another protocol");
                            let mut methods = vec![0; greeting[1] as usize];
                            stream.read_exact(&mut methods).await.unwrap();
                            let method = if auth.is_some() { 2 } else { 0 };
                            assert!(methods.contains(&method));
                            stream.write_all(&[5, method]).await.unwrap();
                            if let Some((user, pass)) = auth {
                                assert_eq!(stream.read_u8().await.unwrap(), 1);
                                let len = stream.read_u8().await.unwrap() as usize;
                                let mut actual_user = vec![0; len];
                                stream.read_exact(&mut actual_user).await.unwrap();
                                let len = stream.read_u8().await.unwrap() as usize;
                                let mut actual_pass = vec![0; len];
                                stream.read_exact(&mut actual_pass).await.unwrap();
                                assert_eq!(actual_user, user.as_bytes());
                                assert_eq!(actual_pass, pass.as_bytes());
                                stream.write_all(&[1, 0]).await.unwrap();
                            }
                            let mut command = [0; 4];
                            stream.read_exact(&mut command).await.unwrap();
                            assert_eq!(&command[..3], &[5, 1, 0]);
                            let host = match command[3] {
                                1 => {
                                    let mut ip = [0; 4];
                                    stream.read_exact(&mut ip).await.unwrap();
                                    std::net::Ipv4Addr::from(ip).to_string()
                                }
                                4 => {
                                    let mut ip = [0; 16];
                                    stream.read_exact(&mut ip).await.unwrap();
                                    std::net::Ipv6Addr::from(ip).to_string()
                                }
                                3 => {
                                    let len = stream.read_u8().await.unwrap() as usize;
                                    let mut host = vec![0; len];
                                    stream.read_exact(&mut host).await.unwrap();
                                    String::from_utf8(host).unwrap()
                                }
                                other => panic!("unexpected SOCKS address type {other}"),
                            };
                            (host, stream.read_u16().await.unwrap())
                        }
                        Protocol::Http => {
                            let mut head = Vec::new();
                            while !head.ends_with(b"\r\n\r\n") {
                                head.push(stream.read_u8().await.unwrap());
                                assert!(head.len() < 16384);
                            }
                            let head = String::from_utf8(head).unwrap();
                            if let Some((user, pass)) = auth {
                                use base64::Engine;
                                let expected = base64::engine::general_purpose::STANDARD
                                    .encode(format!("{user}:{pass}"));
                                assert!(head.contains(&format!(
                                    "Proxy-Authorization: Basic {expected}\r\n"
                                )));
                            }
                            let authority = head
                                .lines()
                                .next()
                                .unwrap()
                                .strip_prefix("CONNECT ")
                                .unwrap()
                                .split_whitespace()
                                .next()
                                .unwrap();
                            let uri: http::Uri = format!("http://{authority}/").parse().unwrap();
                            (uri.host().unwrap().to_string(), uri.port_u16().unwrap())
                        }
                    };
                    targets.lock().unwrap().push(target.clone());
                    let dial_host = if target.0 == "upstream.invalid" {
                        "127.0.0.1"
                    } else {
                        target.0.as_str()
                    };
                    let mut upstream = tokio::net::TcpStream::connect((dial_host, target.1))
                        .await
                        .unwrap();
                    match protocol {
                        Protocol::Socks => stream
                            .write_all(&[5, 0, 0, 1, 127, 0, 0, 1, 0, 0])
                            .await
                            .unwrap(),
                        Protocol::Http => stream
                            .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
                            .await
                            .unwrap(),
                    }
                    let _ = tokio::io::copy_bidirectional(&mut stream, &mut upstream).await;
                });
            }
        });
        Self {
            url: format!("{scheme}://{userinfo}127.0.0.1:{port}"),
            targets,
            task,
        }
    }
}

async fn send(
    url: &str,
    proxy: Option<&str>,
    front: Option<&str>,
    cases: bool,
) -> Result<ProxyResponse, ProxyError> {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let uri: http::Uri = url.parse().unwrap();
    let mut headers = http::HeaderMap::new();
    headers.insert(
        http::header::HOST,
        uri.authority().unwrap().as_str().parse().unwrap(),
    );
    headers.insert("x-probe", "preserved".parse().unwrap());
    let mut extensions = http::Extensions::new();
    if cases {
        extensions.insert(OriginalHeaderCases {
            cases: vec![("x-probe".into(), b"X-PrObE".to_vec())],
        });
    }
    send_request(
        uri,
        "local transport regression",
        http::Method::POST,
        headers,
        extensions,
        b"{}".to_vec(),
        std::time::Duration::from_secs(3),
        proxy,
        front,
    )
    .await
}

#[tokio::test]
async fn socks_authenticated_request_preserves_headers_and_reuses_tunnel() {
    let upstream = TestServer::start(|r| Reply::fixed(r.bytes.clone())).await;
    let proxy = TestProxy::start(Protocol::Socks, Some(("user@corp", "p:ss"))).await;
    for _ in 0..2 {
        let response = send(&upstream.url(), Some(&proxy.url), None, true)
            .await
            .expect("SOCKS request");
        let body = response.bytes_with_limit(4096).await.unwrap();
        assert!(String::from_utf8_lossy(&body).contains("X-PrObE: preserved\r\n"));
    }
    assert_eq!(
        proxy.targets.lock().unwrap().len(),
        1,
        "reuse same SOCKS tunnel"
    );
}

#[tokio::test]
async fn proxy_is_not_bypassed_without_original_header_cases() {
    let upstream = TestServer::start(|_| Reply::fixed(b"ok".to_vec())).await;
    let proxy = TestProxy::start(Protocol::Http, None).await;
    let response = send(&upstream.url(), Some(&proxy.url), None, false)
        .await
        .unwrap();
    assert_eq!(
        response.bytes_with_limit(1024).await.unwrap().as_ref(),
        b"ok"
    );
    assert_eq!(
        proxy.targets.lock().unwrap().len(),
        1,
        "must not connect directly"
    );
}

#[tokio::test]
async fn failed_proxy_without_header_cases_never_falls_back_to_direct() {
    let upstream = TestServer::start(|_| Reply::fixed(b"direct leak".to_vec())).await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let proxy = format!("http://{}", listener.local_addr().unwrap());
    drop(listener);
    assert!(send(&upstream.url(), Some(&proxy), None, false)
        .await
        .is_err());
    assert!(
        upstream.requests().is_empty(),
        "failed proxy must fail closed"
    );
}

#[tokio::test]
async fn socks_to_http_and_socks_to_socks_chains_work() {
    for protocol in [Protocol::Http, Protocol::Socks] {
        let upstream = TestServer::start(|_| Reply::fixed(b"mixed".to_vec())).await;
        let front = TestProxy::start(Protocol::Socks, None).await;
        let provider = TestProxy::start(protocol, Some(("user@corp", "p:ss"))).await;
        let response = send(
            &upstream.url(),
            Some(&provider.url),
            Some(&front.url),
            false,
        )
        .await
        .unwrap();
        assert_eq!(
            response.bytes_with_limit(1024).await.unwrap().as_ref(),
            b"mixed"
        );
        assert_eq!(
            front.targets.lock().unwrap()[0].1,
            url::Url::parse(&provider.url).unwrap().port().unwrap()
        );
        assert_eq!(provider.targets.lock().unwrap()[0].1, upstream.port());
    }
}

#[tokio::test]
async fn probe_times_out_during_handshake_and_rejects_http_error() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let hop = format!("socks5h://{}", listener.local_addr().unwrap());
    let result = probe_proxy_chain(
        &[hop],
        "http://never-resolve.invalid/",
        std::time::Duration::from_millis(100),
    )
    .await;
    assert!(matches!(result, Err(ProxyError::Timeout(_))));
    let upstream = TestServer::start(|_| {
        let mut reply = Reply::fixed(Vec::new());
        reply.status_line = "HTTP/1.1 502 Bad Gateway";
        reply
    })
    .await;
    let proxy = TestProxy::start(Protocol::Http, None).await;
    assert!(probe_proxy_chain(
        std::slice::from_ref(&proxy.url),
        &upstream.url(),
        std::time::Duration::from_secs(2)
    )
    .await
    .is_err());
}

#[tokio::test]
async fn different_proxy_chains_do_not_share_pooled_connections() {
    let upstream = TestServer::start(|_| Reply::fixed(b"isolated".to_vec())).await;
    let provider = TestProxy::start(Protocol::Socks, None).await;
    let front_a = TestProxy::start(Protocol::Http, None).await;
    let front_b = TestProxy::start(Protocol::Http, None).await;
    for front in [&front_a.url, &front_b.url, &front_a.url] {
        let response = send(&upstream.url(), Some(&provider.url), Some(front), false)
            .await
            .unwrap();
        response.bytes_with_limit(1024).await.unwrap();
    }
    assert_eq!(front_a.targets.lock().unwrap().len(), 1);
    assert_eq!(front_b.targets.lock().unwrap().len(), 1);
    assert_eq!(provider.targets.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn connect_headers_do_not_consume_tunnel_payload() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let proxy = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut request = Vec::new();
        while !request.ends_with(b"\r\n\r\n") {
            request.push(socket.read_u8().await.unwrap());
        }
        socket
            .write_all(b"HTTP/1.1 200 OK\r\n\r\nTUNNEL-BANNER")
            .await
            .unwrap();
    });
    let mut stream = connect_via_proxy(&proxy, "api.example.invalid", 443)
        .await
        .unwrap();
    let mut banner = [0; 13];
    stream.read_exact(&mut banner).await.unwrap();
    assert_eq!(&banner, b"TUNNEL-BANNER");
    server.await.unwrap();
}

#[tokio::test]
async fn mixed_chain_connects_front_then_provider_then_target() {
    let upstream = TestServer::start(|_| Reply::fixed(b"chain".to_vec())).await;
    let provider = TestProxy::start(Protocol::Socks, Some(("user@corp", "p:ss"))).await;
    let front = TestProxy::start(Protocol::Http, Some(("user@corp", "p:ss"))).await;
    let response = send(&upstream.url(), Some(&provider.url), Some(&front.url), true)
        .await
        .unwrap();
    assert_eq!(
        response.bytes_with_limit(1024).await.unwrap().as_ref(),
        b"chain"
    );
    let provider_url = url::Url::parse(&provider.url).unwrap();
    assert_eq!(
        front.targets.lock().unwrap()[0].1,
        provider_url.port().unwrap()
    );
    assert_eq!(provider.targets.lock().unwrap()[0].1, upstream.port());
}
