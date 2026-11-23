# Images: Generation via Subscription or API Key

Generates, edits, and varies images through the ChatGPT subscription (`--api chatgpt`, default), the metered OpenAI Image API (`--api openai`), or the metered Gemini API (`--api gemini`). The ChatGPT subscription uses the Codex Responses backend with the `image_generation` tool. GPT Image models include `gpt-image-2.5-flare`, `gpt-image-2.5-sunburst`, `gpt-image-2.6-flare` (default), and `gpt-image-2.6-sunburst`. Both GPT Image 2.6 models work with ChatGPT and OpenAI. Gemini uses Google's Nano Banana image models.

Subscription auth reads `auth.json` from `--config-dir`, then `LLM_STREAM_CONFIG_DIR`, then the directory beside the mcptools config file. If no explicit directory is set and the mcptools `auth.json` is absent, it reads `~/.config/llm-stream/auth.json`. Refresh writes back to the exact `auth.json` it was read from (explicit directory, mcptools directory, or legacy `~/.config/llm-stream`) with mode `0600`; a legacy read never creates the mcptools `auth.json`, so a later `llm-stream --login` is still picked up. First sign-in happens via `llm-stream --login`.

## CLI Usage

```bash
# Generate (subscription, opens result in Preview on macOS)
mcptools images generate "a fox reading a newspaper, watercolor" --quality low -o /tmp/fox.png --open

# Landscape with JSON output
mcptools images generate "neon tokyo alley at night" --size 1536x1024 --quality medium --json
mcptools images generate "phone mockup in portrait orientation" --size 1024x1536
mcptools images generate "waving fox" --api openai --format gif --frames 9 --frame-ms 200

# Edit with reference images and optional mask
mcptools images edit "make the fox wear glasses" --image /tmp/fox.png -o /tmp/fox-glasses.png
mcptools images edit "replace sky with sunset" --image in.png --mask mask.png --quality high -o out.png

# Variation anchored to reference images (default prompt preserves subject/style)
mcptools images vary --image /tmp/fox.png --quality low -o /tmp/fox-vary.png
mcptools images vary --image /tmp/fox.png --prompt "same fox, cyberpunk style" -o /tmp/fox-cyber.png

# Metered API path (multiple images per call)
mcptools images generate "a lighthouse" --api openai --model gpt-image-2.6-sunburst -n 2 --output-dir /tmp
```

For ChatGPT and OpenAI, sizes are `auto`, `1024x1024`, `1536x1024`, `1024x1536`, or custom `WIDTHxHEIGHT` with each edge a multiple of 16 from 16 to 3840. Quality values are `auto`, `low`, `medium`, `high`, `xhigh`, and `max`; output formats are `png`, `jpeg`, `webp`, `gif`, and `svg`; backgrounds are `auto`, `transparent`, and `opaque`; moderation values are `auto` and `low`; input fidelity values are `low` and `high`.

GIF and SVG generation require `--api openai`. Use `--format gif --frames 9 --frame-ms 200` for animation, or `--format svg --complexity high` for SVG. GIF accepts 2–64 frames and 20–2000 ms per frame, rounded to the nearest 10 ms (ties round up). Defaults are 9 frames and 200 ms. Complexity accepts `low`, `medium`, or `high` and defaults to `high`. GIF and SVG do not support compression; SVG requires `-n 1`. These formats and complexity are unavailable for edits and variations, and SVG is not an edit input. SVG quality selects the reference raster quality; `auto` omits the quality field and lets the API choose.

Output: saved file paths, one per line (or JSON metadata with `--json`). A cyan spinner ticks on stderr during the request. `--open` launches the system viewer after saving. `--preview` displays each saved PNG inline in Kitty or Ghostty when stdout is a terminal and `--json` is absent. In tmux, enable passthrough with `set -g allow-passthrough on`. Other formats and unsupported output skip the preview with a notice; saved files remain available. `-n` above 1 works only with `--api openai`; the subscription returns one image per call.

## Gemini Nano Banana

```bash
mcptools images generate "a lighthouse in winter" --api gemini --aspect-ratio 16:9 --quality high -o /tmp/lighthouse.png
mcptools images edit "replace the sky with sunset" --api gemini --image input.png --size 2K
mcptools images vary --api gemini --image input.png
```

Select Gemini with `--api gemini`, MCP `api=gemini`, `MCPTOOLS_IMAGES_API=gemini`, or `[images].api = "gemini"`. Supply a key in `GEMINI_API_KEY`, `GOOGLE_API_KEY`, or `[images].api_key`, in that order. The explicit `--api-key` or MCP `apiKey` overrides these sources. Requests use the `x-goog-api-key` header and `/v1beta/models/{model}:generateContent`.

The default model is `gemini-nano-banana-2.1`. Model choices also include `gemini-3.1-flash-image`, `gemini-3.1-flash-lite-image`, `gemini-3-pro-image`, and `gemini-2.5-flash-image`. Availability through the `/v1beta` endpoint depends on the model and API key.

- Set the shape with `--aspect-ratio` or MCP `aspectRatio`. Values include `1:1`, `1:4`, `1:8`, `2:3`, `3:2`, `3:4`, `4:1`, `4:3`, `4:5`, `5:4`, `8:1`, `9:16`, `16:9`, and `21:9`. Omit the option to let the model choose.
- Set the resolution with `--size 1K`, `2K`, or `4K`. Gemini 3.1 Flash Image also accepts `512`. Gemini 3.1 Flash Lite Image and Gemini 2.5 Flash Image accept only `1K`. With size `auto`, quality `auto` or `low` selects `1K`, `medium` or `high` selects `2K`, and `xhigh` or `max` selects `4K`. Pixel dimensions are unavailable.
- Each call returns one image. Edits accept up to 14 inline reference images, subject to model limits. Variations use an edit with the same reference images and a default prompt that asks Gemini to preserve the subject, style, and composition.
- Choose the saved format with the extension on `-o` or MCP `outputPath`. Gemini output supports `.png`, `.jpg`, `.jpeg`, and `.webp`, with any letter case. A matching extension keeps the original bytes. Without an explicit path, the generated filename uses the format Gemini returns.
- If the extension is missing or unsupported, or conversion fails, mcptools warns on stderr and saves the original bytes with the returned format's extension. The CLI prints the actual saved path. If that corrected path already exists, mcptools fails with an error naming both the requested and corrected paths and writes nothing; remove the file or choose another path. An explicit path whose extension needs no correction is written as given and replaces an existing file, as with every backend.
- Leave `--format` at its default. Gemini rejects format overrides, compression, masks, markup, GIF or SVG references, and options for background, moderation, input fidelity, animation, or SVG complexity.

## MCP Tools

Tool names: `images_generate`, `images_edit`, `images_vary`

| Argument | Type | Required | Default |
|----------|------|----------|---------|
| `prompt` | string | yes (generate, edit) | — |
| `images` | array of string | yes (edit, vary) | — |
| `mask` | string | no | — |
| `model` | string | no | `gpt-image-2.6-flare` or `gemini-nano-banana-2.1` for Gemini |
| `size` | string | no | `auto` |
| `aspectRatio` | string | no | Gemini model default |
| `quality` | string | no | `auto` |
| `outputFormat` | string | no | `png` |
| `outputCompression` | integer | no | — |
| `frameCount` | integer | no | `9` (GIF) |
| `frameDurationMs` | integer | no | `200` (GIF) |
| `complexity` | string | no | `high` (API default) |
| `background` | string | no | `auto` |
| `moderation` | string | no | — |
| `inputFidelity` | string | no | — |
| `n` | integer | no | `1` |
| `outputPath` | string | no | Generated filename in `outputDir`. Requires `n=1` when set. |
| `outputDir` | string | no | `.` |
| `api` | string | no | `chatgpt` (also accepts `openai` and `gemini`) |
| `configDir` | string | no | Directory beside the mcptools config file |
| `mainline` | string | no | `gpt-5.6-sol` |

Size and quality follow the selected backend's CLI options. An explicit `outputPath` takes precedence over `outputDir`. The result contains actual saved paths, the saved `output_format`, and model, size, and quality metadata. Gemini also returns the saved `mime_type`. Image bytes stay in the saved files.

## Architecture

Follows the Functional Core - Imperative Shell pattern:

- **Core** (`crates/core/src/images.rs`) validates options, builds bodies for the OpenAI Image API, Codex Responses, and Gemini, and extracts images from JSON or Codex SSE. It also selects the Gemini save action from the returned format and requested path, classifies JWT expiry, and resolves config directories.
- **Shell** (`crates/mcptools/src/images/`) dispatches requests and handles Codex SSE transport, multipart edit uploads, file output, the spinner, and `--open`. `gemini.rs` handles Gemini HTTP requests, sanitizes server errors, and converts images when the requested extension requires it. `auth.rs` handles ChatGPT subscription credential storage (0600) and OAuth refresh against `auth.openai.com`.
- **MCP** (`crates/mcptools/src/mcp/tools/images.rs`): Tool handlers bridging MCP to the shell data functions

Image settings can be placed in `[images]` in `~/.config/mcptools/config.toml` or the file named by `MCPTOOLS_CONFIG`. Fields: `api`, `api_key`, `base_url`, `mainline`, `model`, `size`, and `quality`. CLI flags or MCP arguments override environment variables, which override file values and built-in defaults. Complete settings for the selected backend skip reading the file. `mcptools config check` validates `api`, `size`, and `quality`. Use `chmod 600` for files containing keys.

## Environment Variables

| Variable | Default | Description |
|----------|---------|-------------|
| `MCPTOOLS_IMAGES_API` | `chatgpt` | `chatgpt`, `openai`, or `gemini` |
| `LLM_STREAM_CONFIG_DIR` | — | Override directory holding subscription `auth.json` |
| `MCPTOOLS_IMAGES_MAINLINE` | `gpt-5.6-sol` | Chat model fronting the image tool (subscription) |
| `OPENAI_IMAGES_MODEL` | `gpt-image-2.6-flare` | Image model |
| `OPENAI_API_KEY` | — | Key for `--api openai` |
| `OPENAI_BASE_URL` | `https://api.openai.com/v1` | Base URL for `--api openai` |
| `GEMINI_API_KEY` | — | Primary key for `--api gemini` |
| `GOOGLE_API_KEY` | — | Fallback key for `--api gemini` |
| `GEMINI_BASE_URL` | `https://generativelanguage.googleapis.com` | Base URL for `--api gemini` |

## Notes

- The subscription request sends the requested image model unchanged in the image tool. The subscription accepted the default gpt-image-2.6-flare in a live generate run on 2026-11-05.
- There is no variations endpoint for GPT image models; `vary` is `edit` with a subject-preserving default prompt.
- The Codex backend requires streaming; the shell sends `stream: true` and reads the image from `output_item.done` events (`response.completed` carries empty output there).

Markup edits: CLI `images edit --markup PATH` and MCP `images_edit` accept a transparent PNG overlay with `api=openai`. It must match the first reference image dimensions. Each of those images is limited to 16,777,216 pixels; markup is limited to 50,000,000 bytes. Markup and mask cannot be combined. Other reference images remain supported. ChatGPT subscription edits reject markup before authentication or requests. GPT Image 2.5 and 2.6 support markup.

Example: `mcptools images edit "Change the marked area" --image input.png --markup overlay.png --api openai`. Validation reads image headers and does not decode image data or inspect transparency. The API validates image content and transparency.
