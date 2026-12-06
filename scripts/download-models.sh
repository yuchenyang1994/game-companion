#!/usr/bin/env bash
set -euo pipefail

MODELS_DIR="${MODELS_DIR:-$HOME/.local/share/game-companion/models}"
STT_DIR="$MODELS_DIR/sense-voice-int8"
TTS_DIR="$MODELS_DIR/matcha-icefall-zh-en"

SENSEVOICE_URL="https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/sherpa-onnx-sense-voice-zh-en-ja-ko-yue-int8-2024-07-17.tar.bz2"
MATCHA_URL="https://github.com/k2-fsa/sherpa-onnx/releases/download/tts-models/matcha-icefall-zh-en.tar.bz2"
VOCOS_URL="https://github.com/k2-fsa/sherpa-onnx/releases/download/vocoder-models/vocos-16khz-univ.onnx"

mkdir -p "$MODELS_DIR"

download_file() {
  local url="$1"
  local dest="$2"
  if command -v curl >/dev/null 2>&1; then
    curl -fL --retry 3 --retry-delay 2 -C - -o "$dest" "$url"
  elif command -v wget >/dev/null 2>&1; then
    wget -c -O "$dest" "$url"
  else
    echo "Error: neither curl nor wget is installed." >&2
    exit 1
  fi
}

# 1. SenseVoice-Small int8 (STT: zh/en/ja/ko/yue + emotion)
if [[ -f "$STT_DIR/model.int8.onnx" && -f "$STT_DIR/tokens.txt" ]]; then
  echo "[OK] STT model already exists at $STT_DIR"
else
  echo "[1/3] Downloading SenseVoice-Small int8 STT model..."
  tmp_archive="$MODELS_DIR/sense-voice-int8.tar.bz2"
  download_file "$SENSEVOICE_URL" "$tmp_archive"
  rm -rf "$STT_DIR"
  mkdir -p "$STT_DIR"
  tar -xjf "$tmp_archive" --strip-components=1 -C "$STT_DIR"
  rm -f "$tmp_archive"
  echo "[OK] Extracted STT model to $STT_DIR"
fi

# 2. Matcha-TTS zh-en acoustic model
if [[ -f "$TTS_DIR/tokens.txt" ]] && ls "$TTS_DIR"/*model-steps*.onnx >/dev/null 2>&1; then
  echo "[OK] TTS acoustic model already exists at $TTS_DIR"
else
  echo "[2/3] Downloading Matcha-TTS zh-en acoustic model..."
  tmp_archive="$MODELS_DIR/matcha-icefall-zh-en.tar.bz2"
  download_file "$MATCHA_URL" "$tmp_archive"
  rm -rf "$TTS_DIR"
  mkdir -p "$TTS_DIR"
  tar -xjf "$tmp_archive" --strip-components=1 -C "$TTS_DIR"
  rm -f "$tmp_archive"
  echo "[OK] Extracted TTS acoustic model to $TTS_DIR"
fi

# 3. Vocos 16kHz vocoder for Matcha-TTS
if [[ -f "$TTS_DIR/vocos-16khz-univ.onnx" ]]; then
  echo "[OK] Vocos 16kHz vocoder already exists at $TTS_DIR/vocos-16khz-univ.onnx"
else
  echo "[3/3] Downloading Vocos 16kHz vocoder..."
  download_file "$VOCOS_URL" "$TTS_DIR/vocos-16khz-univ.onnx"
  echo "[OK] Downloaded Vocos vocoder to $TTS_DIR/vocos-16khz-univ.onnx"
fi

echo ""
echo "=== Model Verification ==="
ls -lh "$STT_DIR/model.int8.onnx" "$STT_DIR/tokens.txt"
ls -lh "$TTS_DIR"/*.onnx "$TTS_DIR/tokens.txt"
echo "All local STT/TTS models are ready in $MODELS_DIR"
