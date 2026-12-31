use chrono::Utc;
use reqwest::Client;
use s3_fly_core::crypto::{sign_sigv4_headers, SigV4Credentials};
use s3_fly_server::{
    build_router, build_router_with_options, is_loopback_bind, resolve_server_security_config,
    WebUiAuth, DEFAULT_DEV_ACCESS_KEY, DEFAULT_DEV_CLUSTER_SECRET, DEFAULT_DEV_SECRET_KEY,
};
use s3_fly_swarm::{HealReport, HiveOrganism, OrganismStatus};
use std::sync::Arc;
use tokio::net::TcpListener;
use uuid::Uuid;

async fn spawn_test_server(virtual_peers: usize, node_id: &str) -> (String, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!("s3-fly-api-{}", Uuid::new_v4()));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let endpoint = format!("http://{addr}");

    let hive = HiveOrganism::boot(
        &dir,
        node_id,
        addr.to_string(),
        "az-alpha",
        virtual_peers,
        "integration-secret",
        SigV4Credentials::default(),
    )
    .unwrap();

    // Explicit opt-out for loopback integration tests covering S3 XML / API semantics
    let web_auth = Arc::new(WebUiAuth::open(&dir));
    let app = build_router_with_options(hive, endpoint.clone(), web_auth, false);
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    (endpoint, dir)
}

#[tokio::test]
async fn full_s3_api_multipart_presign_and_chaos_healing_over_http() {
    let (base, dir) = spawn_test_server(9, "bee-api-01").await;
    let client = Client::new();

    // 1. Create Bucket + ListBuckets + HeadBucket
    let r = client.put(format!("{base}/photos")).send().await.unwrap();
    assert_eq!(r.status(), 200);

    let list_xml = client.get(format!("{base}/")).send().await.unwrap().text().await.unwrap();
    assert!(list_xml.contains("<Name>photos</Name>"));

    let head = client.head(format!("{base}/photos")).send().await.unwrap();
    assert_eq!(head.status(), 200);
    assert_eq!(head.headers().get("x-fly-erasure-profile").unwrap(), "RS(6,4)");

    // 2. Enable Versioning, Tagging, Policy, Lifecycle, CORS
    let r = client
        .put(format!("{base}/photos?versioning"))
        .body("<VersioningConfiguration><Status>Enabled</Status></VersioningConfiguration>")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);

    let r = client
        .put(format!("{base}/photos?tagging"))
        .body("<Tagging><TagSet><Tag><Key>env</Key><Value>hive</Value></Tag></TagSet></Tagging>")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 204);
    let tags_xml = client.get(format!("{base}/photos?tagging")).send().await.unwrap().text().await.unwrap();
    assert!(tags_xml.contains("<Value>hive</Value>"));

    // 3. PutObject with custom metadata + GetObject + Range 206 + CopyObject + ListObjectsV2
    let r = client
        .put(format!("{base}/photos/trips/alps.txt"))
        .header("content-type", "text/plain")
        .header("x-amz-meta-author", "samarth")
        .body("Hello S3-Fly Eleven Nines World!")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(r.headers().get("x-amz-server-side-encryption").unwrap(), "AES256");

    let get = client.get(format!("{base}/photos/trips/alps.txt")).send().await.unwrap();
    assert_eq!(get.status(), 200);
    assert_eq!(get.headers().get("x-amz-meta-author").unwrap(), "samarth");
    assert_eq!(get.text().await.unwrap(), "Hello S3-Fly Eleven Nines World!");

    // Range request -> 206 Partial Content
    let range = client
        .get(format!("{base}/photos/trips/alps.txt"))
        .header("range", "bytes=6-11")
        .send()
        .await
        .unwrap();
    assert_eq!(range.status(), 206);
    assert_eq!(range.text().await.unwrap(), "S3-Fly");

    // CopyObject
    let cp = client
        .put(format!("{base}/photos/trips/alps-copy.txt"))
        .header("x-amz-copy-source", "/photos/trips/alps.txt")
        .send()
        .await
        .unwrap();
    assert_eq!(cp.status(), 200);

    // ListObjectsV2 with delimiter -> CommonPrefixes
    let list_objs = client
        .get(format!("{base}/photos?list-type=2&delimiter=/"))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(list_objs.contains("<CommonPrefixes><Prefix>trips/</Prefix></CommonPrefixes>"));

    // 4. Multipart Upload flow
    let init_xml = client
        .post(format!("{base}/photos/video.bin?uploads"))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    let upload_id = s3_fly_server::xml::extract_tag_values(&init_xml, "UploadId")
        .pop()
        .unwrap();

    let p1 = client
        .put(format!("{base}/photos/video.bin?partNumber=1&uploadId={upload_id}"))
        .body("PART-ONE-")
        .send()
        .await
        .unwrap();
    let e1 = p1.headers().get("etag").unwrap().to_str().unwrap().to_string();

    let p2 = client
        .put(format!("{base}/photos/video.bin?partNumber=2&uploadId={upload_id}"))
        .body("PART-TWO")
        .send()
        .await
        .unwrap();
    let e2 = p2.headers().get("etag").unwrap().to_str().unwrap().to_string();

    let complete_body = format!(
        "<CompleteMultipartUpload><Part><PartNumber>1</PartNumber><ETag>{e1}</ETag></Part><Part><PartNumber>2</PartNumber><ETag>{e2}</ETag></Part></CompleteMultipartUpload>"
    );
    let comp = client
        .post(format!("{base}/photos/video.bin?uploadId={upload_id}"))
        .body(complete_body)
        .send()
        .await
        .unwrap();
    assert_eq!(comp.status(), 200);

    let assembled = client
        .get(format!("{base}/photos/video.bin"))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert_eq!(assembled, "PART-ONE-PART-TWO");

    // 5. Presigned URL generation + verification (valid succeeds, tampered returns 403!)
    let presign: serde_json::Value = client
        .get(format!("{base}/_fly/presign?bucket=photos&key=trips/alps.txt&expires=300"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let signed_url = presign["url"].as_str().unwrap();
    let ok_signed = client.get(signed_url).send().await.unwrap();
    assert_eq!(ok_signed.status(), 200);

    let tampered_url = format!("{signed_url}00");
    let bad_signed = client.get(&tampered_url).send().await.unwrap();
    assert_eq!(bad_signed.status(), 403);

    // 6. Organism status + Chaos kill + Bit-rot + Macrophage Heal + AI Cortex Evolve
    let status: OrganismStatus = client
        .get(format!("{base}/_fly/status"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(status.durability.meets_eleven_nines);
    assert!(status.durability.meets_four_nines_availability);

    client.post(format!("{base}/_fly/nodes/bee-host-02/kill")).send().await.unwrap();
    client.post(format!("{base}/_fly/chaos/corrupt")).send().await.unwrap();
    let heal: HealReport = client
        .post(format!("{base}/_fly/heal"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(heal.shards_healed >= 1);

    let evo: serde_json::Value = client
        .post(format!("{base}/_fly/cortex/evolve"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(evo["generation"], 1);

    // 7. Real multi-host HTTP join & gossip between two separate Axum servers!
    let (base2, dir2) = spawn_test_server(0, "bee-remote-02").await;
    let join_resp = client
        .post(format!("{base}/_fly/nodes/join"))
        .json(&serde_json::json!({
            "id": "bee-remote-02",
            "addr": base2,
            "zone": "az-remote",
            "virtual_host": false
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(join_resp.status(), 200);
    let nodes: Vec<serde_json::Value> = client
        .get(format!("{base}/_fly/nodes"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(nodes.iter().any(|n| n["id"] == "bee-remote-02"));

    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&dir2);
}

#[tokio::test]
async fn put_object_with_aws_chunked_streaming_body_stores_decoded_bytes() {
    let (base, dir) = spawn_test_server(9, "bee-aws-chunked-01").await;
    let client = Client::new();

    let put_bucket = client
        .put(format!("{base}/aws-chunked-bucket"))
        .send()
        .await
        .unwrap();
    assert_eq!(put_bucket.status(), 200);

    // AWS streaming SigV4 framing: HTTP body carries
    // `<hex size>;chunk-signature=...` chunk headers (as sent by
    // Restic/minio-go); the stored object must be the decoded payload.
    let payload: &[u8] = b"Hello aws-chunked world!";
    let mut framed = Vec::new();
    for chunk in [&payload[..6], &payload[6..]] {
        framed.extend_from_slice(format!("{:x};chunk-signature=00\r\n", chunk.len()).as_bytes());
        framed.extend_from_slice(chunk);
        framed.extend_from_slice(b"\r\n");
    }
    framed.extend_from_slice(b"0;chunk-signature=00\r\n\r\n");

    let put = client
        .put(format!("{base}/aws-chunked-bucket/hello.txt"))
        .header("content-encoding", "aws-chunked")
        .header("x-amz-content-sha256", "STREAMING-AWS4-HMAC-SHA256-PAYLOAD")
        .header("x-amz-decoded-content-length", payload.len().to_string())
        .body(framed)
        .send()
        .await
        .unwrap();
    assert_eq!(put.status(), 200);

    let get = client
        .get(format!("{base}/aws-chunked-bucket/hello.txt"))
        .send()
        .await
        .unwrap();
    assert_eq!(get.status(), 200);
    assert_eq!(
        get.headers().get("content-length").unwrap(),
        payload.len().to_string().as_str()
    );
    assert_eq!(get.bytes().await.unwrap().as_ref(), payload);

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn get_object_suffix_and_open_ended_ranges_return_206_with_exact_headers() {
    let (base, dir) = spawn_test_server(9, "bee-range-01").await;
    let client = Client::new();

    const BODY: &str = "Hello S3-Fly Eleven Nines World!";
    assert_eq!(BODY.len(), 32);

    let put_bucket = client.put(format!("{base}/ranges")).send().await.unwrap();
    assert_eq!(put_bucket.status(), 200);
    let put = client
        .put(format!("{base}/ranges/body.txt"))
        .body(BODY)
        .send()
        .await
        .unwrap();
    assert_eq!(put.status(), 200);

    // Suffix range: last 4 bytes. Open-ended range: offset 6 to end of object.
    for (range, expected_body, expected_range) in [
        ("bytes=-4", "rld!", "bytes 28-31/32"),
        ("bytes=6-", "S3-Fly Eleven Nines World!", "bytes 6-31/32"),
    ] {
        let resp = client
            .get(format!("{base}/ranges/body.txt"))
            .header("range", range)
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 206, "range {range}");
        assert_eq!(
            resp.headers().get("content-range").unwrap(),
            expected_range,
            "range {range}"
        );
        assert_eq!(
            resp.headers().get("content-length").unwrap(),
            expected_body.len().to_string().as_str(),
            "range {range}"
        );
        assert_eq!(resp.text().await.unwrap(), expected_body, "range {range}");
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn bittorrent_style_group_magnet_join_metadata_torrent_and_cross_device_sync() {
    // Device A (MacBook) creates a private group and uploads an encrypted RS(6,4) file
    let (dev_a, dir_a) = spawn_test_server(9, "device-macbook-a").await;
    // Device B (completely independent server with its own disk & node secret!)
    let (dev_b, dir_b) = spawn_test_server(0, "device-linux-b").await;
    let client = Client::new();

    // 1. Device A creates Swarm Group "Studio Assets" -> receives s3fly://join?... magnet URI
    let created: serde_json::Value = client
        .post(format!("{dev_a}/_fly/groups"))
        .json(&serde_json::json!({ "name": "Studio Assets" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();

    let group_id = created["group"]["id"].as_str().unwrap().to_string();
    let magnet_uri = created["magnet_uri"].as_str().unwrap().to_string();
    assert!(magnet_uri.starts_with("s3fly://join?xt=urn:s3fly:"));

    // 2. Device A uploads a secret file into the group's S3 bucket ("studio-assets")
    let secret_payload = "BitTorrent-style S3-Fly Group Payload — encrypted with group AES-256-GCM key & RS(6,4)!";
    let put = client
        .put(format!("{dev_a}/studio-assets/master-track.txt"))
        .body(secret_payload)
        .send()
        .await
        .unwrap();
    assert_eq!(put.status(), 200);

    // 3. Device B joins the group using ONLY the s3fly:// magnet link!
    let joined_resp = client
        .post(format!("{dev_b}/_fly/groups/join"))
        .json(&serde_json::json!({ "magnet_uri": magnet_uri }))
        .send()
        .await
        .unwrap();
    assert_eq!(joined_resp.status(), 200);
    let joined: serde_json::Value = joined_resp.json().await.unwrap();
    assert_eq!(joined["group"]["name"], "Studio Assets");
    assert!(joined["local_seed_percent"].as_f64().unwrap() >= 99.0);

    // 4. Device B can now serve the EXACT decrypted file directly via standard S3 GET!
    let fetched = client
        .get(format!("{dev_b}/studio-assets/master-track.txt"))
        .send()
        .await
        .unwrap();
    assert_eq!(fetched.status(), 200);
    assert_eq!(fetched.text().await.unwrap(), secret_payload);

    // 5. Inspect BitTorrent MetadataTorrent & peer bitfields on Device A
    let insp: serde_json::Value = client
        .get(format!("{dev_a}/_fly/groups/{group_id}/torrent"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let devices = insp["device_bitfields"].as_array().unwrap();
    assert!(devices.len() >= 2);
    assert!(devices.iter().any(|d| d["device_id"] == "device-linux-b"));

    // 6. Unauthorized device with tampered secret in magnet link MUST be rejected (403)!
    let bad_magnet = magnet_uri.replace("sk=", "sk=AAAA");
    let bad_resp = client
        .post(format!("{dev_b}/_fly/groups/join"))
        .json(&serde_json::json!({ "magnet_uri": bad_magnet }))
        .send()
        .await
        .unwrap();
    assert!(!bad_resp.status().is_success());

    let _ = std::fs::remove_dir_all(&dir_a);
    let _ = std::fs::remove_dir_all(&dir_b);
}

#[tokio::test]
async fn joining_one_hive_limits_file_access_to_that_hive_after_sync_and_restart() {
    use axum::{
        body::{to_bytes, Body},
        http::{Request, StatusCode},
        response::Response,
        Router,
    };
    use tower::ServiceExt;

    async fn request(app: &Router, method: &str, path: &str, body: &'static str) -> Response {
        app.clone()
            .oneshot(
                Request::builder()
                    .method(method)
                    .uri(path)
                    .body(Body::from(body))
                    .unwrap(),
            )
            .await
            .unwrap()
    }

    let host_dir = std::env::temp_dir().join(format!("s3-fly-hives-host-{}", Uuid::new_v4()));
    let phone_dir = std::env::temp_dir().join(format!("s3-fly-hives-phone-{}", Uuid::new_v4()));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let host = HiveOrganism::boot(
        &host_dir,
        "multi-hive-host",
        endpoint.clone(),
        "az-host",
        9,
        "integration-cluster-secret",
        SigV4Credentials::default(),
    )
    .unwrap();
    host.set_advertise_addr(&endpoint);
    let android = host
        .create_group_with_passphrase(
            "Android Hive",
            Some("android test phrase"),
            Some("android-hive"),
        )
        .unwrap();
    host.create_group_with_passphrase(
        "Family Hive",
        Some("family test phrase"),
        Some("family-hive"),
    )
    .unwrap();

    let host_app = build_router(Arc::clone(&host), endpoint.clone());
    let server = tokio::spawn(async move {
        axum::serve(listener, host_app).await.unwrap();
    });
    for (bucket, key, content) in [
        (
            "android-hive",
            "shared.txt",
            "fixture shared with Android Hive",
        ),
        (
            "family-hive",
            "family.txt",
            "fixture shared with Family Hive",
        ),
    ] {
        host.put_object(
            bucket,
            key,
            bytes::Bytes::from_static(content.as_bytes()),
            "text/plain".into(),
            Default::default(),
            None,
        )
        .await
        .unwrap();
    }

    let boot_phone = || {
        HiveOrganism::boot(
            &phone_dir,
            "joining-phone",
            "127.0.0.1:0",
            "az-phone",
            0,
            "integration-cluster-secret",
            SigV4Credentials::default(),
        )
        .unwrap()
    };
    let phone = boot_phone();
    let joined = phone
        .join_group_by_magnet(&android.magnet_uri)
        .await
        .unwrap();
    assert_eq!(joined.group.id, android.group.id);

    let gossip = host.build_gossip_message();
    assert!(!gossip.catalog.buckets.contains_key("family-hive"));
    assert!(!gossip.catalog.objects.contains_key("family-hive"));
    assert!(!gossip.catalog_digest.bucket_digests.contains_key("family-hive"));
    phone.merge_gossip(gossip).unwrap();
    assert!(phone.metadata.get_bucket("family-hive").is_err());

    host.put_object(
        "android-hive",
        "updated.txt",
        bytes::Bytes::from_static(b"fixture added after joining"),
        "text/plain".into(),
        Default::default(),
        None,
    )
    .await
    .unwrap();
    phone
        .join_group_by_magnet(&android.magnet_uri)
        .await
        .unwrap();

    // Seed legacy metadata on disk as a fixture to exercise boot-time purge + read-time checks after restart.
    let mut legacy_catalog = host.metadata.export_snapshot();
    legacy_catalog
        .buckets
        .retain(|name, _| name == "family-hive");
    legacy_catalog
        .objects
        .retain(|name, _| name == "family-hive");
    let raw_family_obj = legacy_catalog
        .objects
        .get("family-hive")
        .and_then(|m| m.get("family.txt"))
        .and_then(|v| v.first())
        .cloned()
        .unwrap();
    phone.metadata.merge_snapshot(legacy_catalog).unwrap();
    assert!(phone.metadata.get_bucket("family-hive").is_ok());

    // Wrong passphrase to an existing hive must be denied access and never leak files.
    let wrong_join = phone
        .join_group_by_passphrase("Family Hive", "totally-wrong-passphrase", Some(&endpoint))
        .await;
    assert!(wrong_join.is_err());

    // ViewerContext itself rejects objects outside authorized hives even if a raw ObjectMetadata exists.
    assert!(!phone.local_viewer().can_view_object(&raw_family_obj));

    // Even if a malicious peer crafts a raw GossipMessage carrying family-hive metadata, merge_gossip drops it!
    let mut forged_gossip = host.build_gossip_message();
    let mut forged_snap = host.metadata.export_snapshot();
    forged_snap.buckets.retain(|name, _| name == "family-hive");
    forged_snap.objects.retain(|name, _| name == "family-hive");
    forged_gossip.catalog = forged_snap;
    phone.merge_gossip(forged_gossip).unwrap();

    drop(phone);
    let phone = boot_phone();
    // Restarting automatically purged unauthorized cached legacy family-hive metadata!
    assert!(phone.metadata.get_bucket("family-hive").is_err());
    let phone_app = build_router_with_options(
        Arc::clone(&phone),
        "http://127.0.0.1".into(),
        Arc::new(WebUiAuth::open(&phone_dir)),
        false,
    );
    let listing = request(&phone_app, "GET", "/", "").await;
    assert_eq!(listing.status(), StatusCode::OK);
    let listing = to_bytes(listing.into_body(), 64 * 1024).await.unwrap();
    let listing = String::from_utf8(listing.to_vec()).unwrap();
    assert!(listing.contains("<Name>android-hive</Name>"));
    assert!(!listing.contains("family-hive"));
    assert_eq!(phone.list_groups().len(), 1);
    assert!(phone
        .search_all_for_viewer("family", &phone.local_viewer())
        .buckets
        .is_empty());

    let shared = request(&phone_app, "GET", "/android-hive/shared.txt", "").await;
    assert_eq!(shared.status(), StatusCode::OK);
    assert_eq!(
        to_bytes(shared.into_body(), 1024).await.unwrap(),
        b"fixture shared with Android Hive".as_slice()
    );
    let updated = request(&phone_app, "GET", "/android-hive/updated.txt", "").await;
    assert_eq!(updated.status(), StatusCode::OK);
    assert_eq!(
        to_bytes(updated.into_body(), 1024).await.unwrap(),
        b"fixture added after joining".as_slice()
    );
    let written = request(&phone_app, "PUT", "/android-hive/phone.txt", "phone fixture").await;
    assert_eq!(written.status(), StatusCode::OK);
    let deleted = request(&phone_app, "DELETE", "/android-hive/phone.txt", "").await;
    assert_eq!(deleted.status(), StatusCode::NO_CONTENT);

    for (method, path, content) in [
        ("HEAD", "/family-hive/family.txt", ""),
        ("GET", "/family-hive?list-type=2", ""),
        ("GET", "/family-hive/family.txt", ""),
        ("PUT", "/family-hive/extra.txt", "fixture"),
        ("DELETE", "/family-hive/family.txt", ""),
    ] {
        let status = request(&phone_app, method, path, content).await.status();
        assert!(
            matches!(status, StatusCode::FORBIDDEN | StatusCode::NOT_FOUND),
            "Unexpected status {status} for {method} {path}"
        );
    }
    assert!(phone
        .browse_bucket_for_viewer("family-hive", "", None, &phone.local_viewer())
        .is_err());

    // Revoked device's proof is rejected and it cannot sync or decrypt new-epoch files.
    let revoked_ov = host
        .revoke_group_device(&android.group.id, "joining-phone")
        .unwrap();
    assert!(revoked_ov.group.is_device_revoked("joining-phone"));
    assert!(host
        .authorize_group_member(&android.group.id, "joining-phone", &android.magnet_uri)
        .is_err());
    // Re-joining using the old invite fails against host once key is rotated & device revoked.
    assert!(phone.join_group_by_magnet(&android.magnet_uri).await.is_err());

    let post_revoke_meta = host
        .put_object(
            "android-hive",
            "post-revoke.txt",
            bytes::Bytes::from_static(b"after revocation secret"),
            "text/plain".into(),
            Default::default(),
            None,
        )
        .await
        .unwrap();
    // Revoked device cannot pull or decrypt new-epoch objects!
    let _ = phone.sync_group(&android.group.id).await;
    assert!(request(&phone_app, "GET", "/android-hive/post-revoke.txt", "")
        .await
        .status()
        .is_client_error());
    assert!(phone.sse_key_for_object(&post_revoke_meta).is_err());

    // Once revocation state is recorded locally and purged, even cached hive access & inspection fail.
    phone
        .groups
        .update(&android.group.id, |g| {
            g.revoked_devices.insert("joining-phone".into());
        })
        .unwrap();
    phone.purge_unauthorized_hive_metadata().unwrap();
    assert!(phone.inspect_group_torrent(&android.group.id).is_err());
    assert!(phone.get_bucket("android-hive").is_err());

    // Transitive peer discovery check: a third node Host C creates personal-hive with files; even if
    // Host A gossips with Phone, Phone cannot discover or read Host C's personal-hive filenames.
    let c_dir = std::env::temp_dir().join(format!("s3-fly-hives-hostc-{}", Uuid::new_v4()));
    let host_c = HiveOrganism::boot(
        &c_dir,
        "transitive-host-c",
        "127.0.0.1:0",
        "az-c",
        5,
        "different-secret",
        SigV4Credentials::default(),
    )
    .unwrap();
    host_c
        .create_group_with_passphrase("Personal Hive", Some("personal secret"), Some("personal-hive"))
        .unwrap();
    host_c
        .put_object(
            "personal-hive",
            "secret-diary.txt",
            bytes::Bytes::from_static(b"personal secret notes"),
            "text/plain".into(),
            Default::default(),
            None,
        )
        .await
        .unwrap();
    host.merge_gossip(host_c.build_gossip_message()).unwrap();
    phone.merge_gossip(host.build_gossip_message()).unwrap();
    assert!(phone.metadata.get_bucket("personal-hive").is_err());
    assert!(phone
        .search_all_for_viewer("secret-diary", &phone.local_viewer())
        .files
        .is_empty());

    // Identical bucket names across two separate hives remain isolated (collision rejected instead of merged).
    let collide_dir = std::env::temp_dir().join(format!("s3-fly-hives-collide-{}", Uuid::new_v4()));
    let collide_node = HiveOrganism::boot(
        &collide_dir,
        "collide-node",
        "127.0.0.1:0",
        "az-collide",
        0,
        "integration-cluster-secret",
        SigV4Credentials::default(),
    )
    .unwrap();
    let other_same_bucket = collide_node
        .create_group_with_passphrase("Work Hive", Some("work phrase"), Some("android-hive"))
        .unwrap();
    let mut bad_snap = collide_node.metadata.export_snapshot();
    bad_snap.buckets.get_mut("android-hive").unwrap().owner_group_id = Some(other_same_bucket.group.id.clone());
    assert!(host.metadata.merge_snapshot(bad_snap).is_ok());
    // Host's own android-hive still belongs exclusively to host's Android Hive group!
    assert_eq!(
        host.get_bucket("android-hive").unwrap().owner_group_id.as_deref(),
        Some(android.group.id.as_str())
    );
    drop(collide_node);
    let _ = std::fs::remove_dir_all(&collide_dir);
    drop(host_c);
    let _ = std::fs::remove_dir_all(&c_dir);

    drop(phone_app);
    drop(phone);
    server.abort();
    let _ = server.await;
    drop(host);
    let _ = std::fs::remove_dir_all(&host_dir);
    let _ = std::fs::remove_dir_all(&phone_dir);
}

#[tokio::test]
async fn web_ui_search_folder_browser_passcode_and_zero_knowledge_private_vault_sync() {
    let (mac_a, dir_a) = spawn_test_server(9, "macbook-alice").await;
    let (mac_b, dir_b) = spawn_test_server(0, "macbook-bob").await;
    let client = Client::new();

    // 1. The web UI is served at /ui with its own typeface (without legacy Retina canvas blowup!)
    let ui_resp = client.get(format!("{mac_a}/ui")).send().await.unwrap();
    assert_eq!(ui_resp.status(), 200);
    let html = ui_resp.text().await.unwrap();
    assert!(html.contains("<title>S3-Hive</title>"));
    assert!(html.contains("openSearch()"));
    assert!(html.contains("c.dataset.h"));
    assert!(!html.contains("getAttribute('height')"));
    for font in ["figtree-latin.woff2", "figtree-latin-ext.woff2"] {
        assert!(html.contains(&format!("/ui/{font}")));
        let resp = client.get(format!("{mac_a}/ui/{font}")).send().await.unwrap();
        assert_eq!(resp.headers()["content-type"], "font/woff2");
        assert!(resp.bytes().await.unwrap().starts_with(b"wOF2"));
    }

    // 2. Mac A creates a Passphrase Swarm Group + Common bucket + Zero-Knowledge Private Vault + Local Only
    let grp: serde_json::Value = client
        .post(format!("{mac_a}/_fly/groups"))
        .json(&serde_json::json!({
            "name": "Family Hive",
            "passphrase": "golden-honey-2026",
            "bucket": "family-common"
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let gid = grp["group"]["id"].as_str().unwrap().to_string();

    // Create a folder & upload into Common space
    assert_eq!(
        client
            .post(format!("{mac_a}/_fly/folders/family-common"))
            .json(&serde_json::json!({ "path": "photos/2026" }))
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    assert_eq!(
        client
            .put(format!("{mac_a}/family-common/photos/2026/maui.txt"))
            .body("Aloha shared family photo notes!")
            .send()
            .await
            .unwrap()
            .status(),
        200
    );

    // Create Alice's Zero-Knowledge Private Vault backed by the group for durability
    assert_eq!(
        client
            .post(format!("{mac_a}/_fly/buckets"))
            .json(&serde_json::json!({
                "name": "alice-vault",
                "visibility": "private_vault",
                "group_id": gid
            }))
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    assert_eq!(
        client
            .put(format!("{mac_a}/alice-vault/taxes/2026-return.txt"))
            .body("ALICE TOP SECRET TAX RETURN")
            .send()
            .await
            .unwrap()
            .status(),
        200
    );

    // Create Local-Only space (must NEVER replicate to Mac B!)
    assert_eq!(
        client
            .post(format!("{mac_a}/_fly/buckets"))
            .json(&serde_json::json!({
                "name": "alice-local-only",
                "visibility": "local_only"
            }))
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    assert_eq!(
        client
            .put(format!("{mac_a}/alice-local-only/scratch.txt"))
            .body("local only")
            .send()
            .await
            .unwrap()
            .status(),
        200
    );

    // 3. Mac B joins using ONLY Group Name + Passphrase + Mac A's address!
    let join_resp = client
        .post(format!("{mac_b}/_fly/groups/join-passphrase"))
        .json(&serde_json::json!({
            "name": "Family Hive",
            "passphrase": "golden-honey-2026",
            "peer_hint": mac_a
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(join_resp.status(), 200);

    // 4. Mac B can browse, search, preview, and download Common space files!
    let browse_common: serde_json::Value = client
        .get(format!("{mac_b}/_fly/browse/family-common?prefix=photos/2026"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(browse_common["files"][0]["name"], "maui.txt");

    let preview: serde_json::Value = client
        .get(format!("{mac_b}/_fly/preview/family-common/photos/2026/maui.txt"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(preview["kind"], "text");
    assert_eq!(preview["text_preview"], "Aloha shared family photo notes!");

    let search_common: serde_json::Value = client
        .get(format!("{mac_b}/_fly/search?q=maui"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(search_common["files"].as_array().unwrap().len(), 1);

    // 5. Zero-Knowledge Check on Mac B:
    //    - Mac B hosts Alice's encrypted RS shards for durability (`peer_vault_shards_hosted >= 10`)
    //    - YET `vault_locked == true`, `files == []`, and searching "taxes" returns 0 hits!
    let browse_vault_locked: serde_json::Value = client
        .get(format!("{mac_b}/_fly/browse/alice-vault"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(browse_vault_locked["vault_locked"], true);
    assert!(browse_vault_locked["peer_vault_shards_hosted"].as_u64().unwrap() >= 10);
    assert_eq!(browse_vault_locked["files"].as_array().unwrap().len(), 0);

    let search_secret: serde_json::Value = client
        .get(format!("{mac_b}/_fly/search?q=taxes"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(search_secret["files"].as_array().unwrap().len(), 0);

    // Local-Only bucket never synced to Mac B!
    assert_eq!(
        client
            .get(format!("{mac_b}/_fly/browse/alice-local-only"))
            .send()
            .await
            .unwrap()
            .status(),
        404
    );

    // 6. Now restore Alice's 8-word Personal Vault Recovery Phrase onto Mac B ->
    //    Mac B IMMEDIATELY unlocks Alice's Private Vault & decrypts the filename + file from local replicated shards!
    let alice_vault: serde_json::Value = client
        .get(format!("{mac_a}/_fly/vault"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let phrase = alice_vault["recovery_phrase"].as_str().unwrap();

    assert_eq!(
        client
            .post(format!("{mac_b}/_fly/vault/recover"))
            .json(&serde_json::json!({ "phrase": phrase }))
            .send()
            .await
            .unwrap()
            .status(),
        200
    );

    let browse_vault_unlocked: serde_json::Value = client
        .get(format!("{mac_b}/_fly/browse/alice-vault?prefix=taxes"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(browse_vault_unlocked["vault_locked"], false);
    assert_eq!(browse_vault_unlocked["files"][0]["name"], "2026-return.txt");
    let opaque_key = browse_vault_unlocked["files"][0]["key"].as_str().unwrap();

    let unlocked_prev: serde_json::Value = client
        .get(format!("{mac_b}/_fly/preview/alice-vault/{opaque_key}"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(unlocked_prev["text_preview"], "ALICE TOP SECRET TAX RETURN");

    // 7. Optional LAN Web UI Passcode lock test
    assert_eq!(
        client
            .post(format!("{mac_a}/_fly/ui/auth/passcode"))
            .json(&serde_json::json!({ "passcode": "hive-pin-77" }))
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    // Non-localhost LAN Host header without token gets 401
    let lan_unauth = client
        .get(format!("{mac_a}/_fly/search?q=maui"))
        .header("host", "192.168.1.42:9000")
        .send()
        .await
        .unwrap();
    assert_eq!(lan_unauth.status(), 401);

    // Logging in with passcode returns a valid session token -> 200 OK on LAN!
    let login: serde_json::Value = client
        .post(format!("{mac_a}/_fly/ui/auth/login"))
        .json(&serde_json::json!({ "passcode": "hive-pin-77" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let tok = login["token"].as_str().unwrap();
    let lan_auth = client
        .get(format!("{mac_a}/_fly/search?q=maui"))
        .header("host", "192.168.1.42:9000")
        .header("x-s3fly-token", tok)
        .send()
        .await
        .unwrap();
    assert_eq!(lan_auth.status(), 200);

    let _ = std::fs::remove_dir_all(&dir_a);
    let _ = std::fs::remove_dir_all(&dir_b);
}

#[tokio::test]
async fn per_file_lane_isolation_pollinator_guest_passes_pwa_and_youth_migration_api() {
    let (base, dir) = spawn_test_server(9, "bee-queen-mac").await;
    let client = Client::new();

    // 1. Installable Mobile PWA manifest served at /ui/manifest.json
    let man_resp = client
        .get(format!("{base}/ui/manifest.json"))
        .send()
        .await
        .unwrap();
    assert_eq!(man_resp.status(), 200);
    let manifest: serde_json::Value = man_resp.json().await.unwrap();
    assert_eq!(manifest["short_name"], "S3-Hive");
    assert_eq!(manifest["display"], "standalone");

    // 2. Create a single space & upload 3 files into Common, Private, and Local lanes
    assert_eq!(
        client
            .put(format!("{base}/family-space"))
            .send()
            .await
            .unwrap()
            .status(),
        200
    );

    for (key, scope, body) in [
        ("beach.txt", "common", "Shared family beach itinerary"),
        ("ssn-private.txt", "private_vault", "Strictly private uploader-only file"),
        ("mac-local.txt", "local_only", "Local Mac-only notes"),
    ] {
        let put = client
            .put(format!("{base}/family-space/{key}"))
            .header("x-s3fly-scope", scope)
            .body(body)
            .send()
            .await
            .unwrap();
        assert_eq!(put.status(), 200);
    }

    // 3. Verify strict per-lane separation: uploading to one lane NEVER shows in the other two!
    let b_common: serde_json::Value = client
        .get(format!("{base}/_fly/browse/family-space?scope=common"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(b_common["files"].as_array().unwrap().len(), 1);
    assert_eq!(b_common["files"][0]["name"], "beach.txt");
    assert_eq!(b_common["common_count"], 1);
    assert_eq!(b_common["private_count"], 1);
    assert_eq!(b_common["local_count"], 1);

    let b_priv: serde_json::Value = client
        .get(format!("{base}/_fly/browse/family-space?scope=private_vault"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(b_priv["files"].as_array().unwrap().len(), 1);
    assert_eq!(b_priv["files"][0]["name"], "ssn-private.txt");

    let b_local: serde_json::Value = client
        .get(format!("{base}/_fly/browse/family-space?scope=local_only"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(b_local["files"].as_array().unwrap().len(), 1);
    assert_eq!(b_local["files"][0]["name"], "mac-local.txt");

    // 4. Issue a Pollinator Guest Pass for friend "Alex"
    let pass: serde_json::Value = client
        .post(format!("{base}/_fly/pollinators"))
        .json(&serde_json::json!({
            "guest_name": "Alex",
            "can_upload_common": true,
            "expires_hours": 24
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let pass_id = pass["pass_id"].as_str().unwrap().to_string();
    assert!(pass_id.starts_with("pol-"));

    // Pollinator sees ONLY Common files (private_count == 0, local_count == 0!)
    let guest_common: serde_json::Value = client
        .get(format!("{base}/_fly/browse/family-space?scope=common"))
        .header("x-s3fly-pass", &pass_id)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(guest_common["files"].as_array().unwrap().len(), 1);
    assert_eq!(guest_common["files"][0]["name"], "beach.txt");
    assert_eq!(guest_common["private_count"], 0);
    assert_eq!(guest_common["local_count"], 0);

    // Pollinator CANNOT GET Private or Local files directly (403 Forbidden!)
    assert_eq!(
        client
            .get(format!("{base}/family-space/ssn-private.txt"))
            .header("x-s3fly-pass", &pass_id)
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    assert_eq!(
        client
            .get(format!("{base}/family-space/mac-local.txt"))
            .header("x-s3fly-pass", &pass_id)
            .send()
            .await
            .unwrap()
            .status(),
        403
    );

    // Pollinator CAN upload into Common (attributed as "Alex (Pollinator)"), CANNOT upload to Private or DELETE!
    assert_eq!(
        client
            .put(format!("{base}/family-space/alex-pic.txt"))
            .header("x-s3fly-pass", &pass_id)
            .header("x-s3fly-scope", "common")
            .body("Shared by Alex!")
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    assert_eq!(
        client
            .put(format!("{base}/family-space/nope.txt"))
            .header("x-s3fly-pass", &pass_id)
            .header("x-s3fly-scope", "private_vault")
            .body("nope")
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    assert_eq!(
        client
            .delete(format!("{base}/family-space/beach.txt"))
            .header("x-s3fly-pass", &pass_id)
            .send()
            .await
            .unwrap()
            .status(),
        403
    );

    // Revoking Pollinator Pass immediately blocks further access (403)
    assert_eq!(
        client
            .post(format!("{base}/_fly/pollinators/{pass_id}/revoke"))
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    assert_eq!(
        client
            .get(format!("{base}/_fly/viewer"))
            .header("x-s3fly-pass", &pass_id)
            .send()
            .await
            .unwrap()
            .status(),
        403
    );

    // 5. Device-Aware Add Device & Autonomous Youth Migration API
    let added: serde_json::Value = client
        .post(format!("{base}/_fly/nodes/add-device"))
        .json(&serde_json::json!({
            "device_class": "mac_desktop",
            "model_name": "Mac Studio M4 Ultra",
            "age_years": 0.1
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(added["device_profile"]["model_name"], "Mac Studio M4 Ultra");

    let mig: serde_json::Value = client
        .post(format!("{base}/_fly/nodes/migrate-youth"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(mig["aging_nodes_scanned"].as_u64().unwrap() >= 2);
    assert!(mig["shards_migrated"].as_u64().unwrap() >= 1);

    // Verify Private file still decrypts 100% intact for Owner after Youth Migration!
    let owner_priv = client
        .get(format!("{base}/family-space/ssn-private.txt"))
        .send()
        .await
        .unwrap();
    assert_eq!(owner_priv.status(), 200);
    assert_eq!(
        owner_priv.text().await.unwrap(),
        "Strictly private uploader-only file"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn sigv4_auth_s3_cloud_witness_and_folder_sync_api_e2e() {
    // 1. Spawn a strict SigV4-authenticated S3 server (simulating AWS S3 / Backblaze B2 / R2)
    let witness_dir = std::env::temp_dir().join(format!("s3-fly-witness-{}", Uuid::new_v4()));
    let witness_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let witness_addr = witness_listener.local_addr().unwrap();
    let witness_endpoint = format!("http://{witness_addr}");
    let witness_creds = SigV4Credentials {
        access_key: "witnesskey123".to_string(),
        secret_key: "supersecretwitnesskey456".to_string(),
        region: "us-east-1".to_string(),
    };
    let witness_hive = HiveOrganism::boot(
        &witness_dir,
        "b2-sim-endpoint",
        witness_addr.to_string(),
        "az-offsite",
        0,
        "witness-cluster-secret",
        witness_creds.clone(),
    )
    .unwrap();
    let witness_app = build_router_with_options(
        witness_hive,
        witness_endpoint.clone(),
        Arc::new(WebUiAuth::open(&witness_dir)),
        true, // REQUIRE genuine AWS SigV4 Authorization headers!
    );
    tokio::spawn(async move {
        axum::serve(witness_listener, witness_app).await.unwrap();
    });

    let client = Client::new();

    // Unsigned S3 request to require_s3_auth=true server MUST return 403 AccessDenied!
    let unsigned_resp = client
        .put(format!("{witness_endpoint}/strict-bucket"))
        .send()
        .await
        .unwrap();
    assert_eq!(unsigned_resp.status(), 403);

    // Signed S3 request with genuine AWS SigV4 Authorization header MUST succeed (200)!
    let host_hdr = witness_addr.to_string();
    let now = Utc::now();
    let mk_headers = sign_sigv4_headers("PUT", "/strict-bucket", "", &host_hdr, b"", &witness_creds, now);
    let mut req = client.put(format!("{witness_endpoint}/strict-bucket"));
    for (k, v) in &mk_headers {
        req = req.header(k.as_str(), v.as_str());
    }
    assert_eq!(req.send().await.unwrap().status(), 200);

    // Tampered payload hash with valid-looking header MUST be rejected (403)!
    let put_headers = sign_sigv4_headers(
        "PUT",
        "/strict-bucket/signed.txt",
        "",
        &host_hdr,
        b"authentic-body",
        &witness_creds,
        now,
    );
    let mut bad_req = client
        .put(format!("{witness_endpoint}/strict-bucket/signed.txt"))
        .body("tampered-body");
    for (k, v) in &put_headers {
        bad_req = bad_req.header(k.as_str(), v.as_str());
    }
    assert_eq!(bad_req.send().await.unwrap().status(), 403);

    // Authentic signed PUT + GET roundtrip
    let mut good_req = client
        .put(format!("{witness_endpoint}/strict-bucket/signed.txt"))
        .body("authentic-body");
    for (k, v) in &put_headers {
        good_req = good_req.header(k.as_str(), v.as_str());
    }
    assert_eq!(good_req.send().await.unwrap().status(), 200);

    let get_headers = sign_sigv4_headers(
        "GET",
        "/strict-bucket/signed.txt",
        "",
        &host_hdr,
        b"",
        &witness_creds,
        now,
    );
    let mut get_req = client.get(format!("{witness_endpoint}/strict-bucket/signed.txt"));
    for (k, v) in &get_headers {
        get_req = get_req.header(k.as_str(), v.as_str());
    }
    let got = get_req.send().await.unwrap();
    assert_eq!(got.status(), 200);
    assert_eq!(got.text().await.unwrap(), "authentic-body");

    // 2. Spawn main S3-Hive node and attach the SigV4-strict server as an Encrypted S3 Cloud Witness!
    let (base, dir) = spawn_test_server(3, "bee-home-01").await;
    let attach_resp = client
        .post(format!("{base}/_fly/witnesses"))
        .json(&serde_json::json!({
            "node_id": "offsite-b2-witness",
            "endpoint": witness_endpoint,
            "bucket": "hive-parity-shards",
            "region": "us-east-1",
            "zone": "offsite-b2",
            "access_key": witness_creds.access_key,
            "secret_key": witness_creds.secret_key,
            "prefix": "cluster-a"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(attach_resp.status(), 200);

    // Verify witnesses.json on disk is AES-256-GCM sealed (no plaintext secret!)
    let sealed_raw = std::fs::read_to_string(dir.join("witnesses.json")).unwrap();
    assert!(sealed_raw.starts_with("S3HIVE-SEALED-V2:"));
    assert!(!sealed_raw.contains("supersecretwitnesskey456"));

    // GET /_fly/witnesses redacts secret_key
    let witnesses: serde_json::Value = client
        .get(format!("{base}/_fly/witnesses"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(witnesses.as_array().unwrap().len(), 1);
    assert!(witnesses[0].get("secret_key").is_none());

    // Upload an object — encrypted RS shards are pushed to offsite-b2-witness over real SigV4!
    assert_eq!(client.put(format!("{base}/family-docs")).send().await.unwrap().status(), 200);
    let payload = "Offsite S3 Cloud Witness protected family archive!";
    assert_eq!(
        client
            .put(format!("{base}/family-docs/deed.txt"))
            .body(payload)
            .send()
            .await
            .unwrap()
            .status(),
        200
    );

    // Verify witness bucket actually received opaque `.shard` objects!
    let list_hdrs = sign_sigv4_headers(
        "GET",
        "/hive-parity-shards",
        "",
        &host_hdr,
        b"",
        &witness_creds,
        Utc::now(),
    );
    let mut list_req = client.get(format!("{witness_endpoint}/hive-parity-shards"));
    for (k, v) in &list_hdrs {
        list_req = list_req.header(k.as_str(), v.as_str());
    }
    let witness_xml = list_req.send().await.unwrap().text().await.unwrap();
    assert!(
        witness_xml.contains(".shard"),
        "Expected encrypted .shard objects inside S3 Cloud Witness bucket, got: {witness_xml}"
    );
    assert!(
        !witness_xml.contains("deed.txt"),
        "Cloud witness must NEVER see original filenames!"
    );

    // 3. Live OS Telemetry & Bidirectional Folder Sync via REST API
    let tel: serde_json::Value = client
        .post(format!("{base}/_fly/nodes/telemetry"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(tel["device_profile"]["disk_total_bytes"].as_u64().unwrap() > 0);

    let sync_dir = dir.join("local-sync-test");
    std::fs::create_dir_all(&sync_dir).unwrap();
    std::fs::write(sync_dir.join("notes.md"), "Synced via REST API").unwrap();
    let rule: serde_json::Value = client
        .post(format!("{base}/_fly/sync-folders"))
        .json(&serde_json::json!({
            "local_path": sync_dir.to_string_lossy(),
            "bucket": "family-docs",
            "scope": "common"
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let rule_id = rule["id"].as_str().unwrap();
    let rep: serde_json::Value = client
        .post(format!("{base}/_fly/sync-folders/{rule_id}/run"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(rep["uploaded"], 1);
    assert_eq!(rep["downloaded"], 1); // deed.txt downloaded to local folder!
    assert_eq!(
        std::fs::read_to_string(sync_dir.join("deed.txt")).unwrap(),
        payload
    );

    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&witness_dir);
}

#[tokio::test]
async fn v3_adaptive_optimizer_simulator_snapshots_shamir_por_and_lab_api_e2e() {
    let (base, dir) = spawn_test_server(9, "bee-v3-lab").await;
    let client = Client::new();

    // 1. Upload compressible + duplicated data to exercise compression-before-encrypt + FastCDC + SignedManifest
    assert_eq!(client.put(format!("{base}/v3-vault")).send().await.unwrap().status(), 200);
    let compressible_doc = "{\"app\":\"s3-hive-v3\",\"status\":\"healthy\",\"region\":\"home\"}\n".repeat(400);
    assert_eq!(
        client
            .put(format!("{base}/v3-vault/config-a.json"))
            .header("Content-Type", "application/json")
            .body(compressible_doc.clone())
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    assert_eq!(
        client
            .put(format!("{base}/v3-vault/config-b.json"))
            .header("Content-Type", "application/json")
            .body(compressible_doc.clone())
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    // Verify transparent decompression returns byte-exact plaintext!
    let read_back = client
        .get(format!("{base}/v3-vault/config-a.json"))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert_eq!(read_back, compressible_doc);

    // 2. Interactive Erasure Simulator (6 peers, k=3, 80% -> 98.3040% RS(3,3))
    let sim: serde_json::Value = client
        .post(format!("{base}/_fly/v3/simulate/erasure"))
        .json(&serde_json::json!({
            "total_peers": 6,
            "data_shards_k": 3,
            "peer_availability": 0.80
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(sim["profile_label"], "RS(3,3)");
    assert!((sim["read_availability_percent"].as_f64().unwrap() - 98.3040).abs() < 0.01);

    // 3. Constrained Cortex Optimizer Targets
    let dec: serde_json::Value = client
        .post(format!("{base}/_fly/v3/optimizer/targets"))
        .json(&serde_json::json!({
            "max_annual_loss_prob": 1e-6,
            "min_read_availability": 0.99,
            "max_p99_latency_ms": 40.0,
            "alpha_storage": 1.5,
            "beta_energy": 0.4,
            "gamma_network": 0.8,
            "prefer_lrc": true,
            "default_cloud_usd_per_tb": 6.0
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(dec["safety_invariants_enforced"], true);

    // 4. Immutable WORM Recovery Snapshot -> delete object -> restore cleanly!
    let snap: serde_json::Value = client
        .post(format!("{base}/_fly/v3/snapshots"))
        .json(&serde_json::json!({ "label": "Pre-Ransomware Point", "bucket": "v3-vault", "retention_days": 30 }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let snap_id = snap["snapshot_id"].as_str().unwrap().to_string();
    assert_eq!(snap["is_locked"], true);
    assert_eq!(snap["object_count"], 2);

    assert_eq!(
        client
            .delete(format!("{base}/v3-vault/config-a.json"))
            .send()
            .await
            .unwrap()
            .status(),
        204
    );
    assert_eq!(
        client
            .get(format!("{base}/v3-vault/config-a.json"))
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    let restore: serde_json::Value = client
        .post(format!("{base}/_fly/v3/snapshots/{snap_id}/restore"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(restore["restored_objects"], 2);
    let recovered = client
        .get(format!("{base}/v3-vault/config-a.json"))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert_eq!(recovered, compressible_doc);

    // 5. Dynamic Mobile Role Promotion + Shamir 2-of-3 Threshold Recovery + PoR Audit + Deterministic Lab
    let role_resp: serde_json::Value = client
        .post(format!("{base}/_fly/v3/nodes/bee-host-01/role"))
        .json(&serde_json::json!({ "role": "mobile", "is_charging": true, "app_active": true, "battery_percent": 92 }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(role_resp["device_profile"]["storage_role"], "mobile");
    assert_eq!(role_resp["device_profile"]["storage_eligible"], true);

    let shares: Vec<serde_json::Value> = client
        .post(format!("{base}/_fly/v3/vault/threshold-split"))
        .json(&serde_json::json!({ "threshold": 2, "total_shares": 3, "holder_labels": ["Mac", "NAS", "Safe"] }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(shares.len(), 3);
    let rec_vault: serde_json::Value = client
        .post(format!("{base}/_fly/v3/vault/threshold-recover"))
        .json(&serde_json::json!({ "shares": [shares[0], shares[2]] }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(rec_vault["owner_id"].as_str().unwrap().starts_with("vault-"));

    let por: serde_json::Value = client
        .post(format!("{base}/_fly/v3/por/audit"))
        .json(&serde_json::json!({ "max_shards": 16 }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(por["proofs_verified"].as_u64().unwrap() >= 1);
    assert_eq!(por["proofs_failed"], 0);

    let lab: serde_json::Value = client
        .post(format!("{base}/_fly/v3/lab/run"))
        .json(&serde_json::json!({ "seed": 42, "full_scale": false }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(lab["results"].as_array().unwrap().len(), 3);

    let v3_st: serde_json::Value = client
        .get(format!("{base}/_fly/v3/status"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(v3_st["protocol_version"], "s3-hive/3.0");
    assert!(v3_st["dedup_stats"]["effective_savings_percent"].as_f64().unwrap() > 10.0);

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn default_unversioned_bucket_overwrite_converges_across_live_http_peers() {
    let dir_a = std::env::temp_dir().join(format!("s3-fly-conv-a-{}", Uuid::new_v4()));
    let dir_b = std::env::temp_dir().join(format!("s3-fly-conv-b-{}", Uuid::new_v4()));

    let listener_a = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr_a = listener_a.local_addr().unwrap();
    let url_a = format!("http://{addr_a}");

    let listener_b = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr_b = listener_b.local_addr().unwrap();
    let url_b = format!("http://{addr_b}");

    let creds = SigV4Credentials {
        access_key: "conv-key".into(),
        secret_key: "conv-secret".into(),
        region: "us-east-1".into(),
    };
    let hive_a = HiveOrganism::boot(
        &dir_a,
        "peer-a",
        url_a.clone(),
        "az-1",
        0,
        "conv-cluster-secret",
        creds.clone(),
    )
    .unwrap();
    hive_a.set_advertise_addr(&url_a);
    let hive_b = HiveOrganism::boot(
        &dir_b,
        "peer-b",
        url_b.clone(),
        "az-2",
        0,
        "conv-cluster-secret",
        creds.clone(),
    )
    .unwrap();
    hive_b.set_advertise_addr(&url_b);

    // Pair peers symmetrically
    hive_a.join_remote_peer("peer-b", &url_b, "az-2");
    hive_b.join_remote_peer("peer-a", &url_a, "az-1");

    let app_a = build_router(Arc::clone(&hive_a), url_a.clone());
    let app_b = build_router(Arc::clone(&hive_b), url_b.clone());
    tokio::spawn(async move {
        axum::serve(listener_a, app_a).await.unwrap();
    });
    tokio::spawn(async move {
        axum::serve(listener_b, app_b).await.unwrap();
    });

    // Default bucket has VersioningState::Disabled (reuses S3 version_id = "null")
    hive_a.create_bucket("shared-docs").unwrap();

    // 1. First write on Peer A -> gossip -> Peer B reads & warms its L1 cache with v1
    let v1_meta = hive_a
        .put_object(
            "shared-docs",
            "status.txt",
            bytes::Bytes::from_static(b"revision-one-content"),
            "text/plain".into(),
            std::collections::BTreeMap::new(),
            None,
        )
        .await
        .unwrap();
    assert_eq!(v1_meta.version_id, "null");

    hive_a.gossip_tick().await;
    hive_b.gossip_tick().await;

    let (b_meta_1, b_bytes_1) = hive_b
        .get_object("shared-docs", "status.txt", None)
        .await
        .unwrap();
    assert_eq!(b_bytes_1, bytes::Bytes::from_static(b"revision-one-content"));
    assert_eq!(b_meta_1.revision_id, v1_meta.revision_id);

    // 2. Second write (OVERWRITE same key!) on Peer A -> still version_id == "null", new revision_id!
    let v2_meta = hive_a
        .put_object(
            "shared-docs",
            "status.txt",
            bytes::Bytes::from_static(b"revision-two-updated-payload"),
            "text/plain".into(),
            std::collections::BTreeMap::new(),
            None,
        )
        .await
        .unwrap();
    assert_eq!(v2_meta.version_id, "null");
    assert_ne!(v2_meta.revision_id, v1_meta.revision_id);

    // 3. Gossip once -> Peer B MUST converge to v2 metadata AND serve v2 bytes immediately
    // even WITHOUT manually clearing Peer B's L1 cache!
    hive_a.gossip_tick().await;
    hive_b.gossip_tick().await;

    let (b_meta_2, b_bytes_2) = hive_b
        .get_object("shared-docs", "status.txt", None)
        .await
        .unwrap();
    assert_eq!(b_meta_2.version_id, "null");
    assert_eq!(b_meta_2.revision_id, v2_meta.revision_id);
    assert_eq!(
        b_bytes_2,
        bytes::Bytes::from_static(b"revision-two-updated-payload")
    );

    let _ = std::fs::remove_dir_all(&dir_a);
    let _ = std::fs::remove_dir_all(&dir_b);
}

#[tokio::test]
async fn server_defaults_require_s3_auth_and_explicit_credentials_for_network_binds() {
    // 1. Verify bind classification & startup security policy
    assert!(is_loopback_bind("127.0.0.1:9000"));
    assert!(is_loopback_bind("[::1]:9000"));
    assert!(is_loopback_bind("localhost:9000"));
    assert!(!is_loopback_bind("0.0.0.0:9000"));
    assert!(!is_loopback_bind("[::]:9000"));
    assert!(!is_loopback_bind("192.168.1.25:9000"));

    // Localhost defaults to require_s3_auth = true
    let local_cfg = resolve_server_security_config("127.0.0.1:9000", None, None, None, None)
        .expect("loopback default should succeed");
    assert!(local_cfg.is_loopback);
    assert!(local_cfg.require_s3_auth);

    // Network-facing binds MUST reject missing credentials, built-in dev credentials, or disabled auth
    assert!(resolve_server_security_config("0.0.0.0:9000", None, None, None, None).is_err());
    assert!(resolve_server_security_config(
        "0.0.0.0:9000",
        Some(DEFAULT_DEV_ACCESS_KEY.into()),
        Some(DEFAULT_DEV_SECRET_KEY.into()),
        Some("custom-cluster-secret".into()),
        None,
    )
    .is_err());
    assert!(resolve_server_security_config(
        "0.0.0.0:9000",
        Some("prod-access-key".into()),
        Some("prod-secret-key".into()),
        Some(DEFAULT_DEV_CLUSTER_SECRET.into()),
        None,
    )
    .is_err());
    assert!(resolve_server_security_config(
        "0.0.0.0:9000",
        Some("prod-access-key".into()),
        Some("prod-secret-key".into()),
        Some("prod-cluster-secret".into()),
        Some(false),
    )
    .is_err());

    // Network-facing bind WITH explicit non-default credentials + S3 auth enabled succeeds
    let net_cfg = resolve_server_security_config(
        "0.0.0.0:9000",
        Some("prod-access-key".into()),
        Some("prod-secret-key".into()),
        Some("prod-cluster-secret".into()),
        None,
    )
    .expect("explicit non-default credentials should allow network bind");
    assert!(!net_cfg.is_loopback);
    assert!(net_cfg.require_s3_auth);

    // 2. Verify `build_router` enforces AWS SigV4 by default and blocks bogus pass / spoofed Host!
    let dir = std::env::temp_dir().join(format!("s3-fly-sec-def-{}", Uuid::new_v4()));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let endpoint = format!("http://{addr}");
    let creds = SigV4Credentials {
        access_key: "explicit-key-01".into(),
        secret_key: "explicit-secret-01".into(),
        region: "us-east-1".into(),
    };
    let hive = HiveOrganism::boot(
        &dir,
        "bee-sec-01",
        addr.to_string(),
        "az-alpha",
        0,
        "explicit-cluster-secret",
        creds.clone(),
    )
    .unwrap();
    let web_auth = Arc::new(WebUiAuth::open(&dir));
    web_auth.set_passcode(Some("lan-pass-1234"));
    let app = s3_fly_server::build_router_with_auth(hive, endpoint.clone(), web_auth);
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    let client = Client::new();
    // Unsigned S3 PUT -> 403 AccessDenied
    assert_eq!(
        client
            .put(format!("{endpoint}/secure-bkt"))
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    // Fake ?pass=invalid MUST NOT bypass S3 auth -> 403 AccessDenied
    assert_eq!(
        client
            .put(format!("{endpoint}/secure-bkt?pass=pol-forged"))
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    // Spoofed Host: 127.0.0.1 without session token MUST NOT bypass S3 auth -> 403 AccessDenied
    assert_eq!(
        client
            .put(format!("{endpoint}/secure-bkt"))
            .header("host", "127.0.0.1:9000")
            .send()
            .await
            .unwrap()
            .status(),
        403
    );

    // Genuine AWS SigV4 signed request -> 200 OK
    let host_hdr = addr.to_string();
    let sig_hdrs = sign_sigv4_headers("PUT", "/secure-bkt", "", &host_hdr, b"", &creds, Utc::now());
    let mut req = client.put(format!("{endpoint}/secure-bkt"));
    for (k, v) in &sig_hdrs {
        req = req.header(k.as_str(), v.as_str());
    }
    assert_eq!(req.send().await.unwrap().status(), 200);

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn aws_chunked_streaming_sigv4_put_stores_decoded_payload_for_restic_and_sdk_v2() {
    fn sha256_bytes(data: &[u8]) -> [u8; 32] {
        let hex_str = s3_fly_core::crypto::sha256_hex(data);
        let mut out = [0u8; 32];
        for (i, slot) in out.iter_mut().enumerate() {
            *slot = u8::from_str_radix(&hex_str[i * 2..i * 2 + 2], 16).unwrap();
        }
        out
    }

    fn hmac_sha256(key: &[u8], msg: &[u8]) -> [u8; 32] {
        let key_block = if key.len() > 64 {
            sha256_bytes(key).to_vec()
        } else {
            key.to_vec()
        };
        let mut ipad = [0x36u8; 64];
        let mut opad = [0x5cu8; 64];
        for (i, &b) in key_block.iter().enumerate() {
            ipad[i] ^= b;
            opad[i] ^= b;
        }
        let mut inner = ipad.to_vec();
        inner.extend_from_slice(msg);
        let inner_hash = sha256_bytes(&inner);

        let mut outer = opad.to_vec();
        outer.extend_from_slice(&inner_hash);
        sha256_bytes(&outer)
    }

    let dir = std::env::temp_dir().join(format!("s3-fly-chunked-{}", Uuid::new_v4()));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let endpoint = format!("http://{addr}");
    let creds = SigV4Credentials {
        access_key: "restic-access-key".to_string(),
        secret_key: "restic-secret-key".to_string(),
        region: "us-east-1".to_string(),
    };
    let hive = HiveOrganism::boot(
        &dir,
        "bee-chunked-01",
        addr.to_string(),
        "az-alpha",
        3,
        "chunked-cluster-secret",
        creds.clone(),
    )
    .unwrap();
    let web_auth = Arc::new(WebUiAuth::open(&dir));
    let app = s3_fly_server::build_router_with_auth(hive, endpoint.clone(), web_auth);
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    let client = Client::new();
    let host_hdr = addr.to_string();

    // 1. Create bucket using normal SigV4 signing
    let mb_hdrs = sign_sigv4_headers("PUT", "/restic-bkt", "", &host_hdr, b"", &creds, Utc::now());
    let mut mb_req = client.put(format!("{endpoint}/restic-bkt"));
    for (k, v) in &mb_hdrs {
        mb_req = mb_req.header(k.as_str(), v.as_str());
    }
    assert_eq!(mb_req.send().await.unwrap().status(), 200);

    // 2. PUT JSON key object framed as STREAMING-AWS4-HMAC-SHA256-PAYLOAD (matching restic/minio-go)
    let json_payload = br#"{"created":"2026-12-07T00:00:00Z","username":"runner","hostname":"ci","data":"restic-key-material"}"#;
    let chunked_body = format!(
        "{:x};chunk-signature={}\r\n{}\r\n0;chunk-signature={}\r\n\r\n",
        json_payload.len(),
        "a".repeat(64),
        std::str::from_utf8(json_payload).unwrap(),
        "b".repeat(64)
    );

    let now = Utc::now();
    let amz_date = now.format("%Y%m%dT%H%M%SZ").to_string();
    let date_stamp = now.format("%Y%m%d").to_string();
    let payload_hash = "STREAMING-AWS4-HMAC-SHA256-PAYLOAD";
    let uri_path = "/restic-bkt/keys/test-key";
    let signed_headers = "host;x-amz-content-sha256;x-amz-date";
    let canonical_headers = format!(
        "host:{host_hdr}\nx-amz-content-sha256:{payload_hash}\nx-amz-date:{amz_date}\n"
    );
    let canonical_request = format!(
        "PUT\n{uri_path}\n\n{canonical_headers}\n{signed_headers}\n{payload_hash}"
    );
    let scope = format!("{date_stamp}/{}/s3/aws4_request", creds.region);
    let string_to_sign = format!(
        "AWS4-HMAC-SHA256\n{amz_date}\n{scope}\n{}",
        s3_fly_core::crypto::sha256_hex(canonical_request.as_bytes())
    );
    let signing_key =
        s3_fly_core::crypto::derive_sigv4_signing_key(&creds.secret_key, &date_stamp, &creds.region);
    let sig_bytes = hmac_sha256(&signing_key, string_to_sign.as_bytes());
    let signature: String = sig_bytes.iter().map(|b| format!("{b:02x}")).collect();
    let authorization = format!(
        "AWS4-HMAC-SHA256 Credential={}/{scope}, SignedHeaders={signed_headers}, Signature={signature}",
        creds.access_key
    );

    let put_resp = client
        .put(format!("{endpoint}{uri_path}"))
        .header("host", &host_hdr)
        .header("x-amz-date", &amz_date)
        .header("x-amz-content-sha256", payload_hash)
        .header("x-amz-decoded-content-length", json_payload.len().to_string())
        .header("content-encoding", "aws-chunked")
        .header("authorization", &authorization)
        .body(chunked_body)
        .send()
        .await
        .unwrap();
    assert_eq!(put_resp.status(), 200);

    // 3. GET back and assert raw JSON (NOT chunk-framed) and matching decoded Content-Length
    let get_hdrs = sign_sigv4_headers("GET", uri_path, "", &host_hdr, b"", &creds, Utc::now());
    let mut get_req = client.get(format!("{endpoint}{uri_path}"));
    for (k, v) in &get_hdrs {
        get_req = get_req.header(k.as_str(), v.as_str());
    }
    let get_resp = get_req.send().await.unwrap();
    assert_eq!(get_resp.status(), 200);
    assert_eq!(
        get_resp
            .headers()
            .get("content-length")
            .unwrap()
            .to_str()
            .unwrap(),
        json_payload.len().to_string()
    );
    let downloaded = get_resp.bytes().await.unwrap();
    assert_eq!(downloaded.as_ref(), json_payload);

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn s3_conditional_headers_ranges_multipart_and_presign_edge_cases() {
    use chrono::Duration;
    use s3_fly_core::crypto::generate_presigned_url;

    // 1. Open-auth loopback server for conditional GET/HEAD/PUT, byte-range, and multipart edge cases
    let (base, dir) = spawn_test_server(9, "bee-compat-01").await;
    let client = Client::new();

    assert_eq!(
        client
            .put(format!("{base}/compat"))
            .send()
            .await
            .unwrap()
            .status(),
        200
    );

    let payload = "0123456789abcdefghijklmnopqrstuvwxyz"; // 36 bytes
    let put_r = client
        .put(format!("{base}/compat/sample.txt"))
        .header("content-type", "text/plain")
        .body(payload)
        .send()
        .await
        .unwrap();
    assert_eq!(put_r.status(), 200);
    let etag = put_r
        .headers()
        .get("etag")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    let bare_etag = etag.trim_matches('"').to_string();

    // HEAD returns ETag & Last-Modified
    let head_r = client
        .head(format!("{base}/compat/sample.txt"))
        .send()
        .await
        .unwrap();
    assert_eq!(head_r.status(), 200);
    let last_mod = head_r
        .headers()
        .get("last-modified")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    let past_http_date = (Utc::now() - Duration::hours(2))
        .format("%a, %d %b %Y %H:%M:%S GMT")
        .to_string();
    let future_http_date = (Utc::now() + Duration::hours(2))
        .format("%a, %d %b %Y %H:%M:%S GMT")
        .to_string();

    // --- Conditional GET & HEAD ---
    // If-None-Match exact, weak, comma-list, and wildcard -> 304 Not Modified (empty body + ETag)
    for inm in [
        etag.as_str(),
        &format!("W/\"{bare_etag}\""),
        &format!("\"other\", {etag}"),
        "*",
    ] {
        let r = client
            .get(format!("{base}/compat/sample.txt"))
            .header("if-none-match", inm)
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 304, "GET If-None-Match={inm}");
        assert_eq!(r.headers().get("etag").unwrap().to_str().unwrap(), etag);
        assert!(r.bytes().await.unwrap().is_empty());

        let hr = client
            .head(format!("{base}/compat/sample.txt"))
            .header("if-none-match", inm)
            .send()
            .await
            .unwrap();
        assert_eq!(hr.status(), 304, "HEAD If-None-Match={inm}");
    }

    // If-None-Match non-matching -> 200 OK (and overrides If-Modified-Since per RFC 9110)
    let r = client
        .get(format!("{base}/compat/sample.txt"))
        .header("if-none-match", "\"stale-etag\"")
        .header("if-modified-since", &future_http_date)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(r.text().await.unwrap(), payload);

    // If-Modified-Since (without If-None-Match): >= Last-Modified -> 304, older -> 200
    let r = client
        .get(format!("{base}/compat/sample.txt"))
        .header("if-modified-since", &last_mod)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 304);
    let r = client
        .get(format!("{base}/compat/sample.txt"))
        .header("if-modified-since", &past_http_date)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);

    // If-Match: matching strong ETag / list / * -> 200; mismatch or weak ETag -> 412
    for im in [etag.as_str(), &format!("\"nope\", {etag}"), "*"] {
        let r = client
            .get(format!("{base}/compat/sample.txt"))
            .header("if-match", im)
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 200, "GET If-Match={im}");
    }
    for bad_im in ["\"wrong-etag\"", &format!("W/\"{bare_etag}\"")] {
        let r = client
            .get(format!("{base}/compat/sample.txt"))
            .header("if-match", bad_im)
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 412, "GET bad If-Match={bad_im}");
        let body = r.text().await.unwrap();
        assert!(body.contains("<Code>PreconditionFailed</Code>"));

        let hr = client
            .head(format!("{base}/compat/sample.txt"))
            .header("if-match", bad_im)
            .send()
            .await
            .unwrap();
        assert_eq!(hr.status(), 412, "HEAD bad If-Match={bad_im}");
    }

    // If-Unmodified-Since: older date -> 412; future date -> 200; ignored when If-Match succeeds
    let r = client
        .get(format!("{base}/compat/sample.txt"))
        .header("if-unmodified-since", &past_http_date)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 412);
    let r = client
        .get(format!("{base}/compat/sample.txt"))
        .header("if-unmodified-since", &future_http_date)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    let r = client
        .get(format!("{base}/compat/sample.txt"))
        .header("if-match", &etag)
        .header("if-unmodified-since", &past_http_date)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);

    // --- Conditional PUT (AWS S3 Conditional Writes) ---
    // If-None-Match: * succeeds for a brand-new key, then rejects overwriting it with 412
    let first_put = client
        .put(format!("{base}/compat/lock.json"))
        .header("if-none-match", "*")
        .body("{\"v\":1}")
        .send()
        .await
        .unwrap();
    assert_eq!(first_put.status(), 200);
    let lock_etag = first_put
        .headers()
        .get("etag")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();

    let dup_put = client
        .put(format!("{base}/compat/lock.json"))
        .header("if-none-match", "*")
        .body("{\"v\":2}")
        .send()
        .await
        .unwrap();
    assert_eq!(dup_put.status(), 412);
    assert!(dup_put
        .text()
        .await
        .unwrap()
        .contains("<Code>PreconditionFailed</Code>"));

    // If-Match on PUT: missing key -> 404, stale ETag -> 412, current ETag -> 200
    let missing_cas = client
        .put(format!("{base}/compat/does-not-exist.json"))
        .header("if-match", &lock_etag)
        .body("x")
        .send()
        .await
        .unwrap();
    assert_eq!(missing_cas.status(), 404);

    let stale_cas = client
        .put(format!("{base}/compat/lock.json"))
        .header("if-match", "\"stale-etag\"")
        .body("{\"v\":2}")
        .send()
        .await
        .unwrap();
    assert_eq!(stale_cas.status(), 412);

    let ok_cas = client
        .put(format!("{base}/compat/lock.json"))
        .header("if-match", &lock_etag)
        .body("{\"v\":2}")
        .send()
        .await
        .unwrap();
    assert_eq!(ok_cas.status(), 200);
    assert_eq!(
        client
            .get(format!("{base}/compat/lock.json"))
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap(),
        "{\"v\":2}"
    );

    // --- Byte-Range Edge Cases + If-Range + 416 Content-Range ---
    // Open-ended range
    let r = client
        .get(format!("{base}/compat/sample.txt"))
        .header("range", "bytes=30-")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 206);
    assert_eq!(
        r.headers().get("content-range").unwrap().to_str().unwrap(),
        "bytes 30-35/36"
    );
    assert_eq!(r.text().await.unwrap(), "uvwxyz");

    // Suffix range & oversized suffix range
    let r = client
        .get(format!("{base}/compat/sample.txt"))
        .header("range", "bytes=-4")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 206);
    assert_eq!(r.text().await.unwrap(), "wxyz");

    let r = client
        .get(format!("{base}/compat/sample.txt"))
        .header("range", "bytes=-9999")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 206);
    assert_eq!(
        r.headers().get("content-range").unwrap().to_str().unwrap(),
        "bytes 0-35/36"
    );
    assert_eq!(r.text().await.unwrap(), payload);

    // Clamped end beyond EOF
    let r = client
        .get(format!("{base}/compat/sample.txt"))
        .header("range", "bytes=32-9999")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 206);
    assert_eq!(r.text().await.unwrap(), "wxyz");

    // Unsatisfiable ranges -> 416 with RFC 9110 `Content-Range: bytes */36`
    for bad_range in ["bytes=999-1000", "bytes=10-5", "bytes=-0"] {
        let r = client
            .get(format!("{base}/compat/sample.txt"))
            .header("range", bad_range)
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 416, "range={bad_range}");
        assert_eq!(
            r.headers().get("content-range").unwrap().to_str().unwrap(),
            "bytes */36"
        );
    }

    // Range on 0-byte empty object -> 416 with `Content-Range: bytes */0`
    assert_eq!(
        client
            .put(format!("{base}/compat/empty.bin"))
            .body("")
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    let r = client
        .get(format!("{base}/compat/empty.bin"))
        .header("range", "bytes=0-0")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 416);
    assert_eq!(
        r.headers().get("content-range").unwrap().to_str().unwrap(),
        "bytes */0"
    );

    // Range + Conditional headers & If-Range
    let r = client
        .get(format!("{base}/compat/sample.txt"))
        .header("range", "bytes=0-3")
        .header("if-none-match", &etag)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 304);

    let r = client
        .get(format!("{base}/compat/sample.txt"))
        .header("range", "bytes=0-3")
        .header("if-range", &etag)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 206);
    assert_eq!(r.text().await.unwrap(), "0123");

    let r = client
        .get(format!("{base}/compat/sample.txt"))
        .header("range", "bytes=0-3")
        .header("if-range", "\"stale-etag\"")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(r.text().await.unwrap(), payload);

    // --- Multipart ListParts & AbortMultipartUpload ---
    let init_xml = client
        .post(format!("{base}/compat/aborted.bin?uploads"))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    let uid = init_xml
        .split("<UploadId>")
        .nth(1)
        .unwrap()
        .split("</UploadId>")
        .next()
        .unwrap()
        .to_string();

    let p1 = client
        .put(format!("{base}/compat/aborted.bin?partNumber=1&uploadId={uid}"))
        .body("chunk-alpha")
        .send()
        .await
        .unwrap();
    assert_eq!(p1.status(), 200);
    let p2 = client
        .put(format!("{base}/compat/aborted.bin?partNumber=2&uploadId={uid}"))
        .body("chunk-beta!")
        .send()
        .await
        .unwrap();
    assert_eq!(p2.status(), 200);

    let list_parts_resp = client
        .get(format!("{base}/compat/aborted.bin?uploadId={uid}"))
        .send()
        .await
        .unwrap();
    assert_eq!(list_parts_resp.status(), 200);
    let list_parts_xml = list_parts_resp.text().await.unwrap();
    assert!(list_parts_xml.contains("<ListPartsResult"));
    assert!(list_parts_xml.contains("<PartNumber>1</PartNumber>"));
    assert!(list_parts_xml.contains("<PartNumber>2</PartNumber>"));

    let abort_resp = client
        .delete(format!("{base}/compat/aborted.bin?uploadId={uid}"))
        .send()
        .await
        .unwrap();
    assert_eq!(abort_resp.status(), 204);

    // After abort, ListParts and UploadPart must return 404 NoSuchUpload
    let after_abort_list = client
        .get(format!("{base}/compat/aborted.bin?uploadId={uid}"))
        .send()
        .await
        .unwrap();
    assert_eq!(after_abort_list.status(), 404);
    assert!(after_abort_list
        .text()
        .await
        .unwrap()
        .contains("<Code>NoSuchUpload</Code>"));

    let after_abort_part = client
        .put(format!("{base}/compat/aborted.bin?partNumber=3&uploadId={uid}"))
        .body("late")
        .send()
        .await
        .unwrap();
    assert_eq!(after_abort_part.status(), 404);

    // --- Presigned URL Edge Cases (Strict Auth Server) ---
    let dir_auth = std::env::temp_dir().join(format!("s3-fly-presign-edge-{}", Uuid::new_v4()));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let endpoint = format!("http://{addr}");
    let creds = SigV4Credentials {
        access_key: "PRESIGNEDGEKEY".into(),
        secret_key: "PRESIGNEDGESECRET999".into(),
        region: "us-east-1".into(),
    };
    let hive_auth = HiveOrganism::boot(
        &dir_auth,
        "bee-presign-edge",
        addr.to_string(),
        "az-alpha",
        9,
        "presign-edge-secret",
        creds.clone(),
    )
    .unwrap();
    hive_auth.create_bucket("shared").unwrap();
    hive_auth
        .put_object(
            "shared",
            "doc.txt",
            axum::body::Bytes::from_static(b"presigned-ok"),
            "text/plain".into(),
            std::collections::BTreeMap::new(),
            None,
        )
        .await
        .unwrap();
    let app_auth = build_router(hive_auth, endpoint.clone());
    tokio::spawn(async move {
        axum::serve(listener, app_auth).await.unwrap();
    });

    let now = Utc::now();
    // Valid GET presigned URL works
    let valid_get_url =
        generate_presigned_url(&endpoint, "GET", "shared", "doc.txt", &creds, 120, now);
    let ok_r = client.get(&valid_get_url).send().await.unwrap();
    assert_eq!(ok_r.status(), 200);
    assert_eq!(ok_r.text().await.unwrap(), "presigned-ok");

    // Method mismatch: using a GET-signed URL with PUT -> 403 SignatureDoesNotMatch
    let wrong_method = client
        .put(&valid_get_url)
        .body("overwrite")
        .send()
        .await
        .unwrap();
    assert_eq!(wrong_method.status(), 403);
    assert!(wrong_method
        .text()
        .await
        .unwrap()
        .contains("<Code>SignatureDoesNotMatch</Code>"));

    // Expired presigned URL -> 403 AccessDenied
    let expired_url = generate_presigned_url(
        &endpoint,
        "GET",
        "shared",
        "doc.txt",
        &creds,
        60,
        now - Duration::seconds(120),
    );
    let exp_r = client.get(&expired_url).send().await.unwrap();
    assert_eq!(exp_r.status(), 403);
    assert!(exp_r
        .text()
        .await
        .unwrap()
        .contains("<Code>AccessDenied</Code>"));

    // Out-of-range X-Amz-Expires (0 or > 7 days) -> 400 InvalidArgument
    let zero_exp_url =
        generate_presigned_url(&endpoint, "GET", "shared", "doc.txt", &creds, 0, now);
    assert_eq!(client.get(&zero_exp_url).send().await.unwrap().status(), 400);

    let huge_exp_url =
        generate_presigned_url(&endpoint, "GET", "shared", "doc.txt", &creds, 700_000, now);
    assert_eq!(client.get(&huge_exp_url).send().await.unwrap().status(), 400);

    // Wrong access key -> 403 AccessDenied
    let wrong_creds = SigV4Credentials {
        access_key: "WRONGKEY".into(),
        secret_key: creds.secret_key.clone(),
        region: creds.region.clone(),
    };
    let wrong_key_url =
        generate_presigned_url(&endpoint, "GET", "shared", "doc.txt", &wrong_creds, 120, now);
    let wk_r = client.get(&wrong_key_url).send().await.unwrap();
    assert_eq!(wk_r.status(), 403);
    assert!(wk_r
        .text()
        .await
        .unwrap()
        .contains("<Code>AccessDenied</Code>"));

    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&dir_auth);
}

/// Every `/_fly/*` route that changes the node or reads owner data. Add new control routes here.
const OWNER_ONLY_ROUTES: &[(&str, &str, &str)] = &[
    ("GET", "/_fly/vault", ""),
    ("GET", "/_fly/groups", ""),
    ("GET", "/_fly/witnesses", ""),
    ("GET", "/_fly/sync-folders", ""),
    ("GET", "/_fly/cortex", ""),
    ("GET", "/_fly/immune", ""),
    ("GET", "/_fly/v3/status", ""),
    ("GET", "/_fly/v3/snapshots", ""),
    ("POST", "/_fly/nodes/join", r#"{"id":"x"}"#),
    ("POST", "/_fly/nodes/add-device", r#"{"device_class":"phone","model_name":"x","age_years":1}"#),
    ("POST", "/_fly/nodes/migrate-youth", "{}"),
    ("POST", "/_fly/nodes/quota", r#"{"quota_bytes":1}"#),
    ("POST", "/_fly/nodes/telemetry", "{}"),
    ("POST", "/_fly/nodes/bee-host-01/smart-wear", r#"{"wear_percent":99}"#),
    ("POST", "/_fly/nodes/bee-host-01/kill", "{}"),
    ("POST", "/_fly/nodes/bee-host-01/revive", "{}"),
    ("POST", "/_fly/witnesses", "{}"),
    ("POST", "/_fly/witnesses/x/remove", "{}"),
    ("POST", "/_fly/sync-folders", r#"{"local_path":"/tmp/x","bucket":"b","scope":"common"}"#),
    ("POST", "/_fly/sync-folders/x/run", "{}"),
    ("POST", "/_fly/sync-folders/x/toggle", r#"{"enabled":false}"#),
    ("POST", "/_fly/sync-folders/x/remove", "{}"),
    ("POST", "/_fly/chaos/corrupt", "{}"),
    ("POST", "/_fly/heal", "{}"),
    ("POST", "/_fly/gc", "{}"),
    ("POST", "/_fly/stripe-size", "{}"),
    ("POST", "/_fly/gossip", "{}"),
    ("POST", "/_fly/cache/clear", "{}"),
    ("POST", "/_fly/cortex/evolve", "{}"),
    ("POST", "/_fly/v3/optimizer/targets", "{}"),
    ("POST", "/_fly/v3/snapshots", "{}"),
    ("POST", "/_fly/v3/snapshots/x/restore", "{}"),
    ("POST", "/_fly/v3/nodes/bee-host-01/role", r#"{"role":"anchor"}"#),
    ("POST", "/_fly/v3/vault/threshold-split", r#"{"threshold":2,"total_shares":3}"#),
    ("POST", "/_fly/v3/vault/threshold-recover", r#"{"shares":[]}"#),
    ("POST", "/_fly/v3/por/audit", "{}"),
    ("POST", "/_fly/v3/lab/run", "{}"),
];

#[tokio::test]
async fn control_api_rejects_other_sites_remote_host_spoofing_and_guest_passes() {
    use axum::{body::Body, extract::ConnectInfo, http::Request, Router};
    use std::net::SocketAddr;
    use tower::ServiceExt;

    async fn status(
        app: &Router,
        (method, path, body): (&str, &str, &'static str),
        peer: &str,
        extra: &[(&str, &str)],
    ) -> (u16, bool) {
        let mut req = Request::builder()
            .method(method)
            .uri(path)
            .header("host", "127.0.0.1:9000")
            .header("content-type", "application/json");
        for (k, v) in extra {
            req = req.header(*k, *v);
        }
        let mut req = req.body(Body::from(body)).unwrap();
        req.extensions_mut()
            .insert(ConnectInfo(peer.parse::<SocketAddr>().unwrap()));
        let resp = app.clone().oneshot(req).await.unwrap();
        let has_cors = resp.headers().contains_key("access-control-allow-origin");
        (resp.status().as_u16(), has_cors)
    }

    let dir = std::env::temp_dir().join(format!("s3-fly-ctl-{}", Uuid::new_v4()));
    let hive = HiveOrganism::boot(
        &dir,
        "bee-ctl",
        "0.0.0.0:9000".to_string(),
        "az-alpha",
        2,
        "control-secret",
        SigV4Credentials::default(),
    )
    .unwrap();
    let web_auth = Arc::new(WebUiAuth::open(&dir));
    web_auth.set_passcode(Some("lan-pass-1234"));
    let app = build_router_with_options(Arc::clone(&hive), "http://x".into(), web_auth, true);

    const LOCAL: &str = "127.0.0.1:50000";
    const LAN: &str = "192.168.1.50:50000";
    for route in OWNER_ONLY_ROUTES.iter().copied() {
        assert_eq!(
            status(&app, route, LOCAL, &[("origin", "https://other-site.example")]).await,
            (401, false),
            "another site reached {route:?}"
        );
        assert_eq!(
            status(&app, route, LAN, &[]).await,
            (401, false),
            "a LAN caller spoofing Host reached {route:?}"
        );
        assert_eq!(
            status(&app, route, LOCAL, &[("x-s3fly-pass", "any-pass")]).await,
            (403, false),
            "a guest pass reached {route:?}"
        );
    }

    // The owner on this computer still gets in, and health checks still work from anywhere.
    let sync = ("GET", "/_fly/sync-folders", "");
    assert_eq!(status(&app, sync, LOCAL, &[]).await.0, 200);
    assert_eq!(status(&app, ("GET", "/_fly/status", ""), LAN, &[]).await.0, 200);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn cors_is_opt_in_for_the_s3_api_and_never_covers_the_control_api() {
    let (base, dir) = spawn_test_server(0, "bee-cors-off").await;
    let client = Client::new();
    let origin = "https://app.example";
    let preflight = |url: String| {
        client
            .request(reqwest::Method::OPTIONS, url)
            .header("origin", origin)
            .header("access-control-request-method", "PUT")
            .send()
    };
    let allow = |r: &reqwest::Response| r.headers().get("access-control-allow-origin").cloned();
    assert_eq!(allow(&preflight(format!("{base}/photos/a.txt")).await.unwrap()), None);

    let dir_on = std::env::temp_dir().join(format!("s3-fly-cors-{}", Uuid::new_v4()));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let hive = HiveOrganism::boot(
        &dir_on,
        "bee-cors-on",
        addr.to_string(),
        "az-alpha",
        0,
        "cors-secret",
        SigV4Credentials::default(),
    )
    .unwrap();
    let app = s3_fly_server::build_router_with_cors(
        hive,
        format!("http://{addr}"),
        Arc::new(WebUiAuth::open(&dir_on)),
        true,
        &[origin.to_string()],
    );
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let s3 = preflight(format!("http://{addr}/photos/a.txt")).await.unwrap();
    assert_eq!(allow(&s3).unwrap(), origin);
    let control = preflight(format!("http://{addr}/_fly/buckets")).await.unwrap();
    assert_eq!(allow(&control), None);

    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&dir_on);
}

#[tokio::test]
async fn uploaded_web_pages_are_sandboxed_away_from_the_web_ui_origin() {
    let (base, dir) = spawn_test_server(0, "bee-sandbox").await;
    let client = Client::new();
    assert_eq!(client.put(format!("{base}/docs")).send().await.unwrap().status(), 200);
    for (key, mime, sandboxed) in [
        ("page.html", "text/html; charset=utf-8", true),
        ("logo.svg", "image/svg+xml", true),
        ("notes.txt", "text/plain", false),
        ("scan.pdf", "application/pdf", false),
    ] {
        client
            .put(format!("{base}/docs/{key}"))
            .header("content-type", mime)
            .body("<script>1</script>")
            .send()
            .await
            .unwrap();
        for url in [format!("{base}/docs/{key}"), format!("{base}/_fly/objects/docs/{key}")] {
            let r = client.get(&url).send().await.unwrap();
            assert_eq!(r.status(), 200, "{url}");
            assert_eq!(r.headers().get("x-content-type-options").unwrap(), "nosniff");
            let csp = r.headers().get("content-security-policy");
            assert_eq!(csp.is_some_and(|v| v == "sandbox"), sandboxed, "{url}");
        }
    }
    let ui = client.get(format!("{base}/ui")).send().await.unwrap();
    let csp = ui.headers().get("content-security-policy").unwrap().to_str().unwrap();
    assert!(csp.contains("frame-ancestors 'none'") && csp.contains("connect-src 'self'"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// One real server on its own disk, reachable over HTTP. Abort `task` to simulate losing the computer.
struct TestHost {
    hive: Arc<HiveOrganism>,
    url: String,
    dir: std::path::PathBuf,
    task: tokio::task::JoinHandle<()>,
}

impl TestHost {
    async fn start(id: &str) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let dir = std::env::temp_dir().join(format!("s3-fly-host-{}", Uuid::new_v4()));
        let creds = SigV4Credentials {
            access_key: "host-key".into(),
            secret_key: "host-secret".into(),
            region: "us-east-1".into(),
        };
        let hive =
            HiveOrganism::boot(&dir, id, url.clone(), id, 0, "host-cluster-secret", creds).unwrap();
        let app = build_router(Arc::clone(&hive), url.clone());
        let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        Self { hive, url, dir, task }
    }

    /// Join the way `--join` does: by address, under a made-up id.
    fn join(&self, seed: &TestHost) {
        self.hive.join_remote_peer("seed-peer", &seed.url, "az-seed");
    }

    async fn save(&self, key: &str, body: &[u8]) {
        self.hive
            .put_object(
                "family",
                key,
                bytes::Bytes::copy_from_slice(body),
                "application/octet-stream".into(),
                Default::default(),
                None,
            )
            .await
            .unwrap();
    }

    async fn read(&self, key: &str) -> Option<bytes::Bytes> {
        self.hive.get_object("family", key, None).await.ok().map(|(_, bytes)| bytes)
    }

    fn survives(&self) -> usize {
        self.hive.organism_status().durability.max_simultaneous_losses
    }

    async fn lose(self) {
        self.task.abort();
        let _ = self.task.await;
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

async fn gossip(hosts: &[&TestHost]) {
    for _ in 0..3 {
        for host in hosts {
            host.hive.gossip_tick().await;
        }
    }
}

#[tokio::test]
async fn files_survive_losing_either_of_two_computers() {
    let photo = vec![7u8; 300_000];
    let video: Vec<u8> = (0..9_000_000u32).map(|i| (i / 7) as u8).collect(); // several stripes
    for lose_first in [true, false] {
        let (a, b) = (TestHost::start("mac").await, TestHost::start("nas").await);
        b.join(&a);
        gossip(&[&b, &a]).await;
        a.hive.create_bucket("family").unwrap();
        a.save("photo.jpg", &photo).await;
        a.save("video.mp4", &video).await;
        a.save("note.txt", b"hi").await;
        gossip(&[&a, &b]).await;
        assert_eq!((a.survives(), b.survives()), (1, 1));

        let (lost, left) = if lose_first { (a, b) } else { (b, a) };
        lost.lose().await;
        assert!(left.read("photo.jpg").await.as_deref() == Some(photo.as_slice()), "photo.jpg lost");
        assert!(left.read("video.mp4").await.as_deref() == Some(video.as_slice()), "video.mp4 lost");
        assert!(left.read("note.txt").await.as_deref() == Some(b"hi".as_slice()), "note.txt lost");
        gossip(&[&left]).await;
        assert_eq!(left.survives(), 0, "one computer left must not claim to be a backup");
        left.lose().await;
    }
}

#[tokio::test]
async fn files_saved_before_a_second_computer_joined_get_copied_to_it() {
    let a = TestHost::start("mac").await;
    a.hive.create_bucket("family").unwrap();
    let photo = vec![9u8; 300_000];
    a.save("old.jpg", &photo).await;
    a.save("empty folder/", b"").await; // a folder is not a file that can be lost

    let b = TestHost::start("nas").await;
    b.join(&a);
    gossip(&[&b, &a]).await;
    let status = a.hive.organism_status();
    assert_eq!((status.alive_nodes, status.durability.max_simultaneous_losses), (2, 0));
    assert_eq!(status.exposed_objects, 1, "must admit the old file is still only on one computer");

    a.hive.heal_swarm().await.unwrap();
    b.hive.heal_swarm().await.unwrap();
    assert_eq!((a.survives(), b.survives()), (1, 1));
    assert_eq!(a.hive.organism_status().exposed_objects, 0);

    a.lose().await;
    assert!(b.read("old.jpg").await.as_deref() == Some(photo.as_slice()), "old.jpg lost");
    b.lose().await;
}

#[tokio::test]
async fn four_computers_do_not_claim_to_survive_losing_two() {
    let hosts = [
        TestHost::start("h1").await,
        TestHost::start("h2").await,
        TestHost::start("h3").await,
        TestHost::start("h4").await,
    ];
    for host in &hosts[1..] {
        host.join(&hosts[0]);
    }
    let all: Vec<&TestHost> = hosts.iter().collect();
    gossip(&all).await;
    assert_eq!(hosts[0].survives(), 1, "before any file is saved");
    hosts[0].hive.create_bucket("family").unwrap();
    hosts[0].save("photo.jpg", &[5u8; 200_000]).await;
    gossip(&all).await;
    assert_eq!(hosts[0].hive.organism_status().alive_nodes, 4);
    assert_eq!(hosts[0].survives(), 1);
    for host in hosts {
        host.lose().await;
    }
}

#[tokio::test]
async fn joining_by_address_counts_each_computer_once() {
    let (a, b, c) =
        (TestHost::start("h1").await, TestHost::start("h2").await, TestHost::start("h3").await);
    b.join(&a);
    c.join(&a);
    a.hive.join_remote_peer("myself", &a.url, "az-seed"); // a peer list that includes this computer
    gossip(&[&b, &c, &a]).await;
    for host in [&a, &b, &c] {
        let mut ids: Vec<String> = host.hive.list_nodes().into_iter().map(|n| n.id).collect();
        ids.sort();
        assert_eq!(ids, ["h1", "h2", "h3"]);
    }
    for host in [a, b, c] {
        host.lose().await;
    }
}

#[tokio::test]
async fn new_data_folders_get_their_own_name_and_old_ones_keep_theirs() {
    let root = std::env::temp_dir().join(format!("s3-fly-names-{}", Uuid::new_v4()));
    let name = |folder: &str| s3_fly_server::cli::load_or_create_node_id(&root.join(folder)).unwrap();
    let first = name("one");
    assert_eq!(name("one"), first, "the name is kept across restarts");
    assert_ne!(name("two"), first, "two computers must not share a name");
    std::fs::create_dir_all(root.join("old/nodes/bee-queen-01")).unwrap();
    assert_eq!(name("old"), "bee-queen-01", "existing files are stored under the old name");
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn deleted_files_stay_deleted_and_private_files_are_listed_once_with_a_second_computer() {
    let (a, b) = (TestHost::start("mac").await, TestHost::start("nas").await);
    b.join(&a);
    gossip(&[&b, &a]).await;
    a.hive.create_bucket("family").unwrap();
    a.save("shared.txt", b"for everyone").await;
    a.hive
        .put_object_scoped(
            "family",
            "diary.txt",
            bytes::Bytes::from_static(b"secret"),
            "text/plain".into(),
            Default::default(),
            None,
            Some(s3_fly_core::StorageVisibility::PrivateVault),
            None,
        )
        .await
        .unwrap();
    let keys = |host: &TestHost| -> Vec<String> {
        let listed = host.hive.list_objects_v2("family", "", None, 100, None).unwrap();
        listed.contents.into_iter().map(|o| o.key).collect()
    };
    gossip(&[&a, &b]).await;
    assert_eq!(keys(&a), ["diary.txt", "shared.txt"], "the peer's opaque copy is not a second file");
    let on_b = keys(&b);
    assert!(on_b.len() == 2 && !on_b.contains(&"diary.txt".to_string()), "private names stay hidden: {on_b:?}");

    a.hive.delete_object("family", "diary.txt", None, "owner").unwrap();
    a.hive.delete_object("family", "shared.txt", None, "owner").unwrap();
    gossip(&[&a, &b]).await;
    assert_eq!((keys(&a), keys(&b)), (vec![], vec![]), "deleted files must not come back");
    a.lose().await;
    b.lose().await;
}

#[tokio::test]
async fn simulated_devices_count_as_one_computer_once_a_real_one_joins() {
    let (a, b) = (TestHost::start("mac").await, TestHost::start("nas").await);
    for n in 1..=9 {
        a.hive.add_virtual_host(&format!("simulated-{n}"), &format!("zone-{n}")).unwrap();
    }
    a.hive.create_bucket("family").unwrap();
    let photo = vec![3u8; 300_000];
    a.save("before.jpg", &photo).await;
    b.join(&a);
    gossip(&[&b, &a]).await;
    assert_eq!(a.survives(), 0, "nine simulated devices are still one disk");

    a.save("after.jpg", &photo).await;
    a.hive.heal_swarm().await.unwrap();
    gossip(&[&a, &b]).await;
    b.hive.heal_swarm().await.unwrap();
    assert_eq!(a.survives(), 1);
    a.lose().await;
    for key in ["before.jpg", "after.jpg"] {
        assert!(b.read(key).await.as_deref() == Some(photo.as_slice()), "{key} lost");
    }
    b.lose().await;
}
