# Marcterm's Freya Terminal fork

This crate vendors Freya Terminal `0.6.0-alpha.5` from [Freya revision e154b2d](https://github.com/freya-rs/freya/tree/e154b2d1dd9da002a7d7791be88dcbe5ef1367dc/crates/freya-terminal) under the original MIT license. The workspace patch makes it available through the existing `freya::terminal` API. `rio-vt` still comes from crates.io.

Terminals with scrollback show Freya's draggable scrollbar. Set `Terminal::show_scrollbar(false)` to hide it without disabling wheel scrolling.

Rio parses and places images in the terminal grid. Freya keeps the decoded images and draws the visible placements with Skia, clipped to their terminal pane.

- Sixel and single-sequence iTerm2 OSC 1337 `File` with `inline=1`
- Direct Kitty graphics, including chunked uploads, regular placements, and deletion
- No Kitty file, temporary file, or shared memory transfers. Use `kitten icat --transfer-mode=stream image.png`.
- Kitty Unicode placeholder placements, animation, and multipart iTerm2 uploads are not supported.
