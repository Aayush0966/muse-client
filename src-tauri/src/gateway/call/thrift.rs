// Compact Thrift signaling for official Muse Cosmos voice calls.
// Wire format and field numbers match nikships/muse-cli (MIT), derived from
// the muse.ai web client bundle.
use base64::{Engine as _, engine::general_purpose::STANDARD as B64};
use serde_json::{Value, json};
use std::time::{SystemTime, UNIX_EPOCH};

use super::super::error::{Error, Result};

// Compact Thrift type ids.
const T_STOP: u8 = 0;
const T_TRUE: u8 = 1;
const T_FALSE: u8 = 2;
const T_BYTE: u8 = 3;
const T_I16: u8 = 4;
const T_I32: u8 = 5;
const T_I64: u8 = 6;
const T_DOUBLE: u8 = 7;
const T_BINARY: u8 = 8;
const T_LIST: u8 = 9;
const T_SET: u8 = 10;
const T_MAP: u8 = 11;
const T_STRUCT: u8 = 12;

// Header struct fields.
const H_CLIENT_SESSION_ID: i16 = 1;
const H_SERVER_INFO_DATA: i16 = 2;
const H_TRANSACTION_ID: i16 = 3;

// Body struct fields.
const B_JOIN_REQUEST: i16 = 1;
const B_JOIN_RESPONSE: i16 = 2;

// JOIN request fields.
const J_CLIENT_UFRAG: i16 = 1;
const J_SERVER_UFRAG: i16 = 2;
const J_SECRETS: i16 = 3;
const J_CLIENT_DTLS_FINGERPRINT: i16 = 4;
const J_SERVER_PUBLIC_KEY: i16 = 5;
const J_EDGERAY_VIP: i16 = 6;
const J_APP_MESSAGES: i16 = 7;
const J_CLIENT_DTLS_MODE: i16 = 8;
const J_AUDIO_TRACK_TYPE: i16 = 11;
const J_VIDEO_TRACK_TYPE: i16 = 12;
const J_VIP_TYPE: i16 = 13;
const J_ENABLE_DTLS_IN_STUN: i16 = 14;
const J_AI_SESSION_CALLING_PARAMS: i16 = 16;
const J_USE_CASE: i16 = 17;
const J_CLIENT_AUDIO_SSRC: i16 = 20;

// SECRETS fields.
const S_CLIENT_ICE_PWD: i16 = 2;
const S_SERVER_ICE_PWD: i16 = 3;
const S_SERVER_PRIVATE_KEY: i16 = 4;

// JOIN response fields.
const R_SERVER_UFRAG: i16 = 1;
const R_VIP_IP4: i16 = 2;
const R_VIP_IP6: i16 = 3;

const DTLS_ACTIVE: i32 = 1;
const DTLS_PASSIVE: i32 = 2;
const TRACK_UNKNOWN: i32 = 0;
const TRACK_GENAI_AUDIO: i32 = 1;

pub const HATCH_USE_CASE: i32 = 26;
pub const META_AI_CALLEE: &str = "156025504001094";
pub const COSMOS_OPUS_PT: u8 = 111;
pub const COSMOS_REMOTE_SSRC: u32 = 200;

fn failed(detail: impl std::fmt::Display) -> Error {
    Error::failed("voice.call", detail)
}

fn vip_type_id(name: &str) -> Option<i32> {
    Some(match name {
        "UNKNOWN" => 0,
        "META_AI_AT_GEDGE" => 1,
        "META_AI" => 2,
        "WAVEFORM" => 3,
        "SG" => 4,
        "SG_AT_GEDGE" => 5,
        "KEPLER" => 6,
        "MNEMO" => 7,
        "HATCH" => 8,
        _ => return None,
    })
}

struct Writer {
    buf: Vec<u8>,
    last: i16,
    stack: Vec<i16>,
}

impl Writer {
    fn new() -> Self {
        Self { buf: Vec::new(), last: 0, stack: Vec::new() }
    }

    fn varint(&mut self, mut n: u64) {
        while n > 0x7f {
            self.buf.push(((n & 0x7f) as u8) | 0x80);
            n >>= 7;
        }
        self.buf.push(n as u8);
    }

    fn i32(&mut self, v: i32) {
        let zz = ((v << 1) ^ (v >> 31)) as u32;
        self.varint(u64::from(zz));
    }

    fn i64(&mut self, v: i64) {
        let zz = ((v << 1) ^ (v >> 63)) as u64;
        self.varint(zz);
    }

    fn binary(&mut self, bytes: &[u8]) {
        self.varint(bytes.len() as u64);
        self.buf.extend_from_slice(bytes);
    }

    fn string(&mut self, text: &str) {
        self.binary(text.as_bytes());
    }

    fn struct_begin(&mut self) {
        self.stack.push(self.last);
        self.last = 0;
    }

    fn struct_end(&mut self) {
        self.last = self.stack.pop().unwrap_or(0);
    }

    fn field(&mut self, fid: i16, ftype: u8) {
        let delta = fid - self.last;
        if (1..=15).contains(&delta) {
            self.buf.push(((delta as u8) << 4) | ftype);
        } else {
            self.buf.push(ftype);
            self.i32(i32::from(fid));
        }
        self.last = fid;
    }

    fn stop(&mut self) {
        self.buf.push(T_STOP);
    }
}

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
    last: i16,
    stack: Vec<i16>,
}

impl<'a> Reader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0, last: 0, stack: Vec::new() }
    }

    fn byte(&mut self) -> Result<u8> {
        let b = *self.data.get(self.pos).ok_or_else(|| failed("truncated JOIN reply"))?;
        self.pos += 1;
        Ok(b)
    }

    fn varint(&mut self) -> Result<u64> {
        let mut n = 0u64;
        let mut shift = 0u32;
        loop {
            let b = self.byte()?;
            if shift >= 64 {
                return Err(failed("malformed varint in JOIN reply"));
            }
            n |= u64::from(b & 0x7f) << shift;
            if (b & 0x80) == 0 {
                return Ok(n);
            }
            shift += 7;
        }
    }

    fn i32(&mut self) -> Result<i32> {
        let n = self.varint()? as u32;
        Ok(((n >> 1) as i32) ^ -((n & 1) as i32))
    }

    fn binary(&mut self) -> Result<&'a [u8]> {
        let len = self.varint()? as usize;
        let end = self.pos.checked_add(len).ok_or_else(|| failed("truncated JOIN reply"))?;
        let out = self.data.get(self.pos..end).ok_or_else(|| failed("truncated JOIN reply"))?;
        self.pos = end;
        Ok(out)
    }

    fn string(&mut self) -> Result<String> {
        Ok(String::from_utf8_lossy(self.binary()?).into_owned())
    }

    fn struct_begin(&mut self) {
        self.stack.push(self.last);
        self.last = 0;
    }

    fn struct_end(&mut self) {
        self.last = self.stack.pop().unwrap_or(0);
    }

    fn field(&mut self) -> Result<Option<(i16, u8)>> {
        let b = self.byte()?;
        if b == T_STOP {
            return Ok(None);
        }
        let ftype = b & 0x0f;
        let delta = i16::from(b >> 4);
        let fid = if delta != 0 { self.last + delta } else { self.i32()? as i16 };
        self.last = fid;
        Ok(Some((fid, ftype)))
    }

    fn skip(&mut self, ftype: u8) -> Result<()> {
        match ftype {
            T_TRUE | T_FALSE => Ok(()),
            T_BYTE => {
                self.byte()?;
                Ok(())
            }
            T_I16 | T_I32 | T_I64 => {
                self.varint()?;
                Ok(())
            }
            T_DOUBLE => {
                let end = self.pos.checked_add(8).ok_or_else(|| failed("truncated JOIN reply"))?;
                if end > self.data.len() {
                    return Err(failed("truncated JOIN reply"));
                }
                self.pos = end;
                Ok(())
            }
            T_BINARY => {
                self.binary()?;
                Ok(())
            }
            T_LIST | T_SET => {
                let b = self.byte()?;
                let mut count = usize::from(b >> 4);
                if count == 15 {
                    count = self.varint()? as usize;
                }
                let elem = b & 0x0f;
                for _ in 0..count {
                    self.skip(elem)?;
                }
                Ok(())
            }
            T_MAP => {
                let count = self.varint()? as usize;
                if count > 0 {
                    let kinds = self.byte()?;
                    for _ in 0..count {
                        self.skip(kinds >> 4)?;
                        self.skip(kinds & 0x0f)?;
                    }
                }
                Ok(())
            }
            T_STRUCT => {
                self.struct_begin();
                while let Some((_, inner)) = self.field()? {
                    self.skip(inner)?;
                }
                self.struct_end();
                Ok(())
            }
            other => Err(failed(format!("unsupported Thrift type {other}"))),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct MediaEndpoint {
    pub host: String,
    pub port: u16,
    pub vip_type: String,
    pub ip4: Option<String>,
    pub ip6: Option<String>,
}

impl MediaEndpoint {
    pub fn edgeray_vip(&self) -> &str {
        self.ip6
            .as_deref()
            .filter(|s| !s.is_empty())
            .or_else(|| self.ip4.as_deref().filter(|s| !s.is_empty()))
            .unwrap_or(&self.host)
    }
}

/// Parse `voice.calls.media_endpoint` reply (snake_case).
pub fn parse_media_endpoint(value: &Value) -> Result<MediaEndpoint> {
    let host = value["host"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| failed("The voice service did not offer a media endpoint."))?;
    if value["enable_media_to_cosmos"].as_bool() != Some(true) {
        return Err(failed("This account has no Cosmos media bridge, so calls can't connect."));
    }
    Ok(MediaEndpoint {
        host: host.to_string(),
        port: value["port"].as_u64().and_then(|p| u16::try_from(p).ok()).unwrap_or(3478),
        vip_type: value["vip_type"].as_str().filter(|s| !s.is_empty()).unwrap_or("UNKNOWN").to_string(),
        ip4: value["ip4_address"].as_str().filter(|s| !s.is_empty()).map(String::from),
        ip6: value["ip6_address"].as_str().filter(|s| !s.is_empty()).map(String::from),
    })
}

pub struct JoinParams {
    pub client_ufrag: String,
    pub server_ufrag: String,
    pub client_ice_pwd: String,
    pub server_ice_pwd: String,
    pub server_private_key: String,
    pub client_dtls_fingerprint: String,
    pub server_public_key: String,
    pub edgeray_vip: String,
    pub app_messages: Vec<(String, Value)>,
    pub client_dtls_active: bool,
    pub vip_type: Option<String>,
    pub enable_dtls_in_stun: bool,
    pub ai_session_calling_params: Option<Vec<u8>>,
    pub use_case: Option<i32>,
    pub client_audio_ssrc: Option<u32>,
}

/// Hatch calling parameters struct embedded in field 16 of JOIN.
pub fn hatch_calling_params() -> Vec<u8> {
    let mut w = Writer::new();
    w.field(1, T_I32);
    w.i32(HATCH_USE_CASE);
    w.field(2, T_BINARY);
    w.string(META_AI_CALLEE);
    w.field(3, T_BINARY);
    w.string("ecto_voice_ai");
    w.stop();
    w.buf
}

/// Default Hatch audio app_messages for a 1:1 Muse voice call.
pub fn hatch_app_messages() -> Vec<(String, Value)> {
    vec![
        (
            "joining_context".into(),
            json!({"peer_id": META_AI_CALLEE, "is_meta_ai_call": true}),
        ),
        (
            "meta_ai_session_metadata".into(),
            json!({
                "entry_point": "user_initiated",
                "call_trigger": "user_initiated",
                "is_experimental_mode": "0",
                "psi_enabled": "0",
                "psi_per_query_opt_in_enabled": "0",
                "video_embodiment_enabled": "0",
                "use_case": HATCH_USE_CASE.to_string(),
                "bot_id": META_AI_CALLEE,
                "enable_genai_unified_response": "true",
            }),
        ),
    ]
}

fn write_join_struct(w: &mut Writer, join: &JoinParams) {
    w.struct_begin();
    w.field(J_CLIENT_UFRAG, T_BINARY);
    w.string(&join.client_ufrag);
    w.field(J_SERVER_UFRAG, T_BINARY);
    w.string(&join.server_ufrag);
    w.field(J_SECRETS, T_STRUCT);
    w.struct_begin();
    w.field(S_CLIENT_ICE_PWD, T_BINARY);
    w.string(&join.client_ice_pwd);
    w.field(S_SERVER_ICE_PWD, T_BINARY);
    w.string(&join.server_ice_pwd);
    w.field(S_SERVER_PRIVATE_KEY, T_BINARY);
    w.string(&join.server_private_key);
    w.stop();
    w.struct_end();
    w.field(J_CLIENT_DTLS_FINGERPRINT, T_BINARY);
    w.string(&join.client_dtls_fingerprint);
    w.field(J_SERVER_PUBLIC_KEY, T_BINARY);
    w.string(&join.server_public_key);
    w.field(J_EDGERAY_VIP, T_BINARY);
    w.string(&join.edgeray_vip);
    if !join.app_messages.is_empty() {
        w.field(J_APP_MESSAGES, T_LIST);
        let len = join.app_messages.len();
        if len < 15 {
            w.buf.push(((len as u8) << 4) | T_STRUCT);
        } else {
            w.buf.push(0xf0 | T_STRUCT);
            w.varint(len as u64);
        }
        for (topic, payload) in &join.app_messages {
            w.struct_begin();
            w.field(1, T_BINARY);
            w.string(topic);
            w.field(2, T_BINARY);
            w.string(&payload.to_string());
            w.stop();
            w.struct_end();
        }
    }
    w.field(J_CLIENT_DTLS_MODE, T_I32);
    w.i32(if join.client_dtls_active { DTLS_ACTIVE } else { DTLS_PASSIVE });
    w.field(J_AUDIO_TRACK_TYPE, T_I32);
    w.i32(TRACK_GENAI_AUDIO);
    w.field(J_VIDEO_TRACK_TYPE, T_I32);
    w.i32(TRACK_UNKNOWN);
    if let Some(vt) = join.vip_type.as_deref().and_then(vip_type_id) {
        w.field(J_VIP_TYPE, T_I32);
        w.i32(vt);
    }
    w.field(J_ENABLE_DTLS_IN_STUN, if join.enable_dtls_in_stun { T_TRUE } else { T_FALSE });
    if let Some(params) = &join.ai_session_calling_params {
        if !params.is_empty() {
            w.field(J_AI_SESSION_CALLING_PARAMS, T_BINARY);
            w.binary(params);
        }
    }
    if let Some(use_case) = join.use_case {
        w.field(J_USE_CASE, T_I32);
        w.i32(use_case);
    }
    if let Some(ssrc) = join.client_audio_ssrc {
        if ssrc != 0 {
            w.field(J_CLIENT_AUDIO_SSRC, T_I64);
            w.i64(i64::from(ssrc));
        }
    }
    w.stop();
    w.struct_end();
}

/// Base64 of the two concatenated Compact Thrift structs `voice.calls.join` expects.
pub fn join_payload(client_session_id: &str, transaction_id: i32, join: &JoinParams) -> String {
    let mut header = Writer::new();
    header.struct_begin();
    header.field(H_CLIENT_SESSION_ID, T_BINARY);
    header.string(client_session_id);
    header.field(H_TRANSACTION_ID, T_I32);
    header.i32(transaction_id);
    header.stop();
    header.struct_end();

    let mut body = Writer::new();
    body.struct_begin();
    body.field(B_JOIN_REQUEST, T_STRUCT);
    write_join_struct(&mut body, join);
    body.stop();
    body.struct_end();

    let mut combined = header.buf;
    combined.extend_from_slice(&body.buf);
    B64.encode(combined)
}

#[derive(Debug, PartialEq, Clone)]
pub struct ReplyHeader {
    pub client_session_id: String,
    pub server_info_data: Option<String>,
    pub transaction_id: i32,
}

#[derive(Debug, PartialEq, Clone, Default)]
pub struct JoinReply {
    pub server_ufrag: Option<String>,
    pub vip_ip4: Option<String>,
    pub vip_ip6: Option<String>,
}

pub fn parse_join_reply(raw_b64: &str) -> Result<(ReplyHeader, JoinReply)> {
    let data = B64.decode(raw_b64.trim()).map_err(|_| failed("invalid JOIN reply"))?;
    let mut r = Reader::new(&data);

    let mut client_session_id = String::new();
    let mut server_info_data = None;
    let mut transaction_id = None;
    r.struct_begin();
    while let Some((fid, ftype)) = r.field()? {
        match (fid, ftype) {
            (H_CLIENT_SESSION_ID, T_BINARY) => client_session_id = r.string()?,
            (H_SERVER_INFO_DATA, T_BINARY) => server_info_data = Some(r.string()?),
            (H_TRANSACTION_ID, T_I32) => transaction_id = Some(r.i32()?),
            _ => r.skip(ftype)?,
        }
    }
    r.struct_end();

    let mut reply = JoinReply::default();
    r.struct_begin();
    while let Some((fid, ftype)) = r.field()? {
        if fid == B_JOIN_RESPONSE && ftype == T_STRUCT {
            r.struct_begin();
            while let Some((iid, itype)) = r.field()? {
                match (iid, itype) {
                    (R_SERVER_UFRAG, T_BINARY) => reply.server_ufrag = Some(r.string()?),
                    (R_VIP_IP4, T_BINARY) => reply.vip_ip4 = Some(r.string()?),
                    (R_VIP_IP6, T_BINARY) => reply.vip_ip6 = Some(r.string()?),
                    _ => r.skip(itype)?,
                }
            }
            r.struct_end();
        } else {
            r.skip(ftype)?;
        }
    }
    r.struct_end();

    let transaction_id = transaction_id.ok_or_else(|| failed("JOIN reply has no transaction id"))?;
    Ok((ReplyHeader { client_session_id, server_info_data, transaction_id }, reply))
}

pub fn join_body(call_id: &str, payload_b64: &str) -> Value {
    json!({
        "call_id": call_id,
        "device": "app-audio",
        "call_media_type": "audio",
        "enable_media_to_cosmos": true,
        "payload_b64": payload_b64,
    })
}

/// Format Unix milliseconds as UTC ISO-8601 `YYYY-MM-DDTHH:MM:SS.mmmZ`.
pub fn iso_utc_ms(ms: i64) -> String {
    let secs = ms.div_euclid(1000);
    let millis = ms.rem_euclid(1000);
    let days = secs.div_euclid(86_400);
    let sod = secs.rem_euclid(86_400);
    let hh = sod / 3600;
    let mm = (sod % 3600) / 60;
    let ss = sod % 60;
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    format!("{year:04}-{m:02}-{d:02}T{hh:02}:{mm:02}:{ss:02}.{millis:03}Z")
}

pub fn now_utc_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

pub fn end_call_body(call_id: &str, session_id: &str, started_ms: i64, ended_ms: i64) -> Value {
    let ended_ms = ended_ms.max(started_ms + 1);
    json!({
        "call_id": call_id,
        "client_session_id": session_id,
        "call_started_at": iso_utc_ms(started_ms),
        "call_ended_at": iso_utc_ms(ended_ms),
    })
}

pub fn uuid_v4() -> String {
    let mut b = [0u8; 16];
    let _ = getrandom::fill(&mut b);
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15]
    )
}

pub fn random_u32() -> u32 {
    let mut b = [0u8; 4];
    let _ = getrandom::fill(&mut b);
    u32::from_le_bytes(b)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(s: &str) -> Vec<u8> {
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
            .collect()
    }

    #[test]
    fn join_payload_matches_hand_assembled_thrift_bytes() {
        // Exact vector from nikships/muse-cli tests/test_voice_call.py.
        let expected = hex(concat!(
            "18027331250e00",
            "1c",
            "180175", "180176", "1c",
            "280170", "180171", "18016b", "00",
            "180166", "18014b", "1803766970",
            "2504", "3502", "1500", "1504", "12", "00",
            "00",
        ));
        let join = JoinParams {
            client_ufrag: "u".into(),
            server_ufrag: "v".into(),
            client_ice_pwd: "p".into(),
            server_ice_pwd: "q".into(),
            server_private_key: "k".into(),
            client_dtls_fingerprint: "f".into(),
            server_public_key: "K".into(),
            edgeray_vip: "vip".into(),
            app_messages: vec![],
            client_dtls_active: false,
            vip_type: Some("META_AI".into()),
            enable_dtls_in_stun: false,
            ai_session_calling_params: None,
            use_case: None,
            client_audio_ssrc: None,
        };
        let encoded = join_payload("s1", 7, &join);
        assert_eq!(B64.decode(encoded).unwrap(), expected);
    }

    #[test]
    fn hatch_calling_params_match_exact_bytes() {
        let expected = b"\x15\x34\x18\x0f156025504001094\x18\x0decto_voice_ai\x00";
        assert_eq!(hatch_calling_params(), expected);
    }

    #[test]
    fn join_reply_parses_and_rejects_truncated_or_missing_tx() {
        let reply_bytes = hex(concat!(
            "18027331250e00",
            "2c",
            "18027632", "180831302e302e302e31", "36a413", "00",
            "00",
        ));
        let (header, reply) = parse_join_reply(&B64.encode(&reply_bytes)).unwrap();
        assert_eq!(header.client_session_id, "s1");
        assert_eq!(header.transaction_id, 7);
        assert_eq!(header.server_info_data, None);
        assert_eq!(reply.server_ufrag.as_deref(), Some("v2"));
        assert_eq!(reply.vip_ip4.as_deref(), Some("10.0.0.1"));
        assert_eq!(reply.vip_ip6, None);

        // Missing transaction id.
        assert!(parse_join_reply(&B64.encode(hex("1802733100"))).is_err());
        // Truncated.
        assert!(parse_join_reply(&B64.encode(&reply_bytes[..reply_bytes.len() - 4])).is_err());
    }

    #[test]
    fn media_endpoint_requires_cosmos_flag() {
        let ep = parse_media_endpoint(&json!({
            "host": "cosmos.example",
            "port": 3478,
            "vip_type": "META_AI",
            "ip4_address": "10.0.0.1",
            "enable_media_to_cosmos": true,
        }))
        .unwrap();
        assert_eq!(ep.edgeray_vip(), "10.0.0.1");
        assert!(parse_media_endpoint(&json!({"host": "x", "enable_media_to_cosmos": false})).is_err());
    }

    #[test]
    fn utc_iso_formats_cleanly() {
        assert_eq!(iso_utc_ms(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(iso_utc_ms(1_766_534_400_123), "2025-12-24T00:00:00.123Z");
    }
}
