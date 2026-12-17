//! A server: how to reach it and what its client is given. Shared with the web version (web/page).

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use url::Url;

const DEFAULT_CLIENT: &str = "v2/client/club_penguin.swf?clientVersion=21639";

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Server {
    pub name: String,
    /// The media `play/` directory, e.g. `http://127.0.0.1:8888/media/play/`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub media: String,
    /// A site whose own page is the client; opened in a browser app window instead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub web: Option<String>,
    /// The page the client normally sits on; relative URLs resolve against it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<String>,
    /// A page of the server's site that hosts its Turnstile widget, for logins that need a token.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub captcha: Option<String>,
    /// `"host:port"` → WebSocket URL, for servers that only take sockets through a proxy.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub sockets: BTreeMap<String, String>,
    /// SWF font libraries to register as device fonts before the client starts.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fonts: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub flashvars: BTreeMap<String, String>,
    /// The client gets `flashvars` alone, not Disney's play page's too: an older one, or another.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub only_flashvars: bool,
    /// The multiplayer games its client starts (Card-Jitsu Snow), as the server's page plays them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mp: Option<Mp>,
}

/// How a server's page plays the multiplayer games its client asks for (`launchMPGame`): the
/// page's `mp_game_settings`. Its own movie plays in the client's place, which keeps its connection.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Mp {
    /// The game's movie (Disney's MP client).
    pub client: String,
    /// The product, which starts the world name too: `cjsnow`.
    pub product: String,
    /// Where its assets are (`base_asset_url`, `assetServer` and `assetSeed`).
    pub assets: String,
    /// Its asset manifest; `<base_asset_url>` stands for `assets`.
    pub manifest: String,
    /// The site of its world name service.
    pub wns: String,
    pub lang: String,
    /// Its error and loading screens.
    pub errors: String,
    pub loader: String,
    pub place: String,
    /// Where the page asks for the game's session (POST of the client's game details).
    pub session: String,
}

impl Server {
    /// The address the launcher shows for it: where one plays it in a browser, if known.
    pub fn address(&self) -> &str {
        self.web.as_deref().or(self.page.as_deref()).unwrap_or(&self.media)
    }

    /// Whether this is the same entry of the list: the same files, but also from the same page.
    pub fn is(&self, other: &Self) -> bool {
        (&self.media, &self.web, &self.page) == (&other.media, &other.web, &other.page)
    }

    pub fn media_url(&self) -> anyhow::Result<Url> {
        let mut base = self.media.clone();
        if !base.ends_with('/') {
            base.push('/');
        }
        Ok(Url::parse(&base)?)
    }

    pub fn client_url(&self) -> anyhow::Result<Url> {
        Ok(self.media_url()?.join(self.client.as_deref().unwrap_or(DEFAULT_CLIENT))?)
    }

    /// Where `media*.clubpenguin.com` URLs hard-coded in the client should go:
    /// the parent of the `play/` directory.
    pub fn media_root(&self) -> anyhow::Result<Url> {
        Ok(self.media_url()?.join("../")?)
    }

    /// The browser page the client would normally sit on; defaults to `<media origin>/play/`.
    pub fn page_url(&self) -> anyhow::Result<Url> {
        match &self.page {
            Some(page) => Ok(Url::parse(page)?),
            None => Ok(self.media_url()?.join("/play/")?),
        }
    }

    /// How its multiplayer games are played. A saved Club Penguin Zero from before these settings
    /// gets them from `cpzero()`.
    pub fn mp(&self) -> Option<Mp> {
        let known = cpzero();
        self.mp.clone().or_else(|| if self.is(&known) { known.mp } else { None })
    }

    /// The flashvars Disney's play page (`CP.FlashClient.render`) gave the client.
    pub fn flashvars(&self) -> anyhow::Result<Vec<(String, String)>> {
        if self.only_flashvars {
            return Ok(self.flashvars.clone().into_iter().collect());
        }
        let play = self.media_url()?.to_string();
        let root = self.media_root()?.to_string();
        let mut vars: BTreeMap<String, String> = [
            ("play", play.clone()),
            ("client", format!("{play}v2/client/")),
            ("content", format!("{play}v2/content/")),
            ("games", format!("{play}v2/games/")),
            ("phrasechat", format!("{root}social/autocomplete/v2/search/")),
            ("connectionID", "cp68294".into()),
            ("lang", "en".into()),
            ("isAS3WebServicesOn", "true".into()),
            ("cacheVersion", String::new()),
            ("clientVersion", "21639".into()),
            ("configVersion", "1485906035".into()),
            ("contentVersion", "84421".into()),
            ("minigameVersion", "13162".into()),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v))
        .collect();
        vars.extend(self.flashvars.clone());
        Ok(vars.into_iter().collect())
    }

    /// Turns what the user typed in the launcher into a server.
    /// Accepts a full media URL or a bare `host[:port]`, which maps to `http://host[:port]/play/`.
    pub fn from_typed(input: &str) -> anyhow::Result<Self> {
        let input = input.trim();
        anyhow::ensure!(!input.is_empty(), "Type a server address first.");
        let with_scheme = if input.contains("://") {
            input.to_owned()
        } else {
            format!("http://{input}")
        };
        let mut url = Url::parse(&with_scheme)?;
        anyhow::ensure!(
            matches!(url.scheme(), "http" | "https" | "file"),
            "Only http, https and file addresses work."
        );
        if url.path() == "/" {
            url.set_path("/play/");
        } else if !url.path().ends_with('/') {
            url.set_path(&format!("{}/", url.path()));
        }
        let name = url.host_str().unwrap_or("local files").to_owned();
        Ok(Self { name, media: url.to_string(), ..Default::default() })
    }
}

/// The server on this computer.
pub fn local_wand() -> Server {
    Server { name: "Local Wand".into(), media: "http://127.0.0.1:8888/media/play/".into(), ..Default::default() }
}

pub fn cpzero() -> Server {
    let sockets = [("6112", "login"), ("9875", "sub_zero"), ("7002", "snowflake")];
    Server {
        name: "Club Penguin Zero".into(),
        media: "https://media.cpzero.net/play/".into(),
        page: Some("https://play.cpzero.net/".into()),
        captcha: Some("https://play.cpzero.net/".into()),
        sockets: sockets.map(|(port, path)| (format!("server.cpzero.net:{port}"), format!("wss://server.cpzero.net/{path}"))).into(),
        fonts: vec!["https://media.cpzero.net/play/v2/client/fonts/en/FontLibrary.swf".into()],
        mp: Some(cpzero_mp()),
        ..Default::default()
    }
}

/// Card-Jitsu Snow as play.cpzero.net plays it (its `mp_game_settings`, December 2026).
fn cpzero_mp() -> Mp {
    let assets = "https://media.cpzero.net/game/mpassets/";
    let ui = format!("{assets}/minigames/cjsnow/en_US/deploy/swf/ui/assets/");
    Mp {
        client: format!("{assets}/playclients/r3662/flash_client_base_fp11.swf"),
        product: "cjsnow".into(),
        assets: assets.into(),
        manifest: "<base_asset_url>/publishdata/r5309/manifest/manifest_tokenized.json".into(),
        wns: "https://play.cpzero.net".into(),
        lang: "en_US".into(),
        errors: format!("{ui}ErrorMessages.swf"),
        loader: format!("{ui}cardjitsu_snowbetapreloader.swf"),
        place: "snow_lobby".into(),
        session: "https://play.cpzero.net/en/web-service/snfgenerator/session".into(),
    }
}

/// The launcher's flashvars: `n`, then `name{i}`, `media{i}`, `addr{i}` and `icon{i}` per server.
/// `opens` says where a website opens.
pub fn launcher_flashvars(servers: &[Server], opens: &str, icon: impl Fn(&Server) -> Option<String>) -> Vec<(String, String)> {
    let mut vars = vec![("n".to_owned(), servers.len().to_string())];
    for (i, s) in servers.iter().enumerate() {
        vars.push((format!("name{i}"), s.name.clone()));
        let address = match &s.web {
            Some(web) => format!("{opens} · {web}"),
            None => s.address().to_owned(),
        };
        vars.push((format!("media{i}"), address));
        vars.push((format!("addr{i}"), s.address().to_owned()));
        if let Some(icon) = icon(s) {
            vars.push((format!("icon{i}"), icon));
        }
    }
    vars
}

/// The name of the folder for what a server's game saves, by its page and the host of its client.
/// Each server has its own: its movie could load another server's client into itself, or its page
/// name another server's client but its own login server, and so get a login saved there.
pub fn save_folder(page: Option<&Url>, client: &Url) -> String {
    let place = |url: &Url| match (url.host_str(), url.port_or_known_default()) {
        (Some(host), Some(port)) => format!("{}_{port}", host.replace([':', '[', ']'], "_")),
        _ => "local".to_owned(),
    };
    format!("{}+{}", place(page.unwrap_or(client)), place(client))
}

/// The site a server's icon comes from: its page, its web client, else its media host.
pub fn icon_site(server: &Server) -> Option<Url> {
    let address = server.page.as_deref().or(server.web.as_deref()).unwrap_or(&server.media);
    Url::parse(address).ok()?.join("/").ok()
}

/// The `href` of the page's first `<link rel="… icon …">` (not Safari's mask icon).
pub fn icon_href(html: &str) -> Option<String> {
    let lower = html.to_ascii_lowercase();
    let mut rest = 0;
    while let Some(start) = lower[rest..].find("<link").map(|i| rest + i) {
        let end = lower[start..].find('>').map_or(lower.len(), |i| start + i);
        let tag = &lower[start..end];
        rest = end;
        let rel = attribute(tag, "rel").unwrap_or_default();
        if rel.split_whitespace().any(|r| r == "icon") && !rel.contains("mask") {
            return attribute(&html[start..end], "href");
        }
    }
    None
}

/// An attribute's value in a tag, quoted or not; the name is matched case-insensitively.
fn attribute(tag: &str, name: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let at = lower.match_indices(&format!("{name}=")).map(|(at, _)| at).find(|&at| at == 0 || lower[..at].ends_with(char::is_whitespace))? + name.len() + 1;
    let value = &tag[at..];
    let (quote, value) = match value.chars().next()? {
        q @ ('"' | '\'') => (Some(q), &value[1..]),
        _ => (None, value),
    };
    let end = match quote {
        Some(q) => value.find(q)?,
        None => value.find(|c: char| c.is_whitespace() || c == '>').unwrap_or(value.len()),
    };
    Some(value[..end].to_owned())
}

/// The client's start screen. Once it has shown the login, it can't again: back on the start screen
/// it has to start over, which the servers' own pages do by changing their address.
pub fn is_start_screen(file: &Url) -> bool {
    file.path().ends_with("/start_module.swf")
}

/// Where the play page of a typed server may be: people know the address they play at.
pub fn play_pages(typed: &Url) -> Vec<Url> {
    let mut pages = vec![typed.clone()];
    pages.extend(typed.join("/"));
    if let Some(url::Host::Domain(host)) = typed.host()
        && host.contains('.')
        && typed.port().is_none()
    {
        let mut other = pages[1].clone();
        if !host.starts_with("play.") && other.set_host(Some(&format!("play.{}", host.trim_start_matches("www.")))).is_ok() {
            pages.push(other);
        }
        // A bare host was made http; most are https, and a login is safer there.
        if typed.scheme() == "http" {
            let mut secure = pages.clone();
            secure.iter_mut().for_each(|page| _ = page.set_scheme("https"));
            secure.append(&mut pages);
            pages = secure;
        }
    }
    let mut seen = std::collections::BTreeSet::new();
    pages.retain(|page| seen.insert(page.clone()));
    pages
}

/// The server a play page is for, if it has a Flash client: the page gives the client's files, as
/// Club Penguin's did (`Drupal.settings`) or in an `<object>`, and Ruffle's `socketProxy` and
/// `fontSources`.
pub fn from_play_page(html: &str, page: &Url) -> Option<Server> {
    let http = |url: &Url| matches!(url.scheme(), "http" | "https");
    let script = Script { html, page };
    let address = |key: &str| page.join(&script.value(html, key)?).ok().filter(http);
    let sockets = script_list(html, "socketProxy").unwrap_or_default();
    let mut objects = html.split("<object").skip(1).filter_map(|tag| object_client(tag.split("</object").next()?, page));
    // A page with a movie but no game servers is any old website.
    let object = objects.find(|(client, _)| http(client) && !sockets.is_empty());
    let settings = address("baseUrl").zip(address("loadSwf"));
    let (media, client, given) = match (settings, object) {
        (Some((media, client)), _) => (media, client, None),
        (None, Some((client, given))) => {
            let folder = if client.path().ends_with("/v2/client/club_penguin.swf") { "../../" } else { "./" };
            (client.join(folder).ok()?, client, Some(given))
        }
        (None, None) => return None,
    };
    // Copies of the original page that a proxy serves: those files are long gone.
    if media.host_str().is_none_or(|host| host.ends_with("clubpenguin.com")) {
        return None;
    }
    let mut server = Server { name: page_name(html, page), media: media.into(), page: Some(page.to_string()), ..Default::default() };
    if client != server.client_url().ok()? {
        server.client = Some(client.into());
    }
    for proxy in script_objects(sockets) {
        let value = |key: &str| script.value(proxy, key);
        let (Some(host), Some(port), Some(to)) = (value("host"), value("port"), value("proxyUrl")) else { continue };
        if port.parse::<u16>().is_ok() && Url::parse(&to).is_ok_and(|to| matches!(to.scheme(), "ws" | "wss")) {
            server.sockets.insert(format!("{host}:{port}"), to);
        }
    }
    let fonts = script_list(html, "fontSources").unwrap_or_default().split(['"', '\'']).skip(1).step_by(2);
    server.fonts = fonts.filter_map(|font| page.join(&secured(font, page)).ok().filter(http)).map(String::from).collect();
    if html.contains("turnstile-widget") {
        server.captcha = server.page.clone();
    }
    if let Some(given) = given {
        server.flashvars = given;
        server.only_flashvars = true;
        return Some(server);
    }
    let usual: BTreeMap<String, String> = server.flashvars().ok()?.into_iter().collect();
    for name in ["connectionID", "lang", "cacheVersion", "clientVersion", "configVersion", "contentVersion", "minigameVersion"] {
        if let Some(value) = script.value(html, name).filter(|value| usual.get(name) != Some(value)) {
            server.flashvars.insert(name.to_owned(), value);
        }
    }
    Some(server)
}

/// An address of a page on https, which browsers load by https too.
fn secured(address: &str, page: &Url) -> String {
    match address.strip_prefix("http://") {
        Some(rest) if page.scheme() == "https" => format!("https://{rest}"),
        _ => address.to_owned(),
    }
}

/// The client of an `<object>` and its flashvars.
fn object_client(object: &str, page: &Url) -> Option<(Url, BTreeMap<String, String>)> {
    let (tag, params) = object.split_once('>')?;
    let client = page.join(&attribute(tag, "data")?).ok().filter(|url| url.path().ends_with(".swf"))?;
    let flashvars = params.split("<param").find(|param| attribute(param, "name").is_some_and(|name| name.eq_ignore_ascii_case("flashvars")));
    let flashvars = flashvars.and_then(|param| attribute(param, "value")).unwrap_or_default().replace("&amp;", "&");
    let vars = url::form_urlencoded::parse(flashvars.as_bytes()).map(|(name, value)| (name.into_owned(), secured(&value, page)));
    Some((client, vars.collect()))
}

/// "Club Penguin Zero" of the title "Play Now! | Club Penguin Zero".
fn page_name(html: &str, page: &Url) -> String {
    let title = html.split_once("<title>").and_then(|(_, rest)| rest.split_once("</title>")).map_or("", |(title, _)| title);
    let title = ["- ", "\u{b7}", "\u{2014}"].iter().fold(title.to_owned(), |title, mark| title.replace(mark, "|"));
    let name = title.split('|').map(str::trim).find(|part| !part.is_empty() && !part.ends_with('!'));
    name.or(page.host_str()).unwrap_or_default().replace("&amp;", "&")
}

/// A page's scripts, to read what they set without running them.
#[derive(Clone, Copy)]
struct Script<'a> {
    html: &'a str,
    page: &'a Url,
}

impl Script<'_> {
    /// The value of an object's `key: …` in `object`, a part of the page.
    fn value(self, object: &str, key: &str) -> Option<String> {
        object.match_indices(key).find_map(|(at, _)| {
            if object[..at].ends_with(is_name) {
                return None;
            }
            let value = object[at + key.len()..].trim_start_matches(['"', '\'']).trim_start().strip_prefix(':')?;
            Some(self.sum(value, 0)?.0)
        })
    }

    /// An expression's value and what follows it: `a + b`, or `a === b ? c : d`. `depth` ends
    /// variables that are made of themselves.
    fn sum<'b>(self, text: &'b str, depth: u8) -> Option<(String, &'b str)> {
        let (mut value, mut rest) = self.term(text, depth)?;
        while let Some(more) = rest.strip_prefix('+') {
            let (next, after) = self.term(more, depth)?;
            value += &next;
            rest = after;
        }
        let Some(other) = rest.strip_prefix("===").or(rest.strip_prefix("==")) else { return Some((value, rest)) };
        let (other, rest) = self.term(other, depth)?;
        let (yes, rest) = self.term(rest.strip_prefix('?')?, depth)?;
        let (no, rest) = self.term(rest.strip_prefix(':')?, depth)?;
        Some((if value == other { yes } else { no }, rest))
    }

    /// A string, a template, a number, a part of the page's address or a variable.
    fn term<'b>(self, text: &'b str, depth: u8) -> Option<(String, &'b str)> {
        let text = text.trim_start();
        let first = text.chars().next()?;
        if matches!(first, '"' | '\'' | '`') {
            let (string, rest) = text[1..].split_once(first)?;
            // PHP writes `/` as `\/`.
            let mut pieces = string.split("${");
            let mut value = pieces.next()?.replace("\\/", "/");
            for piece in pieces {
                let (name, after) = piece.split_once('}')?;
                value += &self.name(name.trim(), depth)?;
                value += after;
            }
            return Some((value, rest.trim_start()));
        }
        let end = text.find(|c| !is_name(c) && c != '.').unwrap_or(text.len());
        let (name, rest) = text.split_at(end);
        let value = if first.is_ascii_digit() { name.to_owned() } else { self.name(name, depth)? };
        Some((value, rest.trim_start()))
    }

    fn name(self, name: &str, depth: u8) -> Option<String> {
        if let Some(part) = name.trim_start_matches("window.").trim_start_matches("document.").strip_prefix("location.") {
            let host = self.page.host_str()?;
            let with_port = || self.page.port().map_or(host.to_owned(), |port| format!("{host}:{port}"));
            return match part {
                "host" => Some(with_port()),
                "hostname" => Some(host.to_owned()),
                "origin" => Some(format!("{}://{}", self.page.scheme(), with_port())),
                "protocol" => Some(format!("{}:", self.page.scheme())),
                _ => None,
            };
        }
        if name.is_empty() || depth == 8 {
            return None;
        }
        // Where it is set: `var name =` or `, name =`, not the attribute of a tag.
        self.html.match_indices(name).find_map(|(at, _)| {
            let before = self.html[..at].trim_end();
            let set = [",", ";", "{", "var", "let", "const"].iter().any(|start| before.ends_with(start));
            let value = self.html[at + name.len()..].trim_start().strip_prefix('=').filter(|value| set && !value.starts_with('='))?;
            Some(self.sum(value, depth + 1)?.0)
        })
    }
}

fn is_name(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '$')
}

/// The objects of a list, each up to the next one. The `${` of a template starts none.
fn script_objects(list: &str) -> impl Iterator<Item = &str> {
    let starts: Vec<usize> = list.match_indices('{').map(|(at, _)| at).filter(|&at| !list[..at].ends_with('$')).collect();
    let ends = starts.clone().into_iter().skip(1).chain([list.len()]);
    starts.into_iter().zip(ends.collect::<Vec<_>>()).map(|(start, end)| &list[start..end])
}

/// What is between the brackets of `name = […]` or `name: […]`.
fn script_list<'a>(script: &'a str, name: &str) -> Option<&'a str> {
    script.match_indices(name).find_map(|(at, _)| {
        let rest = script[at + name.len()..].trim_start_matches(['"', '\'']).trim_start();
        let list = rest.strip_prefix(['=', ':'])?.trim_start().strip_prefix('[')?;
        list.split_once(']').map(|(list, _)| list)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &str = r#"<link media="all"><title>Play Now! | Some Penguin</title><div id="turnstile-widget"></div>
        <script>var media = "https://media.example.net/"; jQuery.extend(Drupal.settings, {
        "loadSwf": media + "play\/v2\/client\/club_penguin.swf?clientVersion=21639", "baseUrl": media + "play\/",
        "lang": "ru", "clientVersion": "21639"});
        window.RufflePlayer.config.socketProxy = [
            { host: "1.2.3.4", port: 6112, proxyUrl:
                "wss://example.net:7112/?token=login", },
            { "host": "1.2.3.4", "port": 9875, "proxyUrl": worldUrl }];
        window.RufflePlayer.config.fontSources = ["https://media.example.net/Fonts.swf", "file:///etc/passwd"];</script>"#;

    fn url(url: &str) -> Url {
        Url::parse(url).unwrap()
    }

    #[test]
    fn reads_a_play_page() {
        let server = from_play_page(PAGE, &url("https://play.example.net/")).unwrap();
        assert_eq!(server.name, "Some Penguin");
        assert_eq!(server.media, "https://media.example.net/play/");
        assert_eq!(server.client, None);
        assert_eq!(server.sockets, [("1.2.3.4:6112".to_owned(), "wss://example.net:7112/?token=login".to_owned())].into());
        assert_eq!(server.fonts, ["https://media.example.net/Fonts.swf"]);
        assert_eq!(server.captcha.as_deref(), Some("https://play.example.net/"));
        assert_eq!(server.flashvars, [("lang".to_owned(), "ru".to_owned())].into());
    }

    #[test]
    fn reads_a_page_with_an_object() {
        let html = r#"<title>Old Penguin</title><script>config = {socketProxy: [{host: "a.example", port: 6112, proxyUrl: "wss://a.example/"}]}</script>
            <object id="game" data="https://media.example.net/boots.swf"><param name="menu" value="false">
            <param name="flashvars" value="lang=en&amp;play=http://media.example.net/play/"></object>"#;
        let page = url("https://play.example.net/");
        let server = from_play_page(html, &page).unwrap();
        assert_eq!(server.media, "https://media.example.net/");
        assert_eq!(server.client_url().unwrap().as_str(), "https://media.example.net/boots.swf");
        assert_eq!(server.flashvars().unwrap(), [("lang", "en"), ("play", "https://media.example.net/play/")].map(|(a, b)| (a.to_owned(), b.to_owned())));
        assert!(from_play_page(&html.replace("socketProxy", "other"), &page).is_none());
    }

    #[test]
    fn works_out_what_a_script_sets() {
        let html = r#"<object data="/boots.swf"></object><script>const socketHost=window.location.host,
            wsScheme="https:"===window.location.protocol?"wss":"ws",wsBase=`${wsScheme}://${socketHost}`,loginUrl=`${wsBase}/ws/6112`,loop=loop;
            config={socketProxy:[{host:socketHost,port:6112,proxyUrl:loginUrl},{host:socketHost,port:9875,proxyUrl:`${wsBase}/ws/world`},
            {host:"a"+".example",port:1,proxyUrl:"wss://"+location.hostname+"/x"},{host:loop,port:2,proxyUrl:loginUrl},...more]}</script>"#;
        let sockets = from_play_page(html, &url("https://play.example.net/")).unwrap().sockets;
        let expected = [("a.example:1", "x"), ("play.example.net:6112", "ws/6112"), ("play.example.net:9875", "ws/world")];
        assert_eq!(sockets, expected.map(|(from, to)| (from.to_owned(), format!("wss://play.example.net/{to}"))).into());
    }

    #[test]
    fn other_pages_are_no_servers() {
        let page = url("https://play.example.net/");
        assert!(from_play_page("<title>Hi</title>", &page).is_none());
        assert!(from_play_page(&PAGE.replace("media.example.net", "media1.clubpenguin.com"), &page).is_none());
        assert!(from_play_page(&PAGE.replace("https://media.example.net/", "file:///"), &page).is_none());
    }

    #[test]
    fn looks_for_the_play_page() {
        let pages = |typed| play_pages(&url(typed)).into_iter().map(String::from).collect::<Vec<_>>();
        assert_eq!(pages("https://example.net/"), ["https://example.net/", "https://play.example.net/"]);
        assert_eq!(pages("http://play.example.net/"), ["https://play.example.net/", "http://play.example.net/"]);
        assert_eq!(pages("http://127.0.0.1:8888/"), ["http://127.0.0.1:8888/"]);
    }

    #[test]
    fn cpzero_plays_card_jitsu_snow() {
        let mp = cpzero().mp().unwrap();
        assert_eq!(mp.client, "https://media.cpzero.net/game/mpassets//playclients/r3662/flash_client_base_fp11.swf");
        // A Club Penguin Zero saved before these settings has them too; other servers don't.
        let saved = Server { mp: None, ..cpzero() };
        assert_eq!(saved.mp(), Some(mp.clone()));
        assert_eq!(local_wand().mp(), None);
        let own = Mp { place: "elsewhere".into(), ..mp };
        assert_eq!(Server { mp: Some(own.clone()), ..local_wand() }.mp(), Some(own));
        // Kept and read back.
        let text = serde_json::to_string(&cpzero()).unwrap();
        assert_eq!(serde_json::from_str::<Server>(&text).unwrap().mp, cpzero().mp);
    }

    #[test]
    fn another_page_has_its_own_saves() {
        let client = url("https://media.example.net/play/client.swf");
        let own = save_folder(Some(&url("https://play.example.net/")), &client);
        assert_ne!(own, save_folder(Some(&url("https://evil.example/")), &client));
        assert_ne!(own, save_folder(Some(&url("http://play.example.net/")), &client));
        assert_ne!(own, save_folder(None, &client));
    }
}
