use sha2::{Digest, Sha256};
use worker::{Bucket, Data as R2Data, HttpMetadata, Object, Result};

pub fn blob_key(account_id: &str, blob_id: &str) -> String {
    format!("{account_id}/{blob_id}")
}

pub fn new_blob_id(account_id: &str, bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(account_id.as_bytes());
    hasher.update([0]);
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

pub async fn put_blob(
    bucket: &Bucket,
    account_id: &str,
    blob_id: &str,
    bytes: Vec<u8>,
    content_type: &str,
) -> Result<()> {
    let metadata = HttpMetadata {
        content_type: Some(content_type.to_owned()),
        content_language: None,
        content_disposition: None,
        content_encoding: None,
        cache_control: None,
        cache_expiry: None,
    };
    bucket
        .put(blob_key(account_id, blob_id), R2Data::from(bytes))
        .http_metadata(metadata)
        .execute()
        .await?;
    Ok(())
}

pub async fn get_blob(
    bucket: &Bucket,
    account_id: &str,
    blob_id: &str,
) -> Result<Option<Object>> {
    bucket
        .get(blob_key(account_id, blob_id))
        .execute()
        .await
}