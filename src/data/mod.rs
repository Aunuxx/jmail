mod d1;
mod r2;

// pub mod repositories;
// pub mod traits;
use worker::{Bucket, Env, Result};
use crate::auth::api::API;
use crate::data::d1::D1Store;
use crate::types::{objects, internal, requests};
use internal::Id;

pub struct Data {
    db: D1Store,
    bucket: Bucket,
}

impl Data {
    pub fn new(env: &Env) -> Result<Self> {
        Ok(Self {
            db: D1Store::new(env.d1("jmail_d1")?),
            bucket: env.bucket("jmail_bucket")?,
        })
    }
    
    pub async fn get_accounts(&self, api: &API) -> Result<Vec<objects::Account>> {
        self.db.get_accounts(api).await
    }

    pub async fn get_state(&self, api: &API, state_type: &str) -> Result<internal::State> {
        self.db.get_state(api, state_type).await
    }

    pub async fn get_all_mailboxes(&self, account_id: &Id) -> Result<Vec<objects::Mailbox>> {
        self.db.get_all_mailboxes(account_id).await
    }

    pub async fn get_mailboxes(
        &self,
        account_id: &Id,
        ids: Option<&[Id]>,
    ) -> Result<(Vec<objects::Mailbox>, Vec<Id>)> {
        self.db.get_mailboxes(account_id, ids).await
    }

    pub async fn query_emails(&self, request: &requests::EmailQueryRequest) -> Result<Vec<Id>> {
        self.db.query_emails(request).await
    }

    pub async fn get_emails(&self, request: &requests::EmailGetRequest) -> Result<(Vec<objects::Email>, Vec<Id>)> {
        self.db.get_emails(request).await
    }

    pub async fn upload_blob(
        &self,
        account_id: &str,
        blob_id: &str,
        bytes: Vec<u8>,
        content_type: &str,
    ) -> Result<()> {
        r2::put_blob(&self.bucket, account_id, blob_id, bytes, content_type).await
    }

    pub async fn download_blob(
        &self,
        account_id: &str,
        blob_id: &str,
    ) -> Result<Option<worker::Object>> {
        r2::get_blob(&self.bucket, account_id, blob_id).await
    }

    pub fn new_blob_id(account_id: &str, bytes: &[u8]) -> String {
        r2::new_blob_id(account_id, bytes)
    }
}
