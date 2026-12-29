// One connection to the personal VM: a WebSocket carrying Noise_XX messages,
// each holding a protobuf frame, many streams at once.
//
// A single task owns the socket and the Noise state, so frames are encrypted
// and decrypted strictly in order (two readers would corrupt the cipher).
// Callers talk to it through channels.
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use prost::Message as _;
use serde_json::Value;
use tokio::sync::mpsc;
use wreq::ws::message::Message;

use super::auth;
use super::error::{Error, Kind, Result};
use super::proto;
use super::routes::{self, Route};

const HOST: &str = "hatch.metaaivm.com";
const APP_ID: &str = "hatch-web";
const PATTERN: &str = "Noise_XX_25519_AESGCM_SHA256";
/// A Noise message holds 65535 bytes including a 16 byte tag; leave room for
/// the transport frame around each piece.
const CHUNK: usize = 65_000;
/// Large request bodies go as 16 KiB BodyChunk frames instead of inline,
/// staying well under the VM's 256 KiB per-message transport cap.
const MAX_INLINE_BODY: usize = 64 * 1024;
const REQUEST_CHUNK: usize = 16 * 1024;
const MAX_STREAMS: usize = 64;
const MAX_REPLY: usize = 96 * 1024 * 1024;
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);
const PING_EVERY: Duration = Duration::from_secs(25);
const DEAD_AFTER: Duration = Duration::from_secs(80);

enum Command {
    Open { stream: i64, service: i32, request: proto::ApplicationRequest, reply: mpsc::UnboundedSender<proto::Kind> },
    Cancel { stream: i64, service: i32 },
}

#[derive(Clone)]
pub struct Gateway {
    /// Which Muse computer this login opened.
    pub vm: String,
    commands: mpsc::UnboundedSender<Command>,
    next: Arc<AtomicI64>,
}

/// Pieces of a reply that was too big for one Noise message.
struct PartialChunk {
    parts: HashMap<u32, Vec<u8>>,
    bytes: usize,
    updated_at: Instant,
}

#[derive(Default)]
struct Reassembly {
    entries: HashMap<i64, PartialChunk>,
    held: usize,
}

impl Reassembly {
    /// Drop incomplete chunks that have been idle longer than `max_age`.
    fn prune_stale(&mut self, now: Instant, max_age: Duration) {
        self.entries.retain(|_, entry| {
            if now.saturating_duration_since(entry.updated_at) >= max_age {
                self.held = self.held.saturating_sub(entry.bytes);
                false
            } else {
                true
            }
        });
    }

    /// Clear all partial chunks (e.g. when no active streams remain).
    fn clear(&mut self) {
        self.entries.clear();
        self.held = 0;
    }

    /// The whole payload once every piece of its chunk id has arrived.
    fn push(&mut self, frame: proto::NoiseTransportFrame) -> Result<Option<Vec<u8>>> {
        let total = frame.total_chunks.unwrap_or(1).max(1);
        let payload = frame.payload.unwrap_or_default();
        if total == 1 {
            return Ok(Some(payload));
        }
        let id = frame.chunk_id.unwrap_or(0);
        let index = frame.chunk_index.unwrap_or(0);
        if total > 4096 || index >= total {
            return Err(Error::failed("receive", "reply is too large or badly chunked"));
        }
        let now = Instant::now();
        self.prune_stale(now, DEFAULT_TIMEOUT);
        // Cap concurrent partial assemblies so cancelled streams can't pile up.
        if !self.entries.contains_key(&id) && self.entries.len() >= MAX_STREAMS {
            if let Some(oldest_id) = self
                .entries
                .iter()
                .min_by_key(|(_, e)| e.updated_at)
                .map(|(k, _)| *k)
            {
                if let Some(removed) = self.entries.remove(&oldest_id) {
                    self.held = self.held.saturating_sub(removed.bytes);
                }
            }
        }
        let existing_len = self
            .entries
            .get(&id)
            .and_then(|e| e.parts.get(&index))
            .map_or(0, Vec::len);
        let next_held = self.held.saturating_sub(existing_len).saturating_add(payload.len());
        if next_held > MAX_REPLY {
            return Err(Error::failed("receive", "reply is too large or badly chunked"));
        }
        let entry = self.entries.entry(id).or_insert_with(|| PartialChunk {
            parts: HashMap::new(),
            bytes: 0,
            updated_at: now,
        });
        let added = payload.len();
        if let Some(old) = entry.parts.insert(index, payload) {
            entry.bytes = entry.bytes.saturating_sub(old.len());
            self.held = self.held.saturating_sub(old.len());
        }
        entry.bytes += added;
        self.held += added;
        entry.updated_at = now;
        if entry.parts.len() < total as usize {
            return Ok(None);
        }
        let mut entry = self.entries.remove(&id).unwrap_or(PartialChunk {
            parts: HashMap::new(),
            bytes: 0,
            updated_at: now,
        });
        self.held = self.held.saturating_sub(entry.bytes);
        let whole: Vec<u8> = (0..total).flat_map(|i| entry.parts.remove(&i).unwrap_or_default()).collect();
        Ok(Some(whole))
    }
}

/// The transport frames for one outgoing envelope.
fn split(envelope: &[u8], chunk_id: i64) -> Vec<proto::NoiseTransportFrame> {
    let pieces: Vec<&[u8]> = envelope.chunks(CHUNK).collect();
    let total = pieces.len() as u32;
    pieces
        .into_iter()
        .enumerate()
        .map(|(i, piece)| proto::NoiseTransportFrame {
            chunk_id: Some(chunk_id),
            chunk_index: Some(i as u32),
            total_chunks: Some(total),
            payload: Some(piece.to_vec()),
        })
        .collect()
}

fn random_id() -> i64 {
    let mut bytes = [0u8; 8];
    let _ = getrandom::fill(&mut bytes);
    i64::from_le_bytes(bytes)
}

pub fn request_id() -> String {
    format!("{:016x}{:016x}", random_id(), random_id())
}

/// Build the ServiceFrame(s) for one outgoing request, splitting large bodies
/// into 16 KiB BodyChunk frames so no single transport message exceeds limits.
fn request_frames(stream_id: i64, mut request: proto::ApplicationRequest) -> Vec<proto::ServiceFrame> {
    if request.body.len() <= MAX_INLINE_BODY {
        return vec![proto::ServiceFrame { stream_id, kind: Some(proto::Kind::Request(request)) }];
    }
    let body = std::mem::take(&mut request.body);
    request.end_body = false;
    let mut frames = Vec::with_capacity(1 + body.len().div_ceil(REQUEST_CHUNK));
    frames.push(proto::ServiceFrame { stream_id, kind: Some(proto::Kind::Request(request)) });
    let chunks: Vec<&[u8]> = body.chunks(REQUEST_CHUNK).collect();
    let last = chunks.len().saturating_sub(1);
    for (i, part) in chunks.into_iter().enumerate() {
        frames.push(proto::ServiceFrame {
            stream_id,
            kind: Some(proto::Kind::BodyChunk(proto::BodyChunk {
                data: part.to_vec(),
                end_body: i == last,
            })),
        });
    }
    frames
}

fn noise_ws_url(vm: &str, token: &str) -> String {
    format!(
        "wss://{HOST}/v1/noise?vm_id={}&auth_token={}&app_id={APP_ID}",
        percent_encoding::utf8_percent_encode(vm, routes::KEEP),
        percent_encoding::utf8_percent_encode(token, routes::KEEP),
    )
}

async fn open_socket(
    client: &wreq::Client,
    cookies: &str,
    access: &str,
    vm: &str,
    token: &str,
) -> Result<wreq::ws::WebSocket> {
    let url = noise_ws_url(vm, token);
    // Errors from the socket are never shown: the address holds the token.
    let fail = |status: Option<u16>| match status {
        Some(s @ 502..=504) => Error::new("connect", Kind::Unavailable, format!("the Muse gateway is unavailable (HTTP {s}); retry in a moment")),
        Some(s @ (401 | 403)) => Error::new("connect", Kind::Auth, format!("the gateway refused the login (HTTP {s})")),
        Some(s) => Error::new("connect", Kind::Status(s), "the gateway refused the WebSocket"),
        None => Error::failed("connect", "could not open a WebSocket to the Muse gateway"),
    };
    // A sleeping VM answers 502 until it is woken.
    let mut delays = [2, 3].into_iter();
    let mut woke = false;
    loop {
        let response = tokio::time::timeout(Duration::from_secs(20), client.websocket(&url).send())
            .await
            .map_err(|_| Error::new("connect", Kind::Timeout, "the gateway did not answer"))?
            .map_err(|_| fail(None))?;
        let status = response.status().as_u16();
        if status == 101 {
            return response.into_websocket().await.map_err(|_| fail(None));
        }
        match delays.next() {
            Some(delay) if (502..=504).contains(&status) => {
                if !woke {
                    woke = true;
                    auth::wake(client, cookies, access, vm).await;
                }
                tokio::time::sleep(Duration::from_secs(delay)).await;
            }
            _ => return Err(fail(Some(status))),
        }
    }
}

async fn receive_binary(socket: &mut wreq::ws::WebSocket) -> Result<Vec<u8>> {
    loop {
        match tokio::time::timeout(Duration::from_secs(20), socket.next()).await {
            Err(_) => return Err(Error::new("handshake", Kind::Timeout, "the gateway did not answer")),
            Ok(Some(Ok(Message::Binary(data)))) => return Ok(data.to_vec()),
            Ok(Some(Ok(Message::Ping(_) | Message::Pong(_)))) => continue,
            Ok(_) => return Err(Error::failed("handshake", "the gateway closed the connection")),
        }
    }
}

/// Noise XX with empty payloads both ways (the "standard" mode).
async fn handshake(socket: &mut wreq::ws::WebSocket) -> Result<snow::TransportState> {
    let noise = |e: snow::Error| Error::failed("handshake", e);
    let send = |e: wreq::Error| Error::failed("handshake", e);
    let builder = snow::Builder::new(PATTERN.parse().map_err(noise)?);
    let key = builder.generate_keypair().map_err(noise)?;
    let mut state = builder
        .local_private_key(&key.private)
        .map_err(noise)?
        .build_initiator()
        .map_err(noise)?;
    let mut buffer = vec![0u8; 65_535];
    let mut scratch = vec![0u8; 65_535];
    let length = state.write_message(&[], &mut buffer).map_err(noise)?;
    socket.send(Message::Binary(buffer[..length].to_vec().into())).await.map_err(send)?;
    let reply = receive_binary(socket).await?;
    state.read_message(&reply, &mut scratch).map_err(noise)?;
    let length = state.write_message(&[], &mut buffer).map_err(noise)?;
    socket.send(Message::Binary(buffer[..length].to_vec().into())).await.map_err(send)?;
    state.into_transport_mode().map_err(noise)
}

async fn run(
    socket: wreq::ws::WebSocket,
    mut noise: snow::TransportState,
    mut commands: mpsc::UnboundedReceiver<Command>,
) {
    let (mut sink, mut stream) = socket.split();
    let mut streams: HashMap<i64, mpsc::UnboundedSender<proto::Kind>> = HashMap::new();
    let mut reassembly = Reassembly::default();
    let mut buffer = vec![0u8; 65_535];
    let mut ping = tokio::time::interval(PING_EVERY);
    let mut heard = Instant::now();
    loop {
        tokio::select! {
            command = commands.recv() => {
                let Some(command) = command else { break };
                let (service, frames) = match command {
                    Command::Open { stream, service, request, reply } => {
                        if streams.len() >= MAX_STREAMS {
                            let _ = reply.send(proto::Kind::Reset(proto::Reset {
                                code: 429,
                                reason: "too many concurrent gateway requests".into(),
                            }));
                            continue;
                        }
                        streams.insert(stream, reply);
                        (service, request_frames(stream, request))
                    }
                    Command::Cancel { stream, service } => {
                        if streams.remove(&stream).is_none() {
                            continue;
                        }
                        if streams.is_empty() {
                            reassembly.clear();
                        }
                        (service, vec![proto::ServiceFrame {
                            stream_id: stream,
                            kind: Some(proto::Kind::Reset(proto::Reset { code: 1, reason: String::new() })),
                        }])
                    }
                };
                let mut broken = false;
                'send: for frame in frames {
                    let envelope = proto::ServiceRequest { service, payload: frame.encode_to_vec() };
                    for piece in split(&envelope.encode_to_vec(), random_id()) {
                        let Ok(length) = noise.write_message(&piece.encode_to_vec(), &mut buffer) else {
                            broken = true;
                            break 'send;
                        };
                        if sink.send(Message::Binary(buffer[..length].to_vec().into())).await.is_err() {
                            broken = true;
                            break 'send;
                        }
                    }
                }
                if broken {
                    break;
                }
            }
            message = stream.next() => {
                let data = match message {
                    Some(Ok(Message::Binary(data))) => data,
                    Some(Ok(Message::Close(_))) | Some(Err(_)) | None => break,
                    Some(Ok(_)) => {
                        heard = Instant::now();
                        continue;
                    }
                };
                heard = Instant::now();
                // A decrypt failure leaves the cipher unusable: drop the
                // connection and let the caller open a new one.
                let Ok(length) = noise.read_message(&data, &mut buffer) else { break };
                let Ok(frame) = proto::NoiseTransportFrame::decode(&buffer[..length]) else { break };
                let Ok(payload) = reassembly.push(frame) else { break };
                let Some(payload) = payload else { continue };
                let Ok(response) = proto::ServiceResponse::decode(payload.as_slice()) else { continue };
                let Ok(frame) = proto::ServiceFrame::decode(response.payload.as_slice()) else { continue };
                let Some(kind) = frame.kind else { continue };
                let ends = match &kind {
                    proto::Kind::Response(r) => r.end_body,
                    proto::Kind::BodyChunk(c) => c.end_body,
                    proto::Kind::Reset(_) => true,
                    proto::Kind::Request(_) => false,
                };
                let gone = streams.get(&frame.stream_id).is_some_and(|tx| tx.send(kind).is_err());
                if ends || gone {
                    streams.remove(&frame.stream_id);
                    if streams.is_empty() {
                        reassembly.clear();
                    }
                }
            }
            _ = ping.tick() => {
                reassembly.prune_stale(Instant::now(), DEFAULT_TIMEOUT);
                if heard.elapsed() > DEAD_AFTER || sink.send(Message::Ping(Vec::new().into())).await.is_err() {
                    break;
                }
            }
        }
    }
    let _ = sink.close().await;
    // Dropping `streams` ends every waiting call with "connection closed".
}

/// An open request whose reply is read piece by piece.
pub struct Call {
    method: String,
    stream: i64,
    service: i32,
    replies: mpsc::UnboundedReceiver<proto::Kind>,
    commands: mpsc::UnboundedSender<Command>,
    /// Bytes of newline-delimited JSON not yet forming a whole record.
    pending: Vec<u8>,
    done: bool,
}

impl Drop for Call {
    fn drop(&mut self) {
        if !self.done {
            let _ = self.commands.send(Command::Cancel { stream: self.stream, service: self.service });
        }
    }
}

impl Call {
    /// The next run of body bytes of a successful reply; None at the end.
    async fn chunk(&mut self) -> Result<Option<Vec<u8>>> {
        if self.done {
            return Ok(None);
        }
        let lost = || Error::failed(&self.method, "the connection closed");
        match self.replies.recv().await.ok_or_else(lost)? {
            proto::Kind::Response(response) => {
                self.done = response.end_body;
                let status = response.status;
                if !(200..300).contains(&status) {
                    let mut body = response.body;
                    while !self.done && body.len() < 4096 {
                        match self.replies.recv().await {
                            Some(proto::Kind::BodyChunk(c)) => {
                                body.extend(c.data);
                                self.done = c.end_body;
                            }
                            _ => break,
                        }
                    }
                    self.done = true;
                    return Err(Error::new(
                        &self.method,
                        Kind::Status(status.clamp(0, 999) as u16),
                        String::from_utf8_lossy(&body).into_owned(),
                    ));
                }
                Ok(Some(response.body))
            }
            proto::Kind::BodyChunk(chunk) => {
                self.done = chunk.end_body;
                Ok(Some(chunk.data))
            }
            proto::Kind::Reset(reset) => {
                self.done = true;
                Err(Error::failed(&self.method, format!("stream reset {}: {}", reset.code, reset.reason)))
            }
            proto::Kind::Request(_) => Ok(Some(Vec::new())),
        }
    }

    /// The next record of a subscription (one JSON value per line).
    pub async fn record(&mut self) -> Result<Option<Value>> {
        loop {
            while let Some(end) = self.pending.iter().position(|b| *b == b'\n') {
                let line: Vec<u8> = self.pending.drain(..=end).collect();
                if let Ok(value) = serde_json::from_slice(&line) {
                    return Ok(Some(value));
                }
            }
            match self.chunk().await? {
                Some(bytes) => self.pending.extend(bytes),
                None => return Ok(serde_json::from_slice(&std::mem::take(&mut self.pending)).ok()),
            }
            if self.pending.len() > MAX_REPLY {
                return Err(Error::failed(&self.method, "record is too large"));
            }
        }
    }

    /// The whole body.
    pub async fn body(mut self) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        while let Some(bytes) = self.chunk().await? {
            out.extend(bytes);
            if out.len() > MAX_REPLY {
                return Err(Error::failed(&self.method, "reply is too large"));
            }
        }
        Ok(out)
    }
}

impl Gateway {
    /// Log in with saved cookies and open the tunnel.
    pub async fn connect(cookies: &str) -> Result<Gateway> {
        let client = auth::client()?;
        let vm = auth::vm_id(&client, cookies).await?;
        let access = auth::access_token(&client, cookies).await?;
        let token = auth::hatch_token(&client, cookies, &access, &vm).await?;
        let mut socket = open_socket(&client, cookies, &access, &vm, &token).await?;
        let noise = handshake(&mut socket).await?;
        let (commands, receiver) = mpsc::unbounded_channel();
        tokio::spawn(run(socket, noise, receiver));
        Ok(Gateway { vm, commands, next: Arc::new(AtomicI64::new(1)) })
    }

    pub fn is_closed(&self) -> bool {
        self.commands.is_closed()
    }

    pub fn open_route(&self, route: &Route, params: &Value) -> Result<Call> {
        let (path, body) = routes::request(route, params)?;
        let mut headers = vec![
            proto::Header { key: "x-request-id".into(), value: request_id() },
            proto::Header { key: "x-app-id".into(), value: APP_ID.into() },
        ];
        if !body.is_empty() {
            headers.push(proto::Header { key: "content-type".into(), value: "application/json".into() });
        }
        let request = proto::ApplicationRequest {
            verb: route.http.clone(),
            path,
            headers,
            body,
            end_body: true,
        };
        let stream = self.next.fetch_add(1, Ordering::Relaxed);
        let service = route.service_id();
        let (reply, replies) = mpsc::unbounded_channel();
        self.commands
            .send(Command::Open { stream, service, request, reply })
            .map_err(|_| Error::failed(&route.method, "the connection closed"))?;
        Ok(Call {
            method: route.method.clone(),
            stream,
            service,
            replies,
            commands: self.commands.clone(),
            pending: Vec::new(),
            done: false,
        })
    }

    pub fn open(&self, method: &str, params: &Value) -> Result<Call> {
        self.open_route(routes::find(method)?, params)
    }

    pub async fn bytes(&self, route: &Route, params: &Value, timeout: Option<Duration>) -> Result<Vec<u8>> {
        let wait = timeout
            .or_else(|| route.timeout_ms.filter(|ms| ms.is_finite()).map(|ms| Duration::from_millis(ms as u64)))
            .unwrap_or(DEFAULT_TIMEOUT);
        let call = self.open_route(route, params)?;
        tokio::time::timeout(wait, call.body())
            .await
            .map_err(|_| Error::new(&route.method, Kind::Timeout, format!("no answer in {}s", wait.as_secs())))?
    }

    /// One request, one JSON answer.
    pub async fn call(&self, method: &str, params: Value) -> Result<Value> {
        let body = self.bytes(routes::find(method)?, &params, None).await?;
        unwrap_reply(method, &body)
    }

    /// `call`, allowing longer than the route usually gets.
    pub async fn call_within(&self, method: &str, params: Value, wait: Duration) -> Result<Value> {
        let body = self.bytes(routes::find(method)?, &params, Some(wait)).await?;
        unwrap_reply(method, &body)
    }

    /// A file from the agent's computer, by an already checked media path.
    pub async fn media(&self, path: String) -> Result<Vec<u8>> {
        self.bytes(&media_route(path), &Value::Null, Some(Duration::from_secs(300))).await
    }

    /// The same, handed over in pieces as they arrive, however big it is.
    pub async fn media_stream(&self, path: String, mut piece: impl FnMut(Vec<u8>) -> Result<()>) -> Result<()> {
        let route = media_route(path);
        let mut call = self.open_route(&route, &Value::Null)?;
        let mut held = Vec::new();
        // The first piece goes out at once; later ones are gathered a little.
        let mut enough = 1;
        loop {
            let next = tokio::time::timeout(Duration::from_secs(60), call.chunk())
                .await
                .map_err(|_| Error::new(&route.method, Kind::Timeout, "the file stopped arriving"))??;
            let Some(bytes) = next else { break };
            held.extend(bytes);
            if held.len() >= enough {
                piece(std::mem::take(&mut held))?;
                enough = 256 * 1024;
            }
        }
        if held.is_empty() { Ok(()) } else { piece(held) }
    }
}

fn media_route(path: String) -> Route {
    Route { method: "media.raw".into(), http: "GET".into(), path, service: None, request_body: None, timeout_ms: None }
}

fn unwrap_reply(method: &str, body: &[u8]) -> Result<Value> {
    if body.is_empty() {
        return Ok(Value::Object(Default::default()));
    }
    let mut value: Value = serde_json::from_slice(body).map_err(|_| {
        Error::failed(method, format!("not JSON: {}", String::from_utf8_lossy(&body[..body.len().min(200)])))
    })?;
    if value["ok"] == Value::Bool(false) {
        return Err(Error::failed(method, value["error"].to_string()));
    }
    Ok(match value.get_mut("result") {
        Some(result) => result.take(),
        None => value,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn big_messages_split_and_join() {
        let big: Vec<u8> = (0..150_000u32).map(|i| i as u8).collect();
        let frames = split(&big, 7);
        assert_eq!(frames.len(), 3);
        // Pieces of two replies arriving mixed up and out of order.
        let mut other = split(&big[..70_000], 8);
        let mut joiner = Reassembly::default();
        assert!(joiner.push(frames[2].clone()).unwrap().is_none());
        assert!(joiner.push(other.remove(1)).unwrap().is_none());
        assert!(joiner.push(frames[0].clone()).unwrap().is_none());
        assert_eq!(joiner.push(other.remove(0)).unwrap().unwrap(), big[..70_000]);
        assert_eq!(joiner.push(frames[1].clone()).unwrap().unwrap(), big);
        assert_eq!(joiner.held, 0);
    }

    #[test]
    fn reassembly_handles_duplicate_chunks_and_prunes_stale_entries() {
        let big: Vec<u8> = (0..150_000u32).map(|i| i as u8).collect();
        let frames = split(&big, 42);
        let mut joiner = Reassembly::default();
        assert!(joiner.push(frames[0].clone()).unwrap().is_none());
        let first_held = joiner.held;
        // Duplicate chunk_index must not double-count `held`.
        assert!(joiner.push(frames[0].clone()).unwrap().is_none());
        assert_eq!(joiner.held, first_held);
        // Stale incomplete chunks are evicted and their bytes released.
        joiner.prune_stale(Instant::now() + DEFAULT_TIMEOUT, DEFAULT_TIMEOUT);
        assert_eq!(joiner.held, 0);
        assert!(joiner.entries.is_empty());
    }

    #[test]
    fn replies_are_unwrapped_and_errors_named() {
        assert_eq!(unwrap_reply("a.b", br#"{"ok":true,"result":{"x":1}}"#).unwrap()["x"], 1);
        let error = unwrap_reply("a.b", br#"{"ok":false,"error":"nope"}"#).unwrap_err().to_string();
        assert!(error.contains("a.b") && error.contains("nope"));
    }

    #[test]
    fn large_requests_stream_as_body_chunks_and_carry_app_id() {
        assert!(noise_ws_url("vm1", "tok").ends_with("&app_id=hatch-web"));
        let small = proto::ApplicationRequest {
            verb: "POST".into(),
            path: "/chat/stream".into(),
            headers: vec![],
            body: vec![b'a'; 1024],
            end_body: true,
        };
        let frames = request_frames(1, small);
        assert_eq!(frames.len(), 1);
        assert!(matches!(&frames[0].kind, Some(proto::Kind::Request(r)) if r.end_body && r.body.len() == 1024));

        let large = proto::ApplicationRequest {
            verb: "POST".into(),
            path: "/chat/stream".into(),
            headers: vec![],
            body: vec![b'b'; MAX_INLINE_BODY + REQUEST_CHUNK + 5],
            end_body: true,
        };
        let frames = request_frames(2, large);
        // 1 header frame + ceil((64 KiB + 16 KiB + 5) / 16 KiB) = 1 + 6 = 7 frames.
        assert_eq!(frames.len(), 7);
        assert!(matches!(&frames[0].kind, Some(proto::Kind::Request(r)) if !r.end_body && r.body.is_empty()));
        let mut reassembled = Vec::new();
        for (i, frame) in frames[1..].iter().enumerate() {
            match &frame.kind {
                Some(proto::Kind::BodyChunk(c)) => {
                    assert_eq!(c.end_body, i + 1 == frames.len() - 1);
                    reassembled.extend_from_slice(&c.data);
                }
                other => panic!("expected BodyChunk, got {other:?}"),
            }
        }
        assert_eq!(reassembled.len(), MAX_INLINE_BODY + REQUEST_CHUNK + 5);
    }
}
