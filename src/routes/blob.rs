use worker::{Headers, Method, Request, Response};

use crate::auth::api::API;
use crate::data::Data;

async fn authorized(data: &Data, req: &Request, account_id: &str) -> worker::Result<bool> {
    let Some(api) = API::try_new(req) else {
        return Ok(false);
    };
    let accounts = data.get_accounts(&api).await?;
    Ok(accounts
        .iter()
        .any(|account| account.id == account_id && account.can_read))
}

async fn authorized_write(data: &Data, req: &Request, account_id: &str) -> worker::Result<bool> {
    let Some(api) = API::try_new(req) else {
        return Ok(false);
    };
    let accounts = data.get_accounts(&api).await?;
    Ok(accounts
        .iter()
        .any(|account| account.id == account_id && account.can_write))
}

pub async fn upload(mut req: Request, data: Data) -> worker::Result<Response> {
    if req.method() != Method::Post {
        return Response::error("Blob upload requires POST", 405);
    }
    let path = req.path();
    let segments: Vec<&str> = path.trim_matches('/').split('/').collect();
    if segments.len() != 2 || segments[0] != "upload" {
        return Response::error("Not found", 404);
    }
    let account_id = segments[1];
    if !authorized_write(&data, &req, account_id).await? {
        return Response::error("Unauthorized", 401);
    }

    let content_type = req
        .headers()
        .get("Content-Type")
        .ok()
        .flatten()
        .unwrap_or_else(|| "application/octet-stream".to_owned());
    let bytes = req.bytes().await?;
    if bytes.len() > 50_000_000 {
        return Response::error("Blob exceeds maxSizeUpload", 413);
    }

    let blob_id = Data::new_blob_id(account_id, &bytes);
    data.upload_blob(account_id, &blob_id, bytes.clone(), &content_type)
        .await?;

    let response = Response::from_json(&serde_json::json!({
        "accountId": account_id,
        "blobId": blob_id,
        "type": content_type,
        "size": bytes.len()
    }))?;
    let status = response.with_status(201);
    Ok(status)
}

pub async fn download(req: Request, data: Data) -> worker::Result<Response> {
    if !matches!(req.method(), Method::Get | Method::Head) {
        return Response::error("Blob download requires GET or HEAD", 405);
    }
    let path = req.path();
    let segments: Vec<&str> = path.trim_matches('/').split('/').collect();
    if segments.len() != 4 || segments[0] != "download" {
        return Response::error("Not found", 404);
    }
    let account_id = segments[1];
    let blob_id = segments[2];
    let name = segments[3];
    if !authorized(&data, &req, account_id).await? {
        return Response::error("Unauthorized", 401);
    }

    let Some(object) = data.download_blob(account_id, blob_id).await? else {
        return Response::error("Blob not found", 404);
    };

    let metadata = object.http_metadata();
    let blob_type = metadata
        .content_type
        .as_deref()
        .unwrap_or("application/octet-stream");
    if let Ok(url) = req.url() {
        if let Some(accept) = url
            .query_pairs()
            .find(|(key, _)| key == "accept")
            .map(|(_, value)| value)
        {
            let accepted = accept.split(',').map(str::trim).any(|accepted| {
                accepted == "*/*"
                    || accepted == blob_type
                    || accepted
                        .strip_suffix("/*")
                        .is_some_and(|prefix| blob_type.starts_with(&format!("{prefix}/")))
            });
            if !accepted {
                return Response::error("Not acceptable", 406);
            }
        }
    }

    let headers = Headers::new();
    headers.set("Content-Type", blob_type)?;
    headers.set(
        "Content-Disposition",
        &format!("inline; filename=\"{}\"", name.replace('"', "")),
    )?;
    headers.set("Content-Length", &object.size().to_string())?;
    headers.set("ETag", &object.http_etag())?;
    if req.method() == Method::Head {
        return Ok(Response::empty()?.with_status(200).with_headers(headers));
    }

    let Some(body) = object.body() else {
        return Response::error("Blob body unavailable", 404);
    };
    Ok(Response::from_body(body.response_body()?)?.with_headers(headers))
}
