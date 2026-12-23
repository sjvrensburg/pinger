//! The browser side of the web build (Q329, `docs/web.md`): what the page
//! (`web/index.html`) hands the game, and the worker that generates sectors.
//! Only compiled for `wasm32`.

use wasm_bindgen::prelude::*;

use crate::trench::sector::{FoundSector, SectorRequest, find_sector};

#[cfg(any(
    all(feature = "webgpu", feature = "webgl2"),
    not(any(feature = "webgpu", feature = "webgl2"))
))]
compile_error!("a browser build needs exactly one of the features `webgpu` and `webgl2`");

#[wasm_bindgen(inline_js = r#"
    export function file(p) { return globalThis.pingerFiles?.get(p); }
    export function has_file(p) { return globalThis.pingerFiles?.has(p) ?? false; }
    export function args() { return globalThis.pingerArgs ?? []; }
    export function in_worker() { return globalThis.pingerWorker === true; }
    export function load_text(k) {
        try { return localStorage.getItem(k) ?? undefined; } catch { return undefined; }
    }
    export function save_text(k, v) {
        try { localStorage.setItem(k, v); return true; } catch { return false; }
    }
    export async function sector_in_worker(request) {
        if (!globalThis.pingerSector) throw new Error("the page has no sector worker");
        return await globalThis.pingerSector(request);
    }
"#)]
extern "C" {
    /// A file the page fetched.
    pub fn file(path: &str) -> Option<Vec<u8>>;
    /// Whether the page fetched `path`.
    pub fn has_file(path: &str) -> bool;
    /// The launch arguments (a page has no command line).
    pub fn args() -> Vec<String>;
    /// Whether this copy of the program runs in the sector worker.
    pub fn in_worker() -> bool;
    /// A `localStorage` entry.
    pub fn load_text(key: &str) -> Option<String>;
    /// Set a `localStorage` entry; `false` when the browser refuses.
    pub fn save_text(key: &str, value: &str) -> bool;
    #[wasm_bindgen(catch)]
    async fn sector_in_worker(request: String) -> Result<JsValue, JsValue>;
}

/// Worker side: run the generator for a [`SectorRequest`] in RON; the
/// [`FoundSector`] as `postcard` bytes.
#[wasm_bindgen]
pub fn pinger_find_sector(request: &str) -> Result<Vec<u8>, String> {
    let request: SectorRequest = ron::from_str(request).map_err(|e| e.to_string())?;
    postcard::to_allocvec(&find_sector(&request)).map_err(|e| e.to_string())
}

/// Page side: have the worker run [`find_sector`].
pub async fn find_in_worker(request: &SectorRequest) -> Result<FoundSector, String> {
    let request = ron::to_string(request).map_err(|e| e.to_string())?;
    let bytes = sector_in_worker(request)
        .await
        .map_err(|e| format!("{e:?}"))?;
    postcard::from_bytes(&js_sys::Uint8Array::new(&bytes).to_vec()).map_err(|e| e.to_string())
}
