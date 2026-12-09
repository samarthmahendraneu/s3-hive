use s3_fly_core::{BucketConfig, CorsRule, LifecycleRule, MultipartUpload, ObjectMetadata, VersioningState};
use s3_fly_storage::ListObjectsResult;
use std::collections::BTreeMap;

/// Escape XML text content per RFC / AWS S3 XML specification.
pub fn xml_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

pub fn error_xml(code: &str, message: &str, resource: &str, request_id: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<Error>
  <Code>{}</Code>
  <Message>{}</Message>
  <Resource>{}</Resource>
  <RequestId>{}</RequestId>
</Error>"#,
        xml_escape(code),
        xml_escape(message),
        xml_escape(resource),
        xml_escape(request_id)
    )
}

pub fn bucket_location_xml(region: &str) -> String {
    let clean = region.trim();
    if clean.is_empty() || clean == "us-east-1" {
        r#"<?xml version="1.0" encoding="UTF-8"?>
<LocationConstraint xmlns="http://s3.amazonaws.com/doc/2006-03-01/"/>"#
            .to_string()
    } else {
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<LocationConstraint xmlns="http://s3.amazonaws.com/doc/2006-03-01/">{}</LocationConstraint>"#,
            xml_escape(clean)
        )
    }
}

pub fn list_buckets_xml(buckets: &[BucketConfig], owner_id: &str) -> String {
    let mut items = String::new();
    for b in buckets {
        items.push_str(&format!(
            "    <Bucket><Name>{}</Name><CreationDate>{}</CreationDate></Bucket>\n",
            xml_escape(&b.name),
            b.created_at.format("%Y-%m-%dT%H:%M:%S%.3fZ")
        ));
    }
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<ListAllMyBucketsResult xmlns="http://s3.amazonaws.com/doc/2006-03-01/">
  <Owner>
    <ID>{}</ID>
    <DisplayName>s3-fly-hive</DisplayName>
  </Owner>
  <Buckets>
{}  </Buckets>
</ListAllMyBucketsResult>"#,
        xml_escape(owner_id),
        items
    )
}

pub fn list_objects_v2_xml(res: &ListObjectsResult) -> String {
    let mut contents = String::new();
    for obj in &res.contents {
        contents.push_str(&format!(
            r#"  <Contents>
    <Key>{}</Key>
    <LastModified>{}</LastModified>
    <ETag>&quot;{}&quot;</ETag>
    <Size>{}</Size>
    <StorageClass>{}</StorageClass>
  </Contents>
"#,
            xml_escape(&obj.key),
            obj.created_at.format("%Y-%m-%dT%H:%M:%S%.3fZ"),
            xml_escape(&obj.etag),
            obj.size,
            xml_escape(&obj.storage_class),
        ));
    }
    let mut prefixes = String::new();
    for cp in &res.common_prefixes {
        prefixes.push_str(&format!(
            "  <CommonPrefixes><Prefix>{}</Prefix></CommonPrefixes>\n",
            xml_escape(cp)
        ));
    }
    let next_token = res
        .next_continuation_token
        .as_deref()
        .map(|t| format!("  <NextContinuationToken>{}</NextContinuationToken>\n", xml_escape(t)))
        .unwrap_or_default();
    let delimiter = res
        .delimiter
        .as_deref()
        .map(|d| format!("  <Delimiter>{}</Delimiter>\n", xml_escape(d)))
        .unwrap_or_default();

    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<ListBucketResult xmlns="http://s3.amazonaws.com/doc/2006-03-01/">
  <Name>{}</Name>
  <Prefix>{}</Prefix>
  <KeyCount>{}</KeyCount>
  <MaxKeys>{}</MaxKeys>
  <IsTruncated>{}</IsTruncated>
{}{}{}{}
</ListBucketResult>"#,
        xml_escape(&res.bucket),
        xml_escape(&res.prefix),
        res.contents.len() + res.common_prefixes.len(),
        res.max_keys,
        res.is_truncated,
        delimiter,
        next_token,
        contents,
        prefixes
    )
}

pub fn list_versions_xml(bucket: &str, prefix: &str, versions: &[ObjectMetadata]) -> String {
    let mut entries = String::new();
    for v in versions {
        if v.is_delete_marker {
            entries.push_str(&format!(
                r#"  <DeleteMarker>
    <Key>{}</Key>
    <VersionId>{}</VersionId>
    <IsLatest>{}</IsLatest>
    <LastModified>{}</LastModified>
  </DeleteMarker>
"#,
                xml_escape(&v.key),
                xml_escape(&v.version_id),
                v.is_latest,
                v.created_at.format("%Y-%m-%dT%H:%M:%S%.3fZ")
            ));
        } else {
            entries.push_str(&format!(
                r#"  <Version>
    <Key>{}</Key>
    <VersionId>{}</VersionId>
    <IsLatest>{}</IsLatest>
    <LastModified>{}</LastModified>
    <ETag>&quot;{}&quot;</ETag>
    <Size>{}</Size>
    <StorageClass>{}</StorageClass>
  </Version>
"#,
                xml_escape(&v.key),
                xml_escape(&v.version_id),
                v.is_latest,
                v.created_at.format("%Y-%m-%dT%H:%M:%S%.3fZ"),
                xml_escape(&v.etag),
                v.size,
                xml_escape(&v.storage_class),
            ));
        }
    }
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<ListVersionsResult xmlns="http://s3.amazonaws.com/doc/2006-03-01/">
  <Name>{}</Name>
  <Prefix>{}</Prefix>
  <IsTruncated>false</IsTruncated>
{}</ListVersionsResult>"#,
        xml_escape(bucket),
        xml_escape(prefix),
        entries
    )
}

pub fn versioning_xml(state: VersioningState) -> String {
    match state {
        VersioningState::Disabled => {
            r#"<?xml version="1.0" encoding="UTF-8"?><VersioningConfiguration xmlns="http://s3.amazonaws.com/doc/2006-03-01/"/>"#.to_string()
        }
        other => format!(
            r#"<?xml version="1.0" encoding="UTF-8"?><VersioningConfiguration xmlns="http://s3.amazonaws.com/doc/2006-03-01/"><Status>{}</Status></VersioningConfiguration>"#,
            other.as_s3_str()
        ),
    }
}

pub fn encryption_xml(enabled: bool, algorithm: &str) -> String {
    if !enabled {
        return r#"<?xml version="1.0" encoding="UTF-8"?><ServerSideEncryptionConfiguration xmlns="http://s3.amazonaws.com/doc/2006-03-01/"/>"#.to_string();
    }
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<ServerSideEncryptionConfiguration xmlns="http://s3.amazonaws.com/doc/2006-03-01/">
  <Rule>
    <ApplyServerSideEncryptionByDefault>
      <SSEAlgorithm>{}</SSEAlgorithm>
    </ApplyServerSideEncryptionByDefault>
  </Rule>
</ServerSideEncryptionConfiguration>"#,
        xml_escape(algorithm)
    )
}

pub fn tagging_xml(tags: &BTreeMap<String, String>) -> String {
    let mut tag_items = String::new();
    for (k, v) in tags {
        tag_items.push_str(&format!(
            "    <Tag><Key>{}</Key><Value>{}</Value></Tag>\n",
            xml_escape(k),
            xml_escape(v)
        ));
    }
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<Tagging xmlns="http://s3.amazonaws.com/doc/2006-03-01/">
  <TagSet>
{}  </TagSet>
</Tagging>"#,
        tag_items
    )
}

pub fn lifecycle_xml(rules: &[LifecycleRule]) -> String {
    let mut items = String::new();
    for r in rules {
        let status = if r.enabled { "Enabled" } else { "Disabled" };
        let exp = r
            .expiration_days
            .map(|d| format!("    <Expiration><Days>{d}</Days></Expiration>\n"))
            .unwrap_or_default();
        let noncurr = r
            .noncurrent_expiration_days
            .map(|d| format!("    <NoncurrentVersionExpiration><NoncurrentDays>{d}</NoncurrentDays></NoncurrentVersionExpiration>\n"))
            .unwrap_or_default();
        items.push_str(&format!(
            r#"  <Rule>
    <ID>{}</ID>
    <Filter><Prefix>{}</Prefix></Filter>
    <Status>{status}</Status>
{}{}</Rule>
"#,
            xml_escape(&r.id),
            xml_escape(&r.prefix),
            exp,
            noncurr
        ));
    }
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<LifecycleConfiguration xmlns="http://s3.amazonaws.com/doc/2006-03-01/">
{}</LifecycleConfiguration>"#,
        items
    )
}

pub fn cors_xml(rules: &[CorsRule]) -> String {
    let mut items = String::new();
    for r in rules {
        items.push_str("  <CORSRule>\n");
        for o in &r.allowed_origins {
            items.push_str(&format!("    <AllowedOrigin>{}</AllowedOrigin>\n", xml_escape(o)));
        }
        for m in &r.allowed_methods {
            items.push_str(&format!("    <AllowedMethod>{}</AllowedMethod>\n", xml_escape(m)));
        }
        for h in &r.allowed_headers {
            items.push_str(&format!("    <AllowedHeader>{}</AllowedHeader>\n", xml_escape(h)));
        }
        for e in &r.expose_headers {
            items.push_str(&format!("    <ExposeHeader>{}</ExposeHeader>\n", xml_escape(e)));
        }
        if let Some(age) = r.max_age_seconds {
            items.push_str(&format!("    <MaxAgeSeconds>{age}</MaxAgeSeconds>\n"));
        }
        items.push_str("  </CORSRule>\n");
    }
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<CORSConfiguration xmlns="http://s3.amazonaws.com/doc/2006-03-01/">
{}</CORSConfiguration>"#,
        items
    )
}

pub fn initiate_multipart_xml(upload: &MultipartUpload) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<InitiateMultipartUploadResult xmlns="http://s3.amazonaws.com/doc/2006-03-01/">
  <Bucket>{}</Bucket>
  <Key>{}</Key>
  <UploadId>{}</UploadId>
</InitiateMultipartUploadResult>"#,
        xml_escape(&upload.bucket),
        xml_escape(&upload.key),
        xml_escape(&upload.upload_id)
    )
}

pub fn complete_multipart_xml(meta: &ObjectMetadata, location: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<CompleteMultipartUploadResult xmlns="http://s3.amazonaws.com/doc/2006-03-01/">
  <Location>{}</Location>
  <Bucket>{}</Bucket>
  <Key>{}</Key>
  <ETag>&quot;{}&quot;</ETag>
</CompleteMultipartUploadResult>"#,
        xml_escape(location),
        xml_escape(&meta.bucket),
        xml_escape(&meta.key),
        xml_escape(&meta.etag)
    )
}

pub fn list_multipart_uploads_xml(bucket: &str, uploads: &[MultipartUpload]) -> String {
    let mut items = String::new();
    for u in uploads {
        items.push_str(&format!(
            r#"  <Upload>
    <Key>{}</Key>
    <UploadId>{}</UploadId>
    <Initiated>{}</Initiated>
  </Upload>
"#,
            xml_escape(&u.key),
            xml_escape(&u.upload_id),
            u.initiated_at.format("%Y-%m-%dT%H:%M:%S%.3fZ")
        ));
    }
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<ListMultipartUploadsResult xmlns="http://s3.amazonaws.com/doc/2006-03-01/">
  <Bucket>{}</Bucket>
  <IsTruncated>false</IsTruncated>
{}</ListMultipartUploadsResult>"#,
        xml_escape(bucket),
        items
    )
}

pub fn list_parts_xml(upload: &MultipartUpload) -> String {
    let mut items = String::new();
    for p in upload.parts.values() {
        items.push_str(&format!(
            r#"  <Part>
    <PartNumber>{}</PartNumber>
    <LastModified>{}</LastModified>
    <ETag>&quot;{}&quot;</ETag>
    <Size>{}</Size>
  </Part>
"#,
            p.part_number,
            p.uploaded_at.format("%Y-%m-%dT%H:%M:%S%.3fZ"),
            xml_escape(&p.etag),
            p.size
        ));
    }
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<ListPartsResult xmlns="http://s3.amazonaws.com/doc/2006-03-01/">
  <Bucket>{}</Bucket>
  <Key>{}</Key>
  <UploadId>{}</UploadId>
  <IsTruncated>false</IsTruncated>
{}</ListPartsResult>"#,
        xml_escape(&upload.bucket),
        xml_escape(&upload.key),
        xml_escape(&upload.upload_id),
        items
    )
}

pub fn copy_object_xml(meta: &ObjectMetadata) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<CopyObjectResult xmlns="http://s3.amazonaws.com/doc/2006-03-01/">
  <LastModified>{}</LastModified>
  <ETag>&quot;{}&quot;</ETag>
</CopyObjectResult>"#,
        meta.created_at.format("%Y-%m-%dT%H:%M:%S%.3fZ"),
        xml_escape(&meta.etag)
    )
}

pub fn batch_delete_xml(deleted: &[String]) -> String {
    let mut items = String::new();
    for key in deleted {
        items.push_str(&format!("  <Deleted><Key>{}</Key></Deleted>\n", xml_escape(key)));
    }
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<DeleteResult xmlns="http://s3.amazonaws.com/doc/2006-03-01/">
{}</DeleteResult>"#,
        items
    )
}

/// Lightweight tag extractor for S3 XML request bodies (Versioning, Tagging, Delete, CompleteMultipartUpload).
pub fn extract_tag_values(xml: &str, tag: &str) -> Vec<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(start) = rest.find(&open) {
        let after_open = &rest[start + open.len()..];
        let Some(end) = after_open.find(&close) else {
            break;
        };
        out.push(after_open[..end].trim().to_string());
        rest = &after_open[end + close.len()..];
    }
    out
}

pub fn parse_tags_xml(xml: &str) -> BTreeMap<String, String> {
    let keys = extract_tag_values(xml, "Key");
    let vals = extract_tag_values(xml, "Value");
    keys.into_iter().zip(vals).collect()
}

pub fn parse_complete_parts_xml(xml: &str) -> Vec<(u32, String)> {
    let nums = extract_tag_values(xml, "PartNumber");
    let etags = extract_tag_values(xml, "ETag");
    nums.into_iter()
        .zip(etags)
        .filter_map(|(n, e)| n.parse::<u32>().ok().map(|num| (num, e.trim_matches('"').to_string())))
        .collect()
}

pub fn parse_lifecycle_xml(xml: &str) -> Vec<LifecycleRule> {
    let mut rules = Vec::new();
    let blocks = extract_tag_values(xml, "Rule");
    for (idx, block) in blocks.into_iter().enumerate() {
        let id = extract_tag_values(&block, "ID")
            .into_iter()
            .next()
            .unwrap_or_else(|| format!("rule-{}", idx + 1));
        let prefix = extract_tag_values(&block, "Prefix")
            .into_iter()
            .next()
            .unwrap_or_default();
        let enabled = extract_tag_values(&block, "Status")
            .into_iter()
            .next()
            .map(|s| s.eq_ignore_ascii_case("Enabled"))
            .unwrap_or(true);
        let expiration_days = extract_tag_values(&block, "Days")
            .into_iter()
            .next()
            .and_then(|d| d.parse().ok());
        let noncurrent_expiration_days = extract_tag_values(&block, "NoncurrentDays")
            .into_iter()
            .next()
            .and_then(|d| d.parse().ok());
        rules.push(LifecycleRule {
            id,
            prefix,
            enabled,
            expiration_days,
            noncurrent_expiration_days,
        });
    }
    rules
}

pub fn parse_cors_xml(xml: &str) -> Vec<CorsRule> {
    let mut rules = Vec::new();
    for block in extract_tag_values(xml, "CORSRule") {
        rules.push(CorsRule {
            allowed_origins: extract_tag_values(&block, "AllowedOrigin"),
            allowed_methods: extract_tag_values(&block, "AllowedMethod"),
            allowed_headers: extract_tag_values(&block, "AllowedHeader"),
            expose_headers: extract_tag_values(&block, "ExposeHeader"),
            max_age_seconds: extract_tag_values(&block, "MaxAgeSeconds")
                .into_iter()
                .next()
                .and_then(|s| s.parse().ok()),
        });
    }
    rules
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xml_parsers_roundtrip_tags_lifecycle_cors_and_multipart_parts() {
        let tags_in = "<Tagging><TagSet><Tag><Key>tier</Key><Value>11-nines</Value></Tag></TagSet></Tagging>";
        let tags = parse_tags_xml(tags_in);
        assert_eq!(tags.get("tier").map(String::as_str), Some("11-nines"));
        assert!(tagging_xml(&tags).contains("<Value>11-nines</Value>"));

        let lc_in = "<LifecycleConfiguration><Rule><ID>r1</ID><Filter><Prefix>tmp/</Prefix></Filter><Status>Enabled</Status><Expiration><Days>7</Days></Expiration></Rule></LifecycleConfiguration>";
        let lc = parse_lifecycle_xml(lc_in);
        assert_eq!(lc.len(), 1);
        assert_eq!(lc[0].prefix, "tmp/");
        assert_eq!(lc[0].expiration_days, Some(7));

        let cors_in = "<CORSConfiguration><CORSRule><AllowedOrigin>*</AllowedOrigin><AllowedMethod>GET</AllowedMethod><MaxAgeSeconds>3600</MaxAgeSeconds></CORSRule></CORSConfiguration>";
        let cors = parse_cors_xml(cors_in);
        assert_eq!(cors.len(), 1);
        assert_eq!(cors[0].max_age_seconds, Some(3600));

        let parts = parse_complete_parts_xml(
            "<CompleteMultipartUpload><Part><PartNumber>1</PartNumber><ETag>\"aaa\"</ETag></Part></CompleteMultipartUpload>",
        );
        assert_eq!(parts, vec![(1, "aaa".to_string())]);
    }
}
