use std::{
    net::TcpListener as StdTcpListener,
    process::{Command, Stdio},
    sync::{Arc, RwLock},
};

use anyhow::{Context, Result};
use axum::{
    Json, Router,
    http::{HeaderValue, header},
    response::{Html, IntoResponse, Response},
    routing::get,
};
use uuid::Uuid;

use crate::database::SchemaDiagram;

const INDEX_HTML: &str = include_str!("../schema-viewer/dist/index.html");

pub struct SchemaViewerLaunch {
    pub url: String,
    pub browser_opened: bool,
}

/// One local viewer per Mantra process. Re-opening replaces the served schema, so a browser
/// tab that is already open picks up changes with its Reload button.
pub struct SchemaViewer {
    url: String,
    schema: Arc<RwLock<SchemaDiagram>>,
}

impl SchemaViewer {
    pub fn start(diagram: SchemaDiagram) -> Result<Self> {
        let listener = StdTcpListener::bind(("127.0.0.1", 0))
            .context("could not bind the local schema viewer")?;
        listener
            .set_nonblocking(true)
            .context("could not configure the local schema viewer")?;
        let address = listener
            .local_addr()
            .context("could not read the schema viewer address")?;
        let listener = tokio::net::TcpListener::from_std(listener)
            .context("could not start the local schema viewer")?;
        let token = Uuid::new_v4().simple().to_string();
        let index_path = format!("/{token}");
        let schema_path = format!("/{token}/schema");
        let schema = Arc::new(RwLock::new(diagram));

        let router = Router::new()
            .route(&index_path, get(|| async { secured(Html(INDEX_HTML)) }))
            .route(
                &schema_path,
                get({
                    let schema = Arc::clone(&schema);
                    move || {
                        let schema = Arc::clone(&schema);
                        async move {
                            let snapshot = schema.read().map(|diagram| diagram.clone());
                            match snapshot {
                                Ok(diagram) => secured(Json(diagram)),
                                Err(_) => secured(axum::http::StatusCode::INTERNAL_SERVER_ERROR),
                            }
                        }
                    }
                }),
            );
        tokio::spawn(async move {
            if let Err(error) = axum::serve(listener, router).await {
                tracing::warn!(%error, "schema viewer stopped");
            }
        });
        let url = format!("http://{address}/{token}");
        tracing::info!(%url, "schema viewer ready");
        Ok(Self { url, schema })
    }

    pub fn update(&self, diagram: SchemaDiagram) {
        if let Ok(mut current) = self.schema.write() {
            *current = diagram;
        }
    }

    pub fn open(&self) -> SchemaViewerLaunch {
        let browser_opened = should_open_browser() && open_browser(&self.url);
        SchemaViewerLaunch {
            url: self.url.clone(),
            browser_opened,
        }
    }
}

/// Over SSH a browser would open on the remote host; print the URL instead.
fn should_open_browser() -> bool {
    std::env::var_os("MANTRA_NO_BROWSER").is_none()
        && std::env::var_os("SSH_CONNECTION").is_none()
        && std::env::var_os("SSH_TTY").is_none()
}

fn open_browser(url: &str) -> bool {
    #[cfg(target_os = "macos")]
    let command = ("open", vec![url]);
    #[cfg(target_os = "linux")]
    let command = ("xdg-open", vec![url]);
    #[cfg(target_os = "windows")]
    let command = ("cmd", vec!["/C", "start", "", url]);
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    return false;

    Command::new(command.0)
        .args(command.1)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .is_ok()
}

fn secured(response: impl IntoResponse) -> Response {
    let mut response = response.into_response();
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(
            "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; connect-src 'self'; img-src data:; font-src 'self'",
        ),
    );
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn get(url: &str) -> (u16, String) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let rest = url.strip_prefix("http://").expect("http URL");
        let (host, path) = rest.split_once('/').expect("path");
        let mut stream = tokio::net::TcpStream::connect(host).await.expect("connect");
        stream
            .write_all(
                format!("GET /{path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n")
                    .as_bytes(),
            )
            .await
            .expect("request");
        let mut response = String::new();
        stream
            .read_to_string(&mut response)
            .await
            .expect("response");
        let status = response[9..12].parse().expect("status");
        (status, response)
    }

    fn diagram(database: &str) -> SchemaDiagram {
        SchemaDiagram {
            database: database.into(),
            tables: Vec::new(),
            relationships: Vec::new(),
        }
    }

    #[tokio::test]
    async fn one_viewer_serves_the_latest_schema_behind_a_secret_path() {
        let viewer = SchemaViewer::start(diagram("first")).unwrap();
        let (status, body) = get(&format!("{}/schema", viewer.url)).await;
        assert_eq!(status, 200);
        assert!(body.contains("\"database\":\"first\""));
        assert!(body.contains("no-store"));
        viewer.update(diagram("second"));
        let (_, body) = get(&format!("{}/schema", viewer.url)).await;
        assert!(body.contains("\"database\":\"second\""));
        let origin = viewer.url.rsplit_once('/').unwrap().0;
        assert_eq!(get(&format!("{origin}/schema")).await.0, 404);
    }

    #[test]
    fn embedded_viewer_is_a_built_single_page_app() {
        assert!(INDEX_HTML.contains("<div id=\"root\"></div>"));
        assert!(INDEX_HTML.contains("Search tables, columns, types"));
        assert!(!INDEX_HTML.contains("https://fonts.googleapis.com"));
    }
}
