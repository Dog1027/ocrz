# ocrz0u44

Select an area of the screen, read the English text in it, and print a
Traditional Chinese translation in the terminal. A small window is available too.
OCR and translation both run on your own machine.

## How it works

1. The desktop's own screenshot UI opens, and you select an area.
2. [`ocrs`](https://github.com/robertknight/ocrs) reads the text on the CPU.
3. A local [FastFlowLM](https://github.com/FastFlowLM/FastFlowLM) (FLM) server
   translates it through its OpenAI-compatible API. The translation appears as
   it is generated.

The program does not stay in the background. It ends when the translation is
printed, or when you close the window.

## Requirements

- Linux with a desktop that provides the XDG screenshot portal (developed on
  GNOME with Wayland)
- Rust and a C compiler
- FLM running on port 52625 with the `translategemma:4b` model
- The Noto Sans CJK TC font

## Installation

```sh
cargo install --path .
```

This puts `ocrz0u44` in `~/.cargo/bin`. Run the same command again to update.

## Usage

```sh
ocrz0u44                    # select an area, print the result
ocrz0u44 picture.png        # read an image file, print the result
ocrz0u44 --gui              # open an empty window
ocrz0u44 --gui picture.png  # read an image file in the window
```

In the terminal, the English text goes to stderr and the translation to stdout,
so you can pipe the translation on its own:

```sh
ocrz0u44 | wl-copy
```

### JSON output

For scripts and LLMs, `--json` prints a single JSON object on one line to stdout
once the translation is finished:

```sh
ocrz0u44 --json picture.png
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
| `flm_unreachable` | The FLM server is not running or `base_url` is wrong |
| `internal` | The program could not start |
| `invalid_arguments` | Wrong command line |
| `invalid_config` | `config.toml` cannot be read |
| `model_not_found` | FLM does not have the configured model |
| `no_text` | The image contains no recognizable text |
| `ocr_failed` | The image could not be decoded, or OCR failed |
| `translation_failed` | FLM returned another error or stopped early |
| `unreadable_image` | The image file cannot be opened |

The exit status is 0 on success, 1 on failure or an incomplete translation, and 2
for a wrong command line. Without `--json`, canceling the capture exits with 0.

The first OCR downloads two models (about 12 MB) into `~/.cache/ocrz0u44/`. After that,
OCR works offline.

## The window

With `--gui`, type or paste English text and press `Ctrl+Enter`, or use the capture
button to select an area of the screen. The window hides while you select, and
canceling brings it back with your text.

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
`~/.config/ocrz0u44/config.toml`:

```sh
mkdir -p ~/.config/ocrz0u44
cp config.example.toml ~/.config/ocrz0u44/config.toml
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
cargo uninstall ocrz0u44
rm -r ~/.cache/ocrz0u44   # OCR models
rm -r ~/.config/ocrz0u44  # settings, if you created them
```

If you set `XDG_CACHE_HOME` or `XDG_CONFIG_HOME`, look there instead. The program
writes nowhere else. The translation model belongs to FLM and stays installed.

## Development

```sh
cargo test --release               # no server needed
OCR_IMAGE=picture.png cargo test --release -- --ignored --nocapture  # needs FLM
```
