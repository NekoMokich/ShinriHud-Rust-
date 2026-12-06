# Shinri Hub — Rust/Tauri-версия для Linux

Отдельная версия лаунчера **Shinri Hub**, написанная на Rust с использованием
[Tauri 2](https://tauri.app) (веб-движок — системный WebKitGTK вместо
Electron/Chromium). Цель — заметно меньшее потребление RAM и CPU при полном
сохранении функционала Electron-версии.

Electron-версия (`../shinri-ebeska/`) продолжает работать как раньше и не
затрагивается.

## Запуск

```bash
cd shinri-ebeska-rs
./run-shinri-rs.sh
```

Скрипт поднимает уже собранный бинарник (`target/release/shinri-hub`, при
отсутствии — debug-сборку, при её отсутствии — соберёт `cargo build`).

Сборка вручную:

```bash
cd src-tauri
cargo build --release     # opt-level="s", LTO, strip
```

Требования (те же, что у Electron-версии):

* Steam запущен и выполнен вход;
* Garry's Mod установлен (запускается через Proton, `appid 4000`);
* установлен Proton (используется `Proton - Experimental`);
* Linux x86_64 с GTK3/WebKitGTK 4.1 (`libwebkit2gtk-4.1-0`).

## Как это устроено

| | Electron-версия | Rust/Tauri-версия |
|---|---|---|
| Процессы | Electron main + Chromium (GPU/renderer) + Node | один `shinri-hub` + `WebKitWebProcess` + `WebKitNetworkProcess` |
| UI | тот же React-рендер (`ui/`) | тот же React-рендер (`ui/`) |
| IPC | `ipcRenderer.invoke/send/on` | свои команды `ipc_invoke` / `ipc_send` / `toggle_fullscreen` + события `st-event-*` |
| Store | `~/.config/st-hub/store.json` | тот же файл, тот же формат |
| Host | `dirname(gmodPath)/Shinri Trial Host` | тот же каталог, тот же box-формат |

### Совместимость с рендером

Рендер не переписывался: мост `window.electron` (`invoke`, `send`, `on`,
`removeListener`, `removeAllListeners`) реализован в injection-скрипте
`src-tauri/src/inject.js`, который Tauri вставляет в каждую страницу. Все
каналы Electron-IPC продублированы в `dispatch()` (`src-tauri/src/main.rs`):
`store`, `openDialog`, `createShortcut`, `openLogsFolder`, `openHostFolder`,
`getAppVersion`, `getProtocol`, `handleProtocol`, `passedChecks`,
`checkRequirements`, `findSteam`, `isSteamDirectory`, `findGmod`,
`isGmodDirectory`, `getGmodPid`, `startGmod`, `cancelGmodLaunch`,
`checkStApiHealth`, `stApiGet`, `isHubWindowVisible`, `isHubFullScreen`,
`localeChanged` и отправка `window-control`.

Ошибки возвращаются как `Err(String)` и в мосте оборачиваются в `Error`,
поэтому рендер получает привычные сообщения: `GMOD_ALREADY_RUNNING`,
`DISK_FULL`, `RESOURCES_INTEGRITY`, `LAUNCH_CANCELLED` и т.д.

### Linux-фиксы

* **Drag-полоска** — в `inject.js` создаётся полоса 8px сверху с
  `data-tauri-drag-region` (в Electron пришлось гасить все `-webkit-app-region: drag`,
  в Tauri клики по региону обрабатывает webview-слой). Двойной клик —
  maximize/restore.
* **F11** — перехват в `inject.js` → команда `toggle_fullscreen`.
* **Трей** — `tray-show` / `tray-quit`, локализуется вместе со сменой языка.
* **Закрытие окна** — при запущенной игре окно прячется, иначе приложение
  завершается (`close_requested` в `src-tauri/src/state.rs`).
* **Ссылки наружу** — `on_new_window` перехватывает `http(s)`-ссылки и
  открывает их в системном браузере; навигация ограничена локальным URL.
* **Single instance** — повторный запуск фокусирует существующее окно и
  передаёт `st://`-протокол.

### Запуск игры

Без изменений относительно Electron-версии: сканирование процессов из `/proc`,
установка host из `resources/packfiles/host.shinri.box` (LZMA, marker
`layoutVersion`), запуск `shinri-trial.exe` через `Proton - Experimental` в
префиксе Garry's Mod, ожидание Steam (до 120 c), отмена запуска, события
`gmodLaunchState` / `gmodUpdatePid` / `hostIntegrityFailed`.

### Debug

`ST_AUTOLAUNCH=1 ./run-shinri-rs.sh` — через 3 сек после готовности окна
автоматически запускает игру (проверка launch-флоу без кликов).

Логи: `~/.config/Shinri Trial/logs/hub/YYYY-MM-DD.log` (и `logs/game/` для
сессий игры), формат совпадает с Electron-версией. IPC-вызовы логируются
с префиксом `[ipc]`.

## Экономия против Electron-версии

Замеры на одинаково прогруженном окне (обе версии запущены одновременно,
Wayland, RSS/PSS процессов целиком):

| | Electron (6 процессов) | Rust/Tauri (3 процесса) |
|---|---|---|
| Суммарный RSS | 960 МБ | 743 МБ (**−22%**) |
| Суммарный PSS | 353 МБ | 335 МБ (−5%) |
| Idle CPU (10 с) | ~0% | ~0% |
| Процессов | main + 2 zygote + GPU + network + renderer | `shinri-hub` + WebKitWeb + WebKitNetwork |

Минус один процесс (нет GPU-процесса Chromium) и два зygote'а; основная
часть RSS приходится на системный WebKitGTK (`WebKitWebProcess`), поэтому
PSS у двух версий близок.

## Отличия от Electron-версии

* Апдейтер (`notify` / `hubUpdate`) пока не портирован — самобновление
  отключено.
* Системные диалоги выбираются через `tauri-plugin-dialog` (rfd) вместо
  Electron `dialog.showOpenDialog` — формат ответа совпадает
  (`{canceled, filePaths}`).
* Ярлык `.desktop` пишется командой `createShortcut` (Desktop/Default).

## Важно: host.shinri.box

`resources/packfiles/host.shinri.box` (159 МБ) в git не коммитится (лимит
GitHub — 100 МБ на файл). При первом запуске скопируйте его из
Electron-версии:

```bash
mkdir -p resources/packfiles
cp ../shinri-ebeska/resources/packfiles/host.shinri.box resources/packfiles/
```

Если файла нет, лаунчер стартует, но запуск игры завершится ошибкой
`host.shinri.box not found`.

## Структура

```
shinri-ebeska-rs/
├── run-shinri-rs.sh        # запуск
├── ui/                     # тот же React-рендер, что у Electron-версии
├── resources/packfiles/host.shinri.box
└── src-tauri/
    ├── Cargo.toml           # tauri 2.13, release: opt-level="s", lto, strip
    ├── tauri.conf.json      # frontendDist=../ui, withGlobalTauri, CSP null
    ├── capabilities/default.json
    └── src/
        ├── main.rs          # setup окна, IPC dispatch, все команды
        ├── state.rs         # AppCtx: окно, трей, события, protocol
        ├── game.rs          # скан процессов, запуск через Proton, отмена
        ├── host.rs          # box-формат, LZMA, marker, staging
        ├── inject.js        # мост window.electron + Linux-фиксы
        ├── api.rs store.rs steam.rs vdf.rs process.rs locale.rs log.rs paths.rs tray.rs
```
