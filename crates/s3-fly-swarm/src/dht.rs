//! Zero-Config BitTorrent Mainline DHT (BEP-44 / Pkarr) Encrypted Group Rendezvous.
//!
//! Lets any two S3-Hive devices (Mac, NAS, Linux, iPhone on 5G+) discover each other anywhere on
//! the internet using **only** a shared `(Group Name, Passphrase)` — zero registration, zero
//! accounts, zero static IPs, and zero router port-forwarding:
//!
//! 1. Both devices deterministically derive the exact same Ed25519 keypair from
//!    `BLAKE3(group_id || group_secret)` (which itself came from memory-hard Argon2id).
//! 2. The peer list (`iroh` QUIC EndpointIds + optional LAN URLs) is encrypted with the group's
//!    AES-256-GCM key before touching the network, so public DHT nodes and Pkarr relays see zero
//!    plaintext EndpointIds, IP addresses, or group names.
//! 3. The encrypted payload is packed into a minimal RFC-1035 DNS TXT packet (`_s3hive.<z32_pk>`),
//!    signed with BEP-44 bencoded `3:seqi<ts>e1:v<len>:<dns>`, and published/fetched through
//!    redundant public Pkarr / BitTorrent Mainline DHT relays (`relay.pkarr.org`, `pkarr.pubky.org`,
//!    `dns.iroh.link/pkarr`).

use base64::{engine::general_purpose::URL_SAFE_NO_PAD as B64URL, Engine as _};
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use reqwest::Client;
use s3_fly_core::torrent::GroupMagnet;
use s3_fly_core::{Result, S3FlyError};
use serde::{Deserialize, Serialize};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Public decentralized Pkarr / BitTorrent Mainline DHT relays (zero registration required).
pub const DEFAULT_PKARR_RELAYS: &[&str] = &[
    "https://relay.pkarr.org",
    "https://pkarr.pubky.org",
    "https://dns.iroh.link/pkarr",
];

/// Standard z-base-32 alphabet used by Pkarr / BitTorrent BEP-44 public keys.
const Z32_ALPHABET: &[u8; 32] = b"ybndrfg8ejkmcpqxot1uwisza345h769";

/// Maximum DNS packet size strictly below BitTorrent BEP-44's 1000-byte mutable value cap.
const MAX_BEP44_DNS_BYTES: usize = 950;

/// Compact encrypted peer discovery record stored under `_s3hive.<z32_pubkey>`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DhtGroupPeers {
    /// Globally dialable `iroh` QUIC EndpointIds (5G / cellular / NAT hole-punching).
    #[serde(default)]
    pub ir: Vec<String>,
    /// Optional LAN HTTP endpoints for instant local Wi-Fi fallback.
    #[serde(default)]
    pub tr: Vec<String>,
}

impl DhtGroupPeers {
    /// Merge an incoming device's `iroh` EndpointId and optional LAN URL, keeping the payload
    /// compact (up to 4 most-recent peers) so it always fits comfortably under BEP-44's 1 KB cap.
    pub fn merge_local(&mut self, iroh_id: Option<&str>, lan_url: Option<&str>) {
        if let Some(ir) = iroh_id.map(str::trim).filter(|s| !s.is_empty()) {
            self.ir.retain(|x| x != ir);
            self.ir.insert(0, ir.to_string());
            self.ir.truncate(4);
        }
        if let Some(tr) = lan_url
            .map(str::trim)
            .filter(|s| (s.starts_with("http://") || s.starts_with("https://")) && !s.contains("127.0.0.1") && !s.contains("0.0.0.0"))
        {
            self.tr.retain(|x| x != tr);
            self.tr.insert(0, tr.to_string());
            self.tr.truncate(4);
        }
    }

    pub fn is_empty(&self) -> bool {
        self.ir.is_empty() && self.tr.is_empty()
    }
}

/// Encode bytes into standard z-base-32 (52 chars for a 32-byte Ed25519 public key).
pub fn zbase32_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity((bytes.len() * 8).div_ceil(5));
    let mut acc: u32 = 0;
    let mut bits: u32 = 0;
    for &b in bytes {
        acc = (acc << 8) | (b as u32);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            let idx = ((acc >> bits) & 0x1f) as usize;
            out.push(Z32_ALPHABET[idx] as char);
        }
    }
    if bits > 0 {
        let idx = ((acc << (5 - bits)) & 0x1f) as usize;
        out.push(Z32_ALPHABET[idx] as char);
    }
    out
}

/// Deterministically derive the Ed25519 Pkarr/BEP-44 signing keypair for a Swarm Group.
/// Any two devices knowing `(Group Name, Passphrase)` (or the magnet secret) derive the exact
/// same 52-character z-base-32 DHT address with zero central registration.
pub fn derive_group_dht_keypair(group_id: &str, secret_b64: &str) -> (SigningKey, String) {
    let mut material = Vec::with_capacity(group_id.len() + secret_b64.len() + 1);
    material.extend_from_slice(group_id.as_bytes());
    material.push(b':');
    material.extend_from_slice(secret_b64.as_bytes());
    let seed = blake3::keyed_hash(b"s3hive-bep44-pkarr-dht-seed-v1!!", &material);
    let signing = SigningKey::from_bytes(seed.as_bytes());
    let z32 = zbase32_encode(signing.verifying_key().as_bytes());
    (signing, z32)
}

fn bep44_signable_bytes(timestamp_us: u64, dns_packet: &[u8]) -> Vec<u8> {
    let prefix = format!("3:seqi{timestamp_us}e1:v{}:", dns_packet.len());
    let mut buf = Vec::with_capacity(prefix.len() + dns_packet.len());
    buf.extend_from_slice(prefix.as_bytes());
    buf.extend_from_slice(dns_packet);
    buf
}

fn encode_dns_name(labels: &[&str], out: &mut Vec<u8>) {
    for label in labels {
        let bytes = label.as_bytes();
        out.push(bytes.len() as u8);
        out.extend_from_slice(bytes);
    }
    out.push(0);
}

fn skip_dns_name(pkt: &[u8], mut pos: usize) -> Option<usize> {
    let mut jumps = 0;
    while pos < pkt.len() {
        let len = pkt[pos];
        if len == 0 {
            return Some(pos + 1);
        }
        if (len & 0xC0) == 0xC0 {
            // Compression pointer (2 bytes)
            return if pos + 2 <= pkt.len() {
                Some(pos + 2)
            } else {
                None
            };
        }
        pos += 1 + (len as usize);
        jumps += 1;
        if jumps > 64 {
            return None;
        }
    }
    None
}

/// Encode an encrypted TXT value into a minimal valid RFC-1035 authoritative DNS response packet.
pub fn build_txt_dns_packet(z32_pubkey: &str, txt_value: &str) -> Result<Vec<u8>> {
    let mut pkt = Vec::with_capacity(128 + txt_value.len());
    // Header: ID=0, Flags=0x8400 (QR=1, AA=1), QD=0, AN=1, NS=0, AR=0
    pkt.extend_from_slice(&[0, 0, 0x84, 0x00, 0, 0, 0, 1, 0, 0, 0, 0]);
    // Answer owner: _s3hive.<z32_pubkey>
    encode_dns_name(&["_s3hive", z32_pubkey], &mut pkt);
    // TYPE=TXT(16), CLASS=IN(1), TTL=300s
    pkt.extend_from_slice(&16u16.to_be_bytes());
    pkt.extend_from_slice(&1u16.to_be_bytes());
    pkt.extend_from_slice(&300u32.to_be_bytes());

    // Split TXT into <= 250-byte character-strings per RFC-1035 Section 3.3.14
    let raw = txt_value.as_bytes();
    let mut rdata = Vec::with_capacity(raw.len() + (raw.len() / 250) + 2);
    for chunk in raw.chunks(250) {
        rdata.push(chunk.len() as u8);
        rdata.extend_from_slice(chunk);
    }
    pkt.extend_from_slice(&(rdata.len() as u16).to_be_bytes());
    pkt.extend_from_slice(&rdata);

    if pkt.len() > MAX_BEP44_DNS_BYTES {
        return Err(S3FlyError::InvalidArgument(format!(
            "DHT DNS packet too large ({} bytes > {MAX_BEP44_DNS_BYTES})",
            pkt.len()
        )));
    }
    Ok(pkt)
}

/// Parse the first TXT record from a valid RFC-1035 DNS packet and reassemble its character-strings.
pub fn parse_txt_dns_packet(pkt: &[u8]) -> Option<String> {
    if pkt.len() < 12 {
        return None;
    }
    let qdcount = u16::from_be_bytes([pkt[4], pkt[5]]) as usize;
    let ancount = u16::from_be_bytes([pkt[6], pkt[7]]) as usize;
    let mut pos = 12usize;

    // Skip any question records
    for _ in 0..qdcount {
        pos = skip_dns_name(pkt, pos)?;
        pos = pos.checked_add(4)?; // QTYPE + QCLASS
        if pos > pkt.len() {
            return None;
        }
    }

    // Read answer records looking for TXT (type 16)
    for _ in 0..ancount {
        pos = skip_dns_name(pkt, pos)?;
        if pos + 10 > pkt.len() {
            return None;
        }
        let rtype = u16::from_be_bytes([pkt[pos], pkt[pos + 1]]);
        let rdlen = u16::from_be_bytes([pkt[pos + 8], pkt[pos + 9]]) as usize;
        pos += 10;
        if pos + rdlen > pkt.len() {
            return None;
        }
        let rdata = &pkt[pos..pos + rdlen];
        pos += rdlen;

        if rtype == 16 {
            let mut joined = Vec::with_capacity(rdlen);
            let mut i = 0;
            while i < rdata.len() {
                let clen = rdata[i] as usize;
                i += 1;
                if i + clen > rdata.len() {
                    break;
                }
                joined.extend_from_slice(&rdata[i..i + clen]);
                i += clen;
            }
            if let Ok(s) = String::from_utf8(joined) {
                if s.starts_with("v1:") {
                    return Some(s);
                }
            }
        }
    }
    None
}

/// Seal `peers` with the group's AES-256-GCM key and build a signed BEP-44 Pkarr HTTP wire packet:
/// `[64-byte Ed25519 signature][8-byte big-endian timestamp_us][RFC-1035 DNS packet]`.
pub fn build_signed_pkarr_packet(
    magnet: &GroupMagnet,
    peers: &DhtGroupPeers,
    min_timestamp_us: u64,
) -> Result<(String, u64, Vec<u8>)> {
    let (signing, z32) = derive_group_dht_keypair(&magnet.group_id, &magnet.secret_b64);
    let plaintext = serde_json::to_vec(peers)
        .map_err(|e| S3FlyError::Serialization(format!("DHT peers JSON encode failed: {e}")))?;

    let sse = magnet.derive_sse_key();
    let aad = format!("s3hive-dht-v1:{}", magnet.group_id);
    let (ct, nonce_b64) = sse.encrypt(aad.as_bytes(), &plaintext)?;
    let txt_val = format!("v1:{nonce_b64}.{}", B64URL.encode(&ct));

    let dns_pkt = build_txt_dns_packet(&z32, &txt_val)?;
    let now_us = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_micros() as u64;
    let ts_us = now_us.max(min_timestamp_us.saturating_add(1));

    let signable = bep44_signable_bytes(ts_us, &dns_pkt);
    let sig = signing.sign(&signable).to_bytes();

    let mut wire = Vec::with_capacity(72 + dns_pkt.len());
    wire.extend_from_slice(&sig);
    wire.extend_from_slice(&ts_us.to_be_bytes());
    wire.extend_from_slice(&dns_pkt);
    Ok((z32, ts_us, wire))
}

/// Verify a BEP-44 Pkarr HTTP wire packet's Ed25519 signature and decrypt the group peer list.
pub fn verify_and_decrypt_pkarr_packet(
    magnet: &GroupMagnet,
    wire: &[u8],
) -> Result<(u64, DhtGroupPeers)> {
    if wire.len() < 72 + 12 {
        return Err(S3FlyError::InvalidArgument("Pkarr wire packet too short".into()));
    }
    let (signing, _z32) = derive_group_dht_keypair(&magnet.group_id, &magnet.secret_b64);
    let vk: VerifyingKey = signing.verifying_key();

    let mut sig_bytes = [0u8; 64];
    sig_bytes.copy_from_slice(&wire[0..64]);
    let sig = Signature::from_bytes(&sig_bytes);

    let ts_us = u64::from_be_bytes([
        wire[64], wire[65], wire[66], wire[67], wire[68], wire[69], wire[70], wire[71],
    ]);
    let dns_pkt = &wire[72..];

    let signable = bep44_signable_bytes(ts_us, dns_pkt);
    vk.verify(&signable, &sig)
        .map_err(|_| S3FlyError::Crypto("invalid BEP-44 Pkarr Ed25519 signature".into()))?;

    let txt = parse_txt_dns_packet(dns_pkt)
        .ok_or_else(|| S3FlyError::Serialization("no _s3hive TXT record in Pkarr DNS packet".into()))?;
    let body = txt
        .strip_prefix("v1:")
        .ok_or_else(|| S3FlyError::Serialization("unsupported DHT TXT version".into()))?;
    let (nonce_b64, ct_b64) = body
        .split_once('.')
        .ok_or_else(|| S3FlyError::Serialization("malformed encrypted DHT TXT payload".into()))?;
    let ct = B64URL
        .decode(ct_b64)
        .map_err(|e| S3FlyError::Crypto(format!("invalid DHT ciphertext b64: {e}")))?;

    let sse = magnet.derive_sse_key();
    let aad = format!("s3hive-dht-v1:{}", magnet.group_id);
    let pt = sse.decrypt(aad.as_bytes(), &ct, nonce_b64)?;
    let peers: DhtGroupPeers = serde_json::from_slice(&pt)
        .map_err(|e| S3FlyError::Serialization(format!("invalid decrypted DHT peers JSON: {e}")))?;
    Ok((ts_us, peers))
}

/// Query public Pkarr / BitTorrent Mainline DHT relays in parallel to find any peers who have
/// published their `iroh` EndpointId / LAN URL for this `(Group Name, Passphrase)`!
pub async fn lookup_group_in_dht(
    http: &Client,
    magnet: &GroupMagnet,
) -> Option<(u64, DhtGroupPeers)> {
    let (_signing, z32) = derive_group_dht_keypair(&magnet.group_id, &magnet.secret_b64);

    let futs = DEFAULT_PKARR_RELAYS.iter().map(|relay| {
        let url = format!("{}/{z32}", relay.trim_end_matches('/'));
        let client = http.clone();
        let mag = magnet.clone();
        async move {
            let resp = client
                .get(&url)
                .timeout(Duration::from_secs(4))
                .send()
                .await
                .ok()?;
            if !resp.status().is_success() {
                return None;
            }
            let body = resp.bytes().await.ok()?;
            verify_and_decrypt_pkarr_packet(&mag, &body).ok()
        }
    });

    let results = futures::future::join_all(futs).await;
    let mut best: Option<(u64, DhtGroupPeers)> = None;
    for res in results.into_iter().flatten() {
        match &mut best {
            None => best = Some(res),
            Some((best_ts, best_peers)) => {
                // Merge peers across relays and keep the highest timestamp
                for ir in res.1.ir {
                    if !best_peers.ir.contains(&ir) && best_peers.ir.len() < 4 {
                        best_peers.ir.push(ir);
                    }
                }
                for tr in res.1.tr {
                    if !best_peers.tr.contains(&tr) && best_peers.tr.len() < 4 {
                        best_peers.tr.push(tr);
                    }
                }
                if res.0 > *best_ts {
                    *best_ts = res.0;
                }
            }
        }
    }
    best
}

/// Publish (merge + sign + encrypt) this device's live `iroh` EndpointId & optional LAN URL
/// into public Pkarr / BitTorrent Mainline DHT relays so any other device with the same
/// `(Group Name, Passphrase)` discovers us automatically across 5G or Wi-Fi!
pub async fn announce_group_to_dht(
    http: &Client,
    magnet: &GroupMagnet,
    local_iroh_id: Option<&str>,
    local_lan_url: Option<&str>,
) -> usize {
    let (prev_ts, mut peers) = lookup_group_in_dht(http, magnet)
        .await
        .unwrap_or((0, DhtGroupPeers::default()));
    peers.merge_local(local_iroh_id, local_lan_url);
    if peers.is_empty() {
        return 0;
    }

    let Ok((z32, _ts, wire)) = build_signed_pkarr_packet(magnet, &peers, prev_ts) else {
        return 0;
    };

    let futs = DEFAULT_PKARR_RELAYS.iter().map(|relay| {
        let url = format!("{}/{z32}", relay.trim_end_matches('/'));
        let client = http.clone();
        let payload = wire.clone();
        async move {
            matches!(
                client
                    .put(&url)
                    .timeout(Duration::from_secs(4))
                    .body(payload)
                    .send()
                    .await,
                Ok(resp) if resp.status().is_success()
            )
        }
    });

    let results = futures::future::join_all(futs).await;
    results.into_iter().filter(|&ok| ok).count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zbase32_and_bep44_encrypted_pkarr_roundtrip() {
        let m1 = GroupMagnet::from_name_and_passphrase(
            "Samarth-Hive",
            "honey-2026",
            Vec::new(),
            Vec::new(),
        );
        let m2 = GroupMagnet::from_name_and_passphrase(
            "samarth-hive",
            "honey-2026",
            Vec::new(),
            Vec::new(),
        );
        assert_eq!(m1.group_id, m2.group_id);

        let (_, z1) = derive_group_dht_keypair(&m1.group_id, &m1.secret_b64);
        let (_, z2) = derive_group_dht_keypair(&m2.group_id, &m2.secret_b64);
        assert_eq!(z1, z2);
        assert_eq!(z1.len(), 52);

        let mut peers = DhtGroupPeers::default();
        peers.merge_local(
            Some("d5a3328b291cf8bc3dee20f1982eebd374976c160beec2f4a726b09ef5777a9e"),
            Some("http://10.0.0.130:9000"),
        );
        peers.merge_local(
            Some("b57a7e896acbc0bad1692a9ca12ca091bcdb1d37347b84c25132fd6f7ff228ee"),
            Some("http://10.0.0.141:9000"),
        );

        let (z32, ts, mut wire) = build_signed_pkarr_packet(&m1, &peers, 0).expect("build pkarr");
        assert_eq!(z32, z1);
        assert!(wire.len() - 72 < MAX_BEP44_DNS_BYTES);

        // Ciphertext must never leak plaintext EndpointId or LAN IP to public DHT nodes!
        let wire_str = String::from_utf8_lossy(&wire);
        assert!(!wire_str.contains("10.0.0.130"));
        assert!(!wire_str.contains("d5a3328b291cf8bc"));

        // Second device with same Name + Passphrase verifies & decrypts cleanly
        let (parsed_ts, decoded) = verify_and_decrypt_pkarr_packet(&m2, &wire).expect("verify");
        assert_eq!(parsed_ts, ts);
        assert_eq!(decoded, peers);

        // Wrong passphrase cannot decrypt or verify
        let wrong = GroupMagnet::from_name_and_passphrase(
            "samarth-hive",
            "wrong-passphrase",
            Vec::new(),
            Vec::new(),
        );
        assert!(verify_and_decrypt_pkarr_packet(&wrong, &wire).is_err());

        // Tampering any byte invalidates Ed25519 signature
        let last = wire.len() - 1;
        wire[last] ^= 0xFF;
        assert!(verify_and_decrypt_pkarr_packet(&m2, &wire).is_err());
    }
}
