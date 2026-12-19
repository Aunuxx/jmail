use std::collections::BTreeMap;
use std::rc::Rc;
use std::time::Duration;

use futures::stream;
use serde_json::{Map, json};
// `std::time::Instant` panics on wasm32-unknown-unknown, so timing uses the
// JS clock via `worker::Date`.
use worker::{Date, Delay, Headers, Method, Request, Response};

use crate::auth::api::API;
use crate::data::Data;

/// JMAP object type name paired with the internal state type name that
/// tracks it. "session" has no JMAP object type, so it is never pushed.
const PUSHABLE_TYPES: [(&str, &str); 6] = [
    ("Mailbox", "mailbox"),
    ("Email", "email"),
    ("Thread", "thread"),
    ("Identity", "identity"),
    ("EmailSubmission", "email_submission"),
    ("VacationResponse", "vacation_response"),
];

/// RFC 8620 forbids a minimum above 30 or a maximum below 300.
const MIN_PING_SECONDS: u64 = 1;
const MAX_PING_SECONDS: u64 = 300;
const POLL_INTERVAL: Duration = Duration::from_secs(1);

/// Upper bound on a single `closeafter=no` connection. Each tick costs one D1
/// read, and Workers cap subrequests per request, so the server closes and
/// lets EventSource clients reconnect instead of holding forever.
const MAX_TICKS: u32 = 120;

type Frame = Result<Vec<u8>, worker::Error>;

struct Config {
    account_id: String,
    types: Vec<&'static str>,
    close_after_state: bool,
    ping_seconds: u64,
    last_event_id: Option<String>,
}

struct Progress {
    /// State counters as of the last pushed StateChange, restricted to the
    /// subscribed types; `None` until the first tick has run.
    pushed: Option<BTreeMap<&'static str, u64>>,
    /// Epoch milliseconds of the last frame sent, for ping pacing.
    last_frame_ms: u64,
    ticks: u32,
    finished: bool,
}

fn parse_types(raw: Option<&str>) -> Vec<&'static str> {
    let mut selected: Vec<&'static str> = Vec::new();
    let list = match raw.map(str::trim) {
        None | Some("") | Some("*") => return PUSHABLE_TYPES.iter().map(|(_, name)| *name).collect(),
        Some(list) => list,
    };
    for name in list.split(',') {
        let name = name.trim();
        if let Some((_, internal)) = PUSHABLE_TYPES
            .iter()
            .find(|(jmap, _)| jmap.eq_ignore_ascii_case(name))
        {
            if !selected.contains(internal) {
                selected.push(internal);
            }
        }
    }
    selected
}

/// `None` means the value is not one of the two values RFC 8620 allows.
fn parse_closeafter(raw: Option<&str>) -> Option<bool> {
    match raw.map(str::trim) {
        None => Some(false),
        Some("state") => Some(true),
        Some("no") => Some(false),
        Some(_) => None,
    }
}

/// `None` means the value is not a non-negative integer.
fn parse_ping(raw: Option<&str>) -> Option<u64> {
    match raw.map(str::trim) {
        None => Some(0),
        Some(value) => {
            let seconds: u64 = value.parse().ok()?;
            Some(if seconds == 0 {
                0
            } else {
                seconds.clamp(MIN_PING_SECONDS, MAX_PING_SECONDS)
            })
        }
    }
}

/// The EventSource event id encodes the whole visible server state, so a
/// reconnecting client can tell from `Last-Event-ID` whether it missed anything.
fn encode_event_id(states: &BTreeMap<String, u64>) -> String {
    states
        .iter()
        .map(|(name, value)| format!("{name}:{value}"))
        .collect::<Vec<_>>()
        .join(",")
}

fn subscribed(states: &BTreeMap<String, u64>, types: &[&'static str]) -> BTreeMap<&'static str, u64> {
    types
        .iter()
        .filter_map(|name| states.get(*name).map(|value| (*name, *value)))
        .collect()
}

fn state_change(account_id: &str, states: &BTreeMap<String, u64>, types: &[&'static str]) -> String {
    let mut changed = Map::new();
    for &(jmap_name, internal) in &PUSHABLE_TYPES {
        if !types.contains(&internal) {
            continue;
        }
        if let Some(value) = states.get(internal) {
            changed.insert(jmap_name.to_owned(), json!(value.to_string()));
        }
    }
    json!({
        "@type": "StateChange",
        "changed": { account_id: changed }
    })
    .to_string()
}

fn event(name: &str, data: &str, id: Option<&str>) -> Vec<u8> {
    let mut frame = String::new();
    if let Some(id) = id {
        frame.push_str(&format!("id: {id}\n"));
    }
    frame.push_str(&format!("event: {name}\ndata: {data}\n\n"));
    frame.into_bytes()
}

/// One polling step. `Nothing` means "no frame yet, poll again"; the caller
/// owns the wait, because `unfold` can only yield real frames.
enum Tick {
    Frame(Frame),
    Nothing,
    End,
}

async fn next_tick(
    data: &Data,
    api: &API,
    config: &Config,
    progress: &mut Progress,
) -> Tick {
    if progress.finished {
        return Tick::End;
    }
    let states = match data.get_states(api).await {
        Ok(states) => states,
        // The SSE format has no way to report a mid-stream failure, so the
        // stream simply ends and an EventSource client reconnects.
        Err(_) => return Tick::End,
    };
    let current = subscribed(&states, &config.types);
    let id = encode_event_id(&states);

    if config.close_after_state {
        progress.finished = true;
        let payload = state_change(&config.account_id, &states, &config.types);
        return Tick::Frame(Ok(event("state", &payload, Some(&id))));
    }

    let stale = match &progress.pushed {
        // Without a `Last-Event-ID` the client has no state at all, so the
        // first tick always pushes.
        None => progress.ticks == 0 && config.last_event_id.as_deref() != Some(id.as_str()),
        Some(pushed) => *pushed != current,
    };

    let now_ms = Date::now().as_millis();
    let mut tick = Tick::Nothing;
    if stale {
        progress.pushed = Some(current);
        progress.last_frame_ms = now_ms;
        let payload = state_change(&config.account_id, &states, &config.types);
        tick = Tick::Frame(Ok(event("state", &payload, Some(&id))));
    } else if config.ping_seconds > 0 && now_ms >= progress.last_frame_ms + config.ping_seconds * 1000 {
        // A ping must not set a new event id.
        let payload = json!({"interval": config.ping_seconds}).to_string();
        tick = Tick::Frame(Ok(event("ping", &payload, None)));
        progress.last_frame_ms = now_ms;
    }

    progress.ticks += 1;
    if progress.ticks >= MAX_TICKS {
        progress.finished = true;
    }
    tick
}

pub async fn handle(req: Request, data: Data) -> worker::Result<Response> {
    if req.method() != Method::Get {
        return Response::error("Event source requires GET", 405);
    }
    let path = req.path();
    let segments: Vec<&str> = path.trim_matches('/').split('/').collect();
    // RFC 8620 templates the URL without an account id, so `/eventsource/`
    // infers it from the bearer token; `/eventsource/<accountId>` names one
    // account explicitly.
    let requested_account = match segments.as_slice() {
        ["eventsource"] => None,
        ["eventsource", account_id] => Some(*account_id),
        _ => return Response::error("Not found", 404),
    };

    let Some(api) = API::try_new(&req) else {
        return Response::error("API format invalid", 401);
    };
    let accounts = data.get_accounts(&api).await?;
    let account_id = match requested_account {
        Some(account_id) => {
            if !accounts.iter().any(|account| account.id == account_id && account.can_read) {
                return Response::error("Unauthorized", 401);
            }
            account_id
        }
        None => match accounts
            .iter()
            .find(|account| account.is_primary && account.can_read)
            .or_else(|| accounts.iter().find(|account| account.can_read))
        {
            Some(account) => account.id.as_str(),
            None => return Response::error("No readable account", 403),
        },
    };

    let url = req.url()?;
    let mut types_param = None;
    let mut closeafter_param = None;
    let mut ping_param = None;
    for (key, value) in url.query_pairs() {
        match key.as_ref() {
            "types" => types_param = Some(value.into_owned()),
            "closeafter" => closeafter_param = Some(value.into_owned()),
            "ping" => ping_param = Some(value.into_owned()),
            _ => {}
        }
    }
    let Some(close_after_state) = parse_closeafter(closeafter_param.as_deref()) else {
        return Response::error("Invalid closeafter value", 400);
    };
    let Some(ping_seconds) = parse_ping(ping_param.as_deref()) else {
        return Response::error("Invalid ping value", 400);
    };

    let config = Config {
        account_id: account_id.to_owned(),
        types: parse_types(types_param.as_deref()),
        close_after_state,
        ping_seconds,
        last_event_id: req.headers().get("Last-Event-ID").ok().flatten(),
    };

    let data = Rc::new(data);
    let api = Rc::new(api);
    let config = Rc::new(config);
    let progress = Progress {
        pushed: None,
        last_frame_ms: Date::now().as_millis(),
        ticks: 0,
        finished: false,
    };

    let stream = stream::unfold(progress, move |mut progress| {
        let data = Rc::clone(&data);
        let api = Rc::clone(&api);
        let config = Rc::clone(&config);
        async move {
            loop {
                match next_tick(&data, &api, &config, &mut progress).await {
                    Tick::Frame(frame) => return Some((frame, progress)),
                    Tick::End => return None,
                    Tick::Nothing => Delay::from(POLL_INTERVAL).await,
                }
            }
        }
    });

    let headers = Headers::new();
    headers.set("Content-Type", "text/event-stream")?;
    headers.set("Cache-Control", "no-cache")?;
    headers.set("Connection", "keep-alive")?;
    Ok(Response::from_stream(stream)?.with_headers(headers))
}