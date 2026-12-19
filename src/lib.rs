pub mod data;
pub mod inbound;
pub mod mime;
pub mod routes;
mod types;
pub use worker::*;
pub mod auth;

#[event(fetch)]
async fn fetch(req: Request, env: Env, _ctx: Context) -> Result<Response> {
    routes::api::debug_unimplemented_methods();
    routes::handle(req, env).await
}

#[event(email)]
async fn email(message: ForwardableEmailMessage, env: Env, ctx: Context) -> Result<()> {
    inbound::handle(message, env, ctx).await
}
