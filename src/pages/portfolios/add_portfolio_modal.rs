use crate::models::Portfolio;
use crate::pages::portfolios::read_image_as_data_url;
use crate::stores::{use_app_store, use_notification_store, use_organization_store, use_ui_store};
use crate::types::Currency;
use leptos::prelude::*;
use uuid::Uuid;

const EMOJIS: &[&str] = &[
    "🏢", "🏠", "🚗", "💼", "💰", "📈", "🏭", "🌐", "🎨", "🔬", "⚡",
];

fn random_emoji() -> &'static str {
    let id = Uuid::new_v4();
    let bytes = id.as_bytes();
    let idx = bytes.iter().map(|&b| b as usize).sum::<usize>() % EMOJIS.len();
    EMOJIS[idx]
}

#[component]
pub(crate) fn AddPortfolioModal(
    name: RwSignal<String>,
    desc: RwSignal<String>,
    image_url: RwSignal<Option<String>>,
    org_id: RwSignal<String>,
) -> impl IntoView {
    let app_store = use_app_store();
    let organization_store = use_organization_store();
    let notification_store = use_notification_store();
    let ui_store = use_ui_store();

    let close = move |_| {
        ui_store.update(|s| s.show_add_portfolio = false);
    };

    let (bulk_mode, set_bulk_mode) = signal(false);
    let (bulk_text, set_bulk_text) = signal(String::new());

    let parsed_bulk: Memo<Vec<(String, Option<String>)>> = Memo::new(move |_| {
        bulk_text
            .get()
            .lines()
            .filter_map(|line| {
                let line = line.trim();
                if line.is_empty() {
                    return None;
                }
                let mut parts = line.splitn(2, '|');
                let name = parts.next()?.trim().to_string();
                if name.is_empty() {
                    return None;
                }
                let desc = parts.next().map(|d| d.trim().to_string()).filter(|d| !d.is_empty());
                Some((name, desc))
            })
            .collect()
    });

    let create = move |_| {
        let owner_id = app_store.get().current_user.id;
        let org = org_id.get();
        let org_uuid = Uuid::parse_str(&org).ok();
        let org_image = org_uuid.and_then(|oid| {
            organization_store
                .get()
                .organizations
                .iter()
                .find(|o| o.id == oid)
                .and_then(|o| o.image_url.clone())
        });

        let mut made = 0usize;
        if bulk_mode.get() {
            for (pname, pdesc) in parsed_bulk.get() {
                let mut p = Portfolio::new(pname, owner_id, Currency::USD);
                p.description = pdesc;
                p.organization_id = org_uuid;
                p.image_url = org_image.clone();
                if p.image_url.is_none() {
                    p.emoji = Some(random_emoji().to_string());
                }
                notification_store.update(|ns| app_store.update(|s| s.add_portfolio(p, ns)));
                made += 1;
            }
        } else {
            let name_str = name.get();
            if name_str.trim().is_empty() {
                return;
            }
            let mut p = Portfolio::new(name_str, owner_id, Currency::USD);
            let desc_str = desc.get().trim().to_string();
            p.description = if desc_str.is_empty() {
                None
            } else {
                Some(desc_str)
            };
            p.image_url = image_url.get();
            if p.image_url.is_none() {
                p.emoji = Some(random_emoji().to_string());
            }
            if let Some(oid) = org_uuid {
                p.organization_id = Some(oid);
            }
            notification_store.update(|ns| {
                app_store.update(|s| s.add_portfolio(p, ns));
            });
            made = 1;
        }
        if made == 0 {
            return;
        }
        ui_store.update(|s| s.show_add_portfolio = false);
    };

    view! {
        <div class="apf-dropdown" on:click=|ev| ev.stop_propagation()>
            <div class="apf-dropdown-header">
                <span class="apf-dropdown-title">"Create Portfolio"</span>
                <button class="apf-dropdown-close" aria-label="Close" on:click=move |_| close(())>"×"</button>
            </div>
            <div class="apf-dropdown-body">
                <div class="add-form apf-form">
                    <div class="pf-mode-tabs">
                        <button
                            type="button"
                            class=move || if bulk_mode.get() { "pf-mode-tab" } else { "pf-mode-tab active" }
                            on:click=move |_| set_bulk_mode.set(false)
                        >"Single"</button>
                        <button
                            type="button"
                            class=move || if bulk_mode.get() { "pf-mode-tab active" } else { "pf-mode-tab" }
                            on:click=move |_| set_bulk_mode.set(true)
                        >"Bulk list"</button>
                    </div>
                    {move || if bulk_mode.get() {
                        view! {
                            <label class="org-edit-label">"Portfolios — one per line (name | description)"</label>
                            <textarea
                                class="login-input apf-input"
                                rows="8"
                                placeholder={"Family vacation | Shared trips\nKids college fund\nEmergency fund"}
                                prop:value={move || bulk_text.get()}
                                on:input=move |ev| set_bulk_text.set(event_target_value(&ev))
                            ></textarea>
                            <div class="apf-bulk-count">
                                {move || format!("{} portfolios", parsed_bulk.get().len())}
                            </div>
                        }.into_any()
                    } else {
                        view! {
                            <label class="org-edit-label">"Title"</label>
                            <input
                                class="login-input apf-input"
                                type="text"
                                placeholder="Portfolio name"
                                prop:value={move || name.get()}
                                on:input=move |ev| name.set(event_target_value(&ev)) />
                            <label class="org-edit-label">"Subtitle / Description"</label>
                            <input
                                class="login-input apf-input"
                                type="text"
                                placeholder="Description (optional)"
                                prop:value={move || desc.get()}
                                on:input=move |ev| desc.set(event_target_value(&ev)) />
                            <label class="org-edit-label">"Image (optional)"</label>
                            <input
                                class="login-input apf-input apf-file-input"
                                type="file"
                                accept="image/*"
                                on:change=move |ev| read_image_as_data_url(&ev, move |url| image_url.set(Some(url))) />
                            {move || image_url.get().map(|url| view! {
                                <span class="asset-scan-thumb">
                                    <img src=url alt="Portfolio" />
                                    <button type="button" class="asset-scan-thumb-x"
                                        aria-label="Remove image"
                                        on:click=move |_| image_url.set(None)>"×"</button>
                                </span>
                            })}
                        }.into_any()
                    }}
                    <label class="org-edit-label">"Organization"</label>
                    <select
                        class="login-input apf-input"
                        prop:value={move || org_id.get()}
                        on:change=move |ev| {
                            let new_org = event_target_value(&ev);
                            org_id.set(new_org.clone());
                            if image_url.get().is_none() {
                                if let Ok(oid) = Uuid::parse_str(&new_org) {
                                    if let Some(org) = organization_store.get().organizations.iter().find(|o| o.id == oid) {
                                        if org.image_url.is_some() {
                                            image_url.set(org.image_url.clone());
                                        }
                                    }
                                }
                            }
                        }>
                        <option value="">"No organization"</option>
                        <For
                            each={move || organization_store.get().organizations.clone()}
                            key={|o| o.id}
                            children={move |o| view! {
                                <option value={o.id.to_string()}>{o.name.clone()}</option>
                            }}
                        />
                    </select>
                    <div class="apf-actions">
                        <button class="login-btn" type="button" on:click=create>"Create Portfolio"</button>
                        <button class="view-btn" type="button" on:click=move |_| close(())>"Cancel"</button>
                    </div>
                </div>
            </div>
        </div>
    }
}
