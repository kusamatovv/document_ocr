//! `RussianDocsOCR` service supervision and its asynchronous transport.
//!
//! The server owns the recognition service: by default it starts the vendored
//! `rdocs-service` binary on a free loopback port with a per-process API key,
//! polls its health until the models are loaded, sends every uploaded image to
//! `POST /api/v1/recognize`, and stops the child process when the transport is
//! dropped. The service runs in `PROCESSING_MODE=memory`, so images are not
//! stored.
//!
//! `DOCOCR_URL` and `DOCOCR_API_KEY` point the transport at an already running
//! REST service instead: nothing is started, and an explicit URL is never
//! silently replaced by the bundled path. Without them the binary, model
//! directory and ONNX Runtime are discovered relative to the repository and the
//! user profile, and the port, API key and data directory are generated for
//! each process.
//!
//! The service source is the upstream Go port pinned in
//! [`docs/Updating.md`](../docs/Updating.md);
//! build it with `go/build.ps1` or `go/build.sh`.

use std::{
    fmt::{self, Write as _},
    fs,
    net::TcpListener,
    path::{Path, PathBuf},
    process::{Command, ExitStatus, Stdio},
    sync::Mutex,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use crate::{
    DocumentOcrError, DocumentOcrFuture, DocumentRecognizer, Recognition, RecognitionField,
};
use command_group::{CommandGroup, GroupChild};
use reqwest::{Client, StatusCode};
use serde::Deserialize;
use tokio::sync::{OnceCell, Semaphore};

/// Service binary name without the platform suffix.
const SERVICE_NAME: &str = "rdocs-service";

/// Service path of the in-memory recognition endpoint.
const RECOGNIZE_PATH: &str = "/api/v1/recognize";

/// Environment variable with the origin of an already running service.
const SERVICE_URL_VAR: &str = "DOCOCR_URL";

/// Environment variable with the API key of an already running service.
const SERVICE_KEY_VAR: &str = "DOCOCR_API_KEY";

/// Total time allowed for one recognition request.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(180);

/// Time allowed for the service to load its models.
const STARTUP_TIMEOUT: Duration = Duration::from_secs(120);

/// Poll interval while waiting for the runtime.
const HEALTH_INTERVAL: Duration = Duration::from_millis(500);

/// Time allowed for one health request.
const HEALTH_TIMEOUT: Duration = Duration::from_secs(2);

/// Prefix of the per-process data directory.
const DATA_PREFIX: &str = "kusamatovv-dococr-";

/// Recognition requests allowed to run at once.
const MAX_CONCURRENT_RECOGNITIONS: usize = 4;

/// Service settings that the server owns and must not inherit from the process.
const SERVICE_VARIABLES: &[&str] = &[
    "AUTH_PIN",
    "JWT_SECRET",
    "JWT_ALGORITHM",
    "JWT_EXPIRE_MINUTES",
    "DEFAULT_API_KEY",
    "AUTH_MODE",
    "ADMIN_USERNAME",
    "ADMIN_PASSWORD",
    "LOGIN_MAX_ATTEMPTS",
    "LOGIN_LOCKOUT_SECONDS",
    "PROCESSING_MODE",
    "RECOGNIZE_WAIT_SEC",
    "RECOGNITION_JOURNAL_MAX",
    "DATABASE_CONNECTIONSTRING",
    "RUSSIANDOCS_DATABASE_CONNECTIONSTRING",
    "DATA_DIR",
    "DATA_WIPE_ON_START",
    "MAX_UPLOAD_MB",
    "SEED_SAMPLES",
    "COMPUTE_DEVICE",
    "MODEL_FORMAT",
    "OCR_MODE",
    "PIPELINE_POOL_SIZE",
    "WARMUP_IMAGE",
    "JOB_TIMEOUT_SEC",
    "MAX_RETRIES",
    "DOCCONF",
    "IMG_SIZE",
    "LOG_LEVEL",
    "CORS_ALLOWED_ORIGINS",
    "GIT_COMMIT",
    "RDOCS_REPO_ROOT",
    "RDOCS_MODELS_ROOT",
    "DOCOCR_URL",
    "DOCOCR_API_KEY",
    "ORT_DLL",
    "ORT_SO",
];

/// Failure while starting or calling the recognition service.
#[derive(Debug, thiserror::Error)]
enum DocumentOcrServiceError {
    /// The bundled service binary was not found.
    #[error("не найден исполняемый файл сервиса распознавания: {0}")]
    Binary(PathBuf),
    /// The model directory was not found.
    #[error("не найдены модели распознавания: {0}")]
    Models(PathBuf),
    /// ONNX Runtime was not found.
    #[error("не найден ONNX Runtime: {0}")]
    Runtime(PathBuf),
    /// The child process could not be started or managed.
    #[error("не удалось запустить сервис распознавания: {0}")]
    Io(#[from] std::io::Error),
    /// The per-process API key could not be generated.
    #[error("не удалось сгенерировать ключ API: {0}")]
    Random(String),
    /// The external service configuration is invalid.
    #[error("некорректная настройка сервиса распознавания: {0}")]
    Configuration(String),
    /// The service did not become ready in time.
    #[error("сервис распознавания не запустился за {0} секунд")]
    StartupTimeout(u64),
    /// The service reported a startup problem.
    #[error("{0}")]
    Startup(String),
    /// The HTTP request failed.
    #[error("не удалось обратиться к сервису распознавания: {0}")]
    Request(#[from] reqwest::Error),
    /// The service rejected the request.
    #[error("{message}")]
    Status {
        /// HTTP status returned by the service.
        status: StatusCode,
        /// Russian explanation shown to the user.
        message: String,
        /// Original service detail kept for diagnostics.
        detail: String,
    },
    /// The service returned a body that is not the expected JSON.
    #[error("некорректный ответ сервиса распознавания: {0}")]
    Response(#[from] serde_json::Error),
}

/// Asynchronous transport over the supervised recognition service.
pub struct DocumentOcrTransport {
    service: Option<DocumentOcrService>,
    problem: Option<String>,
    permits: Semaphore,
}

impl fmt::Debug for DocumentOcrTransport {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("DocumentOcrTransport")
            .field("available", &self.service.is_some())
            .finish_non_exhaustive()
    }
}

impl Default for DocumentOcrTransport {
    fn default() -> Self {
        Self::new()
    }
}

impl DocumentOcrTransport {
    /// Connects to the recognition service, recording (not failing on) an
    /// unavailable engine.
    pub fn new() -> Self {
        let permits = Semaphore::new(MAX_CONCURRENT_RECOGNITIONS);
        match Self::connect() {
            Ok(service) => Self {
                service: Some(service),
                problem: None,
                permits,
            },
            Err(error) => {
                tracing::warn!(%error, "document recognition is unavailable");
                Self {
                    service: None,
                    problem: Some(error.to_string()),
                    permits,
                }
            }
        }
    }

    /// Connects to a configured external service or starts the bundled one.
    ///
    /// An explicit [`SERVICE_URL_VAR`] wins: the bundled service is not started
    /// as a fallback, so a misconfigured external service is reported instead of
    /// silently running a second recognition pipeline.
    fn connect() -> Result<DocumentOcrService, DocumentOcrServiceError> {
        match ExternalService::from_env()? {
            Some(config) => DocumentOcrService::external(&config),
            None => DocumentOcrService::start(),
        }
    }
}

/// Address and credentials of an already running recognition service.
struct ExternalService {
    /// Service root without a trailing slash, for example `http://127.0.0.1:8002`.
    origin: String,
    /// API key sent in the `X-API-Key` header.
    api_key: String,
}

impl fmt::Debug for ExternalService {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ExternalService")
            .field("origin", &self.origin)
            .field("api_key", &"<redacted>")
            .finish_non_exhaustive()
    }
}

impl ExternalService {
    /// Reads the external service address from the environment.
    ///
    /// Returns `None` when `DOCOCR_URL` is unset or empty, meaning the bundled
    /// service is used.
    ///
    /// # Errors
    ///
    /// Returns [`DocumentOcrServiceError::Configuration`] when the URL is not
    /// an absolute HTTP(S) origin or the API key is missing.
    fn from_env() -> Result<Option<Self>, DocumentOcrServiceError> {
        match std::env::var(SERVICE_URL_VAR) {
            Ok(url) if url.trim().is_empty() => Ok(None),
            Ok(url) => {
                let key = std::env::var(SERVICE_KEY_VAR).ok();
                Self::parse(&url, key.as_deref()).map(Some)
            }
            Err(std::env::VarError::NotPresent) => Ok(None),
            Err(error) => Err(DocumentOcrServiceError::Configuration(error.to_string())),
        }
    }

    /// Validates an explicit service origin and API key.
    ///
    /// # Errors
    ///
    /// Returns [`DocumentOcrServiceError::Configuration`] when the URL is not
    /// an absolute HTTP(S) origin or the API key is empty.
    fn parse(url: &str, api_key: Option<&str>) -> Result<Self, DocumentOcrServiceError> {
        let origin = url.trim().trim_end_matches('/');
        let parsed = reqwest::Url::parse(origin).map_err(|error| {
            DocumentOcrServiceError::Configuration(format!("{SERVICE_URL_VAR}: {error}"))
        })?;
        if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
            return Err(DocumentOcrServiceError::Configuration(format!(
                "{SERVICE_URL_VAR}: нужен абсолютный адрес http(s)"
            )));
        }
        if parsed.query().is_some() || parsed.fragment().is_some() {
            return Err(DocumentOcrServiceError::Configuration(format!(
                "{SERVICE_URL_VAR}: адрес не должен содержать query или fragment"
            )));
        }
        let api_key = api_key
            .map(str::trim)
            .filter(|key| !key.is_empty())
            .ok_or_else(|| {
                DocumentOcrServiceError::Configuration(format!(
                    "{SERVICE_KEY_VAR}: не задан ключ API внешнего сервиса"
                ))
            })?;
        Ok(Self {
            origin: origin.to_string(),
            api_key: api_key.to_string(),
        })
    }
}

impl DocumentRecognizer for DocumentOcrTransport {
    fn recognize(&self, image: bytes::Bytes) -> DocumentOcrFuture<'_, Recognition> {
        Box::pin(async move {
            if image.is_empty() {
                return Err(DocumentOcrError::EmptyImage);
            }
            let Some(service) = &self.service else {
                return Err(DocumentOcrError::Recognition(
                    self.problem
                        .clone()
                        .unwrap_or_else(|| "Движок распознавания недоступен".to_string()),
                ));
            };
            let _permit = self
                .permits
                .acquire()
                .await
                .map_err(|error| DocumentOcrError::Recognition(error.to_string()))?;
            service
                .wait_ready()
                .await
                .map_err(|error| DocumentOcrError::Recognition(error.to_string()))?;
            service
                .recognize(image)
                .await
                .map_err(|error| DocumentOcrError::Recognition(error.to_string()))
        })
    }
}

/// Caches the service readiness probe outcome across recognition calls.
#[derive(Debug, Default)]
struct Readiness {
    state: OnceCell<Result<(), String>>,
}

impl Readiness {
    fn new() -> Self {
        Self::default()
    }

    /// Runs `probe` once and returns the cached outcome on later calls.
    async fn wait<F, Fut>(&self, probe: F) -> Result<(), DocumentOcrServiceError>
    where
        F: FnOnce() -> Fut,
        Fut: core::future::Future<Output = Result<(), DocumentOcrServiceError>>,
    {
        let state = self
            .state
            .get_or_init(|| async { probe().await.map_err(|error| error.to_string()) })
            .await;
        state.clone().map_err(DocumentOcrServiceError::Startup)
    }

    fn is_ready(&self) -> bool {
        self.state.get().is_some_and(Result::is_ok)
    }
}

/// Recognition service endpoint and its HTTP client.
struct DocumentOcrService {
    /// Child process of the bundled service; `None` for an external service.
    process: Option<BundledProcess>,
    endpoint: String,
    health_endpoint: String,
    api_key: String,
    client: Client,
    readiness: Readiness,
}

/// Child process of the bundled service and its temporary data directory.
struct BundledProcess {
    child: Mutex<GroupChild>,
    temp_dir: PathBuf,
}

impl fmt::Debug for DocumentOcrService {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("DocumentOcrService")
            .field("endpoint", &self.endpoint)
            .field("bundled", &self.process.is_some())
            .field("ready", &self.readiness.is_ready())
            .finish_non_exhaustive()
    }
}

impl DocumentOcrService {
    /// Starts the bundled service and returns a client for it.
    ///
    /// # Errors
    ///
    /// Returns an error when the binary, models or ONNX Runtime cannot be
    /// found, when the child process cannot be started, or when the per-process
    /// settings cannot be generated.
    fn start() -> Result<Self, DocumentOcrServiceError> {
        let binary = Self::find_binary()?;
        let models_root = Self::find_models_root(&binary)?;
        let runtime = Self::find_runtime(&binary)?;
        let port = Self::free_port()?;
        let temp_dir = Self::temp_dir()?;
        let api_key = Self::random_key()?;
        let auth_pin = Self::random_key()?;
        let jwt_secret = Self::random_key()?;
        let address = format!("127.0.0.1:{port}");
        let endpoint = format!("http://{address}{RECOGNIZE_PATH}");
        let health_endpoint = format!("http://{address}/health");
        let client = Self::client()?;

        let mut command = Command::new(&binary);
        command.arg("--addr").arg(&address);
        for variable in SERVICE_VARIABLES {
            command.env_remove(variable);
        }
        command.env("PROCESSING_MODE", "memory");
        command.env("AUTH_MODE", "pin");
        command.env("AUTH_PIN", &auth_pin);
        command.env("JWT_SECRET", &jwt_secret);
        command.env("DEFAULT_API_KEY", &api_key);
        command.env("DATA_DIR", &temp_dir);
        command.env("DATA_WIPE_ON_START", "1");
        command.env("SEED_SAMPLES", "-1");
        command.env("MAX_UPLOAD_MB", "32");
        command.env("PIPELINE_POOL_SIZE", "1");
        command.env("COMPUTE_DEVICE", "auto");
        command.env("MODEL_FORMAT", "ONNX");
        command.env("OCR_MODE", "accurate");
        command.env("DOCCONF", "0.5");
        command.env("IMG_SIZE", "1500");
        command.env("RECOGNIZE_WAIT_SEC", "30");
        command.env("JOB_TIMEOUT_SEC", "120");
        command.env("LOG_LEVEL", "WARN");
        command.env("RDOCS_MODELS_ROOT", &models_root);
        #[cfg(windows)]
        command.env("ORT_DLL", &runtime);
        #[cfg(not(windows))]
        command.env("ORT_SO", &runtime);
        command.stdout(Stdio::null()).stderr(Stdio::inherit());

        let mut group = command.group();
        #[cfg(windows)]
        group.kill_on_drop(true);
        let child = group.spawn()?;
        Ok(Self {
            process: Some(BundledProcess {
                child: Mutex::new(child),
                temp_dir,
            }),
            endpoint,
            health_endpoint,
            api_key,
            client,
            readiness: Readiness::new(),
        })
    }

    /// Connects to an already running service without starting a process.
    ///
    /// # Errors
    ///
    /// Returns [`DocumentOcrServiceError::Request`] when the pooled HTTP client
    /// cannot be built.
    fn external(config: &ExternalService) -> Result<Self, DocumentOcrServiceError> {
        Ok(Self {
            process: None,
            endpoint: format!("{}{RECOGNIZE_PATH}", config.origin),
            health_endpoint: format!("{}/health", config.origin),
            api_key: config.api_key.clone(),
            client: Self::client()?,
            readiness: Readiness::new(),
        })
    }

    /// Builds the pooled HTTP client with the request timeouts.
    ///
    /// # Errors
    ///
    /// Returns [`DocumentOcrServiceError::Request`] when the TLS backend or the
    /// client configuration is invalid.
    fn client() -> Result<Client, DocumentOcrServiceError> {
        Ok(Client::builder()
            .timeout(REQUEST_TIMEOUT)
            .connect_timeout(Duration::from_secs(5))
            .pool_idle_timeout(Duration::from_secs(90))
            .pool_max_idle_per_host(MAX_CONCURRENT_RECOGNITIONS)
            .tcp_keepalive(Duration::from_secs(60))
            .build()?)
    }

    /// Waits until the service runtime is ready.
    ///
    /// The startup check runs once: later calls reuse its success or failure.
    ///
    /// # Errors
    ///
    /// Returns an error when the process exits, reports a runtime error, or does
    /// not become ready within [`STARTUP_TIMEOUT`].
    async fn wait_ready(&self) -> Result<(), DocumentOcrServiceError> {
        self.readiness.wait(|| self.probe_ready()).await
    }

    /// Polls the service health until it is ready or startup fails.
    async fn probe_ready(&self) -> Result<(), DocumentOcrServiceError> {
        let deadline = Instant::now() + STARTUP_TIMEOUT;
        loop {
            match self.health().await {
                Some(Health::Ready) => return Ok(()),
                Some(Health::Error) => {
                    return Err(DocumentOcrServiceError::Startup(
                        "сервис распознавания не смог загрузить модели".to_string(),
                    ));
                }
                Some(Health::Initializing) | None => {}
            }

            if let Some(status) = self.try_wait()? {
                return Err(DocumentOcrServiceError::Startup(format!(
                    "процесс сервиса распознавания завершился: {status}"
                )));
            }
            if Instant::now() >= deadline {
                return Err(DocumentOcrServiceError::StartupTimeout(
                    STARTUP_TIMEOUT.as_secs(),
                ));
            }
            tokio::time::sleep(HEALTH_INTERVAL).await;
        }
    }

    /// Recognizes one document image.
    ///
    /// # Errors
    ///
    /// Returns [`DocumentOcrServiceError::Request`] when the service is
    /// unreachable, [`DocumentOcrServiceError::Status`] when the service
    /// rejects the image, and [`DocumentOcrServiceError::Response`] when the
    /// answer is not valid JSON.
    async fn recognize(&self, image: bytes::Bytes) -> Result<Recognition, DocumentOcrServiceError> {
        let response = self
            .client
            .post(&self.endpoint)
            .header("X-API-Key", &self.api_key)
            .header(reqwest::header::CONTENT_TYPE, "application/octet-stream")
            .body(image)
            .send()
            .await?;

        let status = response.status();
        let body = response.bytes().await?;
        if !status.is_success() {
            let detail = Self::error_detail(&body);
            tracing::warn!(
                status = status.as_u16(),
                detail = %detail,
                "document recognition service rejected the request"
            );
            return Err(DocumentOcrServiceError::from_status(status, detail));
        }

        let answer: RecognizeResponse = serde_json::from_slice(&body)?;
        Ok(answer.into())
    }

    /// Finds the bundled service binary.
    fn find_binary() -> Result<PathBuf, DocumentOcrServiceError> {
        let name = format!("{SERVICE_NAME}{}", std::env::consts::EXE_SUFFIX);
        let manifest_binary = service_root().join("go").join("bin").join(&name);

        let mut candidates = Vec::new();
        if let Ok(executable) = std::env::current_exe()
            && let Some(directory) = executable.parent()
        {
            candidates.push(directory.join(&name));
        }
        candidates.push(manifest_binary.clone());

        for candidate in &candidates {
            if candidate.is_file() {
                return Ok(candidate.clone());
            }
        }
        Err(DocumentOcrServiceError::Binary(manifest_binary))
    }

    /// Finds the root containing `document_processing/models`.
    fn find_models_root(binary: &Path) -> Result<PathBuf, DocumentOcrServiceError> {
        let mut candidates = Vec::new();
        if let Some(directory) = binary.parent() {
            candidates.push(directory.to_path_buf());
        }
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            candidates.push(PathBuf::from(local).join("RussianDocsOCR"));
        }
        if let Some(home) = std::env::var_os("HOME") {
            candidates.push(
                PathBuf::from(home)
                    .join(".local")
                    .join("share")
                    .join("RussianDocsOCR"),
            );
        }
        let manifest = service_root();
        candidates.extend(manifest.ancestors().take(8).map(Path::to_path_buf));

        for candidate in &candidates {
            if candidate
                .join("document_processing")
                .join("models")
                .is_dir()
            {
                return Ok(candidate.clone());
            }
        }
        Err(DocumentOcrServiceError::Models(manifest.clone()))
    }

    /// Finds the ONNX Runtime shared library.
    fn find_runtime(binary: &Path) -> Result<PathBuf, DocumentOcrServiceError> {
        let names: &[&str] = if cfg!(windows) {
            &["onnxruntime.dll"]
        } else if cfg!(target_os = "macos") {
            &["libonnxruntime.dylib"]
        } else {
            &[
                "libonnxruntime.so",
                "libonnxruntime.so.1",
                "libonnxruntime.so.1.21.1",
            ]
        };

        let mut candidates = Vec::new();
        if let Some(directory) = binary.parent() {
            candidates.extend(names.iter().map(|name| directory.join(name)));
        }
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            let directory = PathBuf::from(local).join("RussianDocsOCR");
            candidates.extend(names.iter().map(|name| directory.join(name)));
        }
        if let Some(home) = std::env::var_os("HOME") {
            let directory = PathBuf::from(home)
                .join(".local")
                .join("share")
                .join("RussianDocsOCR");
            candidates.extend(names.iter().map(|name| directory.join(name)));
        }
        if let Some(path) = std::env::var_os("PATH") {
            for directory in std::env::split_paths(&path) {
                candidates.extend(names.iter().map(|name| directory.join(name)));
            }
        }

        for candidate in &candidates {
            if candidate.is_file() {
                return Ok(candidate.clone());
            }
        }
        Err(DocumentOcrServiceError::Runtime(PathBuf::from(names[0])))
    }

    /// Binds a loopback port and returns it for the child process.
    fn free_port() -> Result<u16, DocumentOcrServiceError> {
        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        let port = listener.local_addr()?.port();
        Ok(port)
    }

    /// Creates a unique data directory for one service process.
    fn temp_dir() -> Result<PathBuf, DocumentOcrServiceError> {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |duration| duration.as_nanos());
        let directory =
            std::env::temp_dir().join(format!("{DATA_PREFIX}{}-{nanos}", std::process::id()));
        fs::create_dir_all(&directory)?;
        Ok(directory)
    }

    /// Generates an unpredictable API key for the loopback service.
    fn random_key() -> Result<String, DocumentOcrServiceError> {
        let mut bytes = [0_u8; 32];
        getrandom::fill(&mut bytes)
            .map_err(|error| DocumentOcrServiceError::Random(error.to_string()))?;

        let mut key = String::with_capacity(4 + bytes.len() * 2);
        key.push_str("rdk_");
        for byte in bytes {
            write!(&mut key, "{byte:02x}").expect("запись в String не может завершиться ошибкой");
        }
        Ok(key)
    }

    /// Reads the service health state from its public endpoint.
    async fn health(&self) -> Option<Health> {
        let response = self
            .client
            .get(&self.health_endpoint)
            .timeout(HEALTH_TIMEOUT)
            .send()
            .await
            .ok()?;
        if !response.status().is_success() {
            return None;
        }
        let body: HealthBody = response.json().await.ok()?;
        Some(match body.runtime.as_str() {
            "ready" => Health::Ready,
            "error" => Health::Error,
            _ => Health::Initializing,
        })
    }

    /// Returns the exit status when the child process has already stopped.
    fn try_wait(&self) -> Result<Option<ExitStatus>, DocumentOcrServiceError> {
        let Some(process) = &self.process else {
            return Ok(None);
        };
        let mut child = process.child.lock().map_err(|_| {
            DocumentOcrServiceError::Startup("блокировка процесса сервиса нарушена".to_string())
        })?;
        Ok(child.try_wait()?)
    }

    /// Reads `detail` from the service error body.
    ///
    /// The service answers with either a string or `FastAPI`'s validation list.
    fn error_detail(body: &[u8]) -> String {
        #[derive(Deserialize)]
        struct ErrorBody {
            detail: serde_json::Value,
        }

        let detail = serde_json::from_slice::<ErrorBody>(body)
            .ok()
            .and_then(|body| match body.detail {
                serde_json::Value::String(text) => Some(text),
                serde_json::Value::Array(items) => items
                    .first()
                    .and_then(|item| item.get("msg"))
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_owned),
                _ => None,
            })
            .unwrap_or_else(|| String::from_utf8_lossy(body).into_owned());
        detail.chars().take(200).collect()
    }
}

impl Drop for BundledProcess {
    #[expect(
        clippy::let_underscore_must_use,
        reason = "Drop cannot report failures: the child is already being torn down and the temp directory removal is best-effort"
    )]
    fn drop(&mut self) {
        if let Ok(mut child) = self.child.lock() {
            let _ = child.kill();
            let _ = child.wait();
        }
        let _ = fs::remove_dir_all(&self.temp_dir);
    }
}

impl DocumentOcrServiceError {
    /// Builds a refusal with a Russian explanation for the user.
    fn from_status(status: StatusCode, detail: String) -> Self {
        let message = match status.as_u16() {
            401 | 403 => "сервис распознавания отклонил ключ API".to_string(),
            413 => "изображение превышает допустимый размер".to_string(),
            415 => "сервис распознавания не поддерживает формат изображения".to_string(),
            422 => "сервис распознавания не смог обработать изображение".to_string(),
            503 => "сервис распознавания занят, повторите попытку".to_string(),
            504 => "распознавание заняло слишком много времени".to_string(),
            code => format!("сервис распознавания вернул ошибку {code}"),
        };
        Self::Status {
            status,
            message,
            detail,
        }
    }
}

/// The root of the document OCR crate.
fn service_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// State reported by `GET /health`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Health {
    /// Models are still loading.
    Initializing,
    /// The runtime accepts recognition requests.
    Ready,
    /// Model loading failed.
    Error,
}

/// Health answer of the service.
#[derive(Debug, Deserialize)]
struct HealthBody {
    #[serde(default)]
    runtime: String,
}

/// One successful answer of `POST /api/v1/recognize`.
#[derive(Debug, Deserialize)]
struct RecognizeResponse {
    #[serde(default)]
    doc_type: Option<String>,
    #[serde(default)]
    recognised: bool,
    #[serde(default)]
    fields: Vec<RecognizeField>,
}

/// One recognized field of the service answer.
#[derive(Debug, Deserialize)]
struct RecognizeField {
    #[serde(default)]
    name: String,
    #[serde(default)]
    display: String,
    #[serde(default)]
    value: Option<String>,
    /// Per-field confidence (`conf` in the service JSON); `None`/`null`
    /// when no detection box owns the field's text.
    #[serde(default)]
    conf: Option<f64>,
}

impl From<RecognizeResponse> for Recognition {
    fn from(response: RecognizeResponse) -> Self {
        let RecognizeResponse {
            doc_type,
            recognised,
            fields,
        } = response;
        let doc_type = doc_type.filter(|value| recognised && !value.is_empty() && value != "NONE");
        let fields = fields
            .into_iter()
            .map(|field| RecognitionField {
                name: field.name,
                display: field.display,
                value: field.value,
                confidence: field.conf,
            })
            .collect();
        Self { doc_type, fields }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use serde_json::json;

    use super::*;

    #[tokio::test]
    async fn readiness_probe_runs_once_on_failure() {
        let readiness = Readiness::new();
        let calls = AtomicUsize::new(0);
        let first = readiness
            .wait(|| async {
                calls.fetch_add(1, Ordering::SeqCst);
                Err(DocumentOcrServiceError::StartupTimeout(
                    STARTUP_TIMEOUT.as_secs(),
                ))
            })
            .await
            .expect_err("the startup failure must be reported");
        let second = readiness
            .wait(|| async {
                calls.fetch_add(1, Ordering::SeqCst);
                Ok(())
            })
            .await
            .expect_err("the cached startup failure must be returned again");

        assert_eq!(
            calls.load(Ordering::SeqCst),
            1,
            "the readiness probe must not run again after a failure"
        );
        assert_eq!(
            first.to_string(),
            second.to_string(),
            "later calls must see the same startup error"
        );
    }

    #[test]
    fn response_maps_doc_type_and_fields() {
        let answer: RecognizeResponse = serde_json::from_value(json!({
            "doc_type": "STS_2019",
            "recognised": true,
            "fields": [
                {"name": "Last_name_ru", "display": "Фамилия", "value": "ИВАНОВ", "conf": 0.97}
            ]
        }))
        .expect("ответ сервиса");

        let recognition = Recognition::from(answer);

        assert_eq!(
            recognition.doc_type.as_deref(),
            Some("STS_2019"),
            "тип документа сохраняется"
        );
        assert_eq!(
            recognition.fields,
            vec![RecognitionField {
                name: "Last_name_ru".to_string(),
                display: "Фамилия".to_string(),
                value: Some("ИВАНОВ".to_string()),
                confidence: Some(0.97),
            }],
            "поля сохраняют порядок и значения"
        );
    }

    #[test]
    fn missing_or_null_confidence_stays_unknown() {
        for fields in [
            json!([{"name": "a", "display": "A", "value": "1"}]),
            json!([{"name": "a", "display": "A", "value": "1", "conf": null}]),
        ] {
            let answer: RecognizeResponse = serde_json::from_value(json!({
                "doc_type": "STS_2019",
                "recognised": true,
                "fields": fields,
            }))
            .expect("ответ сервиса");

            let recognition = Recognition::from(answer);

            assert_eq!(
                recognition.fields[0].confidence, None,
                "field without conf keeps confidence unknown, not zero"
            );
        }
    }

    #[test]
    fn unrecognised_document_has_no_type() {
        let answer: RecognizeResponse = serde_json::from_value(json!({
            "doc_type": "NONE",
            "recognised": false,
            "fields": []
        }))
        .expect("ответ сервиса");

        let recognition = Recognition::from(answer);

        assert_eq!(recognition.doc_type, None, "NONE не показывается как тип");
        assert!(recognition.fields.is_empty(), "полей нет");
    }

    #[test]
    fn error_detail_reads_a_string() {
        let detail =
            DocumentOcrService::error_detail(br#"{"detail":"The image could not be decoded"}"#);

        assert_eq!(
            detail, "The image could not be decoded",
            "строка detail читается"
        );
    }

    #[test]
    fn error_detail_reads_a_validation_list() {
        let detail = DocumentOcrService::error_detail(
            br#"{"detail":[{"loc":["query","images"],"msg":"Input should be a valid boolean"}]}"#,
        );

        assert_eq!(
            detail, "Input should be a valid boolean",
            "сообщение из списка читается"
        );
    }

    #[test]
    fn busy_status_has_a_russian_message() {
        let error = DocumentOcrServiceError::from_status(
            StatusCode::SERVICE_UNAVAILABLE,
            "busy".to_string(),
        );

        assert_eq!(
            error.to_string(),
            "сервис распознавания занят, повторите попытку",
            "занятость объясняется по-русски"
        );
    }

    #[test]
    fn random_key_has_the_service_prefix() {
        let key = DocumentOcrService::random_key().expect("случайный ключ");

        assert!(key.starts_with("rdk_"), "ключ начинается с rdk_");
        assert_eq!(key.len(), 4 + 64, "ключ содержит 32 случайных байта");
    }

    #[test]
    fn external_service_builds_rest_endpoints_from_the_origin() {
        let config = ExternalService::parse("http://127.0.0.1:8002/", Some("rdk_test"))
            .expect("корректный адрес сервиса");
        let service = DocumentOcrService::external(&config).expect("клиент внешнего сервиса");

        assert_eq!(
            config.origin, "http://127.0.0.1:8002",
            "хвостовой слэш убирается"
        );
        assert_eq!(
            service.endpoint, "http://127.0.0.1:8002/api/v1/recognize",
            "запрос идёт на REST-эндпоинт распознавания"
        );
        assert_eq!(
            service.health_endpoint, "http://127.0.0.1:8002/health",
            "готовность проверяется через health"
        );
        assert!(
            service.process.is_none(),
            "внешний сервис не запускает встроенный процесс"
        );
    }

    #[test]
    fn external_service_keeps_a_path_prefix() {
        let config = ExternalService::parse("https://example.test/ocr", Some("key"))
            .expect("адрес с префиксом");
        let service = DocumentOcrService::external(&config).expect("клиент внешнего сервиса");

        assert_eq!(
            service.endpoint, "https://example.test/ocr/api/v1/recognize",
            "префикс пути сохраняется"
        );
    }

    #[test]
    fn external_service_rejects_a_relative_address() {
        let error = ExternalService::parse("127.0.0.1:8002", Some("key"))
            .expect_err("относительный адрес недопустим");

        assert!(
            error.to_string().contains("DOCOCR_URL"),
            "ошибка называет переменную адреса: {error}"
        );
    }

    #[test]
    fn external_service_requires_an_api_key() {
        let error = ExternalService::parse("http://127.0.0.1:8002", None)
            .expect_err("без ключа внешний сервис недоступен");

        assert!(
            error.to_string().contains("DOCOCR_API_KEY"),
            "ошибка называет переменную ключа: {error}"
        );
    }

    #[test]
    fn external_service_debug_hides_the_api_key() {
        let config = ExternalService::parse("http://127.0.0.1:8002", Some("secret-key"))
            .expect("корректный адрес сервиса");

        assert!(
            !format!("{config:?}").contains("secret-key"),
            "ключ API не попадает в отладочный вывод"
        );
    }
}
