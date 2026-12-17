use crate::app::UserEvent;
use crate::settings::Settings;
use ruffle_core::context::UpdateContext;
use ruffle_core::external::{ExternalInterface, ExternalInterfaceProvider, Value};
use std::sync::{Arc, LazyLock, Mutex};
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
}

impl Bridge {
    pub fn new(
        proxy: EventLoopProxy<UserEvent>,
        page_url: Option<Url>,
        captcha: Option<Url>,
        token: Arc<Mutex<Option<String>>>,
        settings: Arc<Mutex<Settings>>,
    ) -> Self {
        Self { proxy, page_url, captcha, token, settings }
    }

    fn send(&self, event: UserEvent) -> Value {
        let _ = self.proxy.send_event(event);
        Value::Undefined
    }
}

/// Whether glacier's own launcher or in-game UI is calling. The UI shares the stage with the
/// server's movie, whose scripts could call `glacier_` names too, and change settings or the
/// server list. (`GLACIER_SWF` tries out another launcher.)
fn is_own_call(context: &UpdateContext<'_>) -> bool {
    static OWN: LazyLock<Vec<Vec<u8>>> = LazyLock::new(|| {
        let modules = crate::modules::ALL.into_iter().map(|(_, swf)| swf);
        let movies = [crate::LAUNCHER, crate::UI].into_iter().chain(modules);
        movies.filter_map(|swf| Some(ruffle_core::swf::decompress_swf(swf).ok()?.data)).collect()
    });
    OWN.iter().any(|movie| ExternalInterface::called_only_by(context, movie))
        || std::env::var_os("GLACIER_SWF").is_some()
        || std::env::var_os("GLACIER_UI").is_some()
        || std::env::var_os("GLACIER_MODULES").is_some()
}

pub fn is_location(code: &str) -> bool {
    let code = code.strip_suffix(".toString").unwrap_or(code);
    matches!(code, "window.location.href" | "document.location.href" | "top.location.href")
}

impl ExternalInterfaceProvider for Bridge {
    fn call_method(&self, context: &mut UpdateContext<'_>, name: &str, args: &[Value]) -> Value {
        // The console window polls these every second; logging that would fill it.
        // launchMPGame's details hold the player's login token: only their names are logged.
        if name == "launchMPGame" {
            tracing::debug!("ExternalInterface.call({name}, {})", crate::mp::field_names(args.first()));
        } else if name != "glacier_logs" && name != "glacier_log_counts" {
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
        if name.starts_with("glacier_") && !is_own_call(context) {
            tracing::warn!("The game called {name}: ignored");
            return Value::Undefined;
        }
        match (name, args.first()) {
            ("glacier_connect", Some(Value::Number(index))) => {
                self.send(UserEvent::ConnectIndex(*index as usize))
            }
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
            // A module's reach into the game's AVM1 objects.
            ("glacier_avm1", Some(Value::String(op))) => {
                static FIRST: std::sync::Once = std::sync::Once::new();
                FIRST.call_once(|| tracing::info!("a module reaches the game ({op})"));
                ruffle_core::avm1_bridge::call(context, op, &args[1..])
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

    fn on_callback_available(&self, name: &str) {
        match name {
            "glacier_roster" => _ = self.proxy.send_event(UserEvent::PanelReady),
            "glacier_ping" => _ = self.proxy.send_event(UserEvent::PingReady),
            "glacier_stats" => _ = self.proxy.send_event(UserEvent::UiReady),
            _ => {}
        }
    }

    fn get_id(&self) -> Option<String> {
        Some("glacier".into())
    }
}
