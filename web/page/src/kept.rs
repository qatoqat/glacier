//! What the browser keeps of the servers' files for the launcher, as the desktop does in its cache
//! folder: their sites' icons and their font libraries.

use crate::server::{Server, icon_href, icon_site};
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use ruffle_web::glacier::download;
use url::Url;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;
use web_sys::{Cache, CanvasRenderingContext2d, HtmlCanvasElement, HtmlImageElement, Response};

const FONTS: &str = "glacier-fonts";
const ICON_SIZE: u32 = 64;

async fn cache() -> Result<Cache, JsValue> {
    let caches = web_sys::window().ok_or("no window")?.caches()?;
    Ok(JsFuture::from(caches.open(FONTS)).await?.into())
}

async fn kept_font(url: &str) -> Option<Vec<u8>> {
    let found = JsFuture::from(cache().await.ok()?.match_with_str(url)).await.ok()?;
    let bytes = JsFuture::from(found.dyn_into::<Response>().ok()?.array_buffer().ok()?).await.ok()?;
    Some(js_sys::Uint8Array::new(&bytes).to_vec())
}

/// A font library, downloaded the first time.
pub async fn font(url: &str) -> Result<Vec<u8>, JsValue> {
    if let Some(library) = kept_font(url).await {
        return Ok(library);
    }
    let mut library = download(url).await?;
    let keep = async {
        let response = Response::new_with_opt_u8_array(Some(&mut library))?;
        JsFuture::from(cache().await?.put_with_str(url, &response)).await
    };
    if let Err(e) = keep.await {
        tracing::debug!("{url} isn't kept: {e:?}");
    }
    Ok(library)
}

/// The font libraries of these servers downloaded before.
pub async fn fonts(servers: &[Server]) -> Vec<Vec<u8>> {
    let mut fonts = Vec::new();
    for url in servers.iter().flat_map(|s| &s.fonts) {
        fonts.extend(kept_font(url).await);
    }
    fonts
}

/// Without a `/`, as all of glacier's own names in the browser's storage.
fn icon_key(site: &Url) -> Option<String> {
    Some(format!("glacier.icon.{}_{}", site.host_str()?, site.port_or_known_default()?))
}

/// The icon of a server's site, as a `data:` address.
pub fn icon(server: &Server) -> Option<String> {
    crate::storage()?.get_item(&icon_key(&icon_site(server)?)?).ok()?
}

/// Gets and keeps the icon of a server's site, if the site lets other sites' pages have it.
pub async fn fetch_icon(server: &Server) -> Option<String> {
    let site = icon_site(server)?;
    let html = download(site.as_str()).await.ok()?;
    let declared = icon_href(&String::from_utf8_lossy(&html)).and_then(|href| site.join(&href).ok());
    for url in declared.into_iter().chain(site.join("/favicon.ico").ok()) {
        let Ok(bytes) = download(url.as_str()).await else { continue };
        match to_png(&url, &bytes).await {
            Ok(png) => {
                if let Some((storage, key)) = crate::storage().zip(icon_key(&site)) {
                    let _ = storage.set_item(&key, &png);
                }
                return Some(png);
            }
            Err(e) => tracing::debug!("{url}: {e:?}"),
        }
    }
    None
}

/// Any image the browser knows, as a 64px PNG.
async fn to_png(url: &Url, bytes: &[u8]) -> Result<String, JsValue> {
    // An image element tells the other formats by their bytes.
    let kind = if url.path().ends_with(".svg") { "image/svg+xml" } else { "image/x-icon" };
    let image = HtmlImageElement::new()?;
    image.set_src(&format!("data:{kind};base64,{}", BASE64_STANDARD.encode(bytes)));
    JsFuture::from(image.decode()).await?;
    let document = web_sys::window().and_then(|w| w.document()).ok_or("no document")?;
    let canvas: HtmlCanvasElement = document.create_element("canvas")?.dyn_into()?;
    canvas.set_width(ICON_SIZE);
    canvas.set_height(ICON_SIZE);
    let context: CanvasRenderingContext2d = canvas.get_context("2d")?.ok_or("no canvas")?.dyn_into()?;
    let size = f64::from(ICON_SIZE);
    context.draw_image_with_html_image_element_and_dw_and_dh(&image, 0.0, 0.0, size, size)?;
    canvas.to_data_url()
}
