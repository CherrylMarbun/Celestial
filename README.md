<p align="center">
  <img src="./docs/banner.svg" alt="Celestial - Simple Antigravity MITM" />
</p>

<p align="center">
  <a href="https://github.com/risunCodex/Celestial/actions/workflows/ci.yml">
    <img src="https://img.shields.io/badge/CI-Windows%20%7C%20macOS%20%7C%20Linux-6366f1?style=flat-square" alt="Cross-OS CI" />
  </a>
  <img src="https://img.shields.io/badge/Tauri-v2-24c8db?style=flat-square" alt="Tauri v2" />
  <img src="https://img.shields.io/badge/Rust-2024%20Edition-ea580c?style=flat-square" alt="Rust 2024" />
  <img src="https://img.shields.io/badge/License-MIT-10b981?style=flat-square" alt="MIT License" />
</p>

**Celestial** is a lightweight desktop MITM proxy and dialect router for **Antigravity IDE**. It transparently intercepts `daily-cloudcode-pa.googleapis.com` and `cloudcode-pa.googleapis.com` over dual-stack localhost (`127.0.0.1` and `::1`), translates agentic Antigravity requests into external LLM APIs, and captures full request/response telemetry and live account quota.

---

## Request Architecture

<p align="center">
  <img src="./docs/request-flow.svg" alt="Celestial MITM Request Flow" />
</p>

---

## Features

- **Home Slot Routing**:
  - Clean primary view of active Antigravity model families (`Gemini 4 Hydrogen`, `Carbon`, `Argon`, `Neon`, `Claude Opus 5.5`, `Claude Sonnet 5.5`), plus a collapsible section for secondary/orchestrator models.
  - One mapping covers all effort tiers (`-low`, `-medium`, `-high`, `-xhigh`, `-minimal`, `-tiered`).
  - Fast search & capability filtering (`Thinking`, `Tools`, `Vision`, provider filter).
- **4 Upstream Wire Translators**:
  - **OpenAI Chat** (`/v1/chat/completions`)
  - **OpenAI Responses** (`/v1/responses`)
  - **Anthropic Messages** (`/v1/messages`)
  - **Gemini Native** (`/v1beta/models/...`)
  - Preserves multi-turn tool calls, `functionResponse` turns (including Antigravity `role: "model"` tool results), reasoning/thinking blocks, and SSE streaming.
- **WebSearch Strategy & Auto-Fallback**:
  - **Native (Antigravity)** Google passthrough, **Exa Public MCP** (`mcp.exa.ai`), and **Parallel Public MCP** (`search.parallel.ai`) — zero API key required for the public MCP options.
  - Select your primary backend and Celestial automatically falls back down the remaining chain if upstream fails or returns empty hits.
- **Traffic Inspector**:
  - Two-pane feed + inspector with color-coded routes (`Mapped`, `Passthrough`, `Error`), **Tokens (`IN` / `OUT` / `CACHED`)**, **TPS (`tok/s`)**, **TTFT**, and total **Done** duration.
  - Merged `Request` / `Response` views with `Inbound | Upstream | Outbound` toggle for mapped calls and `Body | Headers | Both` inspection.
- **Live Quota & Active Account**:
  - Reads local Antigravity daemon state (`GetUserStatus`) and MITM traffic (`:fetchAvailableModels`, `:retrieveUserQuotaSummary`).
  - Displays active account info alongside discrete 20-segment quota meters for pool limits (`Gemini Pool`, `Claude & 3P Pool`) and per-model quotas.
- **Zero-Hassle Lifecycle**:
  - Automatically starts MITM & dual-stack hosts redirection on launch, minimizes cleanly to the system tray, and restores system hosts when exiting.

---

## Cross-Platform Notes

Because binding port `443` and editing the system `hosts` file are privileged operations:

| OS | Privilege Requirement | CA Trust Store | Hosts Path |
| :--- | :--- | :--- | :--- |
| **Windows** | Run as Administrator | `certutil` LocalMachine / CurrentUser Root | `C:\Windows\System32\drivers\etc\hosts` |
| **macOS** | `sudo` (or root prompt) | `security add-trusted-cert` System keychain | `/etc/hosts` |
| **Linux** | `sudo` or `CAP_NET_BIND_SERVICE` | `/usr/local/share/ca-certificates/` or `/etc/pki/ca-trust/` | `/etc/hosts` |

---

## Development

### Prerequisites

- **Node.js 20+** and `npm`
- **Rust stable** (`cargo`, `clippy`)
- **Linux only**: `libwebkit2gtk-4.1-dev libappindicator3-dev librsvg2-dev patchelf`

### Run & Verify

```bash
# Install frontend dependencies
npm install

# Start Tauri development app
npm run tauri dev

# Frontend type-check & production bundle
npm run build

# Rust tests & lints
cd src-tauri
cargo test
cargo clippy --all-targets -- -D warnings

# Build standalone binary without installer bundles
cd ..
npm run tauri build -- --no-bundle
```

---

## Notes, Warnings & Disclaimer

> [!WARNING]
> **Not Affiliated with Google or Any Vendor.**
> Celestial is an **independent, unofficial, open-source project**. It is **not affiliated with, endorsed by, sponsored by, or officially connected to Google, Anthropic, OpenAI, Exa, Parallel, or any other company or product**. All product names, trademarks, and registered trademarks are the property of their respective owners.

> [!NOTE]
> - **Local Development & Research Only**: This tool is provided for local debugging, traffic inspection, and educational/development workflows. You are solely responsible for ensuring your usage complies with the Terms of Service of any upstream API or client you connect to.
> - **Local Root CA & Hosts File**: Enabling MITM generates a machine-local self-signed Root CA (never shared or transmitted) and adds temporary `127.0.0.1` / `::1` entries to your system hosts file. Celestial automatically removes its hosts entries when toggled off or when the app exits.
> - **No Telemetry**: Celestial does not collect, phone home, or upload any usage analytics, prompts, or API keys.

---

## License

[MIT](./LICENSE)
