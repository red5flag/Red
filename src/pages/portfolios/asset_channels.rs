use crate::models::{
    Asset, Booking, BookingSource, BookingStatus, Channel, ChannelType, ConditionStatus,
    ConnectionStatus, ContactSource, Message, MessageEmbed, MessengerContact, SyncDirection,
};
#[cfg(feature = "hydrate")]
use crate::models::{MessageStatus, MessengerState};
#[cfg(feature = "hydrate")]
use crate::server::{save_messenger_state, send_secure_message};
use crate::stores::{use_app_store, use_calendar_store, use_messenger_store, AppStore, MessengerStore};
use crate::types::AssetType;
use chrono::{Duration, NaiveDate, Utc};
use leptos::prelude::*;
use std::collections::HashSet;
use std::sync::atomic::Ordering;
use super::{phantom_edit_scope, schedule_portfolio_save};
use uuid::Uuid;
use wasm_bindgen::JsCast;

/// Registry of marketplaces an asset can be crosslisted to (FLUF-style).
/// Add a destination by appending one entry here (plus its `ChannelType`
/// variant in `models/channel.rs`) — every UI surface reads from this table.
#[derive(Clone)]
struct MarketplaceDef {
    /// Stable key — also the `ChannelType` variant name used for matching.
    key: &'static str,
    label: &'static str,
    icon: &'static str,
    channel_type: Option<ChannelType>,
    /// Connect methods this marketplace supports: "google" | "manual" | "browser".
    auth: &'static [&'static str],
    hint: &'static str,
}

static MARKETPLACES: &[MarketplaceDef] = &[
    MarketplaceDef {
        key: "Red",
        label: "Red Marketplace",
        icon: "🏪",
        // Internal marketplace — no external channel type or connect flow.
        channel_type: None,
        auth: &[],
        hint: "Master listing hub — other marketplaces sync their listing info here.",
    },
    MarketplaceDef {
        key: "EBay",
        label: "eBay",
        icon: "🛒",
        channel_type: Some(ChannelType::EBay),
        auth: &["google", "facebook", "apple", "manual", "browser"],
        hint: "List on eBay with auto-filled title, price, photos and details.",
    },
    MarketplaceDef {
        key: "Amazon",
        label: "Amazon",
        icon: "📦",
        channel_type: Some(ChannelType::Amazon),
        auth: &["google", "browser"],
        hint: "List on Amazon with auto-filled title, price, photos and details.",
    },
    MarketplaceDef {
        key: "Etsy",
        label: "Etsy",
        icon: "🎨",
        channel_type: Some(ChannelType::Etsy),
        auth: &["google", "browser"],
        hint: "List on Etsy with auto-filled title, price, photos and details.",
    },
    MarketplaceDef {
        key: "Kogan",
        label: "Kogan",
        icon: "🏷️",
        channel_type: Some(ChannelType::Kogan),
        auth: &["google", "browser"],
        hint: "List on Kogan with auto-filled title, price, photos and details.",
    },
    MarketplaceDef {
        key: "Gumtree",
        label: "Gumtree",
        icon: "🌳",
        channel_type: Some(ChannelType::Gumtree),
        auth: &["google", "facebook", "manual", "browser"],
        hint: "List on Gumtree with auto-filled title, price, photos and details.",
    },
    MarketplaceDef {
        key: "FacebookMarketplace",
        label: "Facebook Marketplace",
        icon: "🏬",
        channel_type: Some(ChannelType::FacebookMarketplace),
        auth: &["facebook", "browser", "manual"],
        hint: "List on Facebook Marketplace with auto-filled title, price, photos and details.",
    },
];

/// Simulated marketplace API handshake used to test connectivity without an
/// account. Returns the endpoint label on success so the UI can show which
/// API was exercised; real OAuth/token checks replace this once API
/// credentials are configured.
async fn marketplace_api_test(mp_key: &str, method: &str) -> Result<String, String> {
    let endpoint = match mp_key {
        "EBay" => "api.ebay.com/identity/v1/oauth2/token",
        "Amazon" => "api.amazon.com/auth/o2/token",
        "Etsy" => "api.etsy.com/v3/application/openapi-ping",
        "Kogan" => "api.kogan.com/v2/marketplace/ping",
        "Gumtree" => "api.gumtree.com.au/v1/ads/ping",
        "FacebookMarketplace" => "graph.facebook.com/v19.0/me",
        _ => "marketplace.api/ping",
    };
    gloo_timers::future::TimeoutFuture::new(800).await;
    let _ = method;
    Ok(format!("{} ✓", endpoint))
}

fn marketplace_def(key: &str) -> Option<&'static MarketplaceDef> {
    MARKETPLACES.iter().find(|d| d.key == key)
}

/// Display label for a marketplace key ("EBay" → "eBay").
pub(crate) fn marketplace_display_label(key: &str) -> &'static str {
    marketplace_def(key).map(|d| d.label).unwrap_or(match key {
        "EBay" => "eBay",
        "Amazon" => "Amazon",
        "Etsy" => "Etsy",
        "Kogan" => "Kogan",
        "Gumtree" => "Gumtree",
        "FacebookMarketplace" => "Facebook Marketplace",
        _ => "Marketplace",
    })
}

/// Ensure a messenger contact + opening thread exist for a published
/// listing. The opening message embeds the listing itself so the item is
/// the reference at the start of the conversation. Persists the messenger
/// directory and seed message immediately (the drawer may be closed).
/// Returns the thread's contact id.
fn ensure_marketplace_thread(
    messenger_store: RwSignal<MessengerStore>,
    current_user_id: Uuid,
    asset_id: Uuid,
    mp_key: &str,
    listing: &MarketplaceListing,
) -> Uuid {
    let tid = listing.thread_id.unwrap_or_else(Uuid::new_v4);
    let label = marketplace_display_label(mp_key);
    let contact_name = format!("{} · {}", label, listing.title);
    let embed = MessageEmbed::Listing {
        asset_id,
        marketplace: mp_key.to_string(),
    };
    let mut seed_msg: Option<Message> = None;
    messenger_store.update(|ms| {
        if let Some(c) = ms.messenger_contacts.iter_mut().find(|c| c.id == tid) {
            c.name = contact_name.clone();
        } else {
            ms.messenger_contacts.push(MessengerContact {
                id: tid,
                name: contact_name.clone(),
                source: ContactSource::Marketplace,
                phone: None,
                email: None,
                icon: Some("🏷️".to_string()),
                members: Vec::new(),
                unread_count: 0,
            });
        }
        let has_msgs = ms.messages.iter().any(|m| {
            (m.sender_id == tid && m.recipient_id == current_user_id)
                || (m.sender_id == current_user_id && m.recipient_id == tid)
        });
        if !has_msgs {
            // receive_* also seals into the local store under ssr/tauri;
            // hydrate persistence goes through send_secure_message below.
            let msg = ms.receive_message_with_embeds(
                tid,
                current_user_id,
                format!("Listing published — {}", listing.title),
                vec![embed],
            );
            seed_msg = Some(msg);
        }
    });
    #[cfg(feature = "hydrate")]
    {
        let state = MessengerState {
            contacts: messenger_store.get_untracked().messenger_contacts.clone(),
            requests: messenger_store.get_untracked().messenger_requests.clone(),
        };
        leptos::task::spawn_local(async move {
            let _ = save_messenger_state(state).await;
            if let Some(m) = seed_msg {
                let mid = m.id;
                if send_secure_message(m).await.is_ok() {
                    messenger_store.update(|s| s.set_message_status(mid, MessageStatus::Sent));
                }
            }
        });
    }
    #[cfg(not(feature = "hydrate"))]
    {
        let _ = seed_msg;
    }
    tid
}

fn marketplace_channel_type(key: &str) -> Option<ChannelType> {
    // Red Marketplace is internal — it links via a generic channel type.
    if key == "Red" {
        return Some(ChannelType::Other("Red Marketplace".to_string()));
    }
    marketplace_def(key).and_then(|d| d.channel_type.clone())
}

/// Marketplace-appropriate condition label derived from the asset's
/// `ConditionStatus` (New / Excellent … Unsafe).
fn marketplace_condition(cs: &ConditionStatus) -> &'static str {
    match cs {
        ConditionStatus::New => "New",
        ConditionStatus::Excellent | ConditionStatus::Good | ConditionStatus::Fair => "Used",
        ConditionStatus::Poor | ConditionStatus::Damaged | ConditionStatus::Unsafe => "For parts",
    }
}

/// Long display label for a marketplace connect-method key.
fn mp_method_label(key: &str) -> &'static str {
    match key {
        "internal" => "Red Marketplace",
        "google" => "Google sign-in",
        "facebook" => "Facebook sign-in",
        "apple" => "Apple sign-in",
        "browser" => "Browser session",
        "manual" => "Manual sign-in",
        _ => "Connected",
    }
}

/// Short label for badges/status lines.
fn mp_method_short(key: &str) -> &'static str {
    match key {
        "internal" => "Red",
        "google" => "Google",
        "facebook" => "Facebook",
        "apple" => "Apple",
        "browser" => "Browser",
        "manual" => "Manual",
        _ => "",
    }
}

#[component]
pub(crate) fn AssetChannelsSection(
    asset_id: Uuid,
    asset_name: String,
    portfolio_id: Option<Uuid>,
    can_edit: bool,
) -> impl IntoView {
    let app_store = use_app_store();
    let calendar_store = use_calendar_store();
    let (asset_name_signal, _) = signal(asset_name);

    let channels_for_asset = Memo::new(move |_| {
        app_store
            .get()
            .channels_for_asset(asset_id)
            .into_iter()
            .cloned()
            .collect::<Vec<_>>()
    });

    let bookings_for_asset = Memo::new(move |_| {
        app_store
            .get()
            .bookings_for_asset(asset_id)
            .into_iter()
            .cloned()
            .collect::<Vec<_>>()
    });

    let (show_booking_form, set_show_booking_form) = signal(false);
    let (guest_name, set_guest_name) = signal(String::new());
    let (start_date, set_start_date) = signal(String::new());
    let (end_date, set_end_date) = signal(String::new());
    let (cost_per_night, set_cost_per_night) = signal(String::from("100"));
    let (conflict_msg, set_conflict_msg) = signal(Option::<String>::None);
    let (form_error, set_form_error) = signal(Option::<String>::None);
    let (editing_channel, set_editing_channel) = signal(Option::<Uuid>::None);
    let on_close_channel_window = Callback::new(move |_| set_editing_channel.set(None));

    let link_test_channel = Callback::new(move |_| {
        let name = format!("Test Channel - {}", asset_name_signal.get_untracked());
        let channel = Channel::new_test_channel(name, Some(asset_id), portfolio_id);
        app_store.update(|s| s.add_channel(channel));
    });

    let create_test_booking = Callback::new(move |_| {
        let guest = guest_name.get();
        let start_str = start_date.get();
        let end_str = end_date.get();
        let cost = cost_per_night.get();

        if guest.trim().is_empty() || start_str.trim().is_empty() || end_str.trim().is_empty() {
            set_form_error.set(Some("All fields are required".to_string()));
            return;
        }

        let start_naive = match NaiveDate::parse_from_str(&start_str, "%Y-%m-%d") {
            Ok(d) => d,
            Err(_) => {
                set_form_error.set(Some("Invalid start date (YYYY-MM-DD)".to_string()));
                return;
            }
        };
        let end_naive = match NaiveDate::parse_from_str(&end_str, "%Y-%m-%d") {
            Ok(d) => d,
            Err(_) => {
                set_form_error.set(Some("Invalid end date (YYYY-MM-DD)".to_string()));
                return;
            }
        };
        let start = start_naive.and_hms_opt(15, 0, 0).unwrap().and_utc();
        let end = end_naive.and_hms_opt(10, 0, 0).unwrap().and_utc();

        if end <= start {
            set_form_error.set(Some("End date must be after start date".to_string()));
            return;
        }

        let cost_val = match cost.parse::<f64>() {
            Ok(v) => v,
            Err(_) => {
                set_form_error.set(Some("Invalid nightly rate".to_string()));
                return;
            }
        };

        let channel_id = app_store
            .get()
            .channels_for_asset(asset_id)
            .first()
            .map(|c| c.id);

        // Conflict detection
        let overlaps = app_store
            .get()
            .overlapping_bookings(asset_id, start, end, None)
            .len();
        if overlaps > 0 {
            set_conflict_msg.set(Some(
                "Warning: this booking overlaps an existing reservation.".to_string(),
            ));
        } else {
            set_conflict_msg.set(None);
        }

        let mut booking = Booking::new(
            asset_id,
            channel_id,
            BookingSource::TestChannel,
            guest,
            start,
            end,
            cost_val,
        );
        booking.status = BookingStatus::Confirmed;

        let asset_name_clone = asset_name_signal.get_untracked();
        let channel_name = channel_id
            .and_then(|cid| app_store.with(|s| s.get_channel(cid).map(|c| c.name.clone())));

        let booking_clone = booking.clone();
        app_store.update(|s| s.add_booking(booking));
        calendar_store.update(|s| {
            s.sync_booking_event(
                &booking_clone,
                &asset_name_clone,
                channel_name.as_deref(),
                portfolio_id,
            );
        });

        set_guest_name.set(String::new());
        set_start_date.set(String::new());
        set_end_date.set(String::new());
        set_show_booking_form.set(false);
        set_form_error.set(None);
    });

    let add_cleaning_for_booking = Callback::new(move |booking_id: Uuid| {
        app_store.update(|s| {
            if let Some(task) = s.add_cleaning_task_for_booking(booking_id, 4) {
                let task_clone = task.clone();
                let asset_name_clone = asset_name_signal.get_untracked();
                calendar_store.update(|cs| {
                    cs.sync_service_task_event(&task_clone, &asset_name_clone, portfolio_id);
                });
            }
        });
    });

    let cancel_booking = Callback::new(move |booking_id: Uuid| {
        app_store.update(|s| {
            if let Some(b) = s.get_booking_mut(booking_id) {
                b.mark_cancelled("Manual");
                let b = b.clone();
                let asset_name_clone = asset_name_signal.get_untracked();
                let channel_name = b
                    .channel_id
                    .and_then(|cid| s.get_channel(cid))
                    .map(|c| c.name.clone());
                calendar_store.update(|cs| {
                    cs.sync_booking_event(
                        &b,
                        &asset_name_clone,
                        channel_name.as_deref(),
                        portfolio_id,
                    );
                });
            }
        });
    });

    let connect_channel = Callback::new(move |channel_id: Uuid| {
        app_store.update(|s| {
            if let Some(c) = s.get_channel_mut(channel_id) {
                c.connect();
            }
        });
    });

    let disconnect_channel = Callback::new(move |channel_id: Uuid| {
        app_store.update(|s| {
            if let Some(c) = s.get_channel_mut(channel_id) {
                c.disconnect();
            }
        });
    });

    let check_channel = Callback::new(move |channel_id: Uuid| {
        app_store.update(|s| {
            if let Some(c) = s.get_channel_mut(channel_id) {
                c.check_connection();
            }
        });
    });

    let sync_channel = Callback::new(move |channel_id: Uuid| {
        app_store.update(|s| {
            if let Some(c) = s.get_channel_mut(channel_id) {
                c.last_sync_at = Some(Utc::now());
                c.last_sync_status = Some("Test channel sync completed (local)".to_string());
                c.sync_errors.clear();
            }
        });
    });

    let simulate_change = Callback::new(move |booking_id: Uuid| {
        app_store.update(|s| {
            let start = Some(Utc::now() + Duration::days(2));
            let end = Some(Utc::now() + Duration::days(5));
            if let Some(b) = s.simulate_booking_change(booking_id, start, end, Some(120.0), None) {
                let b = b.clone();
                let asset_name_clone = asset_name_signal.get_untracked();
                let channel_name = b
                    .channel_id
                    .and_then(|cid| s.get_channel(cid))
                    .map(|c| c.name.clone());
                calendar_store.update(|cs| {
                    cs.sync_booking_event(
                        &b,
                        &asset_name_clone,
                        channel_name.as_deref(),
                        portfolio_id,
                    );
                });
            }
        });
    });

    view! {
        <div class="ai-channels-section">
            <div class="ai-channels-header">
                <span class="ai-channels-title">"Channels"</span>
                {move || if can_edit {
                    view! {
                        <button class="pf-small-btn" on:click=move |_| link_test_channel.run(())>"Link Test Channel"</button>
                    }.into_any()
                } else { ().into_any() }}
            </div>

            {move || {
                let channels = channels_for_asset.get();
                if channels.is_empty() {
                    view! { <div class="ai-channels-empty">"No channels linked. Link a Test Channel to try booking flow."</div> }.into_any()
                } else {
                    view! {
                        <div class="ai-channels-list">
                            {channels.into_iter().map(|c| {
                                let status = format!("{:?}", c.connection_status);
                                let rate = c.nightly_rate_override.map(|r| format!("${:.2}", r)).unwrap_or_else(|| "—".to_string());
                                let min = c.minimum_nights.map(|n| n.to_string()).unwrap_or_else(|| "—".to_string());
                                let max = c.maximum_nights.map(|n| n.to_string()).unwrap_or_else(|| "—".to_string());
                                let comm = c.commission_percent.map(|p| format!("{:.1}%", p)).unwrap_or_else(|| "—".to_string());
                                let last = c.last_sync_status.clone().unwrap_or_else(|| "Never synced".to_string());
                                let errors = if c.sync_errors.is_empty() {
                                    "No errors".to_string()
                                } else {
                                    format!("{} errors", c.sync_errors.len())
                                };
                                let cid = c.id;
                                let is_test = c.is_test();
                                view! {
                                    <div class="ai-channel-card">
                                        <div class="ai-channel-name">
                                            {c.name.clone()}
                                            {if is_test { view! { <span class="ai-channel-badge">"TEST"</span> }.into_any() } else { ().into_any() }}
                                        </div>
                                        <div class="ai-channel-meta">
                                            <span>"Status: "{status}</span>
                                            <span>"Rate: "{rate}</span>
                                            <span>"Min/Max nights: "{min}" / "{max}</span>
                                            <span>"Commission: "{comm}</span>
                                            <span>"Last sync: "{last}</span>
                                            <span>"Errors: "{errors}</span>
                                        </div>
                                        {if can_edit { view! {
                                            <div class="ai-channel-actions">
                                                <button class="pf-small-btn" on:click=move |_| connect_channel.run(cid)>"Connect"</button>
                                                <button class="pf-small-btn" on:click=move |_| disconnect_channel.run(cid)>"Disconnect"</button>
                                                <button class="pf-small-btn" on:click=move |_| check_channel.run(cid)>"Check"</button>
                                                <button class="pf-small-btn" on:click=move |_| sync_channel.run(cid)>"Sync"</button>
                                                <button class="pf-small-btn" on:click=move |_| set_editing_channel.set(Some(cid))>"Edit"</button>
                                            </div>
                                        }.into_any() } else { ().into_any() }}
                                    </div>
                                }
                            }).collect::<Vec<_>>()}
                        </div>
                    }.into_any()
                }
            }}

            {move || if can_edit { view! {
                <div class="ai-booking-controls">
                    <button class="pf-small-btn" on:click=move |_| set_show_booking_form.set(!show_booking_form.get())>
                        {move || if show_booking_form.get() { "Cancel" } else { "Create Test Booking" }}
                    </button>
                </div>
            }.into_any() } else { ().into_any() }}

            {move || if show_booking_form.get() { view! {
                <div class="ai-booking-form">
                    {move || form_error.get().map(|m| view! { <div class="ai-form-error">{m}</div> }.into_any()).unwrap_or_else(|| ().into_any())}
                    {move || conflict_msg.get().map(|m| view! { <div class="ai-form-warning">{m}</div> }.into_any()).unwrap_or_else(|| ().into_any())}
                    <label>"Guest name"
                        <input type="text" prop:value={move || guest_name.get()} on:input=move |ev| set_guest_name.set(event_target_value(&ev)) />
                    </label>
                    <label>"Start (YYYY-MM-DD)"
                        <input type="text" prop:value={move || start_date.get()} on:input=move |ev| set_start_date.set(event_target_value(&ev)) />
                    </label>
                    <label>"End (YYYY-MM-DD)"
                        <input type="text" prop:value={move || end_date.get()} on:input=move |ev| set_end_date.set(event_target_value(&ev)) />
                    </label>
                    <label>"Nightly rate"
                        <input type="text" prop:value={move || cost_per_night.get()} on:input=move |ev| set_cost_per_night.set(event_target_value(&ev)) />
                    </label>
                    <button class="pf-small-btn" on:click=move |_| create_test_booking.run(())>"Save Test Booking"</button>
                </div>
            }.into_any() } else { ().into_any() }}

            <div class="ai-bookings-list">
                {move || {
                    let bookings = bookings_for_asset.get();
                    if bookings.is_empty() {
                        view! { <div class="ai-bookings-empty">"No bookings yet."</div> }.into_any()
                    } else {
                        view! {
                            <div>
                                {bookings.into_iter().map(|b| {
                                    let bid = b.id;
                                    let status = format!("{:?}", b.status);
                                    let source = b.channel_label();
                                    let nights = b.nights;
                                    let total = format!("${:.2}", b.total);
                                    let start = b.start_datetime.format("%d %b %Y").to_string();
                                    let end = b.end_datetime.format("%d %b %Y").to_string();
                                    view! {
                                        <div class="ai-booking-row">
                                            <div class="ai-booking-guest">{b.guest_name.clone()}</div>
                                            <div class="ai-booking-meta">
                                                <span>{start}" → "{end}</span>
                                                <span>{nights}" nights"</span>
                                                <span>"Total: "{total}</span>
                                                <span>"Source: "{source}</span>
                                                <span>"Status: "{status}</span>
                                            </div>
                                            {if can_edit { view! {
                                                <div class="ai-booking-actions">
                                                    <button class="pf-small-btn" on:click=move |_| add_cleaning_for_booking.run(bid)>"Add Cleaning"</button>
                                                    <button class="pf-small-btn" on:click=move |_| simulate_change.run(bid)>"Simulate Change"</button>
                                                    <button class="pf-small-btn" on:click=move |_| cancel_booking.run(bid)>"Cancel"</button>
                                                </div>
                                            }.into_any() } else { ().into_any() }}
                                        </div>
                                    }
                                }).collect::<Vec<_>>()}
                            </div>
                        }.into_any()
                    }
                }}
            </div>

            {move || if let Some(cid) = editing_channel.get() {
                view! {
                    <ChannelManagementWindow channel_id={cid} on_close={on_close_channel_window} />
                }.into_any()
            } else { ().into_any() }}
        </div>
    }
}

/// Asset Linking Controls — bulk channel management with search, filters,
/// pagination, and selection. Designed mobile-first for dozens of channels.
/// Role-ready: respects `can_link` permission flag independently from booking controls.
#[component]
pub(crate) fn AssetLinkingControls(
    asset_id: Uuid,
    asset_name: String,
    portfolio_id: Option<Uuid>,
    can_link: bool,
) -> impl IntoView {
    let app_store = use_app_store();
    let (asset_name_signal, _) = signal(asset_name);

    let channels_for_asset = Memo::new(move |_| {
        app_store
            .get()
            .channels_for_asset(asset_id)
            .into_iter()
            .cloned()
            .collect::<Vec<_>>()
    });

    let (editing_channel, set_editing_channel) = signal(Option::<Uuid>::None);
    let on_close_channel_window = Callback::new(move |_| set_editing_channel.set(None));

    let (show_add_form, set_show_add_form) = signal(false);
    let form_ref = NodeRef::<leptos::html::Div>::new();
    let (new_channel_name, set_new_channel_name) = signal(String::new());
    let (new_channel_type, set_new_channel_type) = signal("Test".to_string());
    let (new_channel_rate, set_new_channel_rate) = signal(String::new());
    let (add_error, set_add_error) = signal(Option::<String>::None);

    // Bulk / search / pagination state
    let (search, set_search) = signal(String::new());
    let (status_filter, set_status_filter) = signal("All".to_string());
    let (type_filter, set_type_filter) = signal("All".to_string());
    let (sort_by, set_sort_by) = signal("name".to_string());
    let (page, set_page) = signal(0usize);
    let per_page = 25usize;
    let (selected, set_selected) = signal(HashSet::<Uuid>::new());

    let channel_type_label = |t: &ChannelType| -> &'static str {
        match t {
            ChannelType::Test => "Test",
            ChannelType::Airbnb => "Airbnb",
            ChannelType::BookingCom => "Booking.com",
            ChannelType::Expedia => "Expedia",
            ChannelType::Vrbo => "Vrbo",
            ChannelType::LinkedIn => "LinkedIn",
            ChannelType::EBay => "eBay",
            ChannelType::Gumtree => "Gumtree",
            ChannelType::FacebookMarketplace => "Facebook Marketplace",
            ChannelType::Amazon => "Amazon",
            ChannelType::Etsy => "Etsy",
            ChannelType::Kogan => "Kogan",
            ChannelType::Other(_) => "Other",
        }
    };

    let status_icon = |s: &ConnectionStatus| -> &'static str {
        match s {
            ConnectionStatus::Connected => "🟢",
            ConnectionStatus::Disconnected => "⚪",
            ConnectionStatus::Error => "🔴",
        }
    };

    let filtered_channels = Memo::new(move |_| {
        let mut channels = channels_for_asset.get();
        let q = search.get().trim().to_lowercase();
        if !q.is_empty() {
            channels.retain(|c| c.name.to_lowercase().contains(&q));
        }
        match status_filter.get().as_str() {
            "Connected" => {
                channels.retain(|c| matches!(c.connection_status, ConnectionStatus::Connected))
            }
            "Disconnected" => {
                channels.retain(|c| matches!(c.connection_status, ConnectionStatus::Disconnected))
            }
            "Error" => channels.retain(|c| matches!(c.connection_status, ConnectionStatus::Error)),
            _ => {}
        }
        match type_filter.get().as_str() {
            "Test" => channels.retain(|c| matches!(c.channel_type, ChannelType::Test)),
            "Airbnb" => channels.retain(|c| matches!(c.channel_type, ChannelType::Airbnb)),
            "Booking.com" => channels.retain(|c| matches!(c.channel_type, ChannelType::BookingCom)),
            "Expedia" => channels.retain(|c| matches!(c.channel_type, ChannelType::Expedia)),
            "Vrbo" => channels.retain(|c| matches!(c.channel_type, ChannelType::Vrbo)),
            "LinkedIn" => channels.retain(|c| matches!(c.channel_type, ChannelType::LinkedIn)),
            "EBay" => channels.retain(|c| matches!(c.channel_type, ChannelType::EBay)),
            "Gumtree" => channels.retain(|c| matches!(c.channel_type, ChannelType::Gumtree)),
            "FacebookMarketplace" => {
                channels.retain(|c| matches!(c.channel_type, ChannelType::FacebookMarketplace))
            }
            "Amazon" => channels.retain(|c| matches!(c.channel_type, ChannelType::Amazon)),
            "Etsy" => channels.retain(|c| matches!(c.channel_type, ChannelType::Etsy)),
            "Kogan" => channels.retain(|c| matches!(c.channel_type, ChannelType::Kogan)),
            "Other" => channels.retain(|c| matches!(c.channel_type, ChannelType::Other(_))),
            _ => {}
        }
        match sort_by.get().as_str() {
            "status" => channels.sort_by(|a, b| {
                format!("{:?}", a.connection_status).cmp(&format!("{:?}", b.connection_status))
            }),
            "type" => channels.sort_by(|a, b| {
                channel_type_label(&a.channel_type).cmp(channel_type_label(&b.channel_type))
            }),
            "last_sync" => channels.sort_by(|a, b| a.last_sync_at.cmp(&b.last_sync_at).reverse()),
            _ => channels.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase())),
        }
        channels
    });

    let total_pages = Memo::new(move |_| {
        let count = filtered_channels.get().len();
        ((count + per_page - 1) / per_page).max(1)
    });

    let paginated_channels = Memo::new(move |_| {
        let all = filtered_channels.get();
        let total = total_pages.get();
        let page = page.get().min(total.saturating_sub(1));
        let start = page * per_page;
        all.into_iter()
            .skip(start)
            .take(per_page)
            .collect::<Vec<_>>()
    });

    // Keep the current page inside the available range.
    Effect::new(move |_| {
        let total = total_pages.get();
        let current = page.get();
        if current + 1 > total && total > 0 {
            set_page.set(total - 1);
        }
    });

    let add_channel = Callback::new(move |_| {
        set_add_error.set(None);
        let mut name = new_channel_name.get_untracked().trim().to_string();
        if name.is_empty() {
            name = format!("Test Channel - {}", asset_name_signal.get_untracked());
        }
        let rate = if new_channel_rate.get_untracked().trim().is_empty() {
            None
        } else {
            match new_channel_rate.get_untracked().trim().parse::<f64>() {
                Ok(v) if v >= 0.0 => Some(v),
                _ => {
                    set_add_error.set(Some("Invalid nightly rate".to_string()));
                    return;
                }
            }
        };
        let channel_type = match new_channel_type.get_untracked().as_str() {
            "Airbnb" => ChannelType::Airbnb,
            "BookingCom" => ChannelType::BookingCom,
            "Expedia" => ChannelType::Expedia,
            "Vrbo" => ChannelType::Vrbo,
            "LinkedIn" => ChannelType::LinkedIn,
            "EBay" => ChannelType::EBay,
            "Gumtree" => ChannelType::Gumtree,
            "FacebookMarketplace" => ChannelType::FacebookMarketplace,
            "Amazon" => ChannelType::Amazon,
            "Etsy" => ChannelType::Etsy,
            "Kogan" => ChannelType::Kogan,
            _ => ChannelType::Test,
        };
        let mut channel = Channel::new_test_channel(name, Some(asset_id), portfolio_id);
        channel.channel_type = channel_type;
        channel.nightly_rate_override = rate;
        let cid = channel.id;
        app_store.update(|s| {
            s.add_channel(channel);
            if let Some(pid) = portfolio_id {
                if let Some(p) = s.get_portfolio_mut(pid) {
                    if let Some(a) = p.assets.iter_mut().find(|a| a.id == asset_id) {
                        a.channel_ids.push(cid);
                    } else {
                        for g in p.asset_groups.iter_mut() {
                            if let Some(a) = g.assets.iter_mut().find(|a| a.id == asset_id) {
                                a.channel_ids.push(cid);
                                break;
                            }
                        }
                    }
                }
            } else {
                for p in s.portfolios.iter_mut() {
                    if let Some(a) = p.assets.iter_mut().find(|a| a.id == asset_id) {
                        a.channel_ids.push(cid);
                        break;
                    }
                    for g in p.asset_groups.iter_mut() {
                        if let Some(a) = g.assets.iter_mut().find(|a| a.id == asset_id) {
                            a.channel_ids.push(cid);
                            break;
                        }
                    }
                }
            }
        });
        set_new_channel_name.set(String::new());
        set_new_channel_rate.set(String::new());
        set_show_add_form.set(false);
    });

    let toggle_selected = Callback::new(move |id: Uuid| {
        set_selected.update(|s| {
            if s.contains(&id) {
                s.remove(&id);
            } else {
                s.insert(id);
            }
        });
    });

    let select_all = Callback::new(move |_| {
        let ids: HashSet<Uuid> = filtered_channels.get().iter().map(|c| c.id).collect();
        set_selected.set(ids);
    });

    let clear_selection = Callback::new(move |_| {
        set_selected.set(HashSet::new());
    });

    let bulk_connect = Callback::new(move |_| {
        let ids: Vec<_> = selected.get().iter().copied().collect();
        if ids.is_empty() {
            return;
        }
        app_store.update(|s| {
            for id in ids {
                if let Some(c) = s.get_channel_mut(id) {
                    c.connect();
                }
            }
        });
    });

    let bulk_disconnect = Callback::new(move |_| {
        let ids: Vec<_> = selected.get().iter().copied().collect();
        if ids.is_empty() {
            return;
        }
        app_store.update(|s| {
            for id in ids {
                if let Some(c) = s.get_channel_mut(id) {
                    c.disconnect();
                }
            }
        });
    });

    let bulk_sync = Callback::new(move |_| {
        let ids: Vec<_> = selected.get().iter().copied().collect();
        if ids.is_empty() {
            return;
        }
        app_store.update(|s| {
            for id in ids {
                if let Some(c) = s.get_channel_mut(id) {
                    c.last_sync_at = Some(Utc::now());
                    c.last_sync_status = Some("Test channel sync completed (local)".to_string());
                    c.sync_errors.clear();
                }
            }
        });
    });

    let bulk_delete = Callback::new(move |_| {
        let ids: Vec<_> = selected.get().iter().copied().collect();
        if ids.is_empty() {
            return;
        }
        app_store.update(|s| {
            for &id in &ids {
                s.remove_channel(id);
            }
        });
        set_selected.update(|s| {
            for id in &ids {
                s.remove(id);
            }
        });
    });

    // True when the asset already has a channel of the given marketplace type.
    let marketplace_linked = move |key: &str| -> bool {
        let Some(ty) = marketplace_channel_type(key) else {
            return false;
        };
        channels_for_asset
            .get()
            .iter()
            .any(|c| c.channel_type == ty)
    };

    // One-click marketplace crosslisting: creates a channel of the marketplace
    // type and links it to this asset, like picking destinations in FLUF.
    let link_marketplace = Callback::new(move |key: &'static str| {
        let Some(channel_type) = marketplace_channel_type(key) else {
            return;
        };
        if channels_for_asset
            .get_untracked()
            .iter()
            .any(|c| c.channel_type == channel_type)
        {
            return;
        }
        let label = marketplace_def(key).map(|d| d.label).unwrap_or(key);
        let name = format!("{} — {}", label, asset_name_signal.get_untracked());
        let mut channel = Channel::new_test_channel(name, Some(asset_id), portfolio_id);
        channel.channel_type = channel_type;
        let cid = channel.id;
        app_store.update(|s| {
            s.add_channel(channel);
            if let Some(pid) = portfolio_id {
                if let Some(p) = s.get_portfolio_mut(pid) {
                    if let Some(a) = p.assets.iter_mut().find(|a| a.id == asset_id) {
                        a.channel_ids.push(cid);
                    } else {
                        for g in p.asset_groups.iter_mut() {
                            if let Some(a) = g.assets.iter_mut().find(|a| a.id == asset_id) {
                                a.channel_ids.push(cid);
                                break;
                            }
                        }
                    }
                }
            } else {
                for p in s.portfolios.iter_mut() {
                    if let Some(a) = p.assets.iter_mut().find(|a| a.id == asset_id) {
                        a.channel_ids.push(cid);
                        break;
                    }
                    for g in p.asset_groups.iter_mut() {
                        if let Some(a) = g.assets.iter_mut().find(|a| a.id == asset_id) {
                            a.channel_ids.push(cid);
                            break;
                        }
                    }
                }
            }
        });
    });

    let channel_stats = Memo::new(move |_| {
        let now = Utc::now();
        let window_end = now + Duration::days(365);
        let channels = channels_for_asset.get();
        let bookings: Vec<_> = app_store
            .get()
            .bookings_for_asset(asset_id)
            .into_iter()
            .cloned()
            .collect();

        let price_per_day = if channels.is_empty() {
            "—".to_string()
        } else {
            let rates: Vec<_> = channels
                .iter()
                .filter_map(|c| c.nightly_rate_override)
                .collect();
            if !rates.is_empty() {
                format!("${:.2}", rates.iter().sum::<f64>() / rates.len() as f64)
            } else {
                bookings
                    .iter()
                    .filter(|b| !matches!(b.status, BookingStatus::Cancelled))
                    .map(|b| b.cost_per_night)
                    .last()
                    .map(|r| format!("${:.2}", r))
                    .unwrap_or_else(|| "—".to_string())
            }
        };

        let booked_days = bookings
            .iter()
            .filter(|b| !matches!(b.status, BookingStatus::Cancelled))
            .map(|b| {
                let start = b.start_datetime.max(now);
                let end = b.end_datetime.min(window_end);
                if end > start {
                    (end.date_naive() - start.date_naive()).num_days() as u32
                } else {
                    0
                }
            })
            .sum::<u32>();

        let unbooked_days = 365u32.saturating_sub(booked_days);
        (price_per_day, booked_days, unbooked_days, channels.len())
    });

    let close_link_form_on_outside = move |ev: leptos::ev::MouseEvent| {
        if !show_add_form.get_untracked() {
            return;
        }
        if let Some(form) = form_ref.get() {
            let outside = ev.target().map_or(true, |t| {
                t.dyn_ref::<web_sys::Node>()
                    .map_or(true, |n| !form.contains(Some(n)))
            });
            if outside {
                set_show_add_form.set(false);
            }
        }
    };

    view! {
        <div class="ai-channel-management ai-linking-controls" on:click=close_link_form_on_outside>
            <div class="ai-channel-management-header">
                <span class="ai-channel-management-title">"Linking Controls"</span>
                {move || if can_link {
                    view! {
                        <button class="pf-small-btn" on:click=move |ev| {
                            ev.stop_propagation();
                            set_show_add_form.update(|v| *v = !*v);
                            if show_add_form.get_untracked() {
                                set_new_channel_name.set(format!("Test Channel - {}", asset_name_signal.get_untracked()));
                            } else {
                                set_new_channel_name.set(String::new());
                            }
                        }>
                            {move || if show_add_form.get() { "Close" } else { "Add Channel" }}
                        </button>
                    }.into_any()
                } else { ().into_any() }}
            </div>

            {move || {
                let (price, booked, unbooked, count) = channel_stats.get();
                view! {
                    <div class="ai-channel-stats">
                        <div class="ai-channel-stat">
                            <span class="ai-channel-stat-label">"Price / day"</span>
                            <span class="ai-channel-stat-value">{price}</span>
                        </div>
                        <div class="ai-channel-stat">
                            <span class="ai-channel-stat-label">"Booked days"</span>
                            <span class="ai-channel-stat-value">{booked.to_string()}</span>
                        </div>
                        <div class="ai-channel-stat">
                            <span class="ai-channel-stat-label">"Unbooked days"</span>
                            <span class="ai-channel-stat-value">{unbooked.to_string()}</span>
                        </div>
                        <div class="ai-channel-stat">
                            <span class="ai-channel-stat-label">"Channels"</span>
                            <span class="ai-channel-stat-value">{count.to_string()}</span>
                        </div>
                    </div>
                }.into_any()
            }}

            {move || if can_link { view! {
                <div class="ai-marketplace-bar">
                    <span class="ai-marketplace-title">"Marketplaces"</span>
                    <div class="ai-marketplace-buttons">
                        {MARKETPLACES.iter().map(|def| {
                            let key = def.key;
                            let label = def.label;
                            view! {
                                <button type="button"
                                    class="ai-marketplace-btn"
                                    class:ai-marketplace-btn-linked={move || marketplace_linked(key)}
                                    disabled={move || marketplace_linked(key)}
                                    title={move || {
                                        if marketplace_linked(key) {
                                            format!("Already listed on {}", label)
                                        } else {
                                            format!("List {} on {}", asset_name_signal.get(), label)
                                        }
                                    }}
                                    on:click=move |_| link_marketplace.run(key)>
                                    {move || {
                                        if marketplace_linked(key) {
                                            format!("✓ {}", label)
                                        } else {
                                            format!("+ {} {}", def.icon, label)
                                        }
                                    }}
                                </button>
                            }
                        }).collect::<Vec<_>>()}
                    </div>
                </div>
            }.into_any() } else { ().into_any() }}

            {move || if show_add_form.get() && can_link { view! {
                <div class="ai-channel-management-form" node_ref=form_ref on:click=move |ev| ev.stop_propagation()>
                    {move || add_error.get().map(|m| view! { <div class="ai-form-error">{m}</div> }.into_any()).unwrap_or_else(|| ().into_any())}
                    <label>"Name"
                        <input type="text" prop:value={move || new_channel_name.get()} on:input=move |ev| set_new_channel_name.set(event_target_value(&ev)) style="width: 120px" />
                    </label>
                    <label>"Type"
                        <select prop:value={move || new_channel_type.get()} on:change=move |ev| set_new_channel_type.set(event_target_value(&ev))>
                            <option value="Test">"Test"</option>
                            <option value="Airbnb">"Airbnb"</option>
                            <option value="BookingCom">"Booking.com"</option>
                            <option value="Expedia">"Expedia"</option>
                            <option value="Vrbo">"Vrbo"</option>
                            <option value="LinkedIn">"LinkedIn"</option>
                            <option value="EBay">"eBay"</option>
                            <option value="Amazon">"Amazon"</option>
                            <option value="Etsy">"Etsy"</option>
                            <option value="Kogan">"Kogan"</option>
                        </select>
                    </label>
                    <label>"Rate"
                        <input type="text" prop:value={move || new_channel_rate.get()} on:input=move |ev| set_new_channel_rate.set(event_target_value(&ev)) placeholder="0" style="width: 60px" />
                    </label>
                    <button class="pf-small-btn" on:click=move |_| add_channel.run(())>"Add"</button>
                </div>
            }.into_any() } else { ().into_any() }}

            {move || {
                let channels = channels_for_asset.get();
                if channels.is_empty() {
                    view! { <div class="ai-channel-management-empty">"No channels linked."</div> }.into_any()
                } else {
                    view! {
                        <div class="ai-channel-toolbar">
                            <input class="ai-channel-search" type="text" placeholder="Search channels..."
                                prop:value={move || search.get()}
                                on:input=move |ev| {
                                    set_search.set(event_target_value(&ev));
                                    set_page.set(0);
                                }
                            />
                            <select class="ai-channel-filter" prop:value={move || status_filter.get()}
                                on:change=move |ev| {
                                    set_status_filter.set(event_target_value(&ev));
                                    set_page.set(0);
                                }>
                                <option value="All">"All statuses"</option>
                                <option value="Connected">"Connected"</option>
                                <option value="Disconnected">"Disconnected"</option>
                                <option value="Error">"Error"</option>
                            </select>
                            <select class="ai-channel-filter" prop:value={move || type_filter.get()}
                                on:change=move |ev| {
                                    set_type_filter.set(event_target_value(&ev));
                                    set_page.set(0);
                                }>
                                <option value="All">"All types"</option>
                                <option value="Test">"Test"</option>
                                <option value="Airbnb">"Airbnb"</option>
                                <option value="Booking.com">"Booking.com"</option>
                                <option value="Expedia">"Expedia"</option>
                                <option value="Vrbo">"Vrbo"</option>
                                <option value="LinkedIn">"LinkedIn"</option>
                                <option value="EBay">"eBay"</option>
                                <option value="Amazon">"Amazon"</option>
                                <option value="Etsy">"Etsy"</option>
                                <option value="Kogan">"Kogan"</option>
                                <option value="Other">"Other"</option>
                            </select>
                            <select class="ai-channel-filter" prop:value={move || sort_by.get()}
                                on:change=move |ev| set_sort_by.set(event_target_value(&ev))>
                                <option value="name">"Name"</option>
                                <option value="status">"Status"</option>
                                <option value="type">"Type"</option>
                                <option value="last_sync">"Last sync"</option>
                            </select>
                        </div>
                    }.into_any()
                }
            }}

            {move || {
                let total = filtered_channels.get().len();
                view! {
                    <div class="ai-channel-list-meta">
                        <span>{total.to_string()}" channels found"</span>
                        {move || if can_link && total > 0 { view! {
                            <div class="ai-channel-selection-actions">
                                <button class="pf-small-btn" on:click=move |_| select_all.run(())>"Select all"</button>
                                <button class="pf-small-btn" on:click=move |_| clear_selection.run(())>"Clear"</button>
                            </div>
                        }.into_any() } else { ().into_any() }}
                    </div>
                }.into_any()
            }}

            {move || {
                let channels = paginated_channels.get();
                if channels.is_empty() {
                    view! { <div class="ai-channel-management-empty">"No channels match the current filters."</div> }.into_any()
                } else {
                    view! {
                        <div class="ai-channel-list">
                            {channels.into_iter().map(|c| {
                                let cid = c.id;
                                let label = channel_type_label(&c.channel_type).to_string();
                                let status = format!("{:?}", c.connection_status);
                                let icon = status_icon(&c.connection_status);
                                let rate = c.nightly_rate_override.map(|r| format!("${:.2}", r)).unwrap_or_else(|| "—".to_string());
                                let last = c.last_sync_status.clone().unwrap_or_else(|| "Never synced".to_string());
                                let is_selected = move || selected.get().contains(&cid);
                                view! {
                                    <div class="ai-channel-row"
                                        class:ai-channel-row-selected={is_selected}
                                        on:click=move |_| set_editing_channel.set(Some(cid))
                                    >
                                        {if can_link { view! {
                                            <input type="checkbox" class="ai-channel-checkbox"
                                                checked={is_selected}
                                                on:click=move |ev| {
                                                    ev.stop_propagation();
                                                    toggle_selected.run(cid);
                                                }
                                            />
                                        }.into_any() } else { ().into_any() }}
                                        <span class="ai-channel-status-icon">{icon}</span>
                                        <span class="ai-channel-row-name">{c.name.clone()}</span>
                                        <span class="ai-channel-row-badge ai-channel-type-badge">{label}</span>
                                        <span class="ai-channel-row-badge ai-channel-status-badge">{status}</span>
                                        <span class="ai-channel-row-rate">{rate}</span>
                                        <span class="ai-channel-row-last">{last}</span>
                                    </div>
                                }
                            }).collect::<Vec<_>>()}
                        </div>
                    }.into_any()
                }
            }}

            {move || {
                let total = total_pages.get();
                let current = page.get() + 1;
                if total > 1 { view! {
                    <div class="ai-channel-pagination">
                        <button class="pf-small-btn" on:click=move |_| set_page.set(0) disabled={move || page.get() == 0}>"First"</button>
                        <button class="pf-small-btn" on:click=move |_| set_page.set(page.get().saturating_sub(1)) disabled={move || page.get() == 0}>"Prev"</button>
                        <span class="ai-channel-page-info">{current.to_string()}" / "{total.to_string()}</span>
                        <button class="pf-small-btn" on:click=move |_| set_page.set((page.get() + 1).min(total - 1)) disabled={move || page.get() + 1 >= total}>"Next"</button>
                        <button class="pf-small-btn" on:click=move |_| set_page.set(total - 1) disabled={move || page.get() + 1 >= total}>"Last"</button>
                    </div>
                }.into_any() } else { ().into_any() }
            }}

            {move || {
                let count = selected.get().len();
                if can_link && count > 0 { view! {
                    <div class="ai-channel-bulk-bar">
                        <span class="ai-channel-bulk-count">{count.to_string()}" selected"</span>
                        <div class="ai-channel-bulk-actions">
                            <button class="pf-small-btn" on:click=move |_| bulk_connect.run(())>"Connect"</button>
                            <button class="pf-small-btn" on:click=move |_| bulk_disconnect.run(())>"Disconnect"</button>
                            <button class="pf-small-btn" on:click=move |_| bulk_sync.run(())>"Sync"</button>
                            <button class="pf-small-btn" on:click=move |_| bulk_delete.run(())>"Delete"</button>
                        </div>
                        <button class="pf-small-btn" on:click=move |_| clear_selection.run(())>"Clear"</button>
                    </div>
                }.into_any() } else { ().into_any() }
            }}

            {move || if let Some(cid) = editing_channel.get() {
                view! {
                    <ChannelManagementWindow channel_id={cid} on_close={on_close_channel_window} />
                }.into_any()
            } else { ().into_any() }}
        </div>
    }
}

/// Asset Booking Controls — booking management panel (create/list/cancel bookings).
/// Role-ready: respects `can_book` permission flag independently from linking controls.
#[component]
pub(crate) fn AssetBookingControls(
    asset_id: Uuid,
    asset_name: String,
    portfolio_id: Option<Uuid>,
    can_book: bool,
) -> impl IntoView {
    let app_store = use_app_store();
    let calendar_store = use_calendar_store();
    let (asset_name_signal, _) = signal(asset_name);

    let bookings_for_asset = Memo::new(move |_| {
        app_store
            .get()
            .bookings_for_asset(asset_id)
            .into_iter()
            .cloned()
            .collect::<Vec<_>>()
    });

    let (show_booking_form, set_show_booking_form) = signal(false);
    let booking_form_ref = NodeRef::<leptos::html::Div>::new();
    let (guest_name, set_guest_name) = signal(String::new());
    let (start_date, set_start_date) = signal(String::new());
    let (end_date, set_end_date) = signal(String::new());
    let (cost_per_night, set_cost_per_night) = signal(String::from("100"));
    let (conflict_msg, set_conflict_msg) = signal(Option::<String>::None);
    let (form_error, set_form_error) = signal(Option::<String>::None);

    let create_booking = Callback::new(move |_| {
        let guest = guest_name.get();
        let start_str = start_date.get();
        let end_str = end_date.get();
        let cost = cost_per_night.get();

        if guest.trim().is_empty() || start_str.trim().is_empty() || end_str.trim().is_empty() {
            set_form_error.set(Some("All fields are required".to_string()));
            return;
        }

        let start_naive = match NaiveDate::parse_from_str(&start_str, "%Y-%m-%d") {
            Ok(d) => d,
            Err(_) => {
                set_form_error.set(Some("Invalid start date (YYYY-MM-DD)".to_string()));
                return;
            }
        };
        let end_naive = match NaiveDate::parse_from_str(&end_str, "%Y-%m-%d") {
            Ok(d) => d,
            Err(_) => {
                set_form_error.set(Some("Invalid end date (YYYY-MM-DD)".to_string()));
                return;
            }
        };
        let start = start_naive.and_hms_opt(15, 0, 0).unwrap().and_utc();
        let end = end_naive.and_hms_opt(10, 0, 0).unwrap().and_utc();

        if end <= start {
            set_form_error.set(Some("End date must be after start date".to_string()));
            return;
        }

        let cost_val = match cost.parse::<f64>() {
            Ok(v) => v,
            Err(_) => {
                set_form_error.set(Some("Invalid nightly rate".to_string()));
                return;
            }
        };

        let channel_id = app_store
            .get()
            .channels_for_asset(asset_id)
            .first()
            .map(|c| c.id);

        let overlaps = app_store
            .get()
            .overlapping_bookings(asset_id, start, end, None)
            .len();
        if overlaps > 0 {
            set_conflict_msg.set(Some(
                "Warning: this booking overlaps an existing reservation.".to_string(),
            ));
        } else {
            set_conflict_msg.set(None);
        }

        let mut booking = Booking::new(
            asset_id,
            channel_id,
            BookingSource::Manual,
            guest,
            start,
            end,
            cost_val,
        );
        booking.status = BookingStatus::Confirmed;

        let booking_clone = booking.clone();
        let channel_name = channel_id
            .and_then(|cid| app_store.with(|s| s.get_channel(cid).map(|c| c.name.clone())));
        let asset_name_clone = asset_name_signal.get_untracked();
        app_store.update(|s| s.add_booking(booking));
        calendar_store.update(|s| {
            s.sync_booking_event(
                &booking_clone,
                &asset_name_clone,
                channel_name.as_deref(),
                portfolio_id,
            );
        });

        set_guest_name.set(String::new());
        set_start_date.set(String::new());
        set_end_date.set(String::new());
        set_show_booking_form.set(false);
        set_form_error.set(None);
    });

    let add_cleaning_for_booking = Callback::new(move |booking_id: Uuid| {
        app_store.update(|s| {
            if let Some(task) = s.add_cleaning_task_for_booking(booking_id, 4) {
                let task_clone = task.clone();
                let asset_name_clone = asset_name_signal.get_untracked();
                calendar_store.update(|cs| {
                    cs.sync_service_task_event(&task_clone, &asset_name_clone, portfolio_id);
                });
            }
        });
    });

    let cancel_booking = Callback::new(move |booking_id: Uuid| {
        app_store.update(|s| {
            if let Some(b) = s.get_booking_mut(booking_id) {
                b.mark_cancelled("Manual");
                let b = b.clone();
                let asset_name_clone = asset_name_signal.get_untracked();
                let channel_name = b
                    .channel_id
                    .and_then(|cid| s.get_channel(cid))
                    .map(|c| c.name.clone());
                calendar_store.update(|cs| {
                    cs.sync_booking_event(
                        &b,
                        &asset_name_clone,
                        channel_name.as_deref(),
                        portfolio_id,
                    );
                });
            }
        });
    });

    let simulate_change = Callback::new(move |booking_id: Uuid| {
        app_store.update(|s| {
            let start = Some(Utc::now() + Duration::days(2));
            let end = Some(Utc::now() + Duration::days(5));
            if let Some(b) = s.simulate_booking_change(booking_id, start, end, Some(120.0), None) {
                let b = b.clone();
                let asset_name_clone = asset_name_signal.get_untracked();
                let channel_name = b
                    .channel_id
                    .and_then(|cid| s.get_channel(cid))
                    .map(|c| c.name.clone());
                calendar_store.update(|cs| {
                    cs.sync_booking_event(
                        &b,
                        &asset_name_clone,
                        channel_name.as_deref(),
                        portfolio_id,
                    );
                });
            }
        });
    });

    let close_booking_form_on_outside = move |ev: leptos::ev::MouseEvent| {
        if !show_booking_form.get_untracked() {
            return;
        }
        if let Some(form) = booking_form_ref.get() {
            let outside = ev.target().map_or(true, |t| {
                t.dyn_ref::<web_sys::Node>()
                    .map_or(true, |n| !form.contains(Some(n)))
            });
            if outside {
                set_show_booking_form.set(false);
            }
        }
    };

    view! {
        <div class="ai-channel-management ai-booking-controls" on:click=close_booking_form_on_outside>
            <div class="ai-channel-management-header">
                <span class="ai-channel-management-title">"Booking Controls"</span>
                {move || if can_book { view! {
                    <button class="pf-small-btn" on:click=move |ev| {
                        ev.stop_propagation();
                        set_show_booking_form.update(|v| *v = !*v);
                    }>
                        {move || if show_booking_form.get() { "Close" } else { "+ Add Booking" }}
                    </button>
                }.into_any() } else { ().into_any() }}
            </div>

            {move || if show_booking_form.get() && can_book { view! {
                <div class="ai-channel-management-form" node_ref=booking_form_ref on:click=move |ev| ev.stop_propagation()>
                    {move || form_error.get().map(|m| view! { <div class="ai-form-error">{m}</div> }.into_any()).unwrap_or_else(|| ().into_any())}
                    {move || conflict_msg.get().map(|m| view! { <div class="ai-form-warning">{m}</div> }.into_any()).unwrap_or_else(|| ().into_any())}
                    <label>"Guest"
                        <input type="text" prop:value={move || guest_name.get()} on:input=move |ev| set_guest_name.set(event_target_value(&ev)) />
                    </label>
                    <label>"Start"
                        <input type="text" prop:value={move || start_date.get()} on:input=move |ev| set_start_date.set(event_target_value(&ev)) placeholder="YYYY-MM-DD" />
                    </label>
                    <label>"End"
                        <input type="text" prop:value={move || end_date.get()} on:input=move |ev| set_end_date.set(event_target_value(&ev)) placeholder="YYYY-MM-DD" />
                    </label>
                    <label>"Rate / night"
                        <input type="text" prop:value={move || cost_per_night.get()} on:input=move |ev| set_cost_per_night.set(event_target_value(&ev)) />
                    </label>
                    <button class="pf-small-btn" on:click=move |_| create_booking.run(())>"Save to Calendar"</button>
                </div>
            }.into_any() } else { ().into_any() }}

            <div class="ai-bookings-list">
                {move || {
                    let bookings = bookings_for_asset.get();
                    if bookings.is_empty() {
                        view! { <div class="ai-bookings-empty">"No bookings yet."</div> }.into_any()
                    } else {
                        view! {
                            <div>
                                {bookings.into_iter().map(|b| {
                                    let bid = b.id;
                                    let status = format!("{:?}", b.status);
                                    let source = b.channel_label();
                                    let nights = b.nights;
                                    let total = format!("${:.2}", b.total);
                                    let start = b.start_datetime.format("%d %b %Y").to_string();
                                    let end = b.end_datetime.format("%d %b %Y").to_string();
                                    view! {
                                        <div class="ai-booking-row">
                                            <div class="ai-booking-guest">{b.guest_name.clone()}</div>
                                            <div class="ai-booking-meta">
                                                <span>{start}" → "{end}</span>
                                                <span>{nights}" nights"</span>
                                                <span>"Total: "{total}</span>
                                                <span>"Source: "{source}</span>
                                                <span>"Status: "{status}</span>
                                            </div>
                                            {if can_book { view! {
                                                <div class="ai-booking-actions">
                                                    <button class="pf-small-btn" on:click=move |_| add_cleaning_for_booking.run(bid)>"Add Cleaning"</button>
                                                    <button class="pf-small-btn" on:click=move |_| simulate_change.run(bid)>"Simulate Change"</button>
                                                    <button class="pf-small-btn" on:click=move |_| cancel_booking.run(bid)>"Cancel"</button>
                                                </div>
                                            }.into_any() } else { ().into_any() }}
                                        </div>
                                    }
                                }).collect::<Vec<_>>()}
                            </div>
                        }.into_any()
                    }
                }}
            </div>
        </div>
    }
}

/// Add Channel Modal — creates a new channel and links it to an asset.
#[component]
pub(crate) fn AddChannelModal(
    asset_id: Uuid,
    asset_name: String,
    portfolio_id: Option<Uuid>,
    on_close: Callback<()>,
) -> impl IntoView {
    let app_store = use_app_store();
    let (name, set_name) = signal(format!("Test Channel - {}", asset_name));
    let (channel_type, set_channel_type) = signal("Test".to_string());
    let (rate, set_rate) = signal(String::new());
    let (form_error, set_form_error) = signal(Option::<String>::None);

    let save = Callback::new(move |_| {
        set_form_error.set(None);
        let name = name.get().trim().to_string();
        if name.is_empty() {
            set_form_error.set(Some("Channel name is required".to_string()));
            return;
        }
        let rate = if rate.get().trim().is_empty() {
            None
        } else {
            match rate.get().trim().parse::<f64>() {
                Ok(v) if v >= 0.0 => Some(v),
                _ => {
                    set_form_error.set(Some("Invalid nightly rate".to_string()));
                    return;
                }
            }
        };
        let channel_type = match channel_type.get().as_str() {
            "Airbnb" => ChannelType::Airbnb,
            "BookingCom" => ChannelType::BookingCom,
            "Expedia" => ChannelType::Expedia,
            "Vrbo" => ChannelType::Vrbo,
            "LinkedIn" => ChannelType::LinkedIn,
            "EBay" => ChannelType::EBay,
            "Gumtree" => ChannelType::Gumtree,
            "FacebookMarketplace" => ChannelType::FacebookMarketplace,
            "Amazon" => ChannelType::Amazon,
            "Etsy" => ChannelType::Etsy,
            "Kogan" => ChannelType::Kogan,
            _ => ChannelType::Test,
        };
        let mut channel = Channel::new_test_channel(name, Some(asset_id), portfolio_id);
        channel.channel_type = channel_type;
        channel.nightly_rate_override = rate;
        let cid = channel.id;
        app_store.update(|s| {
            s.add_channel(channel);
            if let Some(pid) = portfolio_id {
                if let Some(p) = s.get_portfolio_mut(pid) {
                    if let Some(a) = p.assets.iter_mut().find(|a| a.id == asset_id) {
                        a.channel_ids.push(cid);
                    } else {
                        for g in p.asset_groups.iter_mut() {
                            if let Some(a) = g.assets.iter_mut().find(|a| a.id == asset_id) {
                                a.channel_ids.push(cid);
                                break;
                            }
                        }
                    }
                }
            } else {
                for p in s.portfolios.iter_mut() {
                    if let Some(a) = p.assets.iter_mut().find(|a| a.id == asset_id) {
                        a.channel_ids.push(cid);
                        break;
                    }
                    for g in p.asset_groups.iter_mut() {
                        if let Some(a) = g.assets.iter_mut().find(|a| a.id == asset_id) {
                            a.channel_ids.push(cid);
                            break;
                        }
                    }
                }
            }
        });
        on_close.run(());
    });

    view! {
        <div class="doc-modal-overlay" on:click=move |_| on_close.run(())>
            <div class="doc-modal channel-management-window" on:click=|ev| ev.stop_propagation()>
                <div class="doc-modal-header">
                    <span class="doc-modal-title">"Add Channel"</span>
                    <button class="doc-modal-close" aria-label="Close add channel" on:click=move |_| on_close.run(())>"✕"</button>
                </div>
                <div class="doc-modal-body">
                    <div class="channel-management-form">
                        {move || form_error.get().map(|m| view! { <div class="ai-form-error">{m}</div> }.into_any()).unwrap_or_else(|| ().into_any())}
                        <label>"Channel name"
                            <input type="text" prop:value={move || name.get()} on:input=move |ev| set_name.set(event_target_value(&ev)) />
                        </label>
                        <label>"Channel type"
                            <select prop:value={move || channel_type.get()} on:change=move |ev| set_channel_type.set(event_target_value(&ev))>
                                <option value="Test">"Test Channel"</option>
                                <option value="Airbnb">"Airbnb"</option>
                                <option value="BookingCom">"Booking.com"</option>
                                <option value="Expedia">"Expedia"</option>
                                <option value="Vrbo">"Vrbo"</option>
                                <option value="LinkedIn">"LinkedIn"</option>
                                <option value="EBay">"eBay"</option>
                                <option value="Amazon">"Amazon"</option>
                                <option value="Etsy">"Etsy"</option>
                                <option value="Kogan">"Kogan"</option>
                            </select>
                        </label>
                        <label>"Nightly rate (optional)"
                            <input type="text" prop:value={move || rate.get()} on:input=move |ev| set_rate.set(event_target_value(&ev)) placeholder="e.g. 100" />
                        </label>
                        <div class="channel-management-actions">
                            <button class="login-btn" on:click=move |_| on_close.run(())>"Cancel"</button>
                            <button class="login-btn sell" on:click=move |_| save.run(())>"Save Channel"</button>
                        </div>
                    </div>
                </div>
            </div>
        </div>
    }
}

#[component]
pub(crate) fn ChannelManagementWindow(channel_id: Uuid, on_close: Callback<()>) -> impl IntoView {
    let app_store = use_app_store();
    let channel = app_store.with(|s| s.get_channel(channel_id).cloned());

    let (name, set_name) = signal(channel.as_ref().map(|c| c.name.clone()).unwrap_or_default());
    let (nightly_rate, set_nightly_rate) = signal(
        channel
            .as_ref()
            .and_then(|c| c.nightly_rate_override)
            .map(|r| format!("{:.2}", r))
            .unwrap_or_default(),
    );
    let (commission, set_commission) = signal(
        channel
            .as_ref()
            .and_then(|c| c.commission_percent)
            .map(|p| format!("{:.2}", p))
            .unwrap_or_default(),
    );
    let (min_nights, set_min_nights) = signal(
        channel
            .as_ref()
            .and_then(|c| c.minimum_nights)
            .map(|n| n.to_string())
            .unwrap_or_default(),
    );
    let (max_nights, set_max_nights) = signal(
        channel
            .as_ref()
            .and_then(|c| c.maximum_nights)
            .map(|n| n.to_string())
            .unwrap_or_default(),
    );
    let (sync_direction, set_sync_direction) = signal(
        channel
            .as_ref()
            .map(|c| c.sync_direction.clone())
            .unwrap_or_default(),
    );
    let (connection_status, set_connection_status) = signal(
        channel
            .as_ref()
            .map(|c| c.connection_status.clone())
            .unwrap_or_default(),
    );
    let (enabled, set_enabled) = signal(channel.as_ref().map(|c| c.enabled).unwrap_or(true));
    let (form_error, set_form_error) = signal(Option::<String>::None);

    let save = Callback::new(move |_| {
        set_form_error.set(None);

        let nightly_rate = if nightly_rate.get().trim().is_empty() {
            None
        } else {
            match nightly_rate.get().trim().parse::<f64>() {
                Ok(v) if v >= 0.0 => Some(v),
                Ok(_) => {
                    set_form_error.set(Some("Nightly rate must be positive".to_string()));
                    return;
                }
                Err(_) => {
                    set_form_error.set(Some("Invalid nightly rate".to_string()));
                    return;
                }
            }
        };

        let commission = if commission.get().trim().is_empty() {
            None
        } else {
            match commission.get().trim().parse::<f64>() {
                Ok(v) if v >= 0.0 => Some(v),
                Ok(_) => {
                    set_form_error.set(Some("Commission must be positive".to_string()));
                    return;
                }
                Err(_) => {
                    set_form_error.set(Some("Invalid commission".to_string()));
                    return;
                }
            }
        };

        let min_nights = if min_nights.get().trim().is_empty() {
            None
        } else {
            match min_nights.get().trim().parse::<u32>() {
                Ok(v) => Some(v),
                Err(_) => {
                    set_form_error.set(Some("Invalid minimum nights".to_string()));
                    return;
                }
            }
        };

        let max_nights = if max_nights.get().trim().is_empty() {
            None
        } else {
            match max_nights.get().trim().parse::<u32>() {
                Ok(v) => Some(v),
                Err(_) => {
                    set_form_error.set(Some("Invalid maximum nights".to_string()));
                    return;
                }
            }
        };

        if let (Some(min), Some(max)) = (min_nights, max_nights) {
            if min > max {
                set_form_error.set(Some(
                    "Minimum nights cannot exceed maximum nights".to_string(),
                ));
                return;
            }
        }

        app_store.update(|s| {
            if let Some(c) = s.get_channel_mut(channel_id) {
                c.name = name.get();
                c.nightly_rate_override = nightly_rate;
                c.commission_percent = commission;
                c.minimum_nights = min_nights;
                c.maximum_nights = max_nights;
                c.sync_direction = sync_direction.get();
                c.connection_status = connection_status.get();
                c.enabled = enabled.get();
                c.updated_at = Utc::now();
            }
        });

        on_close.run(());
    });

    view! {
        <div class="doc-modal-overlay" on:click=move |_| on_close.run(())>
            <div class="doc-modal channel-management-window" on:click=|ev| ev.stop_propagation()>
                <div class="doc-modal-header">
                    <span class="doc-modal-title">"Channel Management"</span>
                    <button class="doc-modal-close" aria-label="Close channel management" on:click=move |_| on_close.run(())>"✕"</button>
                </div>
                <div class="doc-modal-body">
                    <div class="channel-management-form">
                        {move || form_error.get().map(|m| view! { <div class="ai-form-error">{m}</div> }.into_any()).unwrap_or_else(|| ().into_any())}
                        <label>"Channel name"
                            <input type="text" prop:value={move || name.get()} on:input=move |ev| set_name.set(event_target_value(&ev)) />
                        </label>
                        <label>"Nightly rate (rent)"
                            <input type="text" prop:value={move || nightly_rate.get()} on:input=move |ev| set_nightly_rate.set(event_target_value(&ev)) placeholder="e.g. 100" />
                        </label>
                        <label>"Commission / promotion (%)"
                            <input type="text" prop:value={move || commission.get()} on:input=move |ev| set_commission.set(event_target_value(&ev)) placeholder="e.g. 12.5" />
                        </label>
                        <div class="channel-management-row">
                            <label>"Min nights"
                                <input type="text" prop:value={move || min_nights.get()} on:input=move |ev| set_min_nights.set(event_target_value(&ev)) />
                            </label>
                            <label>"Max nights"
                                <input type="text" prop:value={move || max_nights.get()} on:input=move |ev| set_max_nights.set(event_target_value(&ev)) />
                            </label>
                        </div>
                        <label>"Sync direction"
                            <select prop:value={move || format!("{:?}", sync_direction.get())} on:change=move |ev| {
                                let v = event_target_value(&ev);
                                set_sync_direction.set(match v.as_str() {
                                    "ImportOnly" => SyncDirection::ImportOnly,
                                    "ExportOnly" => SyncDirection::ExportOnly,
                                    _ => SyncDirection::TwoWay,
                                });
                            }>
                                <option value="ImportOnly">"Import only"</option>
                                <option value="ExportOnly">"Export only"</option>
                                <option value="TwoWay">"Two-way"</option>
                            </select>
                        </label>
                        <label>"Connection status"
                            <select prop:value={move || format!("{:?}", connection_status.get())} on:change=move |ev| {
                                let v = event_target_value(&ev);
                                set_connection_status.set(match v.as_str() {
                                    "Connected" => ConnectionStatus::Connected,
                                    "Error" => ConnectionStatus::Error,
                                    _ => ConnectionStatus::Disconnected,
                                });
                            }>
                                <option value="Disconnected">"Disconnected"</option>
                                <option value="Connected">"Connected"</option>
                                <option value="Error">"Error"</option>
                            </select>
                        </label>
                        <label class="channel-management-checkbox">
                            <input type="checkbox" checked=move || enabled.get() on:change=move |ev| set_enabled.set(event_target_checked(&ev)) />
                            "Enabled"
                        </label>
                        <div class="channel-management-actions">
                            <button class="login-btn" on:click=move |_| on_close.run(())>"Cancel"</button>
                            <button class="login-btn sell" on:click=move |_| save.run(())>"Save"</button>
                        </div>
                    </div>
                </div>
            </div>
        </div>
    }
}

// ---------------------------------------------------------------------------
// Marketplace controls — account connection + auto-filled listing setup
// (FLUF-style). Connections are stored locally per asset session; real
// marketplace API integration is future work.
// ---------------------------------------------------------------------------

pub(crate) fn find_asset_in_store(s: &AppStore, asset_id: Uuid) -> Option<crate::models::Asset> {
    for p in &s.portfolios {
        if let Some(a) = p.assets.iter().find(|a| a.id == asset_id) {
            return Some(a.clone());
        }
        for g in &p.asset_groups {
            if let Some(a) = g.assets.iter().find(|a| a.id == asset_id) {
                return Some(a.clone());
            }
        }
    }
    None
}

/// Document names the owner flagged for marketplace listings via
/// tap-and-hold on the asset's doc strip.
pub(crate) fn asset_listing_doc_names(a: &crate::models::Asset) -> Vec<String> {
    a.documents
        .iter()
        .filter(|d| d.listing_enabled)
        .map(|d| d.name.clone())
        .collect()
}

/// Photo URLs flagged for listings. `metadata["listing_images"]` stores the
/// enabled set; when the key is absent every image counts (legacy assets).
pub(crate) fn asset_listing_photo_urls(a: &crate::models::Asset) -> Vec<String> {
    match a.metadata.get("listing_images").and_then(|v| v.as_array()) {
        Some(arr) => {
            let set: std::collections::HashSet<&str> =
                arr.iter().filter_map(|v| v.as_str()).collect();
            a.images
                .iter()
                .filter(|u| set.contains(u.as_str()))
                .cloned()
                .collect()
        }
        None => a.images.clone(),
    }
}

/// Lightweight (id, name, file_type) list of an asset's documents for the
/// listing picker — avoids cloning `Document.content` payloads.
fn find_asset_doc_options(s: &AppStore, asset_id: Uuid) -> Vec<(Uuid, String, String)> {
    for p in &s.portfolios {
        let docs = p
            .assets
            .iter()
            .find(|a| a.id == asset_id)
            .map(|a| &a.documents)
            .or_else(|| {
                p.asset_groups.iter().find_map(|g| {
                    g.assets
                        .iter()
                        .find(|a| a.id == asset_id)
                        .map(|a| &a.documents)
                })
            });
        if let Some(docs) = docs {
            return docs
                .iter()
                .map(|d| (d.id, d.name.clone(), d.file_type.clone()))
                .collect();
        }
    }
    Vec::new()
}

fn attach_channel_to_asset(
    s: &mut AppStore,
    asset_id: Uuid,
    portfolio_id: Option<Uuid>,
    channel: Channel,
) {
    let cid = channel.id;
    s.add_channel(channel);
    if let Some(pid) = portfolio_id {
        if let Some(p) = s.get_portfolio_mut(pid) {
            if let Some(a) = p.assets.iter_mut().find(|a| a.id == asset_id) {
                a.channel_ids.push(cid);
            } else {
                for g in p.asset_groups.iter_mut() {
                    if let Some(a) = g.assets.iter_mut().find(|a| a.id == asset_id) {
                        a.channel_ids.push(cid);
                        break;
                    }
                }
            }
        }
    } else {
        for p in s.portfolios.iter_mut() {
            if let Some(a) = p.assets.iter_mut().find(|a| a.id == asset_id) {
                a.channel_ids.push(cid);
                break;
            }
            for g in p.asset_groups.iter_mut() {
                if let Some(a) = g.assets.iter_mut().find(|a| a.id == asset_id) {
                    a.channel_ids.push(cid);
                    break;
                }
            }
        }
    }
}

/// Shared "Sales" data point stored once on the asset
/// (`metadata["sales"]`) — the overlapping listing criteria sent to every
/// marketplace. Per-store details stay in `marketplace_listings[key]`.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct SalesProfile {
    #[serde(default)]
    pub price: String,
    #[serde(default)]
    pub condition: String,
    #[serde(default)]
    pub tags: Vec<String>,
}

/// Comma-separated list editing shared by tags / photo URLs / doc names.
pub(crate) fn csv_to_list(buf: &str) -> Vec<String> {
    buf.split(',')
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
        .collect()
}

pub(crate) fn load_sales_profile(s: &AppStore, asset_id: Uuid) -> SalesProfile {
    find_asset_metadata(s, asset_id)
        .and_then(|m| m.get("sales").cloned())
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default()
}

/// Cross-marketplace description block — the union of fields Gumtree, eBay
/// and Facebook Marketplace require. Filled once per asset and shown on
/// every marketplace's listing form; marketplace-specific fields may still
/// override per store. Persisted at `asset.metadata["listing_shared"]`.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct SharedListingInfo {
    #[serde(default)]
    pub brand: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub size: String,
    #[serde(default)]
    pub colour: String,
    #[serde(default)]
    pub material: String,
    /// "fixed" | "negotiable" | "free" | "offers"
    #[serde(default)]
    pub price_type: String,
    /// e.g. "shipping" | "pickup" | "dropoff" — comma-edited.
    #[serde(default)]
    pub delivery: Vec<String>,
    #[serde(default)]
    pub payment: String,
    /// "messages" | "phone" | "email"
    #[serde(default)]
    pub contact: String,
    #[serde(default)]
    pub suburb: String,
    #[serde(default)]
    pub warranty: String,
    /// "offered" | "wanted" | "free"
    #[serde(default)]
    pub ad_type: String,
    #[serde(default)]
    pub quantity: String,
    #[serde(default)]
    pub notes: String,
}

pub(crate) fn load_shared_info(s: &AppStore, asset_id: Uuid) -> SharedListingInfo {
    find_asset_metadata(s, asset_id)
        .and_then(|m| m.get("listing_shared").cloned())
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default()
}

fn save_shared_info(s: &mut AppStore, asset_id: Uuid, info: &SharedListingInfo) {
    let Some(a) = find_asset_mut(s, asset_id) else {
        return;
    };
    if !a.metadata.is_object() {
        a.metadata = serde_json::json!({});
    }
    if let Ok(v) = serde_json::to_value(info) {
        a.metadata
            .as_object_mut()
            .unwrap()
            .insert("listing_shared".to_string(), v);
    }
}

// ===== Type & Build-governed listing specs =====
// Each asset type/subtype declares the details a marketplace listing should
// carry — property gets beds/baths, machinery gets serial/hours, and so on.
// Values persist in `asset.metadata["type_specs"]` and are editable both in
// the asset's detail grid and inside each marketplace listing form.

fn ts(key: &'static str, label: &'static str) -> (&'static str, &'static str) {
    (key, label)
}

/// Spec fields for one type/subtype pair — `sub` is matched
/// case-insensitively against the known build names.
fn spec_fields_for(ty: &AssetType, sub_raw: &str) -> Vec<(&'static str, &'static str)> {
    let sub = sub_raw.trim().to_lowercase();
    match ty {
        AssetType::RealEstate => match sub.as_str() {
            "land" => vec![
                ts("land_size", "Land size"),
                ts("frontage", "Frontage"),
                ts("zoning", "Zoning"),
            ],
            "commercial" => vec![
                ts("net_area", "Net area (m²)"),
                ts("zoning", "Zoning"),
                ts("year_built", "Year built"),
                ts("car_spaces", "Car spaces"),
                ts("foot_traffic", "Foot traffic"),
                ts("signage", "Signage"),
            ],
            "industrial" => vec![
                ts("net_area", "Net area (m²)"),
                ts("zoning", "Zoning"),
                ts("year_built", "Year built"),
                ts("car_spaces", "Car spaces"),
                ts("clearance_height", "Clearance height (m)"),
                ts("power_supply", "Power supply"),
            ],
            "retail" => vec![
                ts("net_area", "Net area (m²)"),
                ts("zoning", "Zoning"),
                ts("year_built", "Year built"),
                ts("car_spaces", "Car spaces"),
                ts("foot_traffic", "Foot traffic"),
                ts("signage", "Signage"),
            ],
            "apartment" | "unit" => vec![
                ts("beds", "Beds"),
                ts("baths", "Baths"),
                ts("car_spaces", "Car spaces"),
                ts("strata", "Strata"),
                ts("floor_level", "Floor level"),
                ts("year_built", "Year built"),
            ],
            "townhouse" => vec![
                ts("beds", "Beds"),
                ts("baths", "Baths"),
                ts("car_spaces", "Car spaces"),
                ts("land_size", "Land size"),
                ts("strata", "Strata"),
                ts("year_built", "Year built"),
            ],
            _ => vec![
                ts("beds", "Beds"),
                ts("baths", "Baths"),
                ts("car_spaces", "Car spaces"),
                ts("land_size", "Land size"),
                ts("year_built", "Year built"),
                ts("council_rates", "Council rates"),
            ],
        },
        AssetType::Vehicle => match sub.as_str() {
            "car" => vec![
                ts("make", "Make"),
                ts("model", "Model"),
                ts("year", "Year"),
                ts("body", "Body type"),
                ts("seats", "Seats"),
                ts("odometer", "Odometer (km)"),
                ts("fuel", "Fuel"),
                ts("transmission", "Transmission"),
                ts("vin", "VIN / plate"),
            ],
            "truck" => vec![
                ts("make", "Make"),
                ts("model", "Model"),
                ts("year", "Year"),
                ts("cab", "Cab type"),
                ts("payload", "Payload (kg)"),
                ts("gvm", "GVM (kg)"),
                ts("odometer", "Odometer (km)"),
                ts("fuel", "Fuel"),
                ts("vin", "VIN / plate"),
            ],
            "van" => vec![
                ts("make", "Make"),
                ts("model", "Model"),
                ts("year", "Year"),
                ts("seats", "Seats"),
                ts("payload", "Payload (kg)"),
                ts("odometer", "Odometer (km)"),
                ts("fuel", "Fuel"),
                ts("transmission", "Transmission"),
                ts("vin", "VIN / plate"),
            ],
            "trailer" => vec![
                ts("year", "Year"),
                ts("length", "Length (m)"),
                ts("payload", "Payload (kg)"),
                ts("gvm", "GVM (kg)"),
                ts("axles", "Axles"),
                ts("vin", "VIN"),
            ],
            "bus" => vec![
                ts("make", "Make"),
                ts("model", "Model"),
                ts("year", "Year"),
                ts("seats", "Seats"),
                ts("odometer", "Odometer (km)"),
                ts("fuel", "Fuel"),
                ts("vin", "VIN / plate"),
            ],
            "rv" => vec![
                ts("make", "Make"),
                ts("model", "Model"),
                ts("year", "Year"),
                ts("length", "Length (m)"),
                ts("sleeps", "Sleeps"),
                ts("fuel", "Fuel"),
                ts("vin", "VIN / plate"),
            ],
            "motorcycle" => vec![
                ts("make", "Make"),
                ts("model", "Model"),
                ts("year", "Year"),
                ts("odometer", "Odometer (km)"),
                ts("engine_cc", "Engine (cc)"),
                ts("vin", "VIN / plate"),
            ],
            "boat" => vec![
                ts("make", "Make"),
                ts("model", "Model"),
                ts("year", "Year"),
                ts("length", "Length (m)"),
                ts("engine_hours", "Engine hours"),
                ts("hull", "Hull material"),
            ],
            _ => vec![
                ts("make", "Make"),
                ts("model", "Model"),
                ts("year", "Year"),
                ts("odometer", "Odometer (km)"),
                ts("fuel", "Fuel"),
                ts("transmission", "Transmission"),
                ts("vin", "VIN / plate"),
            ],
        },
        AssetType::Equipment => match sub.as_str() {
            "machinery" => vec![
                ts("serial", "Serial"),
                ts("hours", "Hours used"),
                ts("power", "Power source"),
                ts("weight", "Weight (kg)"),
                ts("year_made", "Year made"),
            ],
            "electronics" => vec![
                ts("brand", "Brand"),
                ts("model", "Model"),
                ts("storage", "Storage"),
                ts("screen", "Screen size"),
                ts("battery", "Battery health"),
            ],
            "furniture" => vec![
                ts("material", "Material"),
                ts("dimensions", "Dimensions"),
                ts("colour", "Colour"),
                ts("condition_note", "Condition notes"),
            ],
            "it hardware" => vec![
                ts("brand", "Brand"),
                ts("model", "Model"),
                ts("storage", "Storage"),
                ts("specs", "Specs"),
                ts("serial", "Serial"),
                ts("warranty_info", "Warranty"),
            ],
            "tools" => vec![
                ts("brand", "Brand"),
                ts("model", "Model"),
                ts("tool_type", "Tool type"),
                ts("voltage", "Voltage"),
                ts("serial", "Serial"),
            ],
            "appliances" => vec![
                ts("brand", "Brand"),
                ts("model", "Model"),
                ts("appliance_type", "Appliance type"),
                ts("energy_rating", "Energy rating"),
                ts("serial", "Serial"),
                ts("warranty_info", "Warranty"),
            ],
            _ => vec![
                ts("brand", "Brand"),
                ts("model", "Model"),
                ts("power", "Power"),
                ts("serial", "Serial"),
                ts("year_made", "Year made"),
            ],
        },
        AssetType::Stock => match sub.as_str() {
            "etf" => vec![
                ts("ticker", "Ticker"),
                ts("exchange", "Exchange"),
                ts("units", "Units / shares"),
                ts("expense_ratio", "Expense ratio %"),
            ],
            "options" => vec![
                ts("underlying", "Underlying"),
                ts("strike", "Strike price"),
                ts("expiry", "Expiry"),
                ts("quantity", "Contracts"),
                ts("premium", "Premium"),
            ],
            "futures" => vec![
                ts("underlying", "Underlying"),
                ts("contract_month", "Contract month"),
                ts("quantity", "Contracts"),
                ts("margin", "Margin"),
            ],
            "bonds" => vec![
                ts("issuer", "Issuer"),
                ts("coupon", "Coupon %"),
                ts("maturity", "Maturity"),
                ts("face_value", "Face value"),
            ],
            _ => vec![
                ts("ticker", "Ticker"),
                ts("exchange", "Exchange"),
                ts("quantity", "Quantity"),
                ts("dividend_yield", "Dividend yield"),
            ],
        },
        AssetType::Bond => vec![
            ts("issuer", "Issuer"),
            ts("coupon", "Coupon %"),
            ts("maturity", "Maturity"),
            ts("face_value", "Face value"),
            ts("rating", "Credit rating"),
        ],
        AssetType::Commodity => match sub.as_str() {
            "metals" => vec![
                ts("metal_type", "Metal"),
                ts("quantity", "Quantity"),
                ts("grade", "Grade"),
                ts("origin", "Origin"),
                ts("delivery", "Delivery month"),
            ],
            "energy" => vec![
                ts("product", "Product (oil/gas/etc)"),
                ts("quantity", "Quantity"),
                ts("unit", "Unit"),
                ts("grade", "Grade"),
                ts("delivery", "Delivery month"),
            ],
            "livestock" => vec![
                ts("animal_type", "Animal type"),
                ts("head_count", "Head count"),
                ts("weight", "Weight (kg)"),
                ts("origin", "Origin"),
            ],
            _ => vec![
                ts("crop", "Crop / product"),
                ts("quantity", "Quantity"),
                ts("grade", "Grade"),
                ts("origin", "Origin"),
                ts("delivery", "Delivery month"),
            ],
        },
        AssetType::Digital => match sub.as_str() {
            "software" => vec![
                ts("platform", "Platform"),
                ts("license_key", "License key"),
                ts("seats", "Seats / users"),
                ts("version", "Version"),
                ts("unlock", "Unlock date"),
            ],
            "domain" => vec![
                ts("registrar", "Registrar"),
                ts("expires", "Expiry date"),
                ts("auto_renew", "Auto-renew"),
            ],
            "nft" => vec![
                ts("platform", "Platform"),
                ts("contract", "Contract address"),
                ts("token_id", "Token ID"),
                ts("supply", "Supply"),
            ],
            "license" => vec![
                ts("platform", "Platform"),
                ts("license_key", "License key"),
                ts("seats", "Seats"),
                ts("expires", "Expiry date"),
            ],
            _ => vec![
                ts("platform", "Platform"),
                ts("wallet", "Wallet"),
                ts("contract", "Contract address"),
                ts("supply", "Supply"),
                ts("unlock", "Unlock date"),
            ],
        },
        AssetType::IntellectualProperty => match sub.as_str() {
            "patent" => vec![
                ts("jurisdiction", "Jurisdiction"),
                ts("patent_number", "Patent number"),
                ts("filed", "Filed"),
                ts("expires", "Expires"),
                ts("licensed", "Licensed"),
            ],
            "trademark" => vec![
                ts("jurisdiction", "Jurisdiction"),
                ts("mark_number", "Mark number"),
                ts("classes", "Classes"),
                ts("filed", "Filed"),
                ts("expires", "Expires"),
                ts("licensed", "Licensed"),
            ],
            "copyright" => vec![
                ts("jurisdiction", "Jurisdiction"),
                ts("registration", "Registration no."),
                ts("filed", "Filed"),
                ts("licensed", "Licensed"),
            ],
            "trade secret" => vec![
                ts("filed", "Date established"),
                ts("licensed", "Licensed"),
                ts("jurisdiction", "Jurisdiction"),
            ],
            _ => vec![
                ts("jurisdiction", "Jurisdiction"),
                ts("filed", "Filed"),
                ts("expires", "Expires"),
                ts("licensed", "Licensed"),
            ],
        },
        AssetType::Channel => match sub.as_str() {
            "direct" | "website" => vec![
                ts("url", "URL"),
                ts("monthly_bookings", "Bookings / month"),
                ts("revenue_share", "Revenue share"),
                ts("contact_channel", "Contact channel"),
            ],
            _ => vec![
                ts("platform", "Platform"),
                ts("url", "URL"),
                ts("occupancy", "Occupancy %"),
                ts("guest_rating", "Guest rating"),
                ts("revenue_share", "Revenue share"),
            ],
        },
        AssetType::Furniture => vec![
            ts("material", "Material"),
            ts("dimensions", "Dimensions"),
            ts("colour", "Colour"),
            ts("style", "Style"),
            ts("condition_note", "Condition notes"),
        ],
        AssetType::Clothing => vec![
            ts("brand", "Brand"),
            ts("size", "Size"),
            ts("colour", "Colour"),
            ts("material", "Material"),
            ts("condition_note", "Condition notes"),
        ],
        AssetType::Jewelry => vec![
            ts("material", "Material"),
            ts("karat", "Karat / purity"),
            ts("gemstone", "Gemstone"),
            ts("hallmarks", "Hallmarks"),
            ts("certificate", "Certificate"),
            ts("condition_note", "Condition notes"),
        ],
        AssetType::Collectibles => vec![
            ts("era", "Era / period"),
            ts("provenance", "Provenance"),
            ts("edition", "Edition / mintage"),
            ts("certificate", "Certificate"),
            ts("condition_note", "Condition notes"),
        ],
        AssetType::Media => vec![
            ts("format", "Format"),
            ts("genre", "Genre"),
            ts("edition", "Edition"),
            ts("region", "Region code"),
            ts("condition_note", "Condition notes"),
        ],
        AssetType::ToysAndGames => vec![
            ts("brand", "Brand"),
            ts("completeness", "Completeness"),
            ts("age_rating", "Age rating"),
            ts("condition_note", "Condition notes"),
        ],
        AssetType::SportingGoods => vec![
            ts("brand", "Brand"),
            ts("size", "Size"),
            ts("condition_note", "Condition notes"),
        ],
        AssetType::MusicalInstruments => vec![
            ts("brand", "Brand"),
            ts("model", "Model"),
            ts("serial", "Serial"),
            ts("year_made", "Year made"),
            ts("condition_note", "Condition notes"),
        ],
        AssetType::Baby => vec![
            ts("size", "Size / age"),
            ts("safety_certified", "Safety certified"),
            ts("condition_note", "Condition notes"),
        ],
        AssetType::Pet => vec![
            ts("size", "Size"),
            ts("health_notes", "Health notes"),
            ts("condition_note", "Condition notes"),
        ],
        AssetType::Electronics => vec![
            ts("brand", "Brand"),
            ts("model", "Model"),
            ts("specs", "Specs"),
            ts("serial", "Serial"),
            ts("warranty_info", "Warranty"),
        ],
        AssetType::AutoParts => vec![
            ts("part_type", "Part type"),
            ts("fitment", "Fitment"),
            ts("brand", "Brand"),
            ts("condition_note", "Condition notes"),
        ],
        AssetType::Custom(_) => vec![
            ts("brand", "Brand"),
            ts("model", "Model"),
            ts("size", "Size"),
            ts("colour", "Colour"),
            ts("material", "Material"),
        ],
    }
}

/// Spec keys that share storage with the cross-marketplace shared block —
/// one value, one store, so the marketplace never lists the same datum
/// under both SHARED and TYPE & BUILD. `make` is a vehicle's brand and
/// `dimensions` the shared "size / dims" field.
fn spec_shared_field(key: &str) -> Option<&'static str> {
    match key {
        "brand" | "make" => Some("brand"),
        "model" => Some("model"),
        "size" | "dimensions" => Some("size"),
        "colour" => Some("colour"),
        "material" => Some("material"),
        _ => None,
    }
}

/// Decoded `type_spec_base` override — an optional custom title plus an
/// optional schema base. `base: None` means the asset's own Type & Build
/// drives the spec fields (a title alone still applies to that own type).
#[derive(Clone, Debug, Default)]
pub(crate) struct SpecBaseOverride {
    pub title: Option<String>,
    pub base: Option<(AssetType, String)>,
}

/// Parse the "TypeLabel|Subtype" base segment (also accepts a bare type).
fn parse_spec_base_base(raw: &str) -> Option<(AssetType, String)> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    let (t, s) = raw.split_once('|').unwrap_or((raw, ""));
    Some((AssetType::from_input(t.trim()), s.trim().to_string()))
}

/// Decode a stored `type_spec_base` string — legacy "Type|Subtype" pipe
/// format, or JSON {"title": ..., "base": "Type|Subtype"} when a custom
/// title is set. Empty/absent means no override.
fn parse_spec_base_value(raw: &str) -> Option<SpecBaseOverride> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    if raw.starts_with('{') {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(raw) {
            let title = v
                .get("title")
                .and_then(|t| t.as_str())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            let base = v
                .get("base")
                .and_then(|b| b.as_str())
                .and_then(parse_spec_base_base);
            if title.is_none() && base.is_none() {
                return None;
            }
            return Some(SpecBaseOverride { title, base });
        }
    }
    Some(SpecBaseOverride {
        title: None,
        base: parse_spec_base_base(raw),
    })
}

/// The asset's explicit spec base override, fully decoded.
fn asset_spec_base_override(a: &Asset) -> Option<SpecBaseOverride> {
    a.metadata
        .get("type_spec_base")
        .and_then(|v| v.as_str())
        .and_then(parse_spec_base_value)
}

/// The schema base half of the override — `metadata["type_spec_base"]`
/// "TypeLabel|Subtype" (e.g. "RealEstate|House") so a Custom type like
/// "testestate" can declare the specs of a real type+build.
fn asset_spec_base(a: &Asset) -> Option<(AssetType, String)> {
    asset_spec_base_override(a).and_then(|o| o.base)
}

/// The type/subtype actually driving this asset's spec fields — the spec
/// base override when set, otherwise the asset's own Type & Build.
pub(crate) fn effective_spec_base(a: &Asset) -> (AssetType, String) {
    asset_spec_base(a).unwrap_or_else(|| {
        (
            a.asset_type.clone(),
            a.asset_subtype.clone().unwrap_or_default(),
        )
    })
}

/// Spec fields the asset's effective Type & Build base declares.
pub(crate) fn type_spec_fields(a: &Asset) -> Vec<(&'static str, &'static str)> {
    let (ty, sub) = effective_spec_base(a);
    spec_fields_for(&ty, &sub)
}

/// Custom title set on the spec base, when present — replaces the
/// type/subtype label shown for this asset's specs.
pub(crate) fn spec_base_title(a: &Asset) -> Option<String> {
    asset_spec_base_override(a).and_then(|o| o.title)
}

/// "Type label / subtype" for the effective spec base — shown in the
/// asset grid and marketplace TYPE & BUILD headers. A custom title wins
/// over the underlying type/subtype label.
pub(crate) fn spec_base_label(a: &Asset) -> (String, String) {
    if let Some(title) = spec_base_title(a) {
        return (title, String::new());
    }
    let (ty, sub) = effective_spec_base(a);
    (ty.display_label(), sub)
}

/// (base input text, title text) for the spec-base editor — both "" when
/// no override is stored so placeholders can show the asset's own type.
/// Base text uses the friendly "Type — Subtype" form the datalist offers.
pub(crate) fn spec_base_display_parts(a: &Asset) -> (String, String) {
    match asset_spec_base_override(a) {
        None => (String::new(), String::new()),
        Some(o) => {
            let base = o
                .base
                .map(|(ty, sub)| {
                    let t = ty.display_label();
                    let sub = sub.trim();
                    if sub.is_empty() {
                        t
                    } else {
                        format!("{} — {}", t, sub)
                    }
                })
                .unwrap_or_default();
            (base, o.title.unwrap_or_default())
        }
    }
}

/// Parse free text into a canonical (AssetType, subtype) base — accepts
/// the friendly "Real Estate — House" datalist form, the stored
/// "RealEstate|House" pipe form, or a bare custom type like "testestate".
fn normalize_spec_base_input(s: &str) -> Option<(AssetType, String)> {
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    let (t, sub) = if let Some((a, b)) = s.split_once(" — ") {
        (a.trim(), b.trim().to_string())
    } else if let Some((a, b)) = s.split_once('|') {
        (a.trim(), b.trim().to_string())
    } else {
        (s, String::new())
    };
    if t.is_empty() {
        return None;
    }
    Some((AssetType::from_input(t), sub))
}

/// Encode the spec-base editor's two fields into the stored
/// `type_spec_base` string — legacy "Type|Subtype" when untitled, JSON
/// {"title","base"} when a custom title is set. Empty title+base clears
/// the override so the asset's own Type & Build drives the specs again.
pub(crate) fn encode_spec_base(title: &str, base_input: &str) -> String {
    let title = title.trim();
    let base_str = normalize_spec_base_input(base_input)
        .map(|(ty, sub)| {
            let t = ty.to_input_string();
            if sub.is_empty() {
                t
            } else {
                format!("{}|{}", t, sub)
            }
        })
        .unwrap_or_default();
    if title.is_empty() {
        return base_str;
    }
    serde_json::json!({ "title": title, "base": base_str }).to_string()
}

/// Persist the spec base override — the encoded string produced by
/// `encode_spec_base`, or empty to clear and fall back to the asset's
/// own Type & Build.
pub(crate) fn set_asset_spec_base(s: &mut AppStore, asset_id: Uuid, value: String) {
    let Some(a) = find_asset_mut(s, asset_id) else {
        return;
    };
    if !a.metadata.is_object() {
        a.metadata = serde_json::json!({});
    }
    let obj = a.metadata.as_object_mut().unwrap();
    let v = value.trim();
    if v.is_empty() {
        obj.remove("type_spec_base");
    } else {
        obj.insert(
            "type_spec_base".to_string(),
            serde_json::Value::String(v.to_string()),
        );
    }
    a.updated_at = Utc::now();
}

/// Platform listing-setup fields editable on the asset — the parent
/// store each marketplace listing inherits when its form seeds. Only
/// fields that cannot be derived from the asset itself are listed:
/// brand/category/condition/materials/bullets/keywords/item-type values
/// already autofill from the Type & Build specs, shared info and asset
/// condition inside each marketplace's own settings, so repeating them
/// here would just duplicate that data. Field keys match the
/// `MarketplaceListing` members.
pub(crate) const PLATFORM_SETUP_FIELDS: &[(&str, &str, &[(&str, &str)])] = &[
    ("Red", "RED — LISTING SETUP", &[("red_tier", "TIER")]),
    (
        "Amazon",
        "AMAZON — LISTING SETUP",
        &[("amz_asin", "ASIN / UPC"), ("amz_fulfillment", "FULFILLMENT")],
    ),
    (
        "Etsy",
        "ETSY — LISTING SETUP",
        &[
            ("etsy_who_made", "WHO MADE"),
            ("etsy_when_made", "WHEN MADE"),
            ("etsy_personalization", "PERSONALIZATION"),
        ],
    ),
    (
        "Gumtree",
        "GUMTREE — LISTING SETUP",
        &[("gumtree_seller", "SELLER TYPE")],
    ),
];

/// Read one platform-setup value from the asset parent store —
/// `metadata["listing_platform_setup"][platform][field]`. Only fields in
/// `PLATFORM_SETUP_FIELDS` may act as parents, so stale keys left behind
/// by removed fields can't keep overriding listing seeds invisibly.
pub(crate) fn asset_platform_setup(a: &Asset, mp_key: &str, field: &str) -> String {
    let known = PLATFORM_SETUP_FIELDS
        .iter()
        .any(|(mp, _, fs)| *mp == mp_key && fs.iter().any(|(k, _)| *k == field));
    if !known {
        return String::new();
    }
    a.metadata
        .get("listing_platform_setup")
        .and_then(|p| p.get(mp_key))
        .and_then(|f| f.get(field))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string()
}

/// All platform-setup groups for the asset grid — (platform key, section
/// label, [(field key, label, stored value)]). Every defined field is
/// listed so the full setup surface is visible even before values exist.
pub(crate) fn asset_platform_setup_rows(
    a: &Asset,
) -> Vec<(&'static str, &'static str, Vec<(&'static str, &'static str, String)>)> {
    PLATFORM_SETUP_FIELDS
        .iter()
        .map(|(mp, label, fields)| {
            (
                *mp,
                *label,
                fields
                    .iter()
                    .map(|(k, l)| (*k, *l, asset_platform_setup(a, mp, k)))
                    .collect(),
            )
        })
        .collect()
}

/// Persist one platform-setup edit on the asset parent store. Empty
/// values remove the key so unset fields stay absent.
pub(crate) fn set_asset_platform_setup(
    s: &mut AppStore,
    asset_id: Uuid,
    mp_key: &str,
    field: &str,
    value: String,
) {
    let Some(a) = find_asset_mut(s, asset_id) else {
        return;
    };
    if !a.metadata.is_object() {
        a.metadata = serde_json::json!({});
    }
    let obj = a.metadata.as_object_mut().unwrap();
    let root = obj
        .entry("listing_platform_setup".to_string())
        .or_insert_with(|| serde_json::json!({}));
    if !root.is_object() {
        *root = serde_json::json!({});
    }
    let platform = root
        .as_object_mut()
        .unwrap()
        .entry(mp_key.to_string())
        .or_insert_with(|| serde_json::json!({}));
    if !platform.is_object() {
        *platform = serde_json::json!({});
    }
    let m = platform.as_object_mut().unwrap();
    let v = value.trim().to_string();
    if v.is_empty() {
        m.remove(field);
    } else {
        m.insert(field.to_string(), serde_json::Value::String(v));
    }
    a.updated_at = Utc::now();
}

/// Read one Type & Build spec value. Shared-backed keys (brand, model,
/// size, colour, material and their aliases) resolve against
/// `metadata["listing_shared"]` so there is a single store per datum.
pub(crate) fn asset_type_spec(a: &Asset, key: &str) -> String {
    if let Some(sf) = spec_shared_field(key) {
        return a
            .metadata
            .get("listing_shared")
            .and_then(|m| m.get(sf))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
    }
    a.metadata
        .get("type_specs")
        .and_then(|t| t.get(key))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string()
}

/// (key, label, value) rows for every spec field the asset's Type & Build
/// declares — the single source for the asset grid, listing form and
/// marketplace autofill.
pub(crate) fn asset_type_specs(a: &Asset) -> Vec<(&'static str, &'static str, String)> {
    type_spec_fields(a)
        .into_iter()
        .map(|(k, l)| (k, l, asset_type_spec(a, k)))
        .collect()
}

/// Persist one spec edit. Shared-backed keys write into
/// `metadata["listing_shared"]` (the single store for that datum); all
/// other keys write into `metadata["type_specs"]`.
pub(crate) fn set_asset_type_spec(s: &mut AppStore, asset_id: Uuid, key: &str, value: String) {
    let Some(a) = find_asset_mut(s, asset_id) else {
        return;
    };
    if !a.metadata.is_object() {
        a.metadata = serde_json::json!({});
    }
    let v = value.trim().to_string();
    if let Some(sf) = spec_shared_field(key) {
        let obj = a.metadata.as_object_mut().unwrap();
        let shared = obj
            .entry("listing_shared".to_string())
            .or_insert_with(|| serde_json::json!({}));
        if let Some(m) = shared.as_object_mut() {
            if v.is_empty() {
                m.remove(sf);
            } else {
                m.insert(sf.to_string(), serde_json::Value::String(v));
            }
        }
        a.updated_at = Utc::now();
        return;
    }
    let obj = a.metadata.as_object_mut().unwrap();
    let specs = obj
        .entry("type_specs".to_string())
        .or_insert_with(|| serde_json::json!({}));
    if let Some(m) = specs.as_object_mut() {
        if v.is_empty() {
            m.remove(key);
        } else {
            m.insert(key.to_string(), serde_json::Value::String(v));
        }
    }
    a.updated_at = Utc::now();
}

/// One comment on a marketplace listing — stored inside the listing's
/// own metadata so it persists with the draft/published record.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct ListingComment {
    pub author: String,
    pub text: String,
    pub at: String,
}

/// One bid placed on a marketplace listing. Only the newest bid stays
/// `active`; earlier ones become `outbid`. `won`/`lost` are reserved for
/// auction-close resolution.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct ListingBid {
    pub bidder: String,
    #[serde(default)]
    pub bidder_id: Option<Uuid>,
    pub amount: f64,
    pub at: String,
    /// "active" | "outbid" | "won" | "lost"
    #[serde(default = "default_bid_state")]
    pub state: String,
}

fn default_bid_state() -> String {
    "active".to_string()
}

/// Listing contents bound to an asset + marketplace. Persisted inside
/// `asset.metadata["marketplace_listings"][key]` so drafts survive reloads
/// and published listings can be updated later.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct MarketplaceListing {
    pub(crate) title: String,
    pub(crate) description: String,
    pub(crate) price: String,
    pub(crate) condition: String,
    pub(crate) location: String,
    /// The asset's actual photo URLs — carried into the listing so the same
    /// photos are used on the marketplace.
    #[serde(default)]
    pub(crate) photos: Vec<String>,
    /// The asset's exact condition label (New / Excellent / …) — an
    /// additional read-only criteria next to the marketplace `condition`.
    #[serde(default)]
    pub(crate) asset_condition: String,
    /// Asset status badges formatted exactly like the asset row meta
    /// ("Lifecycle: X, Availability: Y, Condition: Z, Commercial: W").
    #[serde(default)]
    pub(crate) asset_status: String,
    /// eBay auction/bidding fields — only surfaced on the eBay card.
    #[serde(default)]
    pub(crate) auction_start: String,
    #[serde(default)]
    pub(crate) buy_it_now: String,
    #[serde(default)]
    pub(crate) bid_increment: String,
    #[serde(default)]
    pub(crate) auction_days: String,
    /// eBay "Complete your listing" fields — only surfaced on the eBay card.
    #[serde(default)]
    pub(crate) video: String,
    #[serde(default)]
    pub(crate) ebay_category: String,
    #[serde(default)]
    pub(crate) spec_material: String,
    #[serde(default)]
    pub(crate) spec_colour: String,
    /// "original" | "reproduction"
    #[serde(default)]
    pub(crate) spec_reproduction: String,
    #[serde(default)]
    pub(crate) spec_era: String,
    #[serde(default)]
    pub(crate) spec_country: String,
    #[serde(default)]
    pub(crate) spec_region: String,
    /// "buy_it_now" | "auction"
    #[serde(default)]
    pub(crate) listing_format: String,
    #[serde(default)]
    pub(crate) quantity: String,
    #[serde(default)]
    pub(crate) allow_offers: bool,
    #[serde(default)]
    pub(crate) minimum_offer: String,
    #[serde(default)]
    pub(crate) schedule_start: String,
    /// "shipping_pickup" | "shipping_only" | "pickup_only"
    #[serde(default)]
    pub(crate) delivery_option: String,
    /// "parcel_10" | "parcel_20"
    #[serde(default)]
    pub(crate) package_size: String,
    #[serde(default)]
    pub(crate) domestic_postage: String,
    #[serde(default)]
    pub(crate) delivery_info: String,
    #[serde(default)]
    pub(crate) item_postcode: String,
    #[serde(default)]
    pub(crate) handling_time: String,
    /// "no_returns" | "30_days" | "60_days"
    #[serde(default)]
    pub(crate) returns_policy: String,
    #[serde(default)]
    pub(crate) promote_percent: String,
    /// Messenger thread id for this listing's conversation — created on
    /// publish so buyer/seller messages thread with the listing embedded.
    #[serde(default)]
    pub(crate) thread_id: Option<Uuid>,
    /// Context pulled from the asset — each field is an editable
    /// per-listing override once the form is open.
    pub(crate) category: String,
    pub(crate) sku: String,
    #[serde(default)]
    pub(crate) docs: Vec<String>,
    pub(crate) photo_count: usize,
    pub(crate) doc_count: usize,
    pub(crate) tags: Vec<String>,
    /// "draft" | "published" | "bidding" | "sold" | …
    pub(crate) status: String,
    pub(crate) saved_at: String,
    /// Buyer/seller comments shown on the marketplace item view.
    #[serde(default)]
    pub(crate) comments: Vec<ListingComment>,
    /// Bids placed on this listing — the displayed status derives from
    /// these (`effective_status`), not the stored `status` string alone.
    #[serde(default)]
    pub(crate) bids: Vec<ListingBid>,
    /// Who bought the listing via buy-now, and when.
    #[serde(default)]
    pub(crate) sold_to: String,
    #[serde(default)]
    pub(crate) sold_at: String,
    /// Price the listing sold for (buy-now amount or winning bid).
    #[serde(default)]
    pub(crate) sale_price: f64,
    // ── Platform-specific posting fields ──────────────────────────────
    // Each marketplace only exposes the contents that platform needs for
    // an accurate posting. All are seeded from the asset's Type & Build
    // specs by `seed_platform_fields` and stay editable per listing.
    /// Red Marketplace placement tier — "standard" | "featured" | "urgent".
    #[serde(default)]
    pub(crate) red_tier: String,
    /// Amazon listing fields.
    #[serde(default)]
    pub(crate) amz_asin: String,
    #[serde(default)]
    pub(crate) amz_brand: String,
    #[serde(default)]
    pub(crate) amz_item_type: String,
    #[serde(default)]
    pub(crate) amz_bullets: String,
    #[serde(default)]
    pub(crate) amz_keywords: String,
    /// "new" | "used" | "refurbished" | "collectible"
    #[serde(default)]
    pub(crate) amz_condition: String,
    /// "fba" | "fbm"
    #[serde(default)]
    pub(crate) amz_fulfillment: String,
    #[serde(default)]
    pub(crate) amz_origin: String,
    /// Etsy listing fields.
    /// "physical" | "digital" | "download"
    #[serde(default)]
    pub(crate) etsy_listing_type: String,
    #[serde(default)]
    pub(crate) etsy_taxonomy: String,
    #[serde(default)]
    pub(crate) etsy_materials: String,
    /// "i_made" | "someone_else" | "collective"
    #[serde(default)]
    pub(crate) etsy_who_made: String,
    /// "2020_2026" | "made_to_order" | "2010_2019" | "2005_2009" | "before_2005" | "unknown"
    #[serde(default)]
    pub(crate) etsy_when_made: String,
    #[serde(default)]
    pub(crate) etsy_personalization: String,
    /// Kogan listing fields.
    #[serde(default)]
    pub(crate) kogan_category: String,
    #[serde(default)]
    pub(crate) kogan_brand: String,
    /// "new" | "used" | "refurbished"
    #[serde(default)]
    pub(crate) kogan_condition: String,
    /// Gumtree ad fields.
    #[serde(default)]
    pub(crate) gumtree_category: String,
    /// "new" | "excellent" | "good" | "fair" | "poor"
    #[serde(default)]
    pub(crate) gumtree_condition: String,
    /// "private" | "dealer"
    #[serde(default)]
    pub(crate) gumtree_seller: String,
    /// Facebook Marketplace fields.
    #[serde(default)]
    pub(crate) fb_category: String,
    /// "new" | "like_new" | "good" | "fair" | "poor"
    #[serde(default)]
    pub(crate) fb_condition: String,
}

/// Best-fit category for a marketplace's own taxonomy, derived from the
/// asset's Type & Build. Facebook and Gumtree use their own top-level
/// buckets; every other platform keeps the shared "Type — Subtype" label.
fn platform_category(a: &Asset, mp_key: &str, base: &str) -> String {
    // The spec base override decides the platform taxonomy too — a Custom
    // "testestate" based on Real Estate lists under Housing, not Other.
    let (eff_ty, eff_sub) = effective_spec_base(a);
    let sub = eff_sub.to_lowercase();
    let is_electronic =
        sub.contains("electronic") || sub.contains("computer") || sub.contains("phone");
    let is_furniture = sub.contains("furniture");
    let (fb, gum) = match eff_ty {
        AssetType::RealEstate => ("Housing", "Property"),
        AssetType::Vehicle => ("Vehicles", "Cars & vehicles"),
        AssetType::Equipment if is_electronic => ("Electronics", "Electronics"),
        AssetType::Equipment if is_furniture => ("Furniture", "Furniture"),
        AssetType::Equipment => ("Tools", "Tools & equipment"),
        AssetType::Furniture => ("Furniture", "Furniture"),
        AssetType::Clothing => ("Clothing & accessories", "Clothing"),
        AssetType::Jewelry => ("Jewelry & watches", "Jewelry"),
        AssetType::Collectibles => ("Collectibles", "Collectibles"),
        AssetType::Media => ("Books, movies & music", "Books & media"),
        AssetType::ToysAndGames => ("Toys & games", "Toys & games"),
        AssetType::SportingGoods => ("Sporting goods", "Sporting goods"),
        AssetType::MusicalInstruments => ("Musical instruments", "Musical instruments"),
        AssetType::Baby => ("Baby & kids", "Baby & kids"),
        AssetType::Pet => ("Pet supplies", "Pets"),
        AssetType::Electronics => ("Electronics", "Electronics"),
        AssetType::AutoParts => ("Auto parts", "Auto parts"),
        _ => ("Other", "Other"),
    };
    match mp_key {
        "FacebookMarketplace" => fb.to_string(),
        "Gumtree" => gum.to_string(),
        _ => base.to_string(),
    }
}

/// Condition value on each platform's own scale, mapped from the asset's
/// Type & Build condition status. Empty for platforms with no separate
/// condition field (Red, eBay, Etsy).
fn platform_condition(a: &Asset, mp_key: &str) -> String {
    let cs = &a.condition_status;
    match mp_key {
        // Facebook Marketplace: New / Like New / Good / Fair / Poor.
        "FacebookMarketplace" => match cs {
            ConditionStatus::New => "new",
            ConditionStatus::Excellent => "like_new",
            ConditionStatus::Good => "good",
            ConditionStatus::Fair => "fair",
            _ => "poor",
        },
        // Gumtree: New / Excellent / Good / Fair / Poor.
        "Gumtree" => match cs {
            ConditionStatus::New => "new",
            ConditionStatus::Excellent => "excellent",
            ConditionStatus::Good => "good",
            ConditionStatus::Fair => "fair",
            _ => "poor",
        },
        // Amazon & Kogan: New / Used / Refurbished.
        "Amazon" | "Kogan" => {
            if matches!(cs, ConditionStatus::New) {
                "new"
            } else {
                "used"
            }
        }
        _ => "",
    }
    .to_string()
}

/// Manufacturer-ish value for platform brand fields — the shared Sales
/// profile brand wins, then the asset's own Type & Build make/brand spec.
fn platform_brand(a: &Asset, shared: &SharedListingInfo) -> String {
    if !shared.brand.trim().is_empty() {
        return shared.brand.trim().to_string();
    }
    for key in ["brand", "make"] {
        let v = asset_type_spec(a, key);
        if !v.trim().is_empty() {
            return v;
        }
    }
    String::new()
}

/// Amazon-style bullet points seeded from the Type & Build spec sheet —
/// one "Label: value" line per populated spec, editable afterwards.
/// Shared-backed keys are skipped (already covered by shared fields).
fn platform_bullets(a: &Asset) -> String {
    type_spec_fields(a)
        .iter()
        .filter(|(k, _)| spec_shared_field(k).is_none())
        .filter_map(|(k, l)| {
            let v = asset_type_spec(a, k);
            let v = v.trim();
            (!v.is_empty()).then(|| format!("{}: {}", l, v))
        })
        .collect::<Vec<_>>()
        .join("\n")
}

impl MarketplaceListing {
    /// Auto-fill every feasible field from the asset's contents and the
    /// shared Sales profile (single data point sent to every store).
    /// `mp_key` selects which marketplace's posting fields get seeded so
    /// each store receives only the contents it needs.
    pub(crate) fn from_asset(
        a: &Asset,
        sales: &SalesProfile,
        shared: &SharedListingInfo,
        mp_key: &str,
    ) -> Self {
        // Shared sales price wins; otherwise fall back to asset values.
        let price = if !sales.price.trim().is_empty() {
            sales.price.trim().to_string()
        } else if a.current_value > 0.0 {
            format!("{:.2}", a.current_value)
        } else if a.purchase_value > 0.0 {
            format!("{:.2}", a.purchase_value)
        } else {
            String::new()
        };
        let category = match a.asset_subtype.as_deref().map(str::trim) {
            Some(st) if !st.is_empty() => {
                format!("{} — {}", a.asset_type.to_input_string(), st)
            }
            _ => a.asset_type.to_input_string(),
        };
        let sku = a
            .reference_code
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| {
                let c = a.code.trim();
                (!c.is_empty()).then(|| c.to_string())
            })
            .unwrap_or_default();
        let photos: Vec<String> = asset_listing_photo_urls(a).into_iter().take(12).collect();
        let asset_condition = a.condition_status.as_str().to_string();
        // Same status line the asset row shows: "Label: value, …"
        let asset_status = a
            .status_badges()
            .iter()
            .map(|(label, value)| format!("{}: {}", label, value))
            .collect::<Vec<_>>()
            .join(", ");
        // When the asset has no description, compose one in the exact same
        // label format the asset detail uses so listings stay interpretable.
        let description = {
            // Cross-marketplace mean info lines from the shared block —
            // every listing description carries the same descriptor set so
            // the information only needs entering once.
            let mut shared_lines: Vec<String> = Vec::new();
            if !shared.brand.trim().is_empty() {
                shared_lines.push(format!("Brand: {}", shared.brand.trim()));
            }
            if !shared.model.trim().is_empty() {
                shared_lines.push(format!("Model: {}", shared.model.trim()));
            }
            if !shared.size.trim().is_empty() {
                shared_lines.push(format!("Size: {}", shared.size.trim()));
            }
            if !shared.colour.trim().is_empty() {
                shared_lines.push(format!("Colour: {}", shared.colour.trim()));
            }
            if !shared.material.trim().is_empty() {
                shared_lines.push(format!("Material: {}", shared.material.trim()));
            }
            if !shared.suburb.trim().is_empty() {
                shared_lines.push(format!("Suburb: {}", shared.suburb.trim()));
            }
            if !shared.delivery.is_empty() {
                shared_lines.push(format!("Delivery: {}", shared.delivery.join(", ")));
            }
            if !shared.payment.trim().is_empty() {
                shared_lines.push(format!("Payment: {}", shared.payment.trim()));
            }
            if !shared.warranty.trim().is_empty() {
                shared_lines.push(format!("Warranty: {}", shared.warranty.trim()));
            }
            if !shared.notes.trim().is_empty() {
                shared_lines.push(shared.notes.trim().to_string());
            }
            let d = a.description.clone().unwrap_or_default();
            let base = if d.trim().is_empty() {
                let mut lines = vec![format!("Type: {}", category)];
                if let Some(loc) = a.location.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                    lines.push(format!("Address: {}", loc));
                }
                if a.current_value > 0.0 || a.purchase_value > 0.0 {
                    let v = if a.current_value > 0.0 { a.current_value } else { a.purchase_value };
                    lines.push(format!("Value: ${:.2}", v));
                }
                lines.push(format!("Condition: {}", asset_condition));
                if !asset_status.is_empty() {
                    lines.push(format!("Status: {}", asset_status));
                }
                lines.join("\n")
            } else {
                d
            };
            // Type & Build-governed spec lines (beds/baths for property,
            // serial/hours for machinery…) — listings carry the same
            // details the asset declares. Shared-backed keys are skipped:
            // the shared lines above already carry that single store.
            let mut extra = shared_lines;
            extra.extend(type_spec_fields(a).into_iter().filter(|(k, _)| {
                spec_shared_field(k).is_none()
            }).filter_map(|(k, l)| {
                let v = asset_type_spec(a, k);
                let v = v.trim();
                (!v.is_empty()).then(|| format!("{}: {}", l, v))
            }));
            if extra.is_empty() {
                base
            } else {
                format!("{}\n\n{}", base, extra.join("\n"))
            }
        };
        let condition = if !sales.condition.trim().is_empty() {
            sales.condition.trim().to_string()
        } else {
            marketplace_condition(&a.condition_status).to_string()
        };
        let tags = if !sales.tags.is_empty() {
            sales.tags.clone()
        } else {
            a.tags.clone()
        };
        let mut l = Self {
            title: a.name.clone(),
            description,
            price: price.clone(),
            condition,
            location: a.location.clone().unwrap_or_default(),
            photos,
            asset_condition,
            asset_status,
            // eBay bidding defaults: start at the shared/asset price, 7 days.
            auction_start: price.clone(),
            buy_it_now: String::new(),
            bid_increment: String::new(),
            auction_days: "7".to_string(),
            // eBay "Complete your listing" defaults — seeded from the shared
            // cross-marketplace block so info is only typed once.
            video: String::new(),
            ebay_category: category.clone(),
            spec_material: shared.material.clone(),
            spec_colour: shared.colour.clone(),
            spec_reproduction: "original".to_string(),
            spec_era: String::new(),
            spec_country: String::new(),
            spec_region: String::new(),
            listing_format: "buy_it_now".to_string(),
            quantity: if shared.quantity.is_empty() { "1".to_string() } else { shared.quantity.clone() },
            allow_offers: shared.price_type == "offers" || shared.price_type == "negotiable",
            minimum_offer: String::new(),
            schedule_start: String::new(),
            delivery_option: {
                let ship = shared.delivery.iter().any(|d| d == "shipping");
                let pick = shared
                    .delivery
                    .iter()
                    .any(|d| d == "pickup" || d == "dropoff");
                match (ship, pick) {
                    (true, true) => "shipping_pickup",
                    (true, false) => "shipping_only",
                    (false, true) => "pickup_only",
                    (false, false) => "shipping_pickup",
                }
            }
            .to_string(),
            package_size: "parcel_10".to_string(),
            domestic_postage: String::new(),
            delivery_info: String::new(),
            item_postcode: shared.suburb.clone(),
            handling_time: "2 business days".to_string(),
            returns_policy: "no_returns".to_string(),
            promote_percent: String::new(),
            category,
            sku,
            // Docs/photos come from the asset-level tap-and-hold selection —
            // listings pick up whatever is flagged on the asset.
            docs: asset_listing_doc_names(a),
            photo_count: a.images.len(),
            doc_count: a.documents.iter().filter(|d| d.listing_enabled).count(),
            tags,
            status: "draft".to_string(),
            saved_at: String::new(),
            thread_id: None,
            comments: Vec::new(),
            bids: Vec::new(),
            sold_to: String::new(),
            sold_at: String::new(),
            sale_price: 0.0,
            ..Default::default()
        };
        // Platform-specific posting fields — each store only receives the
        // contents that platform needs for an accurate listing.
        l.seed_platform_fields(a, mp_key, shared);
        l
    }

    /// Fill the platform-specific posting fields for `mp_key`, derived
    /// from the asset's Type & Build specs so every store's listing is
    /// accurate to what that platform asks for. Fields stay editable per
    /// listing after seeding.
    fn seed_platform_fields(
        &mut self,
        a: &Asset,
        mp_key: &str,
        shared: &SharedListingInfo,
    ) {
        self.platform_fields_inner(a, mp_key, shared, false);
    }

    /// Backfill platform fields on a listing saved before they existed —
    /// only empty fields are filled so deliberate edits are preserved.
    pub(crate) fn fill_platform_gaps(
        &mut self,
        a: &Asset,
        mp_key: &str,
        shared: &SharedListingInfo,
    ) {
        self.platform_fields_inner(a, mp_key, shared, true);
    }

    fn platform_fields_inner(
        &mut self,
        a: &Asset,
        mp_key: &str,
        shared: &SharedListingInfo,
        only_empty: bool,
    ) {
        macro_rules! set {
            ($field:ident, $val:expr) => {
                // The asset's platform-setup parent store wins over the
                // computed default — values filled once on the asset are
                // what every marketplace listing inherits.
                let parent = asset_platform_setup(a, mp_key, stringify!($field));
                let seeded = if parent.is_empty() { $val } else { parent };
                if !only_empty || self.$field.is_empty() {
                    self.$field = seeded;
                }
            };
        }
        let brand = platform_brand(a, shared);
        let base = self.category.clone();
        match mp_key {
            "Red" => {
                set!(red_tier, "standard".to_string());
            }
            "Amazon" => {
                set!(amz_asin, String::new());
                set!(amz_brand, brand);
                set!(amz_item_type, base);
                set!(amz_bullets, platform_bullets(a));
                set!(amz_keywords, self.tags.join(", "));
                set!(amz_condition, platform_condition(a, mp_key));
                set!(amz_fulfillment, "fbm".to_string());
                set!(amz_origin, asset_type_spec(a, "origin"));
            }
            "Etsy" => {
                let (eff_ty, _) = effective_spec_base(a);
                set!(etsy_listing_type, match eff_ty {
                    AssetType::Digital | AssetType::IntellectualProperty => "digital",
                    _ => "physical",
                }
                .to_string());
                set!(etsy_taxonomy, base);
                set!(etsy_materials, if !shared.material.trim().is_empty() {
                    shared.material.trim().to_string()
                } else {
                    asset_type_spec(a, "material")
                });
                set!(etsy_who_made, "i_made".to_string());
                set!(etsy_when_made, "2020_2026".to_string());
                set!(etsy_personalization, String::new());
            }
            "Kogan" => {
                set!(kogan_category, base);
                set!(kogan_brand, brand);
                set!(kogan_condition, platform_condition(a, mp_key));
            }
            "Gumtree" => {
                set!(gumtree_category, platform_category(a, mp_key, &self.category.clone()));
                set!(gumtree_condition, platform_condition(a, mp_key));
                set!(gumtree_seller, "private".to_string());
            }
            "FacebookMarketplace" => {
                set!(fb_category, platform_category(a, mp_key, &self.category.clone()));
                set!(fb_condition, platform_condition(a, mp_key));
            }
            _ => {}
        }
    }

    /// Price actually sent to the store: per-listing override if set,
    /// otherwise the shared sales price.
    fn effective_price<'a>(&'a self, sales: &'a SalesProfile) -> &'a str {
        if !self.price.trim().is_empty() {
            self.price.trim()
        } else {
            sales.price.trim()
        }
    }

    /// The status actually shown/enforced: drafts and sales are explicit,
    /// but "bidding" is derived — any active bid flips a live listing into
    /// bidding automatically (eBay auctions and Red Marketplace alike).
    pub(crate) fn effective_status(&self) -> &str {
        match self.status.as_str() {
            "draft" => "draft",
            "sold" => "sold",
            _ => {
                if self.bids.iter().any(|b| b.state == "active") {
                    "bidding"
                } else {
                    "published"
                }
            }
        }
    }

    /// Highest-value bid still in play, if any.
    pub(crate) fn high_bid(&self) -> Option<&ListingBid> {
        self.bids
            .iter()
            .filter(|b| b.state == "active")
            .max_by(|a, b| a.amount.partial_cmp(&b.amount).unwrap_or(std::cmp::Ordering::Equal))
    }

    /// Minimum amount a new bid must beat: the current high bid, or 0
    /// when no bids exist yet.
    pub(crate) fn min_next_bid(&self) -> f64 {
        self.high_bid().map(|b| b.amount).unwrap_or(0.0)
    }

    /// Record a bid: every previous active bid becomes `outbid`.
    /// Returns false when the amount doesn't beat the current high bid.
    pub(crate) fn place_bid(
        &mut self,
        bidder: String,
        bidder_id: Option<Uuid>,
        amount: f64,
    ) -> bool {
        if amount <= self.min_next_bid() || amount <= 0.0 {
            return false;
        }
        for b in self.bids.iter_mut() {
            if b.state == "active" {
                b.state = "outbid".to_string();
            }
        }
        self.bids.push(ListingBid {
            bidder,
            bidder_id,
            amount,
            at: chrono::Utc::now().to_rfc3339(),
            state: "active".to_string(),
        });
        true
    }

    /// Buy the listing outright — marks it sold and records the buyer.
    pub(crate) fn buy_now(&mut self, buyer: String, buyer_id: Option<Uuid>, price: f64) {
        self.status = "sold".to_string();
        self.sold_to = buyer;
        self.sold_at = chrono::Utc::now().to_rfc3339();
        self.sale_price = price;
        let _ = buyer_id;
    }
}

fn find_asset_metadata(s: &AppStore, asset_id: Uuid) -> Option<serde_json::Value> {
    for p in &s.portfolios {
        if let Some(a) = p.assets.iter().find(|a| a.id == asset_id) {
            return Some(a.metadata.clone());
        }
        for g in &p.asset_groups {
            if let Some(a) = g.assets.iter().find(|a| a.id == asset_id) {
                return Some(a.metadata.clone());
            }
        }
    }
    None
}

pub(crate) fn find_asset_mut(s: &mut AppStore, asset_id: Uuid) -> Option<&mut Asset> {
    for p in s.portfolios.iter_mut() {
        if let Some(a) = p.assets.iter_mut().find(|a| a.id == asset_id) {
            return Some(a);
        }
        for g in p.asset_groups.iter_mut() {
            if let Some(a) = g.assets.iter_mut().find(|a| a.id == asset_id) {
                return Some(a);
            }
        }
    }
    None
}

pub(crate) fn load_marketplace_listing(
    s: &AppStore,
    asset_id: Uuid,
    mp_key: &str,
) -> Option<MarketplaceListing> {
    let meta = find_asset_metadata(s, asset_id)?;
    // The internal Red Marketplace stores its listing at the shared
    // `metadata["red_listing"]` slot — the same location asset groups and
    // portfolios use, so the Marketplace tab reads one shape everywhere.
    let v = if mp_key == "Red" {
        meta.get("red_listing")?.clone()
    } else {
        meta.get("marketplace_listings")?.get(mp_key)?.clone()
    };
    serde_json::from_value(v).ok()
}

fn save_marketplace_listing(
    s: &mut AppStore,
    asset_id: Uuid,
    mp_key: &str,
    listing: &MarketplaceListing,
) {
    let Some(a) = find_asset_mut(s, asset_id) else {
        return;
    };
    if !a.metadata.is_object() {
        a.metadata = serde_json::json!({});
    }
    if mp_key == "Red" {
        if let Ok(v) = serde_json::to_value(listing) {
            a.metadata
                .as_object_mut()
                .unwrap()
                .insert("red_listing".to_string(), v);
        }
        return;
    }
    let root = a.metadata.as_object_mut().unwrap();
    let listings = root
        .entry("marketplace_listings".to_string())
        .or_insert_with(|| serde_json::json!({}));
    if !listings.is_object() {
        *listings = serde_json::json!({});
    }
    if let Ok(v) = serde_json::to_value(listing) {
        listings
            .as_object_mut()
            .unwrap()
            .insert(mp_key.to_string(), v);
    }
}

/// Persist the portfolio containing an asset so metadata edits
/// (marketplace listings, sales profiles, …) reach the server store.
/// `app_store.update` only mutates in-memory state — without this the
/// listing would vanish on the next reload.
/// Update one editable field on the asset's master (Red) marketplace
/// listing — used by the inline cells in the asset info grid. Creates a
/// draft from the asset when no Red listing exists yet, and refreshes the
/// tap-and-hold docs/photos selection like the full form's save does.
pub(crate) fn update_master_listing_field(
    s: &mut AppStore,
    asset_id: Uuid,
    field: &str,
    value: String,
) {
    let mut l = load_marketplace_listing(s, asset_id, "Red").unwrap_or_else(|| {
        find_asset_in_store(s, asset_id)
            .map(|a| {
                let sales = load_sales_profile(s, asset_id);
                let shared = load_shared_info(s, asset_id);
                MarketplaceListing::from_asset(&a, &sales, &shared, "Red")
            })
            .unwrap_or_default()
    });
    match field {
        "title" => l.title = value,
        "price" => l.price = value,
        "condition" => l.condition = value,
        "location" => l.location = value,
        "description" => l.description = value,
        _ => return,
    }
    if let Some(a) = find_asset_in_store(s, asset_id) {
        l.docs = asset_listing_doc_names(&a);
        l.doc_count = l.docs.len();
        l.photos = asset_listing_photo_urls(&a).into_iter().take(12).collect();
        l.photo_count = a.images.len();
    }
    l.saved_at = Utc::now().to_rfc3339();
    save_marketplace_listing(s, asset_id, "Red", &l);
}

fn persist_asset_portfolio(app_store: RwSignal<AppStore>, asset_id: Uuid) {
    if let Some(pid) = app_store.get().portfolios.iter().find_map(|p| {
        (p.assets.iter().any(|a| a.id == asset_id)
            || p.asset_groups
                .iter()
                .any(|g| g.assets.iter().any(|a| a.id == asset_id)))
        .then_some(p.id)
    }) {
        schedule_portfolio_save(app_store, pid);
    }
}

/// One bid flattened across every marketplace listing for an asset —
/// powers the consolidated Bids panel in the Marketplace section.
#[derive(Clone, PartialEq)]
pub(crate) struct AggregatedBid {
    mp_key: &'static str,
    mp_label: &'static str,
    bidder: String,
    amount: f64,
    at: String,
    state: String,
}

/// Collate bids from every marketplace listing (Red, eBay, Gumtree,
/// Facebook…) into a single newest-first list.
pub(crate) fn aggregate_asset_bids(s: &AppStore, asset_id: Uuid) -> Vec<AggregatedBid> {
    let mut out = Vec::new();
    for def in MARKETPLACES {
        if let Some(l) = load_marketplace_listing(s, asset_id, def.key) {
            for b in &l.bids {
                out.push(AggregatedBid {
                    mp_key: def.key,
                    mp_label: def.label,
                    bidder: b.bidder.clone(),
                    amount: b.amount,
                    at: b.at.clone(),
                    state: b.state.clone(),
                });
            }
        }
    }
    out.sort_by(|a, b| b.at.cmp(&a.at));
    out
}

/// Highest active bid across every marketplace listing for an asset plus
/// the platforms those bids sit on — powers the asset grid's BID PRICE cell.
pub(crate) fn asset_bid_summary(s: &AppStore, asset_id: Uuid) -> Option<(f64, Vec<&'static str>)> {
    let mut high = 0.0_f64;
    let mut platforms: Vec<&'static str> = Vec::new();
    for def in MARKETPLACES {
        if let Some(l) = load_marketplace_listing(s, asset_id, def.key) {
            let mut mp_active = false;
            for b in &l.bids {
                if b.state == "active" {
                    mp_active = true;
                    if b.amount > high {
                        high = b.amount;
                    }
                }
            }
            if mp_active && !platforms.contains(&def.label) {
                platforms.push(def.label);
            }
        }
    }
    if high > 0.0 { Some((high, platforms)) } else { None }
}

/// Consolidated bidding controls — every bid across all of the asset's
/// marketplace listings in one live view, plus a record form that writes
/// to the chosen platform. Reactive on the store, so bids placed on any
/// card update this panel (and vice versa) instantly.
#[component]
fn AssetBidsPanel(asset_id: Uuid, can_link: bool) -> impl IntoView {
    let app_store = use_app_store();
    let all_bids = Memo::new(move |_| app_store.with(|s| aggregate_asset_bids(s, asset_id)));
    let (bid_mp, set_bid_mp) = signal("Red".to_string());
    let (bid_bidder, set_bid_bidder) = signal(String::new());
    let (bid_amount, set_bid_amount) = signal(String::new());
    let (bid_msg, set_bid_msg) = signal(Option::<String>::None);

    let summary = move || {
        let bids = all_bids.get();
        let active = bids.iter().filter(|b| b.state == "active").count();
        let high = bids.iter().map(|b| b.amount).fold(0.0_f64, f64::max);
        let platforms = bids.iter().map(|b| b.mp_key).collect::<HashSet<_>>().len();
        if bids.is_empty() {
            "No bids yet".to_string()
        } else {
            format!(
                "{} bid{} · {} active · high ${:.2} · {} platform{}",
                bids.len(),
                if bids.len() == 1 { "" } else { "s" },
                active,
                high,
                platforms,
                if platforms == 1 { "" } else { "s" }
            )
        }
    };

    let record_bid = move |_| {
        let mp = bid_mp.get();
        let bidder = bid_bidder.get().trim().to_string();
        if bidder.is_empty() {
            set_bid_msg.set(Some("Bidder name required".to_string()));
            return;
        }
        let amount: f64 = bid_amount.get().trim().parse().unwrap_or(0.0);
        if amount <= 0.0 {
            set_bid_msg.set(Some("Enter a bid amount".to_string()));
            return;
        }
        let mut placed = false;
        app_store.update(|s| {
            let mut l = load_marketplace_listing(s, asset_id, &mp)
                .or_else(|| {
                    find_asset_in_store(s, asset_id).map(|a| {
                        let sales = load_sales_profile(s, asset_id);
                        let shared = load_shared_info(s, asset_id);
                        MarketplaceListing::from_asset(&a, &sales, &shared, &mp)
                    })
                })
                .unwrap_or_default();
            if l.place_bid(bidder.clone(), None, amount) {
                l.saved_at = Utc::now().to_rfc3339();
                save_marketplace_listing(s, asset_id, &mp, &l);
                placed = true;
            }
        });
        persist_asset_portfolio(app_store, asset_id);
        if placed {
            set_bid_bidder.set(String::new());
            set_bid_amount.set(String::new());
            set_bid_msg.set(Some(format!("Bid recorded on {}", marketplace_display_label(&mp))));
        } else {
            set_bid_msg.set(Some("Bid rejected — must beat the current high bid".to_string()));
        }
    };

    view! {
        <div class="mp-bids-panel">
            <div class="mp-bids-head">
                <span class="mp-bids-title">"⇅ BIDS — ALL PLATFORMS"</span>
                <span class="mp-bids-summary">{move || summary()}</span>
            </div>
            {move || {
                let bids = all_bids.get();
                if bids.is_empty() {
                    view! { <p class="mp-hint">"No bids yet across any marketplace — record one below or from a marketplace card."</p> }.into_any()
                } else {
                    view! {
                        <div class="mp-bid-list mp-bid-list-all">
                            {bids.iter().take(8).map(|b| view! {
                                <div class="mp-bid-row" class:mp-bid-active={b.state == "active"}>
                                    <span class="mp-bid-amount">{format!("${:.2}", b.amount)}</span>
                                    <span class="mp-bid-who">{b.bidder.clone()}</span>
                                    <span class="mp-bid-mp" title={b.mp_key}>{b.mp_label}</span>
                                    <span class="mp-bid-state">{b.state.clone()}</span>
                                </div>
                            }).collect::<Vec<_>>()}
                        </div>
                    }.into_any()
                }
            }}
            {move || if !can_link { ().into_any() } else {
                view! {
                    <div class="mp-bid-form mp-bid-form-all">
                        <select class="login-input mp-bid-select" aria-label="Marketplace"
                            prop:value=move || bid_mp.get()
                            on:change=move |ev| set_bid_mp.set(event_target_value(&ev))>
                            {MARKETPLACES.iter().map(|d| view! {
                                <option value={d.key}>{d.label}</option>
                            }).collect::<Vec<_>>()}
                        </select>
                        <input class="login-input" type="text" placeholder="Bidder name" aria-label="Bidder name"
                            prop:value=move || bid_bidder.get()
                            on:input=move |ev| set_bid_bidder.set(event_target_value(&ev)) />
                        <input class="login-input" type="text" placeholder="Amount" aria-label="Bid amount"
                            prop:value=move || bid_amount.get()
                            on:input=move |ev| set_bid_amount.set(event_target_value(&ev)) />
                        <button type="button" class="pf-small-btn" on:click=record_bid>"Record bid"</button>
                    </div>
                    {move || bid_msg.get().map(|m| view! { <p class="mp-hint">{m}</p> }.into_any()).unwrap_or_else(|| ().into_any())}
                }.into_any()
            }}
        </div>
    }
}

#[component]
fn MarketplaceCard(
    mp_key: &'static str,
    mp_label: &'static str,
    asset_id: Uuid,
    asset_name: String,
    portfolio_id: Option<Uuid>,
    can_link: bool,
    show_ops: bool,
    show_setup: bool,
) -> impl IntoView {
    let app_store = use_app_store();
    let messenger_store = use_messenger_store();
    let (asset_name_sig, _) = signal(asset_name);
    let def = marketplace_def(mp_key);
    let mp_icon = def.map(|d| d.icon).unwrap_or("🏪");
    let mp_hint = def.map(|d| d.hint).unwrap_or("");
    let mp_auth: &'static [&'static str] = def.map(|d| d.auth).unwrap_or(&["manual", "browser"]);

    // Connection state: (method key, account label) once connected.
    // The internal Red Marketplace needs no connect flow — it starts
    // "connected" so the listing tools are always available.
    let (conn, set_conn) = signal(if mp_key == "Red" {
        Some(("internal", "Red Marketplace".to_string()))
    } else {
        None
    });
    let (manual_open, set_manual_open) = signal(false);
    let (manual_user, set_manual_user) = signal(String::new());
    let (manual_pass, set_manual_pass) = signal(String::new());
    let (auth_err, set_auth_err) = signal(Option::<String>::None);
    // Single-button connect cascade: method currently being tried, whether
    // the manual method picker is open, and a generation counter that
    // cancels an in-flight cascade when the user picks manually.
    let (connecting, set_connecting) = signal(Option::<&'static str>::None);
    let (picker_open, set_picker_open) = signal(false);
    let (cascade_gen, set_cascade_gen) = signal(0u32);

    // Listing setup state — single struct mirroring the persisted draft.
    let (listing_open, set_listing_open) = signal(false);
    let (form, set_form) = signal(MarketplaceListing::default());
    // Cross-marketplace shared block — one fill covers eBay/Gumtree/Facebook.
    let (shared, set_shared) = signal(SharedListingInfo::default());
    let (published, set_published) = signal(false);
    let (form_err, set_form_err) = signal(Option::<String>::None);

    // Inline editing: which asset-format row is being edited + its buffer.
    // Fields: "title" | "price" | "condition" | "location" | "description".
    let (edit_field, set_edit_field) = signal(Option::<&'static str>::None);
    let (edit_buf, set_edit_buf) = signal(String::new());

    // Commit the edit buffer into the form field and close the editor.
    let commit_edit = move || {
        if let Some(field) = edit_field.get_untracked() {
            let buf = edit_buf.get_untracked();
            set_form.update(|fm| match field {
                "title" => fm.title = buf.clone(),
                "price" => fm.price = buf.clone(),
                "condition" => fm.condition = buf.clone(),
                "location" => fm.location = buf.clone(),
                "description" => fm.description = buf.clone(),
                "tags" => fm.tags = csv_to_list(&buf),
                "photos" => fm.photos = csv_to_list(&buf),
                "docs" => fm.docs = csv_to_list(&buf),
                "category" => fm.category = buf.clone(),
                "sku" => fm.sku = buf.clone(),
                "asset_condition" => fm.asset_condition = buf.clone(),
                "asset_status" => fm.asset_status = buf.clone(),
                "auction_start" => fm.auction_start = buf.clone(),
                "buy_it_now" => fm.buy_it_now = buf.clone(),
                "bid_increment" => fm.bid_increment = buf.clone(),
                "auction_days" => fm.auction_days = buf.clone(),
                "video" => fm.video = buf.clone(),
                "ebay_category" => fm.ebay_category = buf.clone(),
                "spec_material" => fm.spec_material = buf.clone(),
                "spec_colour" => fm.spec_colour = buf.clone(),
                "spec_reproduction" => fm.spec_reproduction = buf.clone(),
                "spec_era" => fm.spec_era = buf.clone(),
                "spec_country" => fm.spec_country = buf.clone(),
                "spec_region" => fm.spec_region = buf.clone(),
                "listing_format" => fm.listing_format = buf.clone(),
                "quantity" => fm.quantity = buf.clone(),
                "minimum_offer" => fm.minimum_offer = buf.clone(),
                "schedule_start" => fm.schedule_start = buf.clone(),
                "delivery_option" => fm.delivery_option = buf.clone(),
                "package_size" => fm.package_size = buf.clone(),
                "domestic_postage" => fm.domestic_postage = buf.clone(),
                "delivery_info" => fm.delivery_info = buf.clone(),
                "item_postcode" => fm.item_postcode = buf.clone(),
                "handling_time" => fm.handling_time = buf.clone(),
                "returns_policy" => fm.returns_policy = buf.clone(),
                "promote_percent" => fm.promote_percent = buf.clone(),
                // Platform-specific posting fields.
                "red_tier" => fm.red_tier = buf.clone(),
                "amz_asin" => fm.amz_asin = buf.clone(),
                "amz_brand" => fm.amz_brand = buf.clone(),
                "amz_item_type" => fm.amz_item_type = buf.clone(),
                "amz_bullets" => fm.amz_bullets = buf.clone(),
                "amz_keywords" => fm.amz_keywords = buf.clone(),
                "amz_condition" => fm.amz_condition = buf.clone(),
                "amz_fulfillment" => fm.amz_fulfillment = buf.clone(),
                "amz_origin" => fm.amz_origin = buf.clone(),
                "etsy_listing_type" => fm.etsy_listing_type = buf.clone(),
                "etsy_taxonomy" => fm.etsy_taxonomy = buf.clone(),
                "etsy_materials" => fm.etsy_materials = buf.clone(),
                "etsy_who_made" => fm.etsy_who_made = buf.clone(),
                "etsy_when_made" => fm.etsy_when_made = buf.clone(),
                "etsy_personalization" => fm.etsy_personalization = buf.clone(),
                "kogan_category" => fm.kogan_category = buf.clone(),
                "kogan_brand" => fm.kogan_brand = buf.clone(),
                "kogan_condition" => fm.kogan_condition = buf.clone(),
                "gumtree_category" => fm.gumtree_category = buf.clone(),
                "gumtree_condition" => fm.gumtree_condition = buf.clone(),
                "gumtree_seller" => fm.gumtree_seller = buf.clone(),
                "fb_category" => fm.fb_category = buf.clone(),
                "fb_condition" => fm.fb_condition = buf.clone(),
                _ => {}
            });
        }
        if let Some(field) = edit_field.get_untracked() {
            let buf = edit_buf.get_untracked();
            if field.starts_with("sh_") {
                set_shared.update(|sh| match field {
                    "sh_brand" => sh.brand = buf.clone(),
                    "sh_model" => sh.model = buf.clone(),
                    "sh_size" => sh.size = buf.clone(),
                    "sh_colour" => sh.colour = buf.clone(),
                    "sh_material" => sh.material = buf.clone(),
                    "sh_price_type" => sh.price_type = buf.clone(),
                    "sh_delivery" => sh.delivery = csv_to_list(&buf),
                    "sh_payment" => sh.payment = buf.clone(),
                    "sh_contact" => sh.contact = buf.clone(),
                    "sh_suburb" => sh.suburb = buf.clone(),
                    "sh_warranty" => sh.warranty = buf.clone(),
                    "sh_ad_type" => sh.ad_type = buf.clone(),
                    "sh_quantity" => sh.quantity = buf.clone(),
                    "sh_notes" => sh.notes = buf.clone(),
                    _ => {}
                });
            }
        }
        // Type & Build spec fields persist on the asset itself, not the
        // listing — every marketplace picks them up via autofill.
        if let Some(field) = edit_field.get_untracked() {
            let buf = edit_buf.get_untracked();
            let is_spec = app_store.with(|s| {
                find_asset_in_store(s, asset_id)
                    .map(|a| type_spec_fields(&a).iter().any(|(k, _)| *k == field))
                    .unwrap_or(false)
            });
            if is_spec {
                app_store.update(|s| set_asset_type_spec(s, asset_id, field, buf));
                persist_asset_portfolio(app_store, asset_id);
            }
        }
        set_edit_field.set(None);
    };
    let cancel_edit = move || set_edit_field.set(None);
    let start_edit = move |field: &'static str| {
        if edit_field.get_untracked() == Some(field) {
            return;
        }
        // Switching rows commits whatever was being edited first.
        commit_edit();
        let current = match field {
            "title" => form.get_untracked().title,
            "price" => form.get_untracked().price,
            "condition" => form.get_untracked().condition,
            "location" => form.get_untracked().location,
            "description" => form.get_untracked().description,
            "tags" => form.get_untracked().tags.join(", "),
            "photos" => form.get_untracked().photos.join(", "),
            "docs" => form.get_untracked().docs.join(", "),
            "category" => form.get_untracked().category,
            "sku" => form.get_untracked().sku,
            "asset_condition" => form.get_untracked().asset_condition,
            "asset_status" => form.get_untracked().asset_status,
            "auction_start" => form.get_untracked().auction_start,
            "buy_it_now" => form.get_untracked().buy_it_now,
            "bid_increment" => form.get_untracked().bid_increment,
            "auction_days" => form.get_untracked().auction_days,
            "video" => form.get_untracked().video,
            "ebay_category" => form.get_untracked().ebay_category,
            "spec_material" => form.get_untracked().spec_material,
            "spec_colour" => form.get_untracked().spec_colour,
            "spec_reproduction" => form.get_untracked().spec_reproduction,
            "spec_era" => form.get_untracked().spec_era,
            "spec_country" => form.get_untracked().spec_country,
            "spec_region" => form.get_untracked().spec_region,
            "listing_format" => form.get_untracked().listing_format,
            "quantity" => form.get_untracked().quantity,
            "minimum_offer" => form.get_untracked().minimum_offer,
            "schedule_start" => form.get_untracked().schedule_start,
            "delivery_option" => form.get_untracked().delivery_option,
            "package_size" => form.get_untracked().package_size,
            "domestic_postage" => form.get_untracked().domestic_postage,
            "delivery_info" => form.get_untracked().delivery_info,
            "item_postcode" => form.get_untracked().item_postcode,
            "handling_time" => form.get_untracked().handling_time,
            "returns_policy" => form.get_untracked().returns_policy,
            "promote_percent" => form.get_untracked().promote_percent,
            // Platform-specific posting fields.
            "red_tier" => form.get_untracked().red_tier,
            "amz_asin" => form.get_untracked().amz_asin,
            "amz_brand" => form.get_untracked().amz_brand,
            "amz_item_type" => form.get_untracked().amz_item_type,
            "amz_bullets" => form.get_untracked().amz_bullets,
            "amz_keywords" => form.get_untracked().amz_keywords,
            "amz_condition" => form.get_untracked().amz_condition,
            "amz_fulfillment" => form.get_untracked().amz_fulfillment,
            "amz_origin" => form.get_untracked().amz_origin,
            "etsy_listing_type" => form.get_untracked().etsy_listing_type,
            "etsy_taxonomy" => form.get_untracked().etsy_taxonomy,
            "etsy_materials" => form.get_untracked().etsy_materials,
            "etsy_who_made" => form.get_untracked().etsy_who_made,
            "etsy_when_made" => form.get_untracked().etsy_when_made,
            "etsy_personalization" => form.get_untracked().etsy_personalization,
            "kogan_category" => form.get_untracked().kogan_category,
            "kogan_brand" => form.get_untracked().kogan_brand,
            "kogan_condition" => form.get_untracked().kogan_condition,
            "gumtree_category" => form.get_untracked().gumtree_category,
            "gumtree_condition" => form.get_untracked().gumtree_condition,
            "gumtree_seller" => form.get_untracked().gumtree_seller,
            "fb_category" => form.get_untracked().fb_category,
            "fb_condition" => form.get_untracked().fb_condition,
            "sh_brand" => shared.get_untracked().brand,
            "sh_model" => shared.get_untracked().model,
            "sh_size" => shared.get_untracked().size,
            "sh_colour" => shared.get_untracked().colour,
            "sh_material" => shared.get_untracked().material,
            "sh_price_type" => shared.get_untracked().price_type,
            "sh_delivery" => shared.get_untracked().delivery.join(", "),
            "sh_payment" => shared.get_untracked().payment,
            "sh_contact" => shared.get_untracked().contact,
            "sh_suburb" => shared.get_untracked().suburb,
            "sh_warranty" => shared.get_untracked().warranty,
            "sh_ad_type" => shared.get_untracked().ad_type,
            "sh_quantity" => shared.get_untracked().quantity,
            "sh_notes" => shared.get_untracked().notes,
            // Type & Build spec fields read from the asset's own metadata.
            _ => app_store
                .with(|s| {
                    find_asset_in_store(s, asset_id)
                        .map(|a| asset_type_spec(&a, field))
                        .unwrap_or_default()
                }),
        };
        set_edit_buf.set(current);
        set_edit_field.set(Some(field));
    };

    // One asset-format row whose value becomes an inline input on
    // double-click (Enter saves, Escape cancels, outside tap saves).
    let af_text_row = move |label: &'static str,
                            field: &'static str,
                            value: String|
     -> AnyView {
        let wrap = matches!(field, "description" | "asset_status" | "tags" | "sh_delivery" | "sh_notes" | "delivery_info");
        view! {
            <div class="mp-af-row" class:mp-af-wrap=wrap>
                <span class="mp-af-label">{label}</span>
                {move || {
                    if edit_field.get() == Some(field) {
                        view! {
                            <input class="mp-af-input" type="text"
                                prop:value=move || edit_buf.get()
                                on:input=move |ev| set_edit_buf.set(event_target_value(&ev))
                                on:keydown=move |ev: leptos::ev::KeyboardEvent| {
                                    match ev.key().as_str() {
                                        "Enter" => commit_edit(),
                                        "Escape" => cancel_edit(),
                                        _ => {}
                                    }
                                } />
                        }.into_any()
                    } else {
                        let v = if value.is_empty() { "—".to_string() } else { value.clone() };
                        view! {
                            <span class="mp-af-value mp-af-editable" on:dblclick=move |_| start_edit(field)>{v}</span>
                        }.into_any()
                    }
                }}
            </div>
        }
        .into_any()
    };

    // Same row pattern with a <select> for enumerated fields (eBay options).
    let af_select_row = move |label: &'static str,
                              field: &'static str,
                              value: String,
                              options: &'static [(&'static str, &'static str)]|
     -> AnyView {
        view! {
            <div class="mp-af-row">
                <span class="mp-af-label">{label}</span>
                {move || {
                    if edit_field.get() == Some(field) {
                        view! {
                            <select class="mp-af-input"
                                prop:value=move || edit_buf.get()
                                on:change=move |ev| {
                                    set_edit_buf.set(event_target_value(&ev));
                                    commit_edit();
                                }
                                on:keydown=move |ev: leptos::ev::KeyboardEvent| {
                                    if ev.key() == "Escape" { cancel_edit(); }
                                }>
                                {options.iter().map(|(v, l)| view! {
                                    <option value={*v}>{*l}</option>
                                }).collect::<Vec<_>>()}
                            </select>
                        }.into_any()
                    } else {
                        let shown = options
                            .iter()
                            .find(|(v, _)| *v == value)
                            .map(|(_, l)| l.to_string())
                            .unwrap_or_else(|| {
                                if value.is_empty() { "—".to_string() } else { value.clone() }
                            });
                        view! {
                            <span class="mp-af-value mp-af-editable" on:dblclick=move |_| start_edit(field)>{shown}</span>
                        }.into_any()
                    }
                }}
            </div>
        }
        .into_any()
    };

    // Platform-specific posting fields — each marketplace card only shows
    // the contents that platform needs for an accurate listing. Values are
    // seeded from the asset's Type & Build specs and stay editable.
    let platform_block = move |f: &MarketplaceListing| -> AnyView {
        match mp_key {
            "Red" => view! {
                <div class="mp-af-section">"RED — PLACEMENT"</div>
                {af_select_row("TIER", "red_tier", f.red_tier.clone(), &[
                    ("standard", "Standard"),
                    ("featured", "Featured"),
                    ("urgent", "Urgent"),
                ])}
            }
            .into_any(),
            "Amazon" => view! {
                <div class="mp-af-section">"AMAZON — LISTING DETAILS"</div>
                {af_text_row("ASIN / UPC", "amz_asin", f.amz_asin.clone())}
                {af_text_row("BRAND", "amz_brand", f.amz_brand.clone())}
                {af_text_row("ITEM TYPE NAME", "amz_item_type", f.amz_item_type.clone())}
                {af_select_row("CONDITION", "amz_condition", f.amz_condition.clone(), &[
                    ("new", "New"), ("used", "Used"),
                    ("refurbished", "Refurbished"), ("collectible", "Collectible"),
                ])}
                {af_select_row("FULFILLMENT", "amz_fulfillment", f.amz_fulfillment.clone(), &[
                    ("fba", "Fulfilled by Amazon"), ("fbm", "Fulfilled by merchant"),
                ])}
                {af_text_row("COUNTRY OF ORIGIN", "amz_origin", f.amz_origin.clone())}
                {af_text_row("SEARCH TERMS", "amz_keywords", f.amz_keywords.clone())}
                {af_text_row("BULLET POINTS", "amz_bullets", f.amz_bullets.clone())}
            }
            .into_any(),
            "Etsy" => view! {
                <div class="mp-af-section">"ETSY — LISTING DETAILS"</div>
                {af_select_row("LISTING TYPE", "etsy_listing_type", f.etsy_listing_type.clone(), &[
                    ("physical", "Physical item"),
                    ("digital", "Digital item"),
                    ("download", "Instant download"),
                ])}
                {af_text_row("TAXONOMY", "etsy_taxonomy", f.etsy_taxonomy.clone())}
                {af_text_row("MATERIALS", "etsy_materials", f.etsy_materials.clone())}
                {af_select_row("WHO MADE", "etsy_who_made", f.etsy_who_made.clone(), &[
                    ("i_made", "I made it"),
                    ("someone_else", "Someone else made it"),
                    ("collective", "A collective made it"),
                ])}
                {af_select_row("WHEN MADE", "etsy_when_made", f.etsy_when_made.clone(), &[
                    ("2020_2026", "2020–2026"),
                    ("made_to_order", "Made to order"),
                    ("2010_2019", "2010–2019"),
                    ("2005_2009", "2005–2009"),
                    ("before_2005", "Before 2005"),
                    ("unknown", "Unknown"),
                ])}
                {af_text_row("PERSONALIZATION", "etsy_personalization", f.etsy_personalization.clone())}
            }
            .into_any(),
            "Kogan" => view! {
                <div class="mp-af-section">"KOGAN — LISTING DETAILS"</div>
                {af_text_row("CATEGORY", "kogan_category", f.kogan_category.clone())}
                {af_text_row("BRAND", "kogan_brand", f.kogan_brand.clone())}
                {af_select_row("CONDITION", "kogan_condition", f.kogan_condition.clone(), &[
                    ("new", "New"), ("used", "Used"), ("refurbished", "Refurbished"),
                ])}
            }
            .into_any(),
            "Gumtree" => view! {
                <div class="mp-af-section">"GUMTREE — AD DETAILS"</div>
                {af_text_row("CATEGORY", "gumtree_category", f.gumtree_category.clone())}
                {af_select_row("CONDITION", "gumtree_condition", f.gumtree_condition.clone(), &[
                    ("new", "New"), ("excellent", "Excellent"), ("good", "Good"),
                    ("fair", "Fair"), ("poor", "Poor"),
                ])}
                {af_select_row("SELLER TYPE", "gumtree_seller", f.gumtree_seller.clone(), &[
                    ("private", "Private seller"), ("dealer", "Dealer"),
                ])}
            }
            .into_any(),
            "FacebookMarketplace" => view! {
                <div class="mp-af-section">"FACEBOOK — LISTING DETAILS"</div>
                {af_text_row("CATEGORY", "fb_category", f.fb_category.clone())}
                {af_select_row("CONDITION", "fb_condition", f.fb_condition.clone(), &[
                    ("new", "New"), ("like_new", "Like New"), ("good", "Good"),
                    ("fair", "Fair"), ("poor", "Poor"),
                ])}
            }
            .into_any(),
            _ => ().into_any(),
        }
    };

    // Outside taps save+close the active row editor as a phantom click.
    let mp_edit_token: &'static str =
        Box::leak(format!("mp-edit-{}-{}", asset_id, mp_key).into_boxed_str());
    {
        let alive = phantom_edit_scope(
            mp_edit_token.to_string(),
            move || edit_field.get_untracked().is_some(),
            move || commit_edit(),
        );
        on_cleanup(move || alive.store(false, Ordering::Relaxed));
    }

    // Focus the inline editor input as soon as a row enters edit mode.
    Effect::new(move |_| {
        if edit_field.get().is_some() {
            #[cfg(target_arch = "wasm32")]
            if let Some(el) = web_sys::window()
                .and_then(|w| w.document())
                .and_then(|d| d.query_selector(".mp-af-input").ok().flatten())
            {
                if let Ok(h) = el.dyn_into::<web_sys::HtmlElement>() {
                    let _ = h.focus();
                }
            }
        }
    });

    // Media counts for the read-only listing summary — docs/photos are
    // selected on the asset itself via tap-and-hold, not per listing.
    let listing_media = Memo::new(move |_| {
        app_store.with(|s| {
            find_asset_in_store(s, asset_id)
                .map(|a| {
                    (
                        a.documents.iter().filter(|d| d.listing_enabled).count(),
                        asset_listing_photo_urls(&a).len(),
                    )
                })
                .unwrap_or_default()
        })
    });

    // Type & Build-governed spec rows for this asset — editable both in
    // this listing form and in the asset's own detail grid. Shared-backed
    // keys are hidden here: the SHARED section already edits that single
    // store, so each datum appears exactly once.
    let type_specs = Memo::new(move |_| {
        app_store.with(|s| {
            find_asset_in_store(s, asset_id).map(|a| {
                let (ty_label, subtype) = spec_base_label(&a);
                (
                    ty_label,
                    subtype,
                    asset_type_specs(&a)
                        .into_iter()
                        .filter(|(k, _, _)| spec_shared_field(k).is_none())
                        .collect::<Vec<_>>(),
                )
            })
        })
    });

    // Last saved draft/published listing for this marketplace (reactive).
    let listing_saved = Memo::new(move |_| {
        app_store.with(|s| load_marketplace_listing(s, asset_id, mp_key))
    });

    // Bid entry on the card — records a bid on the saved listing so its
    // status flips to "bidding" automatically (eBay auctions + Red).
    let (bid_bidder, set_bid_bidder) = signal(String::new());
    let (bid_amount_val, set_bid_amount_val) = signal(String::new());
    let (bid_msg, set_bid_msg) = signal(Option::<String>::None);
    let record_bid = Callback::new(move |_: ()| {
        let bidder = bid_bidder.get().trim().to_string();
        if bidder.is_empty() {
            set_bid_msg.set(Some("Bidder name required".to_string()));
            return;
        }
        let amount: f64 = bid_amount_val.get().trim().parse().unwrap_or(0.0);
        let Some(mut l) = listing_saved.get_untracked() else {
            return;
        };
        if !l.place_bid(bidder, None, amount) {
            set_bid_msg.set(Some(format!(
                "Bid must be more than ${:.2}",
                l.min_next_bid()
            )));
            return;
        }
        l.saved_at = Utc::now().to_rfc3339();
        app_store.update(|s| save_marketplace_listing(s, asset_id, mp_key, &l));
        persist_asset_portfolio(app_store, asset_id);
        set_bid_bidder.set(String::new());
        set_bid_amount_val.set(String::new());
        set_bid_msg.set(Some("Bid recorded".to_string()));
    });

    let already_linked = move || {
        marketplace_channel_type(mp_key)
            .map(|ty| {
                app_store.with(|s| {
                    s.channels_for_asset(asset_id)
                        .iter()
                        .any(|c| c.channel_type == ty)
                })
            })
            .unwrap_or(false)
    };

    let do_connect = move |method: &'static str, account: String| {
        set_auth_err.set(None);
        set_conn.set(Some((method, account)));
        set_manual_open.set(false);
        set_picker_open.set(false);
        set_connecting.set(None);
        set_cascade_gen.update(|g| *g += 1);
    };

    // Every connect method runs a simulated marketplace API handshake first
    // (no account needed) — success connects, failure surfaces the error.
    let connect_via = {
        let dc = do_connect.clone();
        move |method: &'static str, account: String| {
            set_auth_err.set(None);
            set_connecting.set(Some(method));
            let mp = mp_key;
            leptos::task::spawn_local(async move {
                match marketplace_api_test(mp, method).await {
                    Ok(api) => dc(method, format!("{} · {}", account, api)),
                    Err(e) => {
                        set_auth_err.set(Some(e));
                        set_connecting.set(None);
                    }
                }
            });
        }
    };

    // Google sign-in binds to the signed-in app account — the same identity
    // eBay/Amazon/Etsy/Kogan will see, not a generic placeholder. StoredValue
    // keeps the string Copy so the picker closures stay FnMut.
    let google_account = StoredValue::new({
        let u = app_store.get_untracked().current_user.clone();
        if u.email.trim().is_empty() {
            u.name.clone()
        } else {
            format!("{} <{}>", u.name, u.email)
        }
    });
    let connect_google = {
        let cv = connect_via;
        move |_| cv("google", google_account.get_value())
    };
    let connect_facebook = {
        let cv = connect_via;
        move |_| cv("facebook", "Facebook account".to_string())
    };
    let connect_apple = {
        let cv = connect_via;
        move |_| cv("apple", "Apple ID".to_string())
    };
    let connect_browser = {
        let cv = connect_via;
        move |_| cv("browser", "Browser session".to_string())
    };
    let connect_manual = {
        let dc = do_connect.clone();
        move |_| {
            let user = manual_user.get().trim().to_string();
            if user.is_empty() || manual_pass.get().is_empty() {
                set_auth_err.set(Some("Enter username and password".to_string()));
                return;
            }
            dc("manual", user);
        }
    };

    // Connect button opens the method picker — Google account selection or
    // browser auto-detect — whichever the marketplace supports.
    let connect_cascade = move |_| {
        if conn.get().is_some() || connecting.get().is_some() {
            return;
        }
        set_auth_err.set(None);
        set_manual_open.set(false);
        set_picker_open.update(|v| *v = !*v);
    };

    let pick_manual = {
        let dc_gen = set_cascade_gen;
        move |_| {
            dc_gen.update(|g| *g += 1);
            set_connecting.set(None);
            set_picker_open.set(false);
            set_manual_open.set(true);
        }
    };

    // Press-and-hold (≈ mouse2/right-click hold) reveals the method picker.
    // A generation counter invalidates the timer if the button is released
    // early, so a stale timeout can't open the picker afterwards.
    let (press_gen, set_press_gen) = signal(0u32);
    let on_press_start = move |ev: leptos::ev::MouseEvent| {
        if ev.button() != 0 {
            return;
        }
        let g = press_gen.get_untracked() + 1;
        set_press_gen.set(g);
        let cb = wasm_bindgen::closure::Closure::once(move || {
            if press_gen.get_untracked() == g {
                set_cascade_gen.update(|v| *v += 1);
                set_connecting.set(None);
                set_picker_open.set(true);
            }
        });
        if let Some(w) = web_sys::window() {
            let _ = w.set_timeout_with_callback_and_timeout_and_arguments_0(
                cb.as_ref().unchecked_ref(),
                450,
            );
        }
        cb.forget();
    };
    let on_press_end = move |_| {
        set_press_gen.update(|g| *g += 1);
    };
    let on_press_end_leave = on_press_end;
    let on_connect_context = move |ev: leptos::ev::MouseEvent| {
        ev.prevent_default();
        set_press_gen.update(|g| *g += 1);
        set_cascade_gen.update(|g| *g += 1);
        set_connecting.set(None);
        set_picker_open.update(|v| *v = !*v);
    };


    // Open the listing form: resume the saved draft if one exists, otherwise
    // auto-fill every feasible field from the asset's current contents.
    let open_listing = move |_| {
        set_form_err.set(None);
        let shared_info = load_shared_info(&app_store.get_untracked(), asset_id);
        let mut listing = load_marketplace_listing(&app_store.get_untracked(), asset_id, mp_key)
            .or_else(|| {
                let s = app_store.get_untracked();
                let sales = load_sales_profile(&s, asset_id);
                find_asset_in_store(&s, asset_id)
                    .map(|a| MarketplaceListing::from_asset(&a, &sales, &shared_info, mp_key))
            })
            .unwrap_or_else(|| MarketplaceListing {
                title: asset_name_sig.get_untracked(),
                ..Default::default()
            });
        // Listings saved before platform fields existed get their empty
        // platform fields backfilled from Type & Build — saved edits win.
        if let Some(a) = find_asset_in_store(&app_store.get_untracked(), asset_id) {
            listing.fill_platform_gaps(&a, mp_key, &shared_info);
        }
        set_form.set(listing);
        set_shared.set(shared_info);
        set_listing_open.set(true);
    };

    let save_listing = Callback::new(move |status: &'static str| {
        commit_edit();
        let mut l = form.get();
        if l.title.trim().is_empty() {
            set_form_err.set(Some("Title is required".to_string()));
            return;
        }
        l.status = status.to_string();
        l.saved_at = Utc::now().to_rfc3339();
        // Published listings get a stable messenger thread id up front so
        // buyer/seller messages always land in the same conversation.
        if status == "published" && l.thread_id.is_none() {
            l.thread_id = Some(Uuid::new_v4());
        }
        let was_linked = already_linked();
        app_store.update(|s| {
            // Listings always carry the asset's current tap-and-hold media
            // selection — the per-listing picker is gone.
            if let Some(a) = find_asset_in_store(s, asset_id) {
                l.docs = asset_listing_doc_names(&a);
                l.doc_count = l.docs.len();
                l.photos = asset_listing_photo_urls(&a).into_iter().take(12).collect();
                l.photo_count = a.images.len();
            }
            save_marketplace_listing(s, asset_id, mp_key, &l);
            save_shared_info(s, asset_id, &shared.get_untracked());
            if status == "published" && !was_linked {
                if let Some(channel_type) = marketplace_channel_type(mp_key) {
                    let mut channel = Channel::new_test_channel(
                        format!("{} — {}", mp_label, asset_name_sig.get()),
                        Some(asset_id),
                        portfolio_id,
                    );
                    channel.channel_type = channel_type;
                    // Bind the listing contents to the marketplace channel so
                    // the connection carries the listing's key details —
                    // including eBay bidding parameters when present.
                    let sales = load_sales_profile(s, asset_id);
                    let eff_price = l.effective_price(&sales);
                    let mut payload = format!(
                        "Listing: {} · ${} · {} · {} photo{}",
                        l.title,
                        if eff_price.is_empty() { "0.00".to_string() } else { eff_price.to_string() },
                        l.condition,
                        l.photos.len(),
                        if l.photos.len() == 1 { "" } else { "s" }
                    );
                    if mp_key == "EBay"
                        && (!l.auction_start.trim().is_empty()
                            || !l.buy_it_now.trim().is_empty())
                    {
                        payload.push_str(&format!(
                            " · Auction: start ${}, BIN ${}, +${}, {}d",
                            l.auction_start,
                            l.buy_it_now,
                            l.bid_increment,
                            l.auction_days
                        ));
                    }
                    channel.last_sync_status = Some(payload);
                    attach_channel_to_asset(s, asset_id, portfolio_id, channel);
                }
            }
        });
        // Push the updated listing metadata (and any new channel link) to
        // the server store so published listings survive reloads.
        persist_asset_portfolio(app_store, asset_id);
        if status == "published" {
            set_published.set(true);
            // Open the listing's messenger thread with the listing embedded
            // as the conversation's reference message.
            let uid = app_store.get_untracked().current_user.id;
            ensure_marketplace_thread(messenger_store, uid, asset_id, mp_key, &l);
        }
        set_listing_open.set(false);
    });

    let publish = {
        let sl = save_listing.clone();
        move |_| sl.run("published")
    };
    let save_draft = move |_| save_listing.run("draft");

    // Jump from the card into the listing's messenger thread. Lazily creates
    // the thread for listings published before threads existed.
    let open_listing_messages = move |_| {
        if let Some(mut l) = listing_saved.get_untracked() {
            if l.thread_id.is_none() {
                l.thread_id = Some(Uuid::new_v4());
                let saved = l.clone();
                app_store.update(|s| save_marketplace_listing(s, asset_id, mp_key, &saved));
                persist_asset_portfolio(app_store, asset_id);
            }
            let uid = app_store.get_untracked().current_user.id;
            let tid = ensure_marketplace_thread(messenger_store, uid, asset_id, mp_key, &l);
            messenger_store.update(|ms| {
                ms.set_message_drawer(true);
                ms.set_selected_chat(Some(tid));
            });
        }
    };

    // Listing setup is available before AND after connecting — the draft is
    // bound to this marketplace key either way. Shared by both card states.
    let listing_section = move || -> AnyView {
        view! {
            {move || if published.get() {
                view! { <p class="mp-published">"✓ Listing published to "{mp_label}</p> }.into_any()
            } else if listing_open.get() {
                view! {
                    <div class="mp-listing-form" attr:data-pf-edit-scope=mp_edit_token>
                        <p class="mp-hint">"Listing setup — auto-filled from asset. Double-click a field to edit:"</p>
                        {move || {
                            let f = form.get();
                            view! {
                                <div class="mp-included">
                                    <span class="mp-included-label">"Included from asset — same format:"</span>
                                    <div class="mp-af-grid">
                                        {af_text_row("TITLE", "title", f.title.clone())}
                                        {af_text_row("DESCRIPTION", "description", f.description.clone())}
                                        {af_text_row("TYPE & BUILD", "category", f.category.clone())}
                                        {af_text_row("ADDRESS", "location", f.location.clone())}
                                        {af_text_row("PRICE", "price", {
                                            if f.price.is_empty() { String::new() } else { format!("${}", f.price) }
                                        })}
                                        <div class="mp-af-row">
                                            <span class="mp-af-label">"CONDITION"</span>
                                            {let cond_value = f.condition.clone();
                                            move || {
                                                if edit_field.get() == Some("condition") {
                                                    view! {
                                                        <select class="mp-af-input"
                                                            prop:value=move || edit_buf.get()
                                                            on:change=move |ev| {
                                                                set_edit_buf.set(event_target_value(&ev));
                                                                commit_edit();
                                                            }
                                                            on:keydown=move |ev: leptos::ev::KeyboardEvent| {
                                                                if ev.key() == "Escape" { cancel_edit(); }
                                                            }>
                                                            <option value="New">"New"</option>
                                                            <option value="Used">"Used"</option>
                                                            <option value="For parts">"For parts"</option>
                                                            <option value="Refurbished">"Refurbished"</option>
                                                        </select>
                                                    }.into_any()
                                                } else {
                                                    let v = if cond_value.is_empty() { "—".to_string() } else { cond_value.clone() };
                                                    view! {
                                                        <span class="mp-af-value mp-af-editable" on:dblclick=move |_| start_edit("condition")>{v}</span>
                                                    }.into_any()
                                                }
                                            }}
                                        </div>
                                        {af_text_row("ASSET CONDITION", "asset_condition", f.asset_condition.clone())}
                                        {af_text_row("STATUS", "asset_status", f.asset_status.clone())}
                                        {af_text_row("REF / SKU", "sku", {
                                            if f.sku.is_empty() { String::new() } else { format!("SKU {}", f.sku) }
                                        })}
                                        {af_text_row("PHOTOS", "photos", {
                                            let n = if !f.photos.is_empty() { f.photos.len() } else { f.photo_count };
                                            if n == 0 { String::new() } else {
                                                format!("{} photo{}", n, if n == 1 { "" } else { "s" })
                                            }
                                        })}
                                        {move || {
                                            let (dc, pc) = listing_media.get();
                                            view! {
                                                <div class="mp-af-row">
                                                    <span class="mp-af-label">"DOCS & PHOTOS"</span>
                                                    <span class="mp-af-value mp-af-media-hint">
                                                        {format!("{} doc{} · {} photo{} ticked on the asset — tap-and-hold to change", dc, if dc == 1 { "" } else { "s" }, pc, if pc == 1 { "" } else { "s" })}
                                                    </span>
                                                </div>
                                            }.into_any()
                                        }}
                                        {af_text_row("TAGS", "tags", f.tags.join(", "))}
                                        {let sh = shared.get();
                                        view! {
                                            <div class="mp-af-section">"SHARED — FILL ONCE (EBAY · GUMTREE · FACEBOOK)"</div>
                                            {af_text_row("BRAND", "sh_brand", sh.brand.clone())}
                                            {af_text_row("MODEL", "sh_model", sh.model.clone())}
                                            {af_text_row("SIZE / DIMS", "sh_size", sh.size.clone())}
                                            {af_text_row("COLOUR", "sh_colour", sh.colour.clone())}
                                            {af_text_row("MATERIAL", "sh_material", sh.material.clone())}
                                            {af_select_row("PRICE TYPE", "sh_price_type", sh.price_type.clone(), &[
                                                ("fixed", "Fixed price"),
                                                ("negotiable", "Negotiable"),
                                                ("offers", "Offers accepted"),
                                                ("free", "Free"),
                                            ])}
                                            {af_text_row("QUANTITY", "sh_quantity", sh.quantity.clone())}
                                            {af_text_row("DELIVERY", "sh_delivery", sh.delivery.join(", "))}
                                            {af_text_row("PAYMENT", "sh_payment", sh.payment.clone())}
                                            {af_select_row("CONTACT", "sh_contact", sh.contact.clone(), &[
                                                ("messages", "Messages"),
                                                ("phone", "Phone"),
                                                ("email", "Email"),
                                            ])}
                                            {af_text_row("SUBURB", "sh_suburb", sh.suburb.clone())}
                                            {af_text_row("WARRANTY", "sh_warranty", sh.warranty.clone())}
                                            {af_select_row("AD TYPE", "sh_ad_type", sh.ad_type.clone(), &[
                                                ("offered", "Offered"),
                                                ("wanted", "Wanted"),
                                                ("free", "Free"),
                                            ])}
                                            {af_text_row("NOTES", "sh_notes", sh.notes.clone())}
                                        }.into_any()}
                                        {move || {
                                            // Type & Build-governed specs — the same
                                            // fields editable in the asset's grid;
                                            // edits write back to the asset so every
                                            // marketplace autofills them.
                                            type_specs.get().and_then(|(ty, sub, rows)| {
                                                if rows.is_empty() {
                                                    None
                                                } else {
                                                    Some(view! {
                                                        <div class="mp-af-section">
                                                            {format!("TYPE & BUILD — {}{}", ty, if sub.is_empty() { String::new() } else { format!(" / {}", sub) })}
                                                        </div>
                                                        {rows.iter().map(|(k, l, v)| af_text_row(*l, *k, v.clone())).collect::<Vec<_>>()}
                                                    }.into_any())
                                                }
                                            }).unwrap_or_else(|| ().into_any())
                                        }}
                                        {if mp_key != "EBay" { ().into_any() } else {
                                            let media_n = f.photos.len()
                                                + usize::from(!f.video.trim().is_empty());
                                            view! {
                                                <div class="mp-af-section">"EBAY — COMPLETE YOUR LISTING"</div>
                                                <div class="mp-af-row">
                                                    <span class="mp-af-label">"MEDIA"</span>
                                                    <span class="mp-af-value">
                                                        {format!("{}/25 photos or videos uploaded", media_n)}
                                                    </span>
                                                </div>
                                                {af_text_row("VIDEO (1 MIN)", "video", f.video.clone())}
                                                {af_text_row("ITEM CATEGORY", "ebay_category", f.ebay_category.clone())}
                                                <div class="mp-af-section">"ITEM SPECIFICS"</div>
                                                {af_text_row("MATERIAL", "spec_material", f.spec_material.clone())}
                                                {af_text_row("COLOUR", "spec_colour", f.spec_colour.clone())}
                                                {af_select_row("ORIGINAL/REPRO", "spec_reproduction", f.spec_reproduction.clone(), &[
                                                    ("original", "Original"),
                                                    ("reproduction", "Reproduction"),
                                                ])}
                                                {af_text_row("ERA", "spec_era", f.spec_era.clone())}
                                                {af_text_row("COUNTRY OF ORIGIN", "spec_country", f.spec_country.clone())}
                                                {af_text_row("REGION OF ORIGIN", "spec_region", f.spec_region.clone())}
                                                <div class="mp-af-section">"PRICING"</div>
                                                {af_select_row("FORMAT", "listing_format", f.listing_format.clone(), &[
                                                    ("buy_it_now", "Buy It Now"),
                                                    ("auction", "Auction"),
                                                ])}
                                                {af_text_row("QUANTITY", "quantity", f.quantity.clone())}
                                                <div class="mp-af-row">
                                                    <span class="mp-af-label">"ALLOW OFFERS"</span>
                                                    <label class="mp-af-value">
                                                        <input type="checkbox" class="mp-af-doc-check"
                                                            prop:checked=move || form.get().allow_offers
                                                            on:change=move |ev| {
                                                                let on = event_target_checked(&ev);
                                                                set_form.update(|fm| fm.allow_offers = on);
                                                            } />
                                                        " Buyers can send offers"
                                                    </label>
                                                </div>
                                                {af_text_row("MINIMUM OFFER", "minimum_offer", {
                                                    if f.minimum_offer.is_empty() { String::new() } else { format!("${}", f.minimum_offer) }
                                                })}
                                                {af_text_row("SCHEDULE START", "schedule_start", f.schedule_start.clone())}
                                                <div class="mp-af-section">"EBAY AUCTION"</div>
                                                {af_text_row("START BID", "auction_start", f.auction_start.clone())}
                                                {af_text_row("BUY IT NOW", "buy_it_now", f.buy_it_now.clone())}
                                                {af_text_row("BID INCREMENT", "bid_increment", f.bid_increment.clone())}
                                                {af_text_row("DAYS", "auction_days", f.auction_days.clone())}
                                                <div class="mp-af-section">"DELIVERY"</div>
                                                {af_select_row("DELIVERY", "delivery_option", f.delivery_option.clone(), &[
                                                    ("shipping_pickup", "Shipping and local pickup"),
                                                    ("shipping_only", "Shipping only"),
                                                    ("pickup_only", "Local pickup only"),
                                                ])}
                                                {af_select_row("PACKAGE SIZE", "package_size", f.package_size.clone(), &[
                                                    ("parcel_10", "Parcel · Up to 10 kg (50x40x20 cm)"),
                                                    ("parcel_20", "Parcel · Up to 20 kg (105x40x30 cm)"),
                                                ])}
                                                {af_text_row("DOMESTIC POSTAGE", "domestic_postage", f.domestic_postage.clone())}
                                                {af_text_row("DELIVERY INFO", "delivery_info", f.delivery_info.clone())}
                                                {af_text_row("ITEM LOCATION", "item_postcode", f.item_postcode.clone())}
                                                {af_text_row("HANDLING TIME", "handling_time", f.handling_time.clone())}
                                                {af_select_row("RETURNS", "returns_policy", f.returns_policy.clone(), &[
                                                    ("no_returns", "No returns allowed"),
                                                    ("30_days", "30-day returns"),
                                                    ("60_days", "60-day returns"),
                                                ])}
                                                <div class="mp-af-section">"PROMOTE"</div>
                                                {af_text_row("AD RATE %", "promote_percent", f.promote_percent.clone())}
                                            }.into_any()
                                        }}
                                        {platform_block(&f)}
                                    </div>
                                    {if f.photos.is_empty() { ().into_any() } else {
                                        view! {
                                            <div class="mp-af-photos">
                                                {f.photos.iter().take(8).cloned().map(|u| view! {
                                                    <img class="mp-af-photo" src={u} alt="Listing photo" />
                                                }).collect::<Vec<_>>()}
                                            </div>
                                        }.into_any()
                                    }}
                                </div>
                            }
                        }}
                        {move || form_err.get().map(|e| view! { <p class="mp-error">{e}</p> })}
                        <div class="mp-form-actions">
                            <button type="button" class="nav-portfolio-btn" on:click=move |_| set_listing_open.set(false)>"Cancel"</button>
                            <button type="button" class="nav-portfolio-btn" on:click=save_draft>"Save draft"</button>
                            <button type="button" class="nav-portfolio-btn active" on:click=publish>"Publish listing"</button>
                        </div>
                    </div>
                }.into_any()
            } else {
                view! {
                    {move || if conn.get().is_some() && mp_key != "Red" {
                        view! {
                            <div class="mp-connect-row">
                                <button type="button" class="pf-small-btn mp-disconnect"
                                    on:click=move |_| {
                                        set_conn.set(None);
                                        set_cascade_gen.update(|g| *g += 1);
                                        set_connecting.set(None);
                                        set_picker_open.set(false);
                                    }>
                                    "Disconnect"
                                </button>
                            </div>
                        }.into_any()
                    } else { ().into_any() }}
                }.into_any()
            }}
            {move || listing_saved.get().map(|l| {
                // Status is governed by actual bid activity — "bidding"
                // appears automatically while active bids exist.
                let eff = l.effective_status();
                let status_label = match eff {
                    "published" => "Published",
                    "bidding" => "Bidding",
                    "sold" => "Sold",
                    _ => "Draft saved",
                };
                let active_bids = l.bids.iter().filter(|b| b.state == "active").count();
                let high = l.high_bid().map(|b| b.amount);
                let bidding_open = matches!(eff, "published" | "bidding")
                    && (mp_key == "EBay" || mp_key == "Red");
                view! {
                    <div class="mp-listing-status-block">
                        <p class="mp-listing-status">
                            {format!("{} · {}", status_label, l.saved_at)}
                            {if active_bids > 0 {
                                format!(
                                    " · {} bid{} · high ${:.2}",
                                    active_bids,
                                    if active_bids == 1 { "" } else { "s" },
                                    high.unwrap_or(0.0)
                                )
                            } else { String::new() }}
                        </p>
                        {if !l.bids.is_empty() {
                            view! {
                                <div class="mp-bid-list">
                                    {l.bids.iter().rev().take(5).map(|b| {
                                        let is_active = b.state == "active";
                                        view! {
                                            <div class="mp-bid-row" class:mp-bid-active=is_active>
                                                <span class="mp-bid-amount">{format!("${:.2}", b.amount)}</span>
                                                <span class="mp-bid-who">{b.bidder.clone()}</span>
                                                <span class="mp-bid-state">{b.state.clone()}</span>
                                            </div>
                                        }
                                    }).collect::<Vec<_>>()}
                                </div>
                            }.into_any()
                        } else { ().into_any() }}
                        {if bidding_open {
                            view! {
                                <div class="mp-bid-form">
                                    <input class="login-input" type="text" placeholder="Bidder name"
                                        aria-label="Bidder name"
                                        prop:value=move || bid_bidder.get()
                                        on:input=move |ev| set_bid_bidder.set(event_target_value(&ev)) />
                                    <input class="login-input" type="text"
                                        placeholder={if let Some(h) = high {
                                            format!("Bid > ${:.2}", h)
                                        } else {
                                            "Bid amount".to_string()
                                        }}
                                        aria-label="Bid amount"
                                        prop:value=move || bid_amount_val.get()
                                        on:input=move |ev| set_bid_amount_val.set(event_target_value(&ev)) />
                                    <button type="button" class="pf-small-btn" on:click=move |_| record_bid.run(())>"Record bid"</button>
                                    {move || bid_msg.get().map(|m| view! { <span class="mp-hint">{m}</span> })}
                                </div>
                            }.into_any()
                        } else { ().into_any() }}
                    </div>
                }
            })}
        }
        .into_any()
    };

    // "Sync to Red" — copies this marketplace's listing info into the
    // Red Marketplace listing (the master hub). Works regardless of
    // connection state; Red keeps its own status/engagement fields.
    let (synced, set_synced) = signal(false);
    Effect::new(move |_| {
        // Any edit to this listing resets the synced indicator.
        let _ = listing_saved.with(|l| l.as_ref().map(|x| (x.saved_at.clone(), x.title.clone())));
        set_synced.set(false);
    });
    let sync_to_red = move |_| {
        if mp_key == "Red" {
            return;
        }
        let Some(mut src) = listing_saved.get_untracked() else {
            return;
        };
        src.saved_at = Utc::now().to_rfc3339();
        app_store.update(|s| {
            if let Some(existing) = load_marketplace_listing(s, asset_id, "Red") {
                // Red Marketplace is the master hub — it keeps its own
                // status, bids, comments, thread and sale state while
                // taking all listing content from this marketplace.
                src.status = existing.status;
                src.comments = existing.comments;
                src.bids = existing.bids;
                src.thread_id = existing.thread_id;
                src.sold_to = existing.sold_to;
                src.sold_at = existing.sold_at;
                src.sale_price = existing.sale_price;
            }
            save_marketplace_listing(s, asset_id, "Red", &src);
        });
        persist_asset_portfolio(app_store, asset_id);
        set_synced.set(true);
    };

    view! {
        <div class="mp-card" class:mp-card-norail=move || !can_link class:mp-card-editing=move || listing_open.get()>
            <div class="mp-card-head">
                <span class="mp-card-icon">{mp_icon}</span>
                <div class="mp-card-text">
                    <span class="mp-card-name">{mp_label}</span>
                    <span class="mp-card-desc">{if mp_hint.is_empty() { "\u{00A0}" } else { mp_hint }}</span>
                </div>
            </div>
                <div class="mp-card-actions">
                {move || if show_setup && can_link && !published.get() && !listing_open.get() {
                    view! {
                        <button type="button" class="mp-head-btn" on:click=open_listing>
                            {move || {
                                if listing_saved.get().is_some() {
                                    "Edit listing"
                                } else if already_linked() {
                                    "Update listing"
                                } else {
                                    "Set up listing"
                                }
                            }}
                        </button>
                    }.into_any()
                } else { ().into_any() }}
                {move || if show_ops && listing_saved.get().map(|l| l.status == "published").unwrap_or(false) {
                    view! {
                        <button type="button" class="mp-head-btn" on:click=open_listing_messages>"Messages"</button>
                    }.into_any()
                } else { ().into_any() }}
                {move || if show_ops && mp_key != "Red" && listing_saved.get().is_some() {
                    view! {
                        <button type="button" class="mp-head-btn mp-head-sync"
                            title="Copy this listing's info into the Red Marketplace listing — works even while disconnected"
                            on:click=sync_to_red>
                            {move || if synced.get() { "✓ Synced".to_string() } else { "⇅ Sync to Red".to_string() }}
                        </button>
                    }.into_any()
                } else { ().into_any() }}
                {move || if !show_ops || listing_open.get() { ().into_any() } else if !can_link { ().into_any() } else if conn.get().is_none() {
                    view! {
                        <button type="button" class="mp-head-btn mp-head-connect"
                            class:mp-connecting=move || connecting.get().is_some()
                            title="Click to connect — right-click or press-and-hold to choose a method"
                            on:click=connect_cascade
                            on:contextmenu=on_connect_context
                            on:mousedown=on_press_start
                            on:mouseup=on_press_end
                            on:mouseleave=on_press_end_leave>
                            {move || if connecting.get().is_some() {
                                "Connecting…".to_string()
                            } else if mp_key == "FacebookMarketplace" {
                                "Connect Facebook".to_string()
                            } else {
                                format!("Connect {}", mp_label)
                            }}
                        </button>
                    }.into_any()
                } else {
                    view! { <span class="mp-badge mp-badge-on mp-badge-square">{format!("● Connected via {}", mp_method_short(conn.get().map(|(m, _)| m).unwrap_or("")))}</span> }.into_any()
                }}
                </div>
            {move || if !can_link {
                view! { <p class="mp-hint">"You don't have permission to manage marketplace listings."</p> }.into_any()
            } else if !show_ops {
                // Setup-only card: listing form/status without connect UI.
                view! {
                    <div class="mp-connected">
                        {listing_section()}
                    </div>
                }.into_any()
            } else if conn.get().is_none() {
                view! {
                    <div class="mp-connect">
                        <p class="mp-hint">"Connect your {mp_label} account:"</p>
                        {move || if let Some(m) = connecting.get() {
                            view! { <p class="mp-hint mp-connecting">{format!("Connecting via {}…", mp_method_label(m))}</p> }.into_any()
                        } else { ().into_any() }}
                        {move || if picker_open.get() {
                            view! {
                                <div class="mp-method-picker">
                                    <p class="mp-hint">"Connect {mp_label} — choose a method:"</p>
                                    <div class="mp-method-bar">
                                        <div class="mp-connect-row">
                                            {mp_auth.iter().map(|m| match *m {
                                                "google" => view! {
                                                    <button type="button" class="pf-small-btn" on:click=connect_google>
                                                        {format!("Google — {}", google_account.get_value())}
                                                    </button>
                                                }.into_any(),
                                                "facebook" => view! {
                                                    <button type="button" class="pf-small-btn" on:click=connect_facebook>"Connect with Facebook"</button>
                                                }.into_any(),
                                                "apple" => view! {
                                                    <button type="button" class="pf-small-btn" on:click=connect_apple>"Sign in with Apple"</button>
                                                }.into_any(),
                                                "manual" => view! {
                                                    <button type="button" class="pf-small-btn" on:click=pick_manual>"Email / username"</button>
                                                }.into_any(),
                                                "browser" => view! {
                                                    <button type="button" class="pf-small-btn" on:click=connect_browser>"Auto-detect browser"</button>
                                                }.into_any(),
                                                _ => ().into_any(),
                                            }).collect::<Vec<_>>()}
                                        </div>
                                        <button type="button" class="pf-small-btn mp-method-back" on:click=move |_| set_picker_open.set(false)>"Back"</button>
                                    </div>
                                </div>
                            }.into_any()
                        } else { ().into_any() }}
                        {move || manual_open.get().then(|| view! {
                            <div class="mp-manual-form">
                                <input class="login-input" type="text" placeholder="Username or email"
                                    aria-label={format!("{} username", mp_label)}
                                    prop:value=move || manual_user.get()
                                    on:input=move |ev| set_manual_user.set(event_target_value(&ev)) />
                                <input class="login-input" type="password" placeholder="Password"
                                    aria-label={format!("{} password", mp_label)}
                                    prop:value=move || manual_pass.get()
                                    on:input=move |ev| set_manual_pass.set(event_target_value(&ev)) />
                                <button type="button" class="login-btn" on:click=connect_manual>"Sign in"</button>
                            </div>
                        })}
                        {move || auth_err.get().map(|e| view! { <p class="mp-error">{e}</p> })}
                        {listing_section()}
                    </div>
                }.into_any()
            } else {
                view! {
                    <div class="mp-connected">
                        {move || conn.get().map(|(method, account)| view! {
                            <p class="mp-account">"✓ "{mp_method_label(method)}" — "{account}</p>
                        })}
                        {listing_section()}
                    </div>
                }.into_any()
            }}
        </div>
    }
}

#[component]
pub(crate) fn AssetMarketplaceControls(
    asset_id: Uuid,
    asset_name: String,
    portfolio_id: Option<Uuid>,
    can_link: bool,
    show_ops: bool,
    show_setup: bool,
) -> impl IntoView {
    view! {
        <div class="ai-marketplace-controls">
            {move || if show_ops {
                view! { <AssetBidsPanel asset_id={asset_id} can_link={can_link} /> }.into_any()
            } else { ().into_any() }}
            <For
                each=move || MARKETPLACES.to_vec()
                key=|d| d.key
                children=move |def| view! {
                    <MarketplaceCard
                        mp_key=def.key
                        mp_label=def.label
                        asset_id={asset_id}
                        asset_name={asset_name.clone()}
                        portfolio_id={portfolio_id}
                        can_link={can_link}
                        show_ops={show_ops}
                        show_setup={show_setup}
                    />
                }
            />
        </div>
    }
}

