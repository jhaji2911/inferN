#!/usr/bin/env bash
# One command to start inferN on macOS: inference worker + cell + console.
# The cell automatically discovers Ollama and OpenCode; a paired phone adds
# AICore. Use --no-ollama to skip the local model worker entirely.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

BUILD=1
OLLAMA=1
PULL=1
HEADLESS=0
MODEL="${AETHERION_OLLAMA_MODEL:-qwen3:4b-instruct}"
CELL_URL="${AETHERION_CELL_URL:-http://127.0.0.1:8080}"
APP_BUNDLE="$ROOT/app/src-tauri/target/release/bundle/macos/inferN.app"
SERVER_PID=""
OLLAMA_PID=""

usage() {
  cat <<'USAGE'
Usage: scripts/start-desktop.sh [options]

  --no-build       Use previously built binaries/bundle (fastest)
  --no-ollama      Do not start Ollama; use OpenCode or a paired phone
  --no-pull        Do not download the model if it is missing
  --model NAME     Ollama model to ensure (default: qwen3:4b-instruct)
  --headless       Start workers and cell without opening the desktop app
  --help           Show this help

Environment:
  AETHERION_OLLAMA_MODEL   Model name passed to the cell
  AETHERION_OLLAMA_BIN     Explicit path to the ollama executable
  AETHERION_DATA_DIR       Cell data directory (default: ./data)
USAGE
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --no-build) BUILD=0 ;;
    --no-ollama) OLLAMA=0 ;;
    --no-pull) PULL=0 ;;
    --model) MODEL="${2:-}"; shift ;;
    --headless) HEADLESS=1 ;;
    --help|-h) usage; exit 0 ;;
    *) echo "Unknown option: $1" >&2; usage >&2; exit 2 ;;
  esac
  shift
done

if [[ -z "$MODEL" ]]; then echo "--model needs a name" >&2; exit 2; fi

find_ollama() {
  if [[ -n "${AETHERION_OLLAMA_BIN:-}" && -x "$AETHERION_OLLAMA_BIN" ]]; then
    echo "$AETHERION_OLLAMA_BIN"
  elif command -v ollama >/dev/null 2>&1; then
    command -v ollama
  elif [[ -x /opt/homebrew/opt/ollama/bin/ollama ]]; then
    echo /opt/homebrew/opt/ollama/bin/ollama
  fi
}

ready() {
  curl -fsS --max-time 2 "$1" >/dev/null 2>&1
}

cleanup() {
  if [[ -n "${CELL_PID:-}" ]] && kill -0 "$CELL_PID" 2>/dev/null; then
    kill "$CELL_PID" 2>/dev/null || true
  fi
  if [[ -n "${OLLAMA_PID:-}" ]] && kill -0 "$OLLAMA_PID" 2>/dev/null; then
    kill "$OLLAMA_PID" 2>/dev/null || true
  fi
}
trap cleanup EXIT INT TERM
CELL_PID=""

echo "== inferN desktop =="
mkdir -p "$ROOT/data"

if [[ $BUILD -eq 1 ]]; then
  echo "Building cell and console…"
  cargo build --release -p aetherion-server
  # Rebuild the console when it is missing or older than its sources.
  if [[ ! -d "$APP_BUNDLE" ]] || [[ -n "$(find app/src app/src-tauri/src app/src-tauri/tauri.conf.json plugins/aetherion-device/src -type f -newer "$APP_BUNDLE/Contents/MacOS/aetherion-app" -print -quit 2>/dev/null)" ]]; then
    [[ -d app/node_modules ]] || (cd app && npm ci --no-audit --no-fund)
    (cd app && npx tauri build --bundles app)
  fi
fi

# On-device text recognition for scans and photos (Apple Vision, no download).
if [[ "$(uname)" == "Darwin" ]] && command -v swiftc >/dev/null 2>&1; then
  if [[ ! -x target/aetherion-ocr || tools/ocr/ocr.swift -nt target/aetherion-ocr ]]; then
    echo "Building the OCR helper…"
    swiftc -O tools/ocr/ocr.swift -o target/aetherion-ocr || echo "OCR helper failed to build; scans will be read by a paired device that has an engine"
  fi
fi

if [[ ! -x target/release/aetherion-server ]]; then
  echo "Cell binary missing. Re-run without --no-build." >&2
  exit 1
fi

export AETHERION_OLLAMA_MODEL="$MODEL"
export AETHERION_OLLAMA_URL="http://127.0.0.1:11434"

OLLAMA_BIN="$(find_ollama || true)"
if [[ $OLLAMA -eq 1 && -n "$OLLAMA_BIN" ]]; then
  if ready "$AETHERION_OLLAMA_URL/api/tags"; then
    echo "Ollama already running"
  else
    echo "Starting Ollama…"
    OLLAMA_FLASH_ATTENTION=1 OLLAMA_KV_CACHE_TYPE=q8_0 "$OLLAMA_BIN" serve >"$ROOT/data/ollama.log" 2>&1 &
    OLLAMA_PID=$!
    for _ in $(seq 1 30); do
      ready "$AETHERION_OLLAMA_URL/api/tags" && break
      sleep 1
    done
    if ! ready "$AETHERION_OLLAMA_URL/api/tags"; then
      echo "Ollama did not become ready; see data/ollama.log" >&2
    fi
  fi

  if ready "$AETHERION_OLLAMA_URL/api/tags"; then
    HAS_MODEL="$(curl -fsS "$AETHERION_OLLAMA_URL/api/tags" | python3 -c '
import json, sys
model = sys.argv[1]
print("yes" if any(item.get("name") == model for item in json.load(sys.stdin).get("models", [])) else "no")
' "$MODEL" 2>/dev/null || echo no)"
    if [[ "$HAS_MODEL" == "no" ]]; then
      if [[ $PULL -eq 1 ]]; then
        echo "Pulling $MODEL (first run only)…"
        "$OLLAMA_BIN" pull "$MODEL"
      else
        echo "Model $MODEL is missing; run: $OLLAMA_BIN pull $MODEL"
      fi
    else
      echo "Model $MODEL ready"
    fi
  fi
elif [[ $OLLAMA -eq 1 ]]; then
  echo "Ollama not installed — OpenCode and paired phones still provide inference."
fi

if command -v opencode >/dev/null 2>&1 || [[ -x /Applications/OpenChamber.app/Contents/Resources/opencode-cli/opencode ]]; then
  echo "OpenCode CLI detected (cloud-backed provider available with privacy: cloud)"
fi

if ready "$CELL_URL/health"; then
  echo "Cell already running at $CELL_URL"
else
  echo "Starting cell…"
  ./target/release/aetherion-server >"$ROOT/data/cell.log" 2>&1 &
  CELL_PID=$!
  for _ in $(seq 1 30); do
    ready "$CELL_URL/health" && break
    sleep 1
  done
  if ! ready "$CELL_URL/health"; then
    echo "Cell did not become ready; see data/cell.log" >&2
    exit 1
  fi
fi

echo "Providers registered:"
curl -fsS "$CELL_URL/mesh/state" | python3 -c '
import json, sys
state = json.load(sys.stdin)
for provider in state["me"]["providers"]:
    mark = "ready" if provider["ready"] else provider["detail"]
    print("  - {}: {}".format(provider["label"], mark))
for peer in state["peers"]:
    if peer["online"]:
        for provider in peer["providers"]:
            print("  - {} / {}: remote".format(peer["name"], provider["label"]))
' 2>/dev/null || true

if [[ $HEADLESS -eq 0 ]]; then
  if [[ -d "$APP_BUNDLE" ]]; then
    echo "Opening $APP_BUNDLE"
    open "$APP_BUNDLE"
  else
    echo "Console bundle missing. Re-run without --no-build." >&2
  fi
fi

cat <<USAGE

Ready. Console: $CELL_URL
Dashboard:     $CELL_URL (Overview)
Library:       replicated to every paired device
Workflows:     $CELL_URL/mesh/workflows (fixed inputs, rule-based decisions)

Answers are direct (no thinking pass) and grounded in the library. Try:
  curl -s -X POST $CELL_URL/mesh/infer \\
    -H 'Content-Type: application/json' \\
    -d '{"prompt":"Explain the cold-chain rule in one sentence.","privacy":"device"}'

Add "reasoning":true for a slower reasoning pass, or "retrieve":false to skip the library.

Press Ctrl-C to stop the workers started by this script.
USAGE

# Keep the script alive so cleanup traps own the workers until Ctrl-C.
if [[ -n "$CELL_PID" || -n "$OLLAMA_PID" ]]; then
  wait
fi
