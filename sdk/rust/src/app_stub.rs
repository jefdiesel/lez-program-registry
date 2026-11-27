//! Deterministic zero-JS static stub HTML generator for `lns://<name>` (PLAN-APP-REGISTRY-v2 §6).
//!
//! Produces a self-contained ~4–6 KB HTML5 page (hard cap 16 KB) with inline CSS only, strict
//! Content-Security-Policy, zero JavaScript, zero external requests, strict HTML entity escaping,
//! an explicit **App** link back to the deterministic registry entry address, and a prominent
//! Held-in-Trust banner when listed in trust for a developer.

use lezreg_types::AccountId;

use crate::{
    app_descriptor::{AppDescriptor, clean_inline_text, is_iso_date, is_safe_https_url, shell_quote},
    error::{Error, Result},
    lns,
};

/// Hard uncompressed byte limit for a generated stub page.
pub const MAX_STUB_HTML_BYTES: usize = 16 * 1024;
/// Target uncompressed byte range for typical apps (4–6 KB).
pub const TARGET_STUB_MIN_BYTES: usize = 4 * 1024;
pub const TARGET_STUB_MAX_BYTES: usize = 8 * 1024;
/// The apps directory page; a stub's "App" link is `<this>#<entry address>`. Absolute, because the
/// stub is served on `<name>.nameswallet.app`, where a root-relative `/apps` would not exist.
pub const DIRECTORY_APPS_URL: &str = "https://nameswallet.app/apps/";
/// Where a developer claims a held-in-trust name or asks for a listing to be removed.
pub const CLAIM_ISSUE_URL: &str =
    "https://github.com/jefdiesel/lez-program-registry/issues/new?template=claim-app.yml";

/// The one gate for writing a "Verified" stub (N2/N4), shared by `lezreg stub` and the Basecamp
/// module: `v` must be verified and bound to exactly the entry at `address` (its module and
/// descriptor hash, on chain now), `descriptor` must be the descriptor that check was bound with
/// (read from the entry, never a caller's), and `lns_name` the name the check verified. A
/// program's IDL with no descriptor (`checked` is `None`) gives no verified stub.
pub fn verified_stub_allowed(
    v: &crate::app_verify::VerificationResult,
    address: &AccountId,
    entry: &lezreg_types::Entry,
    checked: Option<&AppDescriptor>,
    descriptor: &AppDescriptor,
    lns_name: &str,
) -> std::result::Result<(), String> {
    if !v.is_verified_for(address, entry) {
        return Err(format!("the three checks for {address} say {}, about {}", v.verdict.status(), match &v.binding {
            Some(b) if b.matches(address, entry) => "this entry".to_owned(),
            Some(b) => format!("another entry or descriptor ({})", b.entry),
            None => "no entry".to_owned(),
        }));
    }
    let Some(checked) = checked else {
        return Err("the entry holds no app descriptor: a verified stub shows only a checked descriptor".into());
    };
    if checked != descriptor || descriptor.module != entry.name {
        return Err("the stub's descriptor is not the one the entry holds and the check read".into());
    }
    let name = lns::parse_name(lns_name).map_err(|e| format!("lns_name: {e}"))?;
    if v.publisher.as_deref() != Some(name.as_str()) {
        return Err(format!(
            "the check verified lns:{}, not lns:{name}",
            v.publisher.as_deref().map(crate::text::shown).unwrap_or_default()
        ));
    }
    Ok(())
}

/// Honest dated status badge displayed in the stub header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StubStatus {
    Verified,
    ListedHeldInTrust,
    Listed,
}

/// Inputs to [`generate_stub_html`].
#[derive(Debug, Clone)]
pub struct StubInput<'a> {
    pub descriptor: &'a AppDescriptor,
    pub entry_address: &'a AccountId,
    pub lns_name: &'a str,
    pub status: StubStatus,
    /// ISO date `YYYY-MM-DD`.
    pub date: &'a str,
    /// Optional override for the trustee/steward label in the Held-in-Trust banner.
    pub trust_holder: Option<&'a str>,
}

/// Cleans unsafe/control/bidi characters and applies strict HTML entity escaping.
#[must_use]
pub fn escape_html(raw: &str) -> String {
    let cleaned = clean_inline_text(raw);
    let mut out = String::with_capacity(cleaned.len() + 16);
    for c in cleaned.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(c),
        }
    }
    out
}

/// Validates and formats a safe `https://` anchor; if invalid, returns escaped plain text.
fn safe_https_link(url: &str, label: &str) -> String {
    let esc_label = escape_html(label);
    if is_safe_https_url(url) {
        let esc_url = escape_html(url);
        format!(r#"<a href="{esc_url}" rel="noopener noreferrer">{esc_label}</a>"#)
    } else {
        esc_label
    }
}

const STUB_CSS: &str = concat!(
    ":root{color-scheme:light dark;--bg:#f8f9fb;--fg:#151922;--m:#556070;--c:#fff;--b:#d8dee9;--a:#1d4ed8;--ok:#15803d;--okb:#dcfce7;--w:#92400e;--wb:#fef3c7;--cd:#f1f5f9}",
    "@media(prefers-color-scheme:dark){:root{--bg:#0f131a;--fg:#e6ebf5;--m:#9aa5b8;--c:#171d27;--b:#283141;--a:#60a5fa;--ok:#4ade80;--okb:#132a1c;--w:#fbbf24;--wb:#2d210b;--cd:#1e2633}}",
    "*{box-sizing:border-box}body{margin:0;padding:18px 14px 32px;font:15px/1.5 system-ui,sans-serif;background:var(--bg);color:var(--fg)}",
    "main{max-width:760px;margin:0 auto}header,section,aside,footer{background:var(--c);border:1px solid var(--b);border-radius:10px;padding:14px 16px;margin:0 0 12px}",
    ".trust{background:var(--wb);border-color:var(--w)}.trust strong{color:var(--w)}h1{margin:0 0 6px;font-size:1.45rem}h2{margin:0 0 8px;font-size:1.05rem}",
    ".meta,.app-link{display:flex;flex-wrap:wrap;gap:8px;align-items:center}.meta{margin:6px 0 10px;font-size:.9rem;color:var(--m)}",
    ".app-link{padding:9px 11px;border-radius:8px;background:var(--cd);border:1px solid var(--b)}",
    ".badge{padding:2px 9px;border-radius:999px;font-size:.82rem;font-weight:600;border:1px solid var(--b)}",
    ".b-ok{background:var(--okb);color:var(--ok);border-color:var(--ok)}.b-trust{background:var(--wb);color:var(--w);border-color:var(--w)}.b-list{background:var(--cd);color:var(--m)}",
    ".btn{padding:4px 10px;border-radius:6px;background:var(--a);color:#fff;text-decoration:none;font-weight:600;font-size:.88rem}",
    ".btn-s{background:0 0;color:var(--a);border:1px solid var(--a)}a{color:var(--a);word-break:break-word}",
    "code,pre{font:13px/1.4 ui-monospace,monospace;background:var(--cd);border-radius:4px}code{padding:1px 4px;word-break:break-all}",
    "pre{padding:9px 11px;overflow-x:auto;margin:6px 0;border:1px solid var(--b)}dl{display:grid;grid-template-columns:125px 1fr;gap:5px 10px;margin:0}",
    "dt{color:var(--m);font-weight:600}dd{margin:0;word-break:break-word}table{width:100%;border-collapse:collapse;font-size:.84rem;margin-top:6px}",
    "th,td{text-align:left;padding:6px;border-top:1px solid var(--b);vertical-align:top;word-break:break-all}th{color:var(--m);border-top:0}",
    "ol{margin:6px 0 0;padding-left:20px}footer{font-size:.84rem;color:var(--m);text-align:center}"
);

/// Generates the deterministic static stub HTML5 page for `lns://<name>`.
pub fn generate_stub_html(input: &StubInput<'_>) -> Result<String> {
    input.descriptor.validate()?;
    let lns_name = lns::parse_name(input.lns_name)
        .map_err(|e| Error::Invalid(format!("stub lns_name: {e}")))?;
    if !is_iso_date(input.date) {
        return Err(Error::Invalid(format!(
            "stub date must be YYYY-MM-DD (got \"{}\")",
            crate::text::shown(input.date)
        )));
    }

    let d = input.descriptor;
    let entry_b58 = input.entry_address.to_base58();
    let esc_title = escape_html(&d.title);
    let esc_module = escape_html(&d.module);
    let esc_name = escape_html(&lns_name);
    let esc_date = escape_html(input.date);
    let esc_entry = escape_html(&entry_b58);
    // `lezreg show` takes a program id or a registry name, never an entry address: the module is
    // the entry's registry name (H3 binds them), so this lists the entry shown beside it.
    let esc_show = escape_html(&format!("lezreg show {}", shell_quote(&d.module)));

    let is_trust = input.status == StubStatus::ListedHeldInTrust
        || d.trust.as_ref().is_some_and(|t| t.in_trust);
    // A name held in trust vouches for no files: a stub can't say both (M5).
    if input.status == StubStatus::Verified && is_trust {
        return Err(Error::Invalid(
            "a held-in-trust listing can't be marked verified".into(),
        ));
    }

    let (badge_class, badge_text) = match input.status {
        StubStatus::Verified => ("b-ok", format!("Verified on {esc_date}")),
        StubStatus::ListedHeldInTrust => (
            "b-trust",
            format!("Listed (held in trust) on {esc_date} &mdash; Basecamp re-checks live"),
        ),
        StubStatus::Listed => (
            "b-list",
            format!("Listed on {esc_date} &mdash; Basecamp re-checks live"),
        ),
    };

    let mut html = String::with_capacity(5120);
    html.push_str("<!DOCTYPE html><html lang=\"en\"><head><meta charset=\"utf-8\">");
    html.push_str("<meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">");
    html.push_str("<meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'\">");
    html.push_str("<meta name=\"referrer\" content=\"no-referrer\">");
    html.push_str(&format!("<title>{esc_title} &middot; lns://{esc_name}</title>"));
    html.push_str("<style>");
    html.push_str(STUB_CSS);
    html.push_str("</style></head><body><main>");

    // 1. Held-in-Trust banner (shown only on held-in-trust listings)
    if is_trust {
        let holder = input
            .trust_holder
            .or_else(|| d.trust.as_ref().and_then(|t| t.holder.as_deref()))
            .unwrap_or("the Directory Trust Account");
        let esc_holder = escape_html(holder);
        let claim_target = d
            .trust
            .as_ref()
            .and_then(|t| t.claim_repo.as_deref())
            .or(d.repo.as_deref())
            .map(escape_html)
            .unwrap_or_else(|| esc_module.clone());
        html.push_str("<aside class=\"trust\" role=\"note\"><strong>Held in trust:</strong> ");
        html.push_str(&format!(
            "<code>lns://{esc_name}</code> is registered and held in trust by {esc_holder} for the developer of <code>{claim_target}</code>. "
        ));
        html.push_str("This is a community listing, <strong>not</strong> a developer vouch (no <code>app.");
        html.push_str(&esc_module);
        html.push_str("</code> record is set). Free transfer or instant release: <a href=\"#claim\">Claim or remove this name</a>.</aside>");
    }

    // 2. Header + deterministic App link to registry entry
    html.push_str("<header>");
    html.push_str(&format!("<h1>{esc_title}</h1>"));
    html.push_str("<div class=\"meta\">");
    html.push_str(&format!("<span>Module: <code>{esc_module}</code></span>"));
    html.push_str(&format!("<span>Name: <code>lns://{esc_name}</code></span>"));
    html.push_str(&format!("<span class=\"badge {badge_class}\">{badge_text}</span>"));
    html.push_str("</div>");
    html.push_str("<div class=\"app-link\">");
    html.push_str(&format!(
        "<a class=\"btn\" href=\"{DIRECTORY_APPS_URL}#{esc_entry}\">App</a>"
    ));
    html.push_str(&format!(
        "<a class=\"btn btn-s\" href=\"basecamp://registry/entry/{esc_entry}\">Open in Basecamp</a>"
    ));
    html.push_str(&format!(
        "<span>Entry: <code>{esc_entry}</code> &middot; <code>{esc_show}</code></span>"
    ));
    html.push_str("</div></header>");

    // 3. About
    html.push_str("<section id=\"about\"><h2>About</h2>");
    if !d.description.is_empty() {
        html.push_str(&format!("<p>{}</p>", escape_html(&d.description)));
    }
    html.push_str("<dl>");
    if let Some(dev) = &d.developer {
        html.push_str(&format!("<dt>Developer</dt><dd>{}</dd>", escape_html(dev)));
    }
    if let Some(p) = &d.platforms {
        if !p.is_empty() {
            html.push_str(&format!("<dt>Platforms</dt><dd>{}</dd>", escape_html(p)));
        }
    }
    if !d.needs.is_empty() {
        let joined = d
            .needs
            .iter()
            .map(|n| format!("<code>{}</code>", escape_html(n)))
            .collect::<Vec<_>>()
            .join(", ");
        html.push_str(&format!("<dt>Dependencies</dt><dd>{joined}</dd>"));
    }
    if !d.programs.is_empty() {
        let progs = d
            .programs
            .iter()
            .map(|p| format!("<code>{}</code>", escape_html(&p.to_base58())))
            .collect::<Vec<_>>()
            .join(", ");
        html.push_str(&format!("<dt>LEZ programs</dt><dd>{progs}</dd>"));
    }
    if let Some(note) = &d.note {
        if !note.is_empty() {
            html.push_str(&format!("<dt>Notes</dt><dd>{}</dd>", escape_html(note)));
        }
    }
    html.push_str("</dl></section>");

    // 4. Source & Catalog
    html.push_str("<section id=\"source\"><h2>Source &amp; Catalog</h2><dl>");
    if let Some(repo) = &d.repo {
        html.push_str(&format!(
            "<dt>Repository</dt><dd>{}</dd>",
            safe_https_link(repo, repo)
        ));
    } else {
        html.push_str("<dt>Repository</dt><dd>Not specified</dd>");
    }
    if let Some(cat) = &d.catalog {
        html.push_str(&format!(
            "<dt>Basecamp catalog</dt><dd>{}</dd>",
            safe_https_link(cat, cat)
        ));
    }
    html.push_str("</dl></section>");

    // 5. Release & Verification Hashes
    html.push_str("<section id=\"release\"><h2>Release &amp; Verification Hashes</h2>");
    if let Some(rel) = &d.release {
        let esc_ver = escape_html(&rel.version);
        html.push_str(&format!("<p>Version <code>{esc_ver}</code>"));
        if let Some(page) = &rel.page {
            html.push_str(&format!(" &middot; {}", safe_https_link(page, "Release page")));
        }
        html.push_str("</p><table><thead><tr><th>File</th><th>SHA-256 &amp; Merkle Root</th></tr></thead><tbody>");
        for f in &rel.files {
            let esc_file = escape_html(&f.file);
            let sha = hex::encode(f.sha256);
            let root = hex::encode(f.root);
            html.push_str(&format!(
                "<tr><td><code>{esc_file}</code></td><td>sha256: <code>{sha}</code><br>root: <code>{root}</code>"
            ));
            if let Some(m) = f.manifest {
                html.push_str(&format!("<br>manifest: <code>{}</code>", hex::encode(m)));
            }
            if let Some(c) = &f.cid {
                html.push_str(&format!("<br>cid: <code>{}</code>", escape_html(c)));
            }
            html.push_str("</td></tr>");
        }
        html.push_str("</tbody></table>");
    } else {
        html.push_str("<p><strong>No release yet &mdash; build from source.</strong> No packaged <code>.lgx</code> files are published for this listing yet; follow the repository instructions to build locally.</p>");
    }
    html.push_str("</section>");

    // 6. Install & Claim Steps
    html.push_str("<section id=\"install\"><h2>Install &amp; Verify</h2>");
    match (&d.release, input.status) {
        (Some(_), StubStatus::Verified) => {
            html.push_str("<p>Open this entry in Logos Basecamp to verify the LNS record, repository <code>metadata.json</code>, and release package hashes locally before installing.</p>");
            html.push_str(&format!(
                "<pre>{esc_show}\nlezreg app verify &lt;downloaded.lgx&gt;\nlezreg app get {esc_name} {esc_module} -o {esc_module}.lgx</pre>"
            ));
        }
        (Some(rel), _) => {
            // A listing has no `app.<module>` record, so `lezreg app get` cannot fetch it: the
            // files come from the developer's own release page and are checked by hash.
            let files = rel
                .files
                .iter()
                // Quoted for the shell, then escaped for HTML (H2).
                .map(|f| escape_html(&shell_quote(&f.file)))
                .collect::<Vec<_>>()
                .join(" ");
            html.push_str("<p>Download the files only from the developer&rsquo;s release page above. Check each download (its SHA-256 must match the table), then install them in Basecamp in the order listed.</p>");
            html.push_str(&format!("<pre>shasum -a 256 {files}\n{esc_show}</pre>"));
        }
        (None, _) => {
            html.push_str("<p>No release file to install yet: build it from the developer&rsquo;s repository, following its instructions.</p>");
            html.push_str(&format!("<pre>{esc_show}</pre>"));
        }
    }
    html.push_str("</section>");

    if is_trust {
        html.push_str("<section id=\"claim\"><h2>Claim or Remove This Name</h2>");
        html.push_str("<ol>");
        html.push_str(&format!(
            "<li>Add <code>\"author\": \"lns:{esc_name}\"</code> to <code>metadata.json</code> on your repository's default branch.</li>"
        ));
        html.push_str(&format!(
            "<li>Commit <code>.well-known/lns-claim.txt</code> containing <code>transfer lns:{esc_name} to &lt;YourAccountId&gt;</code> so transfer binds strictly to repository control.</li>"
        ));
        html.push_str(&format!(
            "<li>Open a <a href=\"{CLAIM_ISSUE_URL}\" rel=\"noopener noreferrer\">claim issue</a>. The trustee checks your repository&rsquo;s <code>HEAD</code> and transfers the name to you for free. Want the listing and the name removed instead? Open an issue on the same page and they go at once.</li>"
        ));
        html.push_str("</ol></section>");
    }

    // 7. Footer
    html.push_str(&format!(
        "<footer>Auto-generated stub for <code>lns://{esc_name}</code>. The name holder can replace this page with a custom site in one publish.</footer>"
    ));
    html.push_str("</main></body></html>");

    if html.len() > MAX_STUB_HTML_BYTES {
        return Err(Error::Invalid(format!(
            "generated stub HTML is {} bytes; hard cap is {MAX_STUB_HTML_BYTES}",
            html.len()
        )));
    }
    Ok(html)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_descriptor::{DescriptorRelease, DescriptorReleaseFile, DescriptorTrust};

    fn bosphorus_desc() -> AppDescriptor {
        AppDescriptor {
            module: "bosphorus_ui".into(),
            title: "Bosphorus".into(),
            description: "A wallet and lending app: move funds from a public account into a private one, then lend, or borrow against collateral in isolated markets.".into(),
            developer: Some("merkle-groot".into()),
            repo: Some("https://github.com/merkle-groot/bosphorus".into()),
            lns_name: Some("bosphorus".into()),
            catalog: None,
            platforms: Some("macOS (Apple chip); proving uses the graphics card (Metal)".into()),
            needs: vec!["bosphorus (the core module, in the same release)".into()],
            programs: Vec::new(),
            release: Some(DescriptorRelease {
                version: "0.2.0".into(),
                page: Some("https://github.com/merkle-groot/bosphorus/releases/tag/basecamp-v0.2.0".into()),
                files: vec![
                    DescriptorReleaseFile {
                        file: "bosphorus-0.2.0.lgx".into(),
                        module: Some("bosphorus".into()),
                        sha256: [0x40; 32],
                        root: [0xe8; 32],
                        manifest: None,
                        cid: None,
                    },
                    DescriptorReleaseFile {
                        file: "bosphorus_ui-0.2.0.lgx".into(),
                        module: Some("bosphorus_ui".into()),
                        sha256: [0x46; 32],
                        root: [0xb5; 32],
                        manifest: None,
                        cid: None,
                    },
                ],
            }),
            note: Some("Marked a pre-release by its developer. The repository has no licence file.".into()),
            listed: Some("2026-11-26".into()),
            trust: Some(DescriptorTrust {
                in_trust: true,
                holder: Some("Directory Trust Account".into()),
                claim_repo: Some("https://github.com/merkle-groot/bosphorus".into()),
            }),
        }
    }

    #[test]
    fn generates_4_to_6kb_static_stub_with_required_links_and_no_scripts() {
        let desc = bosphorus_desc();
        let entry = AccountId([7; 32]);
        let html = generate_stub_html(&StubInput {
            descriptor: &desc,
            entry_address: &entry,
            lns_name: "bosphorus",
            status: StubStatus::ListedHeldInTrust,
            date: "2026-11-26",
            trust_holder: None,
        })
        .unwrap();

        assert!(
            html.len() >= TARGET_STUB_MIN_BYTES && html.len() <= TARGET_STUB_MAX_BYTES,
            "expected 4-8 KB stub HTML, got {} bytes",
            html.len()
        );
        let lower = html.to_ascii_lowercase();
        assert!(!lower.contains("<script"), "no scripts allowed");
        assert!(!lower.contains("javascript:"), "no javascript: URLs");
        assert!(!lower.contains("<img"), "no external image requests");
        assert!(!lower.contains("@import"), "no CSS @import");
        assert!(html.contains("default-src 'none'"), "strict CSP present");
        let b58 = entry.to_base58();
        assert!(html.contains(&format!("href=\"https://nameswallet.app/apps/#{b58}\"")));
        assert!(html.contains(CLAIM_ISSUE_URL), "claim link present");
        assert!(
            html.contains("shasum -a 256 bosphorus-0.2.0.lgx bosphorus_ui-0.2.0.lgx"),
            "a listing's install steps check the release files by hash"
        );
        assert!(!html.contains("lezreg app get"), "app get needs an app.<module> record a listing lacks");
        assert!(html.contains(&format!("href=\"basecamp://registry/entry/{b58}\"")));
        assert!(html.contains("lezreg show bosphorus_ui"), "show takes the registry name");
        assert!(!html.contains(&format!("lezreg show {b58}")), "an entry address is not a show target");
        assert!(html.contains("Held in trust:"));
        assert!(html.contains("bosphorus_ui-0.2.0.lgx"));
        assert!(html.contains("Auto-generated stub for <code>lns://bosphorus</code>."));

        // Deterministic output
        let html2 = generate_stub_html(&StubInput {
            descriptor: &desc,
            entry_address: &entry,
            lns_name: "bosphorus",
            status: StubStatus::ListedHeldInTrust,
            date: "2026-11-26",
            trust_holder: None,
        })
        .unwrap();
        assert_eq!(html, html2);
    }

    #[test]
    fn escapes_xss_payloads_and_omits_trust_banner_when_verified() {
        let mut desc = bosphorus_desc();
        desc.title = r#"<script>alert("xss")</script> & 'App'"#.into();
        desc.description = "Safe <b>desc</b> with \"quotes\" & <img src=x onerror=alert(1)>".into();
        desc.trust = None;
        desc.release = None;

        let entry = AccountId([8; 32]);
        let html = generate_stub_html(&StubInput {
            descriptor: &desc,
            entry_address: &entry,
            lns_name: "bosphorus",
            status: StubStatus::Verified,
            date: "2026-11-26",
            trust_holder: None,
        })
        .unwrap();

        assert!(!html.contains("<script>"));
        assert!(!html.contains("<img "));
        assert!(html.contains("&lt;script&gt;alert(&quot;xss&quot;)&lt;/script&gt;"));
        assert!(html.contains("&#39;App&#39;"));
        assert!(!html.contains("Held in trust:"));
        assert!(html.contains("No release yet"));
        assert!(
            html.len() >= 3500 && html.len() <= TARGET_STUB_MAX_BYTES,
            "minimal unreleased verified stub size: {} bytes",
            html.len()
        );
    }

    #[test]
    fn n2_n4_a_verified_stub_needs_the_checked_entry_descriptor_and_name() {
        use crate::app_verify::{AppVerdict, LegOutcome, VerificationResult, VerifyBinding};
        let addr = AccountId([7; 32]);
        let d = bosphorus_desc();
        let e = lezreg_types::Entry {
            schema: 1,
            kind: 1,
            flags: 0,
            program: AccountId([3; 32]),
            author: AccountId([4; 32]),
            registrant: AccountId([4; 32]),
            name: d.module.clone(),
            version: "0.2.0".into(),
            author_label: "lns:bosphorus".into(),
            description: String::new(),
            tags: Vec::new(),
            idl: lezreg_types::ContentRef { cid: Vec::new(), sha256: [0x51; 32], size: 1, peer_hint: None },
            source: lezreg_types::SourceRef { repo: String::new(), commit: vec![0; 20], docker_root: ".".into(), archive: None },
            build: crate::app_descriptor::no_program_build(&d.module, "metadata.json"),
            image_id: [0; 32],
            registered_at: 1,
            updated_at: 1,
            revision: 1,
        };
        let v = VerificationResult {
            verdict: AppVerdict::VerifiedDigest,
            failed_check: None,
            failed_leg: None,
            leg1: LegOutcome::Passed,
            leg2: LegOutcome::Passed,
            leg3: LegOutcome::Passed,
            reason: String::new(),
            publisher: Some("bosphorus".into()),
            forwarded_from: None,
            version: Some("0.2.0".into()),
            unchecked_siblings: Vec::new(),
            binding: Some(VerifyBinding::of_entry(addr, &e)),
        };
        assert_eq!(verified_stub_allowed(&v, &addr, &e, Some(&d), &d, "bosphorus"), Ok(()));
        // A trojan descriptor next to the genuine entry's verdict.
        let mut trojan = d.clone();
        trojan.release.as_mut().unwrap().files[0].sha256 = [0x66; 32];
        assert!(verified_stub_allowed(&v, &addr, &e, Some(&d), &trojan, "bosphorus").is_err());
        // Another name than the one verified, no checked descriptor, another entry, an updated one.
        assert!(verified_stub_allowed(&v, &addr, &e, Some(&d), &d, "attacker").is_err());
        assert!(verified_stub_allowed(&v, &addr, &e, None, &d, "bosphorus").is_err());
        assert!(verified_stub_allowed(&v, &AccountId([8; 32]), &e, Some(&d), &d, "bosphorus").is_err());
        let mut updated = e.clone();
        updated.idl.sha256 = [0x52; 32];
        assert!(verified_stub_allowed(&v, &addr, &updated, Some(&d), &d, "bosphorus").is_err());
        let mut unbound = v.clone();
        unbound.binding = None;
        assert!(verified_stub_allowed(&unbound, &addr, &e, Some(&d), &d, "bosphorus").is_err());
    }

    #[test]
    fn m5_held_in_trust_stub_is_never_verified() {
        let entry = AccountId([7; 32]);
        let mut d = bosphorus_desc();
        d.trust = Some(DescriptorTrust { in_trust: true, holder: None, claim_repo: None });
        let r = generate_stub_html(&StubInput {
            descriptor: &d,
            entry_address: &entry,
            lns_name: "bosphorus",
            status: StubStatus::Verified,
            date: "2026-11-26",
            trust_holder: None,
        });
        assert!(r.is_err());
    }
}
