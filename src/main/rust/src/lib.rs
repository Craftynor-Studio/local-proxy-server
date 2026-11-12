//! Generic loopback HTTP forwarding. Cookie access is delegated to a document-scoped native authority.
use bytes::Bytes;
use futures_util::StreamExt;
use http_body_util::{combinators::UnsyncBoxBody, BodyExt, Full, Limited};
use hyper::{
    body::{Frame, Incoming},
    header::*,
    service::service_fn,
    Method, Request, Response, StatusCode,
};
use hyper_util::rt::{TokioIo, TokioTimer};
use jni::{
    objects::{GlobalRef, JClass, JObject, JString, JValue},
    sys::{jlong, jstring},
    JNIEnv, JavaVM,
};
use std::{
    collections::HashMap,
    convert::Infallible,
    error::Error,
    net::{IpAddr, TcpListener},
    sync::{
        atomic::{AtomicI64, Ordering},
        Arc, Mutex, OnceLock,
    },
    time::Duration,
};
use tokio::{
    sync::{oneshot, Semaphore},
    task::JoinSet,
    time::{timeout, Instant},
};

type BoxError = Box<dyn Error + Send + Sync>;
type Body = UnsyncBoxBody<Bytes, BoxError>;
const REQUEST_LIMIT: usize = 256 * 1024;
const RESPONSE_LIMIT: usize = 8 * 1024 * 1024;
const BUDGET: Duration = Duration::from_secs(20);
#[cfg(test)]
const TOKEN_HEADER: &str = "x-loopback-proxy-token";
#[derive(Clone)]
struct Protocol {
    token: HeaderName,
    cookie_platform: HeaderName,
    error: HeaderName,
    upstream_url: HeaderName,
}
impl Protocol {
    fn new(namespace: &str) -> Result<Self, BoxError> {
        if namespace.is_empty()
            || namespace.len() > 48
            || !namespace
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        {
            return Err("Invalid header namespace".into());
        }
        let header = |suffix| HeaderName::from_bytes(format!("x-{namespace}-{suffix}").as_bytes());
        Ok(Self {
            token: header("proxy-token")?,
            cookie_platform: header("cookie-platform")?,
            error: header("proxy-error")?,
            upstream_url: header("upstream-url")?,
        })
    }
}

struct NativeCookieProvider {
    vm: JavaVM,
    object: GlobalRef,
}
impl NativeCookieProvider {
    fn cookies(
        &self,
        origin: &str,
        platform: &str,
        url: &str,
        method: &str,
    ) -> Result<String, BoxError> {
        let mut env = self.vm.attach_current_thread()?;
        let a = env.new_string(origin)?;
        let b = env.new_string(platform)?;
        let c = env.new_string(url)?;
        let d = env.new_string(method)?;
        let reply=env.call_method(self.object.as_obj(), "cookies",
            "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
            &[JValue::Object(a.as_ref()),JValue::Object(b.as_ref()),JValue::Object(c.as_ref()),JValue::Object(d.as_ref())])?.l()?;
        if reply.is_null() {
            return Err("Cookie access denied".into());
        }
        let value = JString::from(reply);
        let cookies = env.get_string(&value)?.into();
        Ok(cookies)
    }
}
struct Server {
    port: u16,
    stop: oneshot::Sender<()>,
    thread: std::thread::JoinHandle<()>,
}
static SERVERS: OnceLock<Mutex<HashMap<i64, Server>>> = OnceLock::new();
static NEXT_ID: AtomicI64 = AtomicI64::new(1);
fn servers() -> &'static Mutex<HashMap<i64, Server>> {
    SERVERS.get_or_init(Default::default)
}

// Reject non-public destinations at the resolver used by the actual connection, including redirects.
fn public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            let [a, b, c, _] = ip.octets();
            !(a == 0
                || a == 10
                || a == 127
                || a >= 224
                || (a == 100 && (64..=127).contains(&b))
                || (a == 169 && b == 254)
                || (a == 172 && (16..=31).contains(&b))
                || (a == 192 && (b == 168 || b == 0 || b == 2 || (b == 88 && c == 99)))
                || (a == 198 && (b == 18 || b == 19 || (b == 51 && c == 100)))
                || (a == 203 && b == 0 && c == 113))
        }
        IpAddr::V6(ip) => {
            let s = ip.segments();
            // Public global unicast only; exclude transition, documentation and special-purpose ranges.
            (s[0] & 0xe000) == 0x2000
                && !(s[0] == 0x2001 && (s[1] < 0x200 || s[1] == 0xdb8))
                && s[0] != 0x2002
                && !(s[0] == 0x3fff && s[1] < 0x1000)
        }
    }
}
#[derive(Debug)]
struct PublicDns;
impl reqwest::dns::Resolve for PublicDns {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        Box::pin(async move {
            let addresses: Vec<_> = tokio::net::lookup_host((name.as_str(), 0)).await?.collect();
            if addresses.is_empty() || addresses.iter().any(|a| !public(a.ip())) {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "Non-public destination",
                )
                .into());
            }
            Ok(Box::new(addresses.into_iter()) as reqwest::dns::Addrs)
        })
    }
}
fn destination(url: &str) -> Result<reqwest::Url, &'static str> {
    let url = reqwest::Url::parse(url).map_err(|_| "Invalid destination URL")?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
    {
        return Err("Unsupported destination URL");
    }
    let host = url.host_str().ok_or("Missing destination host")?;
    if host.eq_ignore_ascii_case("localhost")
        || host.ends_with(".localhost")
        || host.ends_with(".local")
    {
        return Err("Non-public destination");
    }
    if let Ok(ip) = host.trim_matches(['[', ']']).parse::<IpAddr>() {
        if !public(ip) {
            return Err("Non-public destination");
        }
    }
    Ok(url)
}
fn stripped(name: &str, protocol: &Protocol) -> bool {
    matches!(
        name,
        "connection"
            | "keep-alive"
            | "proxy-authenticate"
            | "proxy-authorization"
            | "te"
            | "trailer"
            | "transfer-encoding"
            | "upgrade"
            | "host"
            | "content-length"
            | "cookie"
            | "cookie2"
            | "set-cookie"
            | "set-cookie2"
            | "origin"
            | "referer"
    ) || name.starts_with("sec-")
        || name.starts_with("proxy-")
        || name.starts_with("access-control-")
        || name == protocol.token.as_str()
        || name == protocol.cookie_platform.as_str()
        || name == protocol.error.as_str()
        || name == protocol.upstream_url.as_str()
}
fn clean_headers(headers: &HeaderMap, protocol: &Protocol) -> HeaderMap {
    let connection: Vec<_> = headers
        .get_all(CONNECTION)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .map(|v| v.trim().to_ascii_lowercase())
        .collect();
    let mut clean = HeaderMap::new();
    for (name, value) in headers {
        if !stripped(name.as_str(), protocol) && !connection.iter().any(|v| v == name.as_str()) {
            clean.append(name.clone(), value.clone());
        }
    }
    clean
}
fn body(text: impl Into<Bytes>) -> Body {
    Full::new(text.into())
        .map_err(|e: Infallible| match e {})
        .boxed_unsync()
}
fn error(protocol: &Protocol, status: StatusCode, text: impl AsRef<str>) -> Response<Body> {
    let text = text.as_ref();
    let mut response = Response::new(body(text.to_owned()));
    *response.status_mut() = status;
    let code = if text == "Cookie access denied" {
        "PERMISSION_DENIED"
    } else {
        match status {
            StatusCode::UNAUTHORIZED => "PERMISSION_DENIED",
            StatusCode::FORBIDDEN => "PRIVATE_ADDRESS",
            StatusCode::PAYLOAD_TOO_LARGE => "REQUEST_TOO_LARGE",
            StatusCode::TOO_MANY_REQUESTS => "BUSY",
            StatusCode::GATEWAY_TIMEOUT => "TIMEOUT",
            _ if text == "Response too large" => "RESPONSE_TOO_LARGE",
            _ => "NETWORK_ERROR",
        }
    };
    response
        .headers_mut()
        .insert(protocol.error.clone(), HeaderValue::from_static(code));
    response
}
fn cors(response: &mut Response<Body>, origin: &str) {
    let h = response.headers_mut();
    h.insert(ACCESS_CONTROL_ALLOW_ORIGIN, origin.parse().unwrap());
    h.insert(VARY, HeaderValue::from_static("Origin"));
    h.insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    h.insert(ACCESS_CONTROL_EXPOSE_HEADERS, HeaderValue::from_static("*"));
    h.insert(
        "x-content-type-options",
        HeaderValue::from_static("nosniff"),
    );
}
struct State {
    protocol: Protocol,
    host: String,
    origin: String,
    token: String,
    client: reqwest::Client,
    requests: Arc<Semaphore>,
    cookies: Option<Arc<NativeCookieProvider>>,
}

async fn handle(
    request: Request<Incoming>,
    state: Arc<State>,
) -> Result<Response<Body>, Infallible> {
    let origin = request.headers().get(ORIGIN).and_then(|v| v.to_str().ok());
    // Validate Host as well as Origin to reject rebinding to a loopback listener.
    let host_ok = request
        .headers()
        .get(HOST)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v == state.host);
    if origin != Some(state.origin.as_str()) || !host_ok {
        return Ok(error(
            &state.protocol,
            StatusCode::FORBIDDEN,
            "Origin or Host not allowed",
        ));
    }
    let mut response = if request.method() == Method::OPTIONS
        && request
            .headers()
            .contains_key(ACCESS_CONTROL_REQUEST_METHOD)
    {
        if request.uri().path() != "/fetch" {
            error(&state.protocol, StatusCode::NOT_FOUND, "Unknown endpoint")
        } else {
            let mut response = Response::new(body(Bytes::new()));
            *response.status_mut() = StatusCode::NO_CONTENT;
            let h = response.headers_mut();
            h.insert(
                ACCESS_CONTROL_ALLOW_METHODS,
                HeaderValue::from_static("GET, HEAD, POST, PUT, PATCH, DELETE, OPTIONS"),
            );
            if let Some(headers) = request.headers().get(ACCESS_CONTROL_REQUEST_HEADERS) {
                if headers.len() <= 2048 {
                    h.insert(ACCESS_CONTROL_ALLOW_HEADERS, headers.clone());
                }
            }
            // Older Chromium PNA implementations may request this header for loopback.
            h.insert(
                "access-control-allow-private-network",
                HeaderValue::from_static("true"),
            );
            response
        }
    } else if request
        .headers()
        .get(&state.protocol.token)
        .and_then(|v| v.to_str().ok())
        != Some(state.token.as_str())
    {
        error(
            &state.protocol,
            StatusCode::UNAUTHORIZED,
            "Invalid proxy token",
        )
    } else {
        match timeout(
            if request
                .headers()
                .contains_key(&state.protocol.cookie_platform)
            {
                Duration::from_secs(600)
            } else {
                BUDGET
            },
            forward(request, &state),
        )
        .await
        {
            Ok(Ok(response)) => response,
            Ok(Err((status, reason))) => error(&state.protocol, status, reason),
            Err(_) => error(
                &state.protocol,
                StatusCode::GATEWAY_TIMEOUT,
                "Upstream timed out",
            ),
        }
    };
    cors(&mut response, &state.origin);
    Ok(response)
}
async fn forward(
    request: Request<Incoming>,
    state: &State,
) -> Result<Response<Body>, (StatusCode, &'static str)> {
    let mut network_spent = Duration::ZERO;
    if request.uri().path() != "/fetch" {
        return Err((StatusCode::NOT_FOUND, "Unknown endpoint"));
    }
    if !matches!(
        request.method().as_str(),
        "GET" | "HEAD" | "POST" | "PUT" | "PATCH" | "DELETE" | "OPTIONS"
    ) {
        return Err((StatusCode::METHOD_NOT_ALLOWED, "Unsupported method"));
    }
    let local = reqwest::Url::parse(&format!("http://localhost{}", request.uri()))
        .map_err(|_| (StatusCode::BAD_REQUEST, "Invalid request"))?;
    let values: Vec<_> = local.query_pairs().collect();
    if values.len() != 1 || values[0].0 != "url" {
        return Err((StatusCode::BAD_REQUEST, "Expected one url parameter"));
    }
    let mut target = destination(&values[0].1).map_err(|e| (StatusCode::FORBIDDEN, e))?;
    let permit = state
        .requests
        .clone()
        .try_acquire_owned()
        .map_err(|_| (StatusCode::TOO_MANY_REQUESTS, "Proxy busy"))?;
    let (parts, incoming) = request.into_parts();
    let platform = parts
        .headers
        .get(&state.protocol.cookie_platform)
        .map(|h| h.to_str().map(str::to_owned))
        .transpose()
        .map_err(|_| (StatusCode::BAD_REQUEST, "Invalid cookie platform"))?;
    if platform.as_ref().is_some_and(|p| p.len() > 16384) {
        return Err((StatusCode::BAD_REQUEST, "Invalid cookie platform"));
    }
    let mut headers = clean_headers(&parts.headers, &state.protocol);
    let mut method = parts.method;
    if parts
        .headers
        .get(CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<usize>().ok())
        .is_some_and(|n| n > REQUEST_LIMIT)
    {
        return Err((StatusCode::PAYLOAD_TOO_LARGE, "Request too large"));
    }
    let mut bytes = timeout(BUDGET, Limited::new(incoming, REQUEST_LIMIT).collect())
        .await
        .map_err(|_| (StatusCode::REQUEST_TIMEOUT, "Request body timed out"))?
        .map_err(|_| (StatusCode::PAYLOAD_TOO_LARGE, "Invalid or oversized body"))?
        .to_bytes();
    for hop in 0..=5 {
        headers.remove(COOKIE);
        headers.remove("x-csrftoken");
        if let Some(platform) = &platform {
            if target.scheme() != "https" {
                return Err((StatusCode::FORBIDDEN, "Cookie access requires HTTPS"));
            }
            let provider = state
                .cookies
                .clone()
                .ok_or((StatusCode::FORBIDDEN, "Cookie access denied"))?;
            let (origin, platform, url, verb) = (
                state.origin.clone(),
                platform.clone(),
                target.to_string(),
                method.to_string(),
            );
            let cookie = tokio::task::spawn_blocking(move || {
                provider.cookies(&origin, &platform, &url, &verb)
            })
            .await
            .map_err(|_| (StatusCode::FORBIDDEN, "Cookie access denied"))?
            .map_err(|_| (StatusCode::FORBIDDEN, "Cookie access denied"))?;
            if cookie.len() > 16384 {
                return Err((StatusCode::BAD_REQUEST, "Browser cookies too large"));
            }
            if !cookie.is_empty() {
                headers.insert(
                    COOKIE,
                    cookie
                        .parse()
                        .map_err(|_| (StatusCode::BAD_REQUEST, "Invalid browser cookies"))?,
                );
                if let Some(csrf) = cookie
                    .split(';')
                    .map(str::trim)
                    .find_map(|s| s.strip_prefix("csrftoken="))
                {
                    headers.insert(
                        "x-csrftoken",
                        csrf.parse()
                            .map_err(|_| (StatusCode::BAD_REQUEST, "Invalid browser CSRF token"))?,
                    );
                }
            }
        }
        let remaining = BUDGET.saturating_sub(network_spent);
        if remaining.is_zero() {
            return Err((StatusCode::GATEWAY_TIMEOUT, "Upstream timed out"));
        }
        let started = Instant::now();
        let upstream = match state
            .client
            .request(method.clone(), target.clone())
            .headers(headers.clone())
            .body(bytes.clone())
            .timeout(remaining)
            .send()
            .await
        {
            Ok(response) => response,
            Err(e) => {
                if e.is_timeout() {
                    return Err((StatusCode::GATEWAY_TIMEOUT, "Upstream timed out"));
                }
                let mut cause: &dyn Error = &e;
                while let Some(source) = cause.source() {
                    cause = source;
                }
                return Ok(error(
                    &state.protocol,
                    StatusCode::BAD_GATEWAY,
                    format!("Upstream request failed: {}", cause),
                ));
            }
        };
        network_spent += started.elapsed();
        if matches!(upstream.status().as_u16(), 301 | 302 | 303 | 307 | 308)
            && upstream.headers().contains_key(LOCATION)
        {
            if hop == 5 {
                return Err((StatusCode::BAD_GATEWAY, "Too many redirects"));
            }
            let next = target
                .join(
                    upstream.headers()[LOCATION]
                        .to_str()
                        .map_err(|_| (StatusCode::BAD_GATEWAY, "Invalid redirect"))?,
                )
                .map_err(|_| (StatusCode::BAD_GATEWAY, "Invalid redirect"))?;
            let next = destination(next.as_str()).map_err(|e| (StatusCode::FORBIDDEN, e))?;
            if target.origin() != next.origin() {
                headers.remove(AUTHORIZATION);
            }
            if (upstream.status().as_u16() == 303 && method != Method::HEAD)
                || (matches!(upstream.status().as_u16(), 301 | 302) && method == Method::POST)
            {
                method = Method::GET;
                bytes = Bytes::new();
                headers.remove(CONTENT_TYPE);
                headers.remove(CONTENT_ENCODING);
            }
            if target.scheme() == "https" && next.scheme() != "https" {
                return Err((StatusCode::FORBIDDEN, "HTTPS downgrade rejected"));
            }
            target = next;
            continue;
        }
        if upstream
            .content_length()
            .is_some_and(|n| n > RESPONSE_LIMIT as u64)
        {
            return Err((StatusCode::BAD_GATEWAY, "Response too large"));
        }
        let status = upstream.status();
        let mut response_headers = clean_headers(upstream.headers(), &state.protocol);
        response_headers.insert(
            state.protocol.upstream_url.clone(),
            target
                .as_str()
                .parse()
                .map_err(|_| (StatusCode::BAD_GATEWAY, "Invalid response URL"))?,
        );
        let deadline = Instant::now() + BUDGET.saturating_sub(network_spent);
        let stream = futures_util::stream::unfold(
            (upstream.bytes_stream(), 0usize, permit, false),
            move |(mut stream, count, permit, done)| async move {
                if done {
                    return None;
                }
                let chunk = tokio::time::timeout_at(deadline, stream.next()).await;
                let result: Result<Frame<Bytes>, BoxError> = match chunk {
                    Ok(Some(Ok(bytes))) if count + bytes.len() <= RESPONSE_LIMIT => {
                        Ok(Frame::data(bytes))
                    }
                    Ok(None) => return None,
                    _ => Err(std::io::Error::other("Response exceeded transfer limits").into()),
                };
                let done = result.is_err();
                let next_count = count
                    + result
                        .as_ref()
                        .ok()
                        .and_then(|f| f.data_ref())
                        .map_or(0, |b| b.len());
                Some((result, (stream, next_count, permit, done)))
            },
        );
        let mut response = Response::new(http_body_util::StreamBody::new(stream).boxed_unsync());
        *response.status_mut() = status;
        *response.headers_mut() = response_headers;
        return Ok(response);
    }
    unreachable!()
}

fn start(
    origin: String,
    token: String,
    protocol: Protocol,
    cookies: Option<Arc<NativeCookieProvider>>,
) -> Result<i64, BoxError> {
    let parsed = reqwest::Url::parse(&origin)?;
    if parsed.scheme() != "https"
        || parsed.origin().ascii_serialization() != origin
        || token.len() != 64
        || !token.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err("Invalid origin or token".into());
    }
    let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))?;
    let port = listener.local_addr()?.port();
    listener.set_nonblocking(true)?;
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .dns_resolver(Arc::new(PublicDns))
        .connect_timeout(Duration::from_secs(8))
        .timeout(BUDGET)
        .pool_max_idle_per_host(2)
        .pool_idle_timeout(Duration::from_secs(30))
        .build()?;
    let (stop, mut stopping) = oneshot::channel();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let thread = std::thread::Builder::new().name("local-http-proxy".into()).spawn(move || {
        runtime.block_on(async move {
        let listener = tokio::net::TcpListener::from_std(listener).unwrap();
        let state = Arc::new(State { protocol, host: format!("127.0.0.1:{port}"), origin, token, client, requests: Arc::new(Semaphore::new(8)), cookies });
        let connections = Arc::new(Semaphore::new(16));
        let mut tasks = JoinSet::new();
        loop {
            tokio::select! {
                _ = &mut stopping => break,
                Some(_) = tasks.join_next(), if !tasks.is_empty() => {},
                accepted = listener.accept() => {
                    let Ok((socket, _)) = accepted else { break; };
                    let Ok(permit) = connections.clone().try_acquire_owned() else { continue; };
                    let state = state.clone();
                    tasks.spawn(async move {
                        let _permit = permit;
                        let mut http = hyper::server::conn::http1::Builder::new();
                        http.max_buf_size(32 * 1024).timer(TokioTimer::new()).header_read_timeout(Duration::from_secs(5));
                        let _ = timeout(Duration::from_secs(600), http.serve_connection(TokioIo::new(socket), service_fn(move |r| handle(r, state.clone())))).await;
                    });
                }
            }
        }
        tasks.abort_all(); while tasks.join_next().await.is_some() {}
        });
        // OS DNS lookups cannot always be cancelled. Do not let runtime teardown wait
        // indefinitely while Kotlin is closing a tab on the WebView UI thread.
        runtime.shutdown_timeout(Duration::from_millis(100));
    })?;
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    servers()
        .lock()
        .unwrap()
        .insert(id, Server { port, stop, thread });
    Ok(id)
}
fn stop(id: i64) {
    if let Some(server) = servers().lock().unwrap().remove(&id) {
        let _ = server.stop.send(());
        let _ = server.thread.join();
    }
}
#[no_mangle]
pub extern "system" fn Java_io_github_craftynor_loopbackproxy_LoopbackProxy_nativeStart(
    mut env: JNIEnv,
    _: JClass,
    origin: JString,
    token: JString,
    namespace: JString,
    authority: JObject,
) -> jlong {
    let cookies = if authority.is_null() {
        None
    } else {
        match (env.get_java_vm(), env.new_global_ref(authority)) {
            (Ok(vm), Ok(object)) => Some(Arc::new(NativeCookieProvider { vm, object })),
            _ => return 0,
        }
    };
    let namespace: String = match env.get_string(&namespace) {
        Ok(value) => value.into(),
        Err(_) => return 0,
    };
    let Ok(protocol) = Protocol::new(&namespace) else {
        return 0;
    };
    let input = (env.get_string(&origin), env.get_string(&token));
    match input {
        (Ok(origin), Ok(token)) => {
            start(origin.into(), token.into(), protocol, cookies).unwrap_or(0)
        }
        _ => 0,
    }
}
#[no_mangle]
pub extern "system" fn Java_io_github_craftynor_loopbackproxy_LoopbackProxy_nativeStop(
    _: JNIEnv,
    _: JClass,
    id: jlong,
) {
    stop(id);
}
#[no_mangle]
pub extern "system" fn Java_io_github_craftynor_loopbackproxy_LoopbackProxy_nativeStatus(
    env: JNIEnv,
    _: JClass,
    id: jlong,
) -> jstring {
    let servers = servers().lock().unwrap();
    let status = match servers.get(&id) {
        Some(s) => serde_json::json!({"running": !s.thread.is_finished(), "port": s.port}),
        None => serde_json::json!({"running":false}),
    };
    env.new_string(status.to_string())
        .map_or(std::ptr::null_mut(), |s| s.into_raw())
}

#[cfg(test)]
mod tests {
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
}
