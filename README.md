# Custom Capes

A client-side Starling native mod that draws capes from a public GitHub
registry. It uses Starling's own player cape model, transform and animation
through the `resolve_player_cape` mod hook. Other players do not need the mod:
they see their own vanilla cape or elytra. Servers need nothing.

The package is source and pinned to Sunrise `26.3` build
`f14184524b217848665731c62b430f22a5b2b8fe` (the `mod-api/player-cape` branch).
It uses only public client hooks and has no mixins. The game build must contain
`resolve_player_cape`; Starling Preview 5 (`819c05ad2e...`) does not, and this
mod cannot render custom capes on it. The hook is proposed upstream so official
Starling builds can use the same native path.

## Install

1. Copy `custom_capes.smod` into the instance's native mod folder (beside
   `options.txt`) and Compile. The launcher builds the source against the pinned
   game build. A `.hmod` from the old Horizon route is not this package.
2. Make sure the instance allows native code and turn the mod on. The mod is
   normally enabled with this line beside `options.txt` in the native mod list:

   ```text
   mod.custom_capes:true
   ```

3. Restart the game. At client setup the mod starts the index fetch. Every
   world join or dimension change refreshes it again with an ETag and downloads
   the local cape if needed. It never writes `horizon-skins.json` or
   `game-wardrobe/`; the game's own wardrobe choice is left alone. The first
   run creates the config at `config/custom_capes/config.json`.

The registry defaults point at the intended Pages/jsDelivr deployment. If the
repository owner or name is different, edit `baseUrl` and `mirrorUrl` in the
config; no rebuild is needed. See `../registry/README.md` for deployment.

## Config

```json
{
  "enabled": true,
  "showOwnCape": true,
  "showOthersCapes": true,
  "preferOfficialCape": false,
  "nameFallback": "always",
  "baseUrl": "https://moarthy2.github.io/moarthy2/",
  "mirrorUrl": "https://cdn.jsdelivr.net/gh/moarthy2/moarthy2@main/"
}
```

- `enabled` turns custom cape rendering and new cape downloads off. Background
  index refreshes may continue; a disabled mod never draws a custom cape.
- `showOwnCape` controls the local player's third-person model;
  `showOthersCapes` controls other players.
- `preferOfficialCape` is false by default. The hook does not expose whether a
  player owns an official cape, so setting this to true disables custom cape
  drawing rather than risk covering one.
- `nameFallback` is `always` (match names for every player) or `offline-only`
  (match a name only when the player's UUID is the offline UUID of that name).
  The hook receives every player's profile UUID and name, so either mode works
  for the local player and other players.
- `baseUrl` is fetched first; `mirrorUrl` is the fallback. Both must be HTTPS and
  end in `/`. They are the only hosts the mod contacts, with redirects refused.
  jsDelivr branch caches can lag behind Pages for up to its edge TTL; Pages is
  authoritative.

The config is re-read before each index refresh. A malformed config is logged
and the defaults are used for that refresh.

## Behaviour

- **Premium UUID**: an entry under `uuids` with your 32-hex UUID wins.
- **Name**: a case-insensitive `names` entry applies to the playing profile,
  subject to `nameFallback`. One `name-` registry upload covers a premium and a
  cracked account with the same name. A UUID entry always wins over a name
  entry. The hook supplies the join UUID and profile name, so no `accounts.json`
  read is needed.
- **Offline/cracked**: the client derives the same offline UUID as the server
  (MD5 of `OfflinePlayer:<name>`, UUID v3). No session, Mojang API, or skin
  request is made.
- **Capes**: the PNG is validated as 64×32 or 128×64, at most 64 KB, and its
  first-16-hex SHA-256 must equal the index path. 128×64 images are sampled down
  to the 64×32 cape area. The decoded 64×64 buffer keeps the cape region in the
  top half and leaves the lower half transparent.
- **Cache**: `<instance>/custom_capes/cache/index.json` and
  `capes/<hash16>.png`. Index refreshes use ETag/If-None-Match. A refresh runs
  at setup, on every world join or dimension change, and every 30 minutes in a
  running world. Cape downloads use two worker threads and retry at 1, 5, then
  30 minutes. Textures are kept in memory in an LRU of 256; cape files untouched
  for 30 days are removed at startup.
- **Native rendering**: for each frame the mod answers `resolve_player_cape`
  with a live 64×64 dynamic texture. The game draws the vanilla player cape
  model, transform and animation with it, and applies the same Skin
  Customization, elytra, invisibility/spectator and stock-cape-layer rules as a
  vanilla cape. The local player and other players use the same hook. No custom
  geometry, overlay, or wardrobe write is used.
- **Data**: all state is under `starling/`: `custom_capes/cache/` and
  `config/custom_capes/config.json`. The mod does not read `accounts.json` and
  does not write the game's wardrobe files.
- **Network**: only `index.json` and `capes/<hash16>.png` are requested.
  Redirects, non-HTTPS URLs, responses over the limits, wrong dimensions, and
  hash mismatches are rejected. Failures are logged once per attempt and never
  crash the game.

## Rendering

- **Local player and other players**: `resolve_player_cape` selects the live
  64×64 dynamic texture. The game copies the top 64×32 half into a shared cape
  slot and draws it with the vanilla player cape model, transform and animation.
- An elytra on the chest still draws instead of the cape, and a cape stock layer
  hidden through `EntityLayers` stays hidden. Invisible and spectator players
  follow the vanilla rules.
- **Title screen**: the panorama preview skips `resolve_player_cape`, so the
  title-screen player preview shows the vanilla cape. Custom capes appear on
  players in a loaded world.
- The hook receives each player's profile UUID and name, so UUID and name
  registry entries both work for remote players.

## Privacy and identity

The registry is public and every cape PNG is public. The mod sends no session
token, chat, or player data; it only asks the two configured hosts for the index
and cape hashes. The host can see the player's IP address and request timing, as
with any HTTPS download. A name entry is not proof of identity: a player can
deliberately use someone else's name. UUID entries are the exact route. Do not
upload private or sensitive images.

## Build and test

The package is source; the launcher or `cargo sunrise-mod build` compiles it
against the pinned Sunrise build. From this directory:

```sh
cargo sunrise-mod build
cargo test --lib
```

The source modules are unit-tested for hashes, identity, index parsing, config,
cache/LRU, validation, retry/backoff, and PNG decoding.

After a registry is live, the ignored round-trip test can be run with:

```sh
CUSTOM_CAPES_LIVE_BASE=https://moarthy2.github.io/moarthy2/ \
CUSTOM_CAPES_LIVE_CAPE=<hash16> \
cargo test --lib -- --ignored live_registry_round_trip
```

## Limitations

- **Requires the hook build.** The mod needs a Starling build with
  `resolve_player_cape`; Preview 5 (`819c05ad2e...`) does not have it. The
  pinned build is `f14184524b...`.
- **Title-screen preview is vanilla.** The panorama path skips the hook.
- **No official cape preference.** Setting `preferOfficialCape` to true disables
  custom capes instead of guessing.
- **No in-game visual test was possible here.** The package compiles against the
  patched API, but visual behaviour on the exact game build needs a manual test.
- The mod is native and unsandboxed; use the same trust rules as any native mod.
- No settings UI is provided; edit the JSON config.
- The mod is client-only and does not change server data or other players'
  clients.
