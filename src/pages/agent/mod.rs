pub mod agent_chat;
pub mod agent_controls;
pub mod agent_message;
pub mod agent_status;
pub mod page;

pub use page::AgentPage;

use crate::models::Asset;
use crate::pages::portfolios::{asset_type_specs, find_asset_in_store};
use crate::stores::AppStore;

#[derive(Clone, Debug, PartialEq)]
pub enum MessageRole {
    User,
    Agent,
}

#[derive(Clone, Debug)]
pub enum AttachmentKind {
    Image(String),
    Video(String),
    File(String),
}

#[derive(Clone, Debug)]
pub struct ChatMessage {
    pub _id: u32,
    pub role: MessageRole,
    pub text: String,
    pub attachments: Vec<AttachmentKind>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum AgentTab {
    Chat,
    Portfolios,
    Analytics,
    Documents,
    Calendar,
    Tasks,
}

impl AgentTab {
    pub(crate) fn label(&self) -> &'static str {
        match self {
            AgentTab::Chat => "💬 Chat",
            AgentTab::Portfolios => "🏢 Portfolios",
            AgentTab::Analytics => "📊 Analytics",
            AgentTab::Documents => "📄 Documents",
            AgentTab::Calendar => "📅 Calendar",
            AgentTab::Tasks => "✅ Tasks",
        }
    }

    pub(crate) fn placeholder(&self) -> &'static str {
        match self {
            AgentTab::Chat => "Ask anything about your business...",
            AgentTab::Portfolios => "Ask about your portfolios and assets...",
            AgentTab::Analytics => "Ask for reports, trends, P&L summaries...",
            AgentTab::Documents => "Ask to generate or find documents...",
            AgentTab::Calendar => "Ask about bookings and calendar events...",
            AgentTab::Tasks => "Ask to create tasks or manage your to-do list...",
        }
    }

    pub(crate) fn greeting(&self) -> &'static str {
        match self {
            AgentTab::Chat       => "Hello! I'm your Red AI assistant. How can I help you today?",
            AgentTab::Portfolios => "I can help you analyse portfolios, assets, and investment performance. What would you like to know?",
            AgentTab::Analytics  => "I can generate analytics, P&L reports, and trend summaries. What data are you looking for?",
            AgentTab::Documents  => "I can help find, summarise, or generate documents. What do you need?",
            AgentTab::Calendar   => "I can help with bookings, events, and scheduling. What can I assist with?",
            AgentTab::Tasks      => "I can help manage your tasks and to-do list. What would you like to track?",
        }
    }
}

pub(crate) fn make_greeting(tab: &AgentTab, _id: u32) -> ChatMessage {
    ChatMessage {
        _id,
        role: MessageRole::Agent,
        text: tab.greeting().to_string(),
        attachments: vec![],
    }
}

/// Structured overview of one asset — details, spec rows, and its
/// documentation inventory — generated locally so it works without an
/// external AI provider.
fn build_asset_overview(a: &Asset) -> String {
    let mut out = String::new();
    let subtype = a.asset_subtype.clone().unwrap_or_default();
    out.push_str(&format!("📋 Overview — {}\n", a.name));
    out.push_str(&format!(
        "Type: {}{}\n",
        a.asset_type.display_label(),
        if subtype.trim().is_empty() {
            String::new()
        } else {
            format!(" / {}", subtype)
        }
    ));
    if let Some(loc) = a.location.as_ref().filter(|l| !l.trim().is_empty()) {
        out.push_str(&format!("Location: {}\n", loc));
    }
    out.push_str(&format!(
        "Status: {} · Current value: ${:.2}\n",
        a.lifecycle_status.as_str(),
        a.current_value
    ));
    if let Some(d) = a.description.as_ref().filter(|d| !d.trim().is_empty()) {
        out.push_str(&format!("\nDescription:\n{}\n", d.trim()));
    }
    let specs: Vec<_> = asset_type_specs(a)
        .into_iter()
        .filter(|(_, _, v)| !v.trim().is_empty())
        .take(12)
        .collect();
    if !specs.is_empty() {
        out.push_str("\nKey specs:\n");
        for (_, label, v) in specs {
            out.push_str(&format!("- {}: {}\n", label, v));
        }
    }
    if a.documents.is_empty() {
        out.push_str("\nNo documents attached yet — upload files to build the documentation picture.\n");
    } else {
        out.push_str(&format!("\nDocumentation ({} file{}):\n", a.documents.len(), if a.documents.len() == 1 { "" } else { "s" }));
        for d in &a.documents {
            out.push_str(&format!("- {} ({})", d.name, d.file_type));
            if let Some(c) = d.content.as_ref().filter(|c| !c.trim().is_empty()) {
                let excerpt: String = c.split_whitespace().collect::<Vec<_>>().join(" ");
                let excerpt: String = excerpt.chars().take(160).collect();
                out.push_str(&format!(" — \"{}\"", excerpt));
            }
            out.push('\n');
        }
    }
    out
}

/// Detects "overview"/"summarise the documentation" style requests and
/// builds a structured overview of the resolved asset. The asset comes
/// from a name mentioned in the message first, then the store's selected
/// asset. Returns None for non-overview messages so normal replies apply.
pub(crate) fn agent_overview_reply(s: &AppStore, tab: &AgentTab, input: &str) -> Option<String> {
    if !matches!(tab, AgentTab::Chat | AgentTab::Documents) {
        return None;
    }
    let q = input.to_lowercase();
    let wants = [
        "overview", "summar", "summary", "document", "documentation", "docs",
        "report on", "tell me about", "describe ",
    ];
    if !wants.iter().any(|w| q.contains(w)) {
        return None;
    }

    // Name mentioned in the request wins; otherwise fall back to the
    // asset currently selected in the store.
    let mut found: Option<Asset> = None;
    'outer: for p in &s.portfolios {
        for a in p
            .assets
            .iter()
            .chain(p.asset_groups.iter().flat_map(|g| g.assets.iter()))
        {
            let n = a.name.to_lowercase();
            if n.len() > 2 && q.contains(&n) {
                found = Some(a.clone());
                break 'outer;
            }
        }
    }
    if found.is_none() {
        if let Some(id) = s.selected_asset_id {
            found = find_asset_in_store(s, id);
        }
    }

    match found {
        Some(a) => Some(build_asset_overview(&a)),
        None => {
            let mut names: Vec<String> = Vec::new();
            for p in &s.portfolios {
                for a in p
                    .assets
                    .iter()
                    .chain(p.asset_groups.iter().flat_map(|g| g.assets.iter()))
                {
                    if names.len() < 8 {
                        names.push(a.name.clone());
                    }
                }
            }
            Some(if names.is_empty() {
                "I can build an overview from an asset's details and documentation — add an asset first, then ask again.".to_string()
            } else {
                format!(
                    "Which asset should I overview? Name one (e.g. \"overview for {}\") or select it first.\n\nAssets:\n{}",
                    names[0],
                    names.iter().map(|n| format!("- {}", n)).collect::<Vec<_>>().join("\n")
                )
            })
        }
    }
}

pub(crate) fn simulate_agent_reply(
    tab: &AgentTab,
    input: &str,
    attachments: &[AttachmentKind],
) -> String {
    let input_lower = input.to_lowercase();
    if !attachments.is_empty() {
        let count = attachments.len();
        let kinds: Vec<&str> = attachments
            .iter()
            .map(|a| match a {
                AttachmentKind::Image(_) => "image",
                AttachmentKind::Video(_) => "video",
                AttachmentKind::File(_) => "file",
            })
            .collect();
        let kind_str = kinds.join(", ");
        return format!(
            "I've received {} attachment{} ({}). I can analyse these once connected to an AI provider. \
            For now, tell me more about what you'd like me to do with them.",
            count, if count == 1 { "" } else { "s" }, kind_str
        );
    }
    match tab {
        AgentTab::Chat => {
            if input_lower.contains("hello") || input_lower.contains("hi") {
                "Hello! How can I assist your business today?".to_string()
            } else if input_lower.contains("help") {
                "I can help with portfolios, analytics, documents, calendar events, and task management. \
                Use the tabs below to switch context, or just ask me anything here.".to_string()
            } else {
                format!("Got it: \"{}\". I'll process that once connected to your AI provider.", input)
            }
        }
        AgentTab::Portfolios => {
            if input_lower.contains("value") || input_lower.contains("worth") {
                "To get portfolio valuations, connect to your Red data source. \
                I'll summarise total value, P&L, and asset breakdown across all portfolios.".to_string()
            } else {
                format!("Portfolio query received: \"{}\". I'll analyse your assets when connected.", input)
            }
        }
        AgentTab::Analytics => {
            "I can generate P&L reports, trend charts, and forecasts. \
            Connect to your AI provider to get live analytics.".to_string()
        }
        AgentTab::Documents => {
            "I can draft, summarise, or locate documents. \
            Once connected to an AI provider I'll be able to generate PDFs and reports automatically.".to_string()
        }
        AgentTab::Calendar => {
            "I can list upcoming bookings, check for conflicts, and suggest scheduling optimisations. \
            Connect your AI provider to enable full calendar intelligence.".to_string()
        }
        AgentTab::Tasks => {
            format!("Task noted: \"{}\". I'll track this and remind you when due.", input)
        }
    }
}
