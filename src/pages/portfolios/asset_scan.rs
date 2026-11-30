//! Photo-assisted asset capture: pick image(s) for an asset, run MobileCLIP
//! + OCR server-side (`ScanAssetImage`) to auto-fill fields, and review a
//! summary. Used inside `AssetDetailView`'s Images section, so the same UI
//! serves both the editor and the create form (1:1 parity).

use crate::models::Asset;
use crate::server::{scan_asset_image, AssetScanResult};
use crate::types::AssetType;
use leptos::prelude::*;
use wasm_bindgen::JsCast;

/// Read every selected file as a data URL, calling `on_each` per file.
pub(crate) fn read_files_as_data_urls(
    ev: &leptos::ev::Event,
    on_each: impl Fn(String) + 'static,
) {
    let Some(input) = ev
        .target()
        .and_then(|t| t.dyn_into::<web_sys::HtmlInputElement>().ok())
    else {
        return;
    };
    let on_each = std::rc::Rc::new(on_each);
    if let Some(files) = input.files() {
        for i in 0..files.length() {
            let Some(file) = files.get(i) else { continue };
            let Ok(reader) = web_sys::FileReader::new() else {
                continue;
            };
            let cb_each = on_each.clone();
            let onload = wasm_bindgen::closure::Closure::once(Box::new(
                move |e: web_sys::Event| {
                    if let Some(target) = e.target() {
                        if let Ok(r) = target.dyn_into::<web_sys::FileReader>() {
                            if let Ok(res) = r.result() {
                                if let Some(url) = res.as_string() {
                                    cb_each(url);
                                }
                            }
                        }
                    }
                },
            ) as Box<dyn FnOnce(web_sys::Event)>);
            reader.set_onload(Some(onload.as_ref().unchecked_ref()));
            let _ = reader.read_as_data_url(&file);
            onload.forget();
        }
    }
    // Allow re-picking the same file(s) later.
    input.set_value("");
}

/// Copy scan suggestions onto the asset's editable fields. Images are
/// already on `asset.images` (the panel pushed them before scanning).
pub(crate) fn apply_scan_to_asset(asset: &mut Asset, scan: &AssetScanResult) {
    if !scan.suggested_name.trim().is_empty() {
        asset.name = scan.suggested_name.trim().to_string();
    }
    if !scan.asset_type.trim().is_empty() {
        asset.asset_type = AssetType::from_input(&scan.asset_type);
    }
    if let Some(sub) = &scan.asset_subtype {
        if !sub.trim().is_empty() {
            asset.asset_subtype = Some(sub.trim().to_string());
        }
    }
    if !scan.suggested_description.trim().is_empty() {
        asset.description = Some(scan.suggested_description.trim().to_string());
    }
    if !scan.suggested_tags.is_empty() {
        asset.tags = scan.suggested_tags.clone();
    }
    if let Some(brand) = scan.brands.first() {
        if !brand.trim().is_empty() {
            asset.classification.manufacturer = Some(brand.trim().to_string());
        }
    }
    if let Some(serial) = scan.serial_candidates.first() {
        if !serial.trim().is_empty() {
            asset.classification.serial_number = Some(serial.trim().to_string());
        }
    }
}

/// Image picker + MobileCLIP scan button + scan summary. Bound to the
/// asset being edited/created; photos chosen here become `asset.images`.
#[component]
pub(crate) fn AssetScanPanel(asset: RwSignal<Asset>) -> impl IntoView {
    let file_ref = NodeRef::<leptos::html::Input>::new();
    let (scanning, set_scanning) = signal(false);
    let (scan_error, set_scan_error) = signal(String::new());
    let (last_scan, set_last_scan) = signal(Option::<AssetScanResult>::None);

    let has_images = Memo::new(move |_| !asset.with(|a| a.images.is_empty()));
    let image_count = Memo::new(move |_| asset.with(|a| a.images.len()));
    let thumbs: Memo<Vec<(usize, String)>> = Memo::new(move |_| {
        asset
            .with(|a| a.images.clone())
            .into_iter()
            .enumerate()
            .collect()
    });

    let on_pick = move |_| {
        if let Some(input) = file_ref.get() {
            let _ = input.click();
        }
    };

    let on_files = move |ev: leptos::ev::Event| {
        read_files_as_data_urls(&ev, move |url| {
            asset.update(|a| a.images.push(url));
        });
    };

    let on_scan = move |_| {
        let Some(img) = asset.with(|a| a.images.first().cloned()) else {
            return;
        };
        set_scanning.set(true);
        set_scan_error.set(String::new());
        leptos::task::spawn_local(async move {
            match scan_asset_image(img).await {
                Ok(res) => {
                    set_last_scan.set(Some(res.clone()));
                    asset.update(|a| apply_scan_to_asset(a, &res));
                }
                Err(e) => set_scan_error.set(e.to_string()),
            }
            set_scanning.set(false);
        });
    };

    view! {
        <div class="asset-scan-panel">
            <input
                type="file"
                accept="image/*"
                multiple
                style="display:none"
                node_ref=file_ref
                on:change=on_files
            />
            <div class="asset-scan-row">
                <button
                    type="button"
                    class="login-btn"
                    aria-label="Add photos of the asset"
                    on:click=on_pick
                >
                    "📷 Add photo"
                </button>
                <button
                    type="button"
                    class="login-btn"
                    aria-label="Identify asset from photo using MobileCLIP"
                    disabled=move || scanning.get() || !has_images.get()
                    on:click=on_scan
                >
                    {move || if scanning.get() { "Scanning…" } else { "✨ Scan photo" }}
                </button>
                {move || (image_count.get() > 0).then(|| view! {
                    <span class="asset-scan-count">{format!("{} photo{}", image_count.get(), if image_count.get() == 1 { "" } else { "s" })}</span>
                })}
            </div>

            {move || (!thumbs.get().is_empty()).then(|| view! {
                <div class="asset-scan-thumbs">
                    {thumbs.get().into_iter().map(|(i, url)| view! {
                        <span class="asset-scan-thumb">
                            <img src=url alt=format!("Asset photo {}", i + 1) />
                            <button
                                type="button"
                                class="asset-scan-thumb-x"
                                aria-label=format!("Remove photo {}", i + 1)
                                on:click=move |_| asset.update(|a| { if i < a.images.len() { a.images.remove(i); } })
                            >"×"</button>
                        </span>
                    }).collect::<Vec<_>>()}
                </div>
            })}

            {move || (!scan_error.get().is_empty()).then(|| view! {
                <div class="asset-scan-error" role="alert">{scan_error.get()}</div>
            })}

            {move || last_scan.get().map(|scan| {
                let top = scan.matches.first();
                view! {
                    <div class="asset-scan-summary" role="status">
                        <div class="asset-scan-summary-title">
                            "MobileCLIP result"
                            {top.map(|m| view! {
                                <span class="asset-scan-conf">{format!("{:.0}%", m.probability * 100.0)}</span>
                            })}
                        </div>
                        <div class="asset-scan-summary-body">
                            {top.map(|m| view! {
                                <div>{format!("{} · {}", m.label, m.asset_type)}</div>
                            })}
                            {(!scan.ocr_lines.is_empty()).then(|| view! {
                                <div class="asset-scan-ocr">
                                    {format!("{} text line{} read", scan.ocr_lines.len(), if scan.ocr_lines.len() == 1 { "" } else { "s" })}
                                    <span class="asset-scan-ocr-lines">
                                        {scan.ocr_lines.iter().take(3).cloned().collect::<Vec<_>>().join(" · ")}
                                    </span>
                                </div>
                            })}
                            {(!scan.serial_candidates.is_empty() || !scan.brands.is_empty()).then(|| view! {
                                <div>
                                    {(!scan.brands.is_empty()).then(|| format!("Brands: {}", scan.brands.join(", ")))}
                                    {(!scan.serial_candidates.is_empty()).then(|| format!("Refs: {}", scan.serial_candidates.join(", ")))}
                                </div>
                            })}
                            <div class="asset-scan-note">"Fields below were auto-filled — review before adding."</div>
                        </div>
                    </div>
                }
            })}
        </div>
    }
}
