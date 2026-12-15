//! Proxy HTTP local con peticiones Range en paralelo y ventana circular en RAM.
//!
//! El reproductor (ExoPlayer en Android, mpv en escritorio) reproduce
//! `http://127.0.0.1:<puerto>/video.<ext>`. Las lecturas secuenciales salen del
//! ring buffer; los rangos pequeños lejos de la ventana (el `moov` al final de
//! un MP4, por ejemplo) se piden directo al origen sin moverla. Los saltos
//! hacia atrás recolocan la ventana: un demuxer MP4 vuelve al principio a leer
//! el `mdat` después de parsear el `moov` del final y, sin eso, la petición se
//! quedaba esperando más que el timeout del reproductor.

use std::collections::{BTreeMap, VecDeque};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use std::sync::atomic::{AtomicBool, Ordering};

const CHUNK: usize = 1024 * 1024;
/// Primer trozo, más pequeño: en un CDN lento esperar el megabyte entero antes
/// de responder retrasaba la primera byte más que el `read-timeout` de
/// ExoPlayer (8 s por defecto) y el móvil abortaba con
/// `ERROR_CODE_IO_NETWORK_CONNECTION_TIMEOUT`.
const FIRST_CHUNK: usize = 256 * 1024;
/// Dos conexiones al CDN: con cuatro, TorBox y AllDebrid responden 403 a mitad
/// de la película y ExoPlayer corta con `ERROR_CODE_IO_BAD_HTTP_STATUS`.
const WORKERS: usize = 2;
const QUEUE_LIMIT: usize = WORKERS * 2;
const MAX_RESPONSE: usize = 4 * 1024 * 1024;
/// Con esto ya se responde al reproductor: no hace falta esperar más para que
/// empiece a demuxar y siga pidiendo rangos.
const MIN_RESPONSE: usize = 8 * 1024;
const DIRECT_MAX: u64 = 8 * 1024 * 1024;
const BACK: u64 = 2 * 1024 * 1024;
/// Intentos extra de un mismo rango antes de dar el origen por caído. La red
/// móvil falla a ráfagas; un reintento evita el error visible al usuario.
const FETCH_RETRIES: u32 = 2;

struct RingBuffer {
    buf: Vec<u8>,
    cap: usize,
    start: usize,
    len: usize,
    origin: u64,
}

impl RingBuffer {
    fn new(cap: usize) -> Self {
        Self {
            buf: vec![0; cap],
            cap,
            start: 0,
            len: 0,
            origin: 0,
        }
    }

    fn reset(&mut self, origin: u64) {
        self.start = 0;
        self.len = 0;
        self.origin = origin;
    }

    fn end(&self) -> u64 {
        self.origin + self.len as u64
    }

    fn read_at(&self, start: u64, dst: &mut [u8]) -> bool {
        if dst.is_empty() {
            return true;
        }
        if start < self.origin {
            return false;
        }
        let rel = (start - self.origin) as usize;
        if rel + dst.len() > self.len {
            return false;
        }
        let mut idx = (self.start + rel) % self.cap;
        for byte in dst {
            *byte = self.buf[idx];
            idx += 1;
            if idx == self.cap {
                idx = 0;
            }
        }
        true
    }

    fn append(&mut self, data: &[u8]) {
        if data.is_empty() || self.cap == 0 {
            return;
        }
        if data.len() >= self.cap {
            let tail = &data[data.len() - self.cap..];
            self.buf[..self.cap].copy_from_slice(tail);
            self.start = 0;
            self.len = self.cap;
            self.origin = self.origin.saturating_add((data.len() - self.cap) as u64);
            return;
        }
        let overflow = (self.len + data.len()).saturating_sub(self.cap);
        if overflow > 0 {
            self.start = (self.start + overflow) % self.cap;
            self.len -= overflow;
            self.origin += overflow as u64;
        }
        let mut idx = (self.start + self.len) % self.cap;
        for byte in data {
            self.buf[idx] = *byte;
            idx += 1;
            if idx == self.cap {
                idx = 0;
            }
        }
        self.len += data.len();
    }

    fn discard_before(&mut self, absolute: u64) {
        if absolute <= self.origin {
            return;
        }
        let drop_n = ((absolute - self.origin) as usize).min(self.len);
        self.start = (self.start + drop_n) % self.cap;
        self.len -= drop_n;
        self.origin += drop_n as u64;
    }
}

struct Job {
    offset: u64,
    size: usize,
    generation: u64,
}

struct ProxyInner {
    ring: RingBuffer,
    generation: u64,
    next_to_commit: u64,
    prefetch_cursor: u64,
    inflight: BTreeMap<u64, Vec<u8>>,
    queue: VecDeque<Job>,
    content_length: Option<u64>,
    /// `Content-Type` que declara el origen (`video/mp4`…). Se reenvía a mpv:
    /// el tipo MIME ayuda al demuxer cuando la URL local no da pistas.
    content_type: Option<String>,
    eof: bool,
    error: Option<String>,
}

impl ProxyInner {
    fn new(cap: usize) -> Self {
        Self {
            ring: RingBuffer::new(cap),
            generation: 1,
            next_to_commit: 0,
            prefetch_cursor: 0,
            inflight: BTreeMap::new(),
            queue: VecDeque::new(),
            content_length: None,
            content_type: None,
            eof: false,
            error: None,
        }
    }
}

struct ProxyShared {
    upstream: String,
    /// Host del origen (`a123.1fichier.com`), para los mensajes de error. Sin
    /// ruta ni query: los enlaces de Debrid llevan tokens.
    host: String,
    agent: ureq::Agent,
    state: Mutex<ProxyInner>,
    cv: Condvar,
    shutdown: AtomicBool,
    /// Primer fallo real del origen, para que la UI pueda explicarlo (un CDN
    /// colgado deja el reproductor en 0:00 sin pistas).
    last_error: Arc<Mutex<Option<String>>>,
}

pub struct StreamProxy {
    local_url: String,
    shared: Arc<ProxyShared>,
    joins: Vec<JoinHandle<()>>,
}

impl StreamProxy {
    pub fn start(upstream: String, buffer_bytes: usize) -> Result<Self, String> {
        let lower = upstream.to_ascii_lowercase();
        if !lower.starts_with("http://") && !lower.starts_with("https://") {
            return Err("el proxy solo acepta http(s)".into());
        }
        let cap = buffer_bytes.max(4 * 1024 * 1024);
        let listener = TcpListener::bind("127.0.0.1:0").map_err(|err| err.to_string())?;
        let port = listener.local_addr().map_err(|err| err.to_string())?.port();
        let agent = agent();
        let shared = Arc::new(ProxyShared {
            host: host_of(&upstream),
            upstream,
            agent,
            state: Mutex::new(ProxyInner::new(cap)),
            cv: Condvar::new(),
            shutdown: AtomicBool::new(false),
            last_error: Arc::new(Mutex::new(None)),
        });

        let mut joins = Vec::new();
        {
            let shared = Arc::clone(&shared);
            joins.push(
                thread::Builder::new()
                    .name("proxy-sched".into())
                    .spawn(move || scheduler(shared))
                    .map_err(|err| err.to_string())?,
            );
        }
        for index in 0..WORKERS {
            let shared = Arc::clone(&shared);
            joins.push(
                thread::Builder::new()
                    .name(format!("proxy-{index}"))
                    .spawn(move || worker(shared))
                    .map_err(|err| err.to_string())?,
            );
        }
        {
            let shared = Arc::clone(&shared);
            joins.push(
                thread::Builder::new()
                    .name("proxy-http".into())
                    .spawn(move || accept_loop(shared, listener))
                    .map_err(|err| err.to_string())?,
            );
        }

        Ok(Self {
            local_url: format!(
                "http://127.0.0.1:{port}/video{}",
                media_extension(&shared.upstream)
            ),
            shared,
            joins,
        })
    }

    pub fn local_url(&self) -> String {
        self.local_url.clone()
    }

    /// Primer fallo del origen, para que quien llama lo enseñe en la interfaz.
    pub fn error_slot(&self) -> Arc<Mutex<Option<String>>> {
        Arc::clone(&self.shared.last_error)
    }
}

impl Drop for StreamProxy {
    fn drop(&mut self) {
        self.shared.shutdown.store(true, Ordering::SeqCst);
        self.shared.cv.notify_all();
        for handle in self.joins.drain(..) {
            let _ = handle.join();
        }
    }
}

fn lock(shared: &ProxyShared) -> MutexGuard<'_, ProxyInner> {
    shared.state.lock().unwrap_or_else(|err| err.into_inner())
}

/// Guarda el primer fallo del origen (el resto se ignoran para no spamear).
fn note_error(shared: &ProxyShared, message: String) {
    if let Ok(mut slot) = shared.last_error.lock() {
        if slot.is_none() {
            *slot = Some(format!("{} ({})", message, shared.host));
        }
    }
}

/// Host del origen, sin credenciales ni query. Se usa solo en los mensajes.
fn host_of(url: &str) -> String {
    let rest = url
        .trim()
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or(url);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = authority.rsplit_once('@').map(|(_, host)| host).unwrap_or(authority);
    let host = host.split(':').next().unwrap_or(host).trim();
    if host.is_empty() {
        "origen".to_string()
    } else {
        host.to_string()
    }
}

/// Extensión para la URL local (`/video.mp4`), sacada del nombre del origen.
///
/// mpv y ffmpeg usan la extensión como pista al elegir demuxer; cuando el
/// origen la oculta (un CDN sin extensión) se deja `/video` a secas.
fn media_extension(upstream: &str) -> String {
    const KNOWN: &[&str] = &[
        "mp4", "m4v", "mkv", "webm", "avi", "mov", "ts", "m2ts", "mts", "mpg", "mpeg", "flv", "wmv",
        "3gp", "ogv",
    ];
    let path = upstream
        .split(['?', '#'])
        .next()
        .unwrap_or("")
        .trim_end_matches('/');
    let name = path.rsplit('/').next().unwrap_or("");
    let name = match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => ext,
        _ => return String::new(),
    };
    let ext = name.to_ascii_lowercase();
    if KNOWN.contains(&ext.as_str()) {
        format!(".{ext}")
    } else {
        String::new()
    }
}

fn wait<'a>(shared: &ProxyShared, guard: MutexGuard<'a, ProxyInner>) -> MutexGuard<'a, ProxyInner> {
    match shared.cv.wait_timeout(guard, Duration::from_millis(200)) {
        Ok((guard, _)) => guard,
        Err(err) => err.into_inner().0,
    }
}

fn retarget(inner: &mut ProxyInner, offset: u64) {
    inner.generation = inner.generation.wrapping_add(1);
    inner.inflight.clear();
    inner.queue.clear();
    inner.ring.reset(offset);
    inner.next_to_commit = offset;
    inner.prefetch_cursor = offset;
    inner.eof = false;
    inner.error = None;
}

fn next_job(inner: &mut ProxyInner) -> Option<Job> {
    if inner.eof || inner.error.is_some() {
        return None;
    }
    if let Some(total) = inner.content_length {
        if inner.prefetch_cursor >= total {
            inner.eof = true;
            return None;
        }
    }
    let ahead = inner.prefetch_cursor.saturating_sub(inner.ring.origin);
    if ahead >= inner.ring.cap as u64 {
        return None;
    }
    // Sin nada en el ring todavía se pide un trozo pequeño: la primera
    // respuesta llega antes y el reproductor arranca sin agotar su timeout.
    let first = inner.ring.len == 0 && inner.prefetch_cursor == inner.ring.origin;
    let base = if first { FIRST_CHUNK } else { CHUNK };
    let mut size = base.min((inner.ring.cap as u64 - ahead) as usize);
    if let Some(total) = inner.content_length {
        size = size.min((total - inner.prefetch_cursor) as usize);
    }
    if size == 0 {
        return None;
    }
    let offset = inner.prefetch_cursor;
    inner.prefetch_cursor += size as u64;
    Some(Job {
        offset,
        size,
        generation: inner.generation,
    })
}

/// Agente HTTP del origen. Los tiempos son holgados a propósito: un CDN
/// caliente tarda en servir el primer byte y cortar antes solo cambia un error
/// de red por otro. De que no se quede colgado se encarga `wait_window`, que
/// responde al reproductor con un mensaje claro antes de su propio timeout.
/// StremThru (Torz) no entrega el archivo en `/playback/`: responde 302 al CDN.
/// Pedirle un `Range` ahí deja la conexión colgada.
pub fn is_lazy_playback(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    ["/v0/store/", "/resolve/", "/strem/", "/playback/", "/link/"]
        .iter()
        .any(|marker| lower.contains(marker))
}

fn is_error_slate(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    [
        "slate.elfhosted.com",
        "/static/exceptions/",
        "debrid_service_down",
        "too_many_requests",
        "invalid_token",
        "/error_video",
        "strem.fun/videos/",
        "failed_unexpected",
        "failed_access",
        "failed_download",
        "download_limit",
        "expired_v2",
    ]
    .iter()
    .any(|marker| lower.contains(marker))
}

fn absolute_location(base: &str, location: &str) -> String {
    let location = location.trim();
    if location.starts_with("http://") || location.starts_with("https://") {
        return location.to_string();
    }
    let Some(scheme_end) = base.find("://") else {
        return location.to_string();
    };
    let after = &base[scheme_end + 3..];
    let host = after.split(['/', '?', '#']).next().unwrap_or("");
    let origin = format!("{}://{host}", &base[..scheme_end]);
    if location.starts_with('/') {
        return format!("{origin}{location}");
    }
    let dir = base.split(['?', '#']).next().unwrap_or(base);
    let dir = dir.rsplit_once('/').map(|(head, _)| head).unwrap_or(&origin);
    format!("{dir}/{location}")
}

/// Sigue los 302 de un enlace perezoso y devuelve la URL del archivo.
///
/// Sin cabecera `Range`: el salto intermedio no sirve trozos, solo redirige.
pub fn resolve_lazy_url(url: &str) -> Result<String, String> {
    if !is_lazy_playback(url) {
        return Ok(url.to_string());
    }
    let agent = ureq::AgentBuilder::new()
        .redirects(0)
        .timeout_connect(Duration::from_secs(10))
        .timeout_read(Duration::from_secs(20))
        .build();
    let mut current = url.to_string();
    for _ in 0..6 {
        if !is_lazy_playback(&current) {
            break;
        }
        let response = agent.get(&current).set("User-Agent", "TRVideos/0.1").call();
        match response {
            Ok(response) => {
                let settled = response.get_url().to_string();
                if is_error_slate(&settled) {
                    return Err("el proveedor ha devuelto un vídeo de error (servicio caído o demasiadas peticiones)".into());
                }
                return Ok(settled);
            }
            Err(ureq::Error::Status(code, response)) if (300..400).contains(&code) => {
                let Some(location) = response.header("Location").map(str::to_string) else {
                    return Err("el enlace de reproducción no indica a dónde ir".into());
                };
                let next = absolute_location(&current, &location);
                if is_error_slate(&next) {
                    return Err("el proveedor ha devuelto un vídeo de error (servicio caído o demasiadas peticiones)".into());
                }
                if next == current {
                    break;
                }
                current = next;
            }
            Err(ureq::Error::Status(code, _)) => {
                return Err(format!("el enlace de reproducción respondió HTTP {code}"));
            }
            Err(_) => {
                return Err("no pude abrir el enlace de reproducción del proveedor".into());
            }
        }
    }
    if is_error_slate(&current) {
        return Err("el proveedor ha devuelto un vídeo de error (servicio caído o demasiadas peticiones)".into());
    }
    Ok(current)
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(10))
        .timeout_read(Duration::from_secs(20))
        .build()
}

fn commit(
    inner: &mut ProxyInner,
    offset: u64,
    generation: u64,
    data: Vec<u8>,
    total: Option<u64>,
    content_type: Option<String>,
    short: bool,
) {
    if generation != inner.generation {
        return;
    }
    if let Some(total) = total {
        inner.content_length = Some(total);
    }
    if let Some(content_type) = content_type {
        if !content_type.is_empty() {
            inner.content_type = Some(content_type);
        }
    }
    inner.inflight.insert(offset, data);
    if short {
        inner.eof = true;
    }
    while let Some(buf) = inner.inflight.remove(&inner.next_to_commit) {
        let len = buf.len() as u64;
        inner.ring.append(&buf);
        inner.next_to_commit += len;
    }
    if short {
        inner.inflight.clear();
        inner.queue.clear();
        inner.prefetch_cursor = inner.next_to_commit;
    }
}

fn scheduler(shared: Arc<ProxyShared>) {
    while !shared.shutdown.load(Ordering::SeqCst) {
        let mut inner = lock(&shared);
        if shared.shutdown.load(Ordering::SeqCst) {
            break;
        }
        if inner.queue.len() < QUEUE_LIMIT {
            if let Some(job) = next_job(&mut inner) {
                inner.queue.push_back(job);
                drop(inner);
                shared.cv.notify_all();
                continue;
            }
        }
        let _guard = wait(&shared, inner);
    }
}

fn worker(shared: Arc<ProxyShared>) {
    loop {
        let job = {
            let mut inner = lock(&shared);
            loop {
                if shared.shutdown.load(Ordering::SeqCst) {
                    return;
                }
                if let Some(job) = inner.queue.pop_front() {
                    break job;
                }
                inner = wait(&shared, inner);
            }
        };
        shared.cv.notify_all();

        match fetch_with_retry(&shared.agent, &shared.upstream, job.offset, job.size) {
            Ok(fetched) => {
                let short = fetched.data.len() < job.size;
                let mut inner = lock(&shared);
                commit(
                    &mut inner,
                    job.offset,
                    job.generation,
                    fetched.data,
                    fetched.total,
                    fetched.content_type,
                    short,
                );
                drop(inner);
                shared.cv.notify_all();
            }
            Err(FetchError::Range) => {
                let mut inner = lock(&shared);
                if job.generation == inner.generation {
                    if job.offset == 0 {
                        inner.error = Some("el origen rechazó el rango".into());
                    } else {
                        inner.eof = true;
                        if inner.content_length.is_none() {
                            inner.content_length = Some(job.offset);
                        }
                        inner.prefetch_cursor = inner.next_to_commit;
                    }
                }
                drop(inner);
                shared.cv.notify_all();
            }
            Err(err) => {
                let message = err.message();
                let mut inner = lock(&shared);
                if job.generation == inner.generation && inner.error.is_none() {
                    note_error(&shared, message.clone());
                    inner.error = Some(message);
                }
                drop(inner);
                shared.cv.notify_all();
            }
        }
    }
}

/// Reintenta los fallos de red antes de darlos por definitivos: en el móvil
/// una pérdida de cobertura momentánea no debería cerrar el vídeo.
fn fetch_with_retry(
    agent: &ureq::Agent,
    upstream: &str,
    offset: u64,
    size: usize,
) -> Result<Fetched, FetchError> {
    let mut attempt = 0;
    loop {
        match fetch_range(agent, upstream, offset, size) {
            Err(FetchError::Transient(_)) if attempt < FETCH_RETRIES => {
                attempt += 1;
                std::thread::sleep(Duration::from_millis(300 * attempt as u64));
            }
            other => return other,
        }
    }
}

struct Fetched {
    data: Vec<u8>,
    total: Option<u64>,
    content_type: Option<String>,
}

enum FetchError {
    Range,
    /// Fallo de red que merece un reintento (DNS, conexión, timeout, 5xx).
    Transient(String),
    Other(String),
}

impl FetchError {
    /// Texto para el usuario; el transporte va marcado como transitorio.
    fn message(&self) -> String {
        match self {
            FetchError::Range => "el origen rechazó el rango".to_string(),
            FetchError::Transient(err) | FetchError::Other(err) => err.clone(),
        }
    }
}

fn fetch_range(agent: &ureq::Agent, upstream: &str, offset: u64, size: usize) -> Result<Fetched, FetchError> {
    if size == 0 {
        return Ok(Fetched {
            data: Vec::new(),
            total: None,
            content_type: None,
        });
    }
    let end = offset + size as u64 - 1;
    let response = agent
        .get(upstream)
        .set("Range", &format!("bytes={offset}-{end}"))
        .set("User-Agent", "TRVideos/0.1")
        .call();

    let response = match response {
        Ok(response) => response,
        Err(ureq::Error::Status(416, _)) => return Err(FetchError::Range),
        Err(ureq::Error::Status(code, response)) => {
            let message = format!("origen HTTP {code}: {}", response.status_text());
            // 403/429 los suelta el CDN cuando hay varias descargas a la vez.
            // 5xx es saturación. Los tres merecen un reintento antes de cortar.
            return if code == 403 || code == 408 || code == 429 || code >= 500 {
                Err(FetchError::Transient(message))
            } else {
                Err(FetchError::Other(message))
            };
        }
        // DNS, conexión rechazada, timeout de socket…
        Err(err) => return Err(FetchError::Transient(err.to_string())),
    };

    if response.status() == 200 && offset > 0 && !range_response_is_slice(&response, offset, size) {
        // Sin `206` ni un trozo del tamaño pedido no hay forma barata de saltar:
        // el origen está devolviendo el archivo entero.
        return Err(FetchError::Other(
            "el origen no admite peticiones Range".into(),
        ));
    }

    let content_type = response
        .header("Content-Type")
        .map(|value| value.trim().to_string())
        .filter(|value| is_media_type(value));

    let total = response
        .header("Content-Range")
        .and_then(parse_total)
        .or_else(|| {
            if offset == 0 {
                response.header("Content-Length")?.parse().ok()
            } else {
                None
            }
        });

    let mut data = Vec::new();
    response
        .into_reader()
        .take(size as u64)
        .read_to_end(&mut data)
        .map_err(|err| FetchError::Transient(err.to_string()))?;

    // Un hoster caído o un enlace de Debrid caducado devuelven HTML. Se mira
    // el cuerpo, no la cabecera: MediaFire declara `text/html` incluso para
    // ficheros MKV correctos, así que el MIME no es de fiar.
    if offset == 0 && data.first() == Some(&b'<') {
        return Err(FetchError::Other(
            "el hoster devolvió una página de error en vez del vídeo (enlace del proveedor caducado o fichero no disponible)"
                .into(),
        ));
    }
    Ok(Fetched { data, total, content_type })
}

/// ¿Es un MIME de vídeo/audio? MediaFire declara `text/html` para ficheros
/// buenos, así que cualquier otra cosa se ignora y manda la extensión local.
fn is_media_type(value: &str) -> bool {
    let value = value.to_ascii_lowercase();
    value.starts_with("video/") || value.starts_with("audio/")
}

/// Un CDN a veces responde `200` al `Range` pero manda solo el trozo pedido
/// (`Content-Range` o un `Content-Length` que cabe en la petición).
fn range_response_is_slice(response: &ureq::Response, offset: u64, size: usize) -> bool {
    if let Some(header) = response.header("Content-Range") {
        let spec = header.trim().trim_start_matches("bytes").trim();
        if let Some(start) = spec.split('-').next().and_then(|value| value.trim().parse::<u64>().ok()) {
            return start == offset;
        }
    }
    response
        .header("Content-Length")
        .and_then(|value| value.trim().parse::<u64>().ok())
        .is_some_and(|len| len > 0 && len <= size as u64)
}

fn parse_total(header: &str) -> Option<u64> {
    let total = header.rsplit('/').next()?.trim();
    if total == "*" {
        None
    } else {
        total.parse().ok()
    }
}

fn accept_loop(shared: Arc<ProxyShared>, listener: TcpListener) {
    let _ = listener.set_nonblocking(true);
    while !shared.shutdown.load(Ordering::SeqCst) {
        match listener.accept() {
            Ok((stream, _)) => {
                let shared = Arc::clone(&shared);
                thread::spawn(move || {
                    // En Windows el socket aceptado hereda el modo no bloqueante del
                    // listener (en Linux no), así que hay que devolverlo a bloqueante
                    // o `read` falla al instante con WSAEWOULDBLOCK (os error 10035).
                    let _ = stream.set_nonblocking(false);
                    let _ = stream.set_nodelay(true);
                    if let Err(err) = handle_connection(&shared, stream) {
                        // mpv cierra el socket al cambiar de fichero: no es un fallo.
                        let aborted = [
                            "os error 10053", // WSAECONNABORTED
                            "os error 10054", // WSAECONNRESET
                            "os error 10058", // WSAESHUTDOWN
                            "os error 104",   // ECONNRESET
                            "os error 32",    // EPIPE
                        ]
                        .iter()
                        .any(|needle| err.contains(needle));
                        if !aborted {
                            eprintln!("proxy: {err}");
                        }
                    }
                });
            }
            Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(20));
            }
            Err(err) => {
                eprintln!("proxy accept: {err}");
                break;
            }
        }
    }
}

fn handle_connection(shared: &ProxyShared, mut stream: TcpStream) -> Result<(), String> {
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .map_err(|err| err.to_string())?;
    stream
        .set_write_timeout(Some(Duration::from_secs(20)))
        .map_err(|err| err.to_string())?;
    let raw = read_headers(&mut stream)?;
    let mut lines = raw.lines();
    let request = lines.next().unwrap_or("");
    let mut parts = request.split_whitespace();
    let method = parts.next().unwrap_or("");
    let path = parts.next().unwrap_or("/");
    if method != "GET" {
        return respond(&mut stream, 405, "Method Not Allowed", &[], b"");
    }
    if !path.starts_with("/video") {
        return respond(&mut stream, 404, "Not Found", &[], b"");
    }

    let range = header_value(&raw, "range");
    let (start, end) = match range {
        Some(value) => match parse_range(value) {
            Ok(RangeSpec::FromTo(start, end)) => (start, end),
            Ok(RangeSpec::Suffix(length)) => match suffix_bounds(shared, length) {
                Ok(bounds) => bounds,
                Err(err) => return respond(&mut stream, 416, "Range Not Satisfiable", &[], err.as_bytes()),
            },
            Err(err) => return respond(&mut stream, 400, "Bad Request", &[], err.as_bytes()),
        },
        None => (0, None),
    };

    let direct = wants_direct(&lock(shared), start, end);
    if direct {
        return serve_direct(shared, &mut stream, range.is_some(), start, end);
    }

    match wait_window(shared, start, end) {
        Ok((body, total)) => {
            let content_type = lock(shared).content_type.clone();
            write_media(
                &mut stream,
                range.is_some(),
                start,
                &body,
                total,
                content_type.as_deref(),
            )
        }
        Err(ServeError::Range) => respond(&mut stream, 416, "Range Not Satisfiable", &[], b""),
        Err(ServeError::Timeout) => {
            // Red de seguridad: si la ventana no avanza (dos lecturas lejanas
            // peleándose por el ring), se sirve el rango directo del origen.
            serve_direct(shared, &mut stream, range.is_some(), start, end)
        }
        Err(ServeError::Upstream(err)) => {
            // Se rearma la ventana para que el reintento automático de
            // ExoPlayer (y el botón de reintentar) vuelva a pedir al origen.
            {
                let mut inner = lock(shared);
                retarget(&mut inner, start);
            }
            shared.cv.notify_all();
            respond(&mut stream, 502, "Bad Gateway", &[], err.as_bytes())
        }
    }
}

/// Pide el rango al origen sin tocar la ventana circular.
fn serve_direct(
    shared: &ProxyShared,
    stream: &mut TcpStream,
    partial: bool,
    start: u64,
    end: Option<u64>,
) -> Result<(), String> {
    let span = match end {
        Some(end) => end.saturating_sub(start).saturating_add(1),
        None => lock(shared)
            .content_length
            .map(|total| total.saturating_sub(start))
            .unwrap_or(DIRECT_MAX),
    };
    let size = span.min(DIRECT_MAX) as usize;
    match fetch_with_retry(&shared.agent, &shared.upstream, start, size) {
        Ok(fetched) => write_media(
            stream,
            partial,
            start,
            &fetched.data,
            fetched.total,
            fetched.content_type.as_deref(),
        ),
        Err(FetchError::Range) => respond(stream, 416, "Range Not Satisfiable", &[], b""),
        Err(err) => {
            let message = err.message();
            note_error(shared, message.clone());
            respond(stream, 502, "Bad Gateway", &[], message.as_bytes())
        }
    }
}

fn wants_direct(inner: &ProxyInner, start: u64, end: Option<u64>) -> bool {
    let far = start + BACK < inner.ring.origin || start >= inner.ring.origin.saturating_add(inner.ring.cap as u64);
    match end {
        Some(end) => {
            if end < start {
                return false;
            }
            far && end - start + 1 <= DIRECT_MAX
        }
        None => {
            // Lectura abierta lejos de la ventana: si lo que queda del archivo
            // cabe en una sola respuesta (el `moov` al final de un MP4, por
            // ejemplo) se pide directo al origen sin mover el ring, que es lo
            // que dejaba a mpv sin `moov` y con el reproductor en 0:00.
            if !far {
                return false;
            }
            match inner.content_length {
                Some(total) => start < total && total - start <= DIRECT_MAX,
                None => false,
            }
        }
    }
}

enum ServeError {
    Range,
    Timeout,
    Upstream(String),
}

fn wait_window(
    shared: &ProxyShared,
    start: u64,
    end: Option<u64>,
) -> Result<(Vec<u8>, Option<u64>), ServeError> {
    let open_ended = end.is_none();
    let want = match end {
        Some(end) if end >= start => ((end - start + 1) as usize).min(MAX_RESPONSE),
        Some(_) => return Err(ServeError::Range),
        None => MAX_RESPONSE,
    };
    let deadline = Instant::now() + Duration::from_secs(10);

    loop {
        if shared.shutdown.load(Ordering::SeqCst) {
            return Err(ServeError::Upstream("proxy cerrado".into()));
        }
        let mut inner = lock(shared);
        if let Some(err) = inner.error.clone() {
            if inner.ring.len == 0 {
                return Err(ServeError::Upstream(err));
            }
        }
        // El ring solo avanza: si piden un punto anterior al origen conservado
        // (retrocesos del demuxer MP4 al releer el `moov` o el índice) no hay
        // nada que servir y el planificador nunca irá hacia atrás. Tampoco se
        // puede atender un salto más allá de lo que cabe en la ventana. En
        // ambos casos se recoloca el ring; sin esto la petición esperaba 12 s
        // y mpv, que corta a los 15 s (`network-timeout`), abortaba.
        let behind = start < inner.ring.origin;
        let too_far = start >= inner.ring.origin.saturating_add(inner.ring.cap as u64);
        if behind || too_far {
            retarget(&mut inner, start);
            drop(inner);
            shared.cv.notify_all();
            continue;
        }

        // Pasado el final del archivo no hay nada que esperar: 416 inmediato.
        if let Some(total) = inner.content_length {
            if start >= total {
                return Err(ServeError::Range);
            }
        }

        let available = if start >= inner.ring.origin && start < inner.ring.end() {
            (inner.ring.end() - start) as usize
        } else {
            0
        };
        let caught_up = inner.inflight.is_empty() && inner.next_to_commit == inner.ring.end();
        if inner.eof && caught_up && available == 0 && start >= inner.ring.end() {
            return Err(ServeError::Range);
        }
        let ready = if open_ended {
            available >= MIN_RESPONSE || (inner.eof && caught_up && available > 0)
        } else {
            available >= want || (inner.eof && caught_up && available > 0)
        };
        // Con el plazo agotado se entrega lo que haya: un 206 más corto (mpv
        // pide el resto) es mejor que dejar al reproductor esperando a que se
        // cumpla su propio `network-timeout`.
        let expired = Instant::now() >= deadline;
        if ready || (expired && available > 0) {
            let size = available.min(want);
            let mut body = vec![0u8; size];
            if !inner.ring.read_at(start, &mut body) {
                return Err(ServeError::Upstream("el ring no contenía el rango".into()));
            }
            let total = inner.content_length;
            inner.ring.discard_before(start.saturating_sub(BACK));
            drop(inner);
            shared.cv.notify_all();
            return Ok((body, total));
        }
        if expired {
            return Err(ServeError::Timeout);
        }
        let _guard = wait(shared, inner);
    }
}

/// Rango pedido por el reproductor.
enum RangeSpec {
    /// `bytes=<inicio>-<fin?>`
    FromTo(u64, Option<u64>),
    /// `bytes=-<n>`: los últimos `n` bytes (lo usan algunos demuxers para
    /// leer el final de un MP4 sin conocer antes el tamaño).
    Suffix(u64),
}

fn parse_range(header: &str) -> Result<RangeSpec, String> {
    let value = header
        .trim()
        .strip_prefix("bytes=")
        .ok_or_else(|| "Range no soportado".to_string())?;
    // Solo se atiende un rango; los múltiples no los usa ningún reproductor.
    let value = value.split(',').next().unwrap_or("").trim();
    let (start, end) = value
        .split_once('-')
        .ok_or_else(|| "Range mal formado".to_string())?;
    if start.trim().is_empty() {
        let length = end
            .trim()
            .parse::<u64>()
            .map_err(|_| "rango sufijo inválido".to_string())?;
        return Ok(RangeSpec::Suffix(length));
    }
    let start = start
        .trim()
        .parse::<u64>()
        .map_err(|_| "inicio de rango inválido".to_string())?;
    let end = if end.trim().is_empty() {
        None
    } else {
        Some(
            end.trim()
                .parse::<u64>()
                .map_err(|_| "fin de rango inválido".to_string())?,
        )
    };
    if let Some(end) = end {
        if end < start {
            return Err("rango vacío".into());
        }
    }
    Ok(RangeSpec::FromTo(start, end))
}

/// Convierte `bytes=-N` en un rango absoluto. Hace falta el tamaño del archivo:
/// se toma de la primera respuesta o, si aún no se conoce, se pide un byte al
/// origen solo para leer el `Content-Range`.
fn suffix_bounds(shared: &ProxyShared, length: u64) -> Result<(u64, Option<u64>), String> {
    if length == 0 {
        return Err("rango sufijo vacío".into());
    }
    let total = match lock(shared).content_length {
        Some(total) => total,
        None => fetch_range(&shared.agent, &shared.upstream, 0, 1)
            .ok()
            .and_then(|fetched| fetched.total)
            .ok_or_else(|| "no pude leer el tamaño del archivo".to_string())?,
    };
    if total == 0 {
        return Err("el origen no declara tamaño".into());
    }
    let start = total.saturating_sub(length);
    Ok((start, Some(total - 1)))
}

fn header_value<'a>(raw: &'a str, name: &str) -> Option<&'a str> {
    raw.lines().find_map(|line| {
        let (key, value) = line.split_once(':')?;
        if key.trim().eq_ignore_ascii_case(name) {
            Some(value.trim())
        } else {
            None
        }
    })
}

fn read_headers(stream: &mut TcpStream) -> Result<String, String> {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 1024];
    loop {
        if buf.len() > 16 * 1024 {
            return Err("cabecera demasiado grande".into());
        }
        let read = stream.read(&mut tmp).map_err(|err| err.to_string())?;
        if read == 0 {
            break;
        }
        buf.extend_from_slice(&tmp[..read]);
        if buf.windows(4).any(|window| window == b"\r\n\r\n") {
            break;
        }
    }
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

fn write_media(
    stream: &mut TcpStream,
    partial: bool,
    start: u64,
    body: &[u8],
    total: Option<u64>,
    content_type: Option<&str>,
) -> Result<(), String> {
    if body.is_empty() {
        return respond(stream, 416, "Range Not Satisfiable", &[], b"");
    }
    // El tipo del origen (`video/mp4`, `video/x-matroska`…) ayuda a mpv a
    // elegir demuxer cuando la URL local no lleva extensión.
    let content_type = content_type.unwrap_or("application/octet-stream");
    let end = start + body.len() as u64 - 1;
    let total_text = total
        .map(|value| value.to_string())
        .unwrap_or_else(|| "*".into());
    let content_range = format!("bytes {start}-{end}/{total_text}");
    if partial {
        respond(
            stream,
            206,
            "Partial Content",
            &[
                ("Content-Range", &content_range),
                ("Content-Type", content_type),
            ],
            body,
        )
    } else {
        respond(
            stream,
            200,
            "OK",
            &[("Content-Type", content_type)],
            body,
        )
    }
}

fn respond(
    stream: &mut TcpStream,
    code: u16,
    reason: &str,
    extra: &[(&str, &str)],
    body: &[u8],
) -> Result<(), String> {
    let mut head = format!(
        "HTTP/1.1 {code} {reason}\r\nConnection: close\r\nAccept-Ranges: bytes\r\nContent-Length: {}\r\n",
        body.len()
    );
    for (key, value) in extra {
        head.push_str(key);
        head.push_str(": ");
        head.push_str(value);
        head.push_str("\r\n");
    }
    head.push_str("\r\n");
    stream
        .write_all(head.as_bytes())
        .map_err(|err| err.to_string())?;
    stream.write_all(body).map_err(|err| err.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{
        is_media_type, media_extension, parse_range, wants_direct, ProxyInner, RangeSpec, RingBuffer,
        StreamProxy,
    };
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    #[test]
    fn la_url_local_lleva_la_extension_del_origen() {
        assert_eq!(media_extension("https://x/dl/abc/peli.mp4"), ".mp4");
        assert_eq!(media_extension("https://x/peli.MKV?token=1"), ".mkv");
        // CDN sin extensión: no se inventa ninguna.
        assert_eq!(media_extension("https://x/dl/5g1oxq51b6f/video"), "");
        assert_eq!(media_extension("https://x/dl/5g1oxq51b6f/"), "");
        assert_eq!(media_extension("https://x/peli.php"), "");
    }

    #[test]
    fn solo_se_reenvian_tipos_de_video_o_audio() {
        assert!(is_media_type("video/mp4"));
        assert!(is_media_type("Video/X-Matroska"));
        assert!(is_media_type("audio/ac3"));
        // MediaFire manda esto para MKV válidos: no debe llegar a mpv.
        assert!(!is_media_type("text/html"));
        assert!(!is_media_type("application/octet-stream"));
        assert!(!is_media_type(""));
    }

    #[test]
    fn entiende_rangos_absolutos_y_sufijos() {
        match parse_range("bytes=0-1023").unwrap() {
            RangeSpec::FromTo(start, end) => assert_eq!((start, end), (0, Some(1023))),
            _ => panic!("esperaba un rango absoluto"),
        }
        match parse_range("bytes=1000-").unwrap() {
            RangeSpec::FromTo(start, end) => assert_eq!((start, end), (1000, None)),
            _ => panic!("esperaba un rango abierto"),
        }
        match parse_range("bytes=-65536").unwrap() {
            RangeSpec::Suffix(length) => assert_eq!(length, 65536),
            _ => panic!("esperaba un rango sufijo"),
        }
        // Múltiples rangos: se atiende el primero.
        assert!(matches!(
            parse_range("bytes=0-99,200-299").unwrap(),
            RangeSpec::FromTo(0, Some(99))
        ));
        assert!(parse_range("items=0-1").is_err());
        assert!(parse_range("bytes=10-5").is_err());
    }

    /// Origen de mentira con soporte de `Range`, como el CDN de un hoster.
    struct Origin {
        url: String,
        stop: Arc<AtomicBool>,
    }

    impl Drop for Origin {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::SeqCst);
        }
    }

    fn origin(data: Arc<Vec<u8>>) -> Origin {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let stop = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&stop);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                if flag.load(Ordering::SeqCst) {
                    return;
                }
                let Ok(mut stream) = stream else { return };
                let body = Arc::clone(&data);
                std::thread::spawn(move || {
                    let _ = serve_origin(&mut stream, &body);
                });
            }
        });
        Origin {
            url: format!("http://127.0.0.1:{port}/peli.mp4"),
            stop,
        }
    }

    fn serve_origin(stream: &mut TcpStream, data: &[u8]) -> std::io::Result<()> {
        let mut raw = Vec::new();
        let mut buf = [0u8; 1024];
        while !raw.windows(4).any(|window| window == b"\r\n\r\n") {
            let read = stream.read(&mut buf)?;
            if read == 0 {
                return Ok(());
            }
            raw.extend_from_slice(&buf[..read]);
        }
        let head = String::from_utf8_lossy(&raw).into_owned();
        let range = head.lines().find_map(|line| {
            let (key, value) = line.split_once(':')?;
            key.trim().eq_ignore_ascii_case("range").then(|| value.trim().to_string())
        });
        let total = data.len() as u64;
        let (code, reason, start, end) = match range.as_deref().and_then(|value| {
            let value = value.strip_prefix("bytes=")?;
            let (from, to) = value.split_once('-')?;
            Some((from, to))
        }) {
            Some((from, to)) if from.is_empty() => {
                let length: u64 = to.parse().unwrap_or(0);
                let start = total.saturating_sub(length);
                (206, "Partial Content", start, total - 1)
            }
            Some((from, to)) => {
                let start: u64 = from.parse().unwrap_or(0);
                let end = if to.is_empty() { total - 1 } else { to.parse::<u64>().unwrap_or(total - 1) };
                (206, "Partial Content", start, end.min(total - 1))
            }
            None => (200, "OK", 0, total - 1),
        };
        if start >= total || end < start {
            stream.write_all(
                b"HTTP/1.1 416 Range Not Satisfiable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            )?;
            return Ok(());
        }
        let slice = &data[start as usize..=end as usize];
        let mut head = format!(
            "HTTP/1.1 {code} {reason}\r\nContent-Type: video/mp4\r\nContent-Length: {}\r\nAccept-Ranges: bytes\r\nConnection: close\r\n",
            slice.len()
        );
        if code == 206 {
            head.push_str(&format!("Content-Range: bytes {start}-{end}/{total}\r\n"));
        }
        head.push_str("\r\n");
        stream.write_all(head.as_bytes())?;
        stream.write_all(slice)?;
        Ok(())
    }

    /// Petición al proxy; devuelve (código, cabeceras, cuerpo).
    fn get(port: u16, path: &str, range: Option<&str>) -> (u16, String, Vec<u8>) {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("conectar al proxy");
        stream.set_read_timeout(Some(Duration::from_secs(8))).unwrap();
        let mut request = format!("GET {path} HTTP/1.1\r\nHost: localhost\r\n");
        if let Some(range) = range {
            request.push_str(&format!("Range: {range}\r\n"));
        }
        request.push_str("\r\n");
        stream.write_all(request.as_bytes()).unwrap();
        let mut raw = Vec::new();
        let _ = stream.read_to_end(&mut raw);
        let split = raw
            .windows(4)
            .position(|window| window == b"\r\n\r\n")
            .unwrap_or(raw.len());
        let head = String::from_utf8_lossy(&raw[..split]).into_owned();
        let code = head
            .lines()
            .next()
            .and_then(|line| line.split_whitespace().nth(1))
            .and_then(|code| code.parse().ok())
            .unwrap_or(0);
        (code, head, raw[split + 4..].to_vec())
    }

    fn port_of(url: &str) -> u16 {
        url.rsplit(':').next().unwrap().split('/').next().unwrap().parse().unwrap()
    }

    /// Un MP4 de verdad necesita leer el `moov` del final y volver al principio
    /// (`mdat`). Con el ring detrás, esos saltos atrás se quedaban esperando y
    /// mpv abortaba a los 15 s.
    #[test]
    fn reproduce_un_mp4_con_el_moov_al_final() {
        let size = 12 * 1024 * 1024usize;
        let data: Vec<u8> = (0..size).map(|index| (index % 251) as u8).collect();
        let data = Arc::new(data);
        let server = origin(Arc::clone(&data));
        let proxy = StreamProxy::start(server.url.clone(), 8 * 1024 * 1024).expect("arrancar proxy");
        let port = port_of(&proxy.local_url());

        // 1) Sondeo inicial: cabecera y primeros 4 MB.
        let (code, head, body) = get(port, "/video.mp4", Some("bytes=0-"));
        assert_eq!(code, 206, "{head}");
        assert!(head.to_ascii_lowercase().contains("content-type: video/mp4"), "{head}");
        assert!(
            head.contains(&format!("bytes 0-{}/{}", body.len() - 1, size)),
            "len={} size={size}\n{head}",
            body.len()
        );
        assert_eq!(body[..], data[..body.len()]);

        // 2) El `moov` del final, muy lejos de la ventana.
        let tail = size as u64 - 65536;
        let (code, head, body) = get(port, "/video.mp4", Some(&format!("bytes={tail}-")));
        assert_eq!(code, 206, "{head}");
        assert_eq!(&body[..], &data[tail as usize..]);

        // 3) Vuelta atrás dentro de la ventana anterior (aquí se colgaba).
        let start = Instant::now();
        let (code, head, body) = get(port, "/video.mp4", Some("bytes=12000000-12000255"));
        assert_eq!(code, 206, "{head}");
        assert_eq!(&body[..], &data[12000000..=12000255]);
        assert!(start.elapsed() < Duration::from_secs(5), "tardó {:?}", start.elapsed());

        // 4) Retroceso grande: sale de la ventana y también se recoloca.
        let start = Instant::now();
        let (code, head, body) = get(port, "/video.mp4", Some("bytes=3000000-3000255"));
        assert_eq!(code, 206, "{head}");
        assert_eq!(&body[..], &data[3000000..=3000255]);
        assert!(start.elapsed() < Duration::from_secs(5), "tardó {:?}", start.elapsed());

        // 5) Rango sufijo, sin conocer antes el tamaño.
        let (code, head, body) = get(port, "/video.mp4", Some("bytes=-1024"));
        assert_eq!(code, 206, "{head}");
        assert_eq!(&body[..], &data[size - 1024..]);

        // 6) Pasado el final: 416.
        let (code, _, _) = get(port, "/video.mp4", Some(&format!("bytes={size}-")));
        assert_eq!(code, 416);
    }

    #[test]
    fn la_cola_del_mp4_se_sirve_directa_sin_mover_el_ring() {
        let mut inner = ProxyInner::new(64 * 1024 * 1024);
        inner.content_length = Some(118_380_130);
        inner.ring.reset(0);
        // El `moov` al final: lectura abierta a 1,6 MB del final.
        assert!(wants_direct(&inner, 116_784_806, None));
        // Una lectura secuencial normal no se salta la ventana.
        assert!(!wants_direct(&inner, 1_048_576, None));
        // Un salto grande que aún deja mucha cola vuelve al ring.
        assert!(!wants_direct(&inner, 80_000_000, None));
        // Empezar justo en el tamaño del archivo no es un rango válido.
        assert!(!wants_direct(&inner, 118_380_130, None));
        // Sin tamaño conocido no se arriesga la petición directa.
        inner.content_length = None;
        inner.ring.reset(0);
        assert!(!wants_direct(&inner, 116_784_806, None));
    }

    /// Diagnóstico manual: comprueba qué devuelve un origen real a una petición
    /// `Range` (CDN del hoster, por ejemplo).
    ///
    /// `$env:PROBE_URL="https://…"; cargo test diagnostico_range_remoto -- --ignored --nocapture`
    #[test]
    #[ignore = "requiere PROBE_URL"]
    fn diagnostico_range_remoto() {
        let url = std::env::var("PROBE_URL").expect("falta PROBE_URL");
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(10))
            .timeout_read(Duration::from_secs(30))
            .build();
        for range in ["bytes=0-1023", "bytes=1000000-1000065535"] {
            match agent
                .get(&url)
                .set("Range", range)
                .set("User-Agent", "TRVideos/0.1")
                .call()
            {
                Ok(response) => println!(
                    "{range} -> {} · ct={:?} · cr={:?} · cl={:?} · ar={:?}",
                    response.status(),
                    response.header("Content-Type"),
                    response.header("Content-Range"),
                    response.header("Content-Length"),
                    response.header("Accept-Ranges"),
                ),
                Err(err) => println!("{range} -> ERROR {err}"),
            }
        }
    }

    /// Diagnóstico manual: reproduce el camino real de la app (proxy local) y
    /// comprueba que el principio y el final del archivo se sirven.
    ///
    /// `$env:PROBE_URL="https://…"; cargo test diagnostico_proxy_remoto -- --ignored --nocapture`
    #[test]
    #[ignore = "requiere PROBE_URL"]
    fn diagnostico_proxy_remoto() {
        let url = std::env::var("PROBE_URL").expect("falta PROBE_URL");
        let proxy = StreamProxy::start(url, 64 * 1024 * 1024).expect("arrancar proxy");
        let local = proxy.local_url();
        let port = port_of(&local);
        let path = local[local.find("/video").expect("ruta local")..].to_string();

        let started = Instant::now();
        let (code, head, body) = get(port, &path, Some("bytes=0-"));
        println!("inicio -> {code} en {:?} len={} · {}", started.elapsed(), body.len(), head.trim());
        if body.len() >= 4 {
            println!("primeros bytes: {:02x?}", &body[..4]);
        }

        let (code, head, body) = get(port, &path, Some("bytes=-1024"));
        println!("sufijo -> {code} len={} · {}", body.len(), head.trim());

        let (code, head, body) = get(port, &path, Some("bytes=2000000000-2000065535"));
        println!("mitad -> {code} len={} · {}", body.len(), head.trim());
    }

    #[test]
    fn lee_lo_escrito_y_descarta_el_inicio() {
        let mut ring = RingBuffer::new(8);
        ring.append(b"abcdefgh");
        let mut buf = [0u8; 3];
        assert!(ring.read_at(2, &mut buf));
        assert_eq!(&buf, b"cde");
        ring.discard_before(4);
        assert_eq!(ring.origin, 4);
        assert!(!ring.read_at(2, &mut buf[..1]));
        let mut tail = [0u8; 4];
        assert!(ring.read_at(4, &mut tail));
        assert_eq!(&tail, b"efgh");
    }

    #[test]
    fn el_desborde_conserva_el_final() {
        let mut ring = RingBuffer::new(4);
        ring.append(b"abcdef");
        let mut buf = [0u8; 4];
        assert!(ring.read_at(ring.origin, &mut buf));
        assert_eq!(&buf, b"cdef");
    }
}
