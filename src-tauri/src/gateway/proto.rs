// The gateway's protobuf messages. Written out by hand from desc0.bin
// (noise_transport.proto) and desc1.bin (noise_envelope.proto) so the build
// needs no protoc; a test checks every field number against those files.

#[derive(Clone, PartialEq, prost::Message)]
pub struct NoiseTransportFrame {
    #[prost(int64, optional, tag = "1")]
    pub chunk_id: Option<i64>,
    #[prost(uint32, optional, tag = "2")]
    pub chunk_index: Option<u32>,
    #[prost(uint32, optional, tag = "3")]
    pub total_chunks: Option<u32>,
    #[prost(bytes = "vec", optional, tag = "4")]
    pub payload: Option<Vec<u8>>,
}

#[derive(Clone, PartialEq, prost::Message)]
pub struct ServiceRequest {
    /// ServiceType: daemon 0, sentinel 1, vault 2, authd 3, ssh_access 4, yolk 5.
    #[prost(int32, tag = "1")]
    pub service: i32,
    #[prost(bytes = "vec", tag = "2")]
    pub payload: Vec<u8>,
}

#[derive(Clone, PartialEq, prost::Message)]
pub struct ServiceResponse {
    #[prost(bytes = "vec", tag = "1")]
    pub payload: Vec<u8>,
}

#[derive(Clone, PartialEq, prost::Message)]
pub struct ServiceFrame {
    #[prost(int64, tag = "1")]
    pub stream_id: i64,
    #[prost(oneof = "Kind", tags = "2, 3, 4, 5")]
    pub kind: Option<Kind>,
}

#[derive(Clone, PartialEq, prost::Oneof)]
pub enum Kind {
    #[prost(message, tag = "2")]
    Request(ApplicationRequest),
    #[prost(message, tag = "3")]
    Response(ApplicationResponse),
    #[prost(message, tag = "4")]
    BodyChunk(BodyChunk),
    #[prost(message, tag = "5")]
    Reset(Reset),
}

#[derive(Clone, PartialEq, prost::Message)]
pub struct Header {
    #[prost(string, tag = "1")]
    pub key: String,
    #[prost(string, tag = "2")]
    pub value: String,
}

#[derive(Clone, PartialEq, prost::Message)]
pub struct ApplicationRequest {
    #[prost(string, tag = "1")]
    pub verb: String,
    #[prost(string, tag = "2")]
    pub path: String,
    #[prost(message, repeated, tag = "3")]
    pub headers: Vec<Header>,
    #[prost(bytes = "vec", tag = "4")]
    pub body: Vec<u8>,
    #[prost(bool, tag = "5")]
    pub end_body: bool,
}

#[derive(Clone, PartialEq, prost::Message)]
pub struct ApplicationResponse {
    #[prost(int32, tag = "1")]
    pub status: i32,
    #[prost(message, repeated, tag = "2")]
    pub headers: Vec<Header>,
    #[prost(bytes = "vec", tag = "3")]
    pub body: Vec<u8>,
    #[prost(bool, tag = "4")]
    pub end_body: bool,
}

#[derive(Clone, PartialEq, prost::Message)]
pub struct BodyChunk {
    #[prost(bytes = "vec", tag = "1")]
    pub data: Vec<u8>,
    #[prost(bool, tag = "2")]
    pub end_body: bool,
}

#[derive(Clone, PartialEq, prost::Message)]
pub struct Reset {
    #[prost(int32, tag = "1")]
    pub code: i32,
    #[prost(string, tag = "2")]
    pub reason: String,
}

#[cfg(test)]
mod tests {
    use prost::Message;
    use prost_types::FileDescriptorProto;

    #[test]
    fn field_numbers_match_the_descriptors() {
        let mut seen = Vec::new();
        for raw in [&include_bytes!("desc0.bin")[..], &include_bytes!("desc1.bin")[..]] {
            for message in FileDescriptorProto::decode(raw).unwrap().message_type {
                let fields: Vec<String> = message
                    .field
                    .iter()
                    .map(|f| format!("{}={}", f.name(), f.number()))
                    .collect();
                seen.push(format!("{}: {}", message.name(), fields.join(" ")));
            }
        }
        assert_eq!(
            seen,
            [
                "NoiseTransportFrame: chunk_id=1 chunk_index=2 total_chunks=3 payload=4",
                "ServiceRequest: service=1 payload=2",
                "ServiceResponse: payload=1",
                "ServiceFrame: stream_id=1 request=2 response=3 body_chunk=4 reset=5",
                "Header: key=1 value=2",
                "ApplicationRequest: verb=1 path=2 headers=3 body=4 end_body=5",
                "ApplicationResponse: status=1 headers=2 body=3 end_body=4",
                "BodyChunk: data=1 end_body=2",
                "Reset: code=1 reason=2",
            ]
        );
    }
}
