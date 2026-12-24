# ocrz

Select an area of the screen, read the English text in it, and print a
Traditional Chinese translation in the terminal. A small window is available too.
By default, OCR and translation both run on your own machine.

<img src="assets/screenshot.png" width="520" alt="The ocrz window, with English text in the upper box and its Traditional Chinese translation in the lower box">

## How it works

1. The desktop's own screenshot UI opens, and you select an area.
2. [`ocrs`](https://github.com/robertknight/ocrs) reads the text on the CPU.
3. A language model translates it through an OpenAI-compatible API, by default on
   your own machine. The translation appears as it is generated.

The program does not stay in the background. It ends when the translation is
printed, or when you close the window.

## Requirements

- Linux with a desktop that provides the XDG screenshot portal (developed on
  GNOME with Wayland)
- Rust and a C compiler
- A server with an OpenAI-compatible chat API that needs no API key, and a model
  that can translate. The defaults expect
  [FastFlowLM](https://github.com/FastFlowLM/FastFlowLM) (FLM) on port 52625 with
  `translategemma:4b`; see [Configuration](#configuration) to use another server or
  model. Only FLM has been tested.
- The Noto Sans CJK TC font, for the window

## Installation

```sh
cargo install --path .
```

This puts `ocrz` in `~/.cargo/bin`. Run the same command again to update.

To leave out the window, which makes the program smaller and faster to build:

```sh
cargo install --path . --no-default-features
```

`--gui` and `--no-capture` are then unavailable.

## Usage

```sh
ocrz                     # select an area, print the result
ocrz picture.png         # read an image file, print the result
ocrz --gui               # select an area, show the result in a window
ocrz --gui picture.png   # read an image file in the window
ocrz --gui --no-capture  # open an empty window
```

The options have short forms: `-g` for `--gui`, `-n` for `--no-capture`, `-j` for
`--json` and `-h` for `--help`. They can be combined, so `ocrz -gn` opens an empty
window.

In the terminal, the English text goes to stderr and the translation to stdout,
so you can pipe the translation on its own:

```sh
ocrz | wl-copy
```

### JSON output

For scripts and LLMs, `--json` prints a single JSON object on one line to stdout
once the translation is finished:

```sh
ocrz --json picture.png
```

```json
{"source":"The disk is almost full.","translation":"磁碟快要滿了。","truncated":false}
```

`truncated` is `true` if the text was too long and the translation is incomplete.
Errors go to stdout in the same way:

```json
{"error":{"code":"no_text","message":"No text was found."}}
```

| Code | Meaning |
| --- | --- |
| `canceled` | The screen capture was canceled |
| `capture_failed` | The screenshot could not be taken or read |
| `internal` | The program could not start |
| `invalid_arguments` | Wrong command line |
| `invalid_config` | `config.toml` cannot be read |
| `model_not_found` | The server does not have the configured model |
| `no_text` | The image contains no recognizable text |
| `ocr_failed` | The image could not be decoded, or OCR failed |
| `server_unreachable` | The translation server is not running or `base_url` is wrong |
| `translation_failed` | The server returned another error or stopped early |
| `unreadable_image` | The image file cannot be opened |

The exit status is 0 on success, 1 on failure or an incomplete translation, and 2
for a wrong command line. Without `--json`, canceling the capture exits with 0.

The first OCR downloads two models (about 12 MB) into `~/.cache/ocrz/`. After that,
OCR works offline.

## The window

With `--gui`, you first select an area of the screen, and then the window opens with
the result. If you cancel, it opens empty. Add `--no-capture` to skip the selection.

In the window, type or paste English text and press `Ctrl+Enter`, or use the capture
button to select another area. The window hides while you select, and canceling
brings it back with your text.

The window uses icons instead of labels. The upper box holds the English text,
which you can edit. The lower box holds the translation, which you can select and copy
with `Ctrl+C` but not edit.

| Icon | Meaning |
| --- | --- |
| <img src="assets/source.svg" width="18" alt="Letter T"> | English text |
| <img src="assets/translation.svg" width="18" alt="Globe"> | Translation |
| <img src="assets/refresh.svg" width="18" alt="Circular arrows"> | Translate again, or retry after an error |
| <img src="assets/copy.svg" width="18" alt="Two sheets"> | Copy the text of that box |
| <img src="assets/capture.svg" width="18" alt="Viewfinder"> | Select an area of the screen; at the bottom, the image is being read |
| <img src="assets/busy.svg" width="18" alt="Hourglass"> | Translating |
| <img src="assets/done.svg" width="18" alt="Check mark"> | Finished |
| <img src="assets/close.svg" width="18" alt="Cross"> | Close the window |
| <img src="assets/warning.svg" width="18" alt="Warning triangle"> | Something went wrong; hover over it for details |

The window has no title bar. Drag the empty space in the top row to move it, and
drag an edge or corner to resize it.

| Shortcut | Action |
| --- | --- |
| `Ctrl+Enter` | Translate again |
| `Esc` | Close |

Line breaks inside a paragraph are joined before translation. To keep lines
separate, such as items in a list, put a blank line between them and translate
again.

## Configuration

No config file is needed. To change a setting, create
`~/.config/ocrz/config.toml`:

```sh
mkdir -p ~/.config/ocrz
cp config.example.toml ~/.config/ocrz/config.toml
```

Settings you leave out keep their default. Changes apply to the next translation.

| Key | Default | Meaning |
| --- | --- | --- |
| `base_url` | `http://localhost:52625/v1` | API address |
| `model` | `translategemma:4b` | Translation model |
| `target_language` | `Traditional Chinese (zh-TW)` | Language to translate into |

## Privacy

- Text is sent only to the server in `base_url`.
- The screenshot file is deleted once it has been read. The desktop may also keep
  a copy in the clipboard, which the program does not clear.
- Images you pass as an argument are never deleted.
- No history is kept.

## Limitations

- Only English is recognized. Small text may contain mistakes, which you can
  correct in the upper box.
- On Wayland the desktop decides where the window appears, and the window cannot
  keep itself on top.

## Removal

```sh
cargo uninstall ocrz
rm -r ~/.cache/ocrz   # OCR models
rm -r ~/.config/ocrz  # settings, if you created them
```

If you set `XDG_CACHE_HOME` or `XDG_CONFIG_HOME`, look there instead. The program
writes nowhere else. The translation model belongs to the server, such as FLM,
and stays installed.

## Development

```sh
cargo test --release               # no server needed
OCR_IMAGE=picture.png cargo test --release -- --ignored --nocapture  # needs the server
```
