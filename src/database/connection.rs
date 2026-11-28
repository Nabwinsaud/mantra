//! Connection-string parsing, TLS policy, and actionable connection errors.
//!
//! `tokio-postgres` understands only a subset of libpq's parameters. Mantra accepts the libpq
//! SSL parameters that hosted providers commonly emit (`sslmode=verify-full`, `sslrootcert`,
//! `sslcert`, `sslkey`), applies libpq's semantics itself, and passes the rest through.

use std::{
    error::Error as StdError,
    fmt,
    path::{Path, PathBuf},
    str::FromStr,
    sync::Arc,
    time::Duration,
};

use rustls::{
    ClientConfig, DigitallySignedStruct, RootCertStore, SignatureScheme,
    client::{
        WebPkiServerVerifier,
        danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    },
    crypto::{CryptoProvider, verify_tls12_signature, verify_tls13_signature},
    pki_types::{CertificateDer, PrivateKeyDer, ServerName, UnixTime, pem::PemObject},
};
use tokio_postgres::config::{SslMode, SslNegotiation};

const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const DEFAULT_KEEPALIVE_IDLE: Duration = Duration::from_secs(30);

/// How the server certificate is checked, mirroring libpq's `sslmode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TlsMode {
    Disable,
    /// `allow`/`prefer`: encrypt when the server supports it, without certificate checks.
    Prefer,
    /// `require`: always encrypt, without certificate checks (libpq semantics).
    Require,
    /// `verify-ca`: encrypt and verify the certificate chain, but not the host name.
    VerifyCa,
    /// `verify-full`: encrypt and verify both chain and host name.
    VerifyFull,
}

impl TlsMode {
    fn parse(value: &str) -> Result<Self, ConnectError> {
        match value {
            "disable" => Ok(Self::Disable),
            "allow" | "prefer" => Ok(Self::Prefer),
            "require" => Ok(Self::Require),
            "verify-ca" => Ok(Self::VerifyCa),
            "verify-full" => Ok(Self::VerifyFull),
            other => Err(
                ConnectError::invalid(format!("unsupported sslmode `{other}`",))
                    .hint("Use disable, prefer, require, verify-ca, or verify-full."),
            ),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Disable => "disable",
            Self::Prefer => "prefer",
            Self::Require => "require",
            Self::VerifyCa => "verify-ca",
            Self::VerifyFull => "verify-full",
        }
    }
}

#[derive(Debug, Clone, Default)]
struct TlsFiles {
    root_cert: Option<String>,
    client_cert: Option<String>,
    client_key: Option<String>,
}

/// A parsed connection target ready to connect.
pub struct ConnectTarget {
    pub config: tokio_postgres::Config,
    pub tls_mode: TlsMode,
    files: TlsFiles,
}

impl fmt::Debug for ConnectTarget {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Never print the config: it contains the password.
        formatter
            .debug_struct("ConnectTarget")
            .field("tls_mode", &self.tls_mode)
            .finish_non_exhaustive()
    }
}

impl ConnectTarget {
    pub fn parse(input: &str) -> Result<Self, ConnectError> {
        let input = input.trim();
        if input.is_empty() {
            return Err(ConnectError::invalid("the connection string is empty")
                .hint("Example: postgres://user:password@host:5432/database"));
        }
        let (passthrough, extracted) = if is_url(input) {
            split_url(input)?
        } else {
            split_key_value(input)?
        };

        let mut tls_mode = TlsMode::Prefer;
        let mut files = TlsFiles::default();
        for (key, value) in extracted {
            match key.as_str() {
                "sslmode" => tls_mode = TlsMode::parse(&value)?,
                "sslrootcert" => files.root_cert = Some(value),
                "sslcert" => files.client_cert = Some(value),
                "sslkey" => files.client_key = Some(value),
                _ => {}
            }
        }

        let mut config = tokio_postgres::Config::from_str(&passthrough).map_err(|error| {
            ConnectError::invalid(format!(
                "the connection string is invalid ({})",
                chain(&error)
            ))
            .hint("Check the URL format: postgres://user:password@host:5432/database")
        })?;
        if config.get_hosts().is_empty() {
            config.host("localhost");
        }
        if config.get_user().is_none()
            && let Ok(user) = std::env::var("USER").or_else(|_| std::env::var("USERNAME"))
        {
            config.user(user);
        }
        if config.get_password().is_none()
            && let Some(password) = pgpass_lookup(&config)
        {
            config.password(password);
        }
        if config.get_connect_timeout().is_none() {
            config.connect_timeout(DEFAULT_CONNECT_TIMEOUT);
        }
        config.keepalives_idle(DEFAULT_KEEPALIVE_IDLE);
        if config.get_application_name().is_none() {
            config.application_name("mantra");
        }
        config.ssl_mode(match tls_mode {
            TlsMode::Disable => SslMode::Disable,
            TlsMode::Prefer => SslMode::Prefer,
            _ => SslMode::Require,
        });
        if config.get_ssl_negotiation() == SslNegotiation::Direct && tls_mode == TlsMode::Disable {
            return Err(ConnectError::invalid(
                "sslnegotiation=direct cannot be combined with sslmode=disable",
            ));
        }
        Ok(Self {
            config,
            tls_mode,
            files,
        })
    }

    /// Short, credential-free description such as `db.example.com:5432/app (TLS verify-full)`.
    pub fn describe(&self) -> String {
        let host = self
            .config
            .get_hosts()
            .first()
            .map(|host| match host {
                tokio_postgres::config::Host::Tcp(name) => name.clone(),
                #[cfg(unix)]
                tokio_postgres::config::Host::Unix(path) => path.display().to_string(),
            })
            .unwrap_or_else(|| "localhost".into());
        let port = self.config.get_ports().first().copied().unwrap_or(5432);
        let database = self
            .config
            .get_dbname()
            .or(self.config.get_user())
            .unwrap_or("postgres");
        format!("{host}:{port}/{database}")
    }

    pub fn host_is_local(&self) -> bool {
        self.config.get_hosts().iter().all(|host| match host {
            tokio_postgres::config::Host::Tcp(name) => {
                matches!(name.as_str(), "localhost" | "127.0.0.1" | "::1")
            }
            #[cfg(unix)]
            tokio_postgres::config::Host::Unix(_) => true,
        })
    }

    pub fn tls_config(&self) -> Result<Option<ClientConfig>, ConnectError> {
        if self.tls_mode == TlsMode::Disable {
            return Ok(None);
        }
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let builder = ClientConfig::builder_with_provider(Arc::clone(&provider))
            .with_safe_default_protocol_versions()
            .map_err(|error| ConnectError::tls(format!("TLS setup failed ({error})")))?;

        let verifier: Arc<dyn ServerCertVerifier> = match self.tls_mode {
            TlsMode::Prefer | TlsMode::Require => Arc::new(AcceptAnyCertificate {
                provider: Arc::clone(&provider),
            }),
            TlsMode::VerifyCa | TlsMode::VerifyFull => {
                let roots = self.root_store()?;
                let webpki = WebPkiServerVerifier::builder_with_provider(
                    Arc::new(roots),
                    Arc::clone(&provider),
                )
                .build()
                .map_err(|error| ConnectError::tls(format!("TLS setup failed ({error})")))?;
                if self.tls_mode == TlsMode::VerifyCa {
                    Arc::new(IgnoreHostName { inner: webpki })
                } else {
                    webpki
                }
            }
            TlsMode::Disable => unreachable!("handled above"),
        };
        let builder = builder
            .dangerous()
            .with_custom_certificate_verifier(verifier);

        let mut config = match (&self.files.client_cert, &self.files.client_key) {
            (Some(cert), Some(key)) => {
                let cert_path = expand_path(cert);
                let key_path = expand_path(key);
                let chain = CertificateDer::pem_file_iter(&cert_path)
                    .and_then(|certs| certs.collect::<Result<Vec<_>, _>>())
                    .map_err(|error| file_error("sslcert", &cert_path, error))?;
                let key = PrivateKeyDer::from_pem_file(&key_path)
                    .map_err(|error| file_error("sslkey", &key_path, error))?;
                builder.with_client_auth_cert(chain, key).map_err(|error| {
                    ConnectError::tls(format!("the client certificate was rejected ({error})"))
                })?
            }
            (Some(_), None) | (None, Some(_)) => {
                return Err(ConnectError::invalid(
                    "sslcert and sslkey must be provided together",
                ));
            }
            (None, None) => builder.with_no_client_auth(),
        };
        if self.config.get_ssl_negotiation() == SslNegotiation::Direct {
            config.alpn_protocols = vec![b"postgresql".to_vec()];
        }
        Ok(Some(config))
    }

    fn root_store(&self) -> Result<RootCertStore, ConnectError> {
        let mut roots = RootCertStore::empty();
        let explicit = self
            .files
            .root_cert
            .as_deref()
            .filter(|value| *value != "system")
            .map(expand_path)
            .or_else(|| {
                // libpq's default: ~/.postgresql/root.crt when present.
                let default = dirs::home_dir()?.join(".postgresql").join("root.crt");
                (self.files.root_cert.is_none() && default.is_file()).then_some(default)
            });
        if let Some(path) = explicit {
            let certs = CertificateDer::pem_file_iter(&path)
                .and_then(|certs| certs.collect::<Result<Vec<_>, _>>())
                .map_err(|error| file_error("sslrootcert", &path, error))?;
            let (added, _) = roots.add_parsable_certificates(certs);
            if added == 0 {
                return Err(ConnectError::tls(format!(
                    "sslrootcert {} contains no usable certificates",
                    path.display()
                )));
            }
        } else {
            let native = rustls_native_certs::load_native_certs();
            roots.add_parsable_certificates(native.certs);
            if roots.is_empty() {
                return Err(ConnectError::tls(
                    "no trusted root certificates were found on this system",
                )
                .hint("Pass sslrootcert=/path/to/ca.pem in the connection string."));
            }
        }
        Ok(roots)
    }
}

/// The connection string with any password removed, safe to store and display.
pub fn without_password(input: &str) -> String {
    let input = input.trim();
    if is_url(input) {
        let Some((scheme, rest)) = input.split_once("://") else {
            return input.to_owned();
        };
        let (authority_and_path, query) = match rest.split_once('?') {
            Some((head, query)) => (head, Some(query)),
            None => (rest, None),
        };
        let (authority, path) = match authority_and_path.split_once('/') {
            Some((authority, path)) => (authority, Some(path)),
            None => (authority_and_path, None),
        };
        let authority = match authority.rsplit_once('@') {
            Some((userinfo, hosts)) => {
                let user = userinfo.split_once(':').map_or(userinfo, |(user, _)| user);
                format!("{user}@{hosts}")
            }
            None => authority.to_owned(),
        };
        let query = query.map(|query| {
            query
                .split('&')
                .filter(|pair| !pair.starts_with("password="))
                .collect::<Vec<_>>()
                .join("&")
        });
        let mut out = format!("{scheme}://{authority}");
        if let Some(path) = path {
            out.push('/');
            out.push_str(path);
        }
        if let Some(query) = query.filter(|query| !query.is_empty()) {
            out.push('?');
            out.push_str(&query);
        }
        out
    } else {
        tokenize_key_value(input)
            .map(|pairs| {
                pairs
                    .into_iter()
                    .filter(|(key, _)| key != "password")
                    .map(|(key, raw)| format!("{key}={raw}"))
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .unwrap_or_else(|_| input.to_owned())
    }
}

/// Builds a connection string from libpq environment variables when none is given:
/// `DATABASE_URL`, then `PGHOST`/`PGPORT`/`PGUSER`/`PGPASSWORD`/`PGDATABASE`/`PGSSLMODE`/….
pub fn connection_string_from_env() -> Option<String> {
    from_env_with(|name| std::env::var(name).ok())
}

fn from_env_with(get: impl Fn(&str) -> Option<String>) -> Option<String> {
    if let Some(url) = get("DATABASE_URL").filter(|value| !value.trim().is_empty()) {
        return Some(url);
    }
    const VARIABLES: [(&str, &str); 10] = [
        ("PGHOST", "host"),
        ("PGHOSTADDR", "hostaddr"),
        ("PGPORT", "port"),
        ("PGUSER", "user"),
        ("PGPASSWORD", "password"),
        ("PGDATABASE", "dbname"),
        ("PGSSLMODE", "sslmode"),
        ("PGSSLROOTCERT", "sslrootcert"),
        ("PGSSLCERT", "sslcert"),
        ("PGSSLKEY", "sslkey"),
    ];
    let pairs = VARIABLES
        .iter()
        .filter_map(|(variable, key)| {
            let value = get(variable)?;
            let escaped = value.replace('\\', "\\\\").replace('\'', "\\'");
            Some(format!("{key}='{escaped}'"))
        })
        .collect::<Vec<_>>();
    let has_target = ["PGHOST", "PGHOSTADDR", "PGDATABASE", "PGPORT"]
        .iter()
        .any(|variable| get(variable).is_some());
    has_target.then(|| pairs.join(" "))
}

/// libpq's password file: `PGPASSFILE` or `~/.pgpass`, lines `host:port:db:user:password`.
fn pgpass_lookup(config: &tokio_postgres::Config) -> Option<String> {
    let path = std::env::var_os("PGPASSFILE")
        .map(PathBuf::from)
        .or_else(|| dirs::home_dir().map(|home| home.join(".pgpass")))?;
    let contents = std::fs::read_to_string(path).ok()?;
    let host = match config.get_hosts().first()? {
        tokio_postgres::config::Host::Tcp(name) => name.clone(),
        #[cfg(unix)]
        tokio_postgres::config::Host::Unix(_) => "localhost".to_owned(),
    };
    let port = config
        .get_ports()
        .first()
        .copied()
        .unwrap_or(5432)
        .to_string();
    let user = config.get_user()?.to_owned();
    let database = config.get_dbname().unwrap_or(&user).to_owned();
    pgpass_match(&contents, [&host, &port, &database, &user])
}

fn pgpass_match(contents: &str, wanted: [&str; 4]) -> Option<String> {
    contents.lines().find_map(|line| {
        if line.trim_start().starts_with('#') || line.trim().is_empty() {
            return None;
        }
        let fields = split_pgpass_line(line);
        if fields.len() != 5 {
            return None;
        }
        let matches = fields[..4]
            .iter()
            .zip(wanted)
            .all(|(field, wanted)| field == "*" || field == wanted);
        matches.then(|| fields[4].clone())
    })
}

fn split_pgpass_line(line: &str) -> Vec<String> {
    let mut fields = vec![String::new()];
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                if let Some(next) = chars.next() {
                    fields.last_mut().expect("at least one field").push(next);
                }
            }
            ':' if fields.len() < 5 => fields.push(String::new()),
            _ => fields.last_mut().expect("at least one field").push(c),
        }
    }
    fields
}

fn is_url(input: &str) -> bool {
    input.starts_with("postgres://") || input.starts_with("postgresql://")
}

const EXTRACTED_KEYS: [&str; 4] = ["sslmode", "sslrootcert", "sslcert", "sslkey"];

type Split = (String, Vec<(String, String)>);

fn split_url(input: &str) -> Result<Split, ConnectError> {
    let Some((base, query)) = input.split_once('?') else {
        return Ok((input.to_owned(), Vec::new()));
    };
    let mut kept = Vec::new();
    let mut extracted = Vec::new();
    for pair in query.split('&').filter(|pair| !pair.is_empty()) {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        if EXTRACTED_KEYS.contains(&key) {
            extracted.push((key.to_owned(), percent_decode(value)));
        } else {
            kept.push(pair);
        }
    }
    let passthrough = if kept.is_empty() {
        base.to_owned()
    } else {
        format!("{base}?{}", kept.join("&"))
    };
    Ok((passthrough, extracted))
}

fn split_key_value(input: &str) -> Result<Split, ConnectError> {
    let mut kept = Vec::new();
    let mut extracted = Vec::new();
    for (key, raw) in tokenize_key_value(input)? {
        if EXTRACTED_KEYS.contains(&key.as_str()) {
            extracted.push((key, unquote(&raw)));
        } else {
            kept.push(format!("{key}={raw}"));
        }
    }
    Ok((kept.join(" "), extracted))
}

/// Splits `key=value key2='quoted value'` into pairs, keeping each raw value (with quotes).
fn tokenize_key_value(input: &str) -> Result<Vec<(String, String)>, ConnectError> {
    let mut pairs = Vec::new();
    let mut chars = input.chars().peekable();
    loop {
        while chars.next_if(|c| c.is_whitespace()).is_some() {}
        if chars.peek().is_none() {
            break;
        }
        let mut key = String::new();
        while let Some(c) = chars.next_if(|c| *c != '=' && !c.is_whitespace()) {
            key.push(c);
        }
        while chars.next_if(|c| c.is_whitespace()).is_some() {}
        if chars.next() != Some('=') {
            return Err(ConnectError::invalid(format!(
                "expected `=` after `{key}` in the connection string"
            ))
            .hint(
                "Use a URL (postgres://…) or key=value pairs such as host=localhost dbname=app",
            ));
        }
        while chars.next_if(|c| c.is_whitespace()).is_some() {}
        let mut raw = String::new();
        if chars.peek() == Some(&'\'') {
            raw.push(chars.next().unwrap_or('\''));
            let mut closed = false;
            while let Some(c) = chars.next() {
                raw.push(c);
                if c == '\\' {
                    if let Some(escaped) = chars.next() {
                        raw.push(escaped);
                    }
                } else if c == '\'' {
                    closed = true;
                    break;
                }
            }
            if !closed {
                return Err(ConnectError::invalid(
                    "unterminated quote in the connection string",
                ));
            }
        } else {
            while let Some(c) = chars.next_if(|c| !c.is_whitespace()) {
                raw.push(c);
            }
        }
        pairs.push((key, raw));
    }
    Ok(pairs)
}

fn unquote(raw: &str) -> String {
    let Some(inner) = raw.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')) else {
        return raw.to_owned();
    };
    let mut out = String::new();
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            if let Some(next) = chars.next() {
                out.push(next);
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%'
            && index + 2 < bytes.len()
            && let Some(byte) = std::str::from_utf8(&bytes[index + 1..index + 3])
                .ok()
                .and_then(|hex| u8::from_str_radix(hex, 16).ok())
        {
            out.push(byte);
            index += 3;
        } else {
            out.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn expand_path(value: &str) -> PathBuf {
    if let Some(rest) = value.strip_prefix("~/")
        && let Some(home) = dirs::home_dir()
    {
        return home.join(rest);
    }
    PathBuf::from(value)
}

fn file_error(parameter: &str, path: &Path, error: impl fmt::Display) -> ConnectError {
    ConnectError::tls(format!(
        "could not read {parameter} file {} ({error})",
        path.display()
    ))
}

/// libpq `require`/`prefer`: the channel is encrypted but the certificate is not checked.
/// Handshake signatures are still verified so the session keys are bound to the presented key.
#[derive(Debug)]
struct AcceptAnyCertificate {
    provider: Arc<CryptoProvider>,
}

impl ServerCertVerifier for AcceptAnyCertificate {
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls12_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls13_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

/// libpq `verify-ca`: the chain must be trusted, but the host name is not compared.
#[derive(Debug)]
struct IgnoreHostName {
    inner: Arc<WebPkiServerVerifier>,
}

impl ServerCertVerifier for IgnoreHostName {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        ocsp_response: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        match self.inner.verify_server_cert(
            end_entity,
            intermediates,
            server_name,
            ocsp_response,
            now,
        ) {
            Err(rustls::Error::InvalidCertificate(
                rustls::CertificateError::NotValidForName
                | rustls::CertificateError::NotValidForNameContext { .. },
            )) => Ok(ServerCertVerified::assertion()),
            other => other,
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.inner.verify_tls12_signature(message, cert, dss)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.inner.verify_tls13_signature(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.inner.supported_verify_schemes()
    }
}

/// A connection failure with a plain-language message and an optional next step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectError {
    pub message: String,
    pub hint: Option<String>,
    /// The server asked for a password that was missing or wrong; prompt for one.
    pub needs_password: bool,
}

impl ConnectError {
    fn invalid(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            hint: None,
            needs_password: false,
        }
    }

    fn tls(message: impl Into<String>) -> Self {
        Self::invalid(message)
    }

    fn hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    /// Classifies a driver error. Never includes the connection string.
    pub fn from_driver(error: &tokio_postgres::Error, target: &ConnectTarget) -> Self {
        let where_ = target.describe();
        if let Some(db) = error.as_db_error() {
            let code = db.code().code();
            let message = db.message().to_owned();
            let hint = match code {
                "28P01" => Some("The password is wrong for this user.".to_owned()),
                "28000" if message.contains("no encryption") || message.contains("SSL off") => {
                    Some("The server requires TLS. Add ?sslmode=require to the URL.".to_owned())
                }
                "28000" => Some(
                    "The server's pg_hba.conf does not allow this user/host/database combination."
                        .to_owned(),
                ),
                "3D000" => Some("Check the database name at the end of the URL.".to_owned()),
                "53300" => {
                    Some("The server has reached max_connections; try again later.".to_owned())
                }
                "57P03" => {
                    Some("The server is starting up or shutting down; retry shortly.".to_owned())
                }
                _ => db.hint().map(str::to_owned),
            };
            return Self {
                message: format!("{where_}: {message}"),
                hint,
                needs_password: code == "28P01",
            };
        }

        let summary = error.to_string();
        let detail = chain(error);
        let lower = detail.to_ascii_lowercase();
        if lower.contains("password missing") {
            return Self {
                message: format!("{where_}: the server requires a password"),
                hint: Some("Enter it when prompted, or add it to ~/.pgpass.".to_owned()),
                needs_password: true,
            };
        }
        let (message, hint) = if summary.contains("TLS handshake") || lower.contains("certificate")
        {
            tls_failure(&lower, target)
        } else if summary.contains("timeout") || lower.contains("timed out") {
            (
                format!("{where_}: the server did not respond in time"),
                Some(
                    "Check the host and port, and that any VPN or Tailscale tunnel is up."
                        .to_owned(),
                ),
            )
        } else if lower.contains("refused") {
            (
                format!("{where_}: connection refused"),
                Some("Nothing is listening on that port. Is PostgreSQL running, and is the port right?".to_owned()),
            )
        } else if lower.contains("failed to lookup")
            || lower.contains("nodename nor servname")
            || lower.contains("name or service not known")
            || lower.contains("no such host")
        {
            (
                format!("{where_}: the host name could not be resolved"),
                Some(
                    "Check the host spelling; for Tailscale, confirm MagicDNS is enabled."
                        .to_owned(),
                ),
            )
        } else if lower.contains("server does not support tls") {
            (
                format!("{where_}: the server does not support TLS"),
                Some(
                    "Use sslmode=prefer or sslmode=disable, or enable ssl on the server."
                        .to_owned(),
                ),
            )
        } else if lower.contains("unexpected eof") || lower.contains("connection reset") {
            (
                format!("{where_}: the connection was closed during startup"),
                Some(
                    "A proxy or tunnel may expect TLS first; try sslnegotiation=direct with sslmode=require."
                        .to_owned(),
                ),
            )
        } else {
            (format!("{where_}: {detail}"), None)
        };
        Self {
            message,
            hint,
            needs_password: false,
        }
    }

    pub fn display(&self) -> String {
        match &self.hint {
            Some(hint) => format!("{} — {hint}", self.message),
            None => self.message.clone(),
        }
    }
}

fn tls_failure(lower: &str, target: &ConnectTarget) -> (String, Option<String>) {
    let where_ = target.describe();
    if lower.contains("unknownissuer") || lower.contains("unknown issuer") {
        (
            format!("{where_}: the server certificate is not signed by a trusted CA"),
            Some(
                "Pass sslrootcert=/path/to/ca.pem, or use sslmode=require to encrypt without verification."
                    .to_owned(),
            ),
        )
    } else if lower.contains("notvalidforname") || lower.contains("not valid for name") {
        (
            format!("{where_}: the certificate does not match the host name"),
            Some(
                "Connect using the host name on the certificate, or use sslmode=verify-ca."
                    .to_owned(),
            ),
        )
    } else if lower.contains("expired") {
        (
            format!("{where_}: the server certificate has expired"),
            None,
        )
    } else if lower.contains("server does not support tls") || lower.contains("no tls") {
        (
            format!("{where_}: the server does not support TLS"),
            Some("Use sslmode=prefer or enable ssl on the server.".to_owned()),
        )
    } else {
        (
            format!("{where_}: TLS handshake failed ({lower})"),
            Some(format!(
                "Current sslmode is {}. Try sslmode=require, or sslnegotiation=direct for TLS-terminating proxies.",
                target.tls_mode.label()
            )),
        )
    }
}

/// Joins an error with its sources: `error connecting to server: Connection refused (os error 61)`.
pub fn chain(error: &(dyn StdError + 'static)) -> String {
    let mut text = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        let cause_text = cause.to_string();
        if !text.contains(&cause_text) {
            text.push_str(": ");
            text.push_str(&cause_text);
        }
        source = cause.source();
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn libpq_ssl_parameters_are_extracted_from_urls() {
        let target = ConnectTarget::parse(
            "postgres://u:p%40ss@db.example.com:6543/app?sslmode=verify-full&sslrootcert=%2Ftmp%2Fca.pem&application_name=x",
        )
        .unwrap();
        assert_eq!(target.tls_mode, TlsMode::VerifyFull);
        assert_eq!(target.files.root_cert.as_deref(), Some("/tmp/ca.pem"));
        assert_eq!(target.config.get_application_name(), Some("x"));
        assert_eq!(target.config.get_password(), Some(&b"p@ss"[..]));
        assert_eq!(target.config.get_ssl_mode(), SslMode::Require);
        assert_eq!(target.describe(), "db.example.com:6543/app");
    }

    #[test]
    fn defaults_match_libpq_and_add_a_timeout() {
        let target = ConnectTarget::parse("postgresql://localhost/app").unwrap();
        assert_eq!(target.tls_mode, TlsMode::Prefer);
        assert_eq!(target.config.get_ssl_mode(), SslMode::Prefer);
        assert_eq!(
            target.config.get_connect_timeout(),
            Some(&DEFAULT_CONNECT_TIMEOUT)
        );
        assert!(target.host_is_local());
        let explicit = ConnectTarget::parse("postgres://h/app?connect_timeout=3").unwrap();
        assert_eq!(
            explicit.config.get_connect_timeout(),
            Some(&Duration::from_secs(3))
        );
        assert!(!explicit.host_is_local());
    }

    #[test]
    fn key_value_strings_support_quotes_and_ssl_parameters() {
        let target = ConnectTarget::parse(
            "host=db port=5433 dbname=app user=me password='a b\\'c' sslmode=verify-ca sslrootcert='/x y/ca.pem'",
        )
        .unwrap();
        assert_eq!(target.tls_mode, TlsMode::VerifyCa);
        assert_eq!(target.files.root_cert.as_deref(), Some("/x y/ca.pem"));
        assert_eq!(target.config.get_password(), Some(&b"a b'c"[..]));
        assert_eq!(target.describe(), "db:5433/app");
    }

    #[test]
    fn invalid_inputs_explain_the_problem_without_echoing_secrets() {
        let error = ConnectTarget::parse("postgres://u:secret@h/app?sslmode=strict").unwrap_err();
        assert!(error.message.contains("sslmode `strict`"));
        let error = ConnectTarget::parse("postgres://u:secret@h/app?bogus=1").unwrap_err();
        assert!(error.message.contains("bogus"), "{error:?}");
        assert!(!error.display().contains("secret"));
        assert!(ConnectTarget::parse("   ").is_err());
        assert!(
            ConnectTarget::parse("host=x sslcert=/a")
                .unwrap()
                .tls_config()
                .is_err()
        );
    }

    #[test]
    fn passwords_are_removed_before_storing_connections() {
        assert_eq!(
            without_password("postgres://me:s3cr%40t@db:5432/app?sslmode=require&password=x"),
            "postgres://me@db:5432/app?sslmode=require"
        );
        assert_eq!(
            without_password("postgresql://db/app"),
            "postgresql://db/app"
        );
        assert_eq!(
            without_password("host=db password='a b' dbname=app"),
            "host=db dbname=app"
        );
    }

    #[test]
    fn environment_variables_build_a_connection_string() {
        let env = |pairs: &'static [(&'static str, &'static str)]| {
            move |name: &str| {
                pairs
                    .iter()
                    .find(|(key, _)| *key == name)
                    .map(|(_, value)| (*value).to_owned())
            }
        };
        assert_eq!(
            from_env_with(env(&[("DATABASE_URL", "postgres://a/b"), ("PGHOST", "x")])).as_deref(),
            Some("postgres://a/b")
        );
        let built = from_env_with(env(&[
            ("PGHOST", "db.tail1234.ts.net"),
            ("PGPASSWORD", "it's"),
            ("PGSSLMODE", "require"),
        ]))
        .unwrap();
        let target = ConnectTarget::parse(&built).unwrap();
        assert_eq!(target.tls_mode, TlsMode::Require);
        assert_eq!(target.config.get_password(), Some(&b"it's"[..]));
        assert_eq!(from_env_with(env(&[("PGPASSWORD", "x")])), None);
    }

    #[test]
    fn pgpass_lines_match_with_wildcards_and_escapes() {
        let file = "# comment\nother:5432:*:me:nope\ndb:*:app:me:p\\:w\nbad line\n";
        assert_eq!(
            pgpass_match(file, ["db", "5432", "app", "me"]).as_deref(),
            Some("p:w")
        );
        assert_eq!(pgpass_match(file, ["db", "5432", "app", "you"]), None);
    }

    #[test]
    fn tls_configs_are_built_for_each_mode() {
        for mode in ["prefer", "require", "verify-ca", "verify-full"] {
            let target = ConnectTarget::parse(&format!("postgres://h/app?sslmode={mode}")).unwrap();
            assert!(target.tls_config().unwrap().is_some(), "{mode}");
        }
        let direct =
            ConnectTarget::parse("postgres://h/app?sslmode=require&sslnegotiation=direct").unwrap();
        assert_eq!(
            direct.tls_config().unwrap().unwrap().alpn_protocols,
            vec![b"postgresql".to_vec()]
        );
        assert!(
            ConnectTarget::parse("postgres://h/app?sslmode=disable")
                .unwrap()
                .tls_config()
                .unwrap()
                .is_none()
        );
    }
}
