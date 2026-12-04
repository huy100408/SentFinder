#!/usr/bin/env bash
# curl -fsSL https://raw.githubusercontent.com/huy100408/SentFinder/main/scripts/install-macos.sh | bash
set -euo pipefail

say()  { printf '\033[1;34m==>\033[0m %s\n' "$*"; }
ok()   { printf '\033[1;32mOK:\033[0m %s\n' "$*"; }
warn() { printf '\033[1;33mNote:\033[0m %s\n' "$*" >&2; }
die()  { printf '\033[1;31mError:\033[0m %s\n' "$*" >&2; exit 1; }

cleanup() {
  if [[ -n $stage ]]; then rm -rf "$stage"; fi
  if [[ -n $mount_point ]]; then
    hdiutil detach "$mount_point" -quiet || { warn "Could not detach $mount_point"; return; }
  fi
  rm -rf "$scratch"
}

# Parse JSON with macOS JavaScript for Automation; no jq, Python, or Xcode required.
asset_url() {
  osascript -l JavaScript - "$scratch/release.json" "$1" <<'JXA'
ObjC.import('Foundation');
function run(argv) {
  const data = $.NSData.dataWithContentsOfFile(argv[0]);
  const text = ObjC.unwrap($.NSString.alloc.initWithDataEncoding(data, $.NSUTF8StringEncoding));
  const asset = JSON.parse(text).assets.find(a => a.name === argv[1]);
  return asset ? asset.browser_download_url : '';
}
JXA
}

download_checked() {
  local file=$1 url=$2 checksum_url=$3 expected actual
  curl -fsSL --retry 2 "$checksum_url" -o "$scratch/$file.sha256"
  curl -fsSL --retry 2 "$url" -o "$scratch/$file"
  read -r expected _ < "$scratch/$file.sha256"
  actual=$(shasum -a 256 < "$scratch/$file")
  [[ $expected =~ ^[[:xdigit:]]{64}$ && $expected == "${actual%% *}" ]] || die "SHA-256 mismatch for $file"
}

install_app() {
  local source=$1 attributes
  [[ -d $source ]] || die "SentFinder.app is missing in $source"
  mkdir -p "$app_dir"
  stage=$(mktemp -d "$app_dir/.sentfinder-install.XXXXXX")
  ditto "$source" "$stage/SentFinder.app"
  attributes=$(xattr -r "$stage/SentFinder.app")
  if [[ $attributes == *com.apple.quarantine* ]]; then xattr -dr com.apple.quarantine "$stage/SentFinder.app"; fi
  rm -rf "$app_dir/SentFinder.app"
  mv "$stage/SentFinder.app" "$app_dir/SentFinder.app"
  ok "Installed $app_dir/SentFinder.app"
}

build_source() {
  local ref=${SENTFINDER_REF:-main} sf_home=${SENTFINDER_HOME:-$HOME/.sentfinder}
  local repo='https://github.com/huy100408/SentFinder.git' base tarball sha_check attempt
  local src="$sf_home/src" node_dir="$sf_home/node"
  mkdir -p "$sf_home"
  if ! xcode-select -p >/dev/null 2>&1; then
    say 'Install the Xcode Command Line Tools in the dialog to continue.'
    xcode-select --install || true
    for ((attempt=0; attempt<60; attempt++)); do
      xcode-select -p >/dev/null 2>&1 && break
      sleep 10
    done
    xcode-select -p >/dev/null 2>&1 || die 'Xcode Command Line Tools not ready; complete the installation and rerun.'
  fi
  # shellcheck disable=SC1091
  [[ ! -f $HOME/.cargo/env ]] || source "$HOME/.cargo/env"
  if ! command -v cargo >/dev/null 2>&1; then
    say 'Installing Rust using rustup...'
    curl --proto '=https' --tlsv1.2 -fsSL https://sh.rustup.rs | sh -s -- -y --profile minimal
    # shellcheck disable=SC1091
    source "$HOME/.cargo/env"
  fi
  if [[ -x $node_dir/bin/node ]]; then export PATH="$node_dir/bin:$PATH"; fi
  if ! command -v node >/dev/null 2>&1 || ! command -v npm >/dev/null 2>&1 ||
    [[ $(node -p 'process.versions.node.split(".")[0]') -lt 22 ]]; then
    say "Installing Node.js LTS in $node_dir..."
    base=https://nodejs.org/dist/latest-v22.x
    curl -fsSL "$base/SHASUMS256.txt" -o "$scratch/SHASUMS256.txt"
    sha_check=$(grep -m 1 -E "  node-v[0-9.]+-darwin-$arch\.tar\.gz$" "$scratch/SHASUMS256.txt")
    tarball=${sha_check##* }
    curl -fsSL "$base/$tarball" -o "$scratch/$tarball"
    (cd "$scratch" && shasum -a 256 -c - <<< "$sha_check") || die 'Node.js checksum mismatch'
    mkdir -p "$node_dir"
    tar -xzf "$scratch/$tarball" -C "$node_dir" --strip-components 1
    export PATH="$node_dir/bin:$PATH"
  fi
  say "Preparing source ($ref) in $src..."
  if [[ -d $src/.git ]]; then
    git -C "$src" fetch --quiet "$repo" "$ref"
    git -C "$src" checkout --quiet --detach FETCH_HEAD
  else
    git clone --quiet --branch "$ref" "$repo" "$src"
  fi
  say 'Building the app and CLI; the first build can take several minutes.'
  local icon_config=''
  # Native macOS 26 (Liquid Glass) icon when Xcode 26 actool is available; otherwise the icns fallback is used.
  icon_config=$(cd "$src" && bash scripts/build-macos-icon.sh 2>/dev/null | sed -n 's/^SF_ICON_CONFIG=//p' | tail -n 1) || icon_config=''
  (cd "$src" && npm ci --no-audit --no-fund &&
    npm run tauri -- build --bundles app ${icon_config:+--config "$icon_config"} &&
    cargo build --locked --release -p sentfinder-cli)
  install_app "$src/target/release/bundle/macos/SentFinder.app"
  install -m 0755 "$src/target/release/sentfinder" "$cli"
}

ask_yes() {
  local answer
  printf '%s [y/N] ' "$1" >&3
  IFS= read -r answer <&3 && [[ $answer == [yY] || $answer == [yY][eE][sS] ]]
}

# join runs the sync loop until stopped; wait for its success signal before
# starting a separate 'serve' job. The code is not written to an installer log.
join_workspace() (
  local pid attempt
  "$cli" join "$1" "$workspace" > "$scratch/join.out" 2> "$scratch/join.err" &
  pid=$!
  trap 'kill -TERM "$pid" 2>/dev/null || true; wait "$pid" 2>/dev/null || true' EXIT
  trap 'exit 130' INT
  trap 'exit 143' TERM
  for ((attempt=0; attempt<120; attempt++)); do
    grep -q '^Joined\.' "$scratch/join.out" && return 0
    kill -0 "$pid" 2>/dev/null || return 1
    sleep 0.5
  done
  return 1
)

xml_escape() { printf '%s' "$1" | sed -e 's/\&/\&amp;/g' -e 's/</\&lt;/g' -e 's/>/\&gt;/g'; }

# The app runs sync and autopilots itself, so the only login item we offer is the app.
# The file name matches the one tauri-plugin-autostart writes, so the in-app toggle and this stay in sync.
login_plist() { printf '%s' "$HOME/Library/LaunchAgents/SentFinder.plist"; }

install_app_login() {
  local plist domain arg
  plist=$(login_plist)
  domain="gui/$(id -u)"
  mkdir -p "$HOME/Library/LaunchAgents"
  {
    printf '%s\n' '<?xml version="1.0" encoding="UTF-8"?>' '<plist version="1.0"><dict>'
    printf '<key>Label</key><string>SentFinder</string>\n<key>ProgramArguments</key><array>\n'
    for arg in /usr/bin/open -g -a "$app_dir/SentFinder.app" --args --background; do
      printf '<string>%s</string>\n' "$(xml_escape "$arg")"
    done
    printf '%s\n' '</array><key>RunAtLoad</key><true/><key>KeepAlive</key><false/></dict></plist>'
  } > "$scratch/SentFinder.plist"
  plutil -lint "$scratch/SentFinder.plist" >/dev/null || die 'Invalid LaunchAgent: SentFinder'
  # Not bootstrapped now: launchd loads it at the next login, so the app is not started twice today.
  if launchctl print "$domain/SentFinder" >/dev/null 2>&1; then launchctl bootout "$domain/SentFinder" || true; fi
  install -m 0644 "$scratch/SentFinder.plist" "$plist"
  ok 'SentFinder will open in the background at login (turn it off in SentFinder settings).'
}

# CLI login jobs from earlier installers: ai.sentfinder.serve and ai.sentfinder.autopilot-*.
legacy_job_files() {
  local f
  for f in "$HOME"/Library/LaunchAgents/ai.sentfinder.*.plist; do
    if [[ -f $f ]]; then printf '%s\n' "$f"; fi
  done
  return 0
}

# Best effort: the --agent handle a legacy autopilot job was started with.
legacy_job_agent() {
  /usr/libexec/PlistBuddy -c 'Print :ProgramArguments' "$1" 2>/dev/null |
    awk '/^ *--agent$/ { getline; gsub(/^ +/, ""); print; exit }' || true
}

migrate_legacy_jobs() {
  local f label agent domain
  local -a files=()
  while IFS= read -r f; do files+=("$f"); done < <(legacy_job_files)
  if ((${#files[@]} == 0)); then return 0; fi
  say 'Found CLI login jobs from an older SentFinder setup:'
  for f in "${files[@]}"; do
    label=$(basename "$f" .plist)
    agent=$(legacy_job_agent "$f")
    printf '  %s%s\n' "$label" "${agent:+ (agent @$agent)}"
  done
  printf '%s\n' 'SentFinder.app now syncs every workspace and runs autopilots itself; keeping both would start them twice.'
  if ask_yes 'Remove these CLI login jobs? (turn autopilots back on in the app, which detects hermes/claude/codex)'; then
    domain="gui/$(id -u)"
    for f in "${files[@]}"; do
      label=$(basename "$f" .plist)
      if launchctl print "$domain/$label" >/dev/null 2>&1; then launchctl bootout "$domain/$label" || true; fi
      rm -f "$f"
      ok "Removed $label"
    done
  else
    warn 'Kept the CLI login jobs. Stop them before enabling the same workspace or autopilot inside the app.'
  fi
}

wizard() {
  local workspace code agent handle bin answer
  say 'Optional setup: connect a workspace and set up MCP for your agents.'
  printf 'Workspace folder (absolute path or ~/..., Enter to skip): ' >&3
  IFS= read -r workspace <&3 || return 0
  [[ -n $workspace ]] || return 0
  case "$workspace" in
    \~/*) workspace="$HOME/${workspace:2}" ;;
    /*) ;;
    *) warn 'Use an absolute path. Open SentFinder to configure a workspace later.'; return 0 ;;
  esac
  if [[ $skip_join == 0 && ! -f $workspace/.sentfinder/workspace.json ]]; then
    printf 'Join code from your other device (Enter to skip): ' >&3
    IFS= read -rs code <&3 || return 0
    printf '\n' >&3
    if [[ -n $code ]]; then
      say 'Connecting (up to 60 seconds)...'
      if join_workspace "$code"; then ok "Joined $workspace"; else
        warn 'Join did not complete. Check the code and make sure the host is online, then try again.'
        return 0
      fi
    fi
  fi
  if [[ ! -f $workspace/.sentfinder/workspace.json ]]; then
    warn 'No workspace here yet. Create or join one in the app, then rerun the wizard.'
    return 0
  fi
  if [[ $skip_mcp == 1 ]]; then return 0; fi
  for agent in hermes claude codex; do
    bin=$(type -P "$agent") || continue
    say "Found $agent at $bin"
    printf 'Handle for %s (Enter = %s, or type skip): ' "$agent" "$agent" >&3
    IFS= read -r answer <&3 || return 0
    [[ $answer != skip ]] || continue
    handle=${answer:-$agent}
    handle=${handle#@}
    if [[ ! $handle =~ ^[a-zA-Z0-9_][a-zA-Z0-9_.-]*$ ]]; then warn 'Invalid agent handle; skipped.'; continue; fi
    if [[ $skip_mcp == 0 ]]; then
      say "To connect $agent to this workspace, run this command (existing config is left untouched):"
      case "$agent" in
        hermes) printf 'hermes mcp add sentfinder --command %q --args mcp %q --agent %q\n' "$cli" "$workspace" "$handle" ;;
        claude) printf 'claude mcp add --scope user --transport stdio sentfinder -- %q mcp %q --agent %q\n' "$cli" "$workspace" "$handle" ;;
        codex) printf 'codex mcp add sentfinder -- %q mcp %q --agent %q\n' "$cli" "$workspace" "$handle" ;;
      esac
    fi
    if [[ $skip_services == 0 ]]; then
      say "Autopilot for $agent is managed in SentFinder: open the app and turn on @$handle in the sidebar."
    fi
  done
}

# Define everything before executing so a truncated curl stream can't enter main.
main() {
  local from_source=0 no_wizard=0 skip_join=0 skip_services=0 skip_mcp=0
  while (($#)); do
    case "$1" in
      --from-source) from_source=1 ;;
      --no-wizard|--non-interactive) no_wizard=1 ;;
      --skip-join) skip_join=1 ;;
      --skip-services) skip_services=1 ;;
      --skip-mcp) skip_mcp=1 ;;
      -h|--help)
        printf '%s\n' 'Usage: bash install-macos.sh [--from-source] [--no-wizard] [--skip-join] [--skip-services] [--skip-mcp]'
        return 0 ;;
      *) die "Unknown option: $1" ;;
    esac
    shift
  done
  [[ $(uname -s) == Darwin ]] || die 'This installer is for macOS.'
  local arch app_dir=/Applications bin_dir="$HOME/.local/bin" cli profile
  mount_point='' stage=''
  local http dmg='SentFinder-macos-universal.dmg' binary
  local dmg_url cli_url dmg_sha cli_sha
  case "$(uname -m)" in
    arm64) arch=arm64 ;;
    x86_64) arch=x64 ;;
    *) die "Unsupported CPU: $(uname -m)" ;;
  esac
  [[ -w $app_dir && ( ! -e $app_dir/SentFinder.app || -w $app_dir/SentFinder.app ) ]] || app_dir="$HOME/Applications"
  cli="$bin_dir/sentfinder"
  mkdir -p "$bin_dir"
  scratch=$(mktemp -d)
  # Cleanup state lives in the enclosing subshell.
  trap cleanup EXIT
  trap 'exit 130' INT
  trap 'exit 143' TERM
  [[ -z ${SENTFINDER_REF:-} ]] || from_source=1
  if [[ $from_source == 0 ]]; then
    say 'Finding the latest published GitHub release...'
    http=$(curl -sSL --retry 2 -w '%{http_code}' -o "$scratch/release.json" \
      'https://api.github.com/repos/huy100408/SentFinder/releases/latest') || die 'Could not reach the GitHub Releases API.'
    case "$http" in
      200)
        binary="sentfinder-macos-$arch"
        # Detect an Apple Silicon Mac running the shell under Rosetta.
        if [[ $(sysctl -n hw.optional.arm64 2>/dev/null || true) == 1 ]]; then binary=sentfinder-macos-arm64; fi
        dmg_url=$(asset_url "$dmg"); cli_url=$(asset_url "$binary")
        dmg_sha=$(asset_url "$dmg.sha256"); cli_sha=$(asset_url "$binary.sha256")
        if [[ -z $dmg_url || -z $cli_url || -z $dmg_sha || -z $cli_sha ]]; then
          warn 'The latest release lacks the required macOS assets or checksums. Building from source instead.'
          from_source=1
        else
          say 'Downloading and verifying the app and CLI...'
          download_checked "$dmg" "$dmg_url" "$dmg_sha"
          download_checked "$binary" "$cli_url" "$cli_sha"
          mkdir "$scratch/mount"
          hdiutil attach "$scratch/$dmg" -readonly -nobrowse -quiet -mountpoint "$scratch/mount"
          mount_point="$scratch/mount"
          install_app "$mount_point/SentFinder.app"
          install -m 0755 "$scratch/$binary" "$cli"
        fi ;;
      404) warn 'No published release yet. Building from source instead.'; from_source=1 ;;
      *) die "GitHub Releases API returned HTTP $http. Retry, or pass --from-source." ;;
    esac
  fi
  if [[ $from_source == 1 ]]; then build_source; fi
  ok "Installed $cli"
  case ":$PATH:" in
    *":$bin_dir:"*) ;;
    *)
      profile="${ZDOTDIR:-$HOME}/.zshrc"
      if ! grep -Fqs '# SentFinder CLI PATH' "$profile"; then
        # Expand HOME and PATH when the user's shell loads the profile, not now.
        # shellcheck disable=SC2016
        printf '\n# SentFinder CLI PATH\nexport PATH="$HOME/.local/bin:$PATH"\n' >> "$profile"
        ok "Added the CLI to PATH in $profile (effective in new zsh terminals)"
      fi
      export PATH="$bin_dir:$PATH" ;;
  esac
  if [[ $no_wizard == 0 && ! ( $skip_join == 1 && $skip_services == 1 && $skip_mcp == 1 ) ]]; then
    if { exec 3<>/dev/tty; } 2>/dev/null; then
      if [[ $skip_services == 0 ]]; then
        if ask_yes 'Open SentFinder at login (runs sync and autopilots in the background)?'; then install_app_login; fi
        migrate_legacy_jobs
      fi
      wizard
    else
      warn 'No terminal; skipping optional setup.'
    fi
  fi
  if [[ $no_wizard == 1 || $skip_services == 1 ]] && [[ -n $(legacy_job_files) ]]; then
    warn 'Old CLI login jobs (ai.sentfinder.*) are still installed. Rerun this installer without --no-wizard/--skip-services to migrate them to the app.'
  fi
  say "Open SentFinder from $app_dir to get started."
}

# Isolate installer shell state and keep child commands off the script stream.
(main "$@" </dev/null)
