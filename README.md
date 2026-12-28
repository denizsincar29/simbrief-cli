# simbrief-cli

A small, unofficial Rust companion for SimBrief, designed for blind flight simulator players and keyboard-only use. For simulation only, not for real-world flight planning.

## Install from source

Install stable Rust, then run:

```sh
cargo install --path .
```

The executable is called `simbrief`. It uses ordinary terminal text, no full-screen interface, no color and no moving progress indicators. The interactive editor is based on rustyline, not a menu or TUI.

## Airport lookup

```sh
simbrief airports search led
simbrief airports search Pulkovo
simbrief airports search пулково
simbrief airports search Москва
simbrief create arh svo --no-open
simbrief create "Архангельск" "Шереметьево"
```

The embedded starter index includes 62 airports with English names, IATA codes and selected Russian aliases. A full worldwide index can be downloaded from the public-domain OurAirports dataset:

```sh
simbrief airports update
simbrief airports update --file airports.csv
```

The downloaded index is cached locally; searches after import do not contact the network. The starter translations are merged into matching records. Other airports may have localized search keywords from OurAirports, but Russian names are not guaranteed worldwide. The index is not an authoritative list of airports supported by a particular simulator, and four-letter unknown codes can be entered directly.

In interactive mode, type an IATA code, airport name or city and press Tab to complete to ICAO. If several airports match, the terminal editor lists options (Tab again if needed); enter a specific code. Enter accepts an unambiguous result without requiring Tab. Up/Down navigate session history. No persistent input history is stored.

If line redraws interfere with your screen reader, use `simbrief interactive --plain` for standard input. Airport search and resolution still work, but terminal Tab completion and editor history are disabled. Non-terminal input automatically uses this mode.

## Create a plan

```sh
simbrief create ULAA UUEE --aircraft A320
simbrief create ULAA UUEE --aircraft A320 --flight-level 340 --no-open
simbrief interactive
```

The first command launches an officially supported SimBrief dispatch link. Sign in if necessary and generate the flight in your browser. The second prints the link instead. Omitting route, alternate or flight level leaves them to SimBrief. This program does not generate an OFP by itself and does not ask for your Navigraph credentials.

In interactive mode, the final prompt is `Link action (open/copy/print) [open]`:
- Enter or `o`: open the default browser.
- `c`: copy the exact URL to the system clipboard, without spaces, terminal padding or a newline.
- `p`: print the URL and exit without opening a browser.

Clipboard copying uses the built-in Windows `clip.exe` or macOS `pbcopy`. On Linux, install `wl-clipboard` for Wayland or `xclip`/`xsel` for X11. If copying or browser launching fails, the URL is still printed and an error is reported. Use `simbrief interactive --no-open` to skip the final prompt and only print the link. Redirected input retains the existing non-interactive behavior and does not ask for a link action.

Run `simbrief create --help` for the additional options.

## Retrieve and read a generated plan

```sh
simbrief latest --username YOUR_NAVIGRAPH_ALIAS
simbrief latest --pilot-id 123456
simbrief show
simbrief show --field general.route
simbrief export --format json --output plan.json
simbrief export --format text
```

The latest command contacts SimBrief once per invocation and saves the returned plan in the local application data directory under `simbrief-cli/latest.json`. This replaces the previous cached plan. Show and export read the cache without a network request. Exports refuse to overwrite existing files. The cache and exports may contain private flight-plan details, so check before sharing them.

## Design

- Plain sequential prompts with no terminal redraws.
- Normalized ICAO codes and URL-encoded query parameters.
- JSON v2 import, explicit user-triggered requests, no background polling.
- Text summary and access to arbitrary fields from the cached JSON.
- Windows, Linux and macOS intended; not yet tested on each platform.

## Documentation

- [OurAirports public-domain data](https://ourairports.com/data/)
- [OurAirports CSV dictionary](https://ourairports.com/help/data-dictionary.html)
- [SimBrief dispatch redirect guide](https://forum.navigraph.com/t/dispatch-redirect-guide/5299)
- [Fetching a user's latest OFP](https://forum.navigraph.com/t/fetching-a-users-latest-ofp-data/5297)

Future work: a fully keyboard-accessible generation flow using the official SimBrief generation API, subject to approval/credentials from Navigraph. No unsupported endpoint or password scraping is used.
