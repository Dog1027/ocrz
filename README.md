# ocrz0u44

Select an area of the screen, read the English text in it, and see a Traditional
Chinese translation in a small window. OCR and translation both run on your own
machine.

## How it works

With `--ocr`:

1. The desktop's own screenshot UI opens, and you select an area.
2. [`ocrs`](https://github.com/robertknight/ocrs) reads the text on the CPU.
3. A local [FastFlowLM](https://github.com/FastFlowLM/FastFlowLM) (FLM) server
   translates it through its OpenAI-compatible API. The translation appears as
   it is generated.

Without it, an empty window opens for text you type or paste. Its capture button
starts the same steps: the window hides while you select an area, and canceling
brings it back with your text.

The program does not stay in the background. Closing the window ends it.

## Requirements

- Linux with a desktop that provides the XDG screenshot portal (developed on
  GNOME with Wayland)
- Rust and a C compiler
- FLM running on port 52625 with the `translategemma:4b` model
- The Noto Sans CJK TC font

## Usage

```sh
cargo run --release                 # open an empty window
cargo run --release -- --ocr        # select an area of the screen
cargo run --release -- picture.png  # read an image file
```

In the empty window, type or paste English text and press `Ctrl+Enter`.

After building, you can also run `target/release/ocrz0u44` directly.

The first OCR downloads two models (about 12 MB) into `models/`. After that,
OCR works offline.

## The window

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

Edit `config.toml`. Changes apply to the next translation.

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
- The project path is fixed at compile time. Rebuild after moving the folder.

## Development

```sh
cargo test --release               # no server needed
OCR_IMAGE=picture.png cargo test --release -- --ignored --nocapture  # needs FLM
```
