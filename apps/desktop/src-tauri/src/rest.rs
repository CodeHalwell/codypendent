use anyhow::{bail, ensure, Context, Result};
use reqwest::{
    header::{HeaderMap, HeaderName, HeaderValue},
    Client, Method, Url,
};
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

const MAX_BYTES: usize = 1024 * 1024;

#[derive(Deserialize)]
pub(crate) struct Request {
    method: String,
    url: String,
    headers: String,
    body: String,
}

#[derive(Serialize)]
pub(crate) struct Response {
    status: u16,
    reason: String,
    headers: Vec<(String, String)>,
    body: String,
    binary: bool,
    truncated: bool,
    bytes: usize,
    millis: u128,
}

fn address(input: &str) -> Result<Url> {
    ensure!(
        input.len() <= 8192 && !input.contains(['\r', '\n', '\\']),
        "Invalid request URL"
    );
    let url = Url::parse(input.trim()).context("Enter a complete HTTPS or local HTTP URL")?;
    let local = matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
    ensure!(
        url.scheme() == "https" || (local && url.scheme() == "http"),
        "Use HTTPS or a local HTTP server on localhost, 127.0.0.1 or [::1]"
    );
    ensure!(
        url.username().is_empty() && url.password().is_none() && url.port() != Some(0),
        "Remove credentials from the URL and use a valid port"
    );
    ensure!(
        url.fragment().is_none(),
        "Remove the URL fragment before sending"
    );
    Ok(url)
}

fn headers(raw: &str) -> Result<HeaderMap> {
    ensure!(raw.len() <= 32 * 1024, "Headers exceed 32 KiB");
    let mut headers = HeaderMap::new();
    for (n, line) in raw.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        ensure!(headers.len() < 64, "Maximum 64 headers");
        let (name, value) = line
            .split_once(':')
            .with_context(|| format!("Expected a header name and value on line {}", n + 1))?;
        let name = HeaderName::from_bytes(name.trim().as_bytes())
            .with_context(|| format!("Invalid header name on line {}", n + 1))?;
        ensure!(
            !matches!(
                name.as_str(),
                "content-length"
                    | "transfer-encoding"
                    | "host"
                    | "connection"
                    | "upgrade"
                    | "trailer"
                    | "te"
                    | "proxy-authorization"
                    | "proxy-connection"
                    | "accept-encoding"
                    | "expect"
            ),
            "The client manages {name} automatically"
        );
        let mut header = HeaderValue::from_str(value.trim())
            .with_context(|| format!("Invalid header value on line {}", n + 1))?;
        header.set_sensitive(true);
        headers.append(name, header);
    }
    Ok(headers)
}

fn build(request: Request) -> Result<reqwest::RequestBuilder> {
    let url = address(&request.url)?;
    let method = match request.method.as_str() {
        "GET" => Method::GET,
        "POST" => Method::POST,
        "PUT" => Method::PUT,
        "PATCH" => Method::PATCH,
        "DELETE" => Method::DELETE,
        "HEAD" => Method::HEAD,
        "OPTIONS" => Method::OPTIONS,
        _ => bail!("Unsupported HTTP method"),
    };
    ensure!(
        request.body.len() <= MAX_BYTES,
        "Request body exceeds 1 MiB"
    );
    ensure!(
        request.body.is_empty() || !matches!(method, Method::GET | Method::HEAD),
        "This method takes no request body"
    );
    let client = Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(25))
        .no_proxy()
        .build()?;
    let request_headers = headers(&request.headers)?;
    let builder = client.request(method, url).headers(request_headers);
    Ok(if request.body.is_empty() {
        builder
    } else {
        builder.body(request.body)
    })
}

fn response_header(name: &HeaderName, value: &HeaderValue) -> (String, String) {
    let text = match name.as_str() {
        "set-cookie" | "authorization" | "proxy-authorization" => "[hidden]",
        _ => value.to_str().unwrap_or("[binary value]"),
    };
    (name.to_string(), text.to_owned())
}

async fn send(request: Request) -> Result<Response> {
    let builder = build(request)?;
    let start = Instant::now();
    let mut response = builder.send().await.map_err(reqwest::Error::without_url)?;
    let status = response.status();
    let headers = response
        .headers()
        .iter()
        .map(|(k, v)| response_header(k, v))
        .collect();
    let mut data = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(reqwest::Error::without_url)?
    {
        let available = (MAX_BYTES + 1 - data.len()).min(chunk.len());
        data.extend_from_slice(&chunk[..available]);
        if data.len() > MAX_BYTES {
            break;
        }
    }
    let truncated = data.len() > MAX_BYTES;
    data.truncate(MAX_BYTES);
    let bytes = data.len();
    let binary = data.contains(&0)
        || std::str::from_utf8(&data).is_err_and(|err| !truncated || err.error_len().is_some());
    Ok(Response {
        status: status.as_u16(),
        reason: status.canonical_reason().unwrap_or_default().to_owned(),
        headers,
        body: if binary {
            String::new()
        } else {
            String::from_utf8_lossy(&data).into_owned()
        },
        bytes,
        truncated,
        binary,
        millis: start.elapsed().as_millis(),
    })
}

#[tauri::command]
pub(crate) async fn rest_send<R: tauri::Runtime>(
    webview: tauri::Webview<R>,
    page_key: String,
    request: Request,
) -> Result<Response, String> {
    crate::terminal::authorize(&webview, &page_key)?;
    let result = send(request).await.map_err(|err| err.to_string())?;
    crate::terminal::authorize(&webview, &page_key)?;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[test]
    fn urls_and_headers() {
        for good in [
            "https://example.test/path?q=1",
            "http://[::1]:3000/",
            "http://localhost:8080",
        ] {
            assert!(address(good).is_ok());
        }
        for bad in [
            "file:///tmp/file",
            "http://example.test",
            "https://user:pass@localhost",
            "http://localhost.example",
        ] {
            assert!(address(bad).is_err());
        }
        assert!(headers("Content-Length: 2").is_err());
        assert!(headers("Host: example.test").is_err());
        assert!(headers("broken line").is_err());
        assert_eq!(
            headers("Accept: application/json\nX-Time: 12:34").unwrap()["x-time"],
            "12:34"
        );
    }

    #[tokio::test]
    async fn round_trip_preserves_error_responses_and_masks_cookies() {
        let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/example", server.local_addr().unwrap());
        let handle = tokio::spawn(async move {
            let (mut socket, _) = server.accept().await.unwrap();
            let mut data = Vec::new();
            while !data.ends_with(b"ping") {
                assert!(socket.read_buf(&mut data).await.unwrap() > 0);
            }
            socket.write_all(b"HTTP/1.1 409 Conflict\r\nContent-Length: 4\r\nSet-Cookie: private\r\n\r\npong").await.unwrap();
            String::from_utf8(data).unwrap()
        });
        let response = send(Request {
            method: "POST".into(),
            url,
            headers: "X-Client: Cody".into(),
            body: "ping".into(),
        })
        .await
        .unwrap();
        let received = handle.await.unwrap();
        assert!(received.contains("POST /example") && received.contains("x-client: Cody"));
        assert_eq!((response.status, response.body.as_str()), (409, "pong"));
        assert!(response
            .headers
            .iter()
            .any(|(key, value)| key == "set-cookie" && value == "[hidden]"));
    }
}
