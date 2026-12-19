mod d1;
mod r2;

pub use d1::{AccountKey, EmailQueryRow, RemovedEmail, SubmissionRow};

// pub mod repositories;
// pub mod traits;
use crate::auth::api::API;
use crate::data::d1::{ChangeRow, D1Store};
use crate::types::{internal, objects, requests};
use internal::Id;
use worker::{Bucket, Env, Result};

pub struct Data {
    db: D1Store,
    bucket: Bucket,
    mailer: std::result::Result<worker::SendEmail, String>,
}

impl Data {
    pub fn new(env: &Env) -> Result<Self> {
        Ok(Self {
            db: D1Store::new(env.d1("jmail_d1")?),
            bucket: env.bucket("jmail_bucket")?,
            mailer: env.send_email("MAILER").map_err(|error| error.to_string()),
        })
    }

    pub fn supports_submission(&self) -> bool {
        self.mailer.is_ok()
    }

    pub async fn send_email(&self, from: &str, to: &str, raw: &str) -> Result<String> {
        let mailer = self
            .mailer
            .as_ref()
            .map_err(|error| worker::Error::RustError(error.clone()))?;
        let message = worker::EmailMessage::new(from, to, raw)?;
        Ok(mailer.send(&message).await?.message_id())
    }

    pub async fn get_accounts(&self, api: &API) -> Result<Vec<objects::Account>> {
        self.db.get_accounts(api).await
    }

    pub async fn account_for_address(&self, address: &str) -> Result<Option<AccountKey>> {
        self.db.account_for_address(address).await
    }

    pub async fn catch_all_account(&self) -> Result<Option<AccountKey>> {
        self.db.catch_all_account().await
    }

    pub async fn mailbox_id_for_roll(&self, account_id: &Id, roll: &str) -> Result<Option<Id>> {
        self.db.mailbox_id_for_roll(account_id, roll).await
    }

    /// Move an Email between Mailboxes by roll, returning the Mailboxes whose
    /// membership changed. `None` means the Email stayed where it was.
    pub async fn move_email_between_rolls(
        &self,
        account_id: &Id,
        email_id: &Id,
        from_roll: &str,
        to_roll: &str,
    ) -> Result<Option<Vec<Id>>> {
        self.db
            .move_email_between_rolls(account_id, email_id, from_roll, to_roll)
            .await
    }

    pub async fn thread_id_for_message_ids(
        &self,
        account_id: &Id,
        message_ids: &[String],
    ) -> Result<Option<Id>> {
        self.db.thread_id_for_message_ids(account_id, message_ids).await
    }

    pub async fn get_state(&self, api: &API, state_type: &str) -> Result<internal::State> {
        self.db.get_state(api, state_type).await
    }

    pub async fn get_states(
        &self,
        api: &API,
    ) -> Result<std::collections::BTreeMap<String, u64>> {
        self.db.get_states(api).await
    }

    pub async fn record_change(
        &self,
        api: &API,
        account_id: &Id,
        state_type: &str,
        object_id: &Id,
        change_type: &str,
        updated_properties: Option<&[String]>,
    ) -> Result<internal::State> {
        self.db
            .record_change(
                api,
                account_id,
                state_type,
                object_id,
                change_type,
                updated_properties,
            )
            .await
    }

    pub async fn get_changes_since(
        &self,
        api: &API,
        account_id: &Id,
        object_type: &str,
        since_state: u64,
        max_changes: usize,
    ) -> Result<(Vec<ChangeRow>, bool, bool)> {
        self.db
            .get_changes_since(api, account_id, object_type, since_state, max_changes)
            .await
    }

    pub async fn new_id(&self, prefix: &str) -> Result<Id> {
        self.db.new_id(prefix).await
    }

    pub async fn get_email_submissions(
        &self,
        account_id: &Id,
        ids: Option<&[Id]>,
    ) -> Result<(Vec<serde_json::Value>, Vec<Id>)> {
        self.db.get_email_submissions(account_id, ids).await
    }

    pub async fn save_email_submission(
        &self,
        account_id: &Id,
        submission: &SubmissionRow,
    ) -> Result<()> {
        self.db.save_email_submission(account_id, submission).await
    }

    pub async fn get_email_for_submission(
        &self,
        account_id: &Id,
        email_id: &Id,
    ) -> Result<Option<(Id, Id, String, String, String, String)>> {
        self.db.get_email_for_submission(account_id, email_id).await
    }

    pub async fn get_identities(
        &self,
        account_id: &Id,
        ids: Option<&[Id]>,
    ) -> Result<(Vec<objects::Identity>, Vec<Id>)> {
        self.db.get_identities(account_id, ids).await
    }

    pub async fn save_identity(&self, account_id: &Id, identity: &objects::Identity) -> Result<()> {
        self.db.save_identity(account_id, identity).await
    }

    pub async fn delete_identity(&self, account_id: &Id, identity_id: &Id) -> Result<bool> {
        self.db.delete_identity(account_id, identity_id).await
    }

    pub async fn get_vacation_response(
        &self,
        account_id: &Id,
    ) -> Result<objects::VacationResponse> {
        self.db.get_vacation_response(account_id).await
    }

    pub async fn save_vacation_response(
        &self,
        account_id: &Id,
        vacation: &objects::VacationResponse,
    ) -> Result<()> {
        self.db.save_vacation_response(account_id, vacation).await
    }

    pub async fn get_all_mailboxes(&self, account_id: &Id) -> Result<Vec<objects::Mailbox>> {
        self.db.get_all_mailboxes(account_id).await
    }

    pub async fn save_mailbox(&self, account_id: &Id, mailbox: &objects::Mailbox) -> Result<()> {
        self.db.save_mailbox(account_id, mailbox).await
    }

    pub async fn mailbox_destroy_blocker(
        &self,
        account_id: &Id,
        mailbox_id: &Id,
    ) -> Result<Option<&'static str>> {
        self.db
            .mailbox_destroy_blocker(account_id, mailbox_id)
            .await
    }

    pub async fn delete_mailbox(&self, account_id: &Id, mailbox_id: &Id) -> Result<bool> {
        self.db.delete_mailbox(account_id, mailbox_id).await
    }

    pub async fn get_mailboxes(
        &self,
        account_id: &Id,
        ids: Option<&[Id]>,
    ) -> Result<(Vec<objects::Mailbox>, Vec<Id>)> {
        self.db.get_mailboxes(account_id, ids).await
    }

    pub async fn query_emails(
        &self,
        request: &requests::EmailQueryRequest,
    ) -> Result<Vec<EmailQueryRow>> {
        self.db.query_emails(request).await
    }

    pub async fn get_emails(
        &self,
        request: &requests::EmailGetRequest,
    ) -> Result<(Vec<objects::Email>, Vec<Id>)> {
        self.db.get_emails(request).await
    }

    pub async fn save_email_update(&self, account_id: &Id, email: &objects::Email) -> Result<bool> {
        self.db.save_email_update(account_id, email).await
    }

    pub async fn delete_email(&self, account_id: &Id, email_id: &Id) -> Result<bool> {
        self.db.delete_email(account_id, email_id).await
    }

    pub async fn save_email(&self, account_id: &Id, email: &objects::Email) -> Result<()> {
        self.db.save_email(account_id, email).await
    }

    pub async fn email_id_by_blob(&self, account_id: &Id, blob_id: &str) -> Result<Option<Id>> {
        self.db.email_id_by_blob(account_id, blob_id).await
    }

    pub async fn remove_emails_from_mailbox(
        &self,
        account_id: &Id,
        mailbox_id: &Id,
    ) -> Result<Vec<RemovedEmail>> {
        self.db.remove_emails_from_mailbox(account_id, mailbox_id).await
    }

    pub async fn save_query_snapshot(
        &self,
        api: &API,
        account_id: &Id,
        object_type: &str,
        query_hash: &str,
        state: u64,
        ids: &[Id],
        query_args: &str,
    ) -> Result<()> {
        self.db
            .save_query_snapshot(
                api,
                account_id,
                object_type,
                query_hash,
                state,
                ids,
                query_args,
            )
            .await
    }

    pub async fn get_query_snapshot(
        &self,
        api: &API,
        account_id: &Id,
        object_type: &str,
        state: u64,
        query_hash: Option<&str>,
    ) -> Result<Option<(Vec<Id>, String)>> {
        self.db
            .get_query_snapshot(api, account_id, object_type, state, query_hash)
            .await
    }

    pub async fn get_threads(
        &self,
        account_id: &Id,
        ids: Option<&[Id]>,
    ) -> Result<(Vec<(Id, Vec<Id>)>, Vec<Id>)> {
        self.db.get_threads(account_id, ids).await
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

    pub async fn read_blob(&self, account_id: &str, blob_id: &str) -> Result<Option<Vec<u8>>> {
        let Some(object) = self.download_blob(account_id, blob_id).await? else {
            return Ok(None);
        };
        let body = object
            .body()
            .ok_or_else(|| worker::Error::RustError("Blob body unavailable".to_owned()))?;
        Ok(Some(body.bytes().await?))
    }

    pub fn new_blob_id(account_id: &str, bytes: &[u8]) -> String {
        r2::new_blob_id(account_id, bytes)
    }
}
