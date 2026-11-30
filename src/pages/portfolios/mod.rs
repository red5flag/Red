use crate::models::User;
use crate::stores::use_ui_store;
use leptos::prelude::*;
use uuid::Uuid;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;

thread_local! {
    /// Per-portfolio save generation — only the newest scheduled save for
    /// a portfolio fires, so bursts of edits collapse into one write.
    static PENDING_PORTFOLIO_SAVES: std::cell::RefCell<std::collections::HashMap<Uuid, u64>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
}

/// Debounced portfolio persistence: fires ~600ms after the last call for
/// each portfolio, so rapid inline edits produce a single server write
/// (full-portfolio JSON) instead of one per commit.
pub(crate) fn schedule_portfolio_save(
    app_store: RwSignal<crate::stores::AppStore>,
    portfolio_id: Uuid,
) {
    let gen = PENDING_PORTFOLIO_SAVES.with(|m| {
        let mut m = m.borrow_mut();
        let g = m.entry(portfolio_id).or_insert(0);
        *g += 1;
        *g
    });
    leptos::task::spawn_local(async move {
        gloo_timers::future::TimeoutFuture::new(600).await;
        let current = PENDING_PORTFOLIO_SAVES
            .with(|m| m.borrow().get(&portfolio_id).copied() == Some(gen));
        if !current {
            return;
        }
        PENDING_PORTFOLIO_SAVES.with(|m| {
            m.borrow_mut().remove(&portfolio_id);
        });
        if let Some(p) = app_store.with(|s| s.get_portfolio(portfolio_id).cloned()) {
            let _ = crate::server::save_portfolio(p).await;
        }
    });
}

#[derive(Clone, PartialEq, Default)]
pub enum AssetTarget {
    #[default]
    None,
    PortfolioDirect(Uuid),
    Group(Uuid, Uuid),
}

/// Push a finished asset into the store at the chosen target. Returns the
/// asset id so callers can link channels/docs to it.
pub(crate) fn place_asset_in_target(
    s: &mut crate::stores::app_store::AppStore,
    target: &AssetTarget,
    asset: crate::models::Asset,
) -> Uuid {
    let asset_id = asset.id;
    match target {
        AssetTarget::PortfolioDirect(pid) => {
            if let Some(p) = s.get_portfolio_mut(*pid) {
                p.assets.push(asset);
                p.recalculate_values();
            }
        }
        AssetTarget::Group(pid, gid) => {
            if let Some(p) = s.get_portfolio_mut(*pid) {
                if let Some(g) = p.asset_groups.iter_mut().find(|g| g.id == *gid) {
                    g.assets.push(asset);
                    g.recalculate_values();
                }
                p.recalculate_values();
            }
        }
        AssetTarget::None => {
            // No portfolio/group chosen — park the asset in the built-in
            // "Unassigned" portfolio so it can be dragged into place later.
            s.ensure_unassigned_portfolio();
            if let Some(p) = s
                .portfolios
                .iter_mut()
                .find(|p| p.id == crate::stores::app_store::UNASSIGNED_PORTFOLIO_ID)
            {
                p.assets.push(asset);
                p.recalculate_values();
            }
        }
    }
    asset_id
}

/// Create a channel listing linked to a freshly added asset when the
/// optional channel name field was filled in.
pub(crate) fn create_channel_for_asset(
    s: &mut crate::stores::app_store::AppStore,
    channel_name: &str,
    channel_rate: &str,
    asset_id: Uuid,
    portfolio_id: Option<Uuid>,
) {
    let name = channel_name.trim();
    if name.is_empty() {
        return;
    }
    let rate = channel_rate.trim().parse::<f64>().ok();
    let mut channel = crate::models::Channel::new_test_channel(
        name.to_string(),
        Some(asset_id),
        portfolio_id,
    );
    channel.nightly_rate_override = rate;
    s.add_channel(channel);
}

/// Fresh asset preserving only the series-entry fields (name, type,
/// values) so repeat adds start clean — new id/code, empty photos/docs.
pub(crate) fn fresh_asset_like(template: &crate::models::Asset) -> crate::models::Asset {
    let mut a = crate::models::Asset::new(
        template.name.clone(),
        template.asset_type.clone(),
        template.purchase_value,
    );
    a.current_value = template.current_value;
    a
}

pub(crate) fn document_icon(file_type: &str) -> &'static str {
    match file_type.to_lowercase().as_str() {
        "pdf" => "📕",
        "doc" | "docx" => "📘",
        "odt" => "📘",
        "xls" | "xlsx" => "📗",
        "ppt" | "pptx" => "📙",
        "txt" | "md" | "rs" | "js" | "ts" | "html" | "css" => "📄",
        "zip" | "rar" | "7z" | "tar" => "🗜️",
        "jpg" | "jpeg" | "png" | "gif" | "webp" | "svg" => "🖼️",
        "mp4" | "mov" | "avi" | "mkv" | "webm" => "🎬",
        "mp3" | "wav" | "flac" => "🎵",
        _ => "📎",
    }
}

pub(crate) fn detect_file_type(name: &str) -> String {
    if let Some(idx) = name.rfind('.') {
        let ext = &name[idx + 1..];
        let ext_lower = ext.to_lowercase();
        match ext_lower.as_str() {
            "pdf" | "docx" | "doc" | "txt" | "odt" | "rtf" | "xlsx" | "xls" | "csv" | "pptx"
            | "ppt" | "md" | "json" | "xml" | "html" | "css" | "js" | "ts" | "rs" | "py" | "go"
            | "jpg" | "jpeg" | "png" | "gif" | "webp" | "svg" | "bmp" | "tiff" | "ico" | "mp4"
            | "mov" | "avi" | "mkv" | "webm" | "flv" | "mp3" | "wav" | "flac" | "aac" | "ogg"
            | "zip" | "rar" | "7z" | "tar" | "gz" => ext_lower,
            _ => "txt".to_string(),
        }
    } else {
        "txt".to_string()
    }
}

pub(crate) fn shorthand_name(name: &str) -> String {
    if name.len() <= 16 {
        name.to_string()
    } else {
        format!("{}...", &name[..13])
    }
}

/// Truncate text to the first sentence and append an ellipsis if there is more.
pub(crate) fn single_sentence(text: &str) -> String {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return String::new();
    }

    let mut end = 0;
    for (idx, ch) in trimmed.char_indices() {
        if ch == '.' || ch == '?' || ch == '!' {
            end = idx + ch.len_utf8();
            break;
        }
    }

    if end == 0 {
        return trimmed.to_string();
    }

    let first = &trimmed[..end];
    let rest = trimmed[end..].trim();
    if rest.is_empty() {
        first.to_string()
    } else {
        format!("{}...", first)
    }
}

/// Clamp context-menu coordinates so the menu stays inside the viewport.
pub(crate) fn clamp_context_menu(x: i32, y: i32) -> (i32, i32) {
    const MENU_MAX_W: i32 = 240;
    const MENU_MAX_H: i32 = 480;
    let Some(window) = web_sys::window() else {
        return (x, y);
    };
    let Some(vw) = window.inner_width().ok().and_then(|v| v.as_f64()) else {
        return (x, y);
    };
    let Some(vh) = window.inner_height().ok().and_then(|v| v.as_f64()) else {
        return (x, y);
    };
    let vw = vw as i32;
    let vh = vh as i32;
    let x = x.min((vw - MENU_MAX_W).max(0)).max(0);
    let y = y.min((vh - MENU_MAX_H).max(0)).max(0);
    (x, y)
}

/// Trigger a browser download for the given document.
pub(crate) fn download_document(doc: &crate::models::Document) {
    let filename = if doc
        .name
        .rsplit('.')
        .next()
        .map_or(false, |ext| !ext.is_empty())
    {
        doc.name.clone()
    } else {
        format!("{}.{}", doc.name, doc.file_type)
    };

    if !doc.url.is_empty() && doc.url != "#" {
        let Some(window) = web_sys::window() else {
            return;
        };
        let Some(document) = window.document() else {
            return;
        };
        let Ok(anchor) = document
            .create_element("a")
            .map(|e| e.dyn_into::<web_sys::HtmlAnchorElement>())
        else {
            return;
        };
        let Ok(anchor) = anchor else {
            return;
        };
        anchor.set_href(&doc.url);
        anchor.set_download(&filename);
        let _ = anchor.click();
        return;
    }

    let body = doc.content.clone().unwrap_or_default().into_bytes();
    let Some(window) = web_sys::window() else {
        return;
    };
    let Some(document) = window.document() else {
        return;
    };
    let arr = js_sys::Array::new();
    let uint8 = js_sys::Uint8Array::from(body.as_slice());
    arr.push(&uint8);
    let Ok(blob) = web_sys::Blob::new_with_u8_array_sequence(&arr) else {
        return;
    };
    let Ok(anchor) = document
        .create_element("a")
        .map(|e| e.dyn_into::<web_sys::HtmlAnchorElement>())
    else {
        return;
    };
    let Ok(anchor) = anchor else {
        return;
    };
    let Ok(url) = web_sys::Url::create_object_url_with_blob(&blob) else {
        return;
    };
    anchor.set_href(&url);
    anchor.set_download(&filename);
    let _ = anchor.click();
    let _ = web_sys::Url::revoke_object_url(&url);
}

/// Read the first image file from a file input change event and return its data URL.
pub(crate) fn read_image_as_data_url(
    ev: &leptos::ev::Event,
    on_data_url: impl FnOnce(String) + 'static,
) {
    read_uploaded_file(ev, move |_, data_url| on_data_url(data_url));
}

/// Read the first file from a file input change event and return its name and data URL.
pub(crate) fn read_uploaded_file(
    ev: &leptos::ev::Event,
    on_file: impl FnOnce(String, String) + 'static,
) {
    let input = ev
        .target()
        .and_then(|t| t.dyn_into::<web_sys::HtmlInputElement>().ok())
        .expect("file input target");
    if let Some(files) = input.files() {
        if let Some(file) = files.get(0) {
            let file_name = file.name();
            let reader = match web_sys::FileReader::new() {
                Ok(r) => r,
                Err(_) => return,
            };
            let onload = Closure::once(Box::new(move |e: web_sys::Event| {
                if let Some(target) = e.target() {
                    if let Ok(reader) = target.dyn_into::<web_sys::FileReader>() {
                        if let Ok(result) = reader.result() {
                            if let Some(data_url) = result.as_string() {
                                on_file(file_name, data_url);
                            }
                        }
                    }
                }
            }) as Box<dyn FnOnce(web_sys::Event)>);
            reader.set_onload(Some(onload.as_ref().unchecked_ref()));
            let _ = reader.read_as_data_url(&file);
            onload.forget();
        }
    }
}

/// Create click/double-click handlers for a name element.
/// Single click toggles the dropdown after a short delay; a second click
/// within the delay treats the action as a double-click and starts editing instead.
pub(crate) fn name_click_handlers(
    on_toggle: impl Fn() + Clone + Send + Sync + 'static,
    on_edit: impl Fn() + Clone + Send + Sync + 'static,
) -> (
    impl Fn(leptos::ev::MouseEvent) + Clone,
    impl Fn(leptos::ev::MouseEvent) + Clone,
) {
    use std::sync::Arc;

    let (pending, set_pending) = signal(false);
    let on_toggle: Arc<Box<dyn Fn() + Send + Sync>> = Arc::new(Box::new(on_toggle));
    let on_edit: Arc<Box<dyn Fn() + Send + Sync>> = Arc::new(Box::new(on_edit));

    let on_click = {
        let on_toggle = on_toggle.clone();
        let on_edit = on_edit.clone();
        move |ev: leptos::ev::MouseEvent| {
            ev.stop_propagation();
            if pending.get() {
                set_pending.set(false);
                (*on_edit)();
                return;
            }
            set_pending.set(true);
            let on_toggle = on_toggle.clone();
            leptos::task::spawn_local(async move {
                gloo_timers::future::TimeoutFuture::new(200).await;
                if pending.get() {
                    set_pending.set(false);
                    (*on_toggle)();
                }
            });
        }
    };

    let on_dblclick = {
        let on_edit = on_edit.clone();
        move |ev: leptos::ev::MouseEvent| {
            ev.stop_propagation();
            if pending.get() {
                set_pending.set(false);
                (*on_edit)();
            }
        }
    };

    (on_click, on_dblclick)
}

/// Kinds of entities that can be dropped onto the portfolio nav tab bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavTabKind {
    Organization,
    Portfolio,
    AssetGroup,
    Asset,
    Document,
}

impl NavTabKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            NavTabKind::Organization => "organization",
            NavTabKind::Portfolio => "portfolio",
            NavTabKind::AssetGroup => "asset-group",
            NavTabKind::Asset => "asset",
            NavTabKind::Document => "document",
        }
    }

    pub fn from_str(s: &str) -> Option<Self> {
        match s {
            "organization" => Some(NavTabKind::Organization),
            "portfolio" => Some(NavTabKind::Portfolio),
            "asset-group" => Some(NavTabKind::AssetGroup),
            "asset" => Some(NavTabKind::Asset),
            "document" => Some(NavTabKind::Document),
            _ => None,
        }
    }

    pub fn icon(&self) -> &'static str {
        match self {
            NavTabKind::Organization => "🏢",
            NavTabKind::Portfolio => "📁",
            NavTabKind::AssetGroup => "📂",
            NavTabKind::Asset => "📦",
            NavTabKind::Document => "📄",
        }
    }
}

/// A tab pinned to the portfolio navigation bar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NavTab {
    pub kind: NavTabKind,
    pub id: Uuid,
    pub name: String,
}

/// Build the JSON payload used for drag-and-drop onto the portfolio nav bar.
pub(crate) fn nav_tab_drag_payload(kind: &NavTabKind, id: Uuid, name: &str) -> String {
    serde_json::json!({
        "kind": kind.as_str(),
        "id": id.to_string(),
        "name": name,
    })
    .to_string()
}

/// Temporary diagnostics for drag-and-drop debugging (remove later).
#[cfg(target_arch = "wasm32")]
fn pf_console_log(msg: &str) {
    web_sys::console::log_1(&wasm_bindgen::JsValue::from(msg));
}
#[cfg(not(target_arch = "wasm32"))]
fn pf_console_log(_msg: &str) {}

thread_local! {
    static PF_OVER_LOGS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// Attach nav tab drag data to a DragEvent.
pub(crate) fn set_drag_tab_data(
    ev: &leptos::ev::DragEvent,
    kind: &NavTabKind,
    id: Uuid,
    name: &str,
) {
    pf_console_log(&format!("PF dragstart: {} {}", kind.as_str(), id));
    PF_OVER_LOGS.with(|c| c.set(0));
    if let Some(dt) = ev.data_transfer() {
        let payload = nav_tab_drag_payload(kind, id, name);
        let _ = dt.set_data("text/plain", &payload);
        let _ = dt.set_effect_allowed("all");
        set_pf_drag_kind(*kind);
        pf_console_log("PF dragstart: dataTransfer OK");
        #[cfg(target_arch = "wasm32")]
        set_tab_drag_image(ev, kind);
        leptos::logging::log!("set_drag_tab_data: {} {}", kind.as_str(), payload);
    } else {
        pf_console_log("PF dragstart: dataTransfer is NONE!");
    }
}

#[cfg(target_arch = "wasm32")]
fn set_tab_drag_image(ev: &leptos::ev::DragEvent, kind: &NavTabKind) {
    use std::cell::RefCell;
    use wasm_bindgen::JsCast;
    use web_sys::{Document, HtmlElement};

    thread_local! {
        static ROW_DRAG_IMAGE: RefCell<Option<HtmlElement>> = RefCell::new(None);
        static ICON_DRAG_IMAGE: RefCell<Option<HtmlElement>> = RefCell::new(None);
    }

    let dt = match ev.unchecked_ref::<web_sys::DragEvent>().data_transfer() {
        Some(dt) => dt,
        None => return,
    };

    let doc: Document = leptos::prelude::document();
    let wev = ev.unchecked_ref::<web_sys::DragEvent>();

    // Clone the entire dragged row so the drag ghost shows the full tab —
    // header, summary and any expanded children — not just a bare icon.
    let row_img = (|| -> Option<HtmlElement> {
        let src = wev.target()?.dyn_into::<HtmlElement>().ok()?;
        let clone = src.clone_node_with_deep(true).ok()?.dyn_into::<HtmlElement>().ok()?;
        let w = src.offset_width();
        let h = src.offset_height();
        if w > 0 {
            clone.style().set_property("width", &format!("{}px", w)).ok()?;
        }
        if h > 0 {
            clone.style().set_property("height", &format!("{}px", h)).ok()?;
        }
        clone.style().set_css_text(
            "position:fixed;left:-10000px;top:-10000px;margin:0;pointer-events:none;z-index:-1;overflow:visible;",
        );
        // Strip ids so the offscreen clone can't collide with the live row.
        if let Ok(list) = clone.query_selector_all("[id]") {
            for i in 0..list.length() {
                if let Some(el) = list
                    .item(i)
                    .and_then(|n| n.dyn_into::<web_sys::Element>().ok())
                {
                    let _ = el.remove_attribute("id");
                }
            }
        }
        doc.body()?.append_child(clone.as_ref()).ok()?;
        Some(clone)
    })();

    let (img, gx, gy, is_row_clone) = if let Some(clone) = row_img {
        // Grab point = cursor offset inside the source row, clamped to bounds.
        let rect = wev
            .target()
            .and_then(|t| t.dyn_into::<web_sys::Element>().ok())
            .map(|el| el.get_bounding_client_rect());
        let (gx, gy) = rect
            .map(|r| {
                (
                    (wev.client_x() as f64 - r.left()).round().max(0.0) as i32,
                    (wev.client_y() as f64 - r.top()).round().max(0.0) as i32,
                )
            })
            .unwrap_or((24, 24));
        (Some(clone), gx, gy, true)
    } else {
        // Fallback: bare icon tile if the row couldn't be cloned.
        let icon = ICON_DRAG_IMAGE.with(|cell| -> Option<HtmlElement> {
            let mut cell = cell.borrow_mut();
            if let Some(el) = cell.as_ref() {
                el.set_inner_html(&format!("<span>{}</span>", kind.icon()));
                return Some(el.clone());
            }

            let el: HtmlElement = doc
                .create_element("div")
                .ok()?
                .dyn_into::<HtmlElement>()
                .ok()?;
            el.set_class_name("pf-nav-tab-drag-image");
            el.style().set_css_text(
                "position:fixed;left:-1000px;top:-1000px;width:48px;height:48px;display:flex;align-items:center;justify-content:center;background:var(--secondary-bg);border:2px solid var(--border-color);border-radius:0;color:var(--text-primary);font-size:24px;pointer-events:none;z-index:-1;"
            );
            el.set_inner_html(&format!("<span>{}</span>", kind.icon()));
            doc.body().and_then(|b| b.append_child(el.as_ref()).ok());
            let cloned = el.clone();
            *cell = Some(el);
            Some(cloned)
        });
        (icon, 24, 24, false)
    };

    // Keep only the latest row-clone ghost; drop the previous one. The icon
    // fallback element is persistent and intentionally left in place.
    ROW_DRAG_IMAGE.with(|cell| {
        let mut cell = cell.borrow_mut();
        if let Some(prev) = cell.take() {
            if let Some(p) = prev.parent_node() {
                let _ = p.remove_child(prev.as_ref());
            }
        }
        if is_row_clone {
            if let Some(img) = &img {
                *cell = Some(img.clone());
            }
        }
    });

    if let Some(img) = img {
        let _ = dt.set_drag_image(img.as_ref(), gx, gy);
    }
}

/// Parse a NavTab from a DragEvent, if one was provided.
pub(crate) fn nav_tab_from_drag_event(ev: &leptos::ev::DragEvent) -> Option<NavTab> {
    let dt = ev.data_transfer()?;
    let data = dt.get_data("text/plain").ok()?;
    let v: serde_json::Value = serde_json::from_str(&data).ok()?;
    let kind = v.get("kind")?.as_str()?;
    let id = v.get("id")?.as_str()?.parse::<Uuid>().ok()?;
    let name = v.get("name")?.as_str()?.to_string();
    Some(NavTab {
        kind: NavTabKind::from_str(kind)?,
        id,
        name,
    })
}

/// Return mobile touch handlers that:
/// - Long-press (tap-hold) opens a context menu at the touch location.
/// - Long-press then drag, released over the portfolio tab bar, opens the item in a new tab.
pub(crate) fn mobile_tab_gestures(
    kind: NavTabKind,
    id: Uuid,
    name: String,
    open_context_menu: impl Fn(i32, i32) + Clone + 'static,
    close_context_menu: impl Fn() + Clone + 'static,
) -> (
    impl Fn(leptos::ev::TouchEvent),
    impl Fn(leptos::ev::TouchEvent),
    impl Fn(leptos::ev::TouchEvent),
) {
    let ui_store = use_ui_store();
    let (touch_anchor, set_touch_anchor) = signal(Option::<(i32, i32)>::None);
    let (long_fired, set_long_fired) = signal(false);
    let (dragging, set_dragging) = signal(false);

    let start = move |ev: leptos::ev::TouchEvent| {
        if let Some(t) = ev.touches().get(0) {
            let x = t.client_x();
            let y = t.client_y();
            set_touch_anchor.set(Some((x, y)));
            set_long_fired.set(false);
            set_dragging.set(false);
            let open_context_menu = open_context_menu.clone();
            leptos::task::spawn_local(async move {
                gloo_timers::future::TimeoutFuture::new(500).await;
                if touch_anchor.get().is_some() && !long_fired.get() && !dragging.get() {
                    let (x, y) = clamp_context_menu(x, y);
                    set_long_fired.set(true);
                    open_context_menu(x, y);
                }
            });
        }
    };

    let move_fn = move |ev: leptos::ev::TouchEvent| {
        if let (Some(t), Some((ax, ay))) = (ev.touches().get(0), touch_anchor.get()) {
            let dx = (t.client_x() - ax).abs();
            let dy = (t.client_y() - ay).abs();
            if !long_fired.get() && (dx > 10 || dy > 10) {
                set_touch_anchor.set(None);
            } else if long_fired.get() && (dx > 10 || dy > 10) && !dragging.get() {
                set_dragging.set(true);
                close_context_menu.clone()();
            }
        }
    };

    let end = move |ev: leptos::ev::TouchEvent| {
        if dragging.get() {
            if let Some(t) = ev.changed_touches().get(0) {
                let x = t.client_x();
                let y = t.client_y();
                if let Some(doc) = web_sys::window().and_then(|w| w.document()) {
                    if let Some(elem) = doc.element_from_point(x as f32, y as f32) {
                        if let Ok(Some(_)) = elem.closest(".pf-nav-bar") {
                            ui_store.update(|s| s.open_nav_tab(kind.as_str(), id, &name));
                        }
                    }
                }
            }
            ev.prevent_default();
        } else if long_fired.get() {
            ev.prevent_default();
        }
        set_touch_anchor.set(None);
        set_long_fired.set(false);
        set_dragging.set(false);
    };

    (start, move_fn, end)
}

/// Read every selected image file from a file input change event and call the callback for each.
pub(crate) fn read_images_as_data_urls(
    ev: &leptos::ev::Event,
    on_data_url: impl Fn(String) + Clone + 'static,
) {
    let input = ev
        .target()
        .and_then(|t| t.dyn_into::<web_sys::HtmlInputElement>().ok())
        .expect("file input target");
    if let Some(files) = input.files() {
        let len = files.length();
        for i in 0..len {
            if let Some(file) = files.get(i) {
                let reader = match web_sys::FileReader::new() {
                    Ok(r) => r,
                    Err(_) => continue,
                };
                let on_data_url = on_data_url.clone();
                let onload = Closure::once(Box::new(move |e: web_sys::Event| {
                    if let Some(target) = e.target() {
                        if let Ok(reader) = target.dyn_into::<web_sys::FileReader>() {
                            if let Ok(result) = reader.result() {
                                if let Some(data_url) = result.as_string() {
                                    on_data_url(data_url);
                                }
                            }
                        }
                    }
                }) as Box<dyn FnOnce(web_sys::Event)>);
                reader.set_onload(Some(onload.as_ref().unchecked_ref()));
                let _ = reader.read_as_data_url(&file);
                onload.forget();
            }
        }
    }
}

#[component]
pub(crate) fn UserAssignmentPanel(
    assigned: Vec<Uuid>,
    users: Vec<User>,
    on_toggle: Callback<Uuid>,
) -> impl IntoView {
    view! {
        <div class="assignment-panel">
            <div class="assignment-title">"Assigned users"</div>
            {if users.is_empty() {
                view! { <div class="assignment-empty">"No users available"</div> }.into_any()
            } else {
                let assigned_for_for = assigned.clone();
                view! {
                    <For
                        each=move || users.clone()
                        key=|u| u.id
                        children=move |u| {
                            let checked = assigned_for_for.contains(&u.id);
                            let uid = u.id;
                            view! {
                                <label class="assignment-row">
                                    <input type="checkbox" checked=checked on:change=move |_| on_toggle.run(uid) />
                                    <span>{format!("{} ({:?})", u.name, u.role)}</span>
                                </label>
                            }
                        }
                    />
                }.into_any()
            }}
        </div>
    }
}

mod add_portfolio_modal;
mod asset_channels;
mod asset_create;
mod asset_editor;
mod asset_group;
mod asset_item;
mod asset_scan;
mod asset_viewer;
mod doc_dropdown;
mod doc_modal;
mod doc_slider;
mod docview;
mod page;
mod portfolio_list;
mod red_listing;

pub(crate) use add_portfolio_modal::AddPortfolioModal;
pub(crate) use asset_channels::{
    asset_bid_summary, asset_platform_setup_rows, asset_type_specs, csv_to_list,
    encode_spec_base,
    find_asset_in_store, find_asset_mut, load_shared_info, load_sales_profile,
    marketplace_display_label, set_asset_platform_setup, set_asset_spec_base,
    set_asset_type_spec, spec_base_display_parts, AddChannelModal,
    AssetBookingControls, load_marketplace_listing, update_master_listing_field,
    AssetChannelsSection, AssetLinkingControls, AssetMarketplaceControls,
    ChannelManagementWindow, ListingBid, ListingComment, MarketplaceListing, SalesProfile,
};
pub(crate) use red_listing::{
    collect_red_listings, save_red_listing, RedBrowseItem, RedEntityKind, RedListingPanel,
};
pub(crate) use asset_editor::AssetDetailView;
pub(crate) use asset_group::AssetGroupItem;
pub(crate) use asset_item::{asset_placeholder_url, AssetItem};
pub(crate) use asset_create::{AssetCreateSection, GroupCreateFields};
pub(crate) use asset_scan::{apply_scan_to_asset, read_files_as_data_urls, AssetScanPanel};
pub(crate) use asset_viewer::AssetViewer;
pub(crate) use doc_dropdown::DocEntry;
pub(crate) use doc_modal::DocModal;
pub(crate) use doc_slider::DocSlider;
pub(crate) use portfolio_list::PortfolioListItem;

pub use page::PortfoliosPage;

// ---------------------------------------------------------------------------
// Hierarchy drag-and-drop: track the dragged entity kind (dataTransfer payloads
// aren't readable during dragover) and build drop-target handlers.
// ---------------------------------------------------------------------------

thread_local! {
    static PF_DRAG_KIND: std::cell::RefCell<Option<NavTabKind>> = const { std::cell::RefCell::new(None) };
    static PF_DROP_HOVERS: std::cell::RefCell<Vec<WriteSignal<bool>>> = const { std::cell::RefCell::new(Vec::new()) };
}

pub(crate) fn set_pf_drag_kind(kind: NavTabKind) {
    PF_DRAG_KIND.with(|c| *c.borrow_mut() = Some(kind));
}

/// Clear the drag-kind tracker and every registered drop-target highlight.
pub(crate) fn clear_pf_drag_kind() {
    PF_DRAG_KIND.with(|c| *c.borrow_mut() = None);
    PF_DROP_HOVERS.with(|c| {
        for h in c.borrow().iter() {
            h.set(false);
        }
    });
}

fn clear_pf_drop_hovers() {
    PF_DROP_HOVERS.with(|c| {
        for h in c.borrow().iter() {
            h.set(false);
        }
    });
}

pub(crate) fn pf_drag_kind() -> Option<NavTabKind> {
    PF_DRAG_KIND.with(|c| *c.borrow())
}

/// Build (dragover, dragleave, drop) handlers for a drop target.
/// `accept_kind` decides which dragged entity kinds may be dropped here
/// (checked during dragover for highlight + dragenter gating);
/// `on_drop` receives the full NavTab plus the drop point as a fraction of
/// the target's height (0.0 = top edge, 1.0 = bottom edge) so callers can
/// distinguish "insert before" from "insert after".
pub(crate) fn pf_drop_target(
    set_hover: WriteSignal<bool>,
    accept_kind: impl Fn(NavTabKind) -> bool + Clone + 'static,
    on_drop: impl Fn(NavTab, f64) + 'static,
) -> (
    impl Fn(leptos::ev::DragEvent) + 'static,
    impl Fn(leptos::ev::DragEvent) + 'static,
    impl Fn(leptos::ev::DragEvent) + 'static,
) {
    let accept_kind_drop = accept_kind.clone();
    #[cfg(target_arch = "wasm32")]
    PF_DROP_HOVERS.with(|c| c.borrow_mut().push(set_hover));
    let over = move |ev: leptos::ev::DragEvent| {
        let kind_now = pf_drag_kind();
        let ok = kind_now.map(|k| accept_kind(k)).unwrap_or(false);
        if ok {
            PF_OVER_LOGS.with(|c| {
                if c.get() < 5 {
                    c.set(c.get() + 1);
                    pf_console_log(&format!(
                        "PF over accept: kind={:?}",
                        kind_now.map(|k| k.as_str())
                    ));
                }
            });
            ev.prevent_default();
            if let Some(dt) = ev.data_transfer() {
                let _ = dt.set_drop_effect("move");
            }
            // Only the innermost accepting target stays highlighted:
            // dragover bubbles child→parent, so the first handler to accept
            // clears every other highlight, then stops the event.
            clear_pf_drop_hovers();
            set_hover.set(true);
            ev.stop_propagation();
        } else {
            set_hover.set(false);
        }
    };
    let leave = move |_ev: leptos::ev::DragEvent| {
        set_hover.set(false);
    };
    let drop = move |ev: leptos::ev::DragEvent| {
        set_hover.set(false);
        ev.stop_propagation();
        pf_console_log("PF drop fired");
        // Drop point as a fraction of the target's height for before/after
        // decisions (e.g. reorder vs. nest).
        let rel_y = {
            #[cfg(target_arch = "wasm32")]
            {
                let wev = ev.unchecked_ref::<web_sys::DragEvent>();
                wev.current_target()
                    .and_then(|t| t.dyn_into::<web_sys::Element>().ok())
                    .map(|el| {
                        let r = el.get_bounding_client_rect();
                        let h = r.height();
                        if h > 0.0 {
                            ((wev.client_y() as f64 - r.top()) / h).clamp(0.0, 1.0)
                        } else {
                            0.5
                        }
                    })
                    .unwrap_or(0.5)
            }
            #[cfg(not(target_arch = "wasm32"))]
            {
                0.5
            }
        };
        match nav_tab_from_drag_event(&ev) {
            Some(tab) => {
                pf_console_log(&format!("PF drop parsed: {} {}", tab.kind.as_str(), tab.id));
                if accept_kind_drop(tab.kind) {
                    on_drop(tab, rel_y);
                } else {
                    pf_console_log("PF drop: kind not accepted here");
                }
            }
            None => pf_console_log("PF drop: payload parse FAILED"),
        }
        clear_pf_drag_kind();
    };
    (over, leave, drop)
}

/// Order portfolios exactly as the Portfolios page displays them for the
/// active sort mode — shared by the page's sorted memo and by drag-reorder,
/// which inserts the dragged portfolio relative to the target in this order.
pub(crate) fn sort_portfolios_for_ui(
    mut items: Vec<crate::models::Portfolio>,
    ui: &crate::stores::ui_store::UiStore,
) -> Vec<crate::models::Portfolio> {
    use crate::types::SortMode;
    let sort = if ui.sort_ascending {
        ui.reversed_sort_mode()
    } else {
        ui.portfolio_sort_mode.clone()
    };
    items.sort_by(|a, b| match sort {
        SortMode::Relevance => a
            .position
            .partial_cmp(&b.position)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(b.created_at.cmp(&a.created_at)),
        SortMode::Recent => b.created_at.cmp(&a.created_at),
        SortMode::Oldest => a.created_at.cmp(&b.created_at),
        SortMode::HighestValue => b
            .total_value
            .partial_cmp(&a.total_value)
            .unwrap_or(std::cmp::Ordering::Equal),
        SortMode::LowestValue => a
            .total_value
            .partial_cmp(&b.total_value)
            .unwrap_or(std::cmp::Ordering::Equal),
        SortMode::HighestProfit => b
            .profit_loss
            .partial_cmp(&a.profit_loss)
            .unwrap_or(std::cmp::Ordering::Equal),
        SortMode::LowestProfit => a
            .profit_loss
            .partial_cmp(&b.profit_loss)
            .unwrap_or(std::cmp::Ordering::Equal),
        SortMode::HighestRevenue => b
            .revenue
            .partial_cmp(&a.revenue)
            .unwrap_or(std::cmp::Ordering::Equal),
        SortMode::LowestRevenue => a
            .revenue
            .partial_cmp(&b.revenue)
            .unwrap_or(std::cmp::Ordering::Equal),
        SortMode::ByOrganization => b.organization_id.cmp(&a.organization_id),
    });
    items
}

// ---------------------------------------------------------------------------
// Phantom-click dismissal for inline editors: a single capture-phase window
// "click" listener consumes presses that land outside an editor's scope
// element (marked with data-pf-edit-scope="{token}") and runs the editor's
// dismiss callback — the press acts as a phantom tap and never activates
// the element underneath, same behaviour as the Add-type overlay.
// ---------------------------------------------------------------------------

struct PfEditScope {
    token: String,
    alive: std::sync::Arc<std::sync::atomic::AtomicBool>,
    is_active: Box<dyn Fn() -> bool>,
    dismiss: Box<dyn FnMut()>,
}

thread_local! {
    static PF_EDIT_SCOPES: std::cell::RefCell<Vec<PfEditScope>> = const { std::cell::RefCell::new(Vec::new()) };
    static PF_EDIT_LISTENER: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Register an inline-editor scope. `token` must match the
/// `data-pf-edit-scope` attribute on the editor's root element;
/// `is_active` reports whether the editor is currently open;
/// `dismiss` closes it (saves are normally already handled by the inputs'
/// blur/change handlers before the click lands). Returns an
/// `Arc<AtomicBool>` — set it false in `on_cleanup` when the component
/// unmounts so the registry entry is purged.
pub(crate) fn phantom_edit_scope(
    token: String,
    is_active: impl Fn() -> bool + 'static,
    dismiss: impl FnMut() + 'static,
) -> std::sync::Arc<std::sync::atomic::AtomicBool> {
    let alive = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    PF_EDIT_SCOPES.with(|v| {
        v.borrow_mut().push(PfEditScope {
            token,
            alive: alive.clone(),
            is_active: Box::new(is_active),
            dismiss: Box::new(dismiss),
        });
    });
    PF_EDIT_LISTENER.with(|installed| {
        if installed.replace(true) {
            return;
        }
        #[cfg(target_arch = "wasm32")]
        if let Some(w) = web_sys::window() {
            let cb = wasm_bindgen::closure::Closure::wrap(Box::new(|ev: web_sys::Event| {
                PF_EDIT_SCOPES.with(|scopes| {
                    let target = ev.target();
                    let mut hit = false;
                    {
                        let mut v = scopes.borrow_mut();
                        v.retain(|s| s.alive.load(std::sync::atomic::Ordering::Relaxed));
                        for s in v.iter_mut() {
                            if !(s.is_active)() {
                                continue;
                            }
                            let inside = target
                                .as_ref()
                                .and_then(|t| t.clone().dyn_into::<web_sys::Element>().ok())
                                .and_then(|el| {
                                    el.closest("[data-pf-edit-scope]")
                                        .ok()
                                        .flatten()
                                        .and_then(|scope| {
                                            scope
                                                .get_attribute("data-pf-edit-scope")
                                                .map(|t| t == s.token)
                                        })
                                })
                                .unwrap_or(false);
                            if !inside {
                                hit = true;
                                (s.dismiss)();
                                // Keep the scope registered: `is_active` gates
                                // it, so once the editor closes later clicks
                                // pass through — and the next edit session is
                                // still protected.
                            }
                        }
                    }
                    if hit {
                        ev.prevent_default();
                        ev.stop_propagation();
                    }
                });
            }) as Box<dyn FnMut(web_sys::Event)>);
            let _ = w.add_event_listener_with_callback_and_bool(
                "click",
                cb.as_ref().unchecked_ref(),
                true,
            );
            cb.forget();
        }
    });
    alive
}

/// Measure a horizontal doc slider and update which edge arrows apply.
/// Arrows hide at either end or when the strip does not overflow.
#[cfg(target_arch = "wasm32")]
fn measure_edge_arrows(
    el: &web_sys::HtmlElement,
    set_can_left: WriteSignal<bool>,
    set_can_right: WriteSignal<bool>,
) {
    let max = el.scroll_width() as i64 - el.client_width() as i64;
    let left = el.scroll_left() as i64;
    if max <= 4 {
        set_can_left.set(false);
        set_can_right.set(false);
        return;
    }
    set_can_left.set(left > 4);
    set_can_right.set(left < max - 4);
}

/// Page a doc slider left/right by ~80% of its visible width. The glide
/// comes from `scroll-behavior: smooth` on `.ai-doc-slider`.
fn scroll_doc_slider(slider: &NodeRef<leptos::html::Div>, dir: f64) {
    #[cfg(target_arch = "wasm32")]
    if let Some(el) = slider.get() {
        let page = (el.client_width() as f64 * 0.8 * dir) as i32;
        el.set_scroll_left(el.scroll_left() + page);
    }
    #[cfg(not(target_arch = "wasm32"))]
    let _ = (slider, dir);
}

/// Small faded ‹ › buttons overlaid on a horizontal doc slider. Each
/// button's background is a gradient anchored at the slider edge that fades
/// to fully transparent toward the centre, so scrolled tiles dissolve
/// underneath. Both hide automatically when there is nothing left to
/// scroll in that direction. `refresh` should change when the strip's
/// contents change (e.g. the doc count) so edge state re-measures.
#[component]
pub(crate) fn SliderEdgeArrows(
    slider: NodeRef<leptos::html::Div>,
    #[prop(into)] refresh: Signal<usize>,
) -> impl IntoView {
    let (can_left, set_can_left) = signal(false);
    let (can_right, set_can_right) = signal(false);
    let _ = (set_can_left, set_can_right);
    let alive = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    let attached = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let _ = &attached;
    {
        let alive = alive.clone();
        on_cleanup(move || {
            alive.store(false, std::sync::atomic::Ordering::Relaxed);
        });
    }

    Effect::new(move |_| {
        refresh.track();
        #[cfg(target_arch = "wasm32")]
        {
            use wasm_bindgen::JsCast;
            let alive_fx = alive.clone();
            let attached_fx = attached.clone();
            leptos::task::spawn_local(async move {
                gloo_timers::future::TimeoutFuture::new(50).await;
                if !alive_fx.load(std::sync::atomic::Ordering::Relaxed) {
                    return;
                }
                let Some(el) = slider.get() else { return };
                measure_edge_arrows(&el, set_can_left, set_can_right);
                // Listeners attach once; later refresh runs only re-measure.
                if attached_fx.swap(true, std::sync::atomic::Ordering::Relaxed) {
                    return;
                }
                // Re-measure whenever the strip is scrolled.
                let el_scroll = el.clone();
                let alive_scroll = alive_fx.clone();
                let cb_scroll = wasm_bindgen::closure::Closure::wrap(Box::new(
                    move |_: web_sys::Event| {
                        if alive_scroll.load(std::sync::atomic::Ordering::Relaxed) {
                            measure_edge_arrows(&el_scroll, set_can_left, set_can_right);
                        }
                    },
                ) as Box<dyn FnMut(web_sys::Event)>);
                let _ = el.add_event_listener_with_callback(
                    "scroll",
                    cb_scroll.as_ref().unchecked_ref(),
                );
                cb_scroll.forget();
                // Re-measure on viewport resizes too.
                if let Some(w) = web_sys::window() {
                    let el_resize = el.clone();
                    let alive_resize = alive_fx.clone();
                    let cb_resize = wasm_bindgen::closure::Closure::wrap(Box::new(
                        move |_: web_sys::Event| {
                            if alive_resize.load(std::sync::atomic::Ordering::Relaxed) {
                                measure_edge_arrows(&el_resize, set_can_left, set_can_right);
                            }
                        },
                    ) as Box<dyn FnMut(web_sys::Event)>);
                    let _ = w.add_event_listener_with_callback(
                        "resize",
                        cb_resize.as_ref().unchecked_ref(),
                    );
                    cb_resize.forget();
                }
            });
        }
    });

    view! {
        <button
            type="button"
            class="doc-edge-arrow doc-edge-arrow-l"
            class:doc-edge-hidden=move || !can_left.get()
            aria-label="Scroll documents left"
            on:click=move |ev: leptos::ev::MouseEvent| {
                ev.stop_propagation();
                scroll_doc_slider(&slider, -1.0);
            }
        >"‹"</button>
        <button
            type="button"
            class="doc-edge-arrow doc-edge-arrow-r"
            class:doc-edge-hidden=move || !can_right.get()
            aria-label="Scroll documents right"
            on:click=move |ev: leptos::ev::MouseEvent| {
                ev.stop_propagation();
                scroll_doc_slider(&slider, 1.0);
            }
        >"›"</button>
    }
}
