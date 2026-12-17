# FamSwap

**Put your own character into Drunken Goddess Reflux (PUKEY GODDESS SHOT TRICK).**

<p align="center">
  <img src=".github/assets/character-swap.gif" alt="The game's heroine swapped for a series of custom characters with FamSwap" width="736">
</p>

FamSwap is a small, fast, open-source patcher (written in Rust) that swaps out the game's heroine, Femme Soule, for a character *you* made: her video animations, sprites, lip-sync mouths, portraits, event art, all 709 of her voice lines and even her name in all 15 languages. Everything else in the game stays exactly as it was.

> **One game, two names.** On the US Steam store, and among most players, the game is known as **Drunken Goddess Reflux**; its original title is **PUKEY GODDESS SHOT TRICK**. It is the same game, so FamSwap works with either version. Its files keep the original name (`PUKEY_GODDESS_SHOT_TRICK.exe`, `PUKEY_GODDESS_SHOT_TRICK\Content\Paks\`) whichever title your store shows.

Whether you just want to install a character someone shared, or you want to draw and animate your own, this tool has you covered. 💖

📥 [Download the latest release](https://github.com/nyawave/famswap/releases/latest) · 📣 News and updates: [Telegram channel](https://t.me/xcovers)

---

## ✨ Highlights

- **Your game files are never modified.** The mod is installed as separate files in `Content/Paks/~mods/` and removed with one command.
- **One file per character.** Characters are shared as a single `.famchar` file containing only the creator's art, videos and a manifest. No original game assets are included, so the game's files never get passed around. The patch is built on each player's machine from their own copy of the game.
- **Friendly tooling for creators.** A project template with the originals for reference, a side-by-side "original ↔ yours" gallery in your browser, automatic size/codec/duration checks, a preview of every line of text with the new name, and a video converter that outputs exactly what the game expects.
- **Partial swaps welcome.** Replace only the videos, only the voice, only the name, or everything. Anything you don't provide stays original.
- **Drag-and-drop friendly.** No console needed for the common tasks.

---

## 🎮 For players: installing a character

1. Download `famswap.exe` from the [latest release](https://github.com/nyawave/famswap/releases/latest) and put it into the game folder (next to `PUKEY_GODDESS_SHOT_TRICK.exe`).
   On Steam, the quickest way there is right-click the game in your library → **Manage** → **Browse local files**.
2. Drag the `.famchar` file onto `famswap.exe`. Installation takes a few seconds while textures are re-encoded for the game.
3. Launch the game and enjoy!

Prefer the command line? Here you go:

```bat
famswap install Lilith.famchar            :: install (replaces any previously installed character)
famswap install Lilith.famchar --quality best
famswap status                            :: show which character is installed
famswap uninstall                         :: bring Femme Soule back
famswap info Lilith.famchar               :: peek inside a package (also extracts its cover image)
```

If `famswap.exe` isn't in the game folder, just point it there with `--game "D:\Games\PUKEY GODDESS SHOT TRICK"`. FamSwap looks for the original title's folder in the default Steam libraries; if your copy is installed under a different folder name (e.g. *Drunken Goddess Reflux*), pass that folder with `--game` instead.

---

## 🎨 For creators: making a character

The whole workflow in a nutshell:

```bat
famswap new Lilith          :: create a project: character.toml, folders, originals in reference/, slots.html gallery
:: ... draw, animate, drop your files in ...
famswap check Lilith        :: validate everything + refresh the slots.html gallery
famswap mouths Lilith       :: cut lip-sync bases from your idle videos → mouth_base/
famswap names Lilith        :: preview every line where the name changes → names_preview.tsv
famswap build Lilith        :: → lilith.famchar, the file you share
famswap install lilith.famchar
```

> **Tip:** you can skip the console entirely. Drag an empty folder onto `famswap.exe` to create a project in it, and drag a project folder onto it to build the `.famchar`.

### Project layout

```
Lilith/
  character.toml     ← title, author, character name per language, settings
  slots.json         ← slot list (generated)
  slots.html         ← gallery: original on the left, yours on the right, plus any issues
  preview.png        ← package cover (optional)
  voice_script.tsv   ← every voice line with its length and text in all languages
  reference/         ← originals for reference (never included in the package)
  sprites/ mouth/ portrait/ events/ endings/ paintings/ theme/ videos/ videos/cutscenes/ voice/  ← YOUR files
```

Each of your files goes at the same path as its original in `reference/`, just without the `reference/` prefix:

`reference/sprites/T_FAM_CHEERS_A_TYPEA/T_FAM_CHEERS_A_TYPEA_0001.png` → `sprites/T_FAM_CHEERS_A_TYPEA/T_FAM_CHEERS_A_TYPEA_0001.png`

Anything missing from your project simply stays original, so feel free to start small (say, only the videos) and grow from there.

### The gallery

`check`, `build` and `mouths` all write `slots.html`, your best friend while working on a character. It lists every slot with the original next to yours, and puts everything that needs attention right at the top.

- Open a slot to compare side by side, with a swipe, onion skin or difference view.
- Videos play in sync and can be stepped frame by frame. Nothing plays until you open a slot, so the page stays light.
- Voice lines show both waveforms, both players and the line's text in every language. Search finds lines by their text too.
- **Edit character.toml** opens a form for package info, image fitting, blank slots, names in every language, line overrides and replacements, with a live preview of the file. **Save** writes it straight back to your project (Chrome/Edge; other browsers download the file instead).
- Previews are cached in `.famswap-cache/` inside the project. Video posters and lip-sync previews need ffmpeg.

### Images

- PNG with transparency works best (webp/jpg/tga/bmp are fine too). Ideally, match the original's exact size.
  If the size differs, the image is fitted according to `fit` in `character.toml`: `contain` (fit inside, the default), `cover`, `stretch` or `exact` (treat a mismatch as an error).
- **Position matters.** Sprites are full-screen 1920×1080 layers drawn over the scene, so your character should stand where the original does. The easiest way is to draw on top of the frame from `reference/`.
  In-game, each sprite frame only draws the rectangle around the original art. Don't worry if your art goes outside it: the installer automatically widens that sprite to the whole texture so nothing gets cut off.
- `FRONT`/`BACK` are two layers of the same animation: what's in front of the glass/table (like hands) and what's behind it.
- Mouths (`mouth/`) are drawn over the idle videos for lip-sync (see [Lip-sync](#lip-sync)). If you replaced the idle videos, the old mouths will look off, so either draw your own or make them transparent with `blank = ["mouth/*"]`.
- If only some frames of an animation are replaced, `check` will let you know, since the remaining frames would flash the original.

### Videos

- MP4, **H.264** (avc1), yuv420p, same size and FPS as the original (mostly 2560×1440 at 24 fps).
- The background must be **pure green `#00FF00`**: the game removes it with a chroma key. Avoid bright green on the character itself.
- Try to keep the original duration, since the game waits for each clip to finish. `check` reports differences above 0.15 s.
- **Keep the face where the original has it** in the lip-sync clips (`T_FAM_STANDBY_A_TYPEA_01`–`13` and `T_FAM_CHEERS_A_TYPEA_Still`). The game draws the `mouth/` overlays at fixed coordinates that follow the original head motion frame by frame (`DA_FamMouthTable`), so a zoomed or shifted face ends up with a mouth in the wrong place.

FamSwap includes a converter (requires [ffmpeg](https://ffmpeg.org) in your PATH) that matches size, FPS and frame count, and adds the green background and a silent audio track just like the originals:

```bat
famswap video lilith_bow.mov  --slot T_FAM_BOW_A -o Lilith\videos\T_FAM_BOW_A.mp4      :: .mov/.webm with alpha
famswap video frames\         --slot T_FAM_BOW_A -o Lilith\videos\T_FAM_BOW_A.mp4      :: folder of PNG frames
famswap video render.mp4 --key 0xFFFFFF --slot T_FAM_BOW_A -o ...                     :: key out a white background
```

### Lip-sync

While the character talks, the game stretches a mouth texture into a fixed rectangle over the idle video (`T_FAM_STANDBY_A_TYPEA_01`–`13`, `T_FAM_CHEERS_A_TYPEA_Still`), and that rectangle follows the head frame by frame (`DA_FamMouthTable`). That gives two simple rules:

- **The mouth drawn in your video must fit inside that rectangle.** Frame the face like the original clip, and keep the closed mouth small and neutral.
- **Each overlay must fully cover the video's mouth.** Transparent parts of the overlay let the video's own mouth show through.

To make this easy, `famswap mouths <project>` (requires ffmpeg) cuts each rectangle out of your idle video and saves it to `mouth_base/` at the texture's size. Paint the open or closed mouth over it and save it to `mouth/` under the same name, and the skin will match the video perfectly. `mouth_base/context/` shows the rectangle outlined on a wider crop for orientation.

`check` warns you when a video's mouth runs past the rectangle or shows through an overlay. In `slots.html`, the **On face** view of a mouth slot shows the overlay composited on your video with the rectangle outlined.

### Voice

Every line she speaks is a slot in `voice/`, named after the game's own line key (`voice/BAR_TALK_PHASE000_060_000.wav`). `voice_script.tsv` lists them all with the original length and the text in every language; open it in a spreadsheet and record from it.

- WAV, FLAC, OGG or MP3, any sample rate, mono or stereo. The file may use any of these extensions (`voice/BAR_TALK_PHASE000_060_000.flac` works too).
- On build, the line is converted to the original's sample rate and channel count and encoded into the game's own format (Bink Audio), so the package carries compressed audio rather than your WAVs.
- Try to stay close to the original length: the game times subtitles and animations to it. `check` warns when a line is more than half a second and 25% off, clips, or is nearly silent.
- `blank = ["voice/*"]` silences lines you don't replace, for a character with no voice or only a few lines of her own.
- `voice_quality = 1…10` in `character.toml` trades size for quality (default 8, a bit above the game's own bitrate).
- `famswap new` with `--reference all` puts the originals in `reference/voice/` as WAV, so you can listen to them in the gallery.

### Name

Set the name in `character.toml`:

```toml
[names.default]          # used for every language without its own section
full = "Lilith Rose"     # replaces "Femme Soule"
short = "Lilith"         # replaces "Femme"

[names.ja]
full = "リリス・ローズ"
short = "リリス"

[names.ko]
full = "릴리스 로즈"
short = "리리"
```

- The full name, the short name, and their UPPER and lower case forms are replaced, whole words only.
- Korean particles (이/가, 은/는, 을/를, 과/와, 이랑/랑, 이라고/라고…) are adjusted to the new name automatically.
- For languages with grammatical cases or suffixes (e.g. Turkish `Femme'in`), you can fine-tune individual lines. Grab the line key from `names_preview.tsv`:

```toml
[overrides.SYS_MEMO_120_TITLE]
de = "Lilith Roses Geheimnis"

[[replace]]              # free-form find/replace, applied after the name swap
lang = "en"
find = "Lilith's drink"
replace = "Lilith's potion"
```

For reference, the original names are: ja `ファム・スール/ファム`, zh-hans `梵·醺儿/梵`, zh-hant `法姆・蘇爾/法姆`, ko `팜 술/팜`, fr `Femme Soûle/Femme`, and `Femme Soule/Femme` in most other languages.

---

## 📋 What can be replaced

| Group | Slots | In-game format | Project folder |
|---|---|---|---|
| Video animations (idle, toast, drinking, puking, reactions, bow…) | 54 | MP4 H.264 2560×1440, 24 fps, green background | `videos/` |
| Sprites: flipbook animation frames (FRONT/BACK layers) | 158 | BC7 / DXT5, 1920×1080, 1280×720, 720×720… | `sprites/` |
| Lip-sync mouths over the idle videos | 24 | BC7, small | `mouth/` |
| Full-body portraits | 2 | BC7 2220×4312 | `portrait/` |
| Event CGs she appears in | 19 | BC7 1920×1080 | `events/` |
| Ending thumbnails featuring her | 8 | BC7 | `endings/` |
| Her paintings on the walls in search mode | 3 | DXT1 1920×1080 + mips | `paintings/` |
| Cutscenes and the opening (EN/JP/SC) she appears in *(optional)* | 11 | MP4 | `videos/cutscenes/` |
| Color theme: pink dialogue ribbon, light/shadow scene overlays, "next" icon *(optional)* | 5 | BC7 / DXT5 | `theme/` |
| Her voice lines | 709 | Bink Audio, 48 kHz, mono (10 are stereo) | `voice/` |
| Her name in text ("Femme Soule" / "Femme" and translations) | 615 lines in 8 tables | `DA_LocalizeTextData_*` | `character.toml` |

The full list, with sizes and a description of every slot, lives in [docs/SLOTS.md](docs/SLOTS.md) (or run `famswap slots`).

The slot list was verified against the dependency graph of all 5363 packages, all ~1000 game textures and the frames of every video, so you can be confident nothing of hers is left behind.

**Left untouched on purpose:** other characters (souls/ghosts, the rabbit), the player, backgrounds, UI, music and sound effects, scene color grading for her scenes (`T_LevelLook_LUT_*_Fam`), the credits (her name appears there next to the voice actress), and game logic.

---

## 📦 The `.famchar` format

A single binary file: a header, a JSON manifest, a blob table and the blobs themselves (the author's PNG/MP4 files and encoded voice lines, with identical files stored only once). Slots are addressed by stable asset paths (`Art/Character/Fam/Texture/...`) rather than offsets into the game archives, so a package isn't tied to a specific game build and contains no original data. Every blob is integrity-checked with BLAKE3.

Curious about the details? See [docs/FORMAT.md](docs/FORMAT.md).

## 🔧 How it works

For the technically curious:

- **The game** runs on UE 5.8 and uses IoStore (`.utoc` v8 / `.ucas`, Oodle) plus a `.pak` v12 holding the videos. No encryption.
- **Videos** are stored uncompressed in the pak. The mod places its MP4 files at the same paths in `zzz_FamSwap_P.pak`; the `_P` suffix gives it priority over the original.
- **Textures** are cooked `UTexture2D` assets with a single inline mip. The patcher locates the payload in the zen package, encodes the author's image into the same format (BC7/DXT5 via the ISPC Texture Compressor) and replaces the bytes in place. Sizes, Paper2D sprite assets and materials all stay valid.
- **Sprite frames** are Paper2D sprites whose baked geometry is trimmed to the original art. When the author's image has pixels outside that area, the matching `*_Sprite` package is patched in place, widening its quad to the full texture with the same texel-to-world scale.
- **Voice lines** are cooked `USoundWave` packages whose audio is Bink Audio (`BINKA`) in a separate `.ubulk`, split into seekable chunks of up to 256 KiB; the game plays nothing from a larger chunk. FamSwap has its own Bink Audio encoder and decoder. On install it rebuilds the package around the new stream: duration, sample count, the amplitude envelope used for lip-sync, the chunk table and bulk data map. A line longer than the original gets as many chunks as it needs. Rebuilding all 709 original lines from their decoded streams gives byte-identical packages.
- **The name** isn't stored in `.locres` but in the game's own `DA_LocalizeTextData_*` tables: unversioned properties `Languages[15]` + `{Key, Texts[15]}`. The table is re-serialized and the export size in the export map is updated.
- **Patched packages** are written into a separate IoStore container `zzz_FamSwap_P.utoc/.ucas`: uncompressed, with a UE-style perfect hash table, a directory index and a container header (package store v5) holding copies of the original packages' entries.
- **`famswap self-test`** checks reading and writing against your game files: text tables rebuild byte-for-byte, the package store matches, the hash function resolves all 5970 chunks with the original seeds, all 224 textures encode to the exact expected size, and all 709 voice lines decode, rebuild into byte-identical packages and take a longer stream split into more chunks.

---

## 🛠️ Building from source

**Windows** (the game's main platform):

1. Install [Rust](https://rustup.rs) (toolchain `stable-x86_64-pc-windows-msvc`; the installer will offer to set up Visual Studio Build Tools).
2. In the project folder, run `cargo build --release`. Your binary will be at `target\release\famswap.exe`.

**Linux / Steam Deck:** `cargo build --release` (needs `g++` to link libstdc++). A prebuilt Linux binary is also available on the [releases page](https://github.com/nyawave/famswap/releases/latest) (run `chmod +x famswap-linux-x86_64` after downloading).

Run the tests with `cargo test --release`.

CI (`.github/workflows/build.yml`) runs the tests and builds `famswap.exe` and the Linux binary on every push to `main` and every pull request; the binaries are attached to each run as artifacts. Pushing a `v*` tag also publishes them as a GitHub release.

---

## ⚠️ Known limitations

- Tested on game version 1.0.2 (Steam build 27430232, UE `5.8-CL-58902052`). After a game update, run `famswap check <project> --rescan`. Slots that no longer exist are skipped with a warning.
- Only one custom character can be installed at a time; a new install replaces the previous one.
- If another mod also changes `DA_LocalizeTextData_*`, whichever loads last wins (FamSwap uses the `zzz_` prefix to load late).

## 🩺 Troubleshooting

**The character didn't change.**
Check that `PUKEY_GODDESS_SHOT_TRICK\Content\Paks\~mods\` contains `zzz_FamSwap_P.pak/.utoc/.ucas`, and look for `zzz_FamSwap_P` in the game log at `%LOCALAPPDATA%\PUKEY_GODDESS_SHOT_TRICK\Saved\Logs\*.log`.

**Old frames flicker during an animation.**
Not every frame of that animation was replaced. `famswap check` will show you which ones are missing.

**There's a green fringe around the video.**
Soften the alpha edges or add a thin dark outline. Chroma keying doesn't handle semi-transparent green well.

**I want everything back the way it was.**
Run `famswap uninstall` (or simply delete the `~mods` folder).

---

## 🤝 Contributing

Contributions of all sizes are very welcome! Some ideas:

- 🐛 **Found a bug?** [Open an issue](https://github.com/nyawave/famswap/issues) with what you did, what you expected and what happened. The output of `famswap self-test` and the game build you're on help a lot.
- 🎮 **Game got updated and something broke?** Please report it; slot lists and format details may need a refresh.
- 📖 **Docs unclear?** Improvements to this README, [docs/SLOTS.md](docs/SLOTS.md) or [docs/FORMAT.md](docs/FORMAT.md) are just as valuable as code.
- 💡 **Have an idea?** Open an issue to discuss it before starting on bigger changes.

Before sending a pull request, please make sure `cargo test --release` passes and the code is formatted with `cargo fmt`.

## 💌 Sharing characters

Made something you're proud of? Share the `.famchar` file! Fan art of your favorite characters is welcome. If you use art made by someone else, credit the artist and respect their wishes. The one hard rule: **never put the game's own assets into a `.famchar`**. The format deliberately keeps them out, so please keep it that way.

## 📣 Stay in touch

Release announcements and news are posted in the [Telegram channel](https://t.me/xcovers). Bugs and feature requests are best filed as [GitHub issues](https://github.com/nyawave/famswap/issues).

## 🙏 Acknowledgements

FamSwap stands on the shoulders of some great open-source projects, including:

- [intel_tex_2](https://crates.io/crates/intel_tex_2) (ISPC Texture Compressor) for BC7/DXT encoding
- [oozextract](https://crates.io/crates/oozextract) for Oodle decompression
- [texture2ddecoder](https://crates.io/crates/texture2ddecoder) for decoding the original textures
- [image](https://crates.io/crates/image), [blake3](https://crates.io/crates/blake3), [clap](https://crates.io/crates/clap), [serde](https://crates.io/crates/serde) and friends

## 📄 License

FamSwap is released under the [MIT License](LICENSE). Use it, fork it, build on it!

The license covers FamSwap's own code and documentation only. Characters made with it belong to their authors, and the game and its assets belong to their respective owners.

## Disclaimer

FamSwap is an unofficial, fan-made tool and is not affiliated with or endorsed by the developers or publishers of Drunken Goddess Reflux (PUKEY GODDESS SHOT TRICK). You need your own legitimate copy of the game to use it.
