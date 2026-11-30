use crate::pages::{
    AddTeamMemberPage, AgentPage, CalendarPage, HistoryPage, MarketplacePage, NetworkingPage,
    OrganizationPage, OverviewPage, PortfoliosPage, ReportingPage, SettingsPage,
    TransactionsPage,
};
use crate::stores::{
    create_action, use_app_store, use_notification_store, use_organization_store,
    use_ui_store, use_undo_redo_store,
};
use crate::types::{ActionType, TabType};
use leptos::prelude::*;

#[derive(Clone)]
struct TabListItem {
    tab_type: TabType,
    title: &'static str,
}

/// Per-tab edit mode signal provided as context to child pages.
#[derive(Clone, Copy)]
pub struct TabEditMode(pub Signal<bool>);

pub fn use_tab_edit_mode() -> Signal<bool> {
    use_context::<TabEditMode>()
        .map(|c| c.0)
        .unwrap_or_else(|| Signal::derive(move || false))
}

fn use_tab_toggle(tab_type: TabType) -> Callback<()> {
    let app_store = use_app_store();
    let ui_store = use_ui_store();
    let undo_store = use_undo_redo_store();
    let notification_store = use_notification_store();
    let tab_type_for_scroll = tab_type.clone();
    Callback::new(move |_| {
        let current_tab = tab_type.clone();
        let (user_id, user_name, user_role, org_id, already_expanded) = app_store.with(|store| {
            (
                store.current_user.id,
                store.current_user.name.clone(),
                format!("{:?}", store.current_user.role),
                store.current_user.organization_id,
                store.is_tab_expanded(&current_tab),
            )
        });

        if already_expanded {
            let tab_id = format!("tab-content-{:?}", tab_type_for_scroll).to_lowercase();
            if let Some(window) = web_sys::window() {
                if let Some(document) = window.document() {
                    if let Some(el) = document.get_element_by_id(&tab_id) {
                        scroll_el_and_children_to_top(&el);
                    }
                }
            }
            ui_store.update(|ui| ui.close_tabs_drawer());
            return;
        }

        // Clear notifications targeting this tab so the badge disappears on open
        notification_store.update(|s| s.clear_notifications_for_tab(&current_tab));

        app_store.update(|store| {
            let prev_tab = store.active_tabs.first().cloned();
            let action = create_action(
                ActionType::View,
                "Tab",
                &format!("Opened {:?} tab", current_tab),
                user_id,
                &user_name,
                &user_role,
                org_id,
                None,
            );
            let action = action.with_navigation(
                prev_tab.map(|t| t.as_str().to_string()).unwrap_or_default(),
                current_tab.as_str().to_string(),
            );
            undo_store.update(|u| u.record_action(action));
            store.expand_tab(current_tab);
        });
        ui_store.update(|ui| ui.close_tabs_drawer());
    })
}

fn scroll_el_and_children_to_top(el: &web_sys::Element) {
    use wasm_bindgen::JsCast;
    if let Ok(node) = el.clone().dyn_into::<web_sys::HtmlElement>() {
        node.set_scroll_top(0);
    }
    let children = el.children();
    for i in 0..children.length() {
        if let Some(child) = children.item(i) {
            scroll_el_and_children_to_top(&child);
        }
    }
}

fn render_tab_page(tab_type: TabType) -> impl IntoView {
    match tab_type {
        TabType::Overview => view! { <OverviewPage /> }.into_any(),
        TabType::Portfolios => view! { <PortfoliosPage /> }.into_any(),
        TabType::Marketplace => view! { <MarketplacePage /> }.into_any(),
        TabType::Networking => view! { <NetworkingPage /> }.into_any(),
        TabType::NetworkingAddMember => view! { <AddTeamMemberPage /> }.into_any(),
        TabType::Organization => view! { <OrganizationPage /> }.into_any(),
        TabType::Reporting => view! { <ReportingPage /> }.into_any(),
        TabType::Calendar => view! { <CalendarPage /> }.into_any(),
        TabType::Transactions => view! { <TransactionsPage /> }.into_any(),
        TabType::History => view! { <HistoryPage /> }.into_any(),
        TabType::Settings => view! { <SettingsPage /> }.into_any(),
        TabType::Agent => view! { <AgentPage /> }.into_any(),
    }
}

#[component]
fn TabItem(tab_type: TabType, title: &'static str) -> impl IntoView {
    let app_store = use_app_store();
    let organization_store = use_organization_store();
    let notification_store = use_notification_store();
    let on_toggle = use_tab_toggle(tab_type.clone());
    let tab_type_class = tab_type.clone();
    let tab_type_badge = tab_type.clone();

    view! {
        <div class="tab-item" class:expanded=move || app_store.with(|s| s.is_tab_expanded(&tab_type_class))>
            <div class="tab-header" on:click=move |_| on_toggle.run(())>
                <span class="tab-title">{title}</span>
                {move || {
                    // Same visibility rules as the navbar badge/drawer — a
                    // notification whose linked entity is gone or belongs to
                    // an org the user can't view must not leave a phantom count.
                    let count = app_store.with(|app| {
                        organization_store.with(|org| {
                            notification_store.with(|s| {
                                s.notifications
                                    .iter()
                                    .filter(|n| {
                                        n.target_tab.as_ref() == Some(&tab_type_badge)
                                            && app.notification_is_visible(n, org)
                                    })
                                    .count()
                            })
                        })
                    });
                    if count > 0 {
                        view! { <span class="tab-notif-badge">{count}</span> }.into_any()
                    } else {
                        ().into_any()
                    }
                }}
            </div>
        </div>
    }
}

#[component]
fn TabContent(tab_type: TabType) -> impl IntoView {
    let app_store = use_app_store();
    let tab_type_for_edit = tab_type.clone();
    let edit_mode = Signal::derive(move || app_store.with(|s| s.is_tab_edit_mode(&tab_type_for_edit)));
    provide_context(TabEditMode(edit_mode));

    let tab_id = format!("tab-content-{:?}", tab_type).to_lowercase();

    view! {
        <div class="tab-content" id=tab_id on:click=|ev| ev.stop_propagation()>
            {render_tab_page(tab_type)}
        </div>
    }
}

#[component]
pub fn TabList() -> impl IntoView {
    let ui_store = use_ui_store();

    let tab_items = move || {
        let mut items = vec![
            TabListItem {
                tab_type: TabType::Overview,
                title: "Overview",
            },
            TabListItem {
                tab_type: TabType::Portfolios,
                title: "Portfolios",
            },
            TabListItem {
                tab_type: TabType::Marketplace,
                title: "Marketplace",
            },
            TabListItem {
                tab_type: TabType::Networking,
                title: "Networking",
            },
            TabListItem {
                tab_type: TabType::Organization,
                title: "Organization",
            },
            TabListItem {
                tab_type: TabType::Reporting,
                title: "Reporting",
            },
            TabListItem {
                tab_type: TabType::Calendar,
                title: "Calendar",
            },
            TabListItem {
                tab_type: TabType::Transactions,
                title: "Transactions",
            },
            TabListItem {
                tab_type: TabType::History,
                title: "History",
            },
            TabListItem {
                tab_type: TabType::Settings,
                title: "Settings",
            },
            TabListItem {
                tab_type: TabType::Agent,
                title: "Agent",
            },
        ];
        if ui_store.with(|s| s.networking_add_member_open) {
            items.push(TabListItem {
                tab_type: TabType::NetworkingAddMember,
                title: "Add Team",
            });
        }
        items
    };

    let app_store = use_app_store();

    view! {
        <div class="tab-list">
            {move || {
                let items = tab_items();
                view! {
                    <For
                        each=move || items.clone()
                        key=|item| item.tab_type.clone()
                        children=move |item| {
                            view! {
                                <TabItem tab_type=item.tab_type title=item.title />
                            }.into_any()
                        }
                    />
                }.into_any()
            }}
            {move || {
                let (pids, aids) = app_store.with(|s| {
                    (s.pinned_portfolio_ids.clone(), s.pinned_asset_ids.clone())
                });
                if pids.is_empty() && aids.is_empty() {
                    ().into_any()
                } else {
                    view! {
                        <div class="tab-pinned-section">
                            <div class="tab-pinned-title">"Pinned"</div>
                            <For
                                each=move || app_store.with(|s| s.pinned_portfolio_ids.clone())
                                key=|id| *id
                                children=move |id| {
                                    let name = app_store.with(|s| s.get_portfolio(id)
                                        .map(|p| p.name.clone())
                                        .unwrap_or_else(|| "Unknown Portfolio".to_string()));
                                    view! {
                                        <div
                                            class="tab-pinned-item"
                                            on:click=move |_| app_store.update(|s| s.open_pinned_portfolio(id))
                                        >
                                            <span class="tab-pinned-icon">"📁"</span>
                                            <span class="tab-pinned-name">{name}</span>
                                        </div>
                                    }.into_any()
                                }
                            />
                            <For
                                each=move || app_store.with(|s| s.pinned_asset_ids.clone())
                                key=|id| *id
                                children=move |id| {
                                    let name = app_store.with(|s| s.portfolios
                                        .iter()
                                        .flat_map(|p| p.get_all_assets())
                                        .find(|a| a.id == id)
                                        .map(|a| a.name.clone())
                                        .unwrap_or_else(|| "Unknown Asset".to_string()));
                                    view! {
                                        <div
                                            class="tab-pinned-item"
                                            on:click=move |_| app_store.update(|s| s.open_pinned_asset(id))
                                        >
                                            <span class="tab-pinned-icon">"📦"</span>
                                            <span class="tab-pinned-name">{name}</span>
                                        </div>
                                    }.into_any()
                                }
                            />
                        </div>
                    }.into_any()
                }
            }}
        </div>
    }
}

#[component]
pub fn TabsContainer() -> impl IntoView {
    let app_store = use_app_store();

    // Only re-render tab content when the active tab list actually changes;
    // otherwise every app_store update would remount pages and reset their
    // local UI state (e.g. expanded organization dropdowns in PortfoliosPage).
    let active_tabs = Memo::new(move |_| app_store.with(|s| s.active_tabs.clone()));

    view! {
        <div class="tabs-container">
            <div class="tabs-viewport">
                {move || {
                    let tabs = active_tabs.get();
                    if tabs.is_empty() {
                        ().into_any()
                    } else {
                        view! {
                            <For
                                each=move || active_tabs.get().clone()
                                key=|tab| tab.clone()
                                children=move |tab| view! { <TabContent tab_type=tab /> }.into_any()
                            />
                        }.into_any()
                    }
                }}
            </div>
        </div>
    }
}
