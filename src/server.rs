use crate::models::Portfolio;
use leptos::prelude::*;
use serde::{Deserialize, Serialize};

/// Nominatim/OpenStreetMap search result (subset of response fields).
#[cfg(feature = "ssr")]
#[derive(serde::Deserialize, Debug, Clone)]
struct NominatimResult {
    display_name: String,
}

#[server(OpenMapsAutocomplete, "/api", input = leptos::server_fn::codec::Json)]
pub async fn openmaps_autocomplete(query: String) -> Result<Vec<String>, ServerFnError> {
    #[cfg(feature = "ssr")]
    {
        if query.trim().len() < 3 {
            return Ok(Vec::new());
        }
        let client = reqwest::Client::new();
        let res = client
            .get("https://nominatim.openstreetmap.org/search")
            .query(&[("format", "json"), ("q", &query), ("limit", "5")])
            .header("User-Agent", "FarleyApp/0.1")
            .send()
            .await
            .map_err(|e| ServerFnError::new(e.to_string()))?;
        let text = res
            .text()
            .await
            .map_err(|e| ServerFnError::new(e.to_string()))?;
        let results: Vec<NominatimResult> =
            serde_json::from_str(&text).map_err(|e| ServerFnError::new(e.to_string()))?;
        Ok(results.into_iter().map(|r| r.display_name).collect())
    }
    #[cfg(not(feature = "ssr"))]
    {
        Err(ServerFnError::new(
            "OpenMaps autocomplete is only available on the server",
        ))
    }
}

#[server(SavePortfolio, "/api", input = leptos::server_fn::codec::Json)]
pub async fn save_portfolio(portfolio: Portfolio) -> Result<(), ServerFnError> {
    #[cfg(feature = "ssr")]
    {
        use crate::storage::portfolio_store;
        let store = portfolio_store();
        store
            .save_portfolio(&portfolio)
            .map_err(|e| ServerFnError::new(e.to_string()))?;
    }
    Ok(())
}

/// Delete a persisted portfolio from the server store.
#[server(DeletePortfolio, "/api", input = leptos::server_fn::codec::Json)]
pub async fn delete_portfolio(id: uuid::Uuid) -> Result<(), ServerFnError> {
    #[cfg(feature = "ssr")]
    {
        crate::storage::portfolio_store()
            .delete_portfolio(id)
            .map_err(|e| ServerFnError::new(e.to_string()))?;
        return Ok(());
    }
    #[cfg(not(feature = "ssr"))]
    {
        Err(ServerFnError::new(
            "Portfolio storage is only available on the server",
        ))
    }
}

/// Load every persisted portfolio (includes asset marketplace listings and
/// sales profiles stored in entity metadata).
#[server(GetPortfolios, "/api", input = leptos::server_fn::codec::Json)]
pub async fn get_portfolios() -> Result<Vec<Portfolio>, ServerFnError> {
    #[cfg(feature = "ssr")]
    {
        return Ok(crate::storage::portfolio_store().load_all_portfolios());
    }
    #[cfg(not(feature = "ssr"))]
    {
        Err(ServerFnError::new(
            "Portfolio storage is only available on the server",
        ))
    }
}

/// Persist the app channel list (marketplace/linking/booking channels).
#[server(SaveChannels, "/api", input = leptos::server_fn::codec::Json)]
pub async fn save_channels(
    channels: Vec<crate::models::Channel>,
) -> Result<(), ServerFnError> {
    #[cfg(feature = "ssr")]
    {
        crate::storage::portfolio_store()
            .save_channels(&channels)
            .map_err(|e| ServerFnError::new(e.to_string()))?;
        return Ok(());
    }
    #[cfg(not(feature = "ssr"))]
    {
        Err(ServerFnError::new(
            "Channel storage is only available on the server",
        ))
    }
}

/// Load the persisted channel list. `None` means channels were never saved.
#[server(GetChannels, "/api", input = leptos::server_fn::codec::Json)]
pub async fn get_channels() -> Result<Option<Vec<crate::models::Channel>>, ServerFnError> {
    #[cfg(feature = "ssr")]
    {
        return Ok(crate::storage::portfolio_store().load_channels());
    }
    #[cfg(not(feature = "ssr"))]
    {
        Err(ServerFnError::new(
            "Channel storage is only available on the server",
        ))
    }
}

/// Persist the organization store (organizations + org users) so org ids
/// stay stable and portfolio→org grouping survives reloads.
#[server(SaveOrganizations, "/api", input = leptos::server_fn::codec::Json)]
pub async fn save_organizations(
    store: crate::stores::OrganizationStore,
) -> Result<(), ServerFnError> {
    #[cfg(feature = "ssr")]
    {
        crate::storage::portfolio_store()
            .save_organization_store(&store)
            .map_err(|e| ServerFnError::new(e.to_string()))?;
        return Ok(());
    }
    #[cfg(not(feature = "ssr"))]
    {
        Err(ServerFnError::new(
            "Organization storage is only available on the server",
        ))
    }
}

/// Load the persisted organization store. `None` means it was never saved.
#[server(GetOrganizations, "/api", input = leptos::server_fn::codec::Json)]
pub async fn get_organizations(
) -> Result<Option<crate::stores::OrganizationStore>, ServerFnError> {
    #[cfg(feature = "ssr")]
    {
        return Ok(crate::storage::portfolio_store().load_organization_store());
    }
    #[cfg(not(feature = "ssr"))]
    {
        Err(ServerFnError::new(
            "Organization storage is only available on the server",
        ))
    }
}

/// Persist a messenger message: the server PQC-seals it (ML-KEM-1024 +
/// ML-DSA-65 + ChaCha20-Poly1305) into the designated local store.
#[server(SendSecureMessage, "/api", input = leptos::server_fn::codec::Json)]
pub async fn send_secure_message(message: crate::models::Message) -> Result<(), ServerFnError> {
    #[cfg(feature = "ssr")]
    {
        crate::storage::message_store()
            .save_message(&message)
            .map_err(|e| ServerFnError::new(e.to_string()))?;
        return Ok(());
    }
    #[cfg(not(feature = "ssr"))]
    {
        Err(ServerFnError::new(
            "Secure message storage is only available on the server",
        ))
    }
}

/// Load all messenger messages decrypted from the PQC-sealed store.
#[server(GetSecureMessages, "/api", input = leptos::server_fn::codec::Json)]
pub async fn get_secure_messages() -> Result<Vec<crate::models::Message>, ServerFnError> {
    #[cfg(feature = "ssr")]
    {
        return Ok(crate::storage::message_store().load_all_messages());
    }
    #[cfg(not(feature = "ssr"))]
    {
        Err(ServerFnError::new(
            "Secure message storage is only available on the server",
        ))
    }
}

/// Persist the messenger directory (contacts incl. group ids + requests),
/// PQC-sealed — keeps group threads matchable after restarts.
#[server(SaveMessengerState, "/api", input = leptos::server_fn::codec::Json)]
pub async fn save_messenger_state(
    state: crate::models::MessengerState,
) -> Result<(), ServerFnError> {
    #[cfg(feature = "ssr")]
    {
        crate::storage::message_store()
            .save_messenger_state(&state)
            .map_err(|e| ServerFnError::new(e.to_string()))?;
        return Ok(());
    }
    #[cfg(not(feature = "ssr"))]
    {
        Err(ServerFnError::new(
            "Secure message storage is only available on the server",
        ))
    }
}

/// Load the persisted messenger directory from the PQC-sealed store.
#[server(GetMessengerState, "/api", input = leptos::server_fn::codec::Json)]
pub async fn get_messenger_state() -> Result<Option<crate::models::MessengerState>, ServerFnError> {
    #[cfg(feature = "ssr")]
    {
        return Ok(crate::storage::message_store().load_messenger_state());
    }
    #[cfg(not(feature = "ssr"))]
    {
        Err(ServerFnError::new(
            "Secure message storage is only available on the server",
        ))
    }
}

// ─────────────────────────────────────────────────────
// MobileCLIP asset scan (clip-probe binary, server-side)
// ─────────────────────────────────────────────────────

/// One scored taxonomy match from a MobileCLIP scan.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AssetScanMatch {
    pub label: String,
    /// `AssetType` variant name (e.g. "Jewelry") — feeds `AssetType::from_input`.
    pub asset_type: String,
    pub asset_subtype: Option<String>,
    pub probability: f32,
    pub prompt: String,
}

/// Structured result of scanning an asset photo with MobileCLIP + OCR.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct AssetScanResult {
    pub asset_type: String,
    pub asset_subtype: Option<String>,
    pub confidence: f32,
    pub suggested_name: String,
    pub suggested_description: String,
    pub suggested_tags: Vec<String>,
    pub matches: Vec<AssetScanMatch>,
    pub ocr_lines: Vec<String>,
    pub serial_candidates: Vec<String>,
    pub brands: Vec<String>,
}

/// Run the clip-probe binary and return its stdout. The probe resolves its
/// ONNX models relative to its working directory, so `dir` must be the
/// clip-probe crate root.
#[cfg(feature = "ssr")]
fn run_clip_probe(bin: &str, dir: &std::path::Path, image: &std::path::Path) -> Result<String, String> {
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    let mut child = Command::new(bin)
        .arg("scan")
        .arg(image)
        .current_dir(dir)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("failed to start clip-probe at {bin}: {e}"))?;

    // First run loads the ONNX models; allow generous headroom, then kill.
    let deadline = Instant::now() + Duration::from_secs(120);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) => {
                if Instant::now() > deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err("clip-probe timed out".to_string());
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(e) => return Err(format!("clip-probe wait failed: {e}")),
        }
    }
    let out = child
        .wait_with_output()
        .map_err(|e| format!("clip-probe output failed: {e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(format!("clip-probe failed: {}", err.trim()));
    }
    String::from_utf8(out.stdout).map_err(|e| format!("clip-probe output not utf8: {e}"))
}

/// Scan an asset photo with MobileCLIP (vision) + OCR and return suggested
/// asset fields. Input is the image as a `data:` URL (as produced by the
/// browser FileReader). Requires the clip-probe binary built under
/// `crates/clip-probe/target/release/` — override with `RED_CLIP_PROBE_BIN`
/// and `RED_CLIP_PROBE_DIR` env vars.
#[server(ScanAssetImage, "/api", input = leptos::server_fn::codec::Json)]
pub async fn scan_asset_image(image_data_url: String) -> Result<AssetScanResult, ServerFnError> {
    #[cfg(feature = "ssr")]
    {
        use base64::Engine as _;

        let b64 = image_data_url
            .strip_prefix("data:")
            .and_then(|s| s.split_once(','))
            .map(|(_, b64)| b64)
            .ok_or_else(|| ServerFnError::new("expected a data: URL image"))?;
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(b64)
            .map_err(|e| ServerFnError::new(format!("invalid image data: {e}")))?;

        // The `image` crate sniffs content, so the extension is cosmetic.
        let tmp = std::env::temp_dir().join(format!("red_scan_{}.jpg", uuid::Uuid::new_v4()));
        std::fs::write(&tmp, &bytes)
            .map_err(|e| ServerFnError::new(format!("cannot stage image: {e}")))?;

        let probe_dir = std::env::var("RED_CLIP_PROBE_DIR").unwrap_or_else(|_| {
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("crates/clip-probe")
                .to_string_lossy()
                .to_string()
        });
        let probe_bin = std::env::var("RED_CLIP_PROBE_BIN").unwrap_or_else(|_| {
            std::path::Path::new(&probe_dir)
                .join("target/release/clip-probe")
                .to_string_lossy()
                .to_string()
        });

        let bin = probe_bin.clone();
        let dir = std::path::PathBuf::from(probe_dir);
        let img = tmp.clone();
        let result = tokio::task::spawn_blocking(move || run_clip_probe(&bin, &dir, &img))
            .await
            .map_err(|e| ServerFnError::new(format!("scan task failed: {e}")));
        let _ = std::fs::remove_file(&tmp);

        let stdout = result.map_err(ServerFnError::new)?.map_err(ServerFnError::new)?;
        let parsed: AssetScanResult = serde_json::from_str(&stdout)
            .map_err(|e| ServerFnError::new(format!("unreadable scan output: {e}")))?;
        return Ok(parsed);
    }
    #[cfg(not(feature = "ssr"))]
    {
        Err(ServerFnError::new(
            "Asset scanning is only available on the server",
        ))
    }
}

#[server(ConvertImagesToPdf, "/api", input = leptos::server_fn::codec::Json)]
pub async fn convert_images_to_pdf(images: Vec<Vec<u8>>) -> Result<Vec<u8>, ServerFnError> {
    #[cfg(feature = "ssr")]
    {
        use printpdf::{
            image_types::RawImage, ops::Op, units::Mm, xobject::XObjectTransform, PdfDocument,
            PdfPage, PdfSaveOptions, PdfWarnMsg, XObjectId,
        };

        let mut pdf = PdfDocument::new("CamScan Document");
        let mut page_specs: Vec<(XObjectId, usize, usize)> = Vec::new();
        let mut pages: Vec<PdfPage> = Vec::new();

        for (idx, img_bytes) in images.iter().enumerate() {
            let mut warnings: Vec<PdfWarnMsg> = Vec::new();
            let raw_image = match RawImage::decode_from_bytes_async(img_bytes, &mut warnings).await
            {
                Ok(img) => img,
                Err(e) => {
                    return Err(ServerFnError::new(format!(
                        "Failed to decode image {}: {}",
                        idx, e
                    )));
                }
            };
            let xobj_id = pdf.add_image(&raw_image);
            page_specs.push((xobj_id, raw_image.width, raw_image.height));
        }

        let page_w = Mm(210.0);
        let page_h = Mm(297.0);

        for (xobj_id, img_w, img_h) in page_specs {
            let img_w_mm = Mm(img_w as f32 * 25.4 / 300.0);
            let img_h_mm = Mm(img_h as f32 * 25.4 / 300.0);
            let scale = if img_w_mm.0 > page_w.0 || img_h_mm.0 > page_h.0 {
                let sx = page_w.0 / img_w_mm.0;
                let sy = page_h.0 / img_h_mm.0;
                sx.min(sy) * 0.9
            } else {
                1.0
            };
            let final_w = img_w_mm.0 * scale;
            let final_h = img_h_mm.0 * scale;
            let offset_x = (page_w.0 - final_w) / 2.0;
            let offset_y = (page_h.0 - final_h) / 2.0;

            let transform = XObjectTransform {
                translate_x: Some(printpdf::units::Pt(offset_x * 2.83465)),
                translate_y: Some(printpdf::units::Pt(offset_y * 2.83465)),
                scale_x: Some(scale),
                scale_y: Some(scale),
                rotate: None,
                dpi: Some(300.0),
            };

            let ops = vec![Op::UseXobject {
                id: xobj_id,
                transform,
            }];
            let pdf_page = PdfPage::new(page_w, page_h, ops);
            pages.push(pdf_page);
        }

        pdf.with_pages(pages);

        let save_opts = PdfSaveOptions::default();
        let mut warnings: Vec<PdfWarnMsg> = Vec::new();
        let pdf_bytes = pdf.save(&save_opts, &mut warnings);
        Ok(pdf_bytes)
    }
    #[cfg(not(feature = "ssr"))]
    {
        Err(ServerFnError::new(
            "PDF conversion is only available on the server",
        ))
    }
}
