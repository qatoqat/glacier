//! Multiplayer games the client starts (Card-Jitsu Snow), played as the server's page plays them:
//! the client calls `launchMPGame(gameDetails)`, the page asks its site for a game session and
//! runs the game's own movie in the client's place, which keeps running hidden with its
//! connection. The game ends with `returnToClubPenguin(command)`, and the client hears
//! `handleMPInstanceClose(command)`.

use crate::app::UserEvent;
use crate::server::Mp;
use ruffle_core::context::UpdateContext;
use ruffle_core::external::{ExternalInterfaceProvider, Value};
use std::collections::BTreeMap;
use url::Url;
use winit::event_loop::EventLoopProxy;

/// Below this height (CSS pixels) the page gives the game its small layout.
const SMALL_BELOW: f64 = 720.0;

/// What the game's scripts get for `navigator.userAgent`: not Firefox, whose scroll wheel it
/// handles another way.
const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36";

/// The game details the client gave, with what the page adds: the height of the game's place
/// (`gameHeight`) and the world's name. None if they aren't an object.
pub fn details(given: &Value, product: &str, height: f64) -> Option<BTreeMap<String, Value>> {
    let Value::Object(given) = given else { return None };
    let mut details = given.clone();
    details.insert("gameHeight".into(), Value::Number(height.floor()));
    let pid = js_string(details.get("pid").unwrap_or(&Value::Undefined));
    details.insert("worldName".into(), Value::String(world_name(product, &pid)));
    Some(details)
}

/// The world's name: the product and the player's id without its first and last characters
/// (its braces), as the page's `snfRequest` makes it.
pub fn world_name(product: &str, pid: &str) -> String {
    let chars: Vec<char> = pid.chars().collect();
    let inner: String = chars.iter().skip(1).take(chars.len().saturating_sub(2)).collect();
    format!("{product}_{inner}")
}

/// The names of the fields of game details, not their values (the login token is one of them).
pub fn field_names(details: Option<&Value>) -> String {
    match details {
        Some(Value::Object(map)) => format!("{{{}}}", map.keys().cloned().collect::<Vec<_>>().join(", ")),
        Some(Value::String(_)) => "a string".into(),
        other => format!("{other:?}"),
    }
}

/// A value as JavaScript writes it into a string.
pub fn js_string(value: &Value) -> String {
    match value {
        Value::Undefined => "undefined".into(),
        Value::Null => "null".into(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => js_number(*n),
        Value::String(s) => s.clone(),
        Value::Object(_) => "[object Object]".into(),
        Value::List(items) => {
            let item = |v: &Value| if matches!(v, Value::Undefined | Value::Null) { String::new() } else { js_string(v) };
            items.iter().map(item).collect::<Vec<_>>().join(",")
        }
    }
}

fn js_number(n: f64) -> String {
    if n.is_nan() {
        "NaN".into()
    } else if n.is_infinite() {
        (if n > 0.0 { "Infinity" } else { "-Infinity" }).into()
    } else if n == 0.0 {
        "0".into()
    } else if n == n.trunc() && n.abs() < 1e21 {
        format!("{n:.0}")
    } else {
        format!("{n}")
    }
}

/// The details as a form, the way the page's jQuery posts an object (`jQuery.param`): missing
/// values empty, objects and lists inside as `key[name]` and `key[]`.
pub fn form(details: &BTreeMap<String, Value>) -> Vec<(String, String)> {
    let mut pairs = Vec::new();
    for (key, value) in details {
        param(key, value, &mut pairs);
    }
    pairs
}

fn param(key: &str, value: &Value, pairs: &mut Vec<(String, String)>) {
    match value {
        Value::Object(map) => {
            for (name, value) in map {
                param(&format!("{key}[{name}]"), value, pairs);
            }
        }
        Value::List(items) if key.ends_with("[]") => items.iter().for_each(|item| pairs.push((key.to_owned(), plain(item)))),
        Value::List(items) => {
            for (i, item) in items.iter().enumerate() {
                let index = if matches!(item, Value::Object(_) | Value::List(_)) { i.to_string() } else { String::new() };
                param(&format!("{key}[{index}]"), item, pairs);
            }
        }
        other => pairs.push((key.to_owned(), plain(other))),
    }
}

/// A form value: empty for a missing one.
fn plain(value: &Value) -> String {
    match value {
        Value::Undefined | Value::Null => String::new(),
        other => js_string(other),
    }
}

/// The form as a request body.
pub fn body(form: &[(String, String)]) -> String {
    url::form_urlencoded::Serializer::new(String::new()).extend_pairs(form).finish()
}

/// The game session in the site's answer, `{hasError, error, data}`.
pub fn session_of(answer: &[u8]) -> Result<String, String> {
    use serde_json::Value as Json;
    let answer: Json = serde_json::from_slice(answer).map_err(|e| format!("the answer isn't JSON: {e}"))?;
    let failed = match answer.get("hasError") {
        Some(Json::Bool(b)) => *b,
        Some(Json::Number(n)) => n.as_f64().is_some_and(|n| n != 0.0),
        Some(Json::String(s)) => !s.is_empty(),
        Some(Json::Null) | None => false,
        Some(_) => true,
    };
    if failed {
        return Err(match answer.get("error") {
            Some(Json::String(error)) => error.clone(),
            Some(error) => error.to_string(),
            None => "an error".into(),
        });
    }
    match answer.get("data") {
        Some(Json::String(session)) if !session.is_empty() => Ok(session.clone()),
        Some(Json::Number(n)) => Ok(n.to_string()),
        _ => Err("no session in the answer".into()),
    }
}

/// How long the site may take to give a game session: the client waits on a blank screen meanwhile.
pub const SESSION_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

/// Asks the site for a game session: the page's POST of the game details. A site that doesn't
/// answer `within` that time gives none.
pub async fn request_session(url: Url, page: Option<Url>, form: Vec<(String, String)>, within: std::time::Duration) -> Result<String, String> {
    use reqwest::header;
    let mut request = crate::media_cache::client()
        .post(url.clone())
        .timeout(within)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded; charset=UTF-8")
        .header(header::ACCEPT, "application/json, text/javascript, */*; q=0.01")
        .header("X-Requested-With", "XMLHttpRequest")
        .body(body(&form));
    if let Some(page) = page {
        request = request.header(header::REFERER, page.as_str()).header(header::ORIGIN, page.origin().ascii_serialization());
    }
    let response = request.send().await.map_err(|e| format!("{url}: {e}"))?;
    let status = response.status();
    let answer = response.bytes().await.map_err(|e| format!("{url}: {e}"))?;
    if !status.is_success() {
        return Err(format!("{url}: {status}"));
    }
    session_of(&answer)
}

/// The game movie's flashvars, as the page's `CP.MPClient.render` gives them. SWFObject joins
/// them as they are, so the movie gets each one decoded once: `queryString` as plain text.
pub fn flashvars(mp: &Mp, details: &BTreeMap<String, Value>, session: &str) -> Vec<(String, String)> {
    let get = |key: &str| js_string(details.get(key).unwrap_or(&Value::Undefined));
    let small = matches!(details.get("gameHeight"), Some(Value::Number(height)) if *height < SMALL_BELOW);
    let query = format!("battleMode={}&base_asset_url={}", get("data"), mp.assets);
    let vars = [
        ("mpProduct", mp.product.clone()),
        ("snfSession", session.to_owned()),
        ("pid", get("pid")),
        ("worldName", get("worldName")),
        ("base_asset_url", mp.assets.clone()),
        ("assetServer", mp.assets.clone()),
        ("assetSeed", mp.assets.clone()),
        ("manifest", mp.manifest.clone()),
        ("devMode", "false".into()),
        ("wns", mp.wns.clone()),
        ("lang", mp.lang.clone()),
        ("SWF_ERRORS", mp.errors.clone()),
        ("SWF_LOADER", mp.loader.clone()),
        ("queryString", encode_uri_component(&query)),
        ("DEVICE_STRING", if small { "small" } else { "large" }.into()),
        ("PLACE", mp.place.clone()),
        ("isMuted", get("isMuted")),
    ];
    let joined = vars.map(|(key, value)| format!("{key}={value}")).join("&");
    url::form_urlencoded::parse(joined.as_bytes()).into_owned().collect()
}

/// JavaScript's `encodeURIComponent`.
fn encode_uri_component(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&byte) {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// The command of a `javascript:returnToClubPenguin(…)` link the game opens: `Some(None)` for
/// none, None for another link.
pub fn return_link(url: &str) -> Option<Option<String>> {
    let code = percent_decode(url.strip_prefix("javascript:")?);
    let args = code.trim().strip_prefix("returnToClubPenguin")?.trim_start().strip_prefix('(')?;
    let args = args.trim_end().trim_end_matches(';').trim_end().strip_suffix(')')?.trim();
    if matches!(args, "" | "undefined" | "null") {
        return Some(None);
    }
    let quoted = args.len() >= 2 && (args.starts_with('\'') && args.ends_with('\'') || args.starts_with('"') && args.ends_with('"'));
    if !quoted {
        return Some(Some(args.to_owned()));
    }
    let mut command = String::new();
    let mut chars = args[1..args.len() - 1].chars();
    while let Some(c) = chars.next() {
        command.extend(if c == '\\' { chars.next() } else { Some(c) });
    }
    Some(Some(command))
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = bytes.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok());
        match (bytes[i], hex) {
            (b'%', Some(byte)) => {
                out.push(byte);
                i += 3;
            }
            (byte, _) => {
                out.push(byte);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// A JSON value as an ExternalInterface one (the control socket's `mp-launch`).
#[cfg(any(test, feature = "devtools"))]
pub fn from_json(json: &serde_json::Value) -> Value {
    use serde_json::Value as Json;
    match json {
        Json::Null => Value::Null,
        Json::Bool(b) => Value::Bool(*b),
        Json::Number(n) => Value::Number(n.as_f64().unwrap_or(f64::NAN)),
        Json::String(s) => Value::String(s.clone()),
        Json::Array(items) => Value::List(items.iter().map(from_json).collect()),
        Json::Object(map) => Value::Object(map.iter().map(|(k, v)| (k.clone(), from_json(v))).collect()),
    }
}

/// ExternalInterface calls from the game's movie, answered the way the page would: it can end
/// the game, and gets the page's address and a browser's user agent. Its other calls (world
/// loaded, reload, attractions) need nothing here.
pub struct Bridge {
    proxy: EventLoopProxy<UserEvent>,
    page_url: Option<Url>,
}

impl Bridge {
    pub fn new(proxy: EventLoopProxy<UserEvent>, page_url: Option<Url>) -> Self {
        Self { proxy, page_url }
    }
}

impl ExternalInterfaceProvider for Bridge {
    fn call_method(&self, _context: &mut UpdateContext<'_>, name: &str, args: &[Value]) -> Value {
        tracing::debug!("game ExternalInterface.call({name}, {args:?})");
        let asks_location = crate::external::is_location(name)
            || (name == "eval" && matches!(args.first(), Some(Value::String(code)) if crate::external::is_location(code)));
        match name {
            _ if asks_location => self.page_url.as_ref().map_or(Value::Undefined, |url| Value::String(url.to_string())),
            _ if name.contains("navigator.userAgent") => Value::String(USER_AGENT.into()),
            "returnToClubPenguin" => {
                let command = match args.first() {
                    None | Some(Value::Undefined | Value::Null) => None,
                    Some(command) => Some(js_string(command)),
                };
                let _ = self.proxy.send_event(UserEvent::GameOver(command));
                Value::Undefined
            }
            "mpWorldLoaded" => {
                tracing::info!("Multiplayer game: world loaded");
                Value::Undefined
            }
            _ => Value::Undefined,
        }
    }

    fn on_callback_available(&self, _name: &str) {}

    fn get_id(&self) -> Option<String> {
        Some("mp_client".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn string(s: &str) -> Value {
        Value::String(s.into())
    }

    fn game_details() -> Value {
        Value::Object(BTreeMap::from([
            ("pid".to_owned(), string("{0a1b-2c}")),
            ("data".to_owned(), string("normal")),
            ("isMuted".to_owned(), Value::Bool(false)),
            ("snfSession".to_owned(), Value::Undefined),
            ("gameMode".to_owned(), Value::Number(1.0)),
        ]))
    }

    #[test]
    fn names_the_world_as_the_page_does() {
        assert_eq!(world_name("cjsnow", "{0a1b-2c}"), "cjsnow_0a1b-2c");
        assert_eq!(world_name("cjsnow", "x"), "cjsnow_");
        assert_eq!(world_name("cjsnow", ""), "cjsnow_");
        let details = details(&game_details(), "cjsnow", 600.7).unwrap();
        assert_eq!(details["worldName"], string("cjsnow_0a1b-2c"));
        assert_eq!(details["gameHeight"], Value::Number(600.0));
        assert!(super::details(&string("{}"), "cjsnow", 600.0).is_none());
    }

    #[test]
    fn posts_the_details_as_jquery_does() {
        let mut details = details(&game_details(), "cjsnow", 768.0).unwrap();
        details.insert("more".into(), Value::Object(BTreeMap::from([("a b".to_owned(), Value::Number(0.5))])));
        details.insert("list".into(), Value::List(vec![Value::Number(1.0), Value::Null]));
        let form = form(&details);
        let pairs: Vec<(&str, &str)> = form.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        assert_eq!(
            pairs,
            [
                ("data", "normal"),
                ("gameHeight", "768"),
                ("gameMode", "1"),
                ("isMuted", "false"),
                ("list[]", "1"),
                ("list[]", ""),
                ("more[a b]", "0.5"),
                ("pid", "{0a1b-2c}"),
                ("snfSession", ""),
                ("worldName", "cjsnow_0a1b-2c"),
            ]
        );
        assert!(body(&form).starts_with("data=normal&gameHeight=768&gameMode=1&isMuted=false&list%5B%5D=1&list%5B%5D=&more%5Ba+b%5D=0.5&pid=%7B0a1b-2c%7D&"));
    }

    #[test]
    fn writes_values_as_javascript_does() {
        assert_eq!(js_string(&Value::Number(3.0)), "3");
        assert_eq!(js_string(&Value::Number(-0.0)), "0");
        assert_eq!(js_string(&Value::Number(1.5)), "1.5");
        assert_eq!(js_string(&Value::Number(1e20)), "100000000000000000000");
        assert_eq!(js_string(&Value::Undefined), "undefined");
        assert_eq!(js_string(&Value::List(vec![Value::Number(1.0), Value::Null, string("a")])), "1,,a");
    }

    #[test]
    fn reads_the_session() {
        assert_eq!(session_of(br#"{"hasError":false,"error":null,"data":"abc=="}"#), Ok("abc==".into()));
        assert_eq!(session_of(br#"{"hasError":true,"error":"no","data":null}"#), Err("no".into()));
        assert!(session_of(br#"{"hasError":false,"data":""}"#).is_err());
        assert!(session_of(b"<html>").is_err());
    }

    #[test]
    fn gives_the_game_the_pages_flashvars() {
        let mp = crate::server::cpzero().mp().unwrap();
        let details = details(&game_details(), "cjsnow", 600.0).unwrap();
        let vars: BTreeMap<String, String> = flashvars(&mp, &details, "s+e/s=").into_iter().collect();
        let assets = "https://media.cpzero.net/game/mpassets/";
        assert_eq!(vars["mpProduct"], "cjsnow");
        assert_eq!(vars["pid"], "{0a1b-2c}");
        assert_eq!(vars["worldName"], "cjsnow_0a1b-2c");
        assert_eq!(vars["base_asset_url"], assets);
        assert_eq!(vars["assetSeed"], assets);
        assert_eq!(vars["manifest"], "<base_asset_url>/publishdata/r5309/manifest/manifest_tokenized.json");
        assert_eq!(vars["SWF_LOADER"], format!("{assets}/minigames/cjsnow/en_US/deploy/swf/ui/assets/cardjitsu_snowbetapreloader.swf"));
        assert_eq!(vars["queryString"], format!("battleMode=normal&base_asset_url={assets}"));
        assert_eq!(vars["DEVICE_STRING"], "small");
        assert_eq!(vars["PLACE"], "snow_lobby");
        assert_eq!(vars["isMuted"], "false");
        assert_eq!(vars["devMode"], "false");
        assert_eq!(vars["wns"], "https://play.cpzero.net");
        assert_eq!(vars["lang"], "en_US");
        // Decoded once, as a browser's Flash gets them: a + is a space.
        assert_eq!(vars["snfSession"], "s e/s=");
        assert_eq!(vars.len(), 17);
        let large = super::details(&game_details(), "cjsnow", 720.0).unwrap();
        assert_eq!(flashvars(&mp, &large, "s").into_iter().find(|(k, _)| k == "DEVICE_STRING").unwrap().1, "large");
    }

    #[test]
    fn reads_return_links() {
        assert_eq!(return_link("javascript:returnToClubPenguin()"), Some(None));
        assert_eq!(return_link("javascript:returnToClubPenguin(undefined);"), Some(None));
        assert_eq!(return_link("javascript:returnToClubPenguin('playVideo:intro')"), Some(Some("playVideo:intro".into())));
        assert_eq!(return_link("javascript:returnToClubPenguin(%22a%5C%22b%22)"), Some(Some("a\"b".into())));
        assert_eq!(return_link("javascript:returnToClubPenguin(3)"), Some(Some("3".into())));
        assert_eq!(return_link("javascript:alert(1)"), None);
        assert_eq!(return_link("https://example.net/"), None);
    }

    #[tokio::test]
    async fn gives_up_on_a_silent_site() {
        // A site that takes the request and never answers: the client isn't left waiting.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = Url::parse(&format!("http://{}/session", listener.local_addr().unwrap())).unwrap();
        let held = tokio::spawn(async move {
            let (socket, _) = listener.accept().await.unwrap();
            tokio::time::sleep(std::time::Duration::from_secs(10)).await;
            drop(socket);
        });
        let started = std::time::Instant::now();
        let session = request_session(url, None, vec![("pid".into(), "1".into())], std::time::Duration::from_millis(300)).await;
        assert!(session.is_err());
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
        held.abort();
    }

    #[test]
    fn names_the_world_of_a_plain_penguin_id() {
        // The client's real details (December 2026): pid is the penguin's number, and the page still
        // cuts its first and last characters.
        let given = Value::Object(BTreeMap::from([
            ("data".to_owned(), Value::Number(0.0)),
            ("isMuted".to_owned(), Value::Bool(false)),
            ("mpProduct".to_owned(), string("cjsnow")),
            ("pid".to_owned(), string("43816")),
            ("snfSession".to_owned(), string("")),
            ("token".to_owned(), string("t")),
            ("worldName".to_owned(), string("cjsnow_4")),
        ]));
        let details = details(&given, "cjsnow", 600.0).unwrap();
        assert_eq!(details["worldName"], string("cjsnow_381"));
        let form = body(&form(&details));
        assert_eq!(form, "data=0&gameHeight=600&isMuted=false&mpProduct=cjsnow&pid=43816&snfSession=&token=t&worldName=cjsnow_381");
        let mp = crate::server::cpzero().mp().unwrap();
        let vars: BTreeMap<String, String> = flashvars(&mp, &details, "s").into_iter().collect();
        assert_eq!(vars["queryString"], "battleMode=0&base_asset_url=https://media.cpzero.net/game/mpassets/");
        // Logged without the token.
        assert_eq!(field_names(Some(&given)), "{data, isMuted, mpProduct, pid, snfSession, token, worldName}");
        assert_eq!(field_names(None), "None");
    }

    #[test]
    fn reads_json_details() {
        let json: serde_json::Value = serde_json::from_str(r#"{"pid":"{1}","isMuted":true,"n":[1,null]}"#).unwrap();
        let value = from_json(&json);
        let Value::Object(map) = value else { panic!() };
        assert_eq!(map["isMuted"], Value::Bool(true));
        assert_eq!(map["n"], Value::List(vec![Value::Number(1.0), Value::Null]));
    }
}
