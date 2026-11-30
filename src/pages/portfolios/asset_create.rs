//! Add-asset form section: mode tabs switching between the full asset
//! editor (create mode — true 1:1 with `AssetDetailView`), a bulk photo
//! batch (one asset per scanned image), and a bulk name/value/type list.

use crate::models::Asset;
use crate::pages::portfolios::{
    apply_scan_to_asset, read_files_as_data_urls, AssetDetailView,
};
use crate::server::{scan_asset_image, AssetScanResult};
use crate::types::AssetType;
use leptos::prelude::*;

/// Shared add-asset section used by all three add forms (top-level,
/// portfolio-direct, group). `draft` is the page-level in-progress asset;
/// `on_create` places a finished single asset, `on_create_many` places a
/// bulk batch. Channel fields only apply to the single-asset mode.
#[component]
pub(crate) fn AssetCreateSection(
    draft: RwSignal<Asset>,
    on_create: Callback<Asset>,
    on_create_many: Callback<Vec<Asset>>,
    on_cancel: Callback<()>,
    channel_name: RwSignal<String>,
    channel_rate: RwSignal<String>,
) -> impl IntoView {
    let (mode, set_mode) = signal(0usize);
    let can_edit = RwSignal::new(true).read_only();

    let tab = |idx: usize, label: &'static str| {
        view! {
            <button
                type="button"
                class="asset-create-tab"
                class:active=move || mode.get() == idx
                on:click=move |_| set_mode.set(idx)
            >
                {label}
            </button>
        }
    };

    view! {
        <div class="asset-create">
            <div class="asset-create-tabs">
                {tab(0, "Single asset")}
                {tab(1, "Bulk photos")}
                {tab(2, "Bulk list")}
            </div>

            {move || match mode.get() {
                0 => view! {
                    <div class="asset-create-single">
                        <div class="asset-create-channel">
                            <input class="login-input" type="text" placeholder="Channel name (optional)"
                                aria-label="Channel name"
                                prop:value=move || channel_name.get()
                                on:input=move |ev| channel_name.set(event_target_value(&ev)) />
                            <input class="login-input" type="number" placeholder="Channel nightly rate (optional)"
                                aria-label="Channel nightly rate"
                                prop:value=move || channel_rate.get()
                                on:input=move |ev| channel_rate.set(event_target_value(&ev)) />
                        </div>
                        <AssetDetailView
                            asset={draft.get_untracked()}
                            can_edit={can_edit}
                            draft_sink={Some(draft)}
                            on_create={Some(on_create)}
                            on_close={on_cancel}
                        />
                    </div>
                }.into_any(),
                1 => view! {
                    <BulkPhotoAssets on_create_many={on_create_many} />
                }.into_any(),
                _ => view! {
                    <BulkListAssets on_create_many={on_create_many} />
                }.into_any(),
            }}
        </div>
    }
}

// ── Bulk photo batch ────────────────────────────────────────────────────────

#[derive(Clone, Debug, PartialEq)]
enum BulkPhase {
    Pending,
    Scanning,
    Done,
    Failed,
}

#[derive(Clone, Debug)]
struct BulkItem {
    asset: Asset,
    phase: BulkPhase,
    scan: Option<AssetScanResult>,
}

/// Pick several photos → each becomes its own asset → MobileCLIP scans
/// them sequentially → review/edit each draft → create all at once.
#[component]
fn BulkPhotoAssets(on_create_many: Callback<Vec<Asset>>) -> impl IntoView {
    let file_ref = NodeRef::<leptos::html::Input>::new();
    let items = RwSignal::new(Vec::<BulkItem>::new());
    let (scanning_any, set_scanning_any) = signal(false);
    let next_idx = RwSignal::new(1usize);

    let scan_pending = move || {
        if scanning_any.get_untracked() {
            return;
        }
        set_scanning_any.set(true);
        leptos::task::spawn_local(async move {
            loop {
                let next = items.with(|v| {
                    v.iter()
                        .position(|i| i.phase == BulkPhase::Pending)
                        .and_then(|idx| v[idx].asset.images.first().cloned().map(|img| (idx, img)))
                });
                let Some((idx, img)) = next else { break };
                items.update(|v| v[idx].phase = BulkPhase::Scanning);
                match scan_asset_image(img).await {
                    Ok(res) => items.update(|v| {
                        v[idx].scan = Some(res.clone());
                        apply_scan_to_asset(&mut v[idx].asset, &res);
                        v[idx].phase = BulkPhase::Done;
                    }),
                    Err(_) => items.update(|v| v[idx].phase = BulkPhase::Failed),
                }
            }
            set_scanning_any.set(false);
        });
    };

    let on_pick = move |_| {
        if let Some(input) = file_ref.get() {
            let _ = input.click();
        }
    };

    let on_files = move |ev: leptos::ev::Event| {
        read_files_as_data_urls(&ev, move |url| {
            let n = next_idx.get_untracked();
            next_idx.update(|i| *i += 1);
            let mut asset = Asset::new(
                format!("Item {}", n),
                AssetType::Custom("Other".to_string()),
                0.0,
            );
            asset.images.push(url);
            items.update(|v| v.push(BulkItem { asset, phase: BulkPhase::Pending, scan: None }));
            scan_pending();
        });
    };

    let count = Memo::new(move |_| items.with(|v| v.len()));
    let scanned = Memo::new(move |_| {
        items.with(|v| v.iter().filter(|i| i.phase == BulkPhase::Done).count())
    });

    let create = move |_| {
        let assets: Vec<Asset> = items.with(|v| {
            v.iter()
                .filter(|i| !i.asset.name.trim().is_empty())
                .map(|i| i.asset.clone())
                .collect()
        });
        if !assets.is_empty() {
            on_create_many.run(assets);
        }
    };

    view! {
        <div class="asset-bulk">
            <input
                type="file"
                accept="image/*"
                multiple
                style="display:none"
                node_ref=file_ref
                on:change=on_files
            />
            <div class="asset-scan-row">
                <button type="button" class="login-btn" on:click=on_pick>"📷 Add photos"</button>
                {move || (count.get() > 0).then(|| view! {
                    <span class="asset-scan-count">
                        {format!("{} item{} · {} scanned", count.get(), if count.get() == 1 { "" } else { "s" }, scanned.get())}
                    </span>
                })}
            </div>
            <div class="asset-bulk-hint">"Each photo becomes its own asset — MobileCLIP fills in the details. Review, then create all at once."</div>

            {move || {
                let rows = items.with(|v| v.clone());
                if rows.is_empty() {
                    return view! { <div class="asset-bulk-empty">"No photos yet — pick images to start a bulk add."</div> }.into_any();
                }
                view! {
                    <div class="asset-bulk-list">
                        {rows.into_iter().enumerate().map(|(i, item)| {
                            let thumb = item.asset.images.first().cloned();
                            let phase_label = match &item.phase {
                                BulkPhase::Pending => "queued".to_string(),
                                BulkPhase::Scanning => "scanning…".to_string(),
                                BulkPhase::Done => item.scan.as_ref()
                                    .map(|s| format!("{:.0}%", s.confidence * 100.0))
                                    .unwrap_or_else(|| "scanned".to_string()),
                                BulkPhase::Failed => "scan failed".to_string(),
                            };
                            view! {
                                <div class="asset-bulk-row">
                                    <span class="asset-scan-thumb">
                                        {thumb.map(|u| view! { <img src=u alt="item" /> })}
                                    </span>
                                    <div class="asset-bulk-fields">
                                        <input
                                            type="text"
                                            class="android-input"
                                            placeholder="Asset name"
                                            prop:value=item.asset.name.clone()
                                            on:input=move |ev| {
                                                let v = event_target_value(&ev);
                                                items.update(|list| { if i < list.len() { list[i].asset.name = v; } });
                                            }
                                        />
                                        <div class="asset-bulk-row-meta">
                                            <input
                                                type="text"
                                                class="android-input"
                                                list="asset-type-options-bulk"
                                                placeholder="Type"
                                                prop:value=item.asset.asset_type.to_input_string()
                                                on:change=move |ev| {
                                                    let v = event_target_value(&ev);
                                                    items.update(|list| {
                                                        if i < list.len() {
                                                            list[i].asset.asset_type = AssetType::from_input(&v);
                                                        }
                                                    });
                                                }
                                            />
                                            <input
                                                type="number"
                                                step="0.01"
                                                class="android-input asset-bulk-value"
                                                placeholder="Value"
                                                prop:value=item.asset.purchase_value.to_string()
                                                on:change=move |ev| {
                                                    let v = event_target_value(&ev).parse::<f64>().unwrap_or(0.0);
                                                    items.update(|list| {
                                                        if i < list.len() {
                                                            list[i].asset.purchase_value = v;
                                                            list[i].asset.current_value = v;
                                                        }
                                                    });
                                                }
                                            />
                                            <span class="asset-bulk-phase">{phase_label}</span>
                                            <button
                                                type="button"
                                                class="asset-scan-thumb-x asset-bulk-remove"
                                                aria-label="Remove item"
                                                on:click=move |_| items.update(|list| { if i < list.len() { list.remove(i); } })
                                            >"×"</button>
                                        </div>
                                    </div>
                                </div>
                            }
                        }).collect::<Vec<_>>()}
                    </div>
                    <datalist id="asset-type-options-bulk">
                        {AssetType::all_labels().into_iter().map(|l| view! { <option value=l></option> }).collect::<Vec<_>>()}
                    </datalist>
                    <button type="button" class="login-btn" on:click=create>
                        {move || format!("Create {} asset{}", count.get(), if count.get() == 1 { "" } else { "s" })}
                    </button>
                }.into_any()
            }}
        </div>
    }
}

// ── Group create fields ─────────────────────────────────────────────────────

/// Title → Description → Image → bulk-name-list fields for asset-group
/// creation, shared by the top-level and per-portfolio group add forms.
/// Bulk lines use `name | description`.
#[component]
pub(crate) fn GroupCreateFields(
    name: RwSignal<String>,
    desc: RwSignal<String>,
    image: RwSignal<Option<String>>,
    bulk: RwSignal<String>,
) -> impl IntoView {
    view! {
        <input
            class="login-input"
            type="text"
            placeholder="Group name"
            aria-label="Group name"
            prop:value=move || name.get()
            on:input=move |ev| name.set(event_target_value(&ev))
        />
        <input
            class="login-input"
            type="text"
            placeholder="Description (optional)"
            aria-label="Group description"
            prop:value=move || desc.get()
            on:input=move |ev| desc.set(event_target_value(&ev))
        />
        <div class="group-image-row">
            <input
                class="login-input"
                type="file"
                accept="image/*"
                aria-label="Group image"
                on:change=move |ev| {
                    crate::pages::portfolios::read_image_as_data_url(&ev, move |url| image.set(Some(url)))
                }
            />
            {move || image.get().map(|url| view! {
                <span class="asset-scan-thumb">
                    <img src=url alt="Group" />
                    <button type="button" class="asset-scan-thumb-x"
                        aria-label="Remove group image"
                        on:click=move |_| image.set(None)>"×"</button>
                </span>
            })}
        </div>
        <details class="group-bulk">
            <summary>"Bulk add — one group per line (name | description)"</summary>
            <textarea
                class="android-input"
                rows="4"
                placeholder={"Kitchen assets | Appliances and cookware\nGarage\nMan cave | Gaming and workshop"}
                prop:value=move || bulk.get()
                on:input=move |ev| bulk.set(event_target_value(&ev))
            ></textarea>
        </details>
    }
}

// ── Bulk name/value/type list ───────────────────────────────────────────────

/// One asset per line: `Name, value, type` — value and type are optional.
/// e.g. `Mountain bike, 450, SportingGoods`
#[component]
fn BulkListAssets(on_create_many: Callback<Vec<Asset>>) -> impl IntoView {
    let (text, set_text) = signal(String::new());

    let parsed_count = Memo::new(move |_| {
        text.get()
            .lines()
            .filter(|l| !l.trim().is_empty())
            .count()
    });

    let create = move |_| {
        let assets: Vec<Asset> = text
            .get_untracked()
            .lines()
            .filter_map(|line| {
                let line = line.trim();
                if line.is_empty() {
                    return None;
                }
                let mut parts = line.splitn(3, ',');
                let name = parts.next()?.trim().to_string();
                if name.is_empty() {
                    return None;
                }
                let value = parts
                    .next()
                    .and_then(|v| v.trim().parse::<f64>().ok())
                    .unwrap_or(0.0);
                let asset_type = parts
                    .next()
                    .map(|t| AssetType::from_input(t.trim()))
                    .unwrap_or_else(|| AssetType::Custom("Other".to_string()));
                let mut a = Asset::new(name, asset_type, value);
                a.current_value = value;
                Some(a)
            })
            .collect();
        if !assets.is_empty() {
            on_create_many.run(assets);
        }
    };

    view! {
        <div class="asset-bulk">
            <div class="asset-bulk-hint">
                "One asset per line: Name, value, type — value and type are optional."
            </div>
            <textarea
                class="android-input asset-bulk-textarea"
                rows="6"
                placeholder={"Mountain bike, 450, SportingGoods\nOffice desk\nGold coin, 1200, Commodity"}
                prop:value=move || text.get()
                on:input=move |ev| set_text.set(event_target_value(&ev))
            ></textarea>
            <button type="button" class="login-btn" on:click=create disabled=move || parsed_count.get() == 0>
                {move || format!("Create {} asset{}", parsed_count.get(), if parsed_count.get() == 1 { "" } else { "s" })}
            </button>
        </div>
    }
}
