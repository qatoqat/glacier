//! Native stand-in for the Disney Friends web panel. The client's `buddies.swf` forwards the
//! game server's buddy packets to `Disney.Friends.…roster.<method>(args)`; this module keeps
//! that roster, tells the game what the panel would have told it, and builds the data the
//! buddy panel SWF shows. Ids are the server's player ids (the panel calls them "swid").
//! Shared with the web page (web/page).

use ruffle_core::external::Value;
use std::collections::{BTreeMap, HashMap};

const LAND: &str = "disney:land:clubpenguin";

pub struct Friend {
    pub name: String,
    pub online: bool,
    pub world: String,
    pub room: String,
    pub best: bool,
}

#[derive(Default)]
pub struct Friends {
    friends: BTreeMap<String, Friend>,
    pending: Vec<(String, String)>,
    ignored: BTreeMap<String, String>,
    best_enabled: bool,
    pub rooms: HashMap<String, String>,
    pub avatar_base: String,
    /// The server's worlds (from its servers.xml), and the id of the one being played on.
    pub worlds: Vec<World>,
    here: Option<String>,
    /// The web panel's own icons (name → base64 PNG) from the server's content/images.jsonp,
    /// for glacier's panel to show the same ones.
    pub images: Vec<(String, String)>,
    /// Notices for glacier's UI, as the web panel shows above the friends button: a request, a
    /// new friend, a friend online ({kind, id, name, avatar}); the UI merges several of a kind.
    notices: Vec<Value>,
    /// Whether the buddy panel is open.
    open: bool,
}

/// A game world: `<server id name address port>` in servers.xml.
#[derive(Clone)]
pub struct World {
    pub id: String,
    pub name: String,
    pub address: String,
    pub port: u16,
}

/// An event for the game's `friendsEventHandler(name, args)` callback.
pub type GameEvent = (&'static str, Vec<Value>);

/// A call into the movie: one of the client's or glacier's UI's callbacks and its arguments.
pub type Call = (&'static str, Vec<Value>);

fn event_calls(events: Vec<GameEvent>) -> Vec<Call> {
    let call = |(name, args): GameEvent| ("friendsEventHandler", vec![Value::String(name.into()), Value::List(args)]);
    events.into_iter().map(call).collect()
}

fn text(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Number(n) => format!("{n}"),
        Value::Bool(b) => b.to_string(),
        _ => String::new(),
    }
}

fn list(value: Option<&Value>) -> Vec<String> {
    match value {
        Some(Value::List(items)) => items.iter().map(text).collect(),
        Some(other) => vec![text(other)],
        None => Vec::new(),
    }
}

fn object(pairs: Vec<(&str, Value)>) -> Value {
    Value::Object(pairs.into_iter().map(|(k, v)| (k.to_owned(), v)).collect())
}

impl Friends {
    pub fn clear(&mut self) {
        let rooms = std::mem::take(&mut self.rooms);
        let avatar_base = std::mem::take(&mut self.avatar_base);
        let worlds = std::mem::take(&mut self.worlds);
        let images = std::mem::take(&mut self.images);
        *self = Self { rooms, avatar_base, worlds, images, ..Self::default() };
    }

    /// The roster, for the buddy panel in glacier's UI (on the client's stage).
    pub fn refresh(&self) -> Call {
        ("glacier_roster", vec![self.panel_data()])
    }

    /// What the buddy panel needs once it is ready.
    pub fn panel_ready(&self) -> Vec<Call> {
        let images = self.images.iter().map(|(k, v)| (k.clone(), Value::String(v.clone()))).collect();
        vec![("glacier_friend_images", vec![Value::Object(images)]), self.refresh()]
    }

    fn show_panel(&mut self, show: bool) -> Vec<Call> {
        self.open = show;
        let mut calls = vec![("glacier_buddies", vec![Value::Bool(show)])];
        if show {
            calls.push(self.refresh());
        }
        calls
    }

    /// The client's calls to the Disney Friends page API, answered natively.
    pub fn disney(&mut self, name: &str, args: &[Value]) -> Vec<Call> {
        let call = name.strip_prefix("Disney.Friends.").unwrap_or(name);
        if let Some(method) = call.strip_prefix("activeConnection.user.roster.") {
            let mut calls = event_calls(self.roster(method, args));
            calls.extend(self.take_notices().into_iter().map(|notice| ("glacier_notice", vec![notice])));
            calls.push(self.refresh());
            return calls;
        }
        match call {
            "API.connect" => {
                let sid = Value::Object([("sid".to_owned(), Value::String("sid".into()))].into());
                event_calls(vec![("connected", vec![sid])])
            }
            "API.toggle" => {
                let show = match args.first() {
                    Some(Value::Number(mode)) if *mode >= 0.0 => *mode != 0.0,
                    _ => !self.open,
                };
                self.show_panel(show)
            }
            "API.disconnect" => self.show_panel(false),
            // The client's toolbar and news/mail buttons came or went: the stats sit beside them.
            "API.hudVisibilityChanged" => {
                let shown = matches!(args.first(), Some(Value::Bool(true)));
                vec![("glacier_hud", vec![Value::Bool(shown)])]
            }
            "API.foundPlayer" => vec![("glacier_found", vec![self.found(args)])],
            "activeUser.settings.settingRequestResultHandler" => {
                self.settings(args);
                vec![self.refresh()]
            }
            _ => {
                tracing::debug!("{name}({args:?})");
                Vec::new()
            }
        }
    }

    /// A click in the buddy panel or on a notice.
    pub fn buddy(&mut self, action: &str, id: String) -> Vec<Call> {
        let id_value = || vec![Value::String(id.clone())];
        let mut calls = match action {
            "close" => {
                self.open = false;
                Vec::new()
            }
            // A notice above the friends button was clicked.
            "open" => return self.show_panel(true),
            "card" => event_calls(vec![("showPlayerCard", id_value())]),
            // A name typed in the panel's search; the client answers with API.foundPlayer.
            "find" => return event_calls(vec![("findPlayer", id_value())]),
            "request" => return vec![("sendBuddyRequest", id_value())],
            "accept" | "deny" => {
                let callback = if action == "accept" { "sendAcceptBuddyRequest" } else { "sendRejectBuddyRequest" };
                self.accepted_or_rejected(&id);
                vec![(callback, id_value())]
            }
            "best" => {
                self.toggle_best(&id);
                vec![("sendToggleBestFriend", id_value())]
            }
            _ => Vec::new(),
        };
        calls.push(self.refresh());
        calls
    }

    /// The notices since the last call.
    fn take_notices(&mut self) -> Vec<Value> {
        std::mem::take(&mut self.notices)
    }

    fn notice(&mut self, kind: &str, id: &str, name: &str) {
        self.notices.push(object(vec![
            ("kind", Value::String(kind.into())),
            ("id", Value::String(id.into())),
            ("name", Value::String(name.into())),
            ("avatar", Value::String(self.avatar(id))),
        ]));
    }

    /// Notes the world whose address the client connected to; returns whether that changed.
    pub fn joined(&mut self, host: &str, port: u16) -> bool {
        let Some(world) = self.worlds.iter().find(|w| w.port == port && w.address.eq_ignore_ascii_case(host)) else {
            return false;
        };
        let changed = self.here.as_deref() != Some(&world.id);
        self.here = Some(world.id.clone());
        changed
    }

    fn item(&self, id: &str) -> Value {
        let friend = &self.friends[id];
        let location = object(vec![
            ("land", Value::String(LAND.into())),
            ("world", Value::String(friend.world.clone())),
            ("room", Value::String(friend.room.clone())),
        ]);
        let presence = object(vec![
            ("id", Value::String(id.into())),
            ("status", Value::String(if friend.online { "online" } else { "offline" }.into())),
            ("mobile", Value::Bool(false)),
            ("location", location),
        ]);
        object(vec![
            ("swid", Value::String(id.into())),
            ("name", Value::String(friend.name.clone())),
            ("safeChatName", Value::String(friend.name.clone())),
            ("groups", Value::List(Vec::new())),
            ("jumpAvailable", Value::Bool(false)),
            ("presence", presence),
        ])
    }

    fn all(&self) -> GameEvent {
        let map = self.friends.keys().map(|id| (id.clone(), self.item(id))).collect();
        ("friendsUpdate", vec![Value::Object(map)])
    }

    fn add(&mut self, id: &str, name: &str, online: bool) {
        let friend = self.friends.entry(id.into()).or_insert_with(|| Friend {
            name: name.into(),
            online,
            world: String::new(),
            room: String::new(),
            best: false,
        });
        friend.name = name.into();
        friend.online = online;
    }

    /// Applies `Disney.Friends.activeConnection.user.roster.<method>(args)`.
    fn roster(&mut self, method: &str, args: &[Value]) -> Vec<GameEvent> {
        tracing::debug!("roster.{method}({args:?})");
        let first = list(args.first());
        let removing = matches!(args.get(1), Some(Value::Bool(false)));
        match method {
            "populateRoster" => {
                for entry in &first {
                    let mut parts = entry.split('|');
                    let (Some(id), Some(name)) = (parts.next(), parts.next()) else { continue };
                    let online = parts.next() == Some("1");
                    let known = self.friends.get(id).is_some_and(|f| f.online);
                    self.add(id, name, online);
                    // Online when the roster arrives (entering the game): one notice merges them.
                    if online && !known {
                        self.notice("online", id, name);
                    }
                }
                vec![self.all()]
            }
            "populatePending" => {
                self.pending = first.iter().filter_map(|e| e.split_once('|')).map(|(i, n)| (i.into(), n.into())).collect();
                Vec::new()
            }
            "populateBestFriends" => {
                for id in &first {
                    if let Some(friend) = self.friends.get_mut(id) {
                        friend.best = true;
                    }
                }
                Vec::new()
            }
            "populateIgnored" => {
                self.ignored = first.iter().filter_map(|e| e.split_once('|')).map(|(i, n)| (i.into(), n.into())).collect();
                vec![self.ignored_event()]
            }
            "buddyRequestHandler" => {
                if let [id, name, ..] = first.as_slice()
                    && !self.pending.iter().any(|(p, _)| p == id)
                {
                    self.pending.push((id.clone(), name.clone()));
                    self.notice("request", id, name);
                }
                Vec::new()
            }
            "rosterUpdateHandler" if removing => {
                self.friends.remove(&first[0]);
                vec![("friendsRemove", vec![Value::String(first[0].clone())])]
            }
            "rosterUpdateHandler" => {
                let [id, name, rest @ ..] = first.as_slice() else { return Vec::new() };
                self.pending.retain(|(p, _)| p != id);
                let new = !self.friends.contains_key(id);
                self.add(id, name, rest.first().is_some_and(|o| o == "1"));
                if new {
                    self.notice("accepted", id, name);
                }
                vec![("friendsNew", vec![self.item(id)])]
            }
            "friendOnline" => {
                let [id, world, room, ..] = first.as_slice() else { return Vec::new() };
                let Some(friend) = self.friends.get_mut(id) else { return Vec::new() };
                let came_online = (!friend.online).then(|| friend.name.clone());
                friend.online = true;
                friend.world = world.clone();
                friend.room = room.clone();
                if let Some(name) = came_online {
                    self.notice("online", id, &name);
                }
                vec![("friendsUpdate", vec![self.item(id)])]
            }
            "friendOffline" => {
                let Some(friend) = self.friends.get_mut(&first[0]) else { return Vec::new() };
                friend.online = false;
                friend.room.clear();
                vec![("friendsUpdate", vec![self.item(&first[0])])]
            }
            "ignoreUpdateHandler" if removing => {
                self.ignored.remove(&first[0]);
                vec![self.ignored_event()]
            }
            "ignoreUpdateHandler" => {
                if let [id, name, ..] = first.as_slice() {
                    self.ignored.insert(id.clone(), name.clone());
                }
                vec![self.ignored_event()]
            }
            _ => {
                tracing::debug!("Friends roster.{method}({args:?}) not handled");
                Vec::new()
            }
        }
    }

    /// `Disney.Friends.activeUser.settings.settingRequestResultHandler([bc, na, fe, be])`.
    fn settings(&mut self, args: &[Value]) {
        self.best_enabled = list(args.first()).get(3).is_some_and(|be| be == "1");
    }

    fn ignored_event(&self) -> GameEvent {
        let map = self
            .ignored
            .iter()
            .map(|(id, name)| {
                let entry = object(vec![
                    ("swid", Value::String(id.clone())),
                    ("name", Value::String(name.clone())),
                    ("safeChatName", Value::String(name.clone())),
                ]);
                (id.clone(), entry)
            })
            .collect();
        ("ignoredUpdate", vec![Value::Object(map)])
    }

    fn accepted_or_rejected(&mut self, id: &str) {
        self.pending.retain(|(p, _)| p != id);
    }

    fn toggle_best(&mut self, id: &str) {
        if let Some(friend) = self.friends.get_mut(id) {
            friend.best = !friend.best;
        }
    }

    /// What the buddy panel shows, sorted the way the web panel sorted: best and online first.
    fn panel_data(&self) -> Value {
        let mut ids: Vec<&String> = self.friends.keys().collect();
        ids.sort_by_key(|id| {
            let f = &self.friends[*id];
            (!f.online, !f.best, f.name.to_lowercase())
        });
        let friends = ids
            .into_iter()
            .map(|id| {
                let f = &self.friends[id];
                let elsewhere = self.here.as_ref().is_some_and(|here| !f.world.is_empty() && f.world != *here);
                let room = if !f.online {
                    String::new()
                } else if elsewhere {
                    // Their room isn't reachable from this world, so say which world they're on.
                    let name = self.worlds.iter().find(|w| w.id == f.world).map_or(f.world.as_str(), |w| &w.name);
                    format!("on {name}")
                } else if f.room.parse::<i64>().is_ok_and(|r| r >= 1000) {
                    "In an igloo".into()
                } else {
                    self.rooms.get(&f.room).cloned().unwrap_or_default()
                };
                object(vec![
                    ("id", Value::String(id.clone())),
                    ("name", Value::String(f.name.clone())),
                    ("online", Value::Bool(f.online)),
                    ("room", Value::String(room)),
                    ("best", Value::Bool(f.best)),
                    ("avatar", Value::String(self.avatar(id))),
                ])
            })
            .collect();
        let pending = self
            .pending
            .iter()
            .map(|(id, name)| {
                object(vec![
                    ("id", Value::String(id.clone())),
                    ("name", Value::String(name.clone())),
                    ("avatar", Value::String(self.avatar(id))),
                ])
            })
            .collect();
        object(vec![
            ("friends", Value::List(friends)),
            ("pending", Value::List(pending)),
            ("bestEnabled", Value::Bool(self.best_enabled)),
        ])
    }

    /// The client's answer to a name search (`API.foundPlayer`), for the panel: `status` is
    /// found, friend (already on the list) or missing.
    fn found(&self, args: &[Value]) -> Value {
        let Some(Value::Object(player)) = args.first() else {
            return object(vec![("status", Value::String("missing".into()))]);
        };
        let field = |key: &str| player.get(key).map(text).unwrap_or_default();
        let (id, swid, name) = (field("playerId"), field("swid"), field("name"));
        let status = if id.parse::<f64>().is_ok_and(|n| n > 0.0) {
            if self.friends.contains_key(&id) || self.friends.contains_key(&swid) { "friend" } else { "found" }
        } else {
            "missing"
        };
        object(vec![
            ("status", Value::String(status.into())),
            ("id", Value::String(id.clone())),
            ("swid", Value::String(swid)),
            ("name", Value::String(name)),
            ("avatar", Value::String(self.avatar(&id))),
        ])
    }

    fn avatar(&self, id: &str) -> String {
        format!("{}avatar/{id}/cp?size=300&language=en&photo=true&bypassPlayerSettingCache=false", self.avatar_base)
    }
}

/// `cp_rooms({...})` → room id → display name.
pub fn parse_rooms(jsonp: &str) -> HashMap<String, String> {
    let body = jsonp.trim().trim_start_matches("cp_rooms(").trim_end_matches(';').trim_end_matches(')');
    let Ok(serde_json::Value::Object(rooms)) = serde_json::from_str::<serde_json::Value>(body) else {
        return HashMap::new();
    };
    rooms
        .into_iter()
        .filter_map(|(id, room)| {
            let name = room.get("display_name").or_else(|| room.get("name"))?.as_str()?.to_owned();
            Some((id, name))
        })
        .collect()
}

/// The icons glacier's panel uses from the web panel's `imagesData({...})`, by file name.
pub fn parse_images(jsonp: &str) -> Vec<(String, String)> {
    const WANTED: [&str; 4] =
        ["D_F_BestFriendIcon48.png", "D_F_StarIconOn.png", "D_F_StarIconOff.png", "D_F_PenguinOn60.png"];
    let body = jsonp.trim().trim_start_matches('\u{feff}').trim_start_matches("imagesData(");
    let body = body.trim_end().trim_end_matches(';').trim_end_matches(')');
    let Ok(serde_json::Value::Object(images)) = serde_json::from_str::<serde_json::Value>(body) else {
        return Vec::new();
    };
    images
        .values()
        .filter_map(|image| {
            let name = image.get("u")?.as_str()?.rsplit('/').next()?;
            let data = image.get("d")?.as_str()?;
            WANTED.contains(&name).then(|| (name.trim_end_matches(".png").to_owned(), data.to_owned()))
        })
        .collect()
}

/// The worlds a servers.xml lists: each `<server id="…" name="…" address="…" port="…">`.
pub fn parse_worlds(xml: &str) -> Vec<World> {
    let attribute = |tag: &str, name: &str| -> Option<String> {
        let start = tag.find(&format!(" {name}=\""))? + name.len() + 3;
        Some(tag[start..].split('"').next()?.to_owned())
    };
    xml.split("<server ")
        .skip(1)
        .filter_map(|rest| {
            let tag = rest.split('>').next()?;
            let tag = format!(" {tag}");
            Some(World {
                id: attribute(&tag, "id")?,
                name: attribute(&tag, "name")?,
                address: attribute(&tag, "address")?,
                port: attribute(&tag, "port")?.parse().ok()?,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worlds_and_where_friends_are() {
        let xml = r#"<servers><environment name="live"><login address="server.cpzero.net" port="6112" />
            <language locale="en"><server id="3100" name="Sub Zero" safe="false" address="server.cpzero.net" port="9875" /></language>
            <language locale="es"><server id="3101" name="Glaciar" safe="false" address="server.cpzero.net" port="9876" /></language>
            </environment></servers>"#;
        let mut friends = Friends { worlds: parse_worlds(xml), ..Friends::default() };
        assert_eq!(friends.worlds.len(), 2);
        assert_eq!((friends.worlds[1].name.as_str(), friends.worlds[1].port), ("Glaciar", 9876));
        assert!(!friends.joined("server.cpzero.net", 6112));
        assert!(friends.joined("server.cpzero.net", 9875));
        friends.rooms.insert("120".into(), "the Night Club".into());
        friends.add("1", "near", true);
        friends.add("2", "far", true);
        for (id, world) in [("1", "3100"), ("2", "3101")] {
            let f = friends.friends.get_mut(id).unwrap();
            (f.world, f.room) = (world.into(), "120".into());
        }
        let Value::Object(data) = friends.panel_data() else { panic!() };
        let Some(Value::List(list)) = data.get("friends") else { panic!() };
        let room = |i: usize| match &list[i] {
            Value::Object(f) => f.get("room").cloned(),
            _ => None,
        };
        assert_eq!(room(0), Some(Value::String("on Glaciar".into())));
        assert_eq!(room(1), Some(Value::String("the Night Club".into())));
    }
}

#[cfg(test)]
mod image_tests {
    #[test]
    fn picks_the_panel_icons() {
        let jsonp = "\u{feff}imagesData({\n\"2\" : {\n    \"u\": \"images/D_F_headerArrowDn.png\",\n    \"d\": \"AAA\"\n},\n\"41\" : {\"u\": \"images/D_F_BestFriendIcon48.png\", \"d\": \"BBB\"}\n});";
        assert_eq!(super::parse_images(jsonp), vec![("D_F_BestFriendIcon48".to_owned(), "BBB".to_owned())]);
    }
}
