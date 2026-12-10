//! What the games save, kept in the browser encrypted: it includes the password of "Remember my
//! password", which the client only scrambles. The key is one the browser made and lets this
//! site's pages use but not read, in its database (IndexedDB). So the password isn't lying about
//! readable, but other pages of the same site could still have it decrypted (see the README).

use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use js_sys::{Array, Object, Promise, Reflect, Uint8Array};
use seaweed_embed::Storage;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;
use web_sys::{CryptoKey, IdbDatabase, IdbOpenDbRequest, IdbRequest, IdbTransactionMode, SubtleCrypto};

/// The database, and the store in it and the name in that of the key.
const DATABASE: &str = "glacier";
const STORE: &str = "keys";
const KEY: &str = "saves";
const NONCE: usize = 12;

/// The saves of one server.
pub struct Saves(Rc<Shared>);

struct Shared {
    /// The name of the server's folder (`server::save_folder`), which is part of what's signed.
    folder: String,
    key: CryptoKey,
    files: RefCell<BTreeMap<String, Vec<u8>>>,
    /// Counts changes, so that of two being encrypted the later one stays.
    changes: Cell<u32>,
}

fn crypto() -> Result<SubtleCrypto, JsValue> {
    // Only there on https and on the visitor's own computer.
    let crypto = web_sys::window().ok_or("no window")?.crypto()?.subtle();
    if crypto.is_undefined() { Err("no encryption here".into()) } else { Ok(crypto) }
}

async fn done(request: &IdbRequest) -> Result<JsValue, JsValue> {
    let wait = Promise::new(&mut |resolve, reject| {
        request.set_onsuccess(Some(&resolve));
        request.set_onerror(Some(&reject));
    });
    JsFuture::from(wait).await?;
    request.result()
}

async fn database() -> Result<IdbDatabase, JsValue> {
    let factory = web_sys::window().ok_or("no window")?.indexed_db()?.ok_or("no database")?;
    let open: IdbOpenDbRequest = factory.open_with_u32(DATABASE, 1)?;
    let request = open.clone();
    let upgrade = Closure::once_into_js(move || {
        let database: Result<IdbDatabase, _> = request.result().and_then(|database| database.dyn_into());
        if let Ok(database) = database {
            let _ = database.create_object_store(STORE);
        }
    });
    open.set_onupgradeneeded(Some(upgrade.unchecked_ref()));
    done(&open).await?.dyn_into()
}

async fn key() -> Result<CryptoKey, JsValue> {
    let database = database().await?;
    let store = |mode| database.transaction_with_str_and_mode(STORE, mode)?.object_store(STORE);
    let find = async || -> Result<Option<CryptoKey>, JsValue> {
        Ok(done(&store(IdbTransactionMode::Readonly)?.get(&KEY.into())?).await?.dyn_into().ok())
    };
    let mut key = find().await?;
    if key.is_none() {
        let kind = Object::new();
        Reflect::set(&kind, &"name".into(), &"AES-GCM".into())?;
        Reflect::set(&kind, &"length".into(), &256.into())?;
        let uses = Array::of2(&"encrypt".into(), &"decrypt".into());
        let new = JsFuture::from(crypto()?.generate_key_with_object(&kind, false, &uses)?).await?;
        // Another tab may have been first: `add` fails then, and its key counts.
        let _ = done(&store(IdbTransactionMode::Readwrite)?.add_with_key(&new, &KEY.into())?).await;
        key = find().await?;
    }
    database.close();
    key.ok_or_else(|| "the key wasn't kept".into())
}

fn parameters(nonce: &[u8], folder: &str) -> Result<Object, JsValue> {
    let parameters = Object::new();
    Reflect::set(&parameters, &"name".into(), &"AES-GCM".into())?;
    Reflect::set(&parameters, &"iv".into(), &Uint8Array::from(nonce))?;
    Reflect::set(&parameters, &"additionalData".into(), &Uint8Array::from(folder.as_bytes()))?;
    Ok(parameters)
}

/// The encrypted files' place in the browser's storage.
fn item(folder: &str) -> String {
    format!("glacier.saved.{folder}")
}

/// Where they were before they were encrypted: a file each.
fn plain_files(folder: &str) -> Vec<String> {
    let Some(storage) = crate::storage() else { return Vec::new() };
    let names = (0..storage.length().unwrap_or(0)).filter_map(|i| storage.key(i).ok()?);
    names.filter(|name| name.starts_with(&format!("glacier.saves/{folder}/"))).collect()
}

async fn decrypt(key: &CryptoKey, folder: &str, data: &str) -> Result<BTreeMap<String, Vec<u8>>, JsValue> {
    let data = BASE64_STANDARD.decode(data).map_err(|e| e.to_string())?;
    let (nonce, sealed) = data.split_at_checked(NONCE).ok_or("too short")?;
    let sealed = Uint8Array::from(sealed);
    let files = crypto()?.decrypt_with_object_and_buffer_source(&parameters(nonce, folder)?, key, &sealed)?;
    let files = Uint8Array::new(&JsFuture::from(files).await?).to_vec();
    serde_json::from_slice(&files).map_err(|e| e.to_string().into())
}

impl Saves {
    pub async fn open(folder: String) -> Result<Self, JsValue> {
        let key = key().await?;
        let storage = crate::storage().ok_or("no storage")?;
        let mut files = BTreeMap::new();
        if let Some(data) = storage.get_item(&item(&folder))? {
            match decrypt(&key, &folder, &data).await {
                Ok(saved) => files = saved,
                Err(e) => tracing::warn!("What {folder} saved can't be read: {e:?}"),
            }
        }
        let plain = plain_files(&folder);
        for name in &plain {
            let data = storage.get_item(name)?.and_then(|data| BASE64_STANDARD.decode(data).ok());
            let file = name.trim_start_matches(&format!("glacier.saves/{folder}/")).to_owned();
            if let Some(data) = data {
                files.entry(file).or_insert(data);
            }
        }
        let saves = Self(Rc::new(Shared { folder, key, files: RefCell::new(files), changes: Cell::new(0) }));
        if !plain.is_empty() {
            saves.0.write().await?;
            for name in plain {
                storage.remove_item(&name)?;
            }
        }
        Ok(saves)
    }

    fn changed(&self) {
        self.0.changes.set(self.0.changes.get() + 1);
        let shared = self.0.clone();
        wasm_bindgen_futures::spawn_local(async move {
            if let Err(e) = shared.write().await {
                tracing::warn!("The game's save isn't kept: {e:?}");
            }
        });
    }
}

impl Shared {
    async fn write(&self) -> Result<(), JsValue> {
        let change = self.changes.get();
        let files = serde_json::to_vec(&*self.files.borrow()).map_err(|e| e.to_string())?;
        let mut nonce = [0; NONCE];
        web_sys::window().ok_or("no window")?.crypto()?.get_random_values_with_u8_array(&mut nonce)?;
        let files = Uint8Array::from(&files[..]);
        let sealed = crypto()?.encrypt_with_object_and_buffer_source(&parameters(&nonce, &self.folder)?, &self.key, &files)?;
        let sealed = Uint8Array::new(&JsFuture::from(sealed).await?).to_vec();
        if change != self.changes.get() {
            return Ok(());
        }
        let data = BASE64_STANDARD.encode([&nonce[..], &sealed].concat());
        crate::storage().ok_or("no storage")?.set_item(&item(&self.folder), &data)
    }
}

/// The keys are Flash's (host, path and name), as the Ruffle-based page kept them, so what it
/// saved reads back.
impl Storage for Saves {
    fn get(&mut self, name: &str) -> Option<Vec<u8>> {
        self.0.files.borrow().get(name).cloned()
    }

    fn put(&mut self, name: &str, value: &[u8]) -> bool {
        // A flush of what is already kept changes nothing.
        if self.0.files.borrow().get(name).is_some_and(|kept| kept == value) {
            return true;
        }
        self.0.files.borrow_mut().insert(name.to_owned(), value.to_vec());
        self.changed();
        true
    }

    fn remove(&mut self, name: &str) {
        if self.0.files.borrow_mut().remove(name).is_some() {
            self.changed();
        }
    }
}
