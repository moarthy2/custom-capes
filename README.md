# Custom Capes

A client-side Starling native mod that draws custom capes from a public
GitHub registry. Other players do not need the mod: they see their own vanilla
cape or elytra. Servers need nothing.

The mod is a source `.smod` pinned to Sunrise `26.3` build
`f14184524b217848665731c62b430f22a5b2b8fe` (the `mod-api/player-cape` branch).
It uses only public client hooks and has no mixins. For the local player it
writes the game's own cape choice and PNG, so the native cape path draws it,
including over an elytra. Other players are drawn with the exact vanilla cape
model and animation through `resolve_player_cape`.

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
- `preferOfficialCape` is false by default. The cape hook does not expose
  whether a player owns an official cape, so setting this to true disables
  custom cape drawing rather than risk covering one.
- `nameFallback` is `always` (match names for every player) or `offline-only`
  (match a name only when the player's UUID is the offline UUID of that name).
  The cape hook receives the player's profile UUID, so either mode works for
  other players; the local player is still matched through its real UUID.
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
- **Other players**: `resolve_player_cape` selects the live 64×64 dynamic
  texture. The game draws it with the vanilla player cape model, transform and
  animation, and applies the same elytra and Skin Customization rules as a
  normal cape. No overlay geometry is used.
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
cargo test --lib --offline
```

The source modules are unit-tested for hashes, identity, index parsing, config,
cache/LRU, validation, retry/backoff, and PNG decoding.

After a registry is live, the ignored round-trip test can be run with:

```sh
CUSTOM_CAPES_LIVE_BASE=https://moarthy2.github.io/moarthy2/ \
CUSTOM_CAPES_LIVE_CAPE=<hash16> \
cargo test --lib --offline -- --ignored live_registry_round_trip
```

## Limitations

- **One native choice per account.** Only the playing profile receives the
  registry cape. Other profiles keep their own game choices.
- **No official cape preference.** Setting `preferOfficialCape` to true disables
  custom capes instead of guessing.
- **No invisibility or spectator detection.** `entity_is_invisible` and
  `entity_spectator` are server-only. The cape hook can still run for an
  invisible player's layer pass, so a custom cape may draw on an invisible
  body.
- **No in-game visual test was possible here.** The package compiles against the
  patched API, but visual behaviour on the exact game build needs a manual test.
- The mod is native and unsandboxed; use the same trust rules as any native mod.
- No settings UI is provided; edit the JSON config.
- The mod is client-only and does not change server data or other players'
  clients.
