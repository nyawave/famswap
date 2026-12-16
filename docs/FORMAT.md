# The `.famchar` format (version 2)

This page describes the file format FamSwap uses to share characters. You don't need any of this to make or install a character (see the [README](../README.md) for that), but it's here for anyone who wants to write their own tools, inspect packages or contribute to FamSwap.

## Design goals

1. **A single file** that is easy to share in a chat or on Nexus.
2. **No game files inside.** Only what the author made: PNG, MP4, encoded voice lines and text rules. The patch is built locally from the player's own copy of the game.
3. **Build independence.** Slots are addressed by asset paths, not by offsets or chunk hashes.
4. **Compactness.** Identical images (e.g. repeated frames) are stored once. Blank slots take 0 bytes.

## Binary layout (little-endian)

| Offset | Size | Field |
|---|---|---|
| 0 | 8 | magic `46 41 4D 43 48 41 52 1A` (`FAMCHAR\x1a`) |
| 8 | 4 | format version, `u32`: 2 if the package has voice lines, otherwise 1 |
| 12 | 4 | flags, `u32` = 0 (reserved) |
| 16 | 8 | manifest length M, `u64` |
| 24 | M | manifest, UTF-8 JSON |
| 24+M | 8 | blob count N, `u64` |
| … | 48·N | table: `offset u64` (absolute), `size u64`, `blake3[32]` |
| … | … | blob data, back to back |

A blob is a file stored as-is: a PNG (already fitted to the slot size by `build`), an MP4 or a voice line (below). Every blob hash is verified on install.

Packages without voice lines are written as version 1, so older FamSwap releases can still install them.

### Voice line blob

| Size | Field |
|---|---|
| 4 | magic `FSV1` |
| 28 | Bink Audio header (`ABEU`): version 1, channels, sample rate, sample count, max block size, output size |
| 4 | stream length S, `u32` |
| S | Bink Audio stream: one `SEEK` section followed by the blocks (`99 99` + size + data; a final partial block uses `FF FF` + size + sample count) |
| 4 | envelope point count E, `u32` |
| 8·E | envelope: amplitude `f32`, time in seconds `f32` |

`build` converts the author's recording to the slot's sample rate and channel count and encodes it, so the installer only has to split the stream into chunks of at most 256 KiB (as many as the line needs) and write the package.

## Manifest

```json
{
  "format": 2,
  "id": "lilith",
  "title": "Lilith Rose",
  "author": "nick",
  "version": "1.0",
  "description": "…",
  "game_build": "4b15b80dfd6e679b",
  "tool_version": "0.1.0",
  "text": {
    "names": {
      "default": { "full": "Lilith Rose", "short": "Lilith" },
      "ja":      { "full": "リリス・ローズ", "short": "リリス" }
    },
    "overrides": { "SYS_MEMO_120_TITLE": { "de": "Lilith Roses Geheimnis" } },
    "replace":   [ { "lang": "en", "find": "Lilith's drink", "replace": "Lilith's potion" } ]
  },
  "textures": {
    "Art/Character/Fam/Texture/T_FAM_CHEERS_A_TYPEA/T_FAM_CHEERS_A_TYPEA_0001": { "blob": 0 },
    "Art/Character/Fam/Mouth/T_FamMouth_STANDBY_A_TYPEA_01_A1": "blank"
  },
  "videos": {
    "Movie/Fam/T_FAM_BOW_A": { "blob": 7 }
  },
  "voices": {
    "Audio/Voice/BAR_TALK_PHASE000_060_000": { "blob": 9 },
    "Audio/Voice/EVE_000_000": "blank"
  },
  "preview": 8
}
```

* A slot key is the asset path under `/Game/Bacchus/` without an extension. Textures live in IoStore `.uasset` packages, voice lines in `.uasset` packages with their audio in a `.ubulk`, videos are `.mp4` files in the pak.
* `"blank"` is a fully transparent texture of the slot's size, or silence as long as the original line.
* `voices` is omitted when empty; it requires format version 2.
* `game_build` is a fingerprint of the game container the package was built against. If it differs from the player's game, the installer only prints a warning.
* `text.names[lang]` holds the full and short name forms. `default` applies to every language without its own entry. Language codes are the game's own (`ja`, `en`, `zh-hans`, `zh-hant`, `ko`, `fr`, `de`, `pt-br`, `es-419`…); the gallery's **Edit character.toml** form lists all 15.
* `text.overrides[key][lang]` replaces a whole line. `text.replace` is a list of plain-text find/replace rules. In both, the language `"*"` matches every language.
* Order of application for each line: name → `replace` → `overrides`.

## Install output

`Content/Paks/~mods/`:

| File | Contents |
|---|---|
| `zzz_FamSwap_P.pak` | uncompressed pak v11: mp4 overrides at the original paths + `FamSwap/famswap.txt` |
| `zzz_FamSwap_P.utoc/.ucas` | uncompressed IoStore TOC v8: patched texture, text table and sound packages plus the sounds' `.ubulk` data (with the original ChunkIds), perfect hash, directory index, container header v5 |
| `zzz_FamSwap_P.json` | install receipt (used by `status`) |

Game files are not modified. Deleting these files (or running `famswap uninstall`) fully restores the original character.
