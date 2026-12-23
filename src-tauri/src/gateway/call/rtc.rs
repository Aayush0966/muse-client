// Native Rust WebRTC media session for official Muse Cosmos voice calls:
// str0m (sans-I/O ICE + DTLS + SRTP + RTP) carried over RFC 4571 ICE-TCP.
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use base64::{Engine as _, engine::general_purpose::STANDARD as B64};
use serde_json::json;
use sha2::{Digest, Sha256};
use str0m::crypto::dtls::DtlsVersion;
use str0m::crypto::Fingerprint;
use str0m::format::Codec;
use str0m::media::{MediaKind, Mid, Pt};
use str0m::net::{Protocol, Receive};
use str0m::rtp::{RtpWrite, SeqNo, Ssrc};
use str0m::{Candidate, Event, IceConnectionState, IceCreds, Input, Output, Rtc};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::{mpsc, watch};

use super::super::conn::Gateway;
use super::super::error::{Error, Result};
use super::audio::DuplexAudio;
use super::opus::{Decoder, Encoder, FRAME_SAMPLES};
use super::thrift::{
    self, COSMOS_OPUS_PT, COSMOS_REMOTE_SSRC, HATCH_USE_CASE, JoinParams, JoinReply, MediaEndpoint,
};

fn failed(detail: impl std::fmt::Display) -> Error {
    Error::failed("voice.rtc", detail)
}

/// Encode DER bytes as standard 64-char-wrapped PEM.
fn der_to_pem(label: &str, der: &[u8]) -> String {
    let b64 = B64.encode(der);
    let mut out = format!("-----BEGIN {label}-----\n");
    for chunk in b64.as_bytes().chunks(64) {
        if let Ok(line) = std::str::from_utf8(chunk) {
            out.push_str(line);
            out.push('\n');
        }
    }
    out.push_str(&format!("-----END {label}-----\n"));
    out
}

fn sha256_fingerprint(der: &[u8]) -> Fingerprint {
    let digest = Sha256::digest(der);
    Fingerprint { hash_func: "sha-256".into(), bytes: digest.to_vec() }
}

fn random_hex(bytes_len: usize) -> String {
    let mut buf = vec![0u8; bytes_len];
    let _ = getrandom::fill(&mut buf);
    buf.iter().map(|b| format!("{b:02x}")).collect()
}

fn random_b64(bytes_len: usize) -> String {
    let mut buf = vec![0u8; bytes_len];
    let _ = getrandom::fill(&mut buf);
    B64.encode(buf)
}

/// Passive DTLS identity we mint locally and pass to Cosmos in `JOIN`.
pub struct ServerIdentity {
    pub server_ufrag: String,
    pub server_ice_pwd: String,
    pub server_public_key_pem: String,
    pub server_private_key_pem: String,
    pub fingerprint: Fingerprint,
}

pub fn mint_server_identity() -> Result<ServerIdentity> {
    let provider = str0m::crypto::from_feature_flags();
    let cert = provider
        .dtls_provider
        .generate_certificate()
        .ok_or_else(|| failed("could not generate DTLS certificate"))?;
    let fingerprint = sha256_fingerprint(&cert.certificate);
    Ok(ServerIdentity {
        server_ufrag: random_hex(8),
        server_ice_pwd: random_b64(18),
        server_public_key_pem: der_to_pem("CERTIFICATE", &cert.certificate),
        server_private_key_pem: der_to_pem("PRIVATE KEY", &cert.private_key),
        fingerprint,
    })
}

/// Resolve the Cosmos TCP target from endpoint + JOIN reply.
async fn resolve_target(endpoint: &MediaEndpoint, reply: &JoinReply) -> Result<SocketAddr> {
    let port = endpoint.port;
    let candidates = [
        endpoint.ip4.as_deref(),
        reply.vip_ip4.as_deref(),
        endpoint.ip6.as_deref(),
        reply.vip_ip6.as_deref(),
    ];
    for raw in candidates.into_iter().flatten() {
        if let Ok(ip) = raw.parse::<IpAddr>() {
            return Ok(SocketAddr::new(ip, port));
        }
    }
    let mut addrs = tokio::time::timeout(
        Duration::from_secs(5),
        tokio::net::lookup_host((endpoint.host.as_str(), port)),
    )
    .await
    .map_err(|_| failed("Cosmos media DNS lookup timed out"))?
    .map_err(|e| failed(format!("could not resolve Cosmos media host: {e}")))?;
    addrs.next().ok_or_else(|| failed("Cosmos media host returned no addresses"))
}

/// Write one RFC 4571 2-byte big-endian length-prefixed datagram to TCP.
async fn write_rfc4571(stream: &mut tokio::net::tcp::OwnedWriteHalf, frame: &[u8]) -> Result<()> {
    let len = u16::try_from(frame.len()).map_err(|_| failed("RFC 4571 frame exceeds 65535 bytes"))?;
    let mut packet = Vec::with_capacity(2 + frame.len());
    packet.extend_from_slice(&len.to_be_bytes());
    packet.extend_from_slice(frame);
    stream
        .write_all(&packet)
        .await
        .map_err(|e| failed(format!("Cosmos TCP send failed: {e}")))
}

/// Read one RFC 4571 length-prefixed datagram from TCP.
async fn read_rfc4571(stream: &mut tokio::net::tcp::OwnedReadHalf) -> Result<Option<Vec<u8>>> {
    let mut hdr = [0u8; 2];
    match stream.read_exact(&mut hdr).await {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(failed(format!("Cosmos TCP read failed: {e}"))),
    }
    let len = usize::from(u16::from_be_bytes(hdr));
    let mut buf = vec![0u8; len];
    stream
        .read_exact(&mut buf)
        .await
        .map_err(|e| failed(format!("Cosmos TCP frame read failed: {e}")))?;
    Ok(Some(buf))
}

/// Spawn a cancel-safe RFC 4571 TCP frame reader that pushes complete
/// datagrams into an unbounded channel so `tokio::select!` never cancels a
/// mid-frame `read_exact`.
fn spawn_rfc4571_reader(
    mut stream: tokio::net::tcp::OwnedReadHalf,
) -> (mpsc::UnboundedReceiver<Result<Option<Vec<u8>>>>, tokio::task::JoinHandle<()>) {
    let (tx, rx) = mpsc::unbounded_channel();
    let handle = tokio::spawn(async move {
        loop {
            match read_rfc4571(&mut stream).await {
                Ok(Some(frame)) => {
                    if tx.send(Ok(Some(frame))).is_err() {
                        break;
                    }
                }
                Ok(None) => {
                    let _ = tx.send(Ok(None));
                    break;
                }
                Err(e) => {
                    let _ = tx.send(Err(e));
                    break;
                }
            }
        }
    });
    (rx, handle)
}

/// Build a str0m Rtc configured for Cosmos Opus PT 111 direct RTP mode.
fn build_rtc(now: Instant) -> Rtc {
    Rtc::builder()
        .set_rtp_mode(true)
        .set_dtls_version(DtlsVersion::Dtls12)
        .clear_codecs()
        .enable_opus(true, false)
        .build(now)
}

/// Lifecycle updates emitted by the active Cosmos call runner.
pub enum CallSignal {
    Active,
    Speaking(bool),
}

/// Connect to Muse's official Cosmos voice endpoint and run the call until
/// `stop` becomes true or the peer disconnects. Always sends `voice.end_call`
/// once admitted.
pub async fn run_cosmos_call(
    gateway: Gateway,
    muted: Arc<AtomicBool>,
    mut stop: watch::Receiver<bool>,
    mut on_signal: impl FnMut(CallSignal),
) -> Result<()> {
    let mut encoder = Encoder::new()?;
    let mut decoder = Decoder::new()?;

    // Open mic + speaker early so device errors fail fast before JOIN.
    let (mic_tx, mut mic_rx) = mpsc::unbounded_channel::<Vec<i16>>();
    let audio = DuplexAudio::open(mic_tx, muted)?;

    if *stop.borrow() {
        return Ok(());
    }

    // 1. Discover the Cosmos RTC edge endpoint.
    let raw_ep = gateway
        .call("voice.calls.media_endpoint", json!({"enable_media_to_cosmos": "true"}))
        .await?;
    let endpoint = thrift::parse_media_endpoint(&raw_ep)?;

    if *stop.borrow() {
        return Ok(());
    }

    // 2. Build local str0m peer + mint passive server identity for JOIN.
    let now = Instant::now();
    let mut rtc = build_rtc(now);
    let mid = Mid::from("0");
    let (local_creds, local_fp, client_ssrc) = {
        let mut api = rtc.direct_api();
        api.declare_media(mid, MediaKind::Audio);
        let ssrc = api.new_ssrc();
        api.declare_stream_tx(ssrc, None, mid, None);
        api.expect_stream_rx(Ssrc::from(COSMOS_REMOTE_SSRC), None, mid, None);
        (
            api.local_ice_credentials(),
            api.local_dtls_fingerprint().to_string(),
            *ssrc,
        )
    };
    let server = mint_server_identity()?;

    let call_id = thrift::uuid_v4();
    let session_id = thrift::random_u32().to_string();
    let tx_id = ((thrift::random_u32() & 0x7fff_fffe) + 1) as i32;

    let join = JoinParams {
        client_ufrag: local_creds.ufrag.clone(),
        server_ufrag: server.server_ufrag.clone(),
        client_ice_pwd: local_creds.pass.clone(),
        server_ice_pwd: server.server_ice_pwd.clone(),
        server_private_key: server.server_private_key_pem.clone(),
        client_dtls_fingerprint: local_fp,
        server_public_key: server.server_public_key_pem.clone(),
        edgeray_vip: endpoint.edgeray_vip().to_string(),
        app_messages: thrift::hatch_app_messages(),
        client_dtls_active: true,
        vip_type: Some(endpoint.vip_type.clone()),
        enable_dtls_in_stun: false,
        ai_session_calling_params: Some(thrift::hatch_calling_params()),
        use_case: Some(HATCH_USE_CASE),
        client_audio_ssrc: Some(client_ssrc),
    };

    // 3. Send voice.calls.join over Noise gateway.
    let payload_b64 = thrift::join_payload(&session_id, tx_id, &join);
    let join_resp = gateway
        .call("voice.calls.join", thrift::join_body(&call_id, &payload_b64))
        .await?;
    let started_ms = thrift::now_utc_ms();

    // Once admitted, always send voice.end_call on teardown.
    let call_result = async {
        if *stop.borrow() {
            return Ok(());
        }
        let reply_b64 = join_resp["payload_b64"]
            .as_str()
            .ok_or_else(|| failed("The voice service did not answer the JOIN."))?;
        let (_, reply) = thrift::parse_join_reply(reply_b64)?;

        let remote_addr = resolve_target(&endpoint, &reply).await?;
        let tcp = tokio::time::timeout(Duration::from_secs(10), TcpStream::connect(remote_addr))
            .await
            .map_err(|_| failed("Timed out connecting to Cosmos media server"))?
            .map_err(|e| failed(format!("Could not connect to Cosmos media server: {e}")))?;
        let _ = tcp.set_nodelay(true);
        let local_addr = tcp.local_addr().map_err(|e| failed(e))?;
        let (tcp_rx, mut tcp_tx) = tcp.into_split();
        let (mut frame_rx, reader_task) = spawn_rfc4571_reader(tcp_rx);

        let remote_ufrag = reply.server_ufrag.unwrap_or(server.server_ufrag);
        {
            let mut api = rtc.direct_api();
            api.set_ice_controlling(true);
            api.set_remote_ice_credentials(IceCreds {
                ufrag: remote_ufrag,
                pass: server.server_ice_pwd,
            });
            api.set_remote_fingerprint(server.fingerprint);
            api.start_dtls(true).map_err(|e| failed(format!("DTLS start failed: {e}")))?;
        }
        rtc.add_local_candidate(
            Candidate::host(local_addr, Protocol::Udp).map_err(|e| failed(format!("local candidate: {e}")))?,
        );
        rtc.add_remote_candidate(
            Candidate::host(remote_addr, Protocol::Udp).map_err(|e| failed(format!("remote candidate: {e}")))?,
        );

        let pt = rtc
            .codec_config()
            .find(|p| p.spec().codec == Codec::Opus)
            .map(|p| p.pt())
            .unwrap_or_else(|| Pt::new_with_value(COSMOS_OPUS_PT));
        let mut seq_no: u64 = 1;
        let mut rtp_ts: u32 = 0;
        let mut connected = false;
        let mut last_speaking = false;
        let connect_deadline = Instant::now() + Duration::from_secs(20);

        let run_loop = async {
            loop {
                let timeout = loop {
                    match rtc.poll_output().map_err(|e| failed(format!("WebRTC error: {e}")))? {
                        Output::Timeout(t) => break t,
                        Output::Transmit(t) => {
                            write_rfc4571(&mut tcp_tx, &t.contents).await?;
                        }
                        Output::Event(ev) => match ev {
                            Event::Connected => {
                                if !connected {
                                    connected = true;
                                    on_signal(CallSignal::Active);
                                }
                            }
                            Event::IceConnectionStateChange(IceConnectionState::Disconnected) | Event::Closed => {
                                return Ok(());
                            }
                            Event::RtpPacket(pkt) => {
                                if pkt.payload.len() <= 1 {
                                    audio.flush_dtx();
                                } else if let Ok(pcm) = decoder.decode(&pkt.payload) {
                                    if !pcm.is_empty() {
                                        audio.play(&pcm);
                                    }
                                }
                            }
                            _ => {}
                        },
                    }
                };

                let speaking = audio.muse_speaking();
                if speaking != last_speaking {
                    last_speaking = speaking;
                    on_signal(CallSignal::Speaking(speaking));
                }

                if !connected && Instant::now() >= connect_deadline {
                    return Err(failed("The voice call did not connect in time."));
                }

                let wait = timeout.saturating_duration_since(Instant::now()).min(Duration::from_millis(10));
                tokio::select! {
                    biased;
                    _ = stop.changed() => {
                        if *stop.borrow() {
                            return Ok(());
                        }
                    }
                    msg = frame_rx.recv() => {
                        match msg {
                            Some(Ok(Some(bytes))) => {
                                if let Ok(recv) = Receive::new(Protocol::Udp, remote_addr, local_addr, &bytes) {
                                    let _ = rtc.handle_input(Input::Receive(Instant::now(), recv));
                                }
                            }
                            Some(Ok(None)) | None => return Ok(()),
                            Some(Err(e)) => return Err(e),
                        }
                    }
                    Some(pcm) = mic_rx.recv() => {
                        if connected {
                            if let Ok(opus_bytes) = encoder.encode(&pcm) {
                                let mut api = rtc.direct_api();
                                if let Some(tx) = api.stream_tx(&Ssrc::from(client_ssrc)) {
                                    tx.write_rtp(RtpWrite::new(
                                        pt,
                                        SeqNo::from(seq_no),
                                        rtp_ts,
                                        Instant::now(),
                                        opus_bytes,
                                    ));
                                    seq_no += 1;
                                    rtp_ts = rtp_ts.wrapping_add(FRAME_SAMPLES as u32);
                                }
                            }
                        }
                    }
                    _ = tokio::time::sleep(wait) => {
                        let _ = rtc.handle_input(Input::Timeout(Instant::now()));
                    }
                }
            }
        }
        .await;
        reader_task.abort();
        run_loop
    }
    .await;

    drop(audio);
    let end_body = thrift::end_call_body(&call_id, &session_id, started_ms, thrift::now_utc_ms());
    if let Err(e) = gateway.call("voice.end_call", end_body).await {
        crate::debug::error(&format!("voice.end_call failed: {e}"));
    }
    call_result
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;

    /// Offline end-to-end verification of our entire Rust WebRTC + RFC 4571 TCP +
    /// DTLS + SRTP + Opus audio pipeline using two real str0m peers on localhost.
    #[tokio::test]
    async fn str0m_rfc4571_tcp_dtls_srtp_opus_loopback() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let (client_tcp, server_tcp) = tokio::join!(
            async { TcpStream::connect(addr).await.unwrap() },
            async { listener.accept().await.unwrap().0 },
        );
        let client_local = client_tcp.local_addr().unwrap();
        let server_local = server_tcp.local_addr().unwrap();
        let (mut c_rx, mut c_tx) = client_tcp.into_split();
        let (mut s_rx, mut s_tx) = server_tcp.into_split();

        let now = Instant::now();
        let mut client = build_rtc(now);
        let mut server = build_rtc(now);
        let mid = Mid::from("0");
        let c_ssrc = Ssrc::from(101);
        let s_ssrc = Ssrc::from(COSMOS_REMOTE_SSRC);

        let (c_creds, c_fp) = {
            let mut api = client.direct_api();
            api.declare_media(mid, MediaKind::Audio);
            api.declare_stream_tx(c_ssrc, None, mid, None);
            api.expect_stream_rx(s_ssrc, None, mid, None);
            (api.local_ice_credentials(), api.local_dtls_fingerprint().clone())
        };
        let (s_creds, s_fp) = {
            let mut api = server.direct_api();
            api.declare_media(mid, MediaKind::Audio);
            api.declare_stream_tx(s_ssrc, None, mid, None);
            api.expect_stream_rx(c_ssrc, None, mid, None);
            (api.local_ice_credentials(), api.local_dtls_fingerprint().clone())
        };

        {
            let mut api = client.direct_api();
            api.set_ice_controlling(true);
            api.set_remote_ice_credentials(s_creds);
            api.set_remote_fingerprint(s_fp);
            api.start_dtls(true).unwrap();
        }
        {
            let mut api = server.direct_api();
            api.set_ice_controlling(false);
            api.set_ice_lite(true);
            api.set_remote_ice_credentials(c_creds);
            api.set_remote_fingerprint(c_fp);
            api.start_dtls(false).unwrap();
        }

        client.add_local_candidate(Candidate::host(client_local, Protocol::Udp).unwrap());
        client.add_remote_candidate(Candidate::host(server_local, Protocol::Udp).unwrap());
        server.add_local_candidate(Candidate::host(server_local, Protocol::Udp).unwrap());
        server.add_remote_candidate(Candidate::host(client_local, Protocol::Udp).unwrap());

        let mut enc = Encoder::new().unwrap();
        let mut dec = Decoder::new().unwrap();
        let tone: Vec<i16> = (0..FRAME_SAMPLES)
            .map(|i| ((2.0 * std::f32::consts::PI * 440.0 * i as f32 / 48_000.0).sin() * 14000.0) as i16)
            .collect();
        let encoded = enc.encode(&tone).unwrap();

        let server_task = tokio::spawn(async move {
            let mut connected = false;
            let mut received_tone = false;
            let deadline = Instant::now() + Duration::from_secs(5);
            while Instant::now() < deadline && !received_tone {
                let timeout = loop {
                    match server.poll_output().unwrap() {
                        Output::Timeout(t) => break t,
                        Output::Transmit(t) => write_rfc4571(&mut s_tx, &t.contents).await.unwrap(),
                        Output::Event(Event::Connected) => connected = true,
                        Output::Event(Event::RtpPacket(pkt)) => {
                            let pcm = dec.decode(&pkt.payload).unwrap();
                            let peak = pcm.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0);
                            if peak > 1000 {
                                received_tone = true;
                            }
                        }
                        Output::Event(_) => {}
                    }
                };
                if received_tone {
                    break;
                }
                let wait = timeout.saturating_duration_since(Instant::now()).min(Duration::from_millis(15));
                tokio::select! {
                    frame = read_rfc4571(&mut s_rx) => {
                        if let Some(bytes) = frame.unwrap() {
                            if let Ok(r) = Receive::new(Protocol::Udp, client_local, server_local, &bytes) {
                                let _ = server.handle_input(Input::Receive(Instant::now(), r));
                            }
                        }
                    }
                    _ = tokio::time::sleep(wait) => {
                        let _ = server.handle_input(Input::Timeout(Instant::now()));
                    }
                }
            }
            (connected, received_tone)
        });

        let pt = client
            .codec_config()
            .find(|p| p.spec().codec == Codec::Opus)
            .map(|p| p.pt())
            .expect("Opus codec configured");
        assert_eq!(*pt, COSMOS_OPUS_PT, "Cosmos requires Opus payload type 111");

        let mut c_connected = false;
        let mut sent = 0u64;
        let mut next_send = Instant::now();
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline && !server_task.is_finished() {
            let timeout = loop {
                match client.poll_output().unwrap() {
                    Output::Timeout(t) => break t,
                    Output::Transmit(t) => write_rfc4571(&mut c_tx, &t.contents).await.unwrap(),
                    Output::Event(Event::Connected) => c_connected = true,
                    Output::Event(_) => {}
                }
            };
            if c_connected && sent < 5 && Instant::now() >= next_send {
                sent += 1;
                next_send = Instant::now() + Duration::from_millis(20);
                client.direct_api().stream_tx(&c_ssrc).unwrap().write_rtp(RtpWrite::new(
                    pt,
                    SeqNo::from(sent),
                    (sent as u32) * FRAME_SAMPLES as u32,
                    Instant::now(),
                    encoded.clone(),
                ));
                continue;
            }
            let wait = timeout.saturating_duration_since(Instant::now()).min(Duration::from_millis(15));
            tokio::select! {
                frame = read_rfc4571(&mut c_rx) => {
                    if let Some(bytes) = frame.unwrap() {
                        if let Ok(r) = Receive::new(Protocol::Udp, server_local, client_local, &bytes) {
                            let _ = client.handle_input(Input::Receive(Instant::now(), r));
                        }
                    }
                }
                _ = tokio::time::sleep(wait) => {
                    let _ = client.handle_input(Input::Timeout(Instant::now()));
                }
            }
        }

        let (s_connected, received_tone) = server_task.await.unwrap();
        assert!(c_connected && s_connected, "DTLS+ICE handshake over RFC 4571 TCP must connect");
        assert!(received_tone, "Opus audio must decrypt and decode cleanly over SRTP");
    }
}
