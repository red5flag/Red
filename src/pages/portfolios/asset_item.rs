use crate::models::{Asset, AssetGroup, Document};
use crate::stores::{use_app_store, use_organization_store, use_transaction_store, use_ui_store};
use crate::types::{AssetType, ViewMode};
use leptos::prelude::*;
use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc,
};
use uuid::Uuid;

use super::{
    clamp_context_menu, detect_file_type, document_icon, download_document, mobile_tab_gestures,
    name_click_handlers, pf_drop_target, phantom_edit_scope, read_images_as_data_urls,
    set_drag_tab_data, shorthand_name, single_sentence, AddChannelModal, AssetBookingControls,
    load_marketplace_listing, update_master_listing_field, AssetChannelsSection,
    AssetLinkingControls, AssetMarketplaceControls, DocModal, MarketplaceListing,
    NavTabKind, SalesProfile, UserAssignmentPanel, asset_bid_summary, asset_type_specs,
    find_asset_in_store, load_sales_profile, load_shared_info, set_asset_spec_base,
    asset_platform_setup_rows, schedule_portfolio_save, set_asset_platform_setup,
    set_asset_type_spec, find_asset_mut, SliderEdgeArrows,
};

/// Right-click "quick erasure" targets for the asset info cells — each
/// variant clears one field through the same store path its editor uses.
#[derive(Clone, Copy)]
pub(crate) enum InfoClear {
    Address,
    Org,
    Desc,
    /// (listing field key, display label)
    Listing(&'static str, &'static str),
    /// (spec key, display label)
    Spec(&'static str, &'static str),
    SpecBase,
}

pub(crate) fn asset_placeholder_url(asset_type: &AssetType, name: &str) -> String {
    let text = match asset_type {
        AssetType::RealEstate => "House",
        AssetType::Vehicle => "Car",
        AssetType::Equipment => "Gear",
        AssetType::Stock => "Stock",
        AssetType::Bond => "Bond",
        AssetType::Commodity => "Goods",
        AssetType::Digital => "Crypto",
        AssetType::IntellectualProperty => "IP",
        AssetType::Channel => "Channel",
        AssetType::Furniture => "Furniture",
        AssetType::Clothing => "Apparel",
        AssetType::Jewelry => "Jewelry",
        AssetType::Collectibles => "Collect",
        AssetType::Media => "Media",
        AssetType::ToysAndGames => "Toys",
        AssetType::SportingGoods => "Sports",
        AssetType::MusicalInstruments => "Music",
        AssetType::Baby => "Baby",
        AssetType::Pet => "Pet",
        AssetType::Electronics => "Tech",
        AssetType::AutoParts => "Parts",
        AssetType::Custom(_) => "Asset",
    };
    let seed = name.replace(' ', "+");
    let seed = if seed.len() > 12 { &seed[..12] } else { &seed };
    format!(
        "https://placehold.co/400x400/2d3748/FFF?text={}%2B{}",
        text, seed
    )
}

#[component]
pub(crate) fn AssetItem(
    asset: Asset,
    portfolio_name: String,
    #[prop(default = None)] portfolio_id: Option<Uuid>,
    #[prop(default = None)] group_id: Option<Uuid>,
    view_mode: ViewMode,
    on_select: Callback<Asset>,
    #[prop(into)] can_edit: Signal<bool>,
    #[prop(into)] can_edit_documents: Signal<bool>,
    #[prop(default = 0)] tint_index: usize,
    #[prop(default = false)] collapsible: bool,
    #[prop(default = None)] highlight: Option<Signal<Option<Uuid>>>,
) -> impl IntoView {
    let app_store = use_app_store();
    let transaction_store = use_transaction_store();
    let ui_store = use_ui_store();
    let asset_id = asset.id;
    let default_asset_images = asset.images.clone();
    let asset_images = Memo::new(move |_| {
        app_store
            .with(|s| {
                s.portfolios
                    .iter()
                    .flat_map(|p| {
                        p.assets
                            .iter()
                            .chain(p.asset_groups.iter().flat_map(|g| g.assets.iter()))
                    })
                    .find(|a| a.id == asset_id)
                    .map(|a| a.images.clone())
                    .unwrap_or_else(|| default_asset_images.clone())
            })
    });
    let asset_type_for_placeholder = asset.asset_type.clone();
    let asset_name_for_placeholder = asset.name.clone();
    let image_url: Signal<String> = Signal::derive(move || {
        asset_images.get().first().cloned().unwrap_or_else(|| {
            asset_placeholder_url(&asset_type_for_placeholder, &asset_name_for_placeholder)
        })
    });
    let max_images = if asset.organization_id.is_some() {
        100usize
    } else {
        50usize
    };
    let asset_for_highlight = asset.clone();
    let (expanded_detail, set_expanded_detail) = signal(false);
    // Which asset control panel is open: "linking", "booking", or none.
    // Only one panel can be open at a time (accordion behaviour).
    let (open_asset_panel, set_open_asset_panel) = signal(Option::<&'static str>::None);

    let (collapsed, set_collapsed) = signal(collapsible);
    let (editing_name, set_editing_name) = signal(false);
    let (editing_desc, set_editing_desc) = signal(false);
    let (asset_context_menu, set_asset_context_menu) = signal(Option::<(i32, i32)>::None);
    // Right-click menus: (x, y, image url) for slider images and
    // (x, y, target, label) for quick-erasure of asset info cells.
    let (image_ctx_menu, set_image_ctx_menu) = signal(Option::<(i32, i32, String)>::None);
    let (info_ctx_menu, set_info_ctx_menu) = signal(Option::<(i32, i32, InfoClear, String)>::None);
    let (dragged_idx, set_dragged_idx) = signal(None::<usize>);
    let (drag_over_idx, set_drag_over_idx) = signal(None::<usize>);
    let item_ref = NodeRef::<leptos::html::Div>::new();
    let name_input_ref = NodeRef::<leptos::html::Input>::new();
    let desc_input_ref = NodeRef::<leptos::html::Textarea>::new();
    let doc_slider_ref = NodeRef::<leptos::html::Div>::new();
    let image_slider_ref = NodeRef::<leptos::html::Div>::new();

    // When the parent marks this asset as highlighted, open it in the view:
    // expand the list item and scroll it into view, or select it in grid view.
    // If the search sent us here, also expand the asset detail panel and scroll
    // to the specific section (channels, bookings, etc.).
    Effect::new(move |_| {
        if let Some(h) = highlight {
            if let Some(id) = h.get() {
                if id == asset_id {
                    if view_mode == ViewMode::List {
                        set_collapsed.set(false);
                    } else {
                        on_select.run(asset_for_highlight.clone());
                    }

                    let scroll_id = app_store
                        .get_untracked()
                        .pending_scroll_target
                        .clone()
                        .and_then(|t| {
                            let is_for_me = match &t {
                                crate::stores::ScrollTarget::Asset(aid) if *aid == asset_id => true,
                                crate::stores::ScrollTarget::AssetDetail {
                                    asset_id: aid, ..
                                } if *aid == asset_id => true,
                                _ => false,
                            };
                            if !is_for_me {
                                return None;
                            }
                            if matches!(t, crate::stores::ScrollTarget::AssetDetail { .. }) {
                                set_expanded_detail.set(true);
                            }
                            match t {
                                crate::stores::ScrollTarget::Asset(_) => {
                                    Some(format!("asset-{}", asset_id))
                                }
                                crate::stores::ScrollTarget::AssetDetail {
                                    detail_type, ..
                                } => {
                                    // Map detail type to a known section id; fall back to the asset top for
                                    // generic field results.
                                    match detail_type.as_str() {
                                        "Channel" => Some(format!("asset-{}-channels", asset_id)),
                                        "Booking" => {
                                            set_open_asset_panel.set(Some("booking"));
                                            Some(format!("asset-{}-bookings", asset_id))
                                        }
                                        "Link" | "Linking" => {
                                            set_open_asset_panel.set(Some("linking"));
                                            Some(format!("asset-{}-links", asset_id))
                                        }
                                        _ => Some(format!("asset-{}", asset_id)),
                                    }
                                }
                                _ => None,
                            }
                        });

                    if let Some(scroll_id) = scroll_id {
                        app_store.update(|s| {
                            if matches!(
                                s.pending_scroll_target,
                                Some(crate::stores::ScrollTarget::Asset(_))
                                    | Some(crate::stores::ScrollTarget::AssetDetail { .. })
                            ) {
                                s.pending_scroll_target = None;
                            }
                            if s.pending_asset_detail == Some(asset_id) {
                                s.pending_asset_detail = None;
                            }
                        });
                        crate::utils::dom::scroll_to_id(&scroll_id);
                    } else if let Some(el) = item_ref.get() {
                        el.scroll_into_view();
                    }
                }
            }
        }
    });
    let (show_add_user, set_show_add_user) = signal(false);
    let (show_add_role, set_show_add_role) = signal(false);
    let (show_add_org, set_show_add_org) = signal(false);
    let (show_move_to_portfolio, set_show_move_to_portfolio) = signal(false);
    let (show_move_to_group, set_show_move_to_group) = signal(false);
    let (show_add_transaction, set_show_add_transaction) = signal(false);
    let (confirm_asset_remove, set_confirm_asset_remove) = signal(false);
    let (show_add_channel, set_show_add_channel) = signal(false);
    let (asset_target_portfolio_id, set_asset_target_portfolio_id) = signal(String::new());
    let (asset_target_group_id, set_asset_target_group_id) = signal(String::new());
    let (asset_org_id, set_asset_org_id) = signal(String::new());
    // Form fields for add user
    let (new_user_name, set_new_user_name) = signal(String::new());
    let (new_user_email, set_new_user_email) = signal(String::new());
    // Form fields for add role
    let (new_role_name, set_new_role_name) = signal(String::new());
    let (new_role_desc, set_new_role_desc) = signal(String::new());
    // Form fields for add org
    let (new_org_name, set_new_org_name) = signal(String::new());
    // Form fields for add transaction
    let (new_tx_amount, set_new_tx_amount) = signal(String::new());
    let (new_tx_desc, set_new_tx_desc) = signal(String::new());
    let (new_tx_type, set_new_tx_type) = signal(crate::types::TransactionType::Purchase);
    let (edit_name, set_edit_name) = signal(asset.name.clone());
    let (edit_desc, set_edit_desc) = signal(asset.description.clone().unwrap_or_default());
    let (edit_loc, set_edit_loc) = signal(asset.location.clone().unwrap_or_default());
    // Shared "Sales" data point — one set of listing criteria pushed to
    // every marketplace; per-store details live in the channel sections.
    let sales_init: SalesProfile = asset
        .metadata
        .get("sales")
        .cloned()
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default();
    let (edit_sales_price, set_edit_sales_price) = signal(sales_init.price);
    let (edit_sales_condition, set_edit_sales_condition) = signal(sales_init.condition);
    let (edit_sales_tags, set_edit_sales_tags) = signal(sales_init.tags.join(", "));
    let (edit_org_id, set_edit_org_id) = signal(
        asset
            .organization_id
            .map(|id| id.to_string())
            .unwrap_or_default(),
    );
    let (editing_type_build, set_editing_type_build) = signal(false);
    let (editing_address, set_editing_address) = signal(false);
    let (editing_org, set_editing_org) = signal(false);
    // Marketplace listing-setup cell editor — (platform key, field key).
    let (editing_pset, set_editing_pset) = signal(Option::<(&'static str, &'static str)>::None);
    let (pset_buf, set_pset_buf) = signal(String::new());
    let (address_suggestions, set_address_suggestions) = signal(Vec::<String>::new());

    // Phantom-click dismissal for the inline cell editors + detail panel:
    // a press outside the editor's data-pf-edit-scope element is consumed
    // (never reaches the element underneath) and closes the editor.
    // Tokens are leaked once per component so they can be shared as
    // &'static str across the nested view closures (~50 bytes each).
    let cell_scope_token: &'static str =
        Box::leak(format!("ai-cell-{}", asset_id).into_boxed_str());
    let detail_scope_token: &'static str =
        Box::leak(format!("ai-detail-{}", asset_id).into_boxed_str());
    {
        let alive = phantom_edit_scope(
            detail_scope_token.to_string(),
            move || expanded_detail.get_untracked(),
            move || set_expanded_detail.set(false),
        );
        on_cleanup(move || alive.store(false, std::sync::atomic::Ordering::Relaxed));
    }

    // Focus the inline header editors as soon as they mount.
    Effect::new(move |_| {
        if editing_name.get() {
            if let Some(el) = name_input_ref.get() {
                let _ = el.focus();
            }
        }
    });
    Effect::new(move |_| {
        if editing_desc.get() {
            if let Some(el) = desc_input_ref.get() {
                let _ = el.focus();
            }
        }
    });

    // Local state for the inline document dropdown below the asset slider.
    #[derive(Clone)]
    enum DocModalTarget {
        Add,
        View(Document),
    }
    let doc_modal_version = Arc::new(AtomicU64::new(0));
    let (doc_modal_state, set_doc_modal_state) = signal(Option::<(u64, DocModalTarget)>::None);
    let (doc_action_menu, set_doc_action_menu) = signal(Option::<(i32, i32)>::None);
    // Click-drag scrolling for the document strip:
    // Some((start_client_x, start_scroll_left, moved_past_threshold))
    let (doc_scroll_drag, set_doc_scroll_drag) = signal(Option::<(f64, i32, bool)>::None);
    // Set when a drag ends; the trailing click is swallowed so cards don't open.
    let (doc_drag_suppress_click, set_doc_drag_suppress_click) = signal(false);
    let open_doc_modal = Callback::new({
        let version = doc_modal_version.clone();
        let set_state = set_doc_modal_state;
        move |target: DocModalTarget| {
            let v = version.fetch_add(1, Ordering::SeqCst);
            set_state.set(Some((v, target)));
        }
    });

    // External triggers (e.g. context menu "Add Document") open the dropdown in Add mode.
    Effect::new({
        let open = open_doc_modal.clone();
        move |_| {
            if ui_store.with(|s| s.is_doc_modal_open(asset_id)) {
                open.run(DocModalTarget::Add);
                ui_store.update(|s| s.close_doc_modal(asset_id));
            }
        }
    });

    let can_edit_here = can_edit;
    let can_edit_documents_here = can_edit_documents;

    // Snapshots used to re-sync the edit buffers when an editor opens, so a
    // cancelled edit doesn't leave stale text behind.
    let sync_name = asset.name.clone();
    let sync_desc = asset.description.clone().unwrap_or_default();
    let sync_loc = asset.location.clone().unwrap_or_default();

    let begin_text_edit = {
        let sync_name = sync_name.clone();
        let sync_desc = sync_desc.clone();
        let sync_loc = sync_loc.clone();
        move |which: u8| {
            if !can_edit_here.get() {
                return;
            }
            set_editing_type_build.set(false);
            set_editing_address.set(false);
            set_editing_org.set(false);
            set_editing_pset.set(None);
            set_editing_name.set(false);
            set_editing_desc.set(false);
            set_edit_name.set(sync_name.clone());
            set_edit_desc.set(sync_desc.clone());
            set_edit_loc.set(sync_loc.clone());
            if which == 0 {
                set_editing_name.set(true);
            } else {
                set_editing_desc.set(true);
            }
            set_collapsed.set(false);
        }
    };

    let (name_click, name_dblclick) = name_click_handlers(
        move || set_collapsed.update(|v| *v = !*v),
        {
            let begin = begin_text_edit.clone();
            move || begin(0)
        },
    );
    let (desc_click, desc_dblclick) = name_click_handlers(
        move || set_collapsed.update(|v| *v = !*v),
        {
            let begin = begin_text_edit.clone();
            move || begin(1)
        },
    );
    let user_id = app_store.get().current_user.id;
    let assigned_workers = asset.assigned_workers.clone();
    let can_reorder_images = Memo::new(move |_| {
        can_edit_here.get() || can_edit_documents_here.get() || assigned_workers.contains(&user_id)
    });
    // doc sort: 0 = recent, 1 = name
    let (_doc_sort, _set_doc_sort) = signal(0u8);
    let (_detail_tab, _set_detail_tab) = signal(0u8);

    let asset_id = asset.id;
    let pname = portfolio_name.clone();
    let docs = asset.documents.clone();
    let _doc_count = docs.len();

    // Reactive document list for this asset (read from store so it updates on add)
    let asset_docs_reactive = Memo::new(move |_| {
        app_store
            .with(|s| {
                s.portfolios
                    .iter()
                    .flat_map(|p| {
                        p.assets
                            .iter()
                            .chain(p.asset_groups.iter().flat_map(|g| g.assets.iter()))
                    })
                    .find(|a| a.id == asset_id)
                    .map(|a| a.documents.clone())
                    .unwrap_or_default()
            })
    });

    // Marketplace listing media selection — tap-and-hold on a doc card or
    // image thumb toggles inclusion. `None` set = legacy "all images".
    let listing_image_set = Memo::new(move |_| -> Option<std::collections::HashSet<String>> {
        app_store.with(|s| {
            s.portfolios
                .iter()
                .flat_map(|p| {
                    p.assets
                        .iter()
                        .chain(p.asset_groups.iter().flat_map(|g| g.assets.iter()))
                })
                .find(|a| a.id == asset_id)
                .and_then(|a| a.metadata.get("listing_images").and_then(|v| v.as_array()))
                .map(|arr| {
                    arr.iter()
                        .filter_map(|x| x.as_str().map(String::from))
                        .collect()
                })
        })
    });

    // Deep-link from search: open the requested document in the dropdown.
    Effect::new({
        let open = open_doc_modal.clone();
        move |_| {
            if let Some(did) = app_store.with(|s| s.pending_doc_view) {
                if let Some(doc) = asset_docs_reactive
                    .get()
                    .iter()
                    .find(|d| d.id == did)
                    .cloned()
                {
                    open.run(DocModalTarget::View(doc));
                    app_store.update(|s| s.pending_doc_view = None);
                    crate::utils::dom::scroll_to_id(&format!("doc-card-{}", did));
                }
            }
        }
    });

    // Reactive image list for this asset
    let default_asset_images = asset.images.clone();
    let asset_images = Memo::new(move |_| {
        app_store
            .with(|s| {
                s.portfolios
                    .iter()
                    .flat_map(|p| {
                        p.assets
                            .iter()
                            .chain(p.asset_groups.iter().flat_map(|g| g.assets.iter()))
                    })
                    .find(|a| a.id == asset_id)
                    .map(|a| a.images.clone())
                    .unwrap_or_else(|| default_asset_images.clone())
            })
    });

    let add_image = Callback::new(move |url: String| {
        if let Some(pid) = portfolio_id {
            app_store.update(|s| {
                if let Some(p) = s.get_portfolio_mut(pid) {
                    let all: Vec<_> = p
                        .assets
                        .iter_mut()
                        .chain(p.asset_groups.iter_mut().flat_map(|g| g.assets.iter_mut()))
                        .collect();
                    for a in all {
                        if a.id == asset_id && a.images.len() < max_images {
                            a.images.push(url.clone());
                            break;
                        }
                    }
                }
            });
        }
    });

    // Tap-and-hold toggles marketplace-listing inclusion for a document.
    let toggle_doc_listing = Callback::new(move |did: Uuid| {
        app_store.update(|s| {
            for p in s.portfolios.iter_mut() {
                for a in p
                    .assets
                    .iter_mut()
                    .chain(p.asset_groups.iter_mut().flat_map(|g| g.assets.iter_mut()))
                {
                    if a.id == asset_id {
                        if let Some(d) = a.documents.iter_mut().find(|d| d.id == did) {
                            d.listing_enabled = !d.listing_enabled;
                        }
                        return;
                    }
                }
            }
        });
    });

    // Tap-and-hold toggles marketplace-listing inclusion for an image URL.
    // `metadata["listing_images"]` holds the enabled set; absent = all on.
    let toggle_image_listing = Callback::new(move |url: String| {
        app_store.update(|s| {
            for p in s.portfolios.iter_mut() {
                for a in p
                    .assets
                    .iter_mut()
                    .chain(p.asset_groups.iter_mut().flat_map(|g| g.assets.iter_mut()))
                {
                    if a.id != asset_id {
                        continue;
                    }
                    let mut set: Vec<String> = a
                        .metadata
                        .get("listing_images")
                        .and_then(|v| v.as_array())
                        .map(|arr| {
                            arr.iter()
                                .filter_map(|x| x.as_str().map(String::from))
                                .collect()
                        })
                        .unwrap_or_else(|| a.images.clone());
                    if let Some(i) = set.iter().position(|u| *u == url) {
                        set.remove(i);
                    } else {
                        set.push(url.clone());
                    }
                    a.metadata["listing_images"] = serde_json::json!(set);
                    return;
                }
            }
        });
    });

    let reorder_images = Callback::new(move |args: (usize, usize)| {
        let (from, to) = args;
        if from == to {
            return;
        }
        if let Some(pid) = portfolio_id {
            app_store.update(|s| {
                if let Some(p) = s.get_portfolio_mut(pid) {
                    let all: Vec<_> = p
                        .assets
                        .iter_mut()
                        .chain(p.asset_groups.iter_mut().flat_map(|g| g.assets.iter_mut()))
                        .collect();
                    for a in all {
                        if a.id == asset_id && from < a.images.len() && to < a.images.len() {
                            let item = a.images.remove(from);
                            let to_index = if from < to { to - 1 } else { to };
                            a.images.insert(to_index, item);
                        }
                    }
                }
            });
        }
    });

    let a_name = asset.name.clone();
    let a_addr = Memo::new(move |_| {
        app_store
            .with(|s| {
                s.portfolios
                    .iter()
                    .flat_map(|p| {
                        p.assets
                            .iter()
                            .chain(p.asset_groups.iter().flat_map(|g| g.assets.iter()))
                    })
                    .find(|a| a.id == asset_id)
                    .and_then(|a| a.location.clone())
                    .unwrap_or_default()
            })
    });
    let a_addr_grid = Memo::new(move |_| {
        let addr = a_addr.get();
        if addr.is_empty() {
            "\u{00A0}".to_string()
        } else {
            addr
        }
    });
    let a_name_tx = a_name.clone();
    let a_org_id = asset.organization_id;
    let addr_datalist_id = format!("addr-datalist-{}", asset_id);
    let organization_store = use_organization_store();

    // Permission-based flags for linking and booking controls
    let current_user_id = app_store.with(|s| s.current_user.id);
    let can_link = move || {
        if a_org_id.is_none() {
            return can_edit.get();
        }
        let oid = a_org_id.unwrap();
        organization_store.with(|s| {
            s.user_has_perm_in_org(
                oid,
                current_user_id,
                &crate::models::Perm::EditDirectAssetLinking,
            ) || s.user_has_perm_in_org(
                oid,
                current_user_id,
                &crate::models::Perm::EditChannels,
            )
        })
    };
    let can_book = move || {
        if a_org_id.is_none() {
            return can_edit.get();
        }
        let oid = a_org_id.unwrap();
        organization_store.with(|s| {
            s.user_has_perm_in_org(
                oid,
                current_user_id,
                &crate::models::Perm::CreateDirectAssetBookings,
            ) || s.user_has_perm_in_org(
                oid,
                current_user_id,
                &crate::models::Perm::CreateBookings,
            )
        })
    };

    let can_view_images = move || {
        if a_org_id.is_none() {
            return true;
        }
        let oid = a_org_id.unwrap();
        organization_store.with(|s| {
            s.user_has_perm_in_org(
                oid,
                current_user_id,
                &crate::models::Perm::ViewAssetImages,
            )
        })
    };
    let can_upload_images = move || {
        if a_org_id.is_none() {
            return can_edit.get();
        }
        let oid = a_org_id.unwrap();
        organization_store.with(|s| {
            s.user_has_perm_in_org(
                oid,
                current_user_id,
                &crate::models::Perm::UploadAssetImages,
            )
        })
    };
    let can_view_documents = move || {
        if a_org_id.is_none() {
            return true;
        }
        let oid = a_org_id.unwrap();
        organization_store.with(|s| {
            s.user_has_perm_in_org(
                oid,
                current_user_id,
                &crate::models::Perm::ViewAssetDocuments,
            ) || s.user_has_perm_in_org(oid, current_user_id, &crate::models::Perm::ViewDocuments)
        })
    };
    let can_upload_documents = move || {
        if a_org_id.is_none() {
            return can_edit_documents.get();
        }
        let oid = a_org_id.unwrap();
        organization_store.with(|s| {
            s.user_has_perm_in_org(
                oid,
                current_user_id,
                &crate::models::Perm::UploadAssetDocuments,
            ) || s.user_has_perm_in_org(oid, current_user_id, &crate::models::Perm::UploadDocuments)
        })
    };
    let can_view_linking = move || {
        if a_org_id.is_none() {
            return can_link();
        }
        let oid = a_org_id.unwrap();
        organization_store.with(|s| {
            s.user_has_perm_in_org(
                oid,
                current_user_id,
                &crate::models::Perm::ViewDirectAssetLinking,
            ) || s.user_has_perm_in_org(
                oid,
                current_user_id,
                &crate::models::Perm::EditDirectAssetLinking,
            ) || s.user_has_perm_in_org(oid, current_user_id, &crate::models::Perm::ViewChannels)
                || s.user_has_perm_in_org(oid, current_user_id, &crate::models::Perm::EditChannels)
                || can_link()
        })
    };
    let can_view_booking = move || {
        if a_org_id.is_none() {
            return can_book();
        }
        let oid = a_org_id.unwrap();
        organization_store.with(|s| {
            s.user_has_perm_in_org(
                oid,
                current_user_id,
                &crate::models::Perm::ViewDirectAssetBookings,
            ) || s.user_has_perm_in_org(oid, current_user_id, &crate::models::Perm::ViewBookings)
                || s.user_has_perm_in_org(
                    oid,
                    current_user_id,
                    &crate::models::Perm::CreateDirectAssetBookings,
                )
                || s.user_has_perm_in_org(
                    oid,
                    current_user_id,
                    &crate::models::Perm::CreateBookings,
                )
                || can_book()
        })
    };
    let can_view_general_info = move || {
        if a_org_id.is_none() {
            return true;
        }
        let oid = a_org_id.unwrap();
        organization_store.with(|s| {
            s.user_has_perm_in_org(
                oid,
                current_user_id,
                &crate::models::Perm::ViewAssetGeneralInformation,
            )
        })
    };
    let can_view_content =
        move || can_view_images() || can_view_documents() || can_view_general_info();
    if !can_view_content() {
        return ().into_any();
    }

    let a_org_name = move || {
        organization_store.with(|s| {
            s.organizations
                .iter()
                .find(|o| Some(o.id) == a_org_id)
                .map(|o| o.name.clone())
                .unwrap_or_else(|| "—".to_string())
        })
    };
    let available_orgs = Memo::new(move |_| {
        organization_store.with(|s| {
            s.organizations
                .iter()
                .filter(|o| o.members.contains(&current_user_id) || o.owner_id == current_user_id)
                .cloned()
                .collect::<Vec<_>>()
        })
    });
    let asset_name_for_confirm = asset.name.clone();
    let (_asset_name_signal, _set_asset_name) = signal(a_name.clone());
    // snapshot values for the detail panel
    let a_type = asset.asset_type.to_input_string();
    let a_type_grid = a_type.clone();
    let a_subtype_grid = asset
        .asset_subtype
        .clone()
        .unwrap_or_else(|| "—".to_string());
    let _a_desc = asset.description.clone().unwrap_or_else(|| "—".to_string());
    let a_status_badges = asset.status_badges();
    let a_status_label = a_status_badges
        .iter()
        .map(|(label, value)| format!("{}: {}", label, value))
        .collect::<Vec<_>>()
        .join(", ");
    let _a_purchase_val = asset.purchase_value;
    let a_current_val = asset.current_value;
    let a_uuid = asset.id;
    let child_asset_count = Memo::new(move |_| {
        app_store
            .with(|s| {
                s.portfolios
                    .iter()
                    .flat_map(|p| {
                        p.assets
                            .iter()
                            .chain(p.asset_groups.iter().flat_map(|g| g.assets.iter()))
                    })
                    .filter(|a| a.parent_asset_id == Some(asset_id))
                    .count()
            })
    });
    let _a_pl = asset.profit_loss;
    let _a_pl_pct = asset.profit_loss_percent;
    let _a_revenue = asset.revenue;
    let _a_pl_cls = if asset.profit_loss >= 0.0 {
        "positive"
    } else {
        "negative"
    };
    let _a_purchase_date = asset.purchase_date.format("%d %b %Y").to_string();

    // OpenStreetMap/Nominatim address autocomplete generation counter.
    let address_gen = Arc::new(AtomicU64::new(0));

    // Persist the owning portfolio to RocksDB after asset field changes —
    // debounced so bursts of inline edits collapse into one write.
    let persist_portfolio = move || {
        if let Some(pid) = portfolio_id {
            schedule_portfolio_save(app_store, pid);
        }
    };

    // Master (Red) marketplace listing — its contents are edited inline in
    // the detail grid below; the full per-marketplace form lives in the
    // Marketplace accordion. When no listing exists yet the cells show the
    // listing that would be created — seeded from this asset's own info —
    // so the values visibly acquire from the parent asset.
    let listing_detail = Memo::new(move |_| {
        app_store.with(|s| {
            load_marketplace_listing(s, asset_id, "Red").or_else(|| {
                find_asset_in_store(s, asset_id).map(|a| {
                    let sales = load_sales_profile(s, asset_id);
                    let shared = load_shared_info(s, asset_id);
                    MarketplaceListing::from_asset(&a, &sales, &shared, "Red")
                })
            })
        })
    });
    let listing_exists = Memo::new(move |_| {
        app_store.with(|s| load_marketplace_listing(s, asset_id, "Red").is_some())
    });
    // Highest active bid across all marketplace listings + which platforms
    // it sits on — drives the BID PRICE cell beside LIST PRICE.
    let bid_summary = Memo::new(move |_| {
        app_store.with(|s| asset_bid_summary(s, asset_id))
    });

    // Type & Build-governed spec rows — property beds/baths, machinery
    // serial/hours, etc. Editable inline below and inside each listing form.
    // The label reflects the effective spec base (override or own type).
    let type_specs = Memo::new(move |_| {
        app_store.with(|s| {
            find_asset_in_store(s, asset_id).map(|a| asset_type_specs(&a))
        })
    });
    // Marketplace listing-setup fields stored on the asset — the parent
    // values every marketplace listing inherits when its form seeds.
    // Grouped per platform for the detail grid below the spec rows.
    let pset_rows = Memo::new(move |_| {
        app_store.with(|s| {
            find_asset_in_store(s, asset_id)
                .map(|a| asset_platform_setup_rows(&a))
                .unwrap_or_default()
        })
    });
    let save_pset = move || {
        if let Some((mp, f)) = editing_pset.get_untracked() {
            let buf = pset_buf.get_untracked();
            app_store.update(|s| set_asset_platform_setup(s, asset_id, mp, f, buf));
            persist_portfolio();
        }
        set_editing_pset.set(None);
    };
    // The asset's OWN Type & Build (not the spec-base override) for the
    // TYPE & BUILD cell inside the specs section — reactive so the display
    // updates after save_type_build writes the store.
    let own_type_build = Memo::new(move |_| {
        app_store.with(|s| {
            find_asset_in_store(s, asset_id).map(|a| {
                (
                    a.asset_type.display_label(),
                    a.asset_subtype.clone().unwrap_or_else(|| "—".to_string()),
                )
            })
        })
    });
    let listing_field_value = |l: &MarketplaceListing, f: &str| -> String {
        match f {
            "title" => l.title.clone(),
            "price" => l.price.clone(),
            "condition" => l.condition.clone(),
            "location" => l.location.clone(),
            "description" => l.description.clone(),
            _ => String::new(),
        }
    };
    let (editing_listing_field, set_editing_listing_field) = signal(Option::<&'static str>::None);
    let (edit_listing_buf, set_edit_listing_buf) = signal(String::new());
    let save_listing_field = move || {
        if let Some(f) = editing_listing_field.get_untracked() {
            let buf = edit_listing_buf.get_untracked();
            app_store.update(|s| {
                if matches!(f, "title" | "price" | "condition" | "location" | "description") {
                    update_master_listing_field(s, asset_id, f, buf);
                } else {
                    // Type & Build spec fields persist on the asset itself.
                    set_asset_type_spec(s, asset_id, f, buf);
                }
            });
            persist_portfolio();
        }
        set_editing_listing_field.set(None);
    };

    // Right-click "Remove image" — drops just this photo from the asset
    // (and from the marketplace listing_images selection), never the asset.
    let remove_image = Callback::new(move |url: String| {
        app_store.update(|s| {
            if let Some(a) = find_asset_mut(s, asset_id) {
                a.images.retain(|u| u != &url);
                if let Some(obj) = a.metadata.as_object_mut() {
                    if let Some(arr) = obj
                        .get_mut("listing_images")
                        .and_then(|v| v.as_array_mut())
                    {
                        arr.retain(|v| v.as_str() != Some(url.as_str()));
                    }
                }
                a.updated_at = chrono::Utc::now();
            }
        });
        persist_portfolio();
    });

    // Right-click "quick erasure" on asset info cells — clears one field
    // through the same store path its inline editor uses.
    let clear_info = move |target: InfoClear| {
        app_store.update(|s| match target {
            InfoClear::Address => {
                if let Some(a) = find_asset_mut(s, asset_id) {
                    a.location = None;
                    a.updated_at = chrono::Utc::now();
                }
            }
            InfoClear::Org => {
                if let Some(a) = find_asset_mut(s, asset_id) {
                    a.organization_id = None;
                    a.updated_at = chrono::Utc::now();
                }
            }
            InfoClear::Desc => {
                if let Some(a) = find_asset_mut(s, asset_id) {
                    a.description = None;
                    a.updated_at = chrono::Utc::now();
                }
            }
            InfoClear::Listing(f, _) => {
                update_master_listing_field(s, asset_id, f, String::new())
            }
            InfoClear::Spec(k, _) => set_asset_type_spec(s, asset_id, k, String::new()),
            InfoClear::SpecBase => set_asset_spec_base(s, asset_id, String::new()),
        });
        persist_portfolio();
    };

    // Type combobox — one always-visible field holding "Type / Build"
    // text; the dropdown lists every known type/build pair plus the typed
    // text itself for custom entries. The draft re-syncs from the saved
    // asset whenever the field isn't focused, which also reverts it
    // after Escape.
    let (tb_buf, set_tb_buf) = signal(String::new());
    let (tb_dd, set_tb_dd) = signal(false);
    let (tb_hi, set_tb_hi) = signal(0usize);
    let (tb_focused, set_tb_focused) = signal(false);
    Effect::new(move |_| {
        if !tb_focused.get() {
            if let Some((t, st)) = own_type_build.get() {
                set_tb_buf.set(if st == "—" {
                    t
                } else {
                    format!("{} / {}", t, st)
                });
            }
        }
    });
    let tb_opts = Memo::new(move |_| {
        let typed = tb_buf.get().trim().to_lowercase();
        let mut opts: Vec<String> = Vec::new();
        for l in AssetType::all_labels() {
            let t = AssetType::from_input(l);
            let label = t.display_label();
            if typed.is_empty() || label.to_lowercase().contains(&typed) {
                opts.push(label.clone());
            }
            for s in t.common_subtypes() {
                let pair = format!("{} / {}", label, s);
                if typed.is_empty() || pair.to_lowercase().contains(&typed) {
                    opts.push(pair);
                }
            }
        }
        // Keep the saved custom pair selectable even though it isn't in
        // the known lists.
        if let Some((t, st)) = own_type_build.get() {
            let cur = if st == "—" { t } else { format!("{} / {}", t, st) };
            if (typed.is_empty() || cur.to_lowercase().contains(&typed))
                && !opts.iter().any(|o| o.eq_ignore_ascii_case(&cur))
            {
                opts.push(cur);
            }
        }
        // Offer the typed text itself first when it isn't an exact match,
        // so custom type/build entries are selectable.
        let raw = tb_buf.get();
        let raw_t = raw.trim();
        if !raw_t.is_empty() && !opts.iter().any(|o| o.eq_ignore_ascii_case(raw_t)) {
            opts.insert(0, raw_t.to_string());
        }
        opts
    });
    let clear_other_editors = move || {
        set_editing_name.set(false);
        set_editing_desc.set(false);
        set_editing_address.set(false);
        set_editing_org.set(false);
        set_editing_pset.set(None);
        set_editing_listing_field.set(None);
    };
    let save_type_build = move || {
        let raw = tb_buf.get_untracked();
        let raw = raw.trim();
        if raw.is_empty() {
            return;
        }
        let (t, st) = match raw.split_once('/') {
            Some((t, s)) => (AssetType::from_input(t), s.trim().to_string()),
            None => (AssetType::from_input(raw), String::new()),
        };
        let st = if st == "—" { String::new() } else { st };
        app_store.update(|s| {
            for p in s.portfolios.iter_mut() {
                let all: Vec<_> = p
                    .assets
                    .iter_mut()
                    .chain(p.asset_groups.iter_mut().flat_map(|g| g.assets.iter_mut()))
                    .collect();
                for a in all {
                    if a.id == asset_id {
                        a.asset_type = t;
                        a.asset_subtype = if st.trim().is_empty() {
                            None
                        } else {
                            Some(st.trim().to_string())
                        };
                        a.updated_at = chrono::Utc::now();
                        return;
                    }
                }
            }
        });
        persist_portfolio();
        set_editing_type_build.set(false);
    };

    let save_address = move || {
        let l = edit_loc.get();
        app_store.update(|s| {
            for p in s.portfolios.iter_mut() {
                let all: Vec<_> = p
                    .assets
                    .iter_mut()
                    .chain(p.asset_groups.iter_mut().flat_map(|g| g.assets.iter_mut()))
                    .collect();
                for a in all {
                    if a.id == asset_id {
                        a.location = if l.trim().is_empty() {
                            None
                        } else {
                            Some(l.clone())
                        };
                        a.updated_at = chrono::Utc::now();
                        return;
                    }
                }
            }
        });
        persist_portfolio();
        set_editing_address.set(false);
        set_address_suggestions.set(Vec::new());
    };

    let save_org = move || {
        let oid_str = edit_org_id.get();
        let oid = if oid_str.trim().is_empty() {
            None
        } else {
            Uuid::parse_str(&oid_str).ok()
        };
        app_store.update(|s| {
            for p in s.portfolios.iter_mut() {
                let all: Vec<_> = p
                    .assets
                    .iter_mut()
                    .chain(p.asset_groups.iter_mut().flat_map(|g| g.assets.iter_mut()))
                    .collect();
                for a in all {
                    if a.id == asset_id {
                        a.organization_id = oid;
                        a.updated_at = chrono::Utc::now();
                        return;
                    }
                }
            }
        });
        persist_portfolio();
        set_editing_org.set(false);
    };

    let save_edit = move || {
        let n = edit_name.get();
        let d = edit_desc.get();
        let l = edit_loc.get();
        let sales = SalesProfile {
            price: edit_sales_price.get(),
            condition: edit_sales_condition.get(),
            tags: edit_sales_tags
                .get()
                .split(',')
                .map(|t| t.trim().to_string())
                .filter(|t| !t.is_empty())
                .collect(),
        };
        if n.trim().is_empty() {
            return;
        }
        app_store.update(|s| {
            for p in s.portfolios.iter_mut() {
                let all: Vec<_> = p
                    .assets
                    .iter_mut()
                    .chain(p.asset_groups.iter_mut().flat_map(|g| g.assets.iter_mut()))
                    .collect();
                for a in all {
                    if a.id == asset_id {
                        a.name = n.clone();
                        a.description = if d.trim().is_empty() {
                            None
                        } else {
                            Some(d.clone())
                        };
                        a.location = if l.trim().is_empty() {
                            None
                        } else {
                            Some(l.clone())
                        };
                        // Persist the shared Sales data point alongside the
                        // asset — marketplaces read this single record.
                        if let Ok(v) = serde_json::to_value(&sales) {
                            if !a.metadata.is_object() {
                                a.metadata = serde_json::json!({});
                            }
                            if let Some(obj) = a.metadata.as_object_mut() {
                                obj.insert("sales".to_string(), v);
                            }
                        }
                        return;
                    }
                }
            }
        });
        persist_portfolio();
        set_editing_name.set(false);
        set_editing_desc.set(false);
    };

    // Phantom-click dismissal for the inline cell editors + detail panel:
    // a press outside the editor's data-pf-edit-scope element is consumed
    // (never reaches the element underneath), saves any open text edits,
    // and closes the editor.
    {
        let save_for_dismiss = save_edit.clone();
        let alive = phantom_edit_scope(
            cell_scope_token.to_string(),
            move || {
                editing_name.get_untracked()
                    || editing_desc.get_untracked()
                    || editing_type_build.get_untracked()
                    || editing_address.get_untracked()
                    || editing_org.get_untracked()
                    || editing_listing_field.get_untracked().is_some()
                    || editing_pset.get_untracked().is_some()
            },
            move || {
                save_for_dismiss();
                set_editing_name.set(false);
                set_editing_desc.set(false);
                set_editing_type_build.set(false);
                set_editing_address.set(false);
                set_editing_org.set(false);
                save_listing_field();
                save_pset();
            },
        );
        on_cleanup(move || alive.store(false, std::sync::atomic::Ordering::Relaxed));
    }

    let add_doc = move |n: String| {
        if n.trim().is_empty() {
            return;
        }
        let uploaded_by = app_store.with(|s| s.current_user.id);
        let ft = detect_file_type(&n);
        let doc = crate::models::Document {
            id: Uuid::new_v4(),
            name: n.clone(),
            file_type: ft,
            url: "#".to_string(),
            uploaded_at: chrono::Utc::now(),
            uploaded_by,
            content: None,
            listing_enabled: false,
        };
        app_store.update(|s| {
            for p in s.portfolios.iter_mut() {
                let all: Vec<_> = p
                    .assets
                    .iter_mut()
                    .chain(p.asset_groups.iter_mut().flat_map(|g| g.assets.iter_mut()))
                    .collect();
                for a in all {
                    if a.id == asset_id {
                        a.documents.push(doc.clone());
                        return;
                    }
                }
            }
        });
    };
    let add_cb = if can_upload_documents() {
        Some(Callback::new(add_doc))
    } else {
        None
    };

    let upload_doc = move |doc: crate::models::Document| {
        app_store.update(|s| {
            for p in s.portfolios.iter_mut() {
                let all: Vec<_> = p
                    .assets
                    .iter_mut()
                    .chain(p.asset_groups.iter_mut().flat_map(|g| g.assets.iter_mut()))
                    .collect();
                for a in all {
                    if a.id == asset_id {
                        a.documents.push(doc);
                        return;
                    }
                }
            }
        });
    };
    let upload_cb = if can_upload_documents() {
        Some(Callback::new(upload_doc))
    } else {
        None
    };

    let asset_id_for_assign = asset_id;
    let portfolio_id_for_assign = portfolio_id;
    let toggle_asset_assignment = Callback::new(move |uid: Uuid| {
        let aid = asset_id_for_assign;
        app_store.update(|s| {
            for p in s.portfolios.iter_mut() {
                let all: Vec<_> = p
                    .assets
                    .iter_mut()
                    .chain(p.asset_groups.iter_mut().flat_map(|g| g.assets.iter_mut()))
                    .collect();
                for a in all {
                    if a.id == aid {
                        if a.assigned_workers.contains(&uid) {
                            a.assigned_workers.retain(|&id| id != uid);
                        } else {
                            a.assigned_workers.push(uid);
                        }
                        return;
                    }
                }
            }
        });
        if let Some(pid) = portfolio_id_for_assign {
            schedule_portfolio_save(app_store, pid);
        }
    });

    let get_asset_assigned_users = move || {
        app_store
            .with(|s| {
                s.portfolios
                    .iter()
                    .flat_map(|p| {
                        p.assets
                            .iter()
                            .chain(p.asset_groups.iter().flat_map(|g| g.assets.iter()))
                    })
                    .find(|a| a.id == asset_id)
                    .map(|a| a.assigned_workers.clone())
                    .unwrap_or_default()
            })
    };
    let get_org_users = move || organization_store.with(|s| s.organization_users.clone());

    let tint_style = format!(
        "background: rgba(255,255,255,{});",
        (tint_index as f64 * 0.1).min(0.9)
    );

    let (touch_start, touch_move, touch_end) = mobile_tab_gestures(
        NavTabKind::Asset,
        asset_id,
        a_name.clone(),
        move |x, y| {
            if can_edit_here.get() {
                set_asset_context_menu.set(Some((x, y)));
            }
        },
        move || set_asset_context_menu.set(None),
    );

    // Drop target (both grid and list modes):
    // asset→asset creates a new group with both; portfolio→asset moves the
    // asset into that portfolio; group→asset moves the asset into that group;
    // org→asset assigns the asset to that org.
    let (drop_hover, set_drop_hover) = signal(false);
    let a_name_for_group = a_name.clone();
    let (d_over, d_leave, d_drop) = pf_drop_target(
        set_drop_hover,
        |k| matches!(
            k,
            NavTabKind::Asset
                | NavTabKind::Portfolio
                | NavTabKind::AssetGroup
                | NavTabKind::Organization
        ),
        move |tab, _rel_y| match tab.kind {
            NavTabKind::Asset if tab.id != asset_id => {
                if let Some(tp) = portfolio_id {
                    let short = |s: &str| -> String { s.chars().take(24).collect() };
                    let gname = format!("{} & {}", short(&tab.name), short(&a_name_for_group));
                    let mut g = AssetGroup::new(gname);
                    let gid = g.id;
                    app_store.update(|s| {
                        if let Some(p) = s.get_portfolio_mut(tp) {
                            p.asset_groups.push(g);
                        }
                    });
                    app_store.update(|s| {
                        s.move_asset_to_group(tab.id, tp, gid);
                        s.move_asset_to_group(asset_id, tp, gid);
                    });
                }
            }
            NavTabKind::Portfolio => {
                app_store.update(|s| {
                    s.move_asset_to_portfolio(asset_id, tab.id);
                });
            }
            NavTabKind::AssetGroup => {
                app_store.update(|s| {
                    let gp = s
                        .portfolios
                        .iter()
                        .find(|p| p.asset_groups.iter().any(|g| g.id == tab.id))
                        .map(|p| p.id);
                    if let Some(gp) = gp {
                        s.move_asset_to_group(asset_id, gp, tab.id);
                    }
                });
            }
            NavTabKind::Organization => {
                app_store.update(|s| {
                    s.set_asset_organization(asset_id, Some(tab.id));
                });
            }
            _ => {}
        },
    );

    if view_mode == ViewMode::Grid {
        let asset_for_click = asset.clone();
        let short_name = shorthand_name(&a_name);
        let a_name_grid_drag = a_name.clone();
        view! {
            <div class="asset-grid-card" node_ref=item_ref style={tint_style.clone()} aria-label={format!("Asset {}. Type {}. In {}", a_name, a_type_grid, pname)} on:click=move |_| on_select.run(asset_for_click.clone())
                class:drop-hover={move || drop_hover.get()}
                on:dragover=d_over
                on:dragleave=d_leave
                on:drop=d_drop
                on:touchstart=touch_start
                on:touchmove=touch_move
                on:touchend=touch_end
                draggable="true"
                on:dragstart=move |ev: leptos::ev::DragEvent| {
                    ev.stop_propagation();
                    set_drag_tab_data(&ev, &NavTabKind::Asset, asset_id, &a_name_grid_drag);
                }
            >
                <img class="asset-grid-image" src={image_url} alt={a_name.clone()} />
                <div class="asset-grid-name">{short_name}</div>
            </div>
        }.into_any()
    } else {
        let asset_id_for_toggle = asset_id;
        let content_id = format!("ai-content-{}", asset_id);
        let content_id_for_header = content_id.clone();
        let a_name_header = a_name.clone();
        let a_type_header = a_type_grid.clone();
        let a_val_header = a_current_val;
        let a_desc_header = single_sentence(&sync_desc);
        let (asset_name_signal, _set_asset_name) = signal(a_name.clone());
        let a_name_list_drag = a_name.clone();
        let a_name_list_aria = a_name.clone();
        view! {
        <div class="ai-item"
            id={format!("asset-{}", asset_id)}
            node_ref=item_ref
            class:ai-item-expanded={move || expanded_detail.get()}
            class:ai-item-collapsible={collapsible}
            class:ai-item-collapsed={move || collapsed.get()}
            class:drop-hover={move || drop_hover.get()}
            style={tint_style.clone()}
            aria-label=move || { let addr = a_addr.get(); format!("Asset {}. Type {}. In {}. {}", a_name_list_aria, a_type_grid, pname, if addr.is_empty() { "No address set" } else { addr.as_str() }) }
            draggable="true"
            on:dragover=d_over
            on:dragleave=d_leave
            on:drop=d_drop
            on:dragstart=move |ev: leptos::ev::DragEvent| {
                ev.stop_propagation();
                set_drag_tab_data(&ev, &NavTabKind::Asset, asset_id, &a_name_list_drag);
            }
            on:contextmenu=move |ev: leptos::ev::MouseEvent| {
                if can_edit_here.get() {
                    ev.prevent_default();
                    ev.stop_propagation();
                    set_asset_context_menu.set(Some((ev.client_x(), ev.client_y())));
                }
            }
            on:touchstart=touch_start
            on:touchmove=touch_move
            on:touchend=touch_end
        >
            {move || if collapsible {
                view! {
                    <div class="ai-collapsible-header"
                        id={format!("ai-header-{}", asset_id_for_toggle)}
                        role="button"
                        tabindex="0"
                        aria-expanded={move || !collapsed.get()}
                        aria-controls={content_id_for_header.clone()}
                        aria-label={format!("Asset {}. Type {}. {}", a_name_header, a_type_header, if collapsed.get() { "Collapsed" } else { "Expanded" })}
                        on:click=move |_| if !(editing_name.get() || editing_desc.get()) { set_collapsed.update(|v| *v = !*v) }
                        on:keydown=move |ev: leptos::ev::KeyboardEvent| {
                            if ev.key() == "Enter" || ev.key() == " " {
                                ev.prevent_default();
                                if !(editing_name.get() || editing_desc.get()) { set_collapsed.update(|v| *v = !*v); }
                            }
                        }
                    >
                        <img class="ai-list-image" src={image_url} alt={a_name_header.clone()} />
                        <div class="ai-collapsible-summary">
                            {let a_name_slot = a_name_header.clone();
                            let nc = name_click.clone();
                            let nd = name_dblclick.clone();
                            move || if can_edit_here.get() && editing_name.get() {
                                view! {
                                    <input class="pf-edit-input pf-edit-name-md" placeholder="Asset name"
                                        aria-label="Asset name"
                                        attr:data-pf-edit-scope=cell_scope_token
                                        node_ref=name_input_ref
                                        prop:value=move || edit_name.get()
                                        on:input=move |ev| set_edit_name.set(event_target_value(&ev))
                                        on:keydown=move |ev| {
                                            if ev.key() == "Enter" { save_edit(); }
                                            else if ev.key() == "Escape" { set_editing_name.set(false); set_editing_desc.set(false); }
                                        }
                                    />
                                }.into_any()
                            } else {
                                view! {
                                    <div class="ai-collapsible-name" on:click={nc.clone()} on:dblclick={nd.clone()}>{a_name_slot.clone()}</div>
                                }.into_any()
                            }}
                            {let a_desc_slot = a_desc_header.clone();
                            let dc = desc_click.clone();
                            let dd = desc_dblclick.clone();
                            move || if can_edit_here.get() && editing_desc.get() {
                                view! {
                                    <textarea class="pf-edit-input pf-edit-desc" placeholder="Description" rows="3"
                                        aria-label="Description"
                                        attr:data-pf-edit-scope=cell_scope_token
                                        node_ref=desc_input_ref
                                        prop:value=move || edit_desc.get()
                                        on:input=move |ev| set_edit_desc.set(event_target_value(&ev))
                                        on:keydown=move |ev| {
                                            if ev.key() == "Enter" && !ev.shift_key() { ev.prevent_default(); save_edit(); }
                                            else if ev.key() == "Escape" { set_editing_name.set(false); set_editing_desc.set(false); }
                                        }
                                    ></textarea>
                                }.into_any()
                            } else if !a_desc_slot.is_empty() {
                                view! {
                                    <div class="ai-collapsible-desc" on:click={dc.clone()} on:dblclick={dd.clone()}
                                        on:contextmenu=move |ev: leptos::ev::MouseEvent| {
                                            if can_edit_here.get_untracked() {
                                                ev.prevent_default();
                                                ev.stop_propagation();
                                                let (x, y) = clamp_context_menu(ev.client_x(), ev.client_y());
                                                set_info_ctx_menu.set(Some((x, y, InfoClear::Desc, "description".to_string())));
                                            }
                                        }>{a_desc_slot.clone()}</div>
                                }.into_any()
                            } else { ().into_any() }}
                            <div class="ai-collapsible-meta">{format!("{} · ${:.2} · {}", a_type_header, a_val_header, a_status_label)}</div>
                            {let channel_count = asset.channel_ids.len();
                            let channel_ids = asset.channel_ids.clone();
                            move || if !channel_ids.is_empty() {
                                view! {
                                    <div class="ai-channel-count" title={format!("{} channel(s)", channel_count)}>
                                        {format!("{} channel{}", channel_count, if channel_count == 1 { "" } else { "s" })}
                                    </div>
                                }.into_any()
                            } else { ().into_any() }}
                        </div>
                        <span class="ai-collapsible-arrow" aria-hidden="true">
                            {move || if collapsed.get() { "▶" } else { "▼" }}
                        </span>
                    </div>
                }.into_any()
            } else { ().into_any() }}
            <div class="ai-list-card" id={content_id.clone()}>
                <div class="ai-list-body">
                    // Image slider with upload outline
                    <div class="ai-image-slider" node_ref=image_slider_ref class:ai-perm-hidden={move || !can_view_images()} on:click=|ev| ev.stop_propagation()
                        on:wheel=move |ev: leptos::ev::WheelEvent| {
                            if let Some(el) = image_slider_ref.get() {
                                if el.scroll_width() > el.client_width() {
                                    ev.prevent_default();
                                    let d = if ev.delta_y() != 0.0 { ev.delta_y() } else { ev.delta_x() };
                                    let px = if ev.delta_mode() == 1 { d * 33.0 } else { d };
                                    el.set_scroll_left(el.scroll_left() + px as i32);
                                }
                            }
                        }>
                        {{
                            let a_name_slider = a_name.clone();
                            move || {
                                let images = asset_images.get();
                                let count = images.len();
                                let can_add = count < max_images;
                                let a_name_add = a_name_slider.clone();
                                let a_name_images = a_name_slider.clone();
                                view! {
                                    {if can_add {
                                        view! {
                                            <div class="ai-image-slider-item ai-image-add-card" class:ai-perm-hidden={move || !can_upload_images()} aria-label={format!("Add image to {} (max {})", a_name_add, max_images)}>
                                                <input
                                                    type="file"
                                                    accept="image/*"
                                                    multiple
                                                    class="ai-image-file-input"
                                                    on:change=move |ev| {
                                                        read_images_as_data_urls(&ev, {
                                                            let add_image = add_image.clone();
                                                            move |url| add_image.run(url)
                                                        });
                                                    }
                                                />
                                                <span class="ai-image-add-icon">"➕"</span>
                                                <span class="ai-image-add-label">"Image"</span>
                                            </div>
                                        }.into_any()
                                    } else { ().into_any() }}
                                    <For
                                        each=move || { asset_images.get().into_iter().enumerate().collect::<Vec<_>>() }
                                        key=|(_, url)| url.clone()
                                        children=move |(idx, url): (usize, String)| {
                                            let a_name_images = a_name_images.clone();
                                            let is_dragged = move || dragged_idx.get() == Some(idx);
                                            let is_drag_over = move || drag_over_idx.get() == Some(idx) && dragged_idx.get() != Some(idx);
                                            let url_listed = url.clone();
                                            let url_touch = url.clone();
                                            let url_mouse = url.clone();
                                            let url_ctx = url.clone();
                                            let img_listed = move || {
                                                listing_image_set.with(|set| {
                                                    set.as_ref()
                                                        .map(|s| s.contains(&url_listed))
                                                        .unwrap_or(true)
                                                })
                                            };
                                            // Tap-and-hold (500ms) toggles
                                            // marketplace listing inclusion.
                                            let (img_hold_down, set_img_hold_down) = signal(false);
                                            let arm_img_hold = move |u: String| {
                                                set_img_hold_down.set(true);
                                                leptos::task::spawn_local(async move {
                                                    gloo_timers::future::TimeoutFuture::new(500).await;
                                                    if img_hold_down.get_untracked()
                                                        && can_edit_here.get_untracked()
                                                    {
                                                        toggle_image_listing.run(u);
                                                    }
                                                });
                                            };
                                            view! {
                                                <div class="ai-image-slider-item"
                                                    class:ai-image-dragging={is_dragged}
                                                    class:ai-image-drag-over={is_drag_over}
                                                    class:ai-image-listed=img_listed
                                                    draggable={move || if can_reorder_images.get() { "true" } else { "false" }}
                                                    on:touchstart=move |ev: leptos::ev::TouchEvent| {
                                                        ev.stop_propagation();
                                                        arm_img_hold(url_touch.clone());
                                                    }
                                                    on:touchend=move |_| set_img_hold_down.set(false)
                                                    on:touchcancel=move |_| set_img_hold_down.set(false)
                                                    on:touchmove=move |_| set_img_hold_down.set(false)
                                                    on:mousedown=move |ev: leptos::ev::MouseEvent| {
                                                        if ev.button() == 0 {
                                                            arm_img_hold(url_mouse.clone());
                                                        }
                                                    }
                                                    on:mouseup=move |_| set_img_hold_down.set(false)
                                                    on:mouseleave=move |_| set_img_hold_down.set(false)
                                                    on:dragstart=move |ev: leptos::ev::DragEvent| {
                                                        ev.stop_propagation();
                                                        set_img_hold_down.set(false);
                                                        set_dragged_idx.set(Some(idx));
                                                    }
                                                    on:dragover=move |ev: leptos::ev::DragEvent| {
                                                        ev.prevent_default();
                                                        set_drag_over_idx.set(Some(idx));
                                                    }
                                                    on:dragleave=move |_| { set_drag_over_idx.set(None); }
                                                    on:drop=move |ev: leptos::ev::DragEvent| {
                                                        ev.prevent_default();
                                                        if let Some(from) = dragged_idx.get() {
                                                            if from != idx {
                                                                reorder_images.run((from, idx));
                                                            }
                                                        }
                                                        set_drag_over_idx.set(None);
                                                        set_dragged_idx.set(None);
                                                    }
                                                    on:dragend=move |_| {
                                                        set_drag_over_idx.set(None);
                                                        set_dragged_idx.set(None);
                                                    }
                                                    on:contextmenu=move |ev: leptos::ev::MouseEvent| {
                                                        if can_edit_here.get_untracked() {
                                                            ev.prevent_default();
                                                            ev.stop_propagation();
                                                            let (x, y) = clamp_context_menu(ev.client_x(), ev.client_y());
                                                            set_image_ctx_menu.set(Some((x, y, url_ctx.clone())));
                                                        }
                                                    }
                                                >
                                                    <img class="ai-image-slider-img" src={url} alt={format!("Image of {}", a_name_images)} />
                                                </div>
                                            }
                                        }
                                    />
                                }.into_any()
                            }
                        }}
                    </div>
                    // Horizontal document slider with + Document card
                    <div class="ai-slider-edge">
                    <div class="ai-doc-slider" node_ref=doc_slider_ref class:ai-perm-hidden={move || !can_view_documents()} class:ai-doc-dragging=move || doc_scroll_drag.get().map(|d| d.2).unwrap_or(false)
                        on:click=move |ev| {
                            ev.stop_propagation();
                            set_doc_drag_suppress_click.set(false);
                        }
                        on:mousedown=move |ev: leptos::ev::MouseEvent| {
                            if ev.button() == 0 {
                                ev.prevent_default(); // no text selection at drag start
                            }
                        }
                        on:pointerdown=move |ev: leptos::ev::PointerEvent| {
                            set_doc_drag_suppress_click.set(false);
                            if ev.pointer_type() != "mouse" || ev.button() != 0 {
                                return;
                            }
                            let Some(el) = doc_slider_ref.get() else { return };
                            if el.scroll_width() <= el.client_width() + 4 {
                                return;
                            }
                            set_doc_scroll_drag.set(Some((ev.client_x() as f64, el.scroll_left(), false)));
                            let _ = el.set_pointer_capture(ev.pointer_id());
                        }
                        on:pointermove=move |ev: leptos::ev::PointerEvent| {
                            let Some((sx, ss, moved)) = doc_scroll_drag.get() else { return };
                            if ev.buttons() & 1 == 0 {
                                set_doc_scroll_drag.set(None);
                                return;
                            }
                            let dx = ev.client_x() as f64 - sx;
                            if !moved && dx.abs() > 5.0 {
                                set_doc_scroll_drag.set(Some((sx, ss, true)));
                            }
                            if let Some(el) = doc_slider_ref.get() {
                                el.set_scroll_left((ss as f64 - dx) as i32);
                            }
                            if dx.abs() > 5.0 {
                                ev.prevent_default();
                            }
                        }
                        on:pointerup=move |_| {
                            if let Some((_, _, moved)) = doc_scroll_drag.get_untracked() {
                                if moved {
                                    set_doc_drag_suppress_click.set(true);
                                }
                            }
                            set_doc_scroll_drag.set(None);
                        }
                        on:pointercancel=move |_| set_doc_scroll_drag.set(None)
                        on:wheel=move |ev: leptos::ev::WheelEvent| {
                            if let Some(el) = doc_slider_ref.get() {
                                if el.scroll_width() > el.client_width() {
                                    ev.prevent_default();
                                    let d = if ev.delta_y() != 0.0 { ev.delta_y() } else { ev.delta_x() };
                                    let px = if ev.delta_mode() == 1 { d * 33.0 } else { d };
                                    el.set_scroll_left(el.scroll_left() + px as i32);
                                }
                            }
                        }>
                        // Search/Add card (always first) — opens a small option menu
                        <div class="ai-doc-slider-item ai-doc-add-card"
                            aria-label={format!("Search or add documents for {}", a_name)}
                            on:click=move |ev: leptos::ev::MouseEvent| {
                                ev.stop_propagation();
                                if doc_drag_suppress_click.get_untracked() {
                                    return;
                                }
                                let (x, y) = clamp_context_menu(ev.client_x(), ev.client_y());
                                set_doc_action_menu.set(Some((x, y)));
                            }>
                            <div class="ai-doc-slider-thumb">"+"</div>
                            <div class="ai-doc-slider-name">"Docs"</div>
                            <div class="ai-doc-slider-type">""</div>
                        </div>
                        <For
                            each=move || asset_docs_reactive.get()
                            key=|doc| doc.id
                            children=move |doc| {
                                let icon = document_icon(&doc.file_type);
                                let ft = doc.file_type.to_uppercase();
                                let dname = doc.name.clone();
                                let short_name = if dname.len() > 18 {
                                    format!("{}...", &dname[..15])
                                } else {
                                    dname.clone()
                                };
                                let doc_for_view = doc.clone();
                                let doc_id = doc.id;
                                let (doc_ctx_menu_x, set_doc_ctx_menu_x) = signal(0i32);
                                let (doc_ctx_menu_y, set_doc_ctx_menu_y) = signal(0i32);
                                let (show_doc_ctx_menu, set_show_doc_ctx_menu) = signal(false);
                                let (show_tooltip, set_show_tooltip) = signal(false);
                                let (tooltip_x, set_tooltip_x) = signal(0i32);
                                let (tooltip_y, set_tooltip_y) = signal(0i32);
                                let tooltip_text = dname.clone();

                                // Tap-and-hold (500ms) toggles marketplace
                                // listing inclusion for this document.
                                let (doc_hold_down, set_doc_hold_down) = signal(false);
                                let (doc_hold_fired, set_doc_hold_fired) = signal(false);
                                let (doc_hold_touch, set_doc_hold_touch) = signal(false);
                                let doc_is_listed = Memo::new(move |_| {
                                    asset_docs_reactive.with(|docs| {
                                        docs.iter().any(|d| d.id == doc_id && d.listing_enabled)
                                    })
                                });
                                let arm_doc_hold = move || {
                                    set_doc_hold_fired.set(false);
                                    set_doc_hold_down.set(true);
                                    leptos::task::spawn_local(async move {
                                        gloo_timers::future::TimeoutFuture::new(500).await;
                                        // A drag-scroll in progress must not count as a hold.
                                        let dragging = doc_scroll_drag
                                            .get_untracked()
                                            .map(|d| d.2)
                                            .unwrap_or(false);
                                        if doc_hold_down.get_untracked() && !dragging {
                                            set_doc_hold_fired.set(true);
                                            if can_edit_here.get_untracked() {
                                                toggle_doc_listing.run(doc_id);
                                            }
                                        }
                                    });
                                };

                                // Deep-link from search: open this specific document and scroll its card into view.
                                Effect::new({
                                    let open = open_doc_modal.clone();
                                    let doc = doc_for_view.clone();
                                    move |_| {
                                        if app_store.with(|s| s.pending_doc_view) == Some(doc_id) {
                                            open.run(DocModalTarget::View(doc.clone()));
                                            app_store.update(|s| s.pending_doc_view = None);
                                            crate::utils::dom::scroll_to_id(&format!("doc-card-{}", doc_id));
                                        }
                                    }
                                });

                                let update_tooltip_pos = {
                                    let set_x = set_tooltip_x.clone();
                                    let set_y = set_tooltip_y.clone();
                                    let text = tooltip_text.clone();
                                    move |ev: leptos::ev::MouseEvent| {
                                        let Some(window) = web_sys::window() else { return; };
                                        let Some(vw) = window.inner_width().ok().and_then(|v| v.as_f64()) else { return; };
                                        let Some(vh) = window.inner_height().ok().and_then(|v| v.as_f64()) else { return; };
                                        let offset = 12.0;
                                        let (mut tx, mut ty) = (ev.client_x() as f64 + offset, ev.client_y() as f64 + offset);
                                        let char_count = text.chars().count();
                                        let lines = ((char_count + 29) / 30).max(1).min(5);
                                        let tw = ((char_count.min(30) as f64 * 7.0 + 16.0)).min(200.0);
                                        let th = lines as f64 * 14.0 + 8.0;
                                        if tx + tw > vw { tx = (ev.client_x() as f64 - tw - offset).max(4.0); }
                                        if ty + th > vh { ty = (ev.client_y() as f64 - th - offset).max(4.0); }
                                        set_x.set(tx as i32);
                                        set_y.set(ty as i32);
                                    }
                                };
                                view! {
                                    <div class="ai-doc-slider-item"
                                        id={format!("doc-card-{}", doc_id)}
                                        class:ai-doc-listed=move || doc_is_listed.get()
                                        aria-label={format!("View document {}. Type {}", dname, ft)}
                                        on:click=move |_| {
                                            if doc_drag_suppress_click.get_untracked() {
                                                return;
                                            }
                                            if doc_hold_fired.get_untracked() {
                                                set_doc_hold_fired.set(false);
                                                return;
                                            }
                                            open_doc_modal.run(DocModalTarget::View(doc_for_view.clone()));
                                        }
                                        on:contextmenu=move |ev: leptos::ev::MouseEvent| {
                                            ev.prevent_default();
                                            ev.stop_propagation();
                                            if doc_hold_fired.get_untracked() {
                                                return;
                                            }
                                            if doc_hold_touch.get_untracked() && doc_hold_down.get_untracked() {
                                                // Touch long-press fired contextmenu
                                                // before the hold timer — toggle here.
                                                set_doc_hold_fired.set(true);
                                                set_doc_hold_down.set(false);
                                                if can_edit_here.get_untracked() {
                                                    toggle_doc_listing.run(doc_id);
                                                }
                                                return;
                                            }
                                            let (x, y) = clamp_context_menu(ev.client_x(), ev.client_y());
                                            set_doc_ctx_menu_x.set(x);
                                            set_doc_ctx_menu_y.set(y);
                                            set_show_doc_ctx_menu.set(true);
                                        }
                                        on:touchstart=move |ev: leptos::ev::TouchEvent| {
                                            ev.stop_propagation();
                                            set_doc_hold_touch.set(true);
                                            arm_doc_hold();
                                        }
                                        on:touchend=move |_| set_doc_hold_down.set(false)
                                        on:touchcancel=move |_| set_doc_hold_down.set(false)
                                        on:touchmove=move |_| set_doc_hold_down.set(false)
                                        on:mousedown=move |ev: leptos::ev::MouseEvent| {
                                            if ev.button() == 0 {
                                                set_doc_hold_touch.set(false);
                                                arm_doc_hold();
                                            }
                                        }
                                        on:mouseup=move |_| set_doc_hold_down.set(false)
                                        on:mouseenter={
                                            let update_tooltip_pos = update_tooltip_pos.clone();
                                            move |ev: leptos::ev::MouseEvent| {
                                                if doc_scroll_drag.get_untracked().map(|d| d.2).unwrap_or(false) {
                                                    return;
                                                }
                                                set_show_tooltip.set(true);
                                                update_tooltip_pos(ev);
                                            }
                                        }
                                        on:mousemove=move |ev: leptos::ev::MouseEvent| {
                                            if doc_scroll_drag.get_untracked().map(|d| d.2).unwrap_or(false) {
                                                return;
                                            }
                                            update_tooltip_pos(ev);
                                        }
                                        on:mouseleave=move |_| {
                                            set_doc_hold_down.set(false);
                                            set_show_tooltip.set(false);
                                        }
                                    >
                                        <div class="ai-doc-slider-thumb">{icon}</div>
                                        <div class="ai-doc-slider-name">{short_name}</div>
                                        <div class="ai-doc-slider-type">{ft.clone()}</div>
                                        {move || if show_tooltip.get() {
                                            let text = tooltip_text.clone();
                                            view! {
                                                <div class="ai-doc-tooltip"
                                                    style=move || format!("left:{}px;top:{}px", tooltip_x.get(), tooltip_y.get())>
                                                    {text}
                                                </div>
                                            }.into_any()
                                        } else { ().into_any() }}
                                    </div>
                                    // Document context menu
                                    {move || if show_doc_ctx_menu.get() {
                                        let dx = doc_ctx_menu_x.get();
                                        let dy = doc_ctx_menu_y.get();
                                        let doc_for_download = doc.clone();
                                        let open_doc_name = dname.clone();
                                        view! {
                                            <div class="context-menu-overlay" on:click=move |_| set_show_doc_ctx_menu.set(false)
                                                on:contextmenu=move |ev: leptos::ev::MouseEvent| {
                                                    ev.prevent_default();
                                                    ev.stop_propagation();
                                                    set_show_doc_ctx_menu.set(false);
                                                }>
                                                <div class="context-menu" style={format!("left: {}px; top: {}px;", dx, dy)}>
                                                    <button class="context-menu-item"
                                                        on:click=move |_| {
                                                            set_show_doc_ctx_menu.set(false);
                                                            ui_store.update(|s| s.open_nav_tab("document", doc_id, &open_doc_name));
                                                        }
                                                    >"🗔 Open in New Tab"</button>
                                                    {move || if can_edit_here.get() {
                                                        view! {
                                                            <button class="context-menu-item"
                                                                on:click=move |_| {
                                                                    set_show_doc_ctx_menu.set(false);
                                                                    toggle_doc_listing.run(doc_id);
                                                                }
                                                            >"🛒 Toggle marketplace listing"</button>
                                                        }.into_any()
                                                    } else { ().into_any() }}
                                                    <button class="context-menu-item"
                                                        on:click=move |_| {
                                                            set_show_doc_ctx_menu.set(false);
                                                            download_document(&doc_for_download);
                                                        }
                                                    >"📥 Export / Download"</button>
                                                    {move || if can_edit_here.get() {
                                                        view! {
                                                            <button class="context-menu-item danger"
                                                                on:click=move |_| {
                                                                    set_show_doc_ctx_menu.set(false);
                                                                    if let Some(pid) = portfolio_id {
                                                                        app_store.update(|s| { s.remove_document_from_asset(pid, asset_id, doc_id); });
                                                                        persist_portfolio();
                                                                    }
                                                                }
                                                            >"🗑 Remove"</button>
                                                        }.into_any()
                                                    } else { ().into_any() }}
                                                </div>
                                            </div>
                                        }.into_any()
                                    } else { ().into_any() }}
                                }
                            }
                        />
                    </div>
                    <SliderEdgeArrows slider=doc_slider_ref refresh=Signal::derive(move || asset_docs_reactive.get().len()) />
                    </div>
                    // Document search/add option menu from the first slider tile
                    {move || doc_action_menu.get().map(|(x, y)| view! {
                        <div class="context-menu-overlay" on:click=move |_| set_doc_action_menu.set(None)>
                            <div class="context-menu" style={format!("left: {}px; top: {}px;", x, y)}>
                                <button class="context-menu-item"
                                    on:click=move |_| {
                                        set_doc_action_menu.set(None);
                                        ui_store.update(|s| s.open_search());
                                    }
                                >"🔍 Search documents"</button>
                                <button class="context-menu-item" class:ai-perm-hidden={move || !can_upload_documents()}
                                    on:click=move |_| {
                                        set_doc_action_menu.set(None);
                                        open_doc_modal.run(DocModalTarget::Add);
                                    }
                                >"📄 Add document"</button>
                            </div>
                        </div>
                    }.into_any())}
                    // Inline document dropdown — appears under the document slider
                    <div class="ai-doc-dropdown">
                        <For
                            each=move || { doc_modal_state.get().into_iter().collect::<Vec<_>>() }
                            key=|item| item.0
                            children=move |item| {
                                let (_, target) = item;
                                let close = {
                                    let set_state = set_doc_modal_state;
                                    move || set_state.set(None)
                                };
                                match target {
                                    DocModalTarget::Add => view! {
                                        <DocModal
                                            entity_id={asset_id}
                                            title={asset_name_signal.get()}
                                            on_close=close
                                            can_edit={can_edit_documents_here.get()}
                                            on_add={add_cb.clone()}
                                            on_upload={upload_cb.clone()}
                                            portfolio_id={portfolio_id}
                                            group_id={group_id}
                                            asset_id={Some(asset_id)}
                                            add_only={true}
                                        />
                                    }.into_any(),
                                    DocModalTarget::View(doc) => view! {
                                        <DocModal
                                            entity_id={asset_id}
                                            title={doc.name.clone()}
                                            on_close=close
                                            can_edit={can_edit_documents_here.get()}
                                            on_add={None}
                                            portfolio_id={portfolio_id}
                                            group_id={group_id}
                                            asset_id={Some(asset_id)}
                                            initial_doc={Some(doc)}
                                        />
                                    }.into_any(),
                                }
                            }
                        />
                    </div>
                    // Detail grid inline (always visible)
                    <div class="pf-detail-grid pf-detail-grid-inline" class:ai-perm-hidden={move || !can_view_general_info()}>
                        <div class="pf-detail-cell" on:dblclick=move |_| { if can_edit_here.get() { set_editing_name.set(false); set_editing_desc.set(false); set_editing_type_build.set(false); set_editing_org.set(false); set_editing_pset.set(None); set_editing_address.set(true); } }
                            on:contextmenu=move |ev: leptos::ev::MouseEvent| {
                                if can_edit_here.get_untracked() {
                                    ev.prevent_default();
                                    ev.stop_propagation();
                                    let (x, y) = clamp_context_menu(ev.client_x(), ev.client_y());
                                    set_info_ctx_menu.set(Some((x, y, InfoClear::Address, "address".to_string())));
                                }
                            }>
                            <span class="pf-detail-label">"ADDRESS"</span>
                            {move || if can_edit_here.get() && editing_address.get() {
                                view! {
                                    <div style="display:flex;flex-direction:column;gap:4px;" attr:data-pf-edit-scope=cell_scope_token>
                                        <input class="pf-edit-input pf-edit-detail" type="text" list={addr_datalist_id.clone()}
                                            prop:value=move || edit_loc.get()
                                            on:input={
                                                let address_gen = address_gen.clone();
                                                move |ev| {
                                                    let v = event_target_value(&ev);
                                                    set_edit_loc.set(v.clone());
                                                    if v.trim().len() < 3 {
                                                        set_address_suggestions.set(Vec::new());
                                                        return;
                                                    }
                                                    let gen = address_gen.fetch_add(1, Ordering::SeqCst) + 1;
                                                    let address_gen = address_gen.clone();
                                                    let query = v.clone();
                                                    leptos::task::spawn_local(async move {
                                                        gloo_timers::future::TimeoutFuture::new(300).await;
                                                        if address_gen.load(Ordering::SeqCst) != gen {
                                                            return;
                                                        }
                                                        match crate::server::openmaps_autocomplete(query).await {
                                                            Ok(sugs) => set_address_suggestions.set(sugs),
                                                            Err(_) => set_address_suggestions.set(Vec::new()),
                                                        }
                                                    });
                                                }
                                            }
                                            on:change=move |_| save_address()
                                            on:keydown=move |ev: leptos::ev::KeyboardEvent| { if ev.key() == "Escape" { set_editing_address.set(false); } }
                                        />
                                        <datalist id={addr_datalist_id.clone()}>
                                            {move || address_suggestions.get().into_iter().map(|s| view! { <option value={s.clone()}>{s.clone()}</option> }).collect::<Vec<_>>()}
                                        </datalist>
                                        <button class="view-btn" on:click=move |_| { set_editing_address.set(false); set_address_suggestions.set(Vec::new()); }>"Cancel"</button>
                                    </div>
                                }.into_any()
                            } else {
                                view! { <span class="pf-detail-value">{move || a_addr_grid.get()}</span> }.into_any()
                            }}
                        </div>
                        <div class="pf-detail-cell" on:dblclick=move |_| { if can_edit_here.get() { set_editing_name.set(false); set_editing_desc.set(false); set_editing_type_build.set(false); set_editing_address.set(false); set_editing_pset.set(None); set_editing_org.set(true); } }
                            on:contextmenu=move |ev: leptos::ev::MouseEvent| {
                                if can_edit_here.get_untracked() {
                                    ev.prevent_default();
                                    ev.stop_propagation();
                                    let (x, y) = clamp_context_menu(ev.client_x(), ev.client_y());
                                    set_info_ctx_menu.set(Some((x, y, InfoClear::Org, "organization".to_string())));
                                }
                            }>
                            <span class="pf-detail-label">"ORGANIZATION"</span>
                            {move || if can_edit_here.get() && editing_org.get() {
                                view! {
                                    <select class="pf-edit-input pf-edit-detail"
                                        attr:data-pf-edit-scope=cell_scope_token
                                        prop:value=move || edit_org_id.get()
                                        on:change=move |ev| { set_edit_org_id.set(event_target_value(&ev)); save_org(); }
                                        on:focusout=move |_| set_editing_org.set(false)>
                                        <option value="">"(None)"</option>
                                        {move || available_orgs.get().into_iter().map(|o| view! {
                                            <option value={o.id.to_string()} selected=move || edit_org_id.get() == o.id.to_string()>{o.name.clone()}</option>
                                        }).collect::<Vec<_>>()}
                                    </select>
                                }.into_any()
                            } else {
                                view! { <span class="pf-detail-value">{a_org_name()}</span> }.into_any()
                            }}
                        </div>
                        <div class="pf-detail-cell">
                            <span class="pf-detail-label">"PRICE"</span>
                            <span class="pf-detail-value">{format!("${:.2}", a_current_val)}</span>
                        </div>
                        <div class="pf-detail-cell">
                            <span class="pf-detail-label">"# ASSETS"</span>
                            <span class="pf-detail-value">{move || child_asset_count.get().to_string()}</span>
                        </div>
                        <div class="pf-detail-cell" title={a_uuid.to_string()}>
                            <span class="pf-detail-label">"UUID"</span>
                            <span class="pf-detail-value">{a_uuid.to_string().chars().take(8).collect::<String>()}</span>
                        </div>
                        {move || {
                            let detail = listing_detail.get();
                            let status: &str = if listing_exists.get() {
                                detail
                                    .as_ref()
                                    .map(|l| match l.effective_status() {
                                        "published" => "Published",
                                        "bidding" => "Bidding",
                                        "sold" => "Sold",
                                        "draft" => "Draft",
                                        _ => "Listed",
                                    })
                                    .unwrap_or("—")
                            } else {
                                "—"
                            };
                            let mk_cell = move |label: &'static str, field: &'static str| -> AnyView {
                                let detail_dbl = detail.clone();
                                let detail_disp = detail.clone();
                                let is_editing = move || editing_listing_field.get() == Some(field);
                                let clamp2 = matches!(field, "location" | "description");
                                let center = field == "description";
                                let clear_label: &'static str = label.strip_prefix("LIST ").unwrap_or(label);
                                view! {
                                    <div class="pf-detail-cell"
                                        on:dblclick=move |_| {
                                            if can_edit_here.get() {
                                                set_editing_type_build.set(false);
                                                set_editing_pset.set(None);
                                                let cur = detail_dbl
                                                    .as_ref()
                                                    .map(|l| listing_field_value(l, field))
                                                    .unwrap_or_default();
                                                set_editing_listing_field.set(Some(field));
                                                set_edit_listing_buf.set(cur);
                                            }
                                        }
                                        on:contextmenu=move |ev: leptos::ev::MouseEvent| {
                                            // Only when a real listing exists —
                                            // clearing otherwise would create a
                                            // draft as a side effect.
                                            if can_edit_here.get_untracked() && listing_exists.get_untracked() {
                                                ev.prevent_default();
                                                ev.stop_propagation();
                                                let (x, y) = clamp_context_menu(ev.client_x(), ev.client_y());
                                                set_info_ctx_menu.set(Some((x, y, InfoClear::Listing(field, clear_label), clear_label.to_lowercase())));
                                            }
                                        }>
                                        <span class="pf-detail-label">{label}</span>
                                        {move || if is_editing() {
                                            view! {
                                                <input class="pf-edit-input pf-edit-detail" type="text"
                                                    class:pf-detail-center=center
                                                    attr:data-pf-edit-scope=cell_scope_token
                                                    prop:value=move || edit_listing_buf.get()
                                                    on:input=move |ev| set_edit_listing_buf.set(event_target_value(&ev))
                                                    on:blur=move |_| save_listing_field()
                                                    on:keydown=move |ev: leptos::ev::KeyboardEvent| {
                                                        if ev.key() == "Enter" { save_listing_field(); }
                                                        if ev.key() == "Escape" { set_editing_listing_field.set(None); }
                                                    }
                                                />
                                            }.into_any()
                                        } else {
                                            let v = detail_disp
                                                .as_ref()
                                                .map(|l| listing_field_value(l, field))
                                                .filter(|x| !x.trim().is_empty())
                                                .unwrap_or_else(|| "—".to_string());
                                            view! { <span class="pf-detail-value" class:pf-detail-value-clamp2=clamp2 class:pf-detail-center=center>{v}</span> }.into_any()
                                        }}
                                    </div>
                                }.into_any()
                            };
                            view! {
                                <div class="pf-detail-cell">
                                    <span class="pf-detail-label">"LIST MARKET"</span>
                                    <span class="pf-detail-value">"Red Marketplace"</span>
                                </div>
                                {mk_cell("LIST TITLE", "title")}
                                {mk_cell("LIST PRICE", "price")}
                                {move || {
                                    bid_summary.get().map(|(high, platforms)| {
                                        view! {
                                            <div class="pf-detail-cell">
                                                <span class="pf-detail-label">"BID PRICE"</span>
                                                <span class="pf-detail-value">{format!("${:.2}", high)}</span>
                                                <span class="pf-detail-sub">{platforms.join(" · ")}</span>
                                            </div>
                                        }
                                    })
                                }}
                                {mk_cell("LIST CONDITION", "condition")}
                                {mk_cell("LIST LOCATION", "location")}
                                {mk_cell("LIST DESCRIPTION", "description")}
                                <div class="pf-detail-cell">
                                    <span class="pf-detail-label">"LIST STATUS"</span>
                                    <span class="pf-detail-value">{status}</span>
                                </div>
                            }.into_any()
                        }}
                        {move || {
                            // Type & Build-governed spec cells — the same fields
                            // shown/editable inside each marketplace listing form.
                            type_specs.get().map(|rows| {
                                view! {
                                    <div class="pf-detail-cell pf-detail-spec-head"
                                        on:contextmenu=move |ev: leptos::ev::MouseEvent| {
                                            if can_edit_here.get_untracked() {
                                                ev.prevent_default();
                                                ev.stop_propagation();
                                                let (x, y) = clamp_context_menu(ev.client_x(), ev.client_y());
                                                set_info_ctx_menu.set(Some((x, y, InfoClear::SpecBase, "spec base".to_string())));
                                            }
                                        }>
                                        <span class="pf-detail-label">"TYPE"</span>
                                        <div class="pf-combo" style="width:100%;min-width:0;" attr:data-pf-edit-scope=cell_scope_token>
                                                <input class="pf-edit-input pf-edit-detail pf-detail-center pf-combo-input" type="text"
                                                    placeholder="Type / Build"
                                                    prop:value=move || tb_buf.get()
                                                    disabled=move || !can_edit_here.get()
                                                    on:focus=move |_| {
                                                        clear_other_editors();
                                                        set_tb_focused.set(true);
                                                        set_tb_dd.set(true);
                                                        set_tb_hi.set(0);
                                                    }
                                                    on:input=move |ev| {
                                                        set_tb_buf.set(event_target_value(&ev));
                                                        set_tb_dd.set(true);
                                                        set_tb_hi.set(0);
                                                    }
                                                    on:blur=move |_| {
                                                        set_tb_focused.set(false);
                                                        save_type_build();
                                                    }
                                                    on:keydown=move |ev: leptos::ev::KeyboardEvent| {
                                                        match ev.key().as_str() {
                                                            "Enter" => {
                                                                ev.prevent_default();
                                                                let pick = if tb_dd.get_untracked() {
                                                                    tb_opts.with(|o| o.get(tb_hi.get_untracked()).cloned())
                                                                } else { None };
                                                                match pick {
                                                                    Some(opt) => {
                                                                        set_tb_buf.set(opt);
                                                                        save_type_build();
                                                                        set_tb_dd.set(false);
                                                                    }
                                                                    None => save_type_build(),
                                                                }
                                                            }
                                                            "Escape" => {
                                                                if tb_dd.get_untracked() {
                                                                    set_tb_dd.set(false);
                                                                } else {
                                                                    set_tb_focused.set(false);
                                                                }
                                                            }
                                                            "ArrowDown" => {
                                                                ev.prevent_default();
                                                                if !tb_dd.get_untracked() {
                                                                    set_tb_dd.set(true);
                                                                    set_tb_hi.set(0);
                                                                } else {
                                                                    let n = tb_opts.with(|o| o.len());
                                                                    if n > 0 {
                                                                        let h = tb_hi.get_untracked();
                                                                        set_tb_hi.set((h + 1).min(n - 1));
                                                                    }
                                                                }
                                                            }
                                                            "ArrowUp" => {
                                                                ev.prevent_default();
                                                                if tb_dd.get_untracked() {
                                                                    let h = tb_hi.get_untracked();
                                                                    set_tb_hi.set(h.saturating_sub(1));
                                                                }
                                                            }
                                                            _ => {}
                                                        }
                                                    }
                                                />
                                                <button type="button" class="pf-combo-btn"
                                                    disabled=move || !can_edit_here.get()
                                                    on:mousedown=move |ev| ev.prevent_default()
                                                    on:click=move |_| {
                                                        if tb_dd.get() {
                                                            set_tb_dd.set(false);
                                                        } else {
                                                            set_tb_dd.set(true);
                                                            set_tb_hi.set(0);
                                                        }
                                                    }
                                                >"▾"</button>
                                                {move || {
                                                    if tb_dd.get() && can_edit_here.get() {
                                                        let opts = tb_opts.get();
                                                        let hi = tb_hi.get();
                                                        view! {
                                                            <div class="pf-combo-list">
                                                                {opts.iter().enumerate().map(|(i, o)| {
                                                                    let o = o.clone();
                                                                    let oc = o.clone();
                                                                    view! {
                                                                        <div class={if i == hi { "pf-combo-opt pf-combo-opt-hi" } else { "pf-combo-opt" }}
                                                                            on:mousedown=move |ev| ev.prevent_default()
                                                                            on:click=move |_| {
                                                                                set_tb_buf.set(oc.clone());
                                                                                save_type_build();
                                                                                set_tb_dd.set(false);
                                                                            }
                                                                        >{o}</div>
                                                                    }
                                                                }).collect::<Vec<_>>()}
                                                            </div>
                                                        }.into_any()
                                                    } else {
                                                        ().into_any()
                                                    }
                                                }}
                                            </div>
                                    </div>
                                    {rows.into_iter().map(|(key, label, value)| {
                                        let is_editing = move || editing_listing_field.get() == Some(key);
                                        let v_edit = value.clone();
                                        view! {
                                            <div class="pf-detail-cell" on:dblclick=move |_| {
                                                if can_edit_here.get() {
                                                    set_editing_type_build.set(false);
                                                    set_editing_pset.set(None);
                                                    set_editing_listing_field.set(Some(key));
                                                    set_edit_listing_buf.set(v_edit.clone());
                                                }
                                            }
                                                on:contextmenu=move |ev: leptos::ev::MouseEvent| {
                                                    if can_edit_here.get_untracked() {
                                                        ev.prevent_default();
                                                        ev.stop_propagation();
                                                        let (x, y) = clamp_context_menu(ev.client_x(), ev.client_y());
                                                        set_info_ctx_menu.set(Some((x, y, InfoClear::Spec(key, label), label.to_lowercase())));
                                                    }
                                                }>
                                                <span class="pf-detail-label">{label}</span>
                                                {move || if is_editing() {
                                                    view! {
                                                        <input class="pf-edit-input pf-edit-detail" type="text"
                                                            attr:data-pf-edit-scope=cell_scope_token
                                                            prop:value=move || edit_listing_buf.get()
                                                            on:input=move |ev| set_edit_listing_buf.set(event_target_value(&ev))
                                                            on:blur=move |_| save_listing_field()
                                                            on:keydown=move |ev: leptos::ev::KeyboardEvent| {
                                                                if ev.key() == "Enter" { save_listing_field(); }
                                                                if ev.key() == "Escape" { set_editing_listing_field.set(None); }
                                                            }
                                                        />
                                                    }.into_any()
                                                } else {
                                                    let v = if value.trim().is_empty() { "—".to_string() } else { value.clone() };
                                                    view! { <span class="pf-detail-value">{v}</span> }.into_any()
                                                }}
                                            </div>
                                        }.into_any()
                                    }).collect::<Vec<_>>()}
                                }.into_any()
                            })
                        }}
                        {move || {
                            // Marketplace listing-setup fields stored on the
                            // asset — the parent values every marketplace
                            // listing inherits when its form seeds. Rendered
                            // as ordinary grid cells (no group headers) so
                            // they flow under the spec rows like the rest of
                            // the sheet.
                            pset_rows.get().into_iter().flat_map(|(mp_key, _, fields)| {
                                fields.into_iter().map(move |(fkey, flabel, fvalue)| {
                                    (mp_key, fkey, flabel, fvalue)
                                })
                            }).map(|(mp_key, fkey, flabel, fvalue)| {
                                let is_editing = move || editing_pset.get() == Some((mp_key, fkey));
                                let v_edit = fvalue.clone();
                                view! {
                                    <div class="pf-detail-cell" on:dblclick=move |_| {
                                        if can_edit_here.get() {
                                            set_editing_name.set(false);
                                            set_editing_desc.set(false);
                                            set_editing_address.set(false);
                                            set_editing_org.set(false);
                                            set_editing_type_build.set(false);
                                            set_editing_listing_field.set(None);
                                            set_editing_pset.set(Some((mp_key, fkey)));
                                            set_pset_buf.set(v_edit.clone());
                                        }
                                    }>
                                        <span class="pf-detail-label">{flabel}</span>
                                        {move || if can_edit_here.get() && is_editing() {
                                            view! {
                                                <input class="pf-edit-input pf-edit-detail" type="text"
                                                    attr:data-pf-edit-scope=cell_scope_token
                                                    prop:value=move || pset_buf.get()
                                                    on:input=move |ev| set_pset_buf.set(event_target_value(&ev))
                                                    on:blur=move |_| save_pset()
                                                    on:keydown=move |ev: leptos::ev::KeyboardEvent| {
                                                        if ev.key() == "Enter" { save_pset(); }
                                                        if ev.key() == "Escape" { set_editing_pset.set(None); }
                                                    }
                                                />
                                            }.into_any()
                                        } else {
                                            let v = if fvalue.trim().is_empty() { "—".to_string() } else { fvalue.clone() };
                                            view! { <span class="pf-detail-value">{v}</span> }.into_any()
                                        }}
                                    </div>
                                }.into_any()
                            }).collect::<Vec<AnyView>>()
                        }}
                    </div>
                    <div class="ai-asset-sections" class:ai-perm-hidden={move || !(can_view_linking() || can_view_booking())}>
                        <div class="ai-section-toggles">
                            {move || if can_view_linking() { view! {
                                <button type="button" class="ai-section-toggle"
                                    class:ai-section-toggle-open={move || open_asset_panel.get() == Some("linking")}
                                    aria-expanded={move || (open_asset_panel.get() == Some("linking")).to_string()}
                                    on:click=move |_| set_open_asset_panel.update(|v| *v = if *v == Some("linking") { None } else { Some("linking") })>
                                    {move || if open_asset_panel.get() == Some("linking") { "🔗 Linking ▲" } else { "🔗 Linking ▼" }}
                                </button>
                            }.into_any() } else { ().into_any() }}
                            {move || if can_view_booking() { view! {
                                <button type="button" class="ai-section-toggle"
                                    class:ai-section-toggle-open={move || open_asset_panel.get() == Some("booking")}
                                    aria-expanded={move || (open_asset_panel.get() == Some("booking")).to_string()}
                                    on:click=move |_| set_open_asset_panel.update(|v| *v = if *v == Some("booking") { None } else { Some("booking") })>
                                    {move || if open_asset_panel.get() == Some("booking") { "📅 Booking ▲" } else { "📅 Booking ▼" }}
                                </button>
                            }.into_any() } else { ().into_any() }}
                            {move || if can_view_linking() { view! {
                                <button type="button" class="ai-section-toggle"
                                    class:ai-section-toggle-open={move || open_asset_panel.get() == Some("marketplace")}
                                    aria-expanded={move || (open_asset_panel.get() == Some("marketplace")).to_string()}
                                    on:click=move |_| set_open_asset_panel.update(|v| *v = if *v == Some("marketplace") { None } else { Some("marketplace") })>
                                    {move || if open_asset_panel.get() == Some("marketplace") { "🛒 Marketplace ▲" } else { "🛒 Marketplace ▼" }}
                                </button>
                            }.into_any() } else { ().into_any() }}
                        </div>
                        {move || if open_asset_panel.get() == Some("linking") && can_view_linking() { view! {
                            <div class="ai-asset-section" id={format!("asset-{}-links", asset_id)}>
                                <AssetLinkingControls
                                    asset_id={asset_id}
                                    asset_name={asset_name_signal.get()}
                                    portfolio_id={portfolio_id}
                                    can_link={can_link()}
                                />
                            </div>
                        }.into_any() } else { ().into_any() }}
                        {move || if open_asset_panel.get() == Some("booking") && can_view_booking() { view! {
                            <div class="ai-asset-section" id={format!("asset-{}-bookings", asset_id)}>
                                <AssetBookingControls
                                    asset_id={asset_id}
                                    asset_name={asset_name_signal.get()}
                                    portfolio_id={portfolio_id}
                                    can_book={can_book()}
                                />
                            </div>
                        }.into_any() } else { ().into_any() }}
                        {move || if open_asset_panel.get() == Some("marketplace") && can_view_linking() { view! {
                            <div class="ai-asset-section ai-asset-section-flush" id={format!("asset-{}-marketplace", asset_id)}>
                                <AssetMarketplaceControls
                                    asset_id={asset_id}
                                    asset_name={asset_name_signal.get()}
                                    portfolio_id={portfolio_id}
                                    can_link={can_link()}
                                    show_ops=true
                                    show_setup=true
                                />
                            </div>
                        }.into_any() } else { ().into_any() }}
                    </div>
                </div>
            </div>

            // Asset context menu (right-click / tap-and-hold)
            {move || asset_context_menu.get().map(|(x, y)| {
                let open_name = a_name.clone();
                view! {
                    <div class="context-menu-overlay" on:click=move |_| set_asset_context_menu.set(None)>
                        <div class="context-menu" style={format!("left: {}px; top: {}px;", x, y)}>
                            <button class="context-menu-item"
                                on:click=move |_| {
                                    set_asset_context_menu.set(None);
                                    ui_store.update(|s| s.open_nav_tab("asset", asset_id, &open_name));
                                }
                            >"🗔 Open in New Tab"</button>
                            <button class="context-menu-item"
                                on:click=move |_| {
                                    set_asset_context_menu.set(None);
                                    set_asset_target_portfolio_id.set(String::new());
                                    set_asset_target_group_id.set(String::new());
                                    set_show_move_to_group.set(true);
                                }
                            >"➕ Add to Asset Group"</button>
                            <button class="context-menu-item"
                                on:click=move |_| {
                                    set_asset_context_menu.set(None);
                                    set_asset_target_portfolio_id.set(String::new());
                                    set_show_move_to_portfolio.set(true);
                                }
                            >"➕ Add to Portfolio"</button>
                            <button class="context-menu-item"
                                on:click=move |_| {
                                    set_asset_context_menu.set(None);
                                    app_store.with(|s| {
                                        for p in s.portfolios.iter() {
                                            let found = p.assets.iter().find(|a| a.id == asset_id)
                                                .or_else(|| p.asset_groups.iter().flat_map(|g| g.assets.iter()).find(|a| a.id == asset_id));
                                            if let Some(a) = found {
                                                set_asset_org_id.set(a.organization_id.map(|id| id.to_string()).unwrap_or_default());
                                                break;
                                            }
                                        }
                                    });
                                    set_show_add_org.set(true);
                                }
                            >"🏢 Add to Organization"</button>
                            <button class="context-menu-item" class:ai-perm-hidden={move || !can_upload_documents()}
                                on:click=move |_| {
                                    set_asset_context_menu.set(None);
                                    ui_store.update(|s| s.toggle_doc_modal(asset_id));
                                }
                            >"📄 Add Document"</button>
                            <button class="context-menu-item"
                                on:click=move |_| {
                                    set_asset_context_menu.set(None);
                                    set_show_add_role.set(true);
                                }
                            >"� Add Role"</button>
                            <button class="context-menu-item"
                                on:click=move |_| {
                                    set_asset_context_menu.set(None);
                                    set_confirm_asset_remove.set(true);
                                }
                            >"🗑 Remove"</button>
                        </div>
                    </div>
                }.into_any()
            })}

            // Image context menu — removes just the photo, never the asset.
            {move || image_ctx_menu.get().map(|(x, y, url)| {
                let url_toggle = url.clone();
                let url_remove = url.clone();
                view! {
                    <div class="context-menu-overlay"
                        on:click=move |_| set_image_ctx_menu.set(None)
                        on:contextmenu=move |ev: leptos::ev::MouseEvent| {
                            ev.prevent_default();
                            ev.stop_propagation();
                            set_image_ctx_menu.set(None);
                        }>
                        <div class="context-menu" style={format!("left: {}px; top: {}px;", x, y)}>
                            <button class="context-menu-item"
                                on:click=move |_| {
                                    set_image_ctx_menu.set(None);
                                    if can_edit_here.get_untracked() {
                                        toggle_image_listing.run(url_toggle.clone());
                                    }
                                }
                            >"🛒 Toggle marketplace listing"</button>
                            <button class="context-menu-item danger"
                                on:click=move |_| {
                                    set_image_ctx_menu.set(None);
                                    if can_edit_here.get_untracked() {
                                        remove_image.run(url_remove.clone());
                                    }
                                }
                            >"🗑 Remove image"</button>
                        </div>
                    </div>
                }.into_any()
            })}

            // Asset info quick-erasure menu — clears one field per cell.
            {move || info_ctx_menu.get().map(|(x, y, target, label)| {
                view! {
                    <div class="context-menu-overlay"
                        on:click=move |_| set_info_ctx_menu.set(None)
                        on:contextmenu=move |ev: leptos::ev::MouseEvent| {
                            ev.prevent_default();
                            ev.stop_propagation();
                            set_info_ctx_menu.set(None);
                        }>
                        <div class="context-menu" style={format!("left: {}px; top: {}px;", x, y)}>
                            <button class="context-menu-item danger"
                                on:click=move |_| {
                                    set_info_ctx_menu.set(None);
                                    if can_edit_here.get_untracked() {
                                        clear_info(target);
                                    }
                                }
                            >{format!("🧹 Clear {}", label)}</button>
                        </div>
                    </div>
                }.into_any()
            })}

            // Add User modal
            {move || if show_add_user.get() {
                view! {
                    <div class="doc-modal-overlay" on:click=move |_| set_show_add_user.set(false)>
                        <div class="doc-modal" on:click=|ev| ev.stop_propagation()>
                            <div class="doc-modal-header">
                                <span>"Add User to Asset"</span>
                                <button class="doc-modal-close" aria-label="Close add user" on:click=move |_| set_show_add_user.set(false)>"✕"</button>
                            </div>
                            <div class="add-form">
                                <input class="login-input" type="text" placeholder="User name"
                                    aria-label="User name"
                                    prop:value={move || new_user_name.get()}
                                    on:input=move |ev| set_new_user_name.set(event_target_value(&ev)) />
                                <input class="login-input" type="email" placeholder="Email"
                                    aria-label="Email"
                                    prop:value={move || new_user_email.get()}
                                    on:input=move |ev| set_new_user_email.set(event_target_value(&ev)) />
                                <button class="login-btn" on:click=move |_| {
                                    let name = new_user_name.get();
                                    let email = new_user_email.get();
                                    if !name.trim().is_empty() {
                                        let now = chrono::Utc::now();
                                        let user = crate::models::User {
                                            id: Uuid::new_v4(),
                                            name: name.clone(),
                                            username: None,
                                            email,
                                            role: crate::types::UserRole::Worker,
                                            organization_id: None,
                                            department: None,
                                            phone: None,
                                            address: None,
                                            hire_date: None,
                                            base_salary: None,
                                            avatar_url: None,
                                            icon: None,
                                            payment_settings: Default::default(),
                                            notification_preferences: vec![],
                                            permissions: vec![],
                                            assignments: vec![],
                                            activity_log: vec![],
                                            documents: vec![],
                                            created_at: now,
                                            updated_at: now,
                                            last_login: None,
                                            is_active: true,
                                        };
                                        let uid = user.id;
                                        organization_store.update(|s| {
                                            s.add_organization_user(user);
                                        });
                                        app_store.update(|s| {
                                            for p in s.portfolios.iter_mut() {
                                                let all: Vec<_> = p.assets.iter_mut()
                                                    .chain(p.asset_groups.iter_mut().flat_map(|g| g.assets.iter_mut()))
                                                    .collect();
                                                for a in all {
                                                    if a.id == asset_id {
                                                        if !a.assigned_workers.contains(&uid) {
                                                            a.assigned_workers.push(uid);
                                                        }
                                                        return;
                                                    }
                                                }
                                            }
                                        });
                                    }
                                    set_new_user_name.set(String::new());
                                    set_new_user_email.set(String::new());
                                    set_show_add_user.set(false);
                                }>"Add User"</button>
                            </div>
                        </div>
                    </div>
                }.into_any()
            } else { ().into_any() }}

            // Add Role modal
            {move || if show_add_role.get() {
                let org_id = app_store.with(|s| s.portfolios.iter()
                    .find(|p| p.id == portfolio_id.unwrap_or_default())
                    .and_then(|p| p.organization_id));
                view! {
                    <div class="doc-modal-overlay" on:click=move |_| set_show_add_role.set(false)>
                        <div class="doc-modal" on:click=|ev| ev.stop_propagation()>
                            <div class="doc-modal-header">
                                <span>"Add Role"</span>
                                <button class="doc-modal-close" aria-label="Close add role" on:click=move |_| set_show_add_role.set(false)>"✕"</button>
                            </div>
                            <div class="add-form">
                                <input class="login-input" type="text" placeholder="Role name"
                                    aria-label="Role name"
                                    prop:value={move || new_role_name.get()}
                                    on:input=move |ev| set_new_role_name.set(event_target_value(&ev)) />
                                <input class="login-input" type="text" placeholder="Description"
                                    aria-label="Description"
                                    prop:value={move || new_role_desc.get()}
                                    on:input=move |ev| set_new_role_desc.set(event_target_value(&ev)) />
                                <button class="login-btn" on:click=move |_| {
                                    let name = new_role_name.get();
                                    let desc = new_role_desc.get();
                                    if !name.trim().is_empty() {
                                        let role = crate::models::OrgRole::new(
                                            name.clone(),
                                            0,
                                            desc,
                                            vec![],
                                        );
                                        if let Some(oid) = org_id {
                                            organization_store.update(|s| s.add_role_to_org(oid, role));
                                        }
                                    }
                                    set_new_role_name.set(String::new());
                                    set_new_role_desc.set(String::new());
                                    set_show_add_role.set(false);
                                }>"Add Role"</button>
                            </div>
                        </div>
                    </div>
                }.into_any()
            } else { ().into_any() }}

            // Add to Organization modal (asset)
            {move || if show_add_org.get() {
                view! {
                    <div class="doc-modal-overlay" on:click=move |_| set_show_add_org.set(false)>
                        <div class="doc-modal" on:click=|ev| ev.stop_propagation()>
                            <div class="doc-modal-header">
                                <span>"Add to Organization"</span>
                                <button class="doc-modal-close" aria-label="Close add organization" on:click=move |_| set_show_add_org.set(false)>"✕"</button>
                            </div>
                            <div class="add-form">
                                <label class="list-item-title">"Organization"</label>
                                <select
                                    class="form-select"
                                    aria-label="Organization"
                                    prop:value={move || asset_org_id.get()}
                                    on:change=move |ev| set_asset_org_id.set(event_target_value(&ev))
                                >
                                    <option value="">"(None)"</option>
                                    {move || organization_store.with(|s| s.organizations.iter().map(|o| {
                                        let id = o.id.to_string();
                                        view! { <option value={id.clone()}>{o.name.clone()}</option> }
                                    }).collect::<Vec<_>>())}
                                </select>
                                <input class="login-input" type="text" placeholder="Or create a new organization"
                                    aria-label="New organization name"
                                    prop:value={move || new_org_name.get()}
                                    on:input=move |ev| set_new_org_name.set(event_target_value(&ev)) />
                                <button class="login-btn" on:click=move |_| {
                                    let name = new_org_name.get().trim().to_string();
                                    let org_id = if name.is_empty() {
                                        let s = asset_org_id.get();
                                        if s.trim().is_empty() { None } else { Uuid::parse_str(&s).ok() }
                                    } else {
                                        let owner_id = app_store.with(|s| s.current_user.id);
                                        let org = crate::models::Organization::new(name, owner_id);
                                        let oid = org.id;
                                        organization_store.update(|s| s.add_organization(org));
                                        Some(oid)
                                    };
                                    app_store.update(|s| { s.set_asset_organization(asset_id, org_id); });
                                    set_new_org_name.set(String::new());
                                    set_asset_org_id.set(String::new());
                                    set_show_add_org.set(false);
                                }>"Save Organization"</button>
                            </div>
                        </div>
                    </div>
                }.into_any()
            } else { ().into_any() }}

            // Move to Portfolio modal (asset)
            {move || if show_move_to_portfolio.get() {
                view! {
                    <div class="doc-modal-overlay" on:click=move |_| set_show_move_to_portfolio.set(false)>
                        <div class="doc-modal" on:click=|ev| ev.stop_propagation()>
                            <div class="doc-modal-header">
                                <span>"Add to Portfolio"</span>
                                <button class="doc-modal-close" aria-label="Close move to portfolio" on:click=move |_| set_show_move_to_portfolio.set(false)>"✕"</button>
                            </div>
                            <div class="add-form">
                                <label class="list-item-title">"Target portfolio"</label>
                                <select
                                    class="form-select"
                                    aria-label="Target portfolio"
                                    prop:value={move || asset_target_portfolio_id.get()}
                                    on:change=move |ev| set_asset_target_portfolio_id.set(event_target_value(&ev))
                                >
                                    <option value="">"Select a portfolio"</option>
                                    {move || app_store.with(|s| s.portfolios.iter().map(|p| {
                                        let id = p.id.to_string();
                                        view! { <option value={id.clone()}>{p.name.clone()}</option> }
                                    }).collect::<Vec<_>>())}
                                </select>
                                <button class="login-btn" on:click=move |_| {
                                    let s = asset_target_portfolio_id.get();
                                    if let Ok(target_pid) = Uuid::parse_str(&s) {
                                        app_store.update(|store| { store.move_asset_to_portfolio(asset_id, target_pid); });
                                    }
                                    set_asset_target_portfolio_id.set(String::new());
                                    set_show_move_to_portfolio.set(false);
                                }>"Move to Portfolio"</button>
                            </div>
                        </div>
                    </div>
                }.into_any()
            } else { ().into_any() }}

            // Move to Asset Group modal (asset)
            {move || if show_move_to_group.get() {
                view! {
                    <div class="doc-modal-overlay" on:click=move |_| set_show_move_to_group.set(false)>
                        <div class="doc-modal" on:click=|ev| ev.stop_propagation()>
                            <div class="doc-modal-header">
                                <span>"Add to Asset Group"</span>
                                <button class="doc-modal-close" aria-label="Close move to group" on:click=move |_| set_show_move_to_group.set(false)>"✕"</button>
                            </div>
                            <div class="add-form">
                                <label class="list-item-title">"Target portfolio"</label>
                                <select
                                    class="form-select"
                                    aria-label="Target portfolio"
                                    prop:value={move || asset_target_portfolio_id.get()}
                                    on:change=move |ev| set_asset_target_portfolio_id.set(event_target_value(&ev))
                                >
                                    <option value="">"Select a portfolio"</option>
                                    {move || app_store.with(|s| s.portfolios.iter().map(|p| {
                                        let id = p.id.to_string();
                                        view! { <option value={id.clone()}>{p.name.clone()}</option> }
                                    }).collect::<Vec<_>>())}
                                </select>
                                <label class="list-item-title">"Target asset group"</label>
                                <select
                                    class="form-select"
                                    aria-label="Target asset group"
                                    prop:value={move || asset_target_group_id.get()}
                                    on:change=move |ev| set_asset_target_group_id.set(event_target_value(&ev))
                                >
                                    <option value="">"Select an asset group"</option>
                                    {move || {
                                        let s = asset_target_portfolio_id.get();
                                        if let Ok(target_pid) = Uuid::parse_str(&s) {
                                            app_store.with(|store| store.portfolios.iter()
                                                .find(|p| p.id == target_pid)
                                                .map(|p| p.asset_groups.iter().map(|g| {
                                                    let id = g.id.to_string();
                                                    view! { <option value={id.clone()}>{g.name.clone()}</option> }
                                                }).collect::<Vec<_>>())
                                                .unwrap_or_default())
                                        } else {
                                            Vec::new()
                                        }
                                    }}
                                </select>
                                <button class="login-btn" on:click=move |_| {
                                    let p = asset_target_portfolio_id.get();
                                    let g = asset_target_group_id.get();
                                    if let (Ok(target_pid), Ok(target_gid)) = (Uuid::parse_str(&p), Uuid::parse_str(&g)) {
                                        app_store.update(|store| { store.move_asset_to_group(asset_id, target_pid, target_gid); });
                                    }
                                    set_asset_target_portfolio_id.set(String::new());
                                    set_asset_target_group_id.set(String::new());
                                    set_show_move_to_group.set(false);
                                }>"Move to Group"</button>
                            </div>
                        </div>
                    </div>
                }.into_any()
            } else { ().into_any() }}

            // Add Transaction modal
            {move || if show_add_transaction.get() {
                let asset_name = a_name_tx.clone();
                view! {
                    <div class="doc-modal-overlay" on:click=move |_| set_show_add_transaction.set(false)>
                        <div class="doc-modal" on:click=|ev| ev.stop_propagation()>
                            <div class="doc-modal-header">
                                <span>"Add Transaction"</span>
                                <button class="doc-modal-close" aria-label="Close add transaction" on:click=move |_| set_show_add_transaction.set(false)>"✕"</button>
                            </div>
                            <div class="add-form">
                                <select class="login-input"
                                    aria-label="Transaction type"
                                    prop:value={move || format!("{:?}", new_tx_type.get())}
                                    on:change=move |ev| {
                                        let v = event_target_value(&ev);
                                        let t = match v.as_str() {
                                            "Sale" => crate::types::TransactionType::Sale,
                                            "Rent" => crate::types::TransactionType::Rent,
                                            "Lease" => crate::types::TransactionType::Lease,
                                            "Payout" => crate::types::TransactionType::Payout,
                                            "Dividend" => crate::types::TransactionType::Dividend,
                                            "Fee" => crate::types::TransactionType::Fee,
                                            "Tax" => crate::types::TransactionType::Tax,
                                            "Transfer" => crate::types::TransactionType::Transfer,
                                            "Adjustment" => crate::types::TransactionType::Adjustment,
                                            _ => crate::types::TransactionType::Purchase,
                                        };
                                        set_new_tx_type.set(t);
                                    }
                                >
                                    <option value="Purchase">"Purchase"</option>
                                    <option value="Sale">"Sale"</option>
                                    <option value="Rent">"Rent"</option>
                                    <option value="Lease">"Lease"</option>
                                    <option value="Payout">"Payout"</option>
                                    <option value="Dividend">"Dividend"</option>
                                    <option value="Fee">"Fee"</option>
                                    <option value="Tax">"Tax"</option>
                                    <option value="Transfer">"Transfer"</option>
                                    <option value="Adjustment">"Adjustment"</option>
                                </select>
                                <input class="login-input" type="number" placeholder="Amount ($)"
                                    aria-label="Amount"
                                    prop:value={move || new_tx_amount.get()}
                                    on:input=move |ev| set_new_tx_amount.set(event_target_value(&ev)) />
                                <input class="login-input" type="text" placeholder="Description"
                                    aria-label="Description"
                                    prop:value={move || new_tx_desc.get()}
                                    on:input=move |ev| set_new_tx_desc.set(event_target_value(&ev)) />
                                <button class="login-btn" on:click=move |_| {
                                    let amount = new_tx_amount.get().parse::<f64>().unwrap_or(0.0);
                                    let desc = new_tx_desc.get();
                                    let tx_type = new_tx_type.get();
                                    let (user_id, user_name) = app_store.with(|s| {
                                        (s.current_user.id, s.current_user.name.clone())
                                    });
                                    let mut tx = crate::models::Transaction::new(
                                        tx_type,
                                        amount,
                                        crate::types::Currency::USD,
                                        crate::models::EntityReference {
                                            entity_type: crate::models::EntityType::External,
                                            entity_id: Uuid::new_v4(),
                                            name: asset_name.clone(),
                                        },
                                        crate::models::EntityReference {
                                            entity_type: crate::models::EntityType::User,
                                            entity_id: user_id,
                                            name: user_name,
                                        },
                                        user_id,
                                    );
                                    tx.related_asset_id = Some(asset_id);
                                    tx.related_portfolio_id = portfolio_id;
                                    tx.description = if desc.trim().is_empty() { None } else { Some(desc) };
                                    transaction_store.update(|s| s.add_transaction(tx));
                                    set_new_tx_amount.set(String::new());
                                    set_new_tx_desc.set(String::new());
                                    set_show_add_transaction.set(false);
                                }>"Add Transaction"</button>
                            </div>
                        </div>
                    </div>
                }.into_any()
            } else { ().into_any() }}

            // Confirm asset removal
            {move || if confirm_asset_remove.get() {
                let aname = asset_name_for_confirm.clone();
                view! {
                    <div class="doc-modal-overlay" on:click=move |_| set_confirm_asset_remove.set(false)>
                        <div class="doc-modal confirm-modal" on:click=|ev| ev.stop_propagation()>
                            <div class="doc-modal-header">
                                <span>"🗑 Confirm Removal"</span>
                                <button class="doc-modal-close" aria-label={format!("Cancel removal of {} asset", asset_name_for_confirm)} on:click=move |_| set_confirm_asset_remove.set(false)>"✕"</button>
                            </div>
                            <div class="confirm-modal-body">
                                <p class="confirm-modal-msg">
                                    "Are you sure you want to remove "
                                    <strong>{aname.clone()}</strong>
                                    "? This action cannot be undone."
                                </p>
                                <div class="confirm-modal-actions">
                                    <button class="login-btn confirm-no"
                                        on:click=move |_| set_confirm_asset_remove.set(false)>
                                        "✕ No, Cancel"
                                    </button>
                                    <button class="login-btn sell confirm-yes"
                                        on:click=move |_| {
                                            set_confirm_asset_remove.set(false);
                                            if let Some(pid) = portfolio_id {
                                                app_store.update(|s| { s.remove_asset(pid, asset_id); });
                                                schedule_portfolio_save(app_store, pid);
                                            }
                                        }>
                                        "✔ Yes, Remove"
                                    </button>
                                </div>
                            </div>
                        </div>
                    </div>
                }.into_any()
            } else { ().into_any() }}

            {move || {
                if expanded_detail.get() && can_edit_here.get() {
                    view! {
                        <div class="ai-detail-panel" attr:data-pf-edit-scope=detail_scope_token on:click=|ev| ev.stop_propagation()>
                            <div class="ai-edit-tab">
                                <div class="asset-edit-form">
                                    <label class="ai-edit-label">"Name"</label>
                                    <input class="pf-edit-input pf-edit-name-lg" placeholder="Name"
                                        prop:value={move || edit_name.get()}
                                        on:input=move |ev| set_edit_name.set(event_target_value(&ev)) />
                                    <label class="ai-edit-label">"Description"</label>
                                    <textarea class="pf-edit-input pf-edit-desc" placeholder="Description" rows="4"
                                        prop:value={move || edit_desc.get()}
                                        on:input=move |ev| set_edit_desc.set(event_target_value(&ev))></textarea>
                                    <label class="ai-edit-label">"Location / Address"</label>
                                    <input class="pf-edit-input pf-edit-addr" placeholder="Location / Address"
                                        prop:value={move || edit_loc.get()}
                                        on:input=move |ev| set_edit_loc.set(event_target_value(&ev)) />
                                    <label class="ai-edit-label">"Sales — shared listing info"</label>
                                    <div class="asset-edit-sales">
                                        <input class="pf-edit-input" placeholder="Price"
                                            prop:value={move || edit_sales_price.get()}
                                            on:input=move |ev| set_edit_sales_price.set(event_target_value(&ev)) />
                                        <select class="pf-edit-input" prop:value={move || edit_sales_condition.get()}
                                            on:change=move |ev| set_edit_sales_condition.set(event_target_value(&ev))>
                                            <option value="">"Condition…"</option>
                                            <option value="New">"New"</option>
                                            <option value="Used">"Used"</option>
                                            <option value="For parts">"For parts"</option>
                                            <option value="Refurbished">"Refurbished"</option>
                                        </select>
                                        <input class="pf-edit-input" placeholder="Tags (comma separated)"
                                            prop:value={move || edit_sales_tags.get()}
                                            on:input=move |ev| set_edit_sales_tags.set(event_target_value(&ev)) />
                                    </div>
                                    <div class="asset-edit-actions">
                                        <button class="pf-edit-save" on:click=move |_| save_edit()>"✔ Save"</button>
                                        <button class="pf-edit-cancel" on:click=move |_| { set_expanded_detail.set(false); }>"✕ Cancel"</button>
                                    </div>
                                    <UserAssignmentPanel assigned={get_asset_assigned_users()} users={get_org_users()} on_toggle={toggle_asset_assignment} />
                                    <div id={format!("asset-{}-channels", asset_id)}>
                                        <AssetChannelsSection asset_id={asset_id} asset_name={asset_name_signal.get()} portfolio_id={portfolio_id} can_edit={can_edit_here.get()} />
                                    </div>
                                </div>
                            </div>
                        </div>
                    }.into_any()
                } else { ().into_any() }
            }}

            {move || if show_add_channel.get() { view! {
                <AddChannelModal
                    asset_id={asset_id}
                    asset_name={asset_name_signal.get()}
                    portfolio_id={portfolio_id}
                    on_close={Callback::new(move |_| set_show_add_channel.set(false))}
                />
            }.into_any() } else { ().into_any() }}

        </div>
    }.into_any()
    }
}
