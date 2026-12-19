use crate::data::Data;
use worker::*;
pub mod api;
mod blob;
mod eventsource;
mod session;
// pub mod upload;
// pub mod download;

pub async fn handle(req: Request, env: Env) -> Result<Response> {
    let path = req.path();
    let data = Data::new(&env)?;
    match path.as_str() {
        "/.well-known/jmap" => session::handle(req, data).await,
        "/" => Response::ok(""),
        "/api" => api::handle(req, data).await,
        _ if path.starts_with("/eventsource/") => eventsource::handle(req, data).await,
        _ if path.starts_with("/upload/") => blob::upload(req, data).await,
        _ if path.starts_with("/download/") => blob::download(req, data).await,
        _ => Response::error("Not found", 404),
    }
}
