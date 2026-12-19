//! Inbound mail delivery: the `email` event that turns a message accepted by
//! Email Routing into a stored Email.
//!
//! This path has no HTTP request and therefore no bearer token, so it cannot go
//! through `routes::`. It resolves the recipient itself, picks the account's
//! API key from the stored hash, and reuses the same storage helpers as
//! Email/set creation. Nothing here reports errors to a caller — a message that
//! can never be stored is answered with a permanent SMTP rejection, and a
//! transient failure is logged and left for the sender to retry.

use crate::auth::api::API;
use crate::data::{AccountKey, Data};
use crate::mime::{
    ParsedMessage, header_lookup_all, parse_addresses, parse_message, parse_message_ids,
};
use crate::routes::api::email::{email_from_parsed, now_utc_date};
use crate::types::internal::Id;
use std::collections::HashMap;
use worker::*;

/// Cloudflare Email Service accepts messages up to 25 MiB.
const MAX_MESSAGE_SIZE: usize = 25 * 1024 * 1024;

/// Headers that can carry the envelope recipient, in priority order. Email
/// Routing itself only guarantees `To`/`Cc`; `Delivered-To` and `X-Rcpt-To`
/// appear when an upstream hop or a local test harness adds them.
const RECIPIENT_HEADERS: &[&str] = &["Delivered-To", "X-Rcpt-To", "To", "Cc"];

/// Caps how many message ids one thread lookup binds, so a message with a
/// pathological References header cannot produce an unbounded query.
const MAX_THREAD_CANDIDATES: usize = 64;

pub async fn handle(message: ForwardableEmailMessage, env: Env, _ctx: Context) -> Result<()> {
    let raw = message.raw_bytes().await?;
    if raw.len() > MAX_MESSAGE_SIZE {
        return reject(
            &message,
            &format!("Message of {} bytes exceeds the 25 MiB limit", raw.len()),
        );
    }
    let Some(parsed) = parse_message(&raw) else {
        return reject(&message, "Message has no parsable header fields");
    };

    let data = Data::new(&env)?;
    let Some(account) = resolve_account(&data, &parsed.headers).await? else {
        console_log!("No account configured for inbound mail; message dropped");
        return Ok(());
    };
    let Some(api) = API::from_stored_hex(&account.hash) else {
        console_log!(
            "Account {} has no usable API hash; message dropped",
            account.id
        );
        return Ok(());
    };
    let account_id = Id::try_from(account.id.clone()).map_err(|error| Error::RustError(error))?;
    let Some(mailbox_id) = data.mailbox_id_for_roll(&account_id, "inbox").await? else {
        console_log!("Account {} has no mailbox; message dropped", account.id);
        return Ok(());
    };

    let email_id = data.new_id("E").await?;
    let blob_id = Data::new_blob_id(&account_id.0, &raw);
    data.upload_blob(&account_id.0, &blob_id, raw.clone(), "message/rfc822")
        .await?;
    let blob_id = Id::try_from(blob_id).map_err(Error::RustError)?;
    let thread_id = match thread_id_for(&data, &account_id, &parsed).await? {
        Some(thread_id) => thread_id,
        None => data.new_id("T").await?,
    };

    let mut mailbox_ids = HashMap::new();
    mailbox_ids.insert(mailbox_id.clone(), true);
    let email = email_from_parsed(
        &data,
        &account_id,
        email_id.clone(),
        blob_id,
        thread_id,
        now_utc_date(),
        HashMap::new(),
        mailbox_ids,
        None,
        &parsed,
        u32::try_from(raw.len()).unwrap_or(u32::MAX),
    )
    .await?;
    data.save_email(&account_id, &email).await?;
    data.record_change(&api, &account_id, "email", &email_id, "created", None)
        .await?;
    let mailbox_properties = [
        "totalEmails".to_owned(),
        "unreadEmails".to_owned(),
        "totalThreads".to_owned(),
        "unreadThreads".to_owned(),
    ];
    data.record_change(
        &api,
        &account_id,
        "mailbox",
        &mailbox_id,
        "updated",
        Some(&mailbox_properties),
    )
    .await?;
    console_log!(
        "Delivered {} to account {} as email {}",
        account.email,
        account.id,
        email_id.0
    );
    Ok(())
}

/// The account a message is addressed to: the first recipient header that
/// matches an account, falling back to the catch-all (primary) account.
async fn resolve_account(
    data: &Data,
    headers: &[(String, String)],
) -> Result<Option<AccountKey>> {
    let mut tried: Vec<String> = Vec::new();
    for name in RECIPIENT_HEADERS {
        for value in header_lookup_all(headers, name) {
            for address in parse_addresses(value) {
                let email = address.email.trim().to_ascii_lowercase();
                if email.is_empty() || tried.contains(&email) {
                    continue;
                }
                tried.push(email.clone());
                if let Some(account) = data.account_for_address(&email).await? {
                    return Ok(Some(account));
                }
            }
        }
    }
    data.catch_all_account().await
}

/// The Thread this message continues, found from In-Reply-To and References
/// (the standard reply chain), or from its own Message-ID when the same message
/// is delivered twice. None starts a new thread.
async fn thread_id_for(
    data: &Data,
    account_id: &Id,
    parsed: &ParsedMessage,
) -> Result<Option<Id>> {
    let mut candidates: Vec<String> = Vec::new();
    for name in ["In-Reply-To", "References", "Message-ID"] {
        for value in header_lookup_all(&parsed.headers, name) {
            let Some(ids) = parse_message_ids(value) else {
                continue;
            };
            for id in ids {
                if !candidates.contains(&id) {
                    candidates.push(id);
                }
            }
        }
    }
    candidates.truncate(MAX_THREAD_CANDIDATES);
    if candidates.is_empty() {
        return Ok(None);
    }
    data.thread_id_for_message_ids(account_id, &candidates).await
}

fn reject(message: &ForwardableEmailMessage, reason: &str) -> Result<()> {
    console_log!("Rejecting inbound message: {reason}");
    message.set_reject(reason);
    Ok(())
}