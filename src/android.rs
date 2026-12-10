//! glacier as an Android app (see android/): what the system gives it before `run`.

pub mod hint;

use crate::app::UserEvent;
use jni::objects::{JByteArray, JClass, JObject, JString, JValue};
use jni::sys::jint;
use jni::{JNIEnv, JavaVM};
use seaweed_embed::Session;
use seaweed_embed::core::display::Content;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};
use winit::event_loop::EventLoopProxy;
use winit::platform::android::activity::AndroidApp;

static APP: OnceLock<AndroidApp> = OnceLock::new();

pub fn app() -> AndroidApp {
    APP.get().expect("started by android_main").clone()
}

/// Called by NativeActivity's glue on a thread of its own.
#[unsafe(no_mangle)]
fn android_main(app: AndroidApp) {
    if let Some(folder) = app.internal_data_path() {
        crate::paths::set_home(folder);
    }
    // The activity can be made anew in the same process; the event loop can't.
    if APP.set(app).is_err() {
        std::process::exit(0);
    }
    if rustls::crypto::ring::default_provider().install_default().is_err() {
        tracing::warn!("TLS was set up already");
    }
    if let Err(error) = crate::start() {
        eprintln!("glacier stopped: {error:?}");
    }
    // What is left (the movie's sockets, audio) goes with the process.
    std::process::exit(0);
}

/// The certificate authorities the phone trusts (for glacier's HTTP client, media_cache.rs).
pub fn certificates() -> Vec<reqwest::Certificate> {
    let folders = ["/apex/com.android.conscrypt/cacerts", "/system/etc/security/cacerts"];
    let read = |folder: &str| -> Vec<_> {
        let files = std::fs::read_dir(folder).into_iter().flatten().flatten();
        files.filter_map(|file| reqwest::Certificate::from_pem(&std::fs::read(file.path()).ok()?).ok()).collect()
    };
    folders.into_iter().map(read).find(|found| !found.is_empty()).unwrap_or_default()
}

static PROXY: OnceLock<Mutex<EventLoopProxy<UserEvent>>> = OnceLock::new();

/// Where what the activity reports goes.
pub fn listen(proxy: EventLoopProxy<UserEvent>) {
    let _ = PROXY.set(Mutex::new(proxy));
}

fn send(event: UserEvent) {
    if let Some(proxy) = PROXY.get() {
        let _ = proxy.lock().expect("proxy lock").send_event(event);
    }
}

/// Runs `with` on the activity (Main.java); an exception there becomes an error.
fn activity<T>(with: impl FnOnce(&mut JNIEnv, &JObject) -> jni::errors::Result<T>) -> jni::errors::Result<T> {
    let app = app();
    // SAFETY: both pointers are the running app's own and stay valid; the activity is borrowed
    // (JObject doesn't free it).
    let (vm, activity) = unsafe { (JavaVM::from_raw(app.vm_as_ptr().cast())?, JObject::from_raw(app.activity_as_ptr().cast())) };
    let mut env = vm.attach_current_thread()?;
    let done = with(&mut env, &activity);
    if done.is_err() && env.exception_check()? {
        env.exception_describe()?;
        env.exception_clear()?;
    }
    done
}

/// Calls one of the activity's methods that return nothing.
fn call(method: &str, signature: &str, args: impl for<'a> FnOnce(&mut JNIEnv<'a>) -> jni::errors::Result<Vec<jni::objects::JValueOwned<'a>>>) {
    let done = activity(|env, activity| {
        let args = args(env)?;
        let args: Vec<JValue> = args.iter().map(|arg| arg.borrow()).collect();
        env.call_method(activity, method, signature, &args).map(drop)
    });
    if let Err(e) = done {
        tracing::warn!("{method}: {e}");
    }
}

/// Encrypts with a key that never leaves Android's key store.
pub fn protect(data: &[u8]) -> anyhow::Result<Vec<u8>> {
    convert("protect", data)
}

pub fn unprotect(data: &[u8]) -> anyhow::Result<Vec<u8>> {
    convert("unprotect", data)
}

fn convert(method: &str, data: &[u8]) -> anyhow::Result<Vec<u8>> {
    Ok(activity(|env, activity| {
        let data = env.byte_array_from_slice(data)?;
        let converted = env.call_method(activity, method, "([B)[B", &[(&data).into()])?.l()?;
        env.convert_byte_array(JByteArray::from(converted))
    })?)
}

/// The text field that has the focus: its top and bottom in window pixels, and whether it takes a
/// password (`text_focus`).
static TEXT_FIELD_TOP: AtomicI32 = AtomicI32::new(0);
static TEXT_FIELD_BOTTOM: AtomicI32 = AtomicI32::new(0);
static PASSWORD_FOCUSED: AtomicBool = AtomicBool::new(false);
/// A text field had the focus at the last look.
static FOCUSED: AtomicBool = AtomicBool::new(false);

/// Looks at which text field of the movie has the focus (after its input and frames): one that
/// gets it asks for the keyboard (as Flash Player's `softKeyboard` does), as Ruffle's focus
/// tracker told the Ruffle build.
pub fn text_focus(session: &Session) {
    let st = session.player.stage_ref();
    // AS3 movies keep theirs in the stage's properties (stage.focus).
    let focus = match &st.as3 {
        Some(a) => a.stage_props.focus,
        None => st.input.focus.focus,
    };
    let field = focus.and_then(|f| match st.list.live(f).map(|o| &o.content) {
        Some(Content::EditText(text)) => Some((f, text.is_password())),
        _ => None,
    });
    let Some((id, password)) = field else {
        if FOCUSED.swap(false, Relaxed) {
            want_keyboard(false);
        }
        return;
    };
    let bounds = st.bounds_with(id, &st.world_matrix(id)).transformed(&session.stage_to_window());
    TEXT_FIELD_TOP.store(bounds.y_min as i32, Relaxed);
    TEXT_FIELD_BOTTOM.store(bounds.y_max as i32, Relaxed);
    PASSWORD_FOCUSED.store(password, Relaxed);
    if !FOCUSED.swap(true, Relaxed) {
        want_keyboard(true);
    }
}

/// The game has a text field selected, and selected it in this tap.
static WANTED: AtomicBool = AtomicBool::new(false);
static ASKED: AtomicBool = AtomicBool::new(false);
/// A tap this far (window pixels) above or below the field is still on it.
const NEAR: i32 = 20;

/// The keyboard stays open, also without a text field.
static ALWAYS: AtomicBool = AtomicBool::new(false);

/// How the screen is held ("sideways", "upright" or "auto") and whether the keyboard stays open.
pub fn arrange(orientation: &str, keyboard_always: bool) {
    static LAST: Mutex<Option<(String, bool)>> = Mutex::new(None);
    let now = Some((orientation.to_owned(), keyboard_always));
    if std::mem::replace(&mut *LAST.lock().expect("arrange lock"), now.clone()) == now {
        return;
    }
    ALWAYS.store(keyboard_always, Relaxed);
    call("arrange", "(Ljava/lang/String;Z)V", |env| Ok(vec![JObject::from(env.new_string(orientation)?).into(), keyboard_always.into()]));
}

pub fn want_keyboard(wanted: bool) {
    WANTED.store(wanted, Relaxed);
    ASKED.store(wanted, Relaxed);
    if !wanted {
        keyboard(None);
    }
}

/// A tap ended `y` pixels down the window: the keyboard opens for a text field, also one selected
/// before whose keyboard was put away, and closes for a tap elsewhere. `scale`: how much larger
/// than the window the movie is drawn.
pub fn tapped(y: f64, scale: f64) {
    let in_window = |at: &AtomicI32| (f64::from(at.load(Relaxed)) / scale) as i32;
    let (top, bottom) = (in_window(&TEXT_FIELD_TOP), in_window(&TEXT_FIELD_BOTTOM));
    let on_field = (top - NEAR..bottom + NEAR).contains(&(y as i32));
    let open = ASKED.swap(false, Relaxed) || on_field;
    keyboard((WANTED.load(Relaxed) && open).then_some(bottom));
}

/// Opens the keyboard for a field that ends this far down, or closes it.
fn keyboard(at: Option<i32>) {
    static OPEN: AtomicBool = AtomicBool::new(false);
    let always = ALWAYS.load(Relaxed);
    let at = at.or(always.then_some(0));
    if !OPEN.swap(at.is_some(), Relaxed) && at.is_none() && !always {
        return;
    }
    let password = WANTED.load(Relaxed) && PASSWORD_FOCUSED.load(Relaxed);
    call("keyboard", "(ZZI)V", |_| Ok(vec![at.is_some().into(), password.into(), at.unwrap_or(0).into()]));
}

/// Hands the downloaded update to Android's installer.
pub fn install_update() {
    call("installUpdate", "()V", |_| Ok(Vec::new()));
}

pub fn open_link(url: &str) {
    call("openLink", "(Ljava/lang/String;)V", |env| Ok(vec![JObject::from(env.new_string(url)?).into()]));
}

/// Shows a server's page for its sign-in check, which the player solves there; `script` has the
/// page show only that and leaves the result where the activity reads it.
pub fn sign_in(url: &str, script: &str) {
    call("signIn", "(Ljava/lang/String;Ljava/lang/String;)V", |env| {
        Ok(vec![JObject::from(env.new_string(url)?).into(), JObject::from(env.new_string(script)?).into()])
    });
}

#[unsafe(no_mangle)]
extern "system" fn Java_com_qatoqat_glacier_Main_typed(mut env: JNIEnv, _: JClass, back: jint, text: JString) {
    if let Ok(text) = env.get_string(&text) {
        send(UserEvent::Typed(usize::try_from(back).unwrap_or(0), text.into()));
    }
}

/// `token:...` or `error:...`, as from the desktop's helper.
#[unsafe(no_mangle)]
extern "system" fn Java_com_qatoqat_glacier_Main_signedIn(mut env: JNIEnv, _: JClass, result: JString) {
    let Ok(result) = env.get_string(&result).map(String::from) else { return };
    send(UserEvent::Captcha(match result.strip_prefix("token:") {
        Some(token) => Ok(token.to_owned()),
        None => Err(result.trim_start_matches("error:").to_owned()),
    }));
}

/// The screen's refresh rate in millihertz.
static REFRESH_RATE: AtomicU32 = AtomicU32::new(60_000);

pub fn refresh_rate() -> u32 {
    REFRESH_RATE.load(Relaxed)
}

#[unsafe(no_mangle)]
extern "system" fn Java_com_qatoqat_glacier_Main_refreshRate(_: JNIEnv, _: JClass, millihertz: jint) {
    REFRESH_RATE.store(u32::try_from(millihertz).unwrap_or(60_000), Relaxed);
}

#[unsafe(no_mangle)]
extern "system" fn Java_com_qatoqat_glacier_Main_back(_: JNIEnv, _: JClass) {
    send(UserEvent::Back);
}

/// The app's version name (android/build.sh).
static VERSION: OnceLock<String> = OnceLock::new();

pub fn version() -> String {
    VERSION.get().cloned().unwrap_or_default()
}

#[unsafe(no_mangle)]
extern "system" fn Java_com_qatoqat_glacier_Main_version(mut env: JNIEnv, _: JClass, name: JString) {
    if let Ok(name) = env.get_string(&name) {
        let _ = VERSION.set(name.into());
    }
}

/// The app's memory in KiB: its own without graphics, graphics, and shared with other apps.
static MEMORY: [AtomicI32; 3] = [const { AtomicI32::new(0) }; 3];

/// The memory line of the stats, once measured; `parts`: with what it is made of. Has it measured
/// again every few seconds.
pub fn memory(parts: bool) -> Option<String> {
    const EVERY: std::time::Duration = std::time::Duration::from_secs(15);
    static ASKED_AT: Mutex<Option<std::time::Instant>> = Mutex::new(None);
    let mut asked_at = ASKED_AT.lock().expect("memory lock");
    if asked_at.is_none_or(|at| at.elapsed() >= EVERY) {
        *asked_at = Some(std::time::Instant::now());
        call("measureMemory", "()V", |_| Ok(Vec::new()));
    }
    let [own, graphics, shared] = MEMORY.each_ref().map(|kib| kib.load(Relaxed) / 1024);
    let total = format!("{} MiB", own + graphics);
    let detail = format!("{total} ({graphics} of it graphics), and {shared} shared with all apps");
    (own > 0).then_some(if parts { detail } else { total })
}

#[unsafe(no_mangle)]
extern "system" fn Java_com_qatoqat_glacier_Main_memory(_: JNIEnv, _: JClass, own: jint, graphics: jint, shared: jint) {
    for (at, kib) in MEMORY.iter().zip([own, graphics, shared]) {
        at.store(kib, Relaxed);
    }
}

/// Test builds: opens the movie at this address with detailed stats, or "redraws on"/"redraws off".
#[cfg(feature = "tour")]
#[unsafe(no_mangle)]
extern "system" fn Java_com_qatoqat_glacier_Main_tour(mut env: JNIEnv, _: JClass, what: JString) {
    if let Ok(what) = env.get_string(&what) {
        send(UserEvent::Tour(what.into()));
    }
}
