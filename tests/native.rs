use super::*;
#[test]
fn blocks_private_reserved_and_mapped_addresses() {
    for ip in [
        "127.0.0.1",
        "10.0.0.1",
        "169.254.169.254",
        "100.64.0.1",
        "192.168.1.1",
        "198.18.0.1",
        "::1",
        "::ffff:8.8.8.8",
        "fc00::1",
        "2001:db8::1",
    ] {
        assert!(!public(ip.parse().unwrap()), "{ip}");
    }
    for ip in ["8.8.8.8", "1.1.1.1", "2606:4700:4700::1111"] {
        assert!(public(ip.parse().unwrap()));
    }
}
#[test]
fn validates_urls_and_strips_transport_credentials() {
    for url in [
        "file:///secret",
        "https://user:pass@example.com",
        "http://127.1",
        "http://[::1]/",
        "http://localhost/",
    ] {
        assert!(destination(url).is_err(), "{url}");
    }
    let mut h = HeaderMap::new();
    h.insert(CONNECTION, "x-secret".parse().unwrap());
    h.insert("x-secret", "hidden".parse().unwrap());
    h.insert(TOKEN_HEADER, "secret".parse().unwrap());
    h.insert(COOKIE, "a=b".parse().unwrap());
    h.insert(AUTHORIZATION, "Bearer api".parse().unwrap());
    let h = clean_headers(&h, &Protocol::new("loopback").unwrap());
    assert_eq!(h.len(), 1);
    assert!(h.contains_key(AUTHORIZATION));
}
#[test]
fn explicit_request_headers_preserve_client_choices_without_cookie_or_token_override() {
    let protocol = Protocol::new("loopback").unwrap();
    let mut incoming = HeaderMap::new();
    incoming.insert(ORIGIN, "https://consumer.example".parse().unwrap());
    incoming.insert(&protocol.request_headers, "%7B%22user-agent%22%3A%22Chosen%20client%22%2C%22origin%22%3A%22https%3A%2F%2Fsource.example%22%2C%22referer%22%3A%22https%3A%2F%2Fsource.example%2Fpost%22%7D".parse().unwrap());
    let mut clean = clean_headers(&incoming, &protocol);
    apply_request_headers(&incoming, &mut clean, &protocol).unwrap();
    assert_eq!(clean[USER_AGENT], "Chosen client");
    assert_eq!(clean[ORIGIN], "https://source.example");
    assert_eq!(clean[REFERER], "https://source.example/post");
    assert!(!clean.contains_key(&protocol.request_headers));
    for encoded in ["%7B%22cookie%22%3A%22secret%22%7D", "%7B%22host%22%3A%22localhost%22%7D", "%7B%22x-loopback-proxy-token%22%3A%22secret%22%7D", "null", "[]", "%7B%22accept%22%3A42%7D", "%7B"] {
        incoming.insert(&protocol.request_headers, encoded.parse().unwrap());
        assert!(apply_request_headers(&incoming, &mut HeaderMap::new(), &protocol).is_err(), "{encoded}");
    }
}
#[test]
fn lifecycle_binds_only_loopback_and_releases_port() {
    let id = start(
        "https://consumer.example".into(),
        "a".repeat(64),
        Protocol::new("loopback").unwrap(),
        None,
    )
    .unwrap();
    let port = servers().lock().unwrap()[&id].port;
    assert!(std::net::TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, port)).is_ok());
    stop(id);
    assert!(std::net::TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, port)).is_err());
}
#[test]
fn real_http_checks_origin_authentication_preflight_and_request_limits() {
    use std::io::{Read, Write};
    let id = start(
        "https://consumer.example".into(),
        "a".repeat(64),
        Protocol::new("loopback").unwrap(),
        None,
    )
    .unwrap();
    let port = servers().lock().unwrap()[&id].port;
    let send = |method: &str, origin: &str, headers: &str, query: &str| {
        let mut socket =
            std::net::TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, port)).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        write!(socket, "{method} /fetch?url={query} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: {origin}\r\nConnection: close\r\n{headers}\r\n").unwrap();
        let mut response = String::new();
        socket.read_to_string(&mut response).unwrap();
        response
    };
    let missing = send(
        "GET",
        "https://consumer.example",
        "",
        "https%3A%2F%2Fexample.com",
    );
    assert!(missing.starts_with("HTTP/1.1 401"), "{missing}");
    assert!(missing.contains("access-control-allow-origin: https://consumer.example"));
    let denied = send(
        "GET",
        "https://evil.example",
        "",
        "https%3A%2F%2Fexample.com",
    );
    assert!(denied.starts_with("HTTP/1.1 403"));
    assert!(!denied.contains("access-control-allow-origin"));
    let preflight = send("OPTIONS", "https://consumer.example", "Access-Control-Request-Method: POST\r\nAccess-Control-Request-Headers: x-loopback-proxy-token,content-type\r\n", "https%3A%2F%2Fexample.com");
    assert!(preflight.starts_with("HTTP/1.1 204"), "{preflight}");
    let auth = format!("{TOKEN_HEADER}: {}\r\n", "a".repeat(64));
    assert!(send(
        "GET",
        "https://consumer.example",
        &auth,
        "http%3A%2F%2F127.0.0.1"
    )
    .starts_with("HTTP/1.1 403"));
    assert!(send(
        "POST",
        "https://consumer.example",
        &format!("{auth}Content-Length: 262145\r\n"),
        "https%3A%2F%2Fexample.com"
    )
    .starts_with("HTTP/1.1 413"));
    stop(id);
}
