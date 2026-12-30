# rpi-provider

[简体中文](README.zh-CN.md)

One native extension registers sixteen inference providers and adds browser
sign-in for the host's OpenAI Responses provider. Models and credentials retain
their own provider IDs in `models.json` and `auth.json`.

| Provider ID | Bundled catalog | Authentication |
| --- | --- | --- |
| `github-copilot` | `gpt-5-mini` | GitHub.com device authorization |
| `deepseek` | `deepseek-v4-pro`, `deepseek-flash` | `DEEPSEEK_API_KEY` or host-supplied credential |
| `google` | Six Gemini models and latest aliases | `GEMINI_API_KEY` or host-supplied credential |
| `xiaomi` | MiMo V2.6 Flash, Pro, Pro UltraSpeed | Pay as you go, `XIAOMI_API_KEY` |
| `xiaomi-token-plan-cn` | Same three models | China, `XIAOMI_TOKEN_PLAN_CN_API_KEY` |
| `xiaomi-token-plan-sgp` | Same three models | Singapore, `XIAOMI_TOKEN_PLAN_SGP_API_KEY` |
| `xiaomi-token-plan-ams` | Same three models | Europe, `XIAOMI_TOKEN_PLAN_AMS_API_KEY` |
| `mimo` | `mimo-v2.6-pro`, `mimo-v2.6-flash` | Pay as you go, `MIMO_API_KEY` |
| `xiaomi_plan` | `mimo-v2.6-pro`, `mimo-v2.6-flash` | Token Plan, `XIAOMI_TOKEN_PLAN_API_KEY` |
| `openrouter` | `openrouter/auto` | Browser authorization or `OPENROUTER_API_KEY` |
| `opencode-go` | 33 models, starting with `kimi-k3` | OpenCode Console authorization or `OPENCODE_API_KEY` |
| `workbuddy` | `auto` and models discovered at login | WorkBuddy Code China via the official Agent SDK |
| `llama-cpp` | `local` | Anonymous or `LLAMA_CPP_API_KEY` |
| `proxy` | `default` | Anonymous or `PROXY_API_KEY` |
| `antigravity` | Six models, including `antigravity-gemini-3.8-flash` | OAuth only |
| `openai-codex` | 11 models, including `gpt-6.3-astra` | OAuth only |

Use `/providers` in an interactive rpi session to see the IDs, maintainers,
and inference protocols. It also lists `openai`, whose catalog and transport
come from the host. See the repository analysis for the comparison with pi-ai
1.6.0. [Provider coverage](../../docs/provider-gap.md)

## Install and select a model

The workspace pins `rpi-ai`, `rpi-plugin-sdk`, and `rpi-extensions` to `0.31.0`.

```sh
rpi install rpi-provider
# Or select GitHub prebuilt archives explicitly
rpi install rpi-provider --github pi-rust/rpi-extension
rpi --list-models
rpi auth login --provider deepseek
rpi auth check --provider deepseek --json
rpi --provider deepseek --model deepseek-flash
```

`auth check` reports local credential readiness. For `llama-cpp` and `proxy`,
start the compatible server before sending a request. Use its API base URL.

```sh
rpi --provider openrouter --model openrouter/auto
rpi --provider llama-cpp --model local --base-url http://localhost:8080/v1
rpi --provider proxy --model default --base-url http://localhost:8080/v1
```

The host resolves credentials in order from `--api-key`, `auth.json`,
`models.json`, and the provider-specific environment variable. Each credential
belongs to its provider ID. Logging in again replaces the saved credential for
that ID. For API-key providers, `rpi auth login --provider <id> --no-extensions`
uses the host's manual key flow.

Use `rpi update` for prebuilt upgrades. Migrate the old `rpi-providers` package
with `rpi uninstall rpi-providers` followed by `rpi install rpi-provider`. For a
source link, use `rpi package unlink providers` to remove the old link. Unlink
older individual provider packages before linking the bundle, since the host
keeps the first registration for each provider ID. Retain existing credentials
and model configuration.

```sh
# Run from the repository root
rpi package link rpi-provider --path packages/rpi-provider --debug
cargo run -p rpi-provider --bin rpi-llama -- status
```

Use `/reload` or restart after changing a source link. Switch to another
provider before removing the bundle from a live session. `rpi package unlink
rpi-provider` removes the source link. `/provider remove <id>` removes the
configuration for one provider.

## Xiaomi MiMo

### Pi-compatible Chat Completions

For new configurations, choose `xiaomi`, `xiaomi-token-plan-cn`, `xiaomi-token-plan-sgp`
or `xiaomi-token-plan-ams` according to your billing account and region. Configure the key
for each ID separately, including when switching from an Anthropic endpoint.

```sh
rpi auth login --provider xiaomi
rpi --provider xiaomi --model mimo-v2.6-pro --thinking high
rpi auth login --provider xiaomi-token-plan-cn
rpi --provider xiaomi-token-plan-cn --model mimo-v2.6-flash --thinking off
```

All four use `openai-completions` and offer `mimo-v2.6-flash`, `mimo-v2.6-pro` and
`mimo-v2.6-pro-ultraspeed` with text and image input. The bundled models expose `off` and
`high`, send `thinking.type` and omit `reasoning_effort`. Same-model assistant history
uses `reasoning_content`, with an empty string for messages without reasoning. Pay-as-you-go
estimates use Pi 1.12.0 rates. Token Plan estimates are zero USD and usage consumes plan credits.

### Existing Anthropic Messages endpoints

Choose the provider that matches your key. Each provider has its own credential.

```sh
# Pay as you go
rpi auth login --provider mimo
rpi --provider mimo --model mimo-v2.6-pro --thinking high

# Token Plan (China by default)
rpi auth login --provider xiaomi_plan
rpi --provider xiaomi_plan --model mimo-v2.6-flash --thinking high
```

Both use [Anthropic Messages](https://mimo.mi.com/docs/en-US/api/chat/anthropic-api-post).
`mimo` uses `https://api.xiaomimimo.com/anthropic`. `xiaomi_plan` uses
`https://token-plan-cn.xiaomimimo.com/anthropic`. For Singapore or Europe, set
`providers.xiaomi_plan.baseUrl` in `models.json` to the Anthropic base URL from
your [Token Plan](https://mimo.mi.com/docs/en-US/tokenplan/Token%20Plan/quick-access)
with `sgp` or `ams` in place of `cn`. The client appends `/v1/messages`.

Bundled models support reasoning and text and image inputs. MiMo defaults to
`compat.allowEmptySignature: true` so tool continuations keep unsigned thinking
blocks separate from visible text within the same provider and model. Explicit
compat settings take precedence. For custom model definitions, enable `reasoning`
to request thinking. These defaults apply only to `mimo` and `xiaomi_plan`.

## Browser sign-in

### OpenAI and OpenRouter

```sh
rpi auth login --provider openai
rpi auth check --provider openai --json
rpi auth refresh --provider openai
rpi auth login --provider openrouter
rpi auth check --provider openrouter --json
```

For `openai`, paste the full browser callback URL, including its query string,
into the terminal that started login. The callback uses
`http://127.0.0.1:1455/auth/callback`. The extension keeps an installation UUID
in the agent directory and stores the issued client ID with the refresh
credential. Compatible hosts can refresh credentials before requests.

OpenRouter exchanges the browser authorization code for an API key. The
provider's authorization page controls the key's expiry and spending limit.
Log in again after expiry or revocation. Use `rpi auth logout --provider <id>`
to remove a local credential. [OpenRouter OAuth](https://openrouter.ai/docs/guides/overview/auth/oauth)

### GitHub Copilot

```sh
rpi auth login --provider github-copilot
rpi auth check --provider github-copilot --json
rpi --provider github-copilot --model gpt-5-mini
```

Connect a GitHub.com account with Copilot Chat access. Enter the code at GitHub.
rpi Web checks authorization automatically. In a terminal, enter the same code at
the rpi prompt to check approval. rpi renews the short-lived Copilot token before
expiry. The initial catalog contains `gpt-5-mini` through Chat Completions. Model
access depends on your plan and organization policy.

### OpenCode Go

```sh
rpi auth login --provider opencode-go
rpi auth check --provider opencode-go --json
rpi --list-models opencode-go
rpi --provider opencode-go --model kimi-k3
```

Open the URL printed by the command, confirm the device code in OpenCode
Console, choose a workspace with a Go subscription, and paste the same code
into the terminal. rpi Web checks device approval automatically. Inference uses
`https://opencode.ai/inference/go/openai/v1/chat/completions`. It uses the
`rpi-provider` user agent and can send the host session ID in
`x-opencode-session`. The workspace controls available models. Refresh rotates
the token, so a workspace API key is an option for independent processes that
share a credential directory. [OpenCode Go](https://opencode.ai/docs/console/go/)

### WorkBuddy (China)

WorkBuddy and WorkBuddy Code [share credits for the same account](https://www.workbuddy.cn/docs/workbuddy/Pricing).
Install Node.js 22 and the [official Agent SDK](https://www.codebuddy.cn/docs/cli/sdk)
on the machine running rpi. The SDK includes the CLI. Only `workbuddy` uses Node.

```sh
prefix="${RPI_CODING_AGENT_DIR:-$HOME/.rpi/agent}/workbuddy"
npm install --prefix "$prefix" --ignore-scripts --no-audit --no-fund @tencent-ai/agent-sdk@0.3.322
rpi auth login --provider workbuddy
rpi --list-models workbuddy
rpi --provider workbuddy --model auto
```

If prompted, open the Tencent URL and complete sign-in. Enter the code printed by
rpi back in the terminal to check completion. An existing SDK login can finish
immediately. The SDK manages its own login. rpi stores an account binding in
`auth.json` and a model catalog in `workbuddy/models.json` under the agent
directory. `rpi auth logout --provider workbuddy` removes the rpi binding and
leaves the shared CLI login intact. Run login again after switching accounts or
to refresh the catalog. Restart or reload existing sessions to see new models.
`auto` delegates model selection to the SDK, including when discovery fails.

The SDK runs with its built-in tools disabled. Only rpi tools are exposed via
MCP, with permissions and execution handled by rpi. Each registration can keep
up to 16 tool requests pending for five minutes each. New queries and expired
continuations replay earlier text and tool history as structured user input.
Earlier images and thinking blocks are omitted from this replay. Usage reports
tokens where available. Check WorkBuddy for actual credit charges.

To run the offline SDK test after building the extension, use the same npm prefix.
It substitutes a local CLI fixture and requires no account.

```sh
RPI_TEST_WORKBUDDY_SDK="$prefix" cargo test --locked -p rpi-provider --test workbuddy -- --ignored
```

### Antigravity

```sh
rpi auth login --provider antigravity
rpi auth refresh --provider antigravity
rpi auth logout --provider antigravity
```

Set `RPI_ANTIGRAVITY_OAUTH_CLIENT_ID` and
`RPI_ANTIGRAVITY_OAUTH_CLIENT_SECRET` at build time or runtime. Build-time values
take precedence. Both are needed for OAuth actions. Complete browser PKCE
login within ten minutes. A pasted callback URL must carry the matching
`state`. A bare authorization code uses the most recent pending attempt.
The provider keeps up to eight pending attempts and consumes each on use.

The catalog lists `https://cloudcode-pa.googleapis.com`. The built-in route
uses `https://daily-cloudcode-pa.googleapis.com`. A custom model `baseUrl`
overrides both inference and project discovery. Saved credentials may contain
`<access token>|<project>`. The provider sends the token to Google and uses the
project suffix for routing after restart. Older credentials without a suffix
use project discovery. Run `rpi auth refresh --provider antigravity` to renew
expired credentials and persist the project binding.

The catalog and route are adapted from cortexkit/antigravity-auth.
[Source](https://github.com/cortexkit/antigravity-auth) · [License](src/antigravity/LICENSE)

### OpenAI Codex

```sh
rpi auth login --provider openai-codex
rpi auth refresh --provider openai-codex
```

The bundled [Codex catalog](src/codex/catalog.json) includes all 11 chat models
from `@earendil-works/pi-ai` 1.12.0, with `gpt-6.1-sol` still first. Access
depends on your ChatGPT plan and rollout. The catalog omits upstream `compat`
and `inputLimits` metadata.

Codex uses a public OAuth client. In rpi Web on localhost, open the ChatGPT
authorization page and rpi receives the browser callback on port 1455. For a
remote Web page, enter the displayed device code on ChatGPT and rpi checks for
approval automatically. You can switch to manual entry from the sign-in dialog.

For terminal sign-in or manual entry, paste the callback URL or code within ten
minutes. Refresh rotates the refresh token. Logout removes the local credential. The provider
extracts `chatgpt_account_id` from the access token for `ChatGPT-Account-Id` and
rejects access tokens missing the claim.

Codex streams SSE from `https://chatgpt.com/backend-api/codex/responses` using
`openai-codex-responses`. A custom `baseUrl` can be the backend root, a URL
ending in `/codex`, or the complete `/codex/responses` URL. For existing custom
`openai-codex` entries in `models.json`, set the provider and model API to
`openai-codex-responses`. A duplicate entry using `openai-responses` can trigger
“Model … not found in catalog” in the TUI. If the bundled model is sufficient,
remove the duplicate model declaration and retain its OAuth credential.

### Cache preferences

When the host passes `cacheRetention` set to `none`, Codex omits the prompt
cache key, session ID and client request ID. OpenCode Go still needs a routing
ID, so it generates a fresh ID per request instead of reusing the host session.
Explicit caller-provided headers retain their normal precedence. Codex uses
registration-local conversation IDs when caching is enabled.

## DeepSeek and streaming options

DeepSeek defaults to `deepseek-v4-pro` with a catalog context window of
1,000,000 tokens and a preset 16,384 output tokens. `models.json` or request
options can override model defaults. Catalog costs are estimates. [DeepSeek model and pricing reference](https://api-docs.deepseek.com/quick_start/pricing/)

`--thinking off` and non-reasoning models send `thinking.type=disabled`.
The thinking map sends `low` for `minimal` and `low`, `high` for `medium`,
`high`, and `xhigh`, and `max` for `max`. Partial `compat` objects fill in
DeepSeek defaults while honoring explicitly configured fields. Use
`supportsReasoningEffort: false` to suppress `reasoning_effort`, and
`thinkingFormat` to select the thinking switch format. Historical assistant
reasoning is replayed for tool continuations. [DeepSeek thinking mode](https://api-docs.deepseek.com/guides/thinking_mode/)

- Total request timeout and stream idle timeout are independent. The host
  defaults are 600 seconds total and 300 seconds idle. Set
  `--stream-idle-timeout 60` or persist `"streamIdleTimeout": 60` in agent
  `settings.json`. Set the idle timeout to `0` to disable its watchdog.
- Incoming bytes refresh the idle clock even when they only form part of an
  SSE frame. A stalled stream can surface a retryable error.
- Rust callers can set `SimpleStreamOptions.stream_idle_timeout`. Proxy's
  configured timeout is a fallback when the request omits a total timeout.
  llama.cpp management requests use a separate timeout.
- Endpoint and header overrides come from the host execution binding. For Rust
  Proxy callers, request headers take precedence over `ProxyConfig`, then
  model defaults. Header names merge case-insensitively.

## Implementation and verification

`src/lib.rs` exports the bundle once. `src/registration.rs` adapts provider
callbacks to the SDK, and vendor modules supply model catalogs, authentication,
and wire behavior. The SDK owns runtime and client reuse per registration on
lifecycle-aware hosts. Antigravity and Codex keep pending PKCE attempts and
upstream conversation metadata scoped to that registration. Shutdown stops
admission, cancels streaming work, and waits for the SDK runtime to drain.
Legacy hosts without lifecycle hooks use per-request runtimes and isolated
library images. The optional SDK `provider` feature supplies the shared bridge.

Build the dynamic library before running the integration suite. Tests load the
library and exercise provider discovery, credential isolation, response
incrementality, cancellation, timeout handling, and reasoning replay over
loopback. Vendor tests cover OAuth exchanges and wire formats using fixtures and
injected endpoints.
[Bundle tests](tests/bundle.rs) · [Reliability tests](tests/reliability.rs) · [Antigravity tests](tests/antigravity.rs) · [Codex tests](tests/codex.rs)

```sh
cargo build --locked -p rpi-provider
cargo test --locked -p rpi-provider
cargo test -p rpi-provider --test codex
cargo test -p rpi-provider --lib codex
cargo test -p rpi-provider --test antigravity
cargo test -p rpi-provider --lib antigravity
```

Use a compatible rpi CLI for the ignored host tests. They use temporary
configuration and a loopback SSE server. [Host tests](tests/host.rs)

```powershell
$env:RPI_TEST_CLI = 'C:\path\to\pi-rust\target\debug\rpi.exe'
cargo test -p rpi-provider --test host --locked -- --ignored --nocapture
cargo test -p rpi-provider --test reliability --locked -- --include-ignored
```

The ignored live streaming test contacts DeepSeek with `DEEPSEEK_API_KEY` and
can consume quota. It limits output to 1,024 tokens and uses a 45-second timeout.

```sh
cargo test -p rpi-provider --test streaming live_deepseek_extension_stream -- --ignored --exact --nocapture
```

Rust consumers can call `rpi_provider::deepseek::DeepSeekProvider::new(api_key)`
with an explicit credential.
