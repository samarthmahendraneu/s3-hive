use crate::groups::{TorrentHandshakeReq, TorrentHandshakeResp, TorrentSyncMsg};
use crate::organism::{GossipMessage, HiveOrganism};
use chrono::Utc;
use dashmap::DashMap;
use iroh::endpoint::{presets, Connection};
use iroh::{Endpoint, EndpointId, SecretKey};
use s3_fly_core::crypto::{blake3_hex, seal_secret_file, unseal_secret_file};
use s3_fly_core::{Result, S3FlyError};
use serde::{Deserialize, Serialize};
use std::net::UdpSocket;
use std::path::Path;
use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;
use tokio::task::JoinHandle;

/// QUIC ALPN identifier for S3-Hive v2 unified binary (`postcard`) NAT-traversing P2P RPCs.
pub const S3_FLY_P2P_ALPN: &[u8] = b"s3-hive/p2p/2";

/// 4-byte wire framing header: magic `"SH"` + wire version `2` + flags `0`.
const WIRE_MAGIC_V2: [u8; 4] = [b'S', b'H', 2, 0];

/// Maximum framed RPC payload (64 MiB — supports large RS erasure-coded shards cleanly).
const MAX_FRAME_BYTES: usize = 64 * 1024 * 1024;

/// Unified binary wire RPC covering BOTH S3 cluster shard/gossip operations AND BitTorrent
/// Swarm Group sync over a single encrypted NAT-traversing `iroh` QUIC transport.
/// Encoded with `postcard` (0% JSON/base64 binary bloat!).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum P2pRequest {
    /// Authenticated SWIM heartbeat ping.
    Ping { auth_tag: String },
    /// Authenticated cluster shard write (standard or Macrophage heal overwrite).
    PutShard {
        hash: String,
        heal: bool,
        auth_tag: String,
        bytes: Vec<u8>,
    },
    /// Authenticated cluster shard read (returns raw bytes for caller BLAKE3 immune check).
    GetShard { hash: String, auth_tag: String },
    /// Authenticated delta SWIM gossip exchange (serialized JSON bytes for forward schema compat).
    Gossip {
        auth_tag: String,
        msg_json: Vec<u8>,
    },
    /// BitTorrent Swarm Group authenticated handshake.
    Handshake(TorrentHandshakeReq),
    /// BitTorrent Swarm Group PEX + metadata sync.
    Sync(Box<TorrentSyncMsg>),
    /// Authenticated BitTorrent group piece fetch (requires valid group `join_proof`).
    GetPiece {
        group_id: String,
        device_id: String,
        join_proof: String,
        hash: String,
    },
    /// Authenticated BitTorrent group piece push.
    PutPiece {
        group_id: String,
        device_id: String,
        join_proof: String,
        hash: String,
        bytes: Vec<u8>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum P2pResponse {
    Pong,
    GossipReply { msg_json: Vec<u8> },
    Handshake(Box<TorrentHandshakeResp>),
    Sync(Box<TorrentSyncMsg>),
    Piece {
        hash: String,
        bytes: Option<Vec<u8>>,
    },
    Ack {
        ok: bool,
    },
    Error {
        message: String,
    },
}

/// Encode a `P2pRequest` or `P2pResponse` into binary v2 wire bytes (`postcard` — zero JSON bloat!).
pub fn encode_wire_v2<T: Serialize>(value: &T) -> Result<Vec<u8>> {
    let body = postcard::to_allocvec(value)
        .map_err(|e| S3FlyError::Serialization(format!("postcard encode failed: {e}")))?;
    if body.len() > MAX_FRAME_BYTES {
        return Err(S3FlyError::InvalidArgument("p2p frame exceeds 64 MiB limit".into()));
    }
    let mut framed = Vec::with_capacity(8 + body.len());
    framed.extend_from_slice(&WIRE_MAGIC_V2);
    framed.extend_from_slice(&(body.len() as u32).to_be_bytes());
    framed.extend_from_slice(&body);
    Ok(framed)
}

/// Decode a binary v2 wire payload body (`postcard`).
pub fn decode_wire_v2<T: for<'de> Deserialize<'de>>(body: &[u8]) -> Result<T> {
    postcard::from_bytes(body)
        .map_err(|e| S3FlyError::Serialization(format!("postcard decode failed: {e}")))
}

/// Persistent NAT-traversing internet P2P transport powered by `iroh 1.6` (QUIC + N0 DERP relays +
/// Pkarr/DNS global endpoint discovery + UDP hole-punching) with binary `postcard` framing and
/// pooled multiplexed QUIC connections (0 ms reconnect overhead across burst shard streams!).
pub struct IrohP2pNode {
    endpoint: Endpoint,
    node_id_str: String,
    conn_pool: DashMap<String, Connection>,
}

impl IrohP2pNode {
    /// Load or generate a persistent Ed25519 key in sealed `<data_dir>/iroh.key` (0600 AES-256-GCM)
    /// and bind an `iroh` QUIC endpoint with global N0 relays & NAT hole-punching enabled.
    pub async fn bind(data_dir: &Path) -> Result<Arc<Self>> {
        let key_path = data_dir.join("iroh.key");
        let secret_key = load_or_create_secret_key(data_dir, &key_path)?;

        let builder = Endpoint::builder(presets::N0)
            .secret_key(secret_key)
            .alpns(vec![S3_FLY_P2P_ALPN.to_vec()]);

        let endpoint = builder
            .bind()
            .await
            .map_err(|e| S3FlyError::Internal(format!("iroh P2P bind failed: {e}")))?;

        let node_id_str = endpoint.id().to_string();
        tracing::info!("iroh binary-v2 NAT-traversing P2P online: EndpointId={node_id_str}");

        Ok(Arc::new(Self {
            endpoint,
            node_id_str,
            conn_pool: DashMap::new(),
        }))
    }

    /// Persistent globally dialable `iroh` EndpointId (Ed25519 public key hex).
    pub fn node_id(&self) -> &str {
        &self.node_id_str
    }

    pub fn endpoint(&self) -> &Endpoint {
        &self.endpoint
    }

    /// Return a live pooled QUIC connection to `remote_id_str` (0 ms handshake!) or establish one.
    async fn get_or_connect(&self, remote_id_str: &str) -> Result<Connection> {
        let key = remote_id_str.trim();
        if let Some(existing) = self.conn_pool.get(key) {
            if existing.close_reason().is_none() {
                return Ok(existing.clone());
            }
        }
        self.conn_pool.remove(key);

        let remote_id = EndpointId::from_str(key)
            .map_err(|e| S3FlyError::InvalidArgument(format!("invalid iroh peer id: {e}")))?;

        let conn = tokio::time::timeout(
            Duration::from_secs(10),
            self.endpoint.connect(remote_id, S3_FLY_P2P_ALPN),
        )
        .await
        .map_err(|_| S3FlyError::QuorumUnavailable(format!("iroh connect timeout to {key}")))?
        .map_err(|e| S3FlyError::QuorumUnavailable(format!("iroh connect failed: {e}")))?;

        self.conn_pool.insert(key.to_string(), conn.clone());
        Ok(conn)
    }

    async fn execute_on_conn(conn: &Connection, framed: &[u8]) -> Result<P2pResponse> {
        let (mut send, mut recv) = conn
            .open_bi()
            .await
            .map_err(|e| S3FlyError::Internal(format!("iroh open_bi failed: {e}")))?;

        send.write_all(framed)
            .await
            .map_err(|e| S3FlyError::Internal(format!("iroh write frame failed: {e}")))?;
        let _ = send.finish();

        let mut hdr = [0u8; 8];
        recv.read_exact(&mut hdr)
            .await
            .map_err(|e| S3FlyError::Internal(format!("iroh read resp hdr failed: {e}")))?;
        if hdr[0..4] != WIRE_MAGIC_V2 {
            return Err(S3FlyError::Serialization(
                "invalid S3-Hive v2 wire magic".into(),
            ));
        }
        let resp_len = u32::from_be_bytes([hdr[4], hdr[5], hdr[6], hdr[7]]) as usize;
        if resp_len > MAX_FRAME_BYTES {
            return Err(S3FlyError::InvalidArgument(
                "iroh frame exceeds limit".into(),
            ));
        }
        let mut resp_buf = vec![0u8; resp_len];
        recv.read_exact(&mut resp_buf)
            .await
            .map_err(|e| S3FlyError::Internal(format!("iroh read resp body failed: {e}")))?;

        decode_wire_v2(&resp_buf)
    }

    /// Dial (or reuse a live pooled QUIC connection to) a remote host anywhere on the internet
    /// and execute a multiplexed binary `postcard`-framed RPC (0% JSON/base64 expansion!).
    pub async fn request(&self, remote_id_str: &str, req: &P2pRequest) -> Result<P2pResponse> {
        let framed = encode_wire_v2(req)?;
        let key = remote_id_str.trim();

        let conn = self.get_or_connect(key).await?;
        match Self::execute_on_conn(&conn, &framed).await {
            Ok(resp) => Ok(resp),
            Err(_) => {
                // Evict stale connection (e.g. Wi-Fi -> 5G+ handoff) and retry once on a fresh link.
                self.conn_pool.remove(key);
                let fresh = self.get_or_connect(key).await?;
                Self::execute_on_conn(&fresh, &framed).await
            }
        }
    }

    /// Spawn the background QUIC accept loop handling incoming unified binary v2 RPCs
    /// (cluster shards, delta gossip, BitTorrent MetadataTorrent syncs, and group pieces).
    pub fn spawn_accept_loop(self: Arc<Self>, hive: Arc<HiveOrganism>) -> JoinHandle<()> {
        tokio::spawn(async move {
            while let Some(incoming) = self.endpoint.accept().await {
                let hive_c = Arc::clone(&hive);
                tokio::spawn(async move {
                    let Ok(conn) = incoming.await else {
                        return;
                    };
                    loop {
                        let Ok((mut send, mut recv)) = conn.accept_bi().await else {
                            break;
                        };
                        let hive_inner = Arc::clone(&hive_c);
                        tokio::spawn(async move {
                            let mut hdr = [0u8; 8];
                            if recv.read_exact(&mut hdr).await.is_err() {
                                return;
                            }
                            if hdr[0..4] != WIRE_MAGIC_V2 {
                                return;
                            }
                            let len = u32::from_be_bytes([hdr[4], hdr[5], hdr[6], hdr[7]]) as usize;
                            if len > MAX_FRAME_BYTES {
                                return;
                            }
                            let mut body = vec![0u8; len];
                            if recv.read_exact(&mut body).await.is_err() {
                                return;
                            }
                            let resp = match decode_wire_v2::<P2pRequest>(&body) {
                                Ok(req) => handle_p2p_request(&hive_inner, req).await,
                                Err(e) => P2pResponse::Error {
                                    message: format!("invalid binary v2 p2p payload: {e}"),
                                },
                            };
                            if let Ok(encoded) = encode_wire_v2(&resp) {
                                let _ = send.write_all(&encoded).await;
                                let _ = send.finish();
                            }
                        });
                    }
                });
            }
        })
    }
}

async fn handle_p2p_request(hive: &HiveOrganism, req: P2pRequest) -> P2pResponse {
    let now_secs = Utc::now().timestamp();
    match req {
        P2pRequest::Ping { auth_tag } => {
            if let Err(e) = hive.peer_auth.verify(
                &auth_tag,
                "PING",
                "/_peer/ping",
                &blake3_hex(b""),
                now_secs,
                120,
            ) {
                return P2pResponse::Error {
                    message: e.to_string(),
                };
            }
            P2pResponse::Pong
        }
        P2pRequest::PutShard {
            hash,
            heal,
            auth_tag,
            bytes,
        } => {
            let path = format!("/_peer/shard/{hash}");
            let body_hash = blake3_hex(&bytes);
            if let Err(e) = hive
                .peer_auth
                .verify(&auth_tag, "PUT", &path, &body_hash, now_secs, 120)
            {
                return P2pResponse::Error {
                    message: e.to_string(),
                };
            }
            let Some(store) = hive.local_shard_store() else {
                return P2pResponse::Error {
                    message: "missing local shard store".into(),
                };
            };
            let res = if heal {
                store.overwrite_healed_shard(&hash, &bytes)
            } else {
                store.put_shard(&hash, &bytes)
            };
            match res {
                Ok(()) => P2pResponse::Ack { ok: true },
                Err(e) => P2pResponse::Error {
                    message: e.to_string(),
                },
            }
        }
        P2pRequest::GetShard { hash, auth_tag } => {
            let path = format!("/_peer/shard/{hash}");
            if let Err(e) = hive.peer_auth.verify(
                &auth_tag,
                "GET",
                &path,
                &blake3_hex(b""),
                now_secs,
                120,
            ) {
                return P2pResponse::Error {
                    message: e.to_string(),
                };
            }
            if let Err(error) = hive.authorize_cluster_shard_read(&hash) {
                return P2pResponse::Error {
                    message: error.to_string(),
                };
            }
            match hive.local_shard_store().map(|s| s.get_shard_raw(&hash)) {
                Some(Ok(bytes)) => P2pResponse::Piece { hash, bytes },
                Some(Err(e)) => P2pResponse::Error {
                    message: e.to_string(),
                },
                None => P2pResponse::Error {
                    message: "missing local shard store".into(),
                },
            }
        }
        P2pRequest::Gossip { auth_tag, msg_json } => {
            let body_hash = blake3_hex(&msg_json);
            if let Err(e) = hive.peer_auth.verify(
                &auth_tag,
                "POST",
                "/_peer/gossip",
                &body_hash,
                now_secs,
                120,
            ) {
                return P2pResponse::Error {
                    message: e.to_string(),
                };
            }
            let Ok(incoming) = serde_json::from_slice::<GossipMessage>(&msg_json) else {
                return P2pResponse::Error {
                    message: "invalid gossip JSON payload".into(),
                };
            };
            let remote_digests = incoming.catalog_digest.bucket_digests.clone();
            let _ = hive.merge_gossip(incoming);
            let reply = hive.build_gossip_message_for_digests(Some(&remote_digests));
            match serde_json::to_vec(&reply) {
                Ok(out) => P2pResponse::GossipReply { msg_json: out },
                Err(e) => P2pResponse::Error {
                    message: e.to_string(),
                },
            }
        }
        P2pRequest::Handshake(hreq) => match hive.handle_torrent_handshake(hreq) {
            Ok(resp) => P2pResponse::Handshake(Box::new(resp)),
            Err(e) => P2pResponse::Error {
                message: e.to_string(),
            },
        },
        P2pRequest::Sync(smsg) => match hive.handle_torrent_sync(*smsg) {
            Ok(reply) => P2pResponse::Sync(Box::new(reply)),
            Err(e) => P2pResponse::Error {
                message: e.to_string(),
            },
        },
        P2pRequest::GetPiece {
            group_id,
            device_id,
            join_proof,
            hash,
        } => {
            if let Err(error) =
                hive.authorize_group_piece_read(&group_id, &device_id, &join_proof, &hash)
            {
                return P2pResponse::Error {
                    message: error.to_string(),
                };
            }
            match hive.get_piece_from_cluster(&hash).await {
                Ok(bytes) => P2pResponse::Piece { hash, bytes },
                Err(e) => P2pResponse::Error {
                    message: e.to_string(),
                },
            }
        }
        P2pRequest::PutPiece {
            group_id,
            device_id,
            join_proof,
            hash,
            bytes,
        } => {
            if let Err(error) = hive.authorize_group_member(&group_id, &device_id, &join_proof) {
                return P2pResponse::Error {
                    message: error.to_string(),
                };
            }
            if blake3_hex(&bytes) != hash {
                return P2pResponse::Error {
                    message: "BLAKE3 shard integrity mismatch".into(),
                };
            }
            match hive.store_incoming_group_piece(&group_id, &hash, &bytes) {
                Ok(()) => P2pResponse::Ack { ok: true },
                Err(e) => P2pResponse::Error {
                    message: e.to_string(),
                },
            }
        }
    }
}

fn load_or_create_secret_key(data_dir: &Path, path: &Path) -> Result<SecretKey> {
    if let Ok(Some(raw)) = unseal_secret_file(data_dir, path, "iroh-ed25519") {
        if let Ok(bytes) = hex::decode(raw.trim()) {
            if bytes.len() == 32 {
                let arr: [u8; 32] = bytes.try_into().unwrap();
                return Ok(SecretKey::from_bytes(&arr));
            }
        }
    }
    let key = SecretKey::generate();
    let _ = seal_secret_file(data_dir, path, "iroh-ed25519", &hex::encode(key.to_bytes()));
    Ok(key)
}

/// Detect this Mac's primary LAN IPv4 address (for Wi-Fi / iPhone Web UI & local tracker URLs)
/// without sending any network packets.
pub fn detect_lan_ip() -> Option<String> {
    let sock = UdpSocket::bind("0.0.0.0:0").ok()?;
    sock.connect("8.8.8.8:80").ok()?;
    let addr = sock.local_addr().ok()?;
    let ip = addr.ip();
    if !ip.is_loopback() && !ip.is_unspecified() {
        Some(ip.to_string())
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn binary_postcard_wire_eliminates_json_bloat_on_shards() {
        let shard = vec![0xABu8; 65_536]; // 64 KiB binary shard
        let req = P2pRequest::PutShard {
            hash: blake3_hex(&shard),
            heal: false,
            auth_tag: "1765000000:abcdef".into(),
            bytes: shard.clone(),
        };
        let bin_framed = encode_wire_v2(&req).unwrap();
        let json_size = serde_json::to_vec(&req).unwrap().len();

        // Binary postcard wire should be ~65.7 KiB (< 1.02x raw shard), whereas JSON is ~260 KiB (~4x)!
        assert!(
            bin_framed.len() < shard.len() + 256,
            "expected near-1x binary framing, got {} bytes",
            bin_framed.len()
        );
        assert!(
            json_size > bin_framed.len() * 3,
            "expected >3x savings vs JSON ({json_size} vs {})",
            bin_framed.len()
        );

        assert_eq!(&bin_framed[0..4], &WIRE_MAGIC_V2);
        let decoded: P2pRequest = decode_wire_v2(&bin_framed[8..]).unwrap();
        match decoded {
            P2pRequest::PutShard { bytes, .. } => assert_eq!(bytes, shard),
            _ => panic!("wrong decoded variant"),
        }
    }

    #[test]
    fn p2p_boxed_variants_stay_compact_and_wire_compatible() {
        assert!(
            std::mem::size_of::<P2pRequest>() <= 256,
            "P2pRequest grew too large: {} bytes",
            std::mem::size_of::<P2pRequest>()
        );
        assert!(
            std::mem::size_of::<P2pResponse>() <= 128,
            "P2pResponse grew too large: {} bytes",
            std::mem::size_of::<P2pResponse>()
        );

        let now = Utc::now();
        let sync_msg = TorrentSyncMsg {
            group_id: "grp-test".into(),
            device: s3_fly_core::GroupDevice {
                device_id: "dev-a".into(),
                device_name: "Node A".into(),
                addr: "http://10.0.0.2:9000".into(),
                iroh_node_id: None,
                transport: "lan-http".into(),
                is_local: true,
                online: true,
                joined_at: now,
                last_seen: now,
                have_pieces: Default::default(),
                uploaded_bytes: 0,
                downloaded_bytes: 0,
                device_profile: Default::default(),
                owner_vault_id: None,
                owner_name: None,
            },
            metadata_torrent: s3_fly_core::MetadataTorrent {
                group_id: "grp-test".into(),
                revision: 1,
                metadata_info_hash: blake3_hex(b""),
                total_bytes: 0,
                piece_size: 1024,
                piece_hashes: Vec::new(),
                updated_at: now,
            },
            peers: Vec::new(),
            join_proof: "proof-123".into(),
        };

        let encoded = encode_wire_v2(&P2pRequest::Sync(Box::new(sync_msg.clone()))).unwrap();
        let decoded: P2pRequest = decode_wire_v2(&encoded[8..]).unwrap();
        match decoded {
            P2pRequest::Sync(inner) => {
                assert_eq!(inner.group_id, "grp-test");
                assert_eq!(inner.join_proof, "proof-123");
            }
            _ => panic!("expected P2pRequest::Sync"),
        }

        let resp_encoded = encode_wire_v2(&P2pResponse::Sync(Box::new(sync_msg))).unwrap();
        let resp_decoded: P2pResponse = decode_wire_v2(&resp_encoded[8..]).unwrap();
        match resp_decoded {
            P2pResponse::Sync(inner) => assert_eq!(inner.device.device_id, "dev-a"),
            _ => panic!("expected P2pResponse::Sync"),
        }
    }
}
