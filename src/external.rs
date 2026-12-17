use crate::app::UserEvent;
use crate::engine::Value;
use crate::settings::Settings;
use seaweed_embed::{Caller, Embedder, ExternalCx};
use std::sync::{Arc, Mutex};
use url::Url;
use winit::event_loop::EventLoopProxy;

/// ExternalInterface calls from the movie, answered the way the server's own page would.
/// The launcher calls `glacier_connect` (server index or typed address), `glacier_edit` and `glacier_forget`;
/// the in-game UI reads `glacier_settings` and changes one with `glacier_set(key, value)`.
pub struct Bridge {
    proxy: EventLoopProxy<UserEvent>,
    page_url: Option<Url>,
    captcha: Option<Url>,
    token: Arc<Mutex<Option<String>>>,
    settings: Arc<Mutex<Settings>>,
    /// The root movie is glacier's own (the launcher), so its code may call `glacier_` names.
    own_root: bool,
    /// Where the movie's requests go, for navigations that leave the page.
    routes: Option<Arc<crate::navigator::Routes>>,
}

impl Bridge {
    pub fn new(
        proxy: EventLoopProxy<UserEvent>,
        page_url: Option<Url>,
        captcha: Option<Url>,
        token: Arc<Mutex<Option<String>>>,
        settings: Arc<Mutex<Settings>>,
    ) -> Self {
        Self { proxy, own_root: page_url.is_none(), page_url, captcha, token, settings, routes: None }
    }

    fn send(&self, event: UserEvent) -> Value {
        let _ = self.proxy.send_event(event);
        Value::Undefined
    }

    /// Whether glacier's own launcher, in-game UI or modules are calling. The UI shares the
    /// stage with the server's movie, whose scripts could call `glacier_` names too, and change
    /// settings or the server list. (`GLACIER_SWF` tries out another launcher.)
    fn is_own_call(&self, caller: &Caller) -> bool {
        caller.module.is_some()
            || (self.own_root && !caller.avm1)
            || std::env::var_os("GLACIER_SWF").is_some()
            || std::env::var_os("GLACIER_UI").is_some()
            || std::env::var_os("GLACIER_MODULES").is_some()
    }
}

impl crate::player::Host for Bridge {
    fn with_routes(self, routes: Arc<crate::navigator::Routes>) -> Self {
        Self { routes: Some(routes), ..self }
    }
}

pub fn is_location(code: &str) -> bool {
    let code = code.strip_suffix(".toString").unwrap_or(code);
    matches!(code, "window.location.href" | "document.location.href" | "top.location.href")
}

impl Embedder for Bridge {
    fn external_call(&mut self, cx: &mut ExternalCx<'_>, name: &str, args: &[Value]) -> Value {
        // The console window polls these every second; logging that would fill it.
        if name != "glacier_logs" && name != "glacier_log_counts" {
            tracing::debug!("ExternalInterface.call({name}, {args:?})");
        }
        let asks_location = is_location(name)
            || (name == "eval" && matches!(args.first(), Some(Value::String(code)) if is_location(code)));
        if asks_location && let Some(url) = &self.page_url {
            return Value::String(url.to_string());
        }
        // The client's Disney Friends bridge only talks to a page whose API answers toString.
        if name == "Disney.Friends.API.toString" {
            return Value::String("[object Object]".into());
        }
        if name.starts_with("Disney.") {
            return self.send(UserEvent::Disney(name.to_owned(), args.to_vec()));
        }
        if name.ends_with("location.search.substring") {
            let query = self.page_url.as_ref().and_then(|u| u.query()).unwrap_or_default();
            return Value::String(query.to_owned());
        }
        if name.starts_with("glacier_") && !self.is_own_call(&cx.caller) {
            tracing::warn!("The game called {name}: ignored");
            return Value::Undefined;
        }
        match (name, args.first()) {
            ("glacier_connect", Some(Value::Number(index))) => self.send(UserEvent::ConnectIndex(*index as usize)),
            ("glacier_connect", Some(Value::String(typed))) => {
                let name = match args.get(1) {
                    Some(Value::String(name)) => name.clone(),
                    _ => String::new(),
                };
                self.send(UserEvent::ConnectTyped(typed.clone(), name))
            }
            ("glacier_forget", Some(Value::Number(index))) => self.send(UserEvent::Forget(*index as usize)),
            ("glacier_edit", Some(Value::Number(index))) => {
                let text = |i: usize| match args.get(i) {
                    Some(Value::String(s)) => s.clone(),
                    _ => String::new(),
                };
                self.send(UserEvent::Edit(*index as usize, text(1), text(2)))
            }
            ("glacier_buddy", Some(Value::String(action))) => {
                let id = match args.get(1) {
                    Some(Value::String(id)) => id.clone(),
                    _ => String::new(),
                };
                self.send(UserEvent::Buddy(action.clone(), id))
            }
            ("triggerCaptcha" | "grecaptchaSubmit", _) if self.captcha.is_some() => {
                self.send(UserEvent::CaptchaNeeded(self.captcha.clone().expect("checked")))
            }
            ("getCaptchaToken", _) => match self.token.lock().expect("token lock").clone() {
                Some(token) => Value::String(token),
                None => Value::Null,
            },
            ("isRuffle", _) => Value::Bool(true),
            // A multiplayer game (Card-Jitsu Snow): the page sends the client back without details.
            ("launchMPGame", Some(details)) if !matches!(details, Value::Undefined | Value::Null) && !matches!(details, Value::String(s) if s.trim().is_empty()) => {
                self.send(UserEvent::LaunchMp(details.clone()))
            }
            ("launchMPGame", _) => self.send(UserEvent::ReturnToCp(None)),
            // A module's reach into the game's AVM1 display objects (seaweed's avm1_view).
            ("glacier_avm1", Some(Value::String(op))) => {
                static FIRST: std::sync::Once = std::sync::Once::new();
                FIRST.call_once(|| tracing::info!("a module reaches the game ({op})"));
                cx.avm1_view(op, &args[1..])
            }
            ("glacier_menu", Some(Value::String(choice))) => self.send(UserEvent::Menu(choice.clone())),
            ("glacier_update", _) => self.send(UserEvent::InstallUpdate),
            ("glacier_lock_toggle", _) => self.send(UserEvent::LockToggle),
            ("glacier_lock_area", _) => {
                let n = |i: usize| match args.get(i) {
                    Some(Value::Number(n)) => *n,
                    _ => 0.0,
                };
                self.send(UserEvent::LockArea([n(0), n(1), n(2), n(3)]))
            }
            ("glacier_logs", filter) => {
                let filter = match filter {
                    Some(Value::String(f)) => f.as_str(),
                    _ => "all",
                };
                let entries = crate::logs::recent(filter, 300).into_iter();
                Value::List(entries.map(|e| Value::List(e.into_iter().map(Value::String).collect())).collect())
            }
            ("glacier_log_counts", _) => {
                let (errors, warnings) = crate::logs::counts();
                Value::Object(std::collections::BTreeMap::from([
                    ("error".to_owned(), Value::Number(errors as f64)),
                    ("warn".to_owned(), Value::Number(warnings as f64)),
                ]))
            }
            ("glacier_settings", _) => {
                let mut settings = self.settings.lock().expect("settings lock").to_value();
                if let Value::Object(map) = &mut settings {
                    map.insert("release".to_owned(), Value::Bool(crate::update::is_release()));
                    map.insert("cache_size".to_owned(), Value::Number(crate::media_cache::size() as f64));
                }
                settings
            }
            ("glacier_clear_cache", _) => Value::Number(crate::media_cache::clear() as f64),
            ("glacier_set", Some(Value::String(key))) => {
                let value = args.get(1).unwrap_or(&Value::Undefined);
                if self.settings.lock().expect("settings lock").set(key, value) {
                    self.send(UserEvent::SettingsChanged);
                }
                Value::Undefined
            }
            _ => Value::Undefined,
        }
    }

    fn callback_added(&mut self, name: &str) {
        match name {
            "glacier_roster" => _ = self.proxy.send_event(UserEvent::PanelReady),
            "glacier_ping" => _ = self.proxy.send_event(UserEvent::PingReady),
            "glacier_stats" => _ = self.proxy.send_event(UserEvent::UiReady),
            _ => {}
        }
    }

    fn object_id(&self) -> Option<String> {
        Some("glacier".into())
    }

    /// When a server's client navigates its page away (a reload, or "Learn More" after a
    /// disconnect), glacier reloads that client instead, back at its start screen; other
    /// pages open in the browser.
    fn navigate(&mut self, url: &str, target: &str, _post: Option<&str>) {
        tracing::info!("navigate to {url} ({target})");
        if let Some(routes) = &self.routes {
            if routes.leaves_page(url, target) {
                let _ = self.proxy.send_event(UserEvent::Reload);
                return;
            }
            if let Some(url) = routes.resolve(url).filter(|u| matches!(u.scheme(), "http" | "https")) {
                let _ = self.proxy.send_event(UserEvent::OpenLink(url));
            }
            return;
        }
        if let Ok(url) = Url::parse(url)
            && matches!(url.scheme(), "http" | "https")
        {
            let _ = self.proxy.send_event(UserEvent::OpenLink(url));
        }
    }
}
