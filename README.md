# Custom Capes

A client-side Horizon/Starling native mod that draws custom capes from a public
GitHub registry. Other players do not need the mod: they see their own vanilla
cape or elytra. Servers need nothing.

The mod pins Horizon `26.3` at build `db7638b30c531c7f8004fdc5b6946de468db7aac`
and Mixins `e59da9094f0c2fdda6c627fe9eff22dec6a906f0`. Build it against those
exact revisions.

The package has no `[native.mixin]`; it uses only public client hooks. For the
local player it writes the game's own cape choice and PNG, so the native cape
path draws it, including over an elytra. Other players are drawn with an
additive overlay because the public hooks expose no way to change their cape
texture.

## Install

1. Copy `custom_capes.hmod` into the instance's `horizon-native-mods/` folder
   (beside `options.txt`) and Compile. Native mods use the flat `.hmod` package;
   the launcher compiles the source for the instance. A `.hnmod` is Starling's
   old native mod format, which no longer compiles: only the flat `.hmod` is a
   native mod. The source tree keeps the historical wrapper under `legacy/`
   for reference; it is not part of this package and must not be installed.
2. Make sure the instance allows native code and turn the mod on. The mod is
   normally enabled with this line beside `options.txt` in `horizon-mods.txt`:

   ```text
   mod.custom_capes:true
   ```

3. Restart the game. At client setup the mod starts the index fetch. Every
   world join or dimension change refreshes it again with an ETag, downloads
   the local cape if needed, and writes the native wardrobe choice. The first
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
- `preferOfficialCape` is false by default. The render hooks do not expose
  whether a player owns an official cape, so setting this to true disables
  custom cape drawing rather than risk covering one.
- `nameFallback` is `always` (match names for every player) or `offline-only`
  (match a name only when the player's UUID is the offline UUID of that name).
  The client render hook does not receive another player's real UUID, so
  `offline-only` skips name lookups for other players; the local player is still
  matched through its real UUID.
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
  entry. The selected profile comes from `accounts.json`; without it, the join
  UUID and an existing profile key are used.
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
- **Native choice**: the resolved PNG is written to
  `game-wardrobe/images/<sha256>.png` and only the playing profile in
  `horizon-skins.json` gets `{"local":"<sha256>"}`. Other profiles are never
  written. The game reads this choice when it loads or leaves the wardrobe, so
  a change detected in a running world is used the next time the game loads it.
  The mod leaves `"hidden"` choices alone, so Hide Cape stays hidden. A one-time
  migration removes local capes installed by older builds on unrelated
  profiles.
- **Data**: all state is under `starling/`: `custom_capes/cache/`,
  `config/custom_capes/config.json`, `game-wardrobe/images/`, and the game's
  `horizon-skins.json`. The selected account name, UUID, and provider are read
  from the game's private `accounts.json`; tokens are never read.
- **Network**: only `index.json` and `capes/<hash16>.png` are requested.
  Redirects, non-HTTPS URLs, responses over the limits, wrong dimensions, and
  hash mismatches are rejected. Failures are logged once per attempt and never
  crash the game.

## Rendering

- **Local player**: the mod hands the PNG to the game's own wardrobe. The
  native cape layer draws it on the player model and over an elytra. Transparent
  pixels and the original cape geometry behave as the game intends.
- **Other players**: the public render hook exposes no cape texture, so the mod
  samples each cape PNG into a 10×16 color grid for each main face and draws
  those cells as small opaque quads with the game's white sprite. It does not
  use the shared `horizon/modimage` slot and needs no mixin.
- The overlay quads use the vanilla cape transform, positioned at the player's
  feet with the player's body turn, and sit half a texel behind the vanilla cape
  plane so the two do not z-fight. The cape angles with walking and idle
  motion, approximately as the vanilla cape does.
- Transparent cells are skipped. The thin side, top, and bottom faces of the
  cape box are not drawn. The vanilla cape or elytra is still drawn underneath.

## Privacy and identity

The registry is public and every cape PNG is public. The mod sends no session
token, chat, or player data; it only asks the two configured hosts for the index
and cape hashes. The host can see the player's IP address and request timing, as
with any HTTPS download. A name entry is not proof of identity: a player can
deliberately use someone else's name. UUID entries are the exact route. Do not
upload private or sensitive images.

## Build and test

From this directory:

```sh
HORIZON_SDK_BASE=/tmp/opencode/sdk-base cargo horizon-mod build
cargo horizon-mod check target/horizon-mod/custom_capes.hmod
cargo test --lib --offline
```

`cargo horizon-mod check` validates the package and prints its SHA-256; it does
not execute native code. The source modules are unit-tested for hashes, identity,
index parsing, config, cache/LRU, validation, retry/backoff, PNG decoding, and
pattern sampling and cape-cell placement.

After a registry is live, the ignored round-trip test can be run with:

```sh
CUSTOM_CAPES_LIVE_BASE=https://moarthy2.github.io/moarthy2/ \
CUSTOM_CAPES_LIVE_CAPE=<hash16> \
cargo test --lib --offline -- --ignored live_registry_round_trip
```

## Limitations

- **Remote players cannot use the native path.** The client exposes no other
  player's equipment or cape texture, so their cape is the overlay and the
  vanilla cape or elytra remains underneath. The overlay does not inspect an
  elytra and approximates walking and idle movement only.
- **One native choice per account.** Only the playing profile receives the
  registry cape. Other profiles keep their own game choices.
- **No official cape preference.** Setting `preferOfficialCape` to true disables
  custom capes instead of guessing.
- **Remote UUIDs are not available.** Names are matched with the offline UUID
  under `nameFallback: always`; with `offline-only`, other players' names are
  skipped. A UUID-only registry entry for another premium player cannot be
  matched by the client.
- **No invisibility or spectator detection.** `entity_is_invisible` and
  `entity_spectator` are server-only. The render hook can still run for an
  invisible player's layer pass, so a custom cape may draw on an invisible
  body.
- **No in-game visual test was possible here.** The package compiles and passes
  the static checks, but visual behaviour on the exact game build needs a manual
  test.
- The mod is native and unsandboxed; use the same trust rules as any native mod.
- No settings UI is provided; edit the JSON config.
- The mod is client-only and does not change server data or other players'
  clients.
