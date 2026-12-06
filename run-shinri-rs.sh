#!/usr/bin/env bash
# Запуск Shinri Hub на Linux (Rust/Tauri-версия).
#
# Лаунчер работает как нативное Linux-приложение (Tauri + WebKitGTK),
# а игровой модуль (shinri-trial.exe) запускается через Proton
# в существующем префиксе Garry's Mod (appid 4000).
set -euo pipefail

HERE="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"

BIN="$HERE/src-tauri/target/release/shinri-hub"
if [[ ! -x "$BIN" ]]; then
    BIN="$HERE/src-tauri/target/debug/shinri-hub"
fi
if [[ ! -x "$BIN" ]]; then
    echo "Бинарник не найден, собираем..." >&2
    (cd "$HERE/src-tauri" && cargo build)
    BIN="$HERE/src-tauri/target/debug/shinri-hub"
fi
if [[ ! -x "$BIN" ]]; then
    echo "Не удалось найти/собрать shinri-hub" >&2
    exit 1
fi

# Окружение для WebKitGTK на Wayland/без display сервера не требуется —
# всё берётся из сессии пользователя.
exec "$BIN" "$@"
